# KestrelOS OSAL Adapter

`kestrelos-adapter`：把 OSAL 契约（[`../OSAL`](../OSAL/README.md)，`kestrel-osal`）映射到
**KestrelOS Kernel 公共 API** 的实现。Middleware 只认识 OSAL，不接触本 crate 或 Kernel 类型。

```text
Middleware Core ──▶ kestrel-osal（契约）◀── kestrelos-adapter（本 crate）──▶ kestrel（OS lib）
```

| 事实 | 说明 |
| --- | --- |
| 依赖方向 | 本 crate 依赖 `kestrel-osal` **与** `kestrel`（根 package `KestrelOS` 的 lib）；**OS 不依赖 OSAL** |
| 无循环依赖 | 根 package 的 `Cargo.toml` 没有 `kestrel-osal` 依赖、没有 `osal` feature，`src/lib.rs` 不挂载 Adapter |
| 形态 | 独立 lib crate（无 bin）；固件要链入 Adapter，需要一个同时依赖 `kestrel` + `kestrelos-adapter` 的**装配 crate**（本目录的 `conformance/` 就是一个） |
| `no_std` + 静态分配 | 无堆、无全局 allocator；所有对象在静态池中，容量在链接期确定 |
| 单一实例 | 只有一个 `static ADAPTER: KestrelAdapter`（零大小类型，状态全在静态池）；无动态注册、无运行时切换、不支持多实例 |

设计文档：[`guide.md`](guide.md)（目录/依赖、能力声明、静态容量、已知边界）；契约规范：
[`../OSAL/design.md`](../OSAL/design.md) §6/§7。

## 1. 使用方式

```rust
use kestrelos_adapter::adapter;          // 或 use kestrelos_adapter::KestrelAdapter;
use kestrel_osal::Osal;

// 装配 crate 的 Cargo.toml：
//   kestrel = { package = "KestrelOS", path = "../..", default-features = false }
//   kestrelos-adapter = { path = "../../middleware/Kestrelos-adapter", default-features = false }

fn boot_after_kernel_init() {
    // 前提：Kernel/端口初始化完成（port 的临界区/切换钩子已安装，节拍已启动）。
    let osal = adapter::adapter();       // &'static KestrelAdapter（唯一实例，无运行期注册/切换）
    run_middleware(osal);
}

fn run_middleware<O: Osal>(osal: &O) { /* 只依赖 OSAL 契约 */ }

// 任务上下文里可跑一致性审计：
fn audit() {
    let report = adapter::conformance_audit();
    if let Some(name) = report.failures().next() { /* 记录 name */ }
}
```

公开入口（`kestrelos_adapter::{ADAPTER, CAPABILITIES, KestrelAdapter, adapter}` 与
`kestrelos_adapter::adapter::{ADAPTER, CAPABILITIES, KestrelAdapter, adapter, conformance_audit}`）：

| 名称 | 作用 |
| --- | --- |
| `adapter()` | 唯一实例的 `&'static` 引用 |
| `ADAPTER` | 那个静态实例 |
| `CAPABILITIES` | 能力声明常量 |
| `KestrelAdapter` | 适配器类型（零大小；可实现任意 `O: Osal` 泛型） |
| `conformance_audit()` | `kestrel_osal::conformance::audit(&ADAPTER)`（任务上下文调用） |

> 注意：本 crate 是 lib，**不会**被根 crate 的 bin（`KestrelOS` / `KestrelOS-riscv`）链接——那会
> 重新引入"根包依赖 Adapter"的环。链入固件请用装配 crate（见 §4）。

## 2. 实现概览（OSAL → Kernel）

| OSAL | Kernel |
| --- | --- |
| `CapabilityOps` | 编译期常量 `CAPABILITIES` + `const` 断言遍历 `Capabilities::DEPENDENCIES` 检查闭合 |
| `TaskOps::task_create` | `tasks::task_create`（栈字节 → 字向上取整；`> LARGE_STACK_WORDS` → `InvalidParameter`；内核 false → `ResourceExhausted`）；**入口跳板**通过 `app_param` 标记取回 `fn(usize)` 与参数，返回即 `task_delete_self()` |
| `task_delete` / `task_exit` / `task_self` / `task_yield` | `sched::terminate`（自己 → `Deadlock`）/ `tasks::task_delete_self` / `sched::current_index` 反查 / `tasks::task_yield` |
| `task_priority` / `task_set_priority` | `Task::priority()` / `sched::set_priority` |
| `TimeOps::now` | `kernel::time::ticks` 的 u64 扩展（吸收 u32 回绕）+（可用时）`hires::since_tick_micros`；单调钳制并计数 |
| `resolution` | `hires::available()` → 1 µs，否则 1 节拍 |
| `delay` / `delay_until` | `Timeout::to_ticks(tick_hz)` → `sched::delay` / `sched::delay_until(绝对 tick)` |
| `SyncOps` Mutex | `Mutex::{owner, try_lock, lock_timeout, unlock}`；调用前用 `owner()` 预判 `Deadlock` / `PermissionDenied`（避免内核 `fail_fast`） |
| Semaphore | `Semaphore::{new, try_take, take, give, count}`；OSAL 的 `max` 在临界区内强制（超上限 → `WouldBlock`） |
| Event | `Event::{new, set, set_from_isr, clear, get, wait, try_wait}` |
| `IpcOps` | `Queue<CAP, WORDS>`（见 §3）；`queue_delete` → `NotSupported` |
| `CriticalOps::critical` / `in_isr` | `kernel::port::critical(f)` 1:1 / 恒 `false`（不声明 `ISR_CONTEXT_DETECT`，见 §5） |
| `MemoryOps` | 不声明 `MEMORY`：`alloc` 参数合法且非 ISR 时累计 `alloc_failures` 并返回 `NotSupported`；`stats` 容量全 0 |
| `DiagnosticsOps` | `kprintln!`（ISR 裁剪）/ `sched::{live_task_count, capacity, task_at}`、`hires::lost_sync` |

## 3. 静态容量与 IPC

| 对象 | 容量（编译期常量） | 备注 |
| --- | --- | --- |
| 任务槽位 | 8 | 内核应用栈池 7 块（256 字×2 / 512 字×2 / 1024 字×3）；退出/被删时回收并自增 generation |
| 互斥锁 / 信号量 / 事件组 | 各 8 | 内核对象无删除接口 → 槽位**一次性** |
| IPC 队列 | 12 | `CAP ∈ {1,4,8}` × `WORDS ∈ {2,4,8,16}`，每档 1 个对象 |

IPC 编码（design.md §7.5 方案 A）：**首字 = 有效载荷字节长度**，载荷从第 2 字起按小端紧排；
有效载荷容量 = `WORDS * 4 - 4`（4 / 12 / 28 / 60 B）。`queue_create(capacity, slot_bytes)` 把两者
向上取整到档位，实际值由 `queue_capacity` / `queue_slot_bytes` 报告；0 或超上限 →
`InvalidParameter`；同档已占用 → `ResourceExhausted`。`queue_close` 之后（含缓冲中仍有残留消息）
`send` / `try_send` / `receive` / `try_receive` 一律返回 `Closed`。

## 4. 构建与验证

```powershell
# Adapter 独立 lib（默认 arm-qemu）
cargo check --manifest-path middleware\Kestrelos-adapter\Cargo.toml
# RISC-V（feature 转发到 kestrel）
cargo check --manifest-path middleware\Kestrelos-adapter\Cargo.toml `
  --target riscv32imac-unknown-none-elf --no-default-features --features riscv-qemu
```

**QEMU 实跑（Conformance + 73 项功能检查）** —— 由装配 crate `conformance/` 完成，细节与
逐项清单见 [`conformance/README.md`](conformance/README.md)：

```powershell
cargo build --manifest-path middleware\Kestrelos-adapter\conformance\Cargo.toml --bin osal-conformance-arm
qemu-system-arm -M mps2-an386 -cpu cortex-m4 -nographic -monitor none `
  -semihosting-config enable=on,target=native `
  -kernel middleware\Kestrelos-adapter\conformance\target\thumbv7em-none-eabihf\debug\osal-conformance-arm

cargo build --manifest-path middleware\Kestrelos-adapter\conformance\Cargo.toml `
  --bin osal-conformance-riscv --target riscv32imac-unknown-none-elf `
  --no-default-features --features riscv
qemu-system-riscv32 -M virt -bios none -nographic -monitor none `
  -kernel middleware\Kestrelos-adapter\conformance\target\riscv32imac-unknown-none-elf\debug\osal-conformance-riscv
```

结果（证据在 [`evidence/`](evidence/)，绑定 `main` @ `807e7b7`）：

| 检查 | 结果 | 日志 |
| --- | --- | --- |
| 构建矩阵（根 ARM/RISC-V、Adapter ARM/RISC-V、OSAL 宿主机测试） | 全部 `exit=0` | `evidence/summary.txt` + 各 `*.log` |
| QEMU ARM Conformance | `audit checked=7 failed=0`、`SUMMARY passed=73 total=73`、退出码 0 | `evidence/conformance-qemu-arm.log` |
| QEMU RISC-V Conformance | 同上（73/73 PASS、退出码 0） | `evidence/conformance-qemu-riscv.log` |

**未验证**：F405 / F407 / H743 实机；ISR 上下文路径；优先级继承/超时精度的时序断言。

## 5. 已知边界（如实）

- **`ISR_CONTEXT_DETECT` 不声明**：RISC-V 端口未注册 `install_in_isr` 钩子，同一份 Adapter 不能对
  两端口都保证 ⇒ 按契约 `CriticalOps::in_isr()` 恒 `false`；Adapter 内部的 `WrongContext` 判定用
  `kernel::port::in_isr()`，在 RISC-V 上退化为不判定（ISR 中误调阻塞 API 不会被识别）。
- **`MEMORY` 不声明**（KestrelOS 无堆）；**`IPC_DELETE` 不声明**（内核队列只能 `close`）。
- 同步对象/队列槽位一次性（内核无删除/重建接口）；用尽 → `ResourceExhausted`。
- `reset_stats` 只清 Adapter 自己的"时间戳倒退"计数；内核计数器（队列统计、`hires::lost_sync`）无清零接口。
- `tasks()` 不列出已退役任务（与 `tasks_alive` 口径一致）；系统任务（idle 等）没有 OSAL 句柄。
- 超时按节拍向上取整：实际阻塞可比预算多不到一拍（OSAL `Timeout` 语义允许）。
- OSAL `stack_bytes` 是**最小值**：内核按 256/512/1024 字档位向上取整；RISC-V debug 构建需要更大栈
  （装配固件为此请求 4 KiB 档并设 `[profile.dev] opt-level = 1`，见 `conformance/README.md` §6）。
- 槽位分配后不回收的同步对象/队列**不检查**使用后释放（没有释放接口可用）。

## 6. 目录

| 路径 | 内容 |
| --- | --- |
| `Cargo.toml` | 独立 package：`kestrelos-adapter`（lib `kestrelos_adapter`），依赖 `kestrel-osal` + `kestrel`，feature `arm-qemu` / `riscv-qemu` 转发到 `kestrel` |
| `src/lib.rs` | crate 入口（`#![no_std]`）：模块声明、公共导出、编译期"实现全部 OSAL trait"断言 |
| `src/adapter.rs` | 唯一 `KestrelAdapter`、`CAPABILITIES`（含 `const` 依赖闭合断言）、`CriticalOps`、`conformance_audit()` |
| `src/resources.rs` | `SyncCell`（临界区单元）、`HandlePool<N>`（槽位 + generation）、`TaskTable`、静态内核对象池 |
| `src/task.rs` | `TaskOps` + 入口跳板 + 内核下标反查 |
| `src/time.rs` | `TimeOps` + 超时/节拍换算（`ticks_for`、`kernel_timeout`） |
| `src/sync.rs` | `SyncOps`（Mutex / Semaphore / Event） |
| `src/ipc.rs` | `IpcOps`（静态类型槽队列、首字长度编码、12 档位表） |
| `src/memory.rs` | `MemoryOps`（不声明 MEMORY） |
| `src/diagnostics.rs` | `DiagnosticsOps`（日志、系统统计、任务枚举） |
| `guide.md` | 设计文档：§7 目录/依赖方向、§11 能力声明与静态容量、实跑发现的问题 |
| `conformance/` | 装配 crate：把 OS + Adapter 链进固件并在 QEMU 实跑 Conformance（见其 `README.md`） |
| `evidence/` | 构建矩阵与 QEMU 实跑日志 |

## 7. 相关文档

- 契约规范：[`../OSAL/design.md`](../OSAL/design.md)、[`../OSAL/README.md`](../OSAL/README.md)
- Conformance 测试固件：[`conformance/README.md`](conformance/README.md)
- Adapter 设计：[`guide.md`](guide.md)
- 项目当前状态（SSOT）：[`../../STATUS.md`](../../STATUS.md)（§2 测试基线、§3 编译验收、§11 OSAL 进度）
