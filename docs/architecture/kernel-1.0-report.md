# KestrelOS Kernel 1.0 完整性报告（P1）

> 口径（任务书 §三）：内核完全自研；每一项标记 **COMPLETE / PARTIAL / DEFERRED / NOT_REQUIRED**，
> 不允许把未实现的能力标成 COMPLETE。状态基于**源码核查**（`src/kernel/`、`src/arch/`、
> `src/{runtime,tasks}.rs`）与本仓库已记录的历史自测断言；1.0 阶段**不跑实机**，
> 所以任何"实机通过"只作为历史证据引用，不当作本轮验证。
> 本轮**没有改动内核代码**（只修了一条过期的 KI 文档状态，见 §5）。

## 1. 内核机制清单（K1–K17，来自 `docs/kernel-completion-plan.md`）

| 项 | 内容 | 代码位置 | 自测断言（历史） | 1.0 定级 |
| --- | --- | --- | --- | --- |
| K1 | 周期延时 `delay_periodic`（`vTaskDelayUntil`） | `tasks.rs`、`kernel/time.rs` | `api.delay_periodic_no_drift` | **COMPLETE** |
| K2 | 运行时改优先级 | `kernel/sched.rs::set_priority` | `api.set_self_priority_preempts` | **COMPLETE** |
| K3 | 运行时栈溢出检测（哨兵 + 快速失败） | `kernel/sched.rs::on_context_saved` | 负向 `neg-stack-overflow` | **COMPLETE** |
| K4 | 每任务可配置栈大小与栈池弹性 | `runtime.rs`、`tasks.rs` | `api.stack_size_classes`、`api.task_create_with_param` | **COMPLETE** |
| K5 | 任务删除与槽位/栈池复用（自删除 + 删除其它任务见 K16） | `kernel/task.rs::replace_at`、`sched.rs::{exit_current,terminate}` | `api.task_delete_reuse`、`api.task_terminate_other` | **COMPLETE** |
| K6 | 软件定时器（守护任务 + Timer API） | `kernel/timer.rs` | `api.software_timer` | **COMPLETE** |
| K7 | 任务通知 / 事件组 | `kernel/task.rs`（通知位）、`kernel/event.rs`、`wait*.rs` | `api.task_notification`、`api.event_group`、`ipc.isr_tick_events` | **COMPLETE**（FreeRTOS `EventGroup` 语义的多任务 AND/OR 等待用 `Event`+等待注册表提供；若按"位集合事件组 API"口径则**没有同名 API**——见 §4 说明） |
| K8 | 互斥锁增强：递归 + 加锁超时（KI-002 部分） | `kernel/sync.rs::{Mutex,RecursiveMutex,lock_timeout}` | `api.recursive_mutex_and_lock_timeout`、`m34.lock_timeout` | **COMPLETE**（递归+超时）；死锁检测/优先级天花板 **DEFERRED** |
| K9 | FPU 上下文保存/恢复（ARM；RISC-V 无 FPU） | `arch/armv7m/switch.rs`、`arch/armv7m/{mod,task}.rs` | `api.fpu_context_saved_on_switch` | **COMPLETE**（ARM）；RISC-V 侧 **NOT_REQUIRED** |
| K10 | tickless idle（ARM SysTick；RISC-V 自动退化） | `kernel/tickless.rs` | `api.tickless_idle` | **COMPLETE**（ARM）；RISC-V **NOT_REQUIRED** |
| K11 | 运行时统计与可观测性 | `kernel/task.rs`、`kernel/tickstat.rs` | `api.task_stats_snapshot`、`api.task_cpu_time` | **COMPLETE** |
| K12 | 保护域补全：按任务 MPU 区域 + 故障隔离策略 | `arch/armv7m/mpu.rs`、`hal/stm32f4/mpu` 相关启动配置 | `m7.per_task_stack_guard`、`--neg mpu-guard` | **PARTIAL**（每任务栈护栏 + 数据区 API 已落地；完整权限策略/故障隔离分级未做） |
| K13 | 节拍负载计量与 debug 构建可用性（KI-031） | `kernel/tickstat.rs`、`Cargo.toml` `profile.dev.opt-level=1` | `kernel.tick_load_measured` | **COMPLETE** |
| K14 | 故障诊断处理器（UsageFault/BusFault/HardFault） | `arch/armv7m/fault.rs` | 负向 `neg-usage-fault` | **COMPLETE**（ARM） |
| K15 | 节拍热路径减负（最早截止缓存） | `kernel/sched.rs` | K15 回归（历史） | **COMPLETE** |
| K16 | 终止任意其它任务（KI-032） | `kernel/sched.rs::terminate` | `api.task_terminate_other` | **COMPLETE** |
| K17 | KI-001 切片：非特权应用创建 API + 每任务数据区（ARM） | `arch/armv7m/{task,mpu,syscall}.rs`、`kernel/syscall.rs` | `m7.unprivileged_task_syscalls`、`m7.unprivileged_app_api` | **PARTIAL**（切片已落；默认任务仍特权——KI-001 未闭） |

## 2. 任务书 §三 各子项核对

### 2.1 任务管理

| 子项 | 状态 | 依据 |
| --- | --- | --- |
| 创建 / 启动 | **COMPLETE** | `runtime.rs` 静态栈池 + 尺寸分级；`tasks::task_create*` |
| 挂起 / 恢复 | **COMPLETE** | `kernel/sched.rs` 状态机（`Ready/Running/Blocked/Suspended`）与 `tasks` 门面 |
| 删除（自删除 + 删除其它） | **COMPLETE** | `exit_current`/`terminate`；等待位图清理（KI-032 修复） |
| 状态机 | **COMPLETE** | `kernel/task.rs` `TaskState` + `sched.rs` 迁移点 |
| 优先级 + 时间片 | **COMPLETE** | `sched.rs` 固定优先级 + 同优先级轮转 |
| 栈分配 / 回收 / 边界检查 | **COMPLETE** | 静态栈池位图、栈底哨兵、可选 MPU 护栏（K3/K4/K12） |
| 上下文切换 | **COMPLETE** | `arch/armv7m/switch.rs`（含 FPU 帧）、`arch/riscv32/switch.rs` |
| 任务退出与资源清理 | **COMPLETE** | 互斥锁代释放（`release_mutexes_owned_by`）、HAL 回收表（`hal::reclaim`） |

### 2.2 调度器

| 子项 | 状态 | 依据 |
| --- | --- | --- |
| 优先级调度 | **COMPLETE** | `sched.rs` 就绪位图/最高优先级选择 |
| 同优先级策略 | **COMPLETE** | 时间片轮转（`sched.time_slice_preempts`） |
| 抢占调度 | **COMPLETE** | 唤醒即抢占低优先级（`sched.wake_preempts_lower_priority`） |
| 调度锁与临界区 | **COMPLETE** | `port::critical`（关中断）+ `sched` 锁入口 |
| 中断与调度器交互 | **COMPLETE** | `in_isr`/tick 钩子；ISR 事件断言 `ipc.isr_tick_events` |
| 调度状态一致性 | **PARTIAL** | 关键不变量有检查，但部分只在 debug 构建（KI-006） |

### 2.3 同步与 IPC

| 子项 | 状态 | 依据 |
| --- | --- | --- |
| Mutex（含优先级继承、传递移交） | **COMPLETE** | `sync.sync.mutex_*` 系列断言 |
| Semaphore | **COMPLETE** | `sync.semaphore_*` |
| Event / 等待注册表 | **COMPLETE** | `api.event_group`、`event.rs`、`waitreg.rs` |
| Queue | **COMPLETE** | `ipc.*`（满/空/阻塞/超时/关闭） |
| 任务通知 | **COMPLETE** | `api.task_notification` |
| 死锁风险处理 | **PARTIAL / DEFERRED** | 已做：递归锁检测、加锁超时、任务退出代释放；**未做**：持锁环检测（KI-002） |
| 优先级反转处理 | **PARTIAL** | 优先级继承（含链式）已实现；**未做**：优先级天花板、信号量/队列链上的 PI 传播（KI-004 属按 FreeRTOS 语义的设计边界） |
| 等待队列与超时处理 | **COMPLETE** | `wait.rs`/`waitreg.rs`，超时扫描 K15 |

### 2.4 时间管理

| 子项 | 状态 | 依据 |
| --- | --- | --- |
| Tick | **COMPLETE** | `kernel/time.rs` + 架构定时器（ARM SysTick / RISC-V mtime） |
| 系统时钟 | **COMPLETE**（相对时间） | `ticks()/millis()`；**绝对时间/挂钟未实现 → DEFERRED** |
| 软件定时器 | **COMPLETE** | `kernel/timer.rs` |
| 延时与超时 | **COMPLETE** | `delay_ms`/`delay_periodic`/`Timeout::Ticks` |
| 时间溢出处理 | **COMPLETE** | `wrapping_*` 比较与 deadline 换算（`kernel/wait.rs`） |

### 2.5 内核安全

| 子项 | 状态 | 依据 |
| --- | --- | --- |
| 原子操作 | **COMPLETE** | `Atomic*`（ARM/RISC-V 原生） |
| 并发安全 | **COMPLETE**（单核口径） | 临界区 + 位图 CAS；SMP **NOT_REQUIRED**（KI-011） |
| 内存生命周期 | **COMPLETE** | 静态生命周期、`!Copy` 句柄、回收表 |
| 栈溢出检测 | **COMPLETE** | 哨兵 + 负向测试；MPU 护栏可选 |
| 错误处理 | **COMPLETE** | `fail_fast` + 诊断打印；离线看门狗兜底 **DEFERRED**（KI-014） |
| release 模式安全不变式 | **PARTIAL** | KI-003（互斥递归）已修（`fail_fast` 始终生效）；其余 `debug_assert` 不变量见 KI-006 → **DEFERRED**（工程加固） |
| 中断上下文限制 | **COMPLETE** | `in_isr` 门禁 + IPC 的 ISR 安全路径 |

## 3. KI 逐项定级（只列 1.0 相关结论；全文见 `docs/known-issues.md`）

### 3.1 仍 OPEN / PARTIAL 的条目

| KI | 标题要点 | 1.0 定级 | 说明 |
| --- | --- | --- | --- |
| KI-001 | 任务默认特权、共享地址空间（保护域只落切片） | **PARTIAL** | 非特权 API/每任务数据区已落；完整保护域是后续里程碑。1.0 接受但如实记录 |
| KI-024 | MPU 违规只能整机停机，缺故障隔离分级 | **PARTIAL** | 非特权任务切片已能终止；特权/内核故障仍停机 |
| KI-002 | 无死锁检测、无优先级天花板 | **DEFERRED** | 已有加锁超时（推荐用法）；1.0 不实现环检测/天花板（历史决定） |
| KI-004 | 优先级继承只沿互斥锁链传播 | **DEFERRED**（设计边界） | 与 FreeRTOS 的"PI 只给 mutex"语义一致；已在文档写明"持锁后不要再阻塞在信号量/IPC 上" |
| KI-006 | 部分不变量只在 debug 构建检查 | **DEFERRED** | 工程加固项，逐条评审后再动（1.0 不阻塞） |
| KI-008 | 早期结论来自 QEMU，实机证据边界 | **PARTIAL**（已缓解） | 现已有多份实机日志（见 `STATUS.md` §2）；未验证项继续标 `NOT VERIFIED` |
| KI-010 | RISC-V 无独立陷阱栈/不嵌套 | **DEFERRED** | 第二 ISA 是功能验证端口，非 1.0 主目标 |
| KI-012 | 信号量溢出静默丢弃、无删除语义 | **DEFERRED** | 低危；改动会动 API 语义，1.0 不动 |
| KI-013 | 同优先级才轮转、无天花板 | **COMPLETE（行为已文档化）/ DEFERRED（能力）** | 固定优先级抢占 + 同优先级轮转是既定策略 |
| KI-014 | panic/不变量失败整机停机，无看门狗兜底 | **DEFERRED** | 硬件看门狗可在板级启用（F4 已有 IWDG 驱动） |
| KI-015 | 节拍量化（200 Hz QEMU 目标） | **NOT_REQUIRED** | 1 kHz 目标正常；QEMU 用 200 Hz 是刻意（1 kHz 会合并） |
| KI-016 | 默认不给任务装栈护栏 | **PARTIAL** | 可按任务启用（K12）；默认策略保持不变 |
| KI-030 | 应用任务池/启动约束（设计边界） | **DEFERRED** | 文档化约束，不影响内核机制完整性 |
| KI-031 | 节拍负载/饿死 | **COMPLETE**（已由 K13 + `profile.dev.opt-level=1` 修复并有实机证据） | §1 的表头仍写 OPEN，属登记文本过期；K13 状态见 §1 |
| KI-035 | QEMU ARM release 偶发少一条 ASSERT | **归档**（用户规则：虚拟机偶发可归档） | 不阻塞 1.0 |
| KI-037 | 实机取证脚本 IWDG 阶段瞬态失败 | **MITIGATED** | 工具链问题，非内核 |
| KI-009 | 只有两个 ISA 端口 | **NOT_REQUIRED** | 1.0 目标 ISA = ARMv7-M（主）+ RV32IMAC（第二 ISA） |
| KI-011 | 单核假设 | **NOT_REQUIRED** | 1.0 单核 |

### 3.2 已 FIXED（有代码与负向/回归证据）

KI-003（互斥递归：release 下始终 `fail_fast` + 负向 `recursive`）、KI-005、KI-007（FPU 上下文）、
KI-017（文档计数）、KI-018、KI-019–KI-023、KI-025–KI-029、KI-032（远程删除任务清理等待位图）、
KI-033（MPU RASR 属性）、KI-034（故障诊断处理器）、KI-036（F405 时钟 2× 根因）、KI-038（DMA 超时判定）、
KI-039（LittleFS 适配四缺陷，存储子系统）。
本轮复核：**KI-003 在 `src/kernel/sync.rs` 里已是 `if !self.recursive { fail_fast(...) }`（非 `debug_assert`）**，
`known-issues.md` §1 的旧条目仍写"未修复（OPEN）"——**已修正为指向 §2 的已修复条目**（见 §5）。

## 4. 与任务书项对照的**不声称**清单

1. **FreeRTOS EventGroup 同名 API**：内核提供 `Event`（等待注册表 + 事件等待）与任务通知，未提供
   "位集合 + 多任务 AND/OR 等待" 的 EventGroup 结构体 API（K7 记录）。本报告按"轻量同步能力"记为 COMPLETE，
   但**不声称**存在 EventGroup API。
2. **优先级天花板、死锁检测、绝对时间/挂钟、SMP、动态内存**：DEFERRED / NOT_REQUIRED，均未实现。
3. **release 下的全部不变量检查**：只做了最危险的互斥递归/非持有者解锁（KI-003）；其余为 debug-only（KI-006）。
4. **本轮未跑任何内核回归**（无内核改动）；上文所有断言/负向用例均为**历史记录**，1.0 阶段以编译验收为准。

## 5. 本次 P1 的文档修正

| 文件 | 修正 |
| --- | --- |
| `docs/known-issues.md` §1 KI-003 | 状态由"未修复（OPEN）"改为"已修复（见 §2）"；标题标注"历史记录：已修复"（源码早已是非 `debug_assert` 的 `fail_fast`，复核 `src/kernel/sync.rs`） |

## 6. 结论

- Kernel 1.0 的**机制矩阵完整**：任务生命周期/调度/IPC/时间/统计/故障诊断/保护域切片均有代码与历史断言。
- **没有把未实现项标成 COMPLETE**：K12/K17 为 PARTIAL；K8 的死锁检测与天花板、绝对时间、SMP、动态内存、
  EventGroup 同名 API 明列为 DEFERRED / NOT_REQUIRED / 不声称。
- 1.0 的内核口径是"**可维护、功能完整、边界清晰的单核 Rust RTOS**"：上述 DEFERRED 项不构成
  1.0 阻塞项，已在 `support-matrix.md` §1 与 `known-issues.md` 如实登记。
