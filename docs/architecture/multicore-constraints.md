# 多核架构约束（Multicore Constraints）—— M1/M2 只加约束，不实现 SMP

> 日期：2026-12-22（M1.1 Architecture Hardening）。状态：**规范约束 + 现状审计**。
> KestrelOS **目前是单核实现**：没有 SMP、没有核间中断（IPI）、没有每核调度器、没有跨核锁。
> 本文只规定"核心模块不得无必要地依赖单核全局状态、隐式执行上下文或不可扩展的同步机制"，
> 不新增 SMP 代码，也不把现有单核假设写成已解决。§4 审计表如实记录现状与差距。

## 1. 约束（normative）

M1/M2 允许单核实现，但下列模块在设计与评审时必须满足：

| # | 约束 | 含义（反例） |
| --- | --- | --- |
| C1 | **状态按核可实例化** | 调度器/时间/统计的状态应当是"每核一份"可参数化的结构或带显式 `cpu_id` 索引；不得把"全系统只有一份"当作永久前提（反例：直接把单个全局 `CURRENT` 写死为唯一任务指针且 API 不接受核参数）。单核实现可以只有 `N=1` 的实例。 |
| C2 | **不依赖隐式执行上下文** | 内核/HAL API 不得假定"调用者 = 唯一运行中的任务"或"当前核 = 0"；读取"当前任务/当前核"必须经显式访问器（`sched::current_index()`、未来的 `cpu::current()`），不得在业务逻辑里直接读全局并假设其唯一性。 |
| C3 | **同步机制可扩展** | 临界区必须封装在端口钩子后（`kernel::port::{irq_save,irq_restore}`），原子操作要说明内存序与适用范围；不得用"关本核中断"充当跨核互斥（反例：用单核 `irq_save/restore` 保护将被两核共享的数据）。跨核同步将来应落在可替换的自旋锁/ticket lock + 内存屏障上，而不是散落的 `compiler_fence`。 |
| C4 | **不假设单核全局唯一对象** | 全局 `static` 单例（时间计数、定时器槽、跟踪表、控制台缓冲等）须标注"单核假设"或改为每核/受锁结构；新增代码不得无说明地再加一个"全系统唯一"的可变全局。 |
| C5 | **中断模型可扩展** | 中断入口只做"最小搬运 + 通知"，不假设只有一个中断控制器/NVIC；核间唤醒将来经 IPI 抽象（🕓 未实现），现在不得把"设置 PendSV"当作通用跨核唤醒。 |
| C6 | **内存模型先写清楚** | 共享数据的可见性依赖的原子序/屏障必须可说明；DMA/缓存/MPU 属性假设（如 CCM 不可 DMA、M7 Cache 未启用）必须文档化——多核/多主设备下这些假设会失效。 |
| C7 | **不提前实现 SMP** | 以上约束只体现为接口形态/文档/审计，不在 M1/M2 引入 SMP 调度、核间锁或拓扑描述。 |

## 2. 按模块的约束（逐项）

| 模块 | 必须遵守 | 现状（单核）与差距（如实） |
| --- | --- | --- |
| **Scheduler** `src/kernel/sched.rs` | 状态（任务表/就绪位图/当前下标/计数）应是每核实例或显式索引；选择"最高优先级就绪任务"与"是否抢占"不得依赖全局唯一变量才能成立 | 现状：`static TASKS: TaskTable<MAX_TASKS>`、`static READY: AtomicU32`、`static CURRENT: AtomicUsize`、`static COUNT` 等**全局单例**（`src/kernel/sched.rs:65-75`），`current_index()` 无核参数；32 位就绪位图隐含 `MAX_TASKS ≤ 32` 单就绪集。❌ 单核假设未抽象；需在 SMP 前改为 `PerCpu<SchedState>`（C1/C2）。 |
| **Task** `src/kernel/task.rs`、`src/tasks.rs` | TCB/栈池分配不得假定全局唯一分配器而不可按核/加锁；任务的"当前执行核"应可查询而非隐含 | 现状：`Task` 结构含上下文/栈边界/优先级；`tasks.rs` 的 `SMALL_POOL/MEDIUM_POOL/LARGE_POOL`、`POOL_USED: AtomicUsize`、`IDLE_STACK` 是**全局静态**，`task_create` 分配无锁（靠单核临界区）。❌ 无每核分配器；迁移时需锁或每核池（C1/C4）。 |
| **Sync** `src/kernel/sync.rs`、`src/kernel/waitreg.rs` | 互斥量/信号量/等待队列的等待者位图与继承计算须能用跨核锁保护；不得把"关中断"当唯一并发屏障 | 现状：`Mutex/Semaphore/RecursiveMutex` 的等待位图用 `AtomicU32` + 临界区；`static TRACKED: [AtomicUsize; TRACKED_MUTEXES]` 全局；等待位图按任务下标（隐含单核任务表）。🟨 原子序多为 `Acquire/Release`，可作基础；但临界区=单核 `irq_save/restore`，不是跨核锁（C3）。 |
| **IPC** `src/kernel/ipc.rs` | 有界队列的读写指针/等待位图需可加跨核锁；全局队列（如 `TICK_EVENTS`）须标注单核或在每核复制 | 现状：`Queue<CAP,WORDS>` 静态对象（用户声明），内部 `AtomicU32`/位图；`pub static TICK_EVENTS: Queue<8,1>`、`TICK_DROPS` 为全局。🟨 结构可复用；并发保护仍是单核临界区（C3/C4）。 |
| **Interrupt** `src/arch/**`、`src/kernel/port.rs`、`src/hal/irq.rs` | 中断入口/退出、临界区、上下文切换必须经端口抽象；不得把"单核 NVIC + PendSV"语义泄漏进内核通用代码；核间唤醒需独立于本地 PendSV 的抽象 | 现状：`kernel::port` 用 `AtomicUsize` 存 6 个钩子（`TICK_*`、`SWITCH_HOOK`、`IRQ_SAVE/RESTORE_HOOK`）+ `CRITICAL_DEPTH`、`SWITCH_PENDING` 全局；`arch::armv7m` 的 `irq_save/restore` 关的是本核 `PRIMASK`；`nvic.rs` 只包一个 NVIC。❌ 无核间中断/多控制器抽象；`CRITICAL_DEPTH`/`SWITCH_PENDING` 是"每核"语义却存为全局（SMP 前必须按核）。 |
| **Timer** `src/kernel/time.rs`、`timer.rs`、`tickless.rs`、`tickstat.rs` | 节拍计数/定时器槽/下一到期时刻必须是每核或全局锁保护的可扩展结构；不得假定唯一节拍源 | 现状：`static TICK_COUNT: AtomicU32`、`TICKS_PER_SECOND`、`timer::SLOTS: [AtomicUsize; MAX_TIMERS]`、`DUE`、`SERVICE`、`SERVICE_STOP`、`tickless::{SUSPENDS,CREDITED,MAX_BULK,BULK_IN_FLIGHT}`、`tickstat::{SAMPLES,LAST_CYCLES,MAX_CYCLES,OVERRUNS,BUDGET_CYCLES}` 全为全局单例；SysTick 单节拍源、DWT CYCCNT 单核。❌ 需每核视角（C1/C4）。 |
| **Memory** `src/arch/{armv7m/mpu.rs,riscv32}`、`link/*`、`src/kernel/sched.rs`（栈/任务数据区） | 静态内存布局、MPU/PMP 区域、栈池不得假定单一地址空间/单一核的 MPU；DMA/缓存/共享内存属性须文档化 | 现状：F4 无 D-Cache（CCM 不可 DMA→`dma::in_ccm`）；H743 平台**未启用 Cache**；MPU 8/16 区域是本核寄存器、每任务栈/数据区按任务下标切换；无共享内存/核间内存协议。❌ SMP 需每核 MPU + IPI/共享内存设计，本次不做（C6/C7）。 |
| **Runtime** `src/runtime.rs`、`console.rs`、`rtt.rs`、`src/bin/*` | 启动编排须可扩展为"每核入口 + 主核初始化其余核"；控制台/自测等全局静态缓冲须标注单核或加锁 | 现状：`boot()` 单核顺序（横幅→`platform::current::init()`→`Board::take()`（仅 app）→模式分发）；`console.rs` 格式化缓冲、`rtt.rs` 上行缓冲、`selftest.rs` 测试缓冲为全局 `static`；无核启动/停靠（park）流程。❌ 未多核化（C7）。 |

## 3. 评审检查单（新代码/新 PR）

1. 新增的 `static` 变量是否真的需要"全系统唯一"？若是，在注释里写明单核假设（C4/C7）。
2. 读写"当前任务/当前核/节拍"是否走了访问器，还是直接读全局单例？后者在 SMP 下语义不清（C2）。
3. 临界区是否只用 `kernel::port::{irq_save,irq_restore}`？若这段数据将来会被另一核访问，标记 `// C3: single-core critical section`（C3）。
4. 原子操作是否有明确的内存序与"只防本核中断"的说明（C3/C6）？
5. 是否把 PendSV/本地软件中断当作唯一的延迟/唤醒机制（C5）？
6. 是否新增了假定单一 DMA 控制器/单一缓存/单地址空间可访问性的代码（C6）？

## 4. 结论

- **现状**：KestrelOS 的核心模块（Scheduler/Task/Sync/IPC/Interrupt/Timer/Memory/Runtime）**普遍依赖单核全局状态**（见 §2 的 `static` 清单），同步机制是"关本核中断 + 原子位图"，没有跨核互斥/IPI/每核实例。这是 M1/M2 单核阶段的已知局限，不是已解决项。
- **约束生效方式**：自 M1.1 起，新代码/评审按 §1、§3 执行；任何 SMP 工作必须先完成 C1/C2/C3 的抽象改造（每核调度状态、显式当前核、跨核锁）并单独立项，**不得**在现有单核全局上直接叠加第二个核。
- 关联：[architecture-spec.md](architecture-spec.md)（分层规范）、[resource-ownership.md](resource-ownership.md)（Board/HAL 资源所有权与跨核边界）、[../hal-landscape-chibios-freertos.md](../hal-landscape-chibios-freertos.md)（HAL 差距）。
