# OSAL Conformance 测试固件说明

本目录（`middleware/Kestrelos-adapter/conformance/`）是一个**装配 crate**：把
`kestrel`（OS）、`kestrel-osal`（契约）与 `kestrelos-adapter`（适配器）链接成可以在
QEMU 上运行的固件，在**真实的任务上下文**里执行 OSAL 一致性审计与一组功能检查。

它不是单元测试（宿主机 `cargo test` 无法跑 `no_std` + 内核调度），而是让
`Adapter → Kernel → 调度器 / 定时器 / 上下文切换` 整条链路真正跑起来。

```text
Middleware ──▶ kestrel-osal（契约）◀── kestrelos-adapter ──▶ kestrel（OS）
                                            ▲
                        本目录（装配 crate）─┘：只负责启动 + 调审计 + 断言
```

---

## 1. 文件构成

| 文件 | 作用 |
| --- | --- |
| `Cargo.toml` | package `kestrelos-adapter-conformance`；`[lib] name = "osal_conformance"`；两个 bin；feature `arm` / `riscv` 把平台/架构转发给 `kestrel`；`[profile.dev] opt-level = 1`（与根包一致，见 §6） |
| `build.rs` | 把仓库根 `link/qemu_mps2_an386/memory.x` 复制到 `OUT_DIR`，生成空的 `device.x`（中断向量由内核 `__INTERRUPTS` 提供），并把 `OUT_DIR` 与仓库根加入链接搜索路径（后者供 `-Tlink-riscv32.x` 使用） |
| `src/lib.rs` | 全部测试逻辑：`run()`（启动）、`check_entry`（测试任务）、`child_task`（被测的子任务）、`Tally` / `expect` 辅助 |
| `src/bin/arm.rs` | Cortex-M4 入口：`cortex_m_rt::entry` → `osal_conformance::run()` |
| `src/bin/riscv.rs` | RV32 入口：自带的 `_start`（设引导栈 → 清 `.bss` → `call rust_main`）→ `osal_conformance::run()` |
| `../evidence/` | 构建矩阵与 QEMU 实跑日志（`conformance-qemu-arm.log`、`conformance-qemu-riscv.log` 等） |

依赖方向仍是单向无环的：本 crate → `kestrel` + `kestrelos-adapter` → `kestrel-osal`；
根 package（OS）与本 crate 互不依赖，根包代码一行未改。

---

## 2. 启动流程（与仓库 `src/runtime.rs::boot` 同序）

`osal_conformance::run()`：

1. 打印横幅；
2. `kestrel::platform::current::init_with(&kestrel::board::CLOCK)` —— 注册内核端口钩子
   （`port::install` 的临界区/切换钩子）、配置并启动节拍定时器。**Adapter 的资源表依赖
   临界区钩子已安装**，所以必须在此之前完成；
3. `kestrel::runtime::spawn(0, "idle", 0, &IDLE_STACK, kestrel::runtime::idle_entry)` +
   `sched::set_idle(0)` —— 空闲任务；
4. `kestrel::runtime::spawn(1, "osal_check", 5, &CHECK_STACK, check_entry)` —— **测试任务**
   （用内核的 `runtime::spawn` 也就是内核自建的静态栈任务，**不是** OSAL 任务；这正好用来
   验证 `task_self()` 对非 Adapter 任务返回 `None`）；
5. `kestrel::runtime::start_scheduler()` —— 进入调度器，永不返回；最高优先级的
   `osal_check` 先运行。

> 为什么不直接调 `kestrel::runtime::boot()`：`boot()` 的运行模式（selftest/demo/app）由
> 根包的 feature 在编译期决定，我们不能在根包里加 feature 或改它的 bin（那会重新引入
> “根包依赖 Adapter”的循环）。所以本 crate 复刻 `boot()` 的**公开**初始化步骤，把
> “运行模式”替换成 OSAL 审计。

---

## 3. 测试如何执行

测试任务 `check_entry`（任务上下文，IRQ 开、调度器运行中）按顺序执行：

1. **Conformance 审计**：`kestrelos_adapter::adapter::conformance_audit()`，即
   `kestrel_osal::conformance::audit(&ADAPTER)`。返回值 `Report{checked, failed,
   failures}`；本固件把 `is_ok()` 计入 1 项检查，并逐行打印 `checked/failed` 与失败项名。
2. **73 项功能检查**：用 `Tally::check(name, cond)` 逐条 `PASS/FAIL`；断言涉及
   `Result` 的前置步骤用 `expect()`（失败打印 `FATAL <what>: <err>` 并以退出码 3 退出）。
3. **汇总**：`SUMMARY passed=N total=N`；全过打印 `RESULT PASS` 并
   `kestrel::console::exit(0)`，否则 `RESULT FAIL` + `exit(1)`。

退出码即结论：**0 = 全过；1 = 有检查失败；2 = 启动阶段 spawn 失败；3 = 前置步骤失败**。
QEMU 进程退出码就是固件 `console::exit(code)` 的值（ARM 走半主机 `SYS_EXIT`，RISC-V 走
syscon test-finisher）。

### 3.1 审计（`conformance::audit`）实际查了什么

在 KestrelOS Adapter 的能力声明下，它执行的检查项（日志里 `checked=7`）：

| # | 检查 | 本 Adapter 的结果 |
| --- | --- | --- |
| 1 | `Capabilities::MANDATORY` 齐全 | 通过 |
| 2 | 能力依赖闭合（`Capabilities::DEPENDENCIES`） | 通过 |
| 3 | 审计在任务上下文（`!in_isr()`） | 通过（`in_isr()` 恒 `false`，见 §5） |
| 4 | `now()` 连续两次不倒退 | 通过 |
| 5 | `resolution() > 0` | 通过 |
| 6 | 未声明 `MEMORY` ⇒ `alloc(16,4)` 返回 `NotSupported` | 通过（同时使 `alloc_failures` +1） |
| 7 | `capabilities()` 两次调用一致 | 通过（常量） |

`TASK` / `IPC` / `MUTEX` / `SEMAPHORE` / `EVENT` 已声明，因此审计**不会**去探测它们的
`*_create`（避免消耗对象池）；`TASK_EXTERNAL_DELETE`、`DIAG_TASKS` 已声明，不触发
“未声明时必须拒绝/返回 0”的探针。

可选审计的副作用：`alloc` 探测会推进 `alloc_failures`（固件在审计**之后**才检查该计数）。

### 3.2 功能检查清单（共 73 项）

| 分组（名称前缀） | 项数 | 覆盖内容 |
| --- | --- | --- |
| `conformance.` | 1 | `conformance.audit_ok` |
| `cap.` | 6 | 强制集齐全、依赖闭合、TASK/SYNC/IPC 及 `IPC_CLOSE`/`IPC_FROM_ISR`/`DIAG_*` 已声明、`MEMORY`/`IPC_DELETE`/`ISR_CONTEXT_DETECT` **未**声明 |
| `task.` | 13 | 见下 |
| `sync.`（Mutex 6 + Semaphore 8 + Event 7） | 21 | 见下 |
| `ipc.` | 18 | 见下 |
| `time.` | 4 | `resolution > 0`、`delay(3ms)`、延时后 `now()` 单调前进、`delay_until(过去时刻)` 立即 `Ok` |
| `memory.` | 3 | `alloc` → `NotSupported`、`stats` 容量为 0、`alloc_failures >= 1` |
| `critical.` | 2 | `in_isr()==false`、`critical(|| 42)==42` |
| `diag.` | 5 | `tasks_alive>=2`、对象计数（含 mutex/sem/event/queue）、`tasks()` 枚举到带句柄的任务（2 项）、`time_lost_sync` 可读 |

合计 **73** 项。

`sync.` 组细目：Mutex 6 项（加锁、同任务重入 → `Deadlock`、解锁、非持有者解锁 →
`PermissionDenied`、`try_lock` 再锁、再次解锁）；Semaphore 8 项（参数校验、`take`、计数归零、
空时 `WouldBlock`、两次 `give` 到上限、计数=上限、超上限 `WouldBlock`）；Event 7 项
（`set` 返回旧位图、`get`、`wait(Any, clear_on_exit)` 返回清除前位图、位已清、`wait(All,
NoWait)` → `WouldBlock`、`try_wait`、`clear` 返回旧位图）。

**Task 组（跨任务行为）**：父任务（`osal_check`，优先级 5）先用 OSAL 创建两个信号量，
再 `task_create("osal_child", child_task, 0, Priority::new(2), 4096)` 创建子任务——这走的是
Adapter 的**入口跳板**（`app_param` 标记 → `fn(usize)` → 返回即退出）。父任务随即阻塞在
`semaphore_take`，调度器切到子任务；子任务检查 `task_self().is_some()`（只有 Adapter
创建的任务才有句柄）并 `semaphore_give`，然后阻塞等待被删除。父任务醒来后依次断言：

- 子任务确实运行并唤醒了父任务；
- `task_priority` / `task_set_priority` 读改基础优先级；
- `task_info(child)` 返回的 `handle == Some(child)` 且 `name == "osal_child"`；
- 当前任务（内核自建）的 `task_self() == None`；
- `tasks(&mut buf)` 枚举到带 OSAL 句柄的任务；
- `task_delete(child) → Ok`，之后 `task_priority(child)` / `task_delete(child)` 都返回
  `InvalidHandle`（槽位回收 + generation 生效）；
- `stack_bytes = 0` 与超过上限的 `task_create` 返回 `InvalidParameter`；`task_yield` 成功。

**IPC 组**：`queue_create(2, 8)` → 向上取整到 `capacity=4`、`slot_bytes=12`；非法参数
（0 容量/0 槽长/超上限）→ `InvalidParameter`；长度编码往返（发 `b"hello"`、收 5 字节且
内容一致）；超长消息拒绝；空时 `TryReceive → WouldBlock`；接收缓冲区小于 `slot_bytes`
拒绝；填满 4 条后 `try_send → WouldBlock`、阻塞发送预算 1ms → `Timeout`；`queue_close`
之后 `send`/`receive` 都返回 `Closed`、`stats.closed == true`；`queue_delete` →
`NotSupported`（不声明 `IPC_DELETE`）。

---

## 4. 怎么构建与运行

在仓库根执行（`.cargo/config.toml` 已把默认目标设为 `thumbv7em-none-eabihf`）。

**ARM（Cortex-M4 / QEMU `mps2-an386`）**：

```powershell
cargo build --manifest-path middleware\Kestrelos-adapter\conformance\Cargo.toml --bin osal-conformance-arm
qemu-system-arm -M mps2-an386 -cpu cortex-m4 -nographic -monitor none `
  -semihosting-config enable=on,target=native `
  -kernel middleware\Kestrelos-adapter\conformance\target\thumbv7em-none-eabihf\debug\osal-conformance-arm
```

**RISC-V（RV32IMAC / QEMU `virt`）**：

```powershell
cargo build --manifest-path middleware\Kestrelos-adapter\conformance\Cargo.toml `
  --bin osal-conformance-riscv --target riscv32imac-unknown-none-elf `
  --no-default-features --features riscv
qemu-system-riscv32 -M virt -bios none -nographic -monitor none `
  -kernel middleware\Kestrelos-adapter\conformance\target\riscv32imac-unknown-none-elf\debug\osal-conformance-riscv
```

成功时最后几行：

```
[osal] audit checked=7 failed=0
...
[osal] SUMMARY passed=73 total=73
[osal] RESULT PASS
```

QEMU 进程退出码应为 0。

---

## 5. 设计决策与边界

- **不修改根包（OS）**：只使用 `kestrel` 的公开 API（`platform::current::init_with`、
  `runtime::spawn`、`kernel::sched::set_idle`、`console::exit`、`kprintln!`）。根包既
  不依赖 OSAL 也不依赖 Adapter，依赖图保持无环。
- **只测“能被机械断言的事实”**：审计检查能力声明的诚实性；功能检查断言返回值与
  `Closed`/`Timeout`/`WouldBlock`/`Deadlock`/`PermissionDenied` 等错误码。**不**测量
  优先级继承的实际时序、超时精度、tick 回绕（这些属于 Adapter 集成测试/实机自测范畴）。
- **`ISR_CONTEXT_DETECT` 不声明**：`in_isr()` 恒为 `false`（契约要求）；本固件在任务上下文
  运行，因此 ISR 里的 `WrongContext` 行为未被覆盖。
- **单实例**：`adapter::adapter()` 返回唯一 `&'static KestrelAdapter`（所有状态在静态池），
  测试里没有第二个实例。
- **资源上限**：Adapter 的槽位（任务 8、互斥锁/信号量/事件组各 8、队列 12）是静态的，
  本固件总共消耗 1 个任务槽位、2 个信号量槽位、1 个互斥锁、1 个事件组、1 个队列，远未
  耗尽；队列 `close` 后该槽位不可复用（内核无删除接口），这属于既定设计。

---

## 6. 为什么把栈调大 / 为什么 `opt-level = 1`

OSAL 的 `stack_bytes` 是**最小值**语义：Adapter 按 `ceil(bytes/4)` 折算成字交内核，内核
再按 256 / 512 / 1024 字三档**向上取整**（`small`×2、`medium`×2、`large`×3 栈池）。

在 RISC-V **debug** 构建（未优化）下，调用帧明显更大，实跑时观察到两次栈溢出
（内核 `stack_guard_intact` FAIL-FAST）：

1. 请求 512 B 的子任务落进 1 KiB 档位 → 用满 255/256 字（`osal_child`）；
2. 请求默认 4 KiB 的检查任务 → 用满 1023/1024 字（`osal_check`）。

因此：

- 子任务在固件里改为请求 **4096 B**（落到内核最大档 4 KiB）；
- 检查任务栈改为 `TaskStack<2048>`（8 KiB）；
- 本 crate 的 `[profile.dev]` 设 `opt-level = 1`，与仓库根的设置一致（根包此前已因同样
  原因调过），避免 dev 构建把栈用爆。

这些是**测试固件的配置选择**，不是 Adapter 的逻辑缺陷；它反映的事实是：Middleware 在
RISC-V debug 构建上应当给出足够的 `stack_bytes`（或构建时打开优化）。

---

## 7. 如何扩展

- **加一条检查**：在 `src/lib.rs` 的 `check_entry` 里用 `t.check("group.name", cond)`；
  需要跨任务行为时仿照 `child_task` + `StaticCell<Option<SemaphoreHandle>>` 的模式（父任
  务阻塞等待子任务给它发信号）。
- **加一个运行模式**：在 `Cargo.toml` 里加 feature 并转发 `kestrel` 的 arch/platform
  feature，再加一个 `src/bin/*.rs`（`required-features` 指定该 feature）。
- **留证据**：把 QEMU 输出重定向到 `../evidence/conformance-qemu-<arch>.log`（当前仓库
  里就是这么做的，见 `../evidence/`）。
