# KestrelOS OSAL（Operating System Abstraction Layer）

`kestrel-osal` 是 **Middleware 与具体 OS 之间的唯一接口契约**。本 crate 只定义契约与 OS 无关的
数据类型，**不含任何 OS 具体实现**；实现契约的是各 OS 的 Adapter（KestrelOS 的实现在
[`../Kestrelos-adapter/`](../Kestrelos-adapter/README.md)）。

```text
Middleware Core ──▶ kestrel-osal（本 crate，契约）◀── OS Adapter ──▶ OS / Kernel 公共接口
```

| 约束 | 现状 |
| --- | --- |
| 零依赖 | `[dependencies]` 恒为空（不绑定任何 OS / 生态 / 芯片） |
| `no_std` + 无堆 | 生产构建只有 `core`；不存在全局 allocator 假设 |
| 无泄露 | 句柄 / 错误 / 时间 / 统计都是 OSAL 自有类型，不出现指针、私有错误码、架构概念 |
| 能力诚实 | `Capabilities` 声明必须与运行期行为一致，由 `conformance::audit` 机械对账 |
| 契约版本 | `CONTRACT_MAJOR = 1`、`CONTRACT_MINOR = 1`（1 = 新增 `IPC_DELETE` 与能力依赖闭合规则） |

权威规范见 [`design.md`](design.md)；设计背景与职责边界见 [`guide.md`](guide.md)。

## 1. 契约内容

### 1.1 八个能力 trait + 聚合 trait

| Trait | 覆盖 | 关键语义 |
| --- | --- | --- |
| `CapabilityOps` | `capabilities()` | 本适配器支持哪些能力（运行期恒定） |
| `TaskOps` | 创建 / 删除 / 退出 / 当前任务 / 让出 / 读改优先级 | 入口 `fn(usize)`，**返回即结束** |
| `TimeOps` | `now` / `resolution` / `delay` / `delay_until` | `Instant` = `u64` 微秒、单调不减；`delay` 是必然等待、无超时 |
| `SyncOps` | Mutex / Semaphore / Event | 互斥锁有所有权、非递归；信号量 `0..=max`；事件组 32 位位图 |
| `IpcOps` | 定长槽 + 变长载荷队列 | 满不覆盖旧消息；超时 ⇒ 消息未写入/未取出 |
| `CriticalOps` | `critical(closure)` / `in_isr()` | 闭包形式（嵌套、返回值原样带出）；`in_isr` 不可信时恒 `false` |
| `MemoryOps` | `alloc` / `free` / `stats` | **默认不支持**（`MEMORY` 默认不声明） |
| `DiagnosticsOps` | 日志 / 系统统计 / 任务枚举与快照 | 无分配、不得阻塞；`tasks()` 是 O(任务数) 扫描 |

`Osal` 是以上八个 trait 的聚合（blanket impl）：任何同时实现它们的类型自动是 `Osal`，适配器
不需要写 `impl Osal for ... {}`。**Middleware 只需要认识 `Osal` 这一个名字**：

```rust
use kestrel_osal::{Osal, OsalError, Timeout};

fn middleware_core<O: Osal>(osal: &O) -> Result<(), OsalError> {
    let _ = osal.now();
    osal.delay(core::time::Duration::from_millis(1))
}
```

- 优先 **静态分发**（`O: Osal`）：零虚表、零额外 RAM；`TaskOps`（含 `-> !`）与 `CriticalOps`
  （含闭包）**只能**静态分发，因此 `Osal` 整体不承诺对象安全（部分子 trait 可 `&dyn`）。

### 1.2 统一错误、超时、时间、句柄

- **错误** [`OsalError`](src/error.rs)：`InvalidParameter`、`InvalidHandle`、`ResourceExhausted`、
  `Timeout`、`WouldBlock`、`Closed`、`NotSupported`、`WrongContext`、`PermissionDenied`、
  `Deadlock`、`Internal`。失败语义固定为"操作没有发生"（超时 ≠ 半完成）。
- **超时** [`Timeout`](src/timeout.rs) 是"等待预算"（不是硬上界）：
  `NoWait` / `Finite(Duration)` / `Forever`；`Finite(0)` 归一化为 `NoWait`；
  `to_ticks(hz)` 向**上取整**（正时长至少 1 拍、亚微秒余数不截断、`hz == 0` 对有限时长返回
  `InvalidParameter`、超过 `u32::MAX` 拍饱和）。重试只等**剩余**预算，不重置完整超时。
- **时间** [`Instant`](src/types.rs)：`u64` 微秒、单调不减（倒退时按"没走时间"处理，不产生巨大值）。
- **句柄** [`ObjectHandle`](src/types.rs)：`(index, generation)`，OSAL 自己的编号（不解释为内核
  地址/下标）。提供的 `HandleTable<N>` 是**参考实现**（固定容量、原子操作、释放时自增
  generation），适配器可以用也可以自己实现。

### 1.3 上下文（ISR）规则

- 阻塞类接口（延时、限时加锁/取令牌/等事件、阻塞收发、阻塞等待）只能在任务上下文；ISR 里必须
  返回 `WrongContext`，**不得**默默阻塞住中断。
- `time::now` / `resolution`、`critical`、`in_isr`、`semaphore_give`、`event_set` / `event_clear`、
  诊断读取在 ISR 中可用。
- 队列的 `try_send` / `try_receive` 只有声明了 `IPC_FROM_ISR` 才允许在 ISR 使用。
- `in_isr()` 不可信（未声明 `ISR_CONTEXT_DETECT`）时，Middleware **必须**自己保证 ISR 路径只调用
  非阻塞接口。

### 1.4 能力标志与依赖闭合

- 标志：`TASK`、`TIME_MONOTONIC`、`TIME_DELAY`、`CRITICAL`、`DIAG_LOG`（这五个构成
  `MANDATORY`）、`TASK_EXTERNAL_DELETE`、`TASK_PRIORITY_SET`、`MUTEX`、
  `MUTEX_PRIORITY_INHERITANCE`、`SEMAPHORE`、`EVENT`、`IPC`、`IPC_FROM_ISR`、`IPC_CLOSE`、
  `IPC_DELETE`、`MEMORY`、`DIAG_TASKS`、`DIAG_INTERNAL_TASKS`、`ATOMIC_U64`、`ISR_CONTEXT_DETECT`。
- 规则：声明了就必须可用（失败只能是参数/资源/超时类原因）；没声明就必须返回
  `NotSupported`（`DIAG_TASKS` 未声明时 `tasks()` 返回 0；`ISR_CONTEXT_DETECT` 未声明时
  `in_isr()` 恒 `false`）；`MANDATORY` 必须齐全；声明在运行期不变。
- **依赖闭合**：`Capabilities::DEPENDENCIES` 是唯一来源（`IPC_CLOSE` / `IPC_FROM_ISR` /
  `IPC_DELETE` → `IPC`；`MUTEX_PRIORITY_INHERITANCE` → `MUTEX`；`DIAG_INTERNAL_TASKS` →
  `DIAG_TASKS`；`TASK_PRIORITY_SET` / `TASK_EXTERNAL_DELETE` → `TASK`），
  `dependency_violations()` 报告违规、审计逐次检查。
- `IPC_CLOSE` 与 `IPC_DELETE` **互不蕴含**：静态队列 OS（如 KestrelOS）只能只声明前者。

### 1.5 一致性审计（`conformance::audit`）

`kestrel_osal::conformance::audit(&adapter)` 在**任务上下文**做只读对账（不改变对象数量、不阻塞）：
强制集齐全、能力依赖闭合、`!in_isr()`、`now()` 不倒退、`resolution() > 0`、`MEMORY` 双向诚实性
（声明 ⇒ `alloc` 不得 `NotSupported`；未声明 ⇒ 必须 `NotSupported`）、未声明的创建类能力必须返回
`NotSupported`、未声明 `TASK_EXTERNAL_DELETE` 时 `task_delete` 必须拒绝、未声明 `DIAG_TASKS` 时
`tasks()` 返回 0、`capabilities()` 两次调用一致。返回固定大小 `Report`（`checked/failed/failures`）。
**不检查**已声明能力的功能正确性（阻塞/超时/唤醒/优先级继承等属于集成测试与实机自测）。

## 2. 构建与测试

```powershell
# 宿主机单元 + 契约测试（非 QEMU、非实机；共 34 项：23 单元 + 11 契约，2 项 doctest 标记 ignore）
cargo test --manifest-path middleware\OSAL\Cargo.toml --target x86_64-pc-windows-gnu

# 固件目标编译（契约 crate 自身不依赖任何目标特性）
cargo check --manifest-path middleware\OSAL\Cargo.toml --target thumbv7em-none-eabihf
cargo check --manifest-path middleware\OSAL\Cargo.toml --target riscv32imac-unknown-none-elf
```

`tests/contract.rs` 里的 `MockOs` 是一个**测试用**的诚实适配器（`no_std` 兼容），用来证明契约
可满足、并演示每个能力的语义；它不是任何 OS 的实现。

## 3. 目录

| 路径 | 内容 |
| --- | --- |
| `src/lib.rs` | 契约摘要、`CONTRACT_MAJOR/MINOR`、`Osal` 聚合与 blanket impl |
| `src/types.rs` | `ObjectHandle`、强类型句柄、`HandleTable<N>`、`Instant`、`TaskState` |
| `src/error.rs` | `OsalError` |
| `src/timeout.rs` | `Timeout` 与 `to_ticks` 换算规则 |
| `src/priority.rs` | `Priority`（u8，数值越大越高） |
| `src/capabilities.rs` | `Capabilities` 标志、`MANDATORY`、`DEPENDENCIES`、`dependency_violations()` |
| `src/task.rs` / `time.rs` / `sync.rs` / `ipc.rs` / `critical.rs` / `memory.rs` / `diagnostics.rs` | 各能力 trait |
| `src/conformance.rs` | `conformance::audit` 与 `Report` |
| `tests/contract.rs` | `MockOs` + 集成测试（审计通过、依赖闭合、未声明能力的拒绝行为等） |
| `design.md` | **权威规范**（§4 语义、§6 能力矩阵与依赖闭合、§7 KestrelOS Adapter 映射计划、§10 未决问题） |
| `guide.md` | 契约设计指南（含 OSAL 职责边界） |

## 4. 不在本 crate 范围

- 任何具体 OS 的实现（→ `../Kestrelos-adapter/` 等 Adapter）。
- Kernel 依赖 OSAL / 契约进入 Kernel（依赖方向反向）。
- 动态内存分配器、动态注册、多 OS 运行时切换、通用 Backend 框架。
- Middleware 业务模块（M1–M5）。

## 5. 验证状态

- **宿主机**：23 单元 + 11 契约 = **34/34 通过**（`middleware/Kestrelos-adapter/evidence/osal-host-test.log`，
  绑定 `main` @ `807e7b7`）；契约 crate 两个固件目标 `cargo check` rc=0。
- **OS 级证据**：由 Adapter 的装配固件在 QEMU ARM / QEMU RISC-V 提供（见
  [`../Kestrelos-adapter/conformance/README.md`](../Kestrelos-adapter/conformance/README.md)），
  本 crate 自身只证明契约自洽。
