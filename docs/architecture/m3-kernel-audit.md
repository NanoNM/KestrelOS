# M3-0 Kernel 成熟度审计（Kernel Maturity Audit）

> 日期：2026-12-23 ｜ 状态：审计结论 ｜ 基线：`refactor/architecture-m1` @ `4e9397e`
> 被测源码提交：`d6e98bb`（其后均为 docs/evidence 提交，不改变代码）。
> 证据来源：`docs/evidence/f405-release-selftest-57-m2-freeze-c66016d-2026-12-22.log`（F405 release **57/57**）、
> `docs/evidence/results.jsonl` 与 `STATUS.md`。
> 本审计只读代码与既有证据，不修改任何实现。

## 1. 方法与状态口径

对 `src/kernel/`、`src/arch/`、`src/tasks.rs`、`src/runtime.rs` 逐模块阅读，并核对 selftest 断言名、负向用例与 QEMU/RISC-V 结果。
状态词（M3 任务书定义）：

| 状态 | 含义 |
| --- | --- |
| 已实现且验证 | 有实机（F405/F407）断言通过，且断言覆盖该能力的主要路径 |
| 已实现未充分验证 | 代码存在，仅 QEMU / 仅局部断言 / 仅管理级验证 |
| 只有接口或框架 | 有类型或文档，没有可运行实现 |
| 未实现 | 仓库中不存在相应能力 |
| 存在架构风险 | 当前可运行，但固化单核/不可扩展假设或职责错位 |

## 2. 子系统审计表

| 子系统 | 状态 | 源码位置 | 验证证据（F405 57/57 断言名） | 缺口 / 风险 |
| --- | --- | --- | --- | --- |
| Task | 已实现且验证 | `src/kernel/task.rs`（TCB/状态）、`src/kernel/sched.rs`（登记/退出/终止）、`src/tasks.rs`（FreeRTOS 风格门面） | `api.task_create_with_param`、`api.task_delete_reuse`、`api.stack_size_classes`、`api.task_terminate_other`、`api.task_stats_snapshot` | 无 suspend/resume；任务栈池固定 7 块（2×1KiB + 2×2KiB + 3×4KiB）；`task_terminate` 仅释放已登记资源（best-effort） |
| Scheduler | 已实现且验证 | `src/kernel/sched.rs` | `sched.priority_order`、`sched.time_slice_preempts`、`sched.round_robin_fairness`、`sched.wake_preempts_lower_priority`、`api.set_self_priority_preempts` | `MAX_TASKS=19`、就绪位图 `u32` 是硬上限；调度器状态是全局单例（见 §4） |
| Context | 已实现且验证（ARM 实机）；RISC-V 仅 QEMU | `src/arch/armv7m/switch.rs`、`src/arch/armv7m/task.rs`、`src/arch/riscv32/switch.rs`、`src/arch/riscv32/task.rs` | `api.fpu_context_saved_on_switch`、`m7.unprivileged_task_syscalls`、`m7.fault_terminates_unprivileged_task` | RISC-V 无实机证据；tickless 仅 ARM 注册钩子 |
| Sync | 已实现且验证 | `src/kernel/sync.rs`（Semaphore / Mutex 优先级继承 / RecursiveMutex）；`src/kernel/waitreg.rs`（终止任务时摘等待位） | `sync.semaphore_timeout`、`sync.semaphore_give_wakes`、`sync.semaphore_counting`、`sync.mutex_inherits_priority`、`sync.pi_prevents_inversion`、`sync.mutex_handoff_releases_cleanly`、`sync.mutex_chained_inheritance`、`sync.mutex_chained_handoff_restores`、`api.recursive_mutex_and_lock_timeout` | **Event（事件组）未实现**；`notify_bits` 是任务通知，不等同于事件组；等待对象类型各自维护等待位图 |
| IPC | 已实现且验证（仅 Queue） | `src/kernel/ipc.rs`（固定容量环形队列、阻塞/超时/关闭、ISR 安全 `try_*`） | `ipc.full_returns_full_without_overwrite`、`ipc.empty_returns_empty`、`ipc.immediate_timeout`、`ipc.blocking_timeout_accuracy`、`ipc.blocking_receive_woken_by_sender`、`ipc.blocking_send_woken_by_receiver`、`ipc.isr_tick_events`、`ipc.close_wakes_blocked_receiver`、`ipc.operations_on_closed_queue_fail` | **Mailbox 未实现**；队列无优先级排序，无覆盖策略（满即 `Full`） |
| Timer / Time | 已实现且验证 | `src/kernel/time.rs`（tick）、`src/kernel/timer.rs`（软件定时器 + 守护任务）、`src/kernel/tickless.rs`、`src/kernel/tickstat.rs` | `api.software_timer`、`api.delay_periodic_no_drift`、`api.tickless_idle`、`kernel.tick_load_measured`、`sched.delay_accuracy` | tickless 只在支持重编程的端口生效（ARM），RISC-V 逐拍节拍；时间状态为全局单例 |
| Memory | 部分：静态栈池已实现且验证；**通用内存池/堆未实现** | `src/tasks.rs`（`SMALL/MEDIUM/LARGE_POOL`、`POOL_USED`、`APP_TASK_POOL=7`） | `api.stack_size_classes`、`api.task_delete_reuse` | 无块内存池 API、无动态分配（静态内存是既定设计）；任务栈池之外没有通用内存池原语 |
| Interrupt | 已实现且验证 | `src/kernel/port.rs`（函数指针钩子、`in_isr`、`task_exit`）、`src/arch/armv7m/irq.rs`（240 向量注册表）、`src/arch/armv7m/nvic.rs`、`src/hal/irq.rs` | `m2.irq_registry_and_exti`、`m7.gpio_alt_and_nvic`、`ipc.isr_tick_events`、`m7.fault_terminates_unprivileged_task` | 无核间中断（IPI）；`port` 的临界区深度/切换挂起是"每核"语义却为全局单例 |
| Exception | 已实现且验证 | `src/arch/armv7m/fault.rs`（FAIL-FAST）、`src/arch/armv7m/mpu.rs`（栈护栏/非特权） | 断言 `m7.fault_terminates_unprivileged_task`；负向用例 `usage-fault`、`mpu-guard`、`unpriv`、`stack-overflow`（`results.jsonl` + `docs/evidence/f405-neg-*.log`） | 无故障恢复/重启策略（FAIL-FAST 是既定设计，非缺陷） |
| SMP / AMP | **未实现；存在架构风险** | `docs/architecture/multicore-constraints.md` §2 审计表 | — | 调度器/时间/定时器/端口钩子/回收表全为全局单例，`current_index()` 无核参数，同步临界区是单核 `PRIMASK` 保存恢复 |

## 3. 未验证项（NOT VERIFIED）

- RISC-V 端口的上下文切换/异常处理只有 QEMU 证据（`qemu-riscv 32/32`，commit `8f1ec40`），无真实 RISC-V 硬件。
- H743 只有历史（M1/M2 之前）实机记录；M2 能力在 H743 上仅有编译证据。
- `api.tickless_idle` 的 ARM tickless 路径已在 F405 验证；RISC-V tickless 未实现。
- 任务终止的回收边界（best-effort，仅已登记独占 HAL 句柄）在 `m2.resource_lifecycle` 覆盖，但不含共享总线/mid-transaction 场景。

## 4. 架构风险与问题（供 M3-2 参考）

| 编号 | 问题 | 位置 | 影响 |
| --- | --- | --- | --- |
| K1 | 单核全局单例：`TASKS`/`READY`/`CURRENT`/`COUNT`、`TICK_COUNT`、`timer::SLOTS`、`port` 钩子、`POOL_USED` | `src/kernel/sched.rs:65-75`、`src/kernel/time.rs`、`src/kernel/port.rs`、`src/tasks.rs` | SMP/AMP 扩展前必须先做 PerCpu 抽象（M3-2） |
| K2 | 等待/唤醒/超时模型分散 | `sched::WaitKind`/`WakeReason`、`ipc` 等待位图、`sync` 等待位图、`waitreg` 表、`TRACKED_MUTEXES` | 新同步原语（Event/Mailbox）若照抄会再增一份等待逻辑；M3-2 需统一 |
| K3 | `MAX_TASKS=19`（u32 就绪位图） | `src/kernel/sched.rs:59` | 容量上限写死；不是当前缺陷，但属于扩展约束 |
| K4 | 事件组/Mailbox 缺口 | 无对应模块（全仓库 `EventGroup`/`Mailbox` 命中 0） | M3 §3.3 要求的同步与 IPC 五件套当前只有 Mutex/Semaphore/Queue |

## 5. 结论

Kernel 的 Task/Scheduler/Context(ARM)/Sync(Mutex+Semaphore)/IPC(Queue)/Timer/Interrupt/Exception 均已有 F405 实机断言证据，不是"看起来完成"。
M3-2 的主要工作不是重写，而是：**PerCpu 抽象（N=1，保持行为与 API 兼容）**、**统一等待/唤醒/超时模型**、**补 Event 与 Mailbox**。
Memory 按 M3 任务书**暂不实现静态块内存池**。
