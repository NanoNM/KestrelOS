# Kernel 功能验收矩阵（Task 1）

> 数据来源：`src/kernel/` 模块清单、`docs/kernel-completion-plan.md`（K1–K17）、`src/selftest.rs`
> 的断言名（可对 `grep` 复核）。状态词：
> **已实现+断言** = 有代码且 QEMU/实机自测断言；**已实现（部分）** = 机制在但覆盖受限；
> **未实现** = 无代码；**不适用** = 与单核静态 RTOS 目标无关。
> 本轮**没有改动 Kernel**（上下文与新工作都落在存储/依赖/接口层），因此矩阵是**审计结论**，
> 不是新验证。最新已记录的实机基线：F407 release selftest 通过（见 `STATUS.md` §5），
> QEMU ARM/RISC-V 自测通过（见 `STATUS.md` §3/§4）。

## 1. 任务生命周期与调度

| 项 | 位置 | 状态 | 证据/说明 |
| --- | --- | --- | --- |
| 任务创建（静态栈池、按 `stack_words` 尺寸分级） | `runtime.rs`、`tasks.rs` | 已实现+断言 | `api.stack_size_classes`（200/400/1024→256/512/1024 字，占用位图 0x15）、`api.task_create_with_param` |
| 任务销毁（自删除） | `kernel/task.rs`、`sched.rs::exit_current` | 已实现+断言 | `api.task_delete_reuse`；退出时释放持有的内核互斥锁、调用 port `task_exit` 钩子（HAL 资源回收） |
| 销毁其它任务 | `sched.rs::terminate` | 已实现+断言 | `api.task_terminate_other`（K16） |
| 槽位/栈池复用（就地替换 TCB） | `kernel/task.rs::TaskTable::replace_at`、`sched.rs::vacant_slot` | 已实现+断言 | `api.task_delete_reuse` |
| 固定优先级抢占调度 | `kernel/sched.rs` | 已实现+断言 | `sched.priority_order`、`sched.wake_preempts_lower_priority` |
| 同优先级时间片轮转 | `kernel/sched.rs` | 已实现+断言 | `sched.round_robin_fairness`、`sched.time_slice_preempts` |
| 运行时改优先级（含继承重算） | `kernel/sched.rs::set_priority` | 已实现+断言 | `api.set_self_priority_preempts`（K2） |
| 周期延时（无漂移） | `tasks::delay_periodic`、`kernel/time.rs` | 已实现+断言 | `api.delay_periodic_no_drift`（K1）、`sched.delay_accuracy` |
| 任务统计（栈占用/容量/优先级/CPU 时间） | `kernel/task.rs`、`kernel/tickstat.rs` | 已实现+断言 | `api.task_stats_snapshot`、`api.task_cpu_time`（K11） |
| 任务通知 | `kernel/task.rs`（通知位） | 已实现+断言 | `api.task_notification`（K7） |
| EventGroup（FreeRTOS `xEventGroup*` 等价） | — | **未实现** | K7 只做了任务通知；事件位集合/多任务 AND 等待没有 API（用 Event/Semaphore 组合替代） |
| 死锁检测（持锁环） | — | **未实现** | `docs/known-issues.md` KI-002 剩余部分；只有递归锁检测与加锁超时 |

## 2. 上下文切换与架构端口

| 项 | 位置 | 状态 | 证据/说明 |
| --- | --- | --- | --- |
| PendSV 上下文切换（基本帧/扩展帧） | `arch/armv7m/switch.rs` | 已实现+断言 | `api.fpu_context_saved_on_switch`（K9/M8） |
| FPU 上下文（S16–S31 保存、EXC_RETURN 重建） | `arch/armv7m/switch.rs` | 已实现+断言 | 同上；RISC-V 无 FPU（软浮点） |
| SVC 系统调用入口 | `arch/armv7m/syscall.rs`、`kernel/syscall.rs` | 已实现+断言 | `m7.unprivileged_task_syscalls`、`m7.unprivileged_app_api` |
| RISC-V 端口（陷阱/切换/启动/串口自研） | `arch/riscv32/**` | 已实现+断言 | QEMU RISC-V 自测（`STATUS.md` §4）；按用户规则本轮未跑 |
| 异常处理：UsageFault/BusFault/HardFault 诊断 | `arch/armv7m/fault.rs` | 已实现+断言 | `neg-usage-fault` 负向用例（K14） |
| 每任务 MPU 栈护栏 | `arch/armv7m/mpu.rs` | 已实现+断言 | `m7.per_task_stack_guard`、`--neg mpu-guard` |
| 非特权任务（CONTROL.nPRIV） | `arch/armv7m/task.rs` | 已实现+断言（部分） | `m7.unprivileged_task_syscalls`；KI-001 仍有未完成切片 |
| 按任务多区域权限（数据区） | `arch/armv7m/mpu.rs` | 已实现（部分） | K17：每任务数据区 API 已落地（QEMU 断言记录），但缺完整权限策略/故障隔离分级 |
| 运行时栈溢出检测（栈底哨兵 + 快速失败） | `kernel/sched.rs::on_context_saved` | 已实现+断言 | `--neg stack-overflow`（K3） |

## 3. 同步、IPC 与资源生命周期

| 项 | 位置 | 状态 | 证据/说明 |
| --- | --- | --- | --- |
| Semaphore（计数、give/take、超时） | `kernel/sync.rs` | 已实现+断言 | `sync.semaphore_timeout`、`sync.semaphore_counting`、`sync.semaphore_give_wakes` |
| Mutex（互斥、优先级继承、传递移交） | `kernel/sync.rs` | 已实现+断言 | `sync.mutex_inherits_priority`、`sync.pi_prevents_inversion`、`sync.mutex_chained_inheritance`、`sync.mutex_handoff_releases_cleanly` |
| 递归 Mutex + 加锁超时 | `kernel/sync.rs` | 已实现+断言 | `api.recursive_mutex_and_lock_timeout`、`m34.lock_timeout` |
| 队列（满/空立即失败、阻塞、超时、关闭唤醒） | `kernel/ipc.rs` | 已实现+断言 | `ipc.full_returns_full_without_overwrite`、`ipc.blocking_receive_woken_by_sender`、`ipc.close_wakes_blocked_receiver`、`ipc.operations_on_closed_queue_fail` |
| 事件（Event）/等待注册表 | `kernel/event.rs`、`wait.rs`、`waitreg.rs` | 已实现+断言 | `api.event_group`（事件等待）、`ipc.isr_tick_events` |
| 邮箱 Message | `kernel/mailbox.rs` | 已实现+断言 | `api.mailbox` |
| IPC 关闭/资源回收语义 | `kernel/ipc.rs` | 已实现+断言 | `ipc.operations_on_closed_queue_fail` |
| 任务退出时的互斥锁代释放 | `kernel/sched.rs` + `sync::release_mutexes_owned_by` | 已实现（断言间接） | K5；由 `api.task_delete_reuse`/`api.task_terminate_other` 的统计覆盖，无独立断言名 |
| 优先级天花板协议 | — | **未实现** | KI-002 剩余；只有优先级继承 |
| 资源回收表（HAL 层资源随任务退出返还） | `hal/reclaim.rs` | 已实现+断言 | `m2.resource_lifecycle` |

## 4. 时间、节拍与低功耗

| 项 | 位置 | 状态 | 证据/说明 |
| --- | --- | --- | --- |
| 系统节拍（1 kHz，可配置） | `kernel/time.rs`、`arch/*/mod.rs` | 已实现+断言 | `kernel.tick_load_measured`、`sched.delay_accuracy` |
| 软件定时器（守护任务 + Timer API） | `kernel/timer.rs` | 已实现+断言 | `api.software_timer`（K6） |
| tickless idle（SysTick 重编程/补账） | `kernel/tickless.rs` | 已实现+断言 | `api.tickless_idle`（K10）；RISC-V 无 tickless（自动退化，不适用） |
| 节拍负载计量（tick load） | `kernel/tickstat.rs` | 已实现+断言 | `kernel.tick_load_measured`（K13） |
| 超时扫描减负（最早截止缓存） | `kernel/sched.rs` | 已实现+断言 | K15（QEMU 回归；实机 tickstat 复测待板子） |
| 绝对时间/挂钟 | — | **未实现** | 只有相对节拍（`ticks()`/`millis()`）；FAT32 时间戳据此为相对时间 |

## 5. 端口/平台契约与可观测性

| 项 | 位置 | 状态 | 证据/说明 |
| --- | --- | --- | --- |
| 端口函数指针契约（切换/临界区/ISR/退出钩子） | `kernel/port.rs` | 已实现+断言 | `port::is_installed` 等由平台启动路径覆盖；`./run.sh --check` 纯度检查 |
| 每核数据（单核） | `kernel/percpu.rs` | 已实现+断言 | `kernel.percpu_single_core` |
| 内核不变式快速失败（fail_fast） | `lib.rs::fail_fast` | 已实现+断言 | 各负向用例（`--neg recursive` 等） |
| 内核与架构/平台解耦纯度 | `run.sh --check` | 已实现（门禁） | `src/kernel/` 不含架构标识符；`src/platform/` 不含 `hal::`/`board::` 等 |
| 静态内存、无堆 | 全局 | 已实现 | `#![no_std]`，所有池/表静态；存储子系统同样无堆（`StaticCell` + `heapless`） |
| SMP / 多核 | — | **不适用** | 单核设计（`docs/architecture/multicore-constraints.md`） |
| 动态内存分配器 | — | **不适用（设计约束）** | 任务书 §三 明确不要求；第三方组件需无 `alloc`（见 `docs/dependency-selection.md`） |

## 6. 内核 API 的对外接入

| 项 | 状态 | 说明 |
| --- | --- | --- |
| `tasks` 门面（FreeRTOS 风格：`task_create`/`delay_ms`/`start_scheduler`…） | 已实现 | `src/tasks.rs`；`applications/` 只用门面 |
| `drivers` 只依赖 `hal` trait | 已实现（门禁） | `drivers/official/{jedec_id,bmp388,dps310}` |
| 外部 Cargo 应用只依赖公开模块 | 已实现（编译验证） | `examples/standalone-app/`（本轮新增，`cargo check` 通过） |
| 内核 API 文档 | 已有 | `docs/api` 分散在 `docs/architecture.md`、`docs/writing-a-task.md`、`docs/ipc.md`；未做 rustdoc 构建 |

## 7. 结论（不用"主观 100%"）

- 内核**机制完整度**：调度/时间/同步/IPC/资源生命周期/错误处理/保护域（栈护栏+非特权+数据区）
  都有代码与断言；**明确未实现**：EventGroup API、死锁检测、优先级天花板、绝对时间/挂钟、SMP。
- 尚未做的验证：本轮**没有**重跑任何内核回归（无内核改动）；上一次已记录结果仍有效，
  但"本轮构建后的实机回归"= `NOT VERIFIED`。
