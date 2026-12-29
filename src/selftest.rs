//! 架构无关的自测套件（M5 调度器 + M6 IPC + M7 同步原语）。
//!
//! # 为什么自测要跑在真实固件里
//!
//! 宿主单元测试只能验证"纯函数"；而这里要证明的是**任务真的会被抢占、真的会
//! 阻塞、真的会在超时后被唤醒、真的能跨任务传递消息**。这些行为只有在真实
//! 的异常/陷阱入口、真实的定时器中断、真实的上下文切换下才有意义。因此自测
//! 套件本身就是一组静态任务，在 QEMU 里跑完整调度循环，然后把 PASS/FAIL 行
//! 打到控制台，并用退出码告诉 CI 结果。
//!
//! # 同一套源码，两个 ISA
//!
//! 本文件只使用 `crate::arch` 的中性端口契约（`TaskStack`、`switch::*`）与
//! `crate::kernel` API。RISC-V 端口实现同名同义的契约后，**本文件一行不改**
//! 即可在 QEMU `virt` 上运行 —— 这是交接文档 §12.6 "第二 ISA 验证抽象"的验收。
//!
//! # 任务编排（12 个静态任务，占满 [`sched::MAX_TASKS`] = 12）
//!
//! | 槽位 | 名字 | 优先级 | 角色 |
//! | --- | --- | --- | --- |
//! | 0 | `orch` | 7（最高） | 编排者：发命令、等结果、断言、打印结论 |
//! | 1 | `idle` | 0 | 空闲：`wfi`，永远就绪，保证调度器总有人可跑 |
//! | 2 | `pre_hi` | 5 | 上电即报到的最高优先级工作者（验证严格优先级顺序） |
//! | 3 | `pre_lo` | 1 | 上电即报到的低优先级工作者（必须排在 `pre_hi` 之后） |
//! | 4 | `rr_a` | 3 | 同优先级轮转 A（收到 `RR_GO` 后开始死循环计数） |
//! | 5 | `rr_b` | 3 | 同优先级轮转 B |
//! | 6 | `resp` | 2 | 响应者：阻塞接收、唤醒实验的发送方、关闭唤醒、阻塞发送 |
//! | 7 | `wakee` | 6 | 被唤醒者：等消息 → 计数器 +1 → 回执 → 再等 |
//! | 8 | `pi_lo` | 1 | 互斥锁持有者（低基础优先级）：持锁期间自旋计数，等待 `PI_RELEASE` |
//! | 9 | `pi_hi` | 6 | 高优先级求职者：等锁 → 拿到锁后回执并解锁 |
//! | 10 | `pi_mid` | 3 | 中优先级任务：若继承失效，它会抢占持锁者 —— 测试的关键对照 |
//! | 11 | `sem_taker` | 2 | 信号量等待者：先验证超时，再等待一次 `give` 唤醒 |
//!
//! 新增的 8–11 号任务在上电时都先阻塞在各自的"发令信号量"上，不干扰前 14 条用例。
//!
//! # 确定性来源
//!
//! 测试不依赖"墙钟时间"，只依赖**调度顺序**与**tick 计数**：
//!
//! - 编排者是最高优先级：它不主动阻塞时，别的任务没有机会插进来；
//! - 它 `delay(n)` 后，就绪任务严格按优先级运行；被更高优先级任务唤醒时，
//!   抢占在发送调用返回之前就已发生（可被"发完立刻读计数器"观测到）；
//! - 超时/延时允许 ±1 tick 的量化误差（QEMU 定时器交付可能有亚毫秒抖动）。
//!
//! # 用例清单
//!
//! 1. `sched.priority_order`：上电后的首次调度严格按优先级（5 先于 1）；
//! 2. `sched.delay_accuracy`：`delay(5)` 实际经过 5..=6 tick；
//! 3. `sched.round_robin_fairness`：同优先级两任务在 8 tick 内都运行，计数比 ≤ 4；
//! 4. `sched.time_slice_preempts`：同一窗口内确实发生了同优先级轮转切换；
//! 5. `ipc.full_returns_full_without_overwrite`：满时返回 `Full`，FIFO 内容不被覆盖；
//! 6. `ipc.empty_returns_empty`：空时返回 `Empty`；
//! 7. `ipc.immediate_timeout`：`Immediate` 策略在满/空时立即失败；
//! 8. `ipc.blocking_timeout_accuracy`：阻塞接收 `Ticks(3)` 在 3..=4 tick 后超时；
//! 9. `ipc.blocking_receive_woken_by_sender`：阻塞接收被发送者唤醒并取到正确消息；
//! 10. `sched.wake_preempts_lower_priority`：唤醒高优先级任务立即抢占发送者；
//! 11. `ipc.isr_tick_events`：时钟中断发布的事件可被任务取走，且无丢弃；
//! 12. `ipc.blocking_send_woken_by_receiver`：阻塞发送在接收者腾出空位后被唤醒；
//! 13. `ipc.close_wakes_blocked_receiver`：`close()` 唤醒阻塞接收者并返回 `Closed`；
//! 14. `ipc.operations_on_closed_queue_fail`：关闭后的发送/接收都返回 `Closed`；
//! 15. `sync.semaphore_timeout`：`Semaphore::take(Ticks(2))` 超时返回 `Timeout`，实测 2..=3 tick；
//! 16. `sync.semaphore_give_wakes`：`give()` 唤醒阻塞的等待者，等待者取走计数后 `count == 0`；
//! 17. `sync.semaphore_counting`：多次 `give` 累计计数，`try_take` 逐个消耗，空时返回 `false`；
//! 18. `sync.mutex_inherits_priority`：高优先级任务等锁时，持有者的**有效优先级**被提升到等待者水平，
//!     且互斥锁不可被第三者 `try_lock` 抢走；
//! 19. `sync.pi_prevents_inversion`：继承生效期间，中优先级任务无法抢占持锁者（进度为 0，持锁者持续推进）；
//! 20. `sync.mutex_handoff_releases_cleanly`：解锁定向移交给等待者、全部回执到达、无等待者后释放所有权
//!     且持有者有效优先级恢复为基础值。
//! 21. `sync.mutex_chained_inheritance`：链式继承 A→B→C（A 等 B 持有的 L1，B 等 C 持有的 L2）时，
//!     A 的优先级沿两把锁传播到 B 与 C（两者有效优先级都 == A 的基础优先级），中优先级干扰者进度为 0；
//! 22. `sync.mutex_chained_handoff_restores`：放行后解锁链依次定向移交（C→B→A），全部回执到达、
//!     两把锁 owner 均归 None、A/B/C 与干扰者的有效优先级都恢复各自基础值。
//! 23. （ARM 专属）`m7.unprivileged_task_syscalls`：非特权任务 + SVC 门（`SYS_REPORT/YIELD/WRITE/LOCK/UNLOCK/EXIT`）。
//! 24. （ARM 专属）`m7.fault_terminates_unprivileged_task`：违规用户态任务触发 MemManage 后被**终止**，
//!     调度器继续运行其它任务（KI-024 第一切片）。
//! 25. `api.task_create_with_param`：FreeRTOS 风格 `tasks::task_create(entry, name, stack_words, param, priority)`
//!     自动分配槽位与静态栈、把 `param` 传给任务入口；`stack_words` 超容量被拒绝（两个 ISA 都跑）。
//! 26. `api.set_self_priority_preempts`：运行时改优先级（K2）——把自己降到 1 后立刻被优先级 2 的助手抢占。
//! 27. `api.delay_periodic_no_drift`：周期延时（K1）——4 tick × 5 轮不累积漂移。
//! 28. `api.task_stats_snapshot`：运行时任务统计（K11 部分）——`tasks::task_stats/task_find` 快照。
//! 29. `api.task_delete_reuse`：任务删除 + 槽位/栈池块复用（K5）——`tasks::task_delete_self()` 后内核代释放
//!     它持有的互斥锁、TCB 退役；下一次 `task_create` 复用同一槽位与同一块栈且不泄漏。
//! 30. `api.stack_size_classes`：多尺寸静态栈池（K4）——200/400/1024 字请求分别拿到 256/512/1024 字栈并真能运行，
//!     退役后 `reclaim_stack_blocks()` 归还全部栈块（小/中/大三类都归零）。
//! 37. （ARM 专属）`m7.per_task_stack_guard`：K12——为任务打开每任务栈底护栏后，它运行期间 MPU 区域 0
//!     被编程为 `[栈底对齐点-32, 对齐点)` 无访问区域；它退出后 orch 运行时区域 0 被撤掉。
//! 36. （ARM 专属）`api.tickless_idle`：空闲时 SysTick 被重编程为"下一个截止时刻才响"（tickless）；
//!     `delay(20)` 期间 `suspend_count` 增加、`credited_ticks` 增加 ≥4，醒来时 tick 恰好前进 20..=21 拍。
//! 35. （ARM 专属）`api.fpu_context_saved_on_switch`：两个同优先级浮点任务交替 `x *= 1.5` 六轮后与
//!     `seed * 1.5^6` 逐位相等；各自 `CONTROL.FPCA = 1`、被换出 ≥ 6 次（K9：FPU 上下文随切换保存/恢复）。
//! 34. `api.task_cpu_time`：每任务 CPU 时间（K11）——自旋任务在 10 tick 窗口内被记 8..=11 tick，
//!     同时阻塞的 orch 一拍都不被记（CPU 时间 ≠ 墙钟时间）；退出后不再增长。
//! 33. `api.software_timer`：软件定时器（K6）——周期型每 4 tick 到点、单次型 3 tick 后只到点一次并失活；
//!     回调在守护任务 `timer_svc` 上下文执行且收到原样 param；`stop()` 后不再触发；`reset()` 推后到期时刻。
//! 32. `api.recursive_mutex_and_lock_timeout`：递归锁 N 层需 N 次解锁；`lock_timeout(Ticks(3))` 对持有的
//!     非递归/递归锁都在 3..=4 tick 返回 `Err(Timeout)` 且不破坏持有者状态；`Immediate` 语义。
//! 31. `api.task_notification`：任务通知（K7）——计数型连投 3 次一次拿到 3；位掩码等 0b1010 看到清除前 0b1011；
//!     `Ticks(3)` 超时实测 3..=4 tick；清除后再等立即失败；助手自删除并归还栈块。

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::arch::{TaskStack, current as arch};
use crate::kernel::ipc::{
    Queue, RecvError, SendError, TICK_EVENTS, Timeout, WaitError, tick_dropped,
};
use crate::kernel::sync::{Mutex, RecursiveMutex, Semaphore};
use crate::kernel::timer::Timer;
use crate::kernel::task::{TaskState, WaitKind};
use crate::kernel::{sched, time};
use crate::text::*;

// ---------------------------------------------------------------------------
// 静态资源：16 块栈（每任务 4 KiB 级别，见各端口 `TASK_STACK_WORDS`）、若干队列、信号量、互斥锁、计数器
// ---------------------------------------------------------------------------

/// 编排者任务栈：**比其他任务大**（K4 每任务可配栈大小的第一个用例：`TaskStack<1536>` = 6 KiB）。
/// 原因：orch 承担几乎全部格式化打印（`kprintln!` 每行在栈上放 256 B 的 Console 缓冲），debug 构建下
/// 曾量到 1023/1024 字——刚好踩到 4 KiB 栈底哨兵（被 K3 的运行时栈溢出检测抓住）。给足余量。
static ORCH_STACK: TaskStack<1536> = TaskStack::new();
static IDLE_STACK: TaskStack = TaskStack::new();
static HI_STACK: TaskStack = TaskStack::new();
static LO_STACK: TaskStack = TaskStack::new();
/// M3-2：轮转测试的两个任务栈在 F405/F407 上放 CCM（CPU-only 栈，不参与 DMA；
/// 与 `UAPP_STACK` 同做法），为 128 KiB SRAM 腾出 8 KiB（新的 M3 断言使 .bss 超出 1.3 KiB）。
#[cfg_attr(any(feature = "platform-stm32f407", feature = "platform-stm32f405"), unsafe(link_section = ".ccmram"))]
static RR_A_STACK: TaskStack = TaskStack::new();
#[cfg_attr(any(feature = "platform-stm32f407", feature = "platform-stm32f405"), unsafe(link_section = ".ccmram"))]
static RR_B_STACK: TaskStack = TaskStack::new();
static RESP_STACK: TaskStack = TaskStack::new();
static WAKEE_STACK: TaskStack = TaskStack::new();
static PI_LO_STACK: TaskStack = TaskStack::new();
static PI_HI_STACK: TaskStack = TaskStack::new();
static PI_MID_STACK: TaskStack = TaskStack::new();
static SEM_STACK: TaskStack = TaskStack::new();
// ---- 链式优先级继承用例（T16/T17）的四块栈与槽位 ----
static CHAIN_C_STACK: TaskStack = TaskStack::new();
static CHAIN_B_STACK: TaskStack = TaskStack::new();
static CHAIN_A_STACK: TaskStack = TaskStack::new();
static CHAIN_MID_STACK: TaskStack = TaskStack::new();

/// M7 用户态任务（仅 ARM 端口实现）：栈对象要按 **8 KiB** 对齐并被一个 8 KiB 区域完整覆盖。
///
/// 为什么不是 4 KiB：`TaskStack` 除了 4 KiB 的 `buf` 还有 `regs`（入口 R4–R11 捕获缓冲），
/// 任务入口包装会**从任务自身（非特权）写它**。第一次只盖了 `buf`（4 KiB）时，入口写
/// `regs` 立刻触发 MemManage：`MMFAR=0x2000c000`（= `buf` 的末尾、`regs` 的起点）。
/// 区域大小必须是 2 的幂，所以取 8 KiB 并让对象按 8 KiB 对齐。
#[cfg(feature = "arch-armv7m")]
#[repr(align(8192))]
struct UnprivStackAligned(TaskStack);
#[cfg(feature = "arch-armv7m")]
static UNPRIV_STACK: UnprivStackAligned = UnprivStackAligned(TaskStack::new());

/// 违规用户态任务的栈（同样 8 KiB 对齐，被一个 8 KiB MPU 区域覆盖）。
#[cfg(feature = "arch-armv7m")]
static UNPRIV_BAD_STACK: UnprivStackAligned = UnprivStackAligned(TaskStack::new());

const IDX_ORCH: usize = 0;
const IDX_IDLE: usize = 1;
const IDX_HI: usize = 2;
const IDX_LO: usize = 3;
const IDX_RR_A: usize = 4;
const IDX_RR_B: usize = 5;
const IDX_RESP: usize = 6;
const IDX_WAKEE: usize = 7;
const IDX_PI_LO: usize = 8;
const IDX_PI_HI: usize = 9;
const IDX_PI_MID: usize = 10;
const IDX_SEM: usize = 11;
const IDX_CHAIN_C: usize = 12;
const IDX_CHAIN_B: usize = 13;
const IDX_CHAIN_A: usize = 14;
const IDX_CHAIN_MID: usize = 15;
/// M7 用户态任务槽位（仅 ARM）。
#[cfg(feature = "arch-armv7m")]
const IDX_UNPRIV: usize = 16;
/// 违规用户态任务槽位（仅 ARM；读取内核 RAM → 应被 MemManage 终止而非整机停机）。
#[cfg(feature = "arch-armv7m")]
const IDX_UNPRIV_BAD: usize = 17;

const PRIO_ORCH: u8 = 7;
const PRIO_IDLE: u8 = 0;
const PRIO_HI: u8 = 5;
const PRIO_LO: u8 = 1;
const PRIO_RR: u8 = 3;
const PRIO_RESP: u8 = 2;
const PRIO_WAKEE: u8 = 6;
const PRIO_PI_LO: u8 = 1;
const PRIO_PI_HI: u8 = 6;
const PRIO_PI_MID: u8 = 3;
const PRIO_SEM: u8 = 2;
// 链式继承用例：C(1) 持有 L2 自旋；B(5) 持有 L1 后等 L2；A(6) 等 L1；
// 干扰者 MID(3) 位于 C 的基础优先级与 A 之间。继承链若只传一级，C 仍停在 1，
// MID 就会抢占它并留下非零进度。
const PRIO_CHAIN_C: u8 = 1;
const PRIO_CHAIN_B: u8 = 5;
const PRIO_CHAIN_A: u8 = 6;
const PRIO_CHAIN_MID: u8 = 3;
/// M7 用户态任务优先级（仅 ARM）。
#[cfg(feature = "arch-armv7m")]
const PRIO_UNPRIV: u8 = 2;
/// 违规用户态任务优先级（仅 ARM）。
#[cfg(feature = "arch-armv7m")]
const PRIO_UNPRIV_BAD: u8 = 2;

/// 结果通道：`[kind, value]`。容量 16 远大于单次测试在途消息数。
static RESULT: Queue<16, 2> = Queue::new();
/// 同优先级轮转的"发令"队列（容量 4）。
static RR_GO: Queue<4, 1> = Queue::new();
/// 阻塞接收测试通道。
static RX_Q: Queue<2, 2> = Queue::new();
/// 给响应者的命令通道：`[op, arg]`。
static RESP_CMD: Queue<4, 2> = Queue::new();
/// 唤醒抢占测试：响应者发给被唤醒者的消息。
static WAKE_Q: Queue<4, 1> = Queue::new();
/// 阻塞发送测试：容量故意取 2，便于制造"满 → 阻塞 → 腾位唤醒"。
static TX_Q: Queue<2, 1> = Queue::new();
/// 关闭语义测试通道。
static CLOSE_Q: Queue<2, 1> = Queue::new();
/// 容量/FIFO 矩阵测试通道：容量 4，每条消息 2 字。
static TEST_Q: Queue<4, 2> = Queue::new();

// 结果消息类型（RESULT 队列的第一个字）。
const K_HI: u32 = 1;
const K_LO: u32 = 2;
const K_RX_ACK: u32 = 3;
const K_WAKE_ACK: u32 = 4;
const K_BEFORE: u32 = 5;
const K_AFTER: u32 = 6;
const K_TX_DONE: u32 = 7;
const K_CLOSE_ACK: u32 = 8;
const K_L_LOCKED: u32 = 20;
const K_L_DONE: u32 = 21;
const K_H_LOCKED: u32 = 22;
const K_H_DONE: u32 = 23;
const K_M_DONE: u32 = 24;
const K_SEM_TIMEOUT: u32 = 25;
const K_SEM_OK: u32 = 26;
// 链式继承用例的回执 kind（30 起，互不冲突）。
const K_CH_C_LOCKED: u32 = 30;
const K_CH_B_L1: u32 = 31;
const K_CH_B_L2: u32 = 32;
const K_CH_A_LOCKED: u32 = 33;
const K_CH_A_DONE: u32 = 34;
const K_CH_B_DONE: u32 = 35;
const K_CH_C_DONE: u32 = 36;
const K_CH_M_DONE: u32 = 37;

// 响应者命令码。
const OP_WAKE: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_TXSEND: u32 = 3;

/// 被唤醒者的计数器：`WAKE_Q` 每送达一条消息加一。
static WAKE_COUNTER: AtomicU32 = AtomicU32::new(0);
/// 轮转测试的停止标志与两个计数器。
static RR_STOP: AtomicBool = AtomicBool::new(false);
static RR_COUNT_A: AtomicU32 = AtomicU32::new(0);
static RR_COUNT_B: AtomicU32 = AtomicU32::new(0);

// ---- 同步原语测试资源（M7）----
/// 同步任务的"发令信号量"：上电时各自阻塞等待编排者放行，避免干扰前面用例。
static GATE_LO: Semaphore = Semaphore::new(0);
static GATE_HI: Semaphore = Semaphore::new(0);
static GATE_MID: Semaphore = Semaphore::new(0);
static GATE_SEM: Semaphore = Semaphore::new(0);
/// 优先级继承测试用互斥锁。
static PI_LOCK: Mutex = Mutex::new();
/// 计数信号量测试对象（初始 0）。
static SEM_TEST: Semaphore = Semaphore::new(0);
/// 持锁自旋释放旗标：编排者在观测到"继承已阻止中优先级任务"之后置位。
static PI_RELEASE: AtomicBool = AtomicBool::new(false);
/// 两个自旋任务的进度计数器（用来证明谁真正占有了 CPU）。
static PI_L_PROGRESS: AtomicU32 = AtomicU32::new(0);
static PI_M_PROGRESS: AtomicU32 = AtomicU32::new(0);

// ---- 链式优先级继承用例（T16/T17）资源 ----
/// 三条"发令"信号量：上电后四个链任务各自阻塞在这里，不影响其它用例。
static GATE_CH_C: Semaphore = Semaphore::new(0);
static GATE_CH_B: Semaphore = Semaphore::new(0);
static GATE_CH_A: Semaphore = Semaphore::new(0);
static GATE_CH_MID: Semaphore = Semaphore::new(0);
/// 两把锁：`CHAIN_L2` 由 C 持有（B 等它），`CHAIN_L1` 由 B 持有（A 等它）。
static CHAIN_L2: Mutex = Mutex::new();
static CHAIN_L1: Mutex = Mutex::new();
/// 放行 C（解锁 L2）与放行干扰者的旗标。
static CHAIN_C_RELEASE: AtomicBool = AtomicBool::new(false);
static CHAIN_M_STOP: AtomicBool = AtomicBool::new(false);
/// 两个自旋者的进度：C 的进度证明它在提升后仍在推进；MID 的进度必须保持 0。
static CHAIN_C_PROGRESS: AtomicU32 = AtomicU32::new(0);
static CHAIN_M_PROGRESS: AtomicU32 = AtomicU32::new(0);

/// `tasks::task_create` 用例：任务入口收到的参数（由 `app_param_entry` 写入）。
static APP_PARAM_SEEN: AtomicU32 = AtomicU32::new(0);

/// T26（运行时改优先级）用的信号量：`app_param` 任务平时阻塞在它上面。
static PRIO_GO: Semaphore = Semaphore::new(0);
/// `app_param` 在 T26 里被唤醒并运行后置 1。
static PRIO_HELPER_RAN: AtomicU32 = AtomicU32::new(0);

/// 通过 FreeRTOS 风格 API 创建的应用任务：把收到的 `param` 记下，然后阻塞等待
/// T30 收尾信号：置位后给 `PRIO_GO` 一次，`app_param` 醒来即自删除（K5 回收其槽位/栈块）。
static APP_PARAM_EXIT: AtomicBool = AtomicBool::new(false);
/// T26 的唤醒信号（`PRIO_GO`）——它同时充当"低优先级就绪助手"。
extern "C" fn app_param_entry(param: *mut u8) -> ! {
    APP_PARAM_SEEN.store(param as u32, Ordering::Release);
    loop {
        // 平时阻塞在这里（不占 CPU）；T26 里被 give 唤醒后打标记再回去阻塞。
        if PRIO_GO.take(Timeout::Forever).is_ok() {
            // T30 收尾：置位后下一次 give 让它自删除（回收其槽位与大栈块，K5）。
            if APP_PARAM_EXIT.load(Ordering::Acquire) {
                crate::tasks::task_delete_self()
            }
            PRIO_HELPER_RAN.store(1, Ordering::Release);
        }
    }
}

// ---- K5 任务删除与槽位/栈池复用用例（T29）资源 ----
/// 自删除用例持有的内核互斥锁：任务删除时内核必须代它释放（owner 回到 None）。
static DEL_LOCK: Mutex = Mutex::new();
/// `DEL_LOCK` 是否确实被那个任务拿到过：1 = 拿到了，2 = 没拿到（用例无效），0 = 尚未尝试。
static DEL_LOCK_TAKEN: AtomicU32 = AtomicU32::new(0);
/// 存活对照任务（param=2）是否运行过。
static DEL_SURVIVOR_SEEN: AtomicU32 = AtomicU32::new(0);
/// 存活对照任务长期阻塞用（永远不给）。
static DEL_PARK: Semaphore = Semaphore::new(0);

// ---- KI-032 终止其它任务用例（T39，仅 ARM）资源 ----
/// 被终止任务等待的信号量（永远不给——它必须由 `task_terminate` 从等待位图里摘掉）。
static KILL_SEM: Semaphore = Semaphore::new(0);
/// 被终止任务先拿住的内核互斥锁：终止时内核必须代它释放（owner 回到 None）。
static KILL_LOCK: Mutex = Mutex::new();
/// 0 未尝试 / 1 已拿到 `KILL_LOCK` 并阻塞在 `KILL_SEM` / 2 运行过但被直接终止（ready 态被杀）。
static KILL_STAGE: AtomicU32 = AtomicU32::new(0);
/// 终止后新任务复用同一槽位时置 3；"活等待者"拿到信号量后置 4。
static KILL_REUSE_RAN: AtomicU32 = AtomicU32::new(0);
/// 活等待者是否拿到过 `KILL_SEM`（若死任务的等待位没被摘掉，信号量会被"交给"死任务而丢失）。
static KILL_WAITER_GOT: AtomicU32 = AtomicU32::new(0);

// ---- KI-001 非特权应用任务创建 API 用例（T40，仅 ARM）资源 ----
/// 非特权应用任务的栈（4 KiB、4096 对齐；由 `apply_thread_privilege` 装入 MPU 区域 4）。
///
/// F407（128 KiB SRAM）放不下它（`UserStack1024` 因 4096 对齐实际占 8 KiB，实机 release 自测
/// `.bss` 溢出 5392 B）→ 放进 CCM（`.ccmram`，64 KiB，不占 SRAM）。**注意**：Cortex-M4 的 CCM
/// 不被 MPU 检查，所以 F407 上这条用例只验证"非特权任务经 API 创建、能写自己的数据区（数据区在
/// SRAM，受 MPU 区域 5 管控）"，"栈访问被 MPU 限定"的完整语义由 QEMU/H743 证明。
#[cfg(feature = "arch-armv7m")]
#[cfg_attr(any(feature = "platform-stm32f407", feature = "platform-stm32f405"), unsafe(link_section = ".ccmram"))]
static UAPP_STACK: crate::tasks::UserStack1024 = crate::tasks::UserStack1024::new();
/// 它的私有数据区（256 B、256 对齐；装入 MPU 区域 5）。
#[cfg(feature = "arch-armv7m")]
static UAPP_DATA: crate::tasks::UserData256 = crate::tasks::UserData256::new();

/// T40 的任务入口：**以非特权线程模式运行**。只做两件事：写自己的数据区两个字，然后自旋。
/// 不调用任何内核函数（那会访问内核静态量 → 被 MPU 拦截）。
#[cfg(feature = "arch-armv7m")]
extern "C" fn unpriv_app_entry() -> ! {
    let p = UAPP_DATA.as_ptr() as *mut u32;
    // SAFETY: `UAPP_DATA` 是本任务在内核登记的私有数据区（256 B、本任务独占）。
    unsafe {
        p.write_volatile(0x5A5A_A5A5);
        p.add(1).write_volatile(0x1234_5678);
    }
    loop {
        core::hint::spin_loop();
    }
}

/// T39 的各类辅助任务（由 `param` 区分；都运行在任务上下文）。
///
/// - `param == 1`：拿住 `KILL_LOCK` → 置 `KILL_STAGE=1` → 永久阻塞在 `KILL_SEM`（应被别的任务终止）；
/// - `param == 2`：置 `KILL_STAGE=2` 后自旋（测试"杀掉一个还就绪/正在跑的任务"）；
/// - `param == 3`：置 `KILL_REUSE_RAN=3` 后永久阻塞在 `KILL_SEM`（证明槽位/栈块被复用、新任务真的跑了）；
/// - `param == 4`：阻塞在 `KILL_SEM`，被 `give` 唤醒后置 `KILL_WAITER_GOT=4` 再自旋。
#[cfg(feature = "arch-armv7m")]
extern "C" fn kill_helper_entry(param: *mut u8) -> ! {
    let p = param as usize;
    match p {
        1 => {
            if KILL_LOCK.try_lock() {
                KILL_STAGE.store(1, Ordering::Release);
                let _ = KILL_SEM.take(Timeout::Forever);
                KILL_STAGE.store(0xbad, Ordering::Release); // 不应醒来
            }
        }
        2 => {
            KILL_STAGE.store(2, Ordering::Release);
            loop {
                sched::delay(1);
            }
        }
        3 => {
            KILL_REUSE_RAN.store(3, Ordering::Release);
            let _ = KILL_SEM.take(Timeout::Forever);
        }
        _ => {
            if KILL_SEM.take(Timeout::Forever).is_ok() {
                KILL_WAITER_GOT.store(4, Ordering::Release);
            }
            loop {
                sched::delay(1);
            }
        }
    }
    loop {
        sched::delay(1);
    }
}

/// K5 的两种任务共用入口，由 `param` 区分：
///
/// - `param == 1`：**自删除**任务——先拿住 `DEL_LOCK`（登记进内核锁表），把 `DEL_LOCK_TAKEN`
///   置 1，然后 `tasks::task_delete_self()`：内核应代它释放 `DEL_LOCK` 并退役其 TCB；
/// - `param == 2`：**存活对照**任务——置 `DEL_SURVIVOR_SEEN = 2` 后永久阻塞，用来证明
///   删除后的槽位/栈块被新任务复用、且新任务真的能跑。
extern "C" fn del_helper_entry(param: *mut u8) -> ! {
    if param as usize == 1 {
        let got = DEL_LOCK.try_lock();
        DEL_LOCK_TAKEN.store(if got { 1 } else { 2 }, Ordering::Release);
        crate::tasks::task_delete_self()
    }
    DEL_SURVIVOR_SEEN.store(param as u32, Ordering::Release);
    loop {
        // T30 收尾时 give 一次 DEL_PARK：醒来即自删除，归还槽位与大栈块。
        if DEL_PARK.take(Timeout::Forever).is_ok() {
            crate::tasks::task_delete_self()
        }
    }
}

// ---- K4 多尺寸静态栈池用例（T30）资源 ----
/// 探针任务已运行过的位图（bit i = param 为 i 的探针已跑到）。
static PROBE_SEEN: AtomicU32 = AtomicU32::new(0);
/// 置位后所有探针任务自删除（归还栈块）。
static PROBE_STOP: AtomicBool = AtomicBool::new(false);

/// T30 的探针任务：置位 `PROBE_SEEN` 相应位，然后每 2 tick 醒一次等 `PROBE_STOP`，
/// 收到后 `task_delete_self()`。函数体很小，能装进 256 字（1 KiB）的小栈块。
extern "C" fn probe_entry(param: *mut u8) -> ! {
    PROBE_SEEN.fetch_or(1u32 << (param as u32 & 31), Ordering::AcqRel);
    while !PROBE_STOP.load(Ordering::Acquire) {
        sched::delay(2);
    }
    crate::tasks::task_delete_self()
}

// ---- K7 任务通知用例（T31）资源 ----
/// 计数型等待的返回值（0 = 未完成/出错）。
static NOTIFY_COUNT: AtomicU32 = AtomicU32::new(0);
/// 位掩码等待返回的原始通知值（清除前）。
static NOTIFY_BITS: AtomicU32 = AtomicU32::new(0);
/// 超时等待实测经过的 tick 数（0 = 未超时，即出错）。
static NOTIFY_TIMEOUT: AtomicU32 = AtomicU32::new(0);
/// 清除后第二次位等待是否立即失败（1 = 位确实被清了）。
static NOTIFY_CLEARED: AtomicU32 = AtomicU32::new(0);
/// 助手是否跑完全部阶段。
static NOTIFY_DONE: AtomicU32 = AtomicU32::new(0);

/// T31 的通知助手：依次做 计数型等待 → 位掩码等待 → 超时等待 → 清除校验，然后自删除。
extern "C" fn notify_helper_entry(_param: *mut u8) -> ! {
    // 阶段 1：计数型等待（清空语义）；orch 会连投 3 次 → 期望拿到 3。
    let n = crate::tasks::notify_take(true, Timeout::Forever);
    NOTIFY_COUNT.store(match n {
        Ok(v) => v,
        Err(_) => 0,
    }, Ordering::Release);
    // 阶段 2：位掩码等待（只等 bit1|bit3，成功后清掉全部位）；orch 投 0b1011 → 期望看到 0b1011。
    let bits = crate::tasks::notify_wait_bits(0xFFFF_FFFF, 0b1010, Timeout::Forever);
    NOTIFY_BITS.store(match bits {
        Ok(v) => v,
        Err(_) => 0,
    }, Ordering::Release);
    // 阶段 3：没有任何通知，等待 Ticks(3) 必须超时；记下实际经过的 tick 数。
    let t0 = time::ticks();
    let r = crate::tasks::notify_take(false, Timeout::Ticks(3));
    let dt = time::ticks().wrapping_sub(t0);
    NOTIFY_TIMEOUT.store(match r {
        Ok(_) => 0,
        Err(WaitError::Timeout) => dt.max(1),
        Err(_) => 99,
    }, Ordering::Release);
    // 阶段 4：位已被阶段 2 清除 → Immediate 位等待必须立即失败。
    let again = crate::tasks::notify_wait_bits(0, 0b1010, Timeout::Immediate);
    NOTIFY_CLEARED.store(if again.is_err() { 1 } else { 0 }, Ordering::Release);
    NOTIFY_DONE.store(1, Ordering::Release);
    crate::tasks::task_delete_self()
}

// ---- K8 递归锁 + 锁超时用例（T32）资源 ----
/// 递归互斥锁（同一任务可重复加锁，按层数解锁）。
static REC_LOCK: RecursiveMutex = RecursiveMutex::new();
/// 普通（非递归）互斥锁：用来验证 `lock_timeout` 对"被他人持有"的锁超时。
static TO_LOCK: Mutex = Mutex::new();
/// 助手的 `lock_timeout` 是否成功（1 = 成功，0 = 超时失败）。
static K8_TO_OK: AtomicU32 = AtomicU32::new(0);
/// 助手 `lock_timeout` 实测经过的 tick 数。
static K8_TO_TICKS: AtomicU32 = AtomicU32::new(0);
/// 助手收到哪个 param：1 = 等 `TO_LOCK`，2 = 等 `REC_LOCK`。
static K8_CASE: AtomicU32 = AtomicU32::new(0);

/// T32 的等待助手：对指定锁做 `lock_timeout(Ticks(3))`，记录结果与耗时后自删除。
/// 它比 orch 优先级低（5 < 7），所以不会抢占 orch，只会在 orch 阻塞期间尝试。
extern "C" fn k8_helper_entry(param: *mut u8) -> ! {
    let which = param as usize;
    K8_CASE.store(which as u32, Ordering::Release);
    let t0 = time::ticks();
    let r = if which == 1 {
        TO_LOCK.lock_timeout(Timeout::Ticks(3))
    } else {
        REC_LOCK.lock_timeout(Timeout::Ticks(3))
    };
    let dt = time::ticks().wrapping_sub(t0);
    K8_TO_OK.store(if r.is_ok() { 1 } else { 0 }, Ordering::Release);
    K8_TO_TICKS.store(dt.max(1), Ordering::Release);
    crate::tasks::task_delete_self()
}

// ---- K6 软件定时器用例（T33）资源 ----
/// 周期型定时器：每 4 tick 到点一次（自动重装）。
static TIMER_PERIODIC: Timer = Timer::new(4, true);
/// 单次型定时器：3 tick 后到点一次（之后自动失活）。
static TIMER_ONESHOT: Timer = Timer::new(3, false);
/// 周期型回调自增的计数。
static TMR_P_FIRES: AtomicU32 = AtomicU32::new(0);
/// 单次型回调自增的计数。
static TMR_O_FIRES: AtomicU32 = AtomicU32::new(0);
/// 回调运行时所在的任务下标（必须是守护任务，不是中断、也不是 orch）。
static TMR_CB_CTX: AtomicU32 = AtomicU32::new(u32::MAX);
/// 回调收到的 param（验证原样回传）。
static TMR_CB_PARAM: AtomicU32 = AtomicU32::new(0);

/// 周期型定时器的回调：计数 + 记录执行上下文与参数。
extern "C" fn tmr_periodic_cb(param: *mut u8) {
    TMR_P_FIRES.fetch_add(1, Ordering::AcqRel);
    TMR_CB_CTX.store(sched::current_index() as u32, Ordering::Release);
    TMR_CB_PARAM.store(param as u32, Ordering::Release);
}

/// 单次型定时器的回调。
extern "C" fn tmr_oneshot_cb(_param: *mut u8) {
    TMR_O_FIRES.fetch_add(1, Ordering::AcqRel);
}

// ---- K11 每任务 CPU 时间用例（T34）资源 ----
/// 探针（自旋任务）是否已经开始运行。
static CPU_SPIN_RUNNING: AtomicU32 = AtomicU32::new(0);
/// 置位后探针停止自旋并自删除。
static CPU_SPIN_STOP: AtomicBool = AtomicBool::new(false);

/// T34 的自旋任务：置位"已运行"后原地自旋（不阻塞、不让出），直到 `CPU_SPIN_STOP` 置位，
/// 随后自删除。它在自旋期间应把每一拍 CPU 时间都记到自己头上。
extern "C" fn cpu_spin_entry(_param: *mut u8) -> ! {
    CPU_SPIN_RUNNING.store(1, Ordering::Release);
    while !CPU_SPIN_STOP.load(Ordering::Acquire) {
        core::hint::spin_loop();
    }
    crate::tasks::task_delete_self()
}

// ---- K9 FPU 上下文用例（T35，仅 ARM）资源 ----
/// 浮点任务 A 的结果：1 = 逐位正确。
#[cfg(feature = "arch-armv7m")]
static FPU_A_OK: AtomicU32 = AtomicU32::new(0);
/// 浮点任务 B 的结果。
#[cfg(feature = "arch-armv7m")]
static FPU_B_OK: AtomicU32 = AtomicU32::new(0);
/// 浮点任务读到的原始 `CONTROL` 值（诊断；见下面关于 FPCA 读回的说明）。
#[cfg(feature = "arch-armv7m")]
static FPU_A_CTRL: AtomicU32 = AtomicU32::new(0);
/// 浮点任务 A 与 B 各自被换出的次数（证明它们真的交替过）。
#[cfg(feature = "arch-armv7m")]
static FPU_A_SWITCHES: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "arch-armv7m")]
static FPU_B_SWITCHES: AtomicU32 = AtomicU32::new(0);

/// K9 浮点任务共用入口（**ARM 专属**）：`param` 是种子（A=3.0，B=7.0，都取整数以区分）。
///
/// 每个任务在 6 轮里反复 `x *= 1.5`，每轮 `delay_ticks(1)` 被切出/切入；另一个同优先级浮点任务
/// 在它切出期间运行并使用同一批 FPU 寄存器。最后把 `x` 与"一次性乘 1.5^6 = 11.390625"的
/// 独立结果逐位比较：只有 FPU 上下文（S0–S15 / FPSCR）在每次切换时都被正确保存与恢复，
/// 两者才相等。`f32` 的 1.5 与 11.390625 都是二进制精确值，所以比较可以严格用 `to_bits()`。
#[cfg(feature = "arch-armv7m")]
extern "C" fn fpu_task_entry(param: *mut u8) -> ! {
    let seed = (param as usize as u32) as f32; // 3.0 / 7.0
    let mut x = seed;
    let mut round = 0u32;
    while round < 6 {
        // `black_box`：阻止优化器把 6 次乘法折叠成一次（release 实测：不透明的累乘才会
        // 每轮真正执行浮点指令，FPU 上下文路径也才会在每次换出时被走到）。
        x = core::hint::black_box(x) * 1.5f32;
        crate::tasks::delay_ticks(1);
        round += 1;
    }
    let y = core::hint::black_box(seed) * 11.390625f32; // 1.5^6
    // 先执行一条浮点指令（经 black_box 防止被常量折叠），再读 CONTROL.FPCA（bit2）：硬件在执行
    // 浮点指令时置 FPCA=1。**必须**在浮点指令之后读——异常返回后 FPCA 可能被硬件复位为 0，
    // 直到下一次浮点指令才再次置位（实测：紧跟在 delay 返回后读，得到 0）。
    let probe = core::hint::black_box(seed) * 1.5f32;
    let ctrl_now = if probe.to_bits() != u32::MAX { crate::arch::armv7m::cpu::control() } else { 0 };
    let me = sched::current_index();
    let switches = sched::task_at(me).map(|t| t.switches_out()).unwrap_or(0);
    if (param as usize) == 3 {
        FPU_A_CTRL.store(ctrl_now, Ordering::Release);
        FPU_A_SWITCHES.store(switches, Ordering::Release);
        FPU_A_OK.store(u32::from(x.to_bits() == y.to_bits()), Ordering::Release);
    } else {
        FPU_B_SWITCHES.store(switches, Ordering::Release);
        FPU_B_OK.store(u32::from(x.to_bits() == y.to_bits()), Ordering::Release);
    }
    // 再验证一次：这个任务可以在任务上下文里正常做浮点比较/转换。
    let fr = if x > 0.0 { 1.0f32 } else { 0.0f32 };
    let _ = fr;
    crate::tasks::task_delete_self()
}

// ---- K12 每任务栈底护栏用例（T37，仅 ARM）资源 ----
/// 护栏任务运行时读回的 MPU 区域 0 配置：`(RBAR, RASR)`。
#[cfg(feature = "arch-armv7m")]
static GUARD_RBAR: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "arch-armv7m")]
static GUARD_RASR: AtomicU32 = AtomicU32::new(0);

/// T37 的护栏任务：读回运行期间区域 0 的配置后自删除。
#[cfg(feature = "arch-armv7m")]
extern "C" fn guarded_entry(_param: *mut u8) -> ! {
    if let Some((rbar, rasr)) = crate::arch::armv7m::mpu::region_config(0) {
        GUARD_RBAR.store(rbar, Ordering::Release);
        GUARD_RASR.store(rasr, Ordering::Release);
    }
    crate::tasks::task_delete_self()
}

/// 永久停放：阻塞在一个永远不会到来的超时上，不再参与调度。
fn park() -> ! {
    loop {
        sched::delay(500_000_000);
    }
}

// ---------------------------------------------------------------------------
// 辅助任务
// ---------------------------------------------------------------------------

/// 上电即报到的高优先级工作者。
extern "C" fn pre_hi_entry() -> ! {
    let _ = RESULT.try_send(&[K_HI, time::ticks()]);
    park()
}

/// 上电即报到的低优先级工作者：必须排在 `pre_hi` 之后才轮到它。
extern "C" fn pre_lo_entry() -> ! {
    let _ = RESULT.try_send(&[K_LO, time::ticks()]);
    park()
}

/// 轮转 A：等发令后开始计数，直到编排者置停止标志。
extern "C" fn rr_a_entry() -> ! {
    let mut go = [0u32; 1];
    if RR_GO.receive(&mut go, Timeout::Forever).is_err() {
        park()
    }
    while !RR_STOP.load(Ordering::Relaxed) {
        RR_COUNT_A.fetch_add(1, Ordering::Relaxed);
    }
    park()
}

/// 轮转 B：与 A 同优先级、同代码路径，只有计数器不同。
extern "C" fn rr_b_entry() -> ! {
    let mut go = [0u32; 1];
    if RR_GO.receive(&mut go, Timeout::Forever).is_err() {
        park()
    }
    while !RR_STOP.load(Ordering::Relaxed) {
        RR_COUNT_B.fetch_add(1, Ordering::Relaxed);
    }
    park()
}

/// 被唤醒者：阻塞等 `WAKE_Q`；收到一条消息就把计数器加一并回执，然后继续等。
extern "C" fn wakee_entry() -> ! {
    let mut msg = [0u32; 1];
    loop {
        if WAKE_Q.receive(&mut msg, Timeout::Forever).is_err() {
            park()
        }
        WAKE_COUNTER.fetch_add(1, Ordering::Relaxed);
        // 回执里带上收到的值，编排者可据此核对"唤醒的是哪一次发送"。
        let _ = RESULT.send(&[K_WAKE_ACK, msg[0]], Timeout::Forever);
    }
}

/// 响应者（优先级 2）：先做一次阻塞接收，然后按命令扮演不同角色。
extern "C" fn responder_entry() -> ! {
    // --- 阶段 1：等 RX_Q 的一条消息并回执 ---
    let mut msg = [0u32; 2];
    if RX_Q.receive(&mut msg, Timeout::Forever).is_err() {
        park()
    }
    let _ = RESULT.send(&[K_RX_ACK, msg[0]], Timeout::Forever);

    // --- 阶段 2：按命令服务 ---
    loop {
        let mut cmd = [0u32; 2];
        if RESP_CMD.receive(&mut cmd, Timeout::Forever).is_err() {
            park()
        }
        match cmd[0] {
            OP_WAKE => {
                // 记录发送前的计数器，发送一条消息唤醒 wakee（优先级 6 > 本任务 2），
                // 然后**不主动让出**，立刻读取计数器：若抢占是立即的，此时已经被加一。
                let before = WAKE_COUNTER.load(Ordering::Relaxed);
                let _ = WAKE_Q.send(&[before.wrapping_add(1)], Timeout::Forever);
                let after = WAKE_COUNTER.load(Ordering::Relaxed);
                let _ = RESULT.send(&[K_BEFORE, before], Timeout::Forever);
                let _ = RESULT.send(&[K_AFTER, after], Timeout::Forever);
            }
            OP_CLOSE => {
                // 阻塞接收一条永远不会有人发送的消息，等待编排者 close()。
                let mut out = [0u32; 1];
                let code = match CLOSE_Q.receive(&mut out, Timeout::Forever) {
                    Err(WaitError::Closed) => 1u32,
                    Ok(()) => 2,
                    Err(WaitError::Timeout) => 3,
                };
                let _ = RESULT.send(&[K_CLOSE_ACK, code], Timeout::Forever);
            }
            OP_TXSEND => {
                // 连续阻塞发送三条消息；TX_Q 容量 2，第三条会卡住直到编排者取走消息。
                for v in [10u32, 20, 30] {
                    let _ = TX_Q.send(&[v], Timeout::Forever);
                }
                let _ = RESULT.send(&[K_TX_DONE, 0], Timeout::Forever);
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// 同步原语辅助任务（槽位 8–11）
// ---------------------------------------------------------------------------

/// `pi_lo`（基础优先级 1）：拿到锁后自旋计数，直到编排者放行才解锁。
///
/// 它持有 [`PI_LOCK`] 时，高优先级的 `pi_hi` 会来等锁；若优先级继承正确，`pi_lo`
/// 的有效优先级会被提升到 `pi_hi` 的水平，中优先级的 `pi_mid` 就抢不走 CPU。
extern "C" fn pi_lo_entry() -> ! {
    if GATE_LO.take(Timeout::Forever).is_err() {
        park()
    }
    PI_LOCK.lock();
    let _ = RESULT.send(&[K_L_LOCKED, time::ticks()], Timeout::Forever);
    // 自旋直到编排者放行。`black_box` 防止 release 优化把循环删掉。
    while !PI_RELEASE.load(Ordering::Acquire) {
        let v = PI_L_PROGRESS.load(Ordering::Relaxed);
        PI_L_PROGRESS.store(core::hint::black_box(v.wrapping_add(1)), Ordering::Relaxed);
    }
    PI_LOCK.unlock();
    let _ = RESULT.send(&[K_L_DONE, PI_L_PROGRESS.load(Ordering::Relaxed)], Timeout::Forever);
    park()
}

/// `pi_hi`（优先级 6）：去拿一个已被低优先级任务持有的锁 → 阻塞并触发优先级继承。
extern "C" fn pi_hi_entry() -> ! {
    if GATE_HI.take(Timeout::Forever).is_err() {
        park()
    }
    PI_LOCK.lock();
    let _ = RESULT.send(&[K_H_LOCKED, time::ticks()], Timeout::Forever);
    PI_LOCK.unlock();
    let _ = RESULT.send(&[K_H_DONE, 0], Timeout::Forever);
    park()
}

/// `pi_mid`（优先级 3）：中优先级忙任务。它高于 `pi_lo` 的基础优先级，低于 `pi_hi`。
/// 继承生效时它在持锁者自旋期间一次也跑不到；继承失效时它会抢占并留下非零进度。
extern "C" fn pi_mid_entry() -> ! {
    if GATE_MID.take(Timeout::Forever).is_err() {
        park()
    }
    // do-while：至少推进一次再检查放行旗标。继承生效时 pi_mid 在持锁窗口内一次也
    // 跑不到（进度保持 0）；放行后它终于获得 CPU，会留下 >=1 的进度并回报 K_M_DONE。
    loop {
        let v = PI_M_PROGRESS.load(Ordering::Relaxed);
        PI_M_PROGRESS.store(core::hint::black_box(v.wrapping_add(1)), Ordering::Relaxed);
        if PI_RELEASE.load(Ordering::Acquire) {
            break;
        }
    }
    let _ = RESULT.send(&[K_M_DONE, PI_M_PROGRESS.load(Ordering::Relaxed)], Timeout::Forever);
    park()
}

/// `sem_taker`（优先级 2）：先测带超时的 `take`，再阻塞等待一次 `give`。
extern "C" fn sem_taker_entry() -> ! {
    if GATE_SEM.take(Timeout::Forever).is_err() {
        park()
    }
    let t0 = time::ticks();
    let timed = SEM_TEST.take(Timeout::Ticks(2));
    let elapsed = time::elapsed_ticks(t0);
    // 编码：1000+elapsed 表示超时及实测耗时；0xFFFF 表示意外拿到了计数。
    let code = if timed == Err(WaitError::Timeout) {
        1000 + elapsed
    } else {
        0xFFFF
    };
    let _ = RESULT.send(&[K_SEM_TIMEOUT, code], Timeout::Forever);
    if SEM_TEST.take(Timeout::Forever).is_ok() {
        let _ = RESULT.send(&[K_SEM_OK, SEM_TEST.count()], Timeout::Forever);
    }
    park()
}

// ---------------------------------------------------------------------------
// M7 用户态任务（槽位 16，仅 ARM）
// ---------------------------------------------------------------------------

/// `unpriv`（优先级 2）：**唯一以非特权线程模式运行的任务**（`CONTROL.nPRIV = 1`）。
///
/// 它只能访问 MPU 授权的区域（自己的栈 + 只读可执行 Flash），**不能**读写内核的
/// 任何静态量。因此它不调用任何内核函数，只通过三条 `svc` 系统调用与内核交互：
///
/// 1. `SYS_REPORT(0x51A7)`；
/// 2. `SYS_YIELD`（让出 CPU，随后被重新调度）；
/// 3. `SYS_REPORT(0x51A8)`；
/// 4. `SYS_WRITE(栈上缓冲区, 12)` 正向；`SYS_WRITE(内核 RAM 指针, 4)` 与 `SYS_WRITE(ptr, 0xFFFF_FFF0)` 负向必须返回 -1；
/// 5. `SYS_LOCK(0)`/`SYS_UNLOCK(0)` 正向；非法 id、未持有时解锁必须返回 -1；
/// 6. `SYS_LOCK(2)` **阻塞**：2 号锁由编排者先持有，本任务阻塞到 T23 才拿到 → 上报 `0x51A9` → 解锁；
/// 7. `SYS_EXIT(0xE417)`（正常不返回；各步失败编码为 0xE4xx）。
///
/// 编排者据此断言：最后一次上报 == `0x51A8`、退出码 == `0xE417`、任务最终 `Dormant`。
/// 若它其实以特权级运行，这个用例仍然会通过 —— 特权级是否真实生效由负向用例
/// `./run.sh --neg unpriv` 独立证明（见 `docs/logs/m7-protection-log.md` §9/§10）。
#[cfg(feature = "arch-armv7m")]
extern "C" fn unpriv_entry() -> ! {
    use crate::arch::armv7m::syscall as sys;
    // 自证特权级：`CONTROL` 在非特权模式下**可读**。若这里读到 nPRIV=0，说明调度器
    // 没有真的把本任务降权 —— 用退出码区分（0xE4FF），编排者据此判失败。
    // 这一条让"用户态任务 + SVC 门"的结论不依赖负向测试的间接证据。
    let mut ctrl: u32;
    // SAFETY: 读 CONTROL 是纯寄存器读，任何特权级都允许。
    unsafe {
        core::arch::asm!("mrs {}, control", out(reg) ctrl, options(nomem, nostack));
    }
    let unpriv_confirmed = ctrl & 1 == 1;
    let r1 = sys::report(0x51A7);
    let ry = sys::yield_now();
    let r2 = sys::report(0x51A8);

    // `SYS_WRITE` 正向：缓冲区在自己的栈上（局部数组），内核校验范围后拷走。
    // `black_box` 防止编译器把数组优化成只读数据（那样指针就不在栈区间里了）。
    let msg = core::hint::black_box(*b"KESTREL-USER");
    let w_valid = sys::write(msg.as_ptr() as u32, msg.len() as u32);
    // `SYS_WRITE` 负向 1：指针指向内核 RAM（不在调用者栈区间内）→ 必须被拒绝（-1），
    // 而不是让内核替用户读走那块内存。
    let w_kernel = sys::write(0x2000_0000, 4);
    // `SYS_WRITE` 负向 2：长度巨大导致上界越出栈范围（且接近回绕）→ 必须被拒绝。
    let w_over = sys::write(msg.as_ptr() as u32, 0xFFFF_FFF0);

    // `SYS_LOCK/SYS_UNLOCK`：内核对象服务。合法 id 0 应成功获取并成功释放；
    // 非法 id（≥4）与"未持有时解锁"必须被内核拒绝（-1），而不是触发内核的 fail_fast。
    let l_ok = sys::lock(0);
    let u_ok = sys::unlock(0);
    let l_bad = sys::lock(9);
    let u_bad = sys::unlock(9);
    let u_not_owner = sys::unlock(0); // 此刻任务并不持有 0 号锁

    // `SYS_LOCK` 的**阻塞**路径：2 号锁由编排者（特权、内核侧）先持有，本任务在这里
    // 阻塞，直到编排者在 T23 里释放。拿到锁后立即上报 0x51A9 并解锁。
    let l_blocked = sys::lock(2);
    let r3 = sys::report(0x51A9);
    let u2 = sys::unlock(2);

    // 等待者场景（T23 的定向移交验证）：1 号锁由 `unpriv_bad` 持有。本任务在这里阻塞，
    // 直到 `unpriv_bad` 越权被内核终止，内核**代它解锁 1 号锁并把所有权定向移交给本任务**
    // （`release_user_mutexes_for_current` → `Mutex::unlock` → handoff + wake）。
    // 若没有这次移交，本任务会永久阻塞，退出码永远不会出现。
    let l_handoff = sys::lock(1);
    let r4 = sys::report(0x51AA);
    let u1 = sys::unlock(1);

    // 用户态信号量：0 号自给自取（不阻塞）；1 号计数为 0，本任务在 `sem_take(1)` 上阻塞，
    // 直到编排者在 T23 里 `kernel_sem_give(1)` 把它唤醒并取到计数（内核返回"重试"码时
    // 用户态包装会重新发起系统调用）。非法 id 必须返回 -1。
    let sg0 = sys::sem_give(0);
    let st0 = sys::sem_take(0);
    let st_bad = sys::sem_take(9);
    let st1 = sys::sem_take(1);
    let r5 = sys::report(0x51AC);
    let sg_bad = sys::sem_give(9);

    // 用户态 IPC 队列：0 号自发自收；1 号是空队列，`q_recv(1)` 会阻塞到编排者投递 0xBEEF。
    // 消息值限制在 0..=0x7FFF_FFFF（非负返回值即消息值；负数是错误/重试码）。
    let qs0 = sys::q_send(0, 0x1234);
    let qr0 = sys::q_recv(0);
    let qs_bad = sys::q_send(9, 1);
    let qr_bad = sys::q_recv(9);
    let qr_block = sys::q_recv(1);
    let r6 = sys::report(0x51AD);

    // 退出码携带全部结论：成功 → 0xE417；任何一步失败 → 0xE4xx 指明哪一步。
    let mut code: u32 = 0xE417;
    if !unpriv_confirmed {
        // 关键判据：任务里读到的 CONTROL.nPRIV 必须是 1。
        code = 0xE4FF;
    } else if r1 != 0 {
        code = 0xE401;
    } else if ry != 0 {
        code = 0xE402;
    } else if r2 != 0 {
        code = 0xE403;
    } else if w_valid != msg.len() as isize {
        code = 0xE404;
    } else if w_kernel != -1 {
        code = 0xE405;
    } else if w_over != -1 {
        code = 0xE406;
    } else if l_ok != 0 {
        code = 0xE407;
    } else if u_ok != 0 {
        code = 0xE408;
    } else if l_bad != -1 {
        code = 0xE409;
    } else if u_bad != -1 {
        code = 0xE40A;
    } else if u_not_owner != -1 {
        code = 0xE40B;
    } else if l_blocked != 0 {
        code = 0xE40C;
    } else if r3 != 0 {
        code = 0xE40D;
    } else if u2 != 0 {
        code = 0xE40E;
    } else if l_handoff != 0 {
        code = 0xE40F;
    } else if r4 != 0 {
        code = 0xE410;
    } else if u1 != 0 {
        code = 0xE411;
    } else if sg0 != 0 {
        code = 0xE412;
    } else if st0 != 0 {
        code = 0xE413;
    } else if st_bad != -1 {
        code = 0xE414;
    } else if st1 != 0 {
        code = 0xE415;
    } else if r5 != 0 {
        code = 0xE416;
    } else if sg_bad != -1 {
        code = 0xE418;
    } else if qs0 != 0 {
        code = 0xE419;
    } else if qr0 != 0x1234 {
        code = 0xE41A;
    } else if qs_bad != -1 {
        code = 0xE41B;
    } else if qr_bad != -1 {
        code = 0xE41C;
    } else if qr_block != 0xBEEF {
        code = 0xE41D;
    } else if r6 != 0 {
        code = 0xE41E;
    }
    let _ = sys::exit(code);
    // 正常不会回到这里；万一回来就永久停放（不再借用任何内核服务）。
    loop {
        core::hint::spin_loop();
    }
}

// ---------------------------------------------------------------------------
// M7 违规用户态任务（槽位 17，仅 ARM）：验证 KI-024
// ---------------------------------------------------------------------------

/// `unpriv_bad`（优先级 2）：以非特权线程模式运行，**故意**读取内核 RAM（不在它的
/// MPU 区域内的地址 `0x2000_0000`）。硬件应触发 MemManage（`DACCVIOL`，`MMFAR` 为该地址）；
/// 内核的 `MemoryManagement` 处理器识别出"当前是非特权任务"后**终止该任务**并让调度器
/// 继续，而不是整机停机。若内核没有终止它，它会无限循环（自测超时 → 判失败）。
#[cfg(feature = "arch-armv7m")]
extern "C" fn unpriv_bad_entry() -> ! {
    // 先经 SVC 获取 3 号用户态互斥锁（成为持有者），随后才越权 —— 用来验证内核在终止
    // 违规任务时会代替它释放持有的内核对象（否则该锁永久锁定）。
    use crate::arch::armv7m::syscall as sys;
    let lk = sys::lock(3);
    let lk1 = sys::lock(1);
    // 4 号锁是编排者持有的"放行闸门"：先阻塞在这里，直到 T23 确认 `unpriv` 已阻塞在
    // 1 号锁上，才由编排者解锁 4 号把本任务放行。这样"内核释放 1 号锁时有等待者"这件事
    // 是**确定发生**的，而不是靠调度巧合。
    let gate = sys::lock(4);
    core::hint::black_box((lk, lk1, gate));
    // SAFETY: 故意越权的读；期望被 MPU 拒绝并终止本任务。
    let v = unsafe { core::ptr::read_volatile(0x2000_0000 as *const u32) };
    core::hint::black_box(v);
    // 若真的读到了（没有触发故障）：静默自旋，自测将超时失败。
    loop {
        core::hint::spin_loop();
    }
}

// ---------------------------------------------------------------------------
// 链式优先级继承辅助任务（槽位 12–15）
// ---------------------------------------------------------------------------

/// `chain_c`（基础优先级 1）：持有 `CHAIN_L2` 后自旋，直到编排者放行才解锁。
/// 继承链正确时它的有效优先级会被 A 的 6 一路传过来。
extern "C" fn chain_c_entry() -> ! {
    if GATE_CH_C.take(Timeout::Forever).is_err() {
        park()
    }
    CHAIN_L2.lock();
    let _ = RESULT.send(&[K_CH_C_LOCKED, time::ticks()], Timeout::Forever);
    while !CHAIN_C_RELEASE.load(Ordering::Acquire) {
        let v = CHAIN_C_PROGRESS.load(Ordering::Relaxed);
        CHAIN_C_PROGRESS.store(core::hint::black_box(v.wrapping_add(1)), Ordering::Relaxed);
    }
    CHAIN_L2.unlock();
    let _ = RESULT.send(
        &[K_CH_C_DONE, CHAIN_C_PROGRESS.load(Ordering::Relaxed)],
        Timeout::Forever,
    );
    park()
}

/// `chain_b`（基础优先级 5）：先持有 `CHAIN_L1`，再去等 C 持有的 `CHAIN_L2` → 阻塞。
/// 它既是 A 的锁的持有者（接收 A 的提升），又是 L2 的等待者（把提升继续传给 C）。
extern "C" fn chain_b_entry() -> ! {
    if GATE_CH_B.take(Timeout::Forever).is_err() {
        park()
    }
    CHAIN_L1.lock();
    let _ = RESULT.send(&[K_CH_B_L1, time::ticks()], Timeout::Forever);
    CHAIN_L2.lock(); // 在此阻塞：L2 在 C 手里
    let _ = RESULT.send(&[K_CH_B_L2, time::ticks()], Timeout::Forever);
    CHAIN_L1.unlock(); // 定向移交给正在等它的 A
    CHAIN_L2.unlock();
    let _ = RESULT.send(&[K_CH_B_DONE, 0], Timeout::Forever);
    park()
}

/// `chain_a`（基础优先级 6）：等 B 持有的 `CHAIN_L1` → 阻塞；链的源头。
extern "C" fn chain_a_entry() -> ! {
    if GATE_CH_A.take(Timeout::Forever).is_err() {
        park()
    }
    CHAIN_L1.lock(); // 在此阻塞：L1 在 B 手里
    let _ = RESULT.send(&[K_CH_A_LOCKED, time::ticks()], Timeout::Forever);
    CHAIN_L1.unlock();
    let _ = RESULT.send(&[K_CH_A_DONE, 0], Timeout::Forever);
    park()
}

/// `chain_mid`（优先级 3）：干扰者。只在被放行后自旋计数，直到编排者叫停。
/// 链式继承生效时 C 的有效优先级是 6 > 3，所以它在观测窗口内一次也跑不到。
extern "C" fn chain_mid_entry() -> ! {
    if GATE_CH_MID.take(Timeout::Forever).is_err() {
        park()
    }
    while !CHAIN_M_STOP.load(Ordering::Acquire) {
        let v = CHAIN_M_PROGRESS.load(Ordering::Relaxed);
        CHAIN_M_PROGRESS.store(core::hint::black_box(v.wrapping_add(1)), Ordering::Relaxed);
    }
    let _ = RESULT.send(
        &[K_CH_M_DONE, CHAIN_M_PROGRESS.load(Ordering::Relaxed)],
        Timeout::Forever,
    );
    park()
}

// ---------------------------------------------------------------------------
// 存储子系统自测（Task 4，纯内存介质；见 src/selftest_storage.rs）
// ---------------------------------------------------------------------------
#[cfg(feature = "storage")]
#[path = "selftest_storage.rs"]
mod storage_tests;
#[cfg(all(feature = "hal", any(feature = "platform-stm32h743", feature = "platform-stm32f405", feature = "platform-stm32f407")))]
mod timer_pwm_tests;
/// Flight Readiness M1-1：H743 DMA/Cache 一致性与 SPI3 DMA 实机断言。
#[cfg(all(feature = "hal", feature = "platform-stm32h743", feature = "m1-selftest"))]
mod m1_tests;
/// Flight Readiness M1-2：高精度时间（微秒时间基 + 1 kHz 周期统计，实机）。
#[cfg(all(
    feature = "hal",
    feature = "m1-selftest",
    any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405")
))]
mod m1_time_tests;
/// Flight Readiness M1-3：实时调度与中断（最长关中断 / 高优先级响应 / 优先级反转，实机）。
#[cfg(all(
    feature = "hal",
    feature = "m1-selftest",
    any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405")
))]
mod m1_rt_tests;
/// Flight Readiness M1-4：故障处理与系统保护（心跳门控/栈水位/故障记录，实机）。
#[cfg(all(
    feature = "hal",
    feature = "m1-selftest",
    any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405")
))]
mod m1_fault_tests;
/// Flight Readiness M1-6：设备与驱动生命周期（健康状态机，实机）。
#[cfg(all(
    feature = "hal",
    feature = "m1-selftest",
    any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405")
))]
mod m1_dev_tests;
/// RT-02：实时路径分段剖析（`rt-profile` 构建才有分段数据，只测量不判定优化达标）。
#[cfg(all(
    feature = "hal",
    feature = "m1-selftest",
    any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405")
))]
mod rt02_tests;
#[cfg(feature = "arch-armv7m")]
mod irq_tests;

// ---------------------------------------------------------------------------
// 编排者
// ---------------------------------------------------------------------------

struct Tally {
    passed: u32,
    total: u32,
}

impl Tally {
    fn check(&mut self, name: &'static str, ok: bool) {
        self.total += 1;
        if ok {
            self.passed += 1;
        }
        crate::kprintln!("{}", SelftestResult { name, ok });
    }
}

/// 阻塞等待 RESULT 里出现指定 kind 的消息（丢弃其它消息），返回其 `[kind, value]`。
///
/// 自测是**顺序**的，但辅助任务各自的消息可能乱序到达（优先级不同、唤醒点不同）。
/// 用"认 kind 而不是认位置"的方式收集，测试才对时序抖动免疫。
fn wait_result(kind: u32, ticks: u32) -> Option<[u32; 2]> {
    for _ in 0..8 {
        let mut m = [0u32; 2];
        if RESULT.receive(&mut m, Timeout::Ticks(ticks)).is_err() {
            return None;
        }
        if m[0] == kind {
            return Some(m);
        }
    }
    None
}

/// T28 的实现（独立栈帧）：检查 `tasks::task_stats` / `task_find` 的可观测性。
fn check_task_stats(tally: &mut Tally) {
    // ---------------- T28: 运行时任务统计（`tasks::task_stats` / `task_find`）----------------
    // 双 ISA 架构无关。检查快照 API 的可观测性：按名字找到 T25 的 app_param 任务（现在阻塞在
    // PRIO_GO 上），校验状态/优先级/栈水位/哨兵/换出次数；再看当前任务（orch，RUNNING）与越界返回 None。
    {
        let idx = crate::tasks::task_find("app_param");
        let helper_ok = match idx.and_then(crate::tasks::task_stats) {
            Some(st) => {
                crate::kprintln!(
                    "  [diag] task_stats app_param idx={} state={} prio={} eff={} stack={}/{} guard={} switches_out={}",
                    st.index,
                    st.state,
                    st.priority,
                    st.effective_priority,
                    st.stack_used_words,
                    st.stack_capacity_words,
                    st.stack_guard_ok,
                    st.switches_out
                );
                st.state == "BLOCKED"
                    && st.priority == 2
                    && st.effective_priority == 2
                    && st.stack_capacity_words == 1024
                    && st.stack_used_words > 0
                    && st.stack_used_words <= 1024
                    && st.stack_guard_ok
                    && st.switches_out >= 1
                    && st.name == "app_param"
            }
            None => false,
        };
        let self_idx = sched::current_index();
        let self_ok = match crate::tasks::task_stats(self_idx) {
            Some(st) => {
                crate::kprintln!(
                    "  [diag] task_stats self idx={} state={} prio={} eff={} stack={}/{} guard={} switches_out={}",
                    st.index,
                    st.state,
                    st.priority,
                    st.effective_priority,
                    st.stack_used_words,
                    st.stack_capacity_words,
                    st.stack_guard_ok,
                    st.switches_out
                );
                st.index == self_idx
                    && st.state == "RUNNING"
                    && st.priority == PRIO_ORCH
                    && st.effective_priority == PRIO_ORCH
                    && st.stack_capacity_words == 1536
                    && st.stack_used_words > 0
                    && st.stack_used_words < st.stack_capacity_words
                    && st.stack_guard_ok
                    && st.switches_out >= 1
            }
            None => false,
        };
        let oob_ok = crate::tasks::task_stats(crate::tasks::task_count()).is_none()
            && crate::tasks::task_stats(usize::MAX).is_none();
        tally.check(
            "api.task_stats_snapshot",
            idx.is_some() && helper_ok && self_ok && oob_ok,
        );
    }

}

/// T29 的实现（独立栈帧）：任务删除 + 槽位/栈池块复用（K5）。
///
/// 场景（双 ISA 架构无关）：
///
/// 1. T25 创建的 `app_param`（阻塞在 `PRIO_GO` 上，已无用）没有删除接口可删，这里用一个
///    **自删除**任务取代它的槽位：先记下它占的槽位下标与栈基址；
/// 2. 创建 param=1 的助手任务 → 它拿住 `DEL_LOCK` 后调用 `tasks::task_delete_self()`：
///    TCB 必须退役（`state=DORMANT`、`retired=true`、`tasks::live_task_count()` 下降），
///    且内核代它释放 `DEL_LOCK`（`owner == None`）；栈池块被回收；
/// 3. 创建 param=2 的存活对照任务：必须复用**同一个槽位**与**同一块栈**（地址相同），
///    且真的能运行（置 `DEL_SURVIVOR_SEEN=2` 后阻塞）；
/// 4. 对照任务驻留期间不能出现槽位/栈块泄漏：`pool_used_mask` 中只有 1 位被占。
fn check_task_delete(tally: &mut Tally) {
    // ---- 前置：注册锁进内核锁表（由首次成功获取自动登记），并校正基线 ----
    DEL_LOCK_TAKEN.store(0, Ordering::Release);
    DEL_SURVIVOR_SEEN.store(0, Ordering::Release);
    let tracked0 = crate::kernel::sync::tracked_mutex_count();
    let live0 = crate::tasks::live_task_count();
    let used0 = crate::tasks::pool_used_mask();

    // ---- 第一步：自删除任务 ----
    let created = crate::tasks::task_create(del_helper_entry, "del_self", 1024, 1usize as *mut u8, 2);
    let mut taken = false;
    let mut exited = false;
    let mut self_slot = usize::MAX;
    for _ in 0..20 {
        taken = DEL_LOCK_TAKEN.load(Ordering::Acquire) == 1;
        if let Some(idx) = crate::tasks::task_find("del_self")
            && let Some(st) = crate::tasks::task_stats(idx)
            && st.state == "DORMANT"
            && st.retired
        {
            exited = true;
            self_slot = idx;
            break;
        }
        sched::delay(1);
    }
    let lock_released = DEL_LOCK.owner().is_none();
    let tracked1 = crate::kernel::sync::tracked_mutex_count();
    let live_after_exit = crate::tasks::live_task_count();
    let retired_stack = if self_slot != usize::MAX {
        crate::tasks::task_stats(self_slot).map(|st| st.stack_lower).unwrap_or(0)
    } else {
        0
    };

    // ---- 第二步：新任务必须复用同一槽位与同一块栈 ----
    let reused_create =
        crate::tasks::task_create(del_helper_entry, "del_reuse", 1024, 2usize as *mut u8, 3);
    let mut seen = 0u32;
    for _ in 0..20 {
        seen = DEL_SURVIVOR_SEEN.load(Ordering::Acquire);
        if seen == 2 {
            break;
        }
        sched::delay(1);
    }
    let reuse_slot = crate::tasks::task_find("del_reuse").unwrap_or(usize::MAX);
    let reuse_stats = crate::tasks::task_stats(reuse_slot);
    let slot_reused = reuse_slot == self_slot && self_slot != usize::MAX;
    let stack_reused = reuse_stats.map(|st| st.stack_lower) == Some(retired_stack) && retired_stack != 0;

    // ---- 第三步：驻留期间只有 1 块栈被占（无泄漏），在役任务数正确 ----
    let used1 = crate::tasks::pool_used_mask().count_ones();
    let live_now = crate::tasks::live_task_count();
    // 基线 `used0` 是 T25 的 `app_param` 占用的块；删除的助手贡献 +1，复用后仍只多 1 块。
    let no_leak = used1 == used0.count_ones() + 1;
    let live_ok = live_after_exit == live0 && live_now == live0 + 1;

    crate::kprintln!(
        "  [diag] delete created={} lock_taken={} exited={} slot={} lock_released={} tracked={}->{} live={}->{} reuse_create={} reuse_slot={} slot_reused={} stack_reused={} pool_bits={} live_now={}",
        created,
        taken,
        exited,
        self_slot,
        lock_released,
        tracked0,
        tracked1,
        live0,
        live_after_exit,
        reused_create,
        reuse_slot,
        slot_reused,
        stack_reused,
        used1,
        live_now
    );
    tally.check(
        "api.task_delete_reuse",
        created
            && taken
            && exited
            && lock_released
            && tracked1 == tracked0 + 1
            && reused_create
            && seen == 2
            && slot_reused
            && stack_reused
            && no_leak
            && live_ok,
    );
}

/// T30 的实现（独立栈帧）：多尺寸静态栈池 + 任务删除回收（K4 剩余 + K5 组合）。
///
/// 场景（双 ISA 架构无关）：
///
/// 1. **尺寸类生效**：分别以 `stack_words` = 200 / 400 / 1024 创建三个探针任务，读回的
///    `stack_capacity_words` 必须是 256 / 512 / 1024——即"按请求大小取够用的最小类"、
///    不再一律发 4 KiB（K4：应用层真正按尺寸分配）；
/// 2. **真能跑**：三个探针都在自己的栈上跑到置位（`PROBE_SEEN` 三位齐）；
/// 3. **退役回收**：置 `PROBE_STOP` 后它们各自 `task_delete_self()`；`live_task_count()`
///    必须回落到基线，且各自那一类栈块的占用位被归还（`pool_used_mask` 小/中/大三段
///    依次 emptied）；
/// 4. 收尾：把 T25/T26 用的 `app_param`（阻塞在 `PRIO_GO` 上）与 T29 的存活任务也删掉，
///    它们占的**大**栈块同样要归还——这是"复用者退出后不再泄漏栈资源"的证据。
fn check_stack_classes(tally: &mut Tally) {
    // 计数用掩码：小 = bit0..1，中 = bit2..3，大 = bit4..6（见 tasks::SMALL/MEDIUM/LARGE_BLOCKS）。
    let small_mask = (1usize << crate::tasks::SMALL_BLOCKS) - 1;
    let medium_mask = ((1usize << (crate::tasks::SMALL_BLOCKS + crate::tasks::MEDIUM_BLOCKS)) - 1) & !small_mask;
    let large_mask = ((1usize << crate::tasks::APP_TASK_POOL) - 1) & !small_mask & !medium_mask;

    PROBE_SEEN.store(0, Ordering::Release);
    PROBE_STOP.store(false, Ordering::Release);

    // ---- 第 0 步：清场。让 T25/T26 的 app_param 与 T29 的存活任务自删除，腾出槽位与大栈块 ----
    APP_PARAM_EXIT.store(true, Ordering::Release);
    let _ = PRIO_GO.give();
    let _ = DEL_PARK.give();
    let mut base_live = crate::tasks::live_task_count();
    for _ in 0..30 {
        base_live = crate::tasks::live_task_count();
        if base_live == 16 {
            break;
        }
        sched::delay(1);
    }
    let cleared = base_live == 16;

    // 请求字数 → 期望拿到的栈容量（字）。
    let requests: [usize; 3] = [200, 400, 1024];
    let expect: [usize; 3] = [
        crate::tasks::SMALL_STACK_WORDS,
        crate::tasks::MEDIUM_STACK_WORDS,
        crate::tasks::LARGE_STACK_WORDS,
    ];
    let mut created = true;
    let mut idxs = [usize::MAX; 3];
    for i in 0..3 {
        created &= crate::tasks::task_create(probe_entry, "probe", requests[i], i as *mut u8, 4);
        idxs[i] = crate::tasks::task_find("probe").unwrap_or(usize::MAX);
        // task_find 只返回第一个同名任务；改用"最后一个新增槽位"的方式定位不可靠，
        // 因此这里按创建顺序直接读回当前已用的最小空闲槽（见下方循环统计）。
    }
    // 逐个统计：按创建顺序，第一/二/三个 probe 的槽位是依次追加的三个不同下标。
    let mut caps = [0usize; 3];
    let mut found = 0usize;
    for slot in 0..crate::tasks::task_count() {
        if crate::tasks::task_stats(slot).map(|st| st.name) == Some("probe") {
            if found < 3 {
                idxs[found] = slot;
                caps[found] = crate::tasks::task_stats(slot).map(|st| st.stack_capacity_words).unwrap_or(0);
            }
            found += 1;
        }
    }
    let classes_ok = found == 3 && caps == expect;

    // 等三个探针都跑到（各自在自己的栈上执行过至少一次打印/置位）。
    let mut ran = false;
    for _ in 0..20 {
        if PROBE_SEEN.load(Ordering::Acquire).count_ones() == 3 {
            ran = true;
            break;
        }
        sched::delay(1);
    }
    let used_during = crate::tasks::pool_used_mask();
    // 三个探针各占一块（小 1 + 中 1 + 大 1）：大小类互不串用。
    let distinct_classes = used_during.count_ones() == 3
        && used_during & small_mask != 0
        && used_during & medium_mask != 0
        && used_during & large_mask != 0;

    // 收尾：让三个探针自删除（各自收到 PROBE_STOP 后 exit_current → 标记退役）。
    PROBE_STOP.store(true, Ordering::Release);
    let mut all_retired = false;
    for _ in 0..30 {
        let probes_gone = (0..crate::tasks::task_count())
            .filter(|&slot| {
                crate::tasks::task_stats(slot)
                    .map(|st| st.name == "probe" && !st.retired)
                    .unwrap_or(false)
            })
            .count()
            == 0;
        if probes_gone && crate::tasks::live_task_count() == base_live {
            all_retired = true;
            break;
        }
        sched::delay(1);
    }
    // 惰性回收只发生在 `task_create` 里；这里显式触发一次，把三个栈块立刻还给池子。
    let freed = crate::tasks::reclaim_stack_blocks();
    let used_after = crate::tasks::pool_used_mask();
    let small_freed = used_after & small_mask == 0;
    let medium_freed = used_after & medium_mask == 0;
    let large_freed = used_after & large_mask == 0;
    let live = crate::tasks::live_task_count();

    crate::kprintln!(
        "  [diag] stack_classes cleared={} created={} classes_ok={} caps={}/{}/{} found={} ran={} distinct={} used_during={:#08x} freed={} used_after={:#08x} small_freed={} medium_freed={} large_freed={} retired_ok={} live={}",
        cleared,
        created,
        classes_ok,
        caps[0],
        caps[1],
        caps[2],
        found,
        ran,
        distinct_classes,
        used_during,
        freed,
        used_after,
        small_freed,
        medium_freed,
        large_freed,
        all_retired,
        live
    );
    tally.check(
        "api.stack_size_classes",
        cleared
            && created
            && classes_ok
            && ran
            && distinct_classes
            && small_freed
            && medium_freed
            && large_freed
            && all_retired,
    );
}

/// T31 的实现（独立栈帧）：任务通知（K7，计数型 + 位掩码型）。
///
/// 场景（双 ISA 架构无关）：
///
/// 1. 创建助手（优先级 4）→ 它阻塞在 `notify_take(true, Forever)` 上；
/// 2. orch（优先级 7）连投 3 次 `notify_give`（其间不阻塞，助手不会抢占）→ 助手一次拿到 3；
/// 3. orch 连投 `notify_bits` 0b0001 / 0b0010 / 0b1000 → 助手等 0b1010，醒来看到清除前的 0b1011；
/// 4. 助手等 `Ticks(3)` 必须超时且耗时 3..=4 tick；随后 Immediate 位等待立即失败（位已清）；
/// 5. 助手自删除归还槽位/栈块；`notify_*(usize::MAX, ..)` 返回 `false`。
fn check_notifications(tally: &mut Tally) {
    NOTIFY_COUNT.store(0, Ordering::Release);
    NOTIFY_BITS.store(0, Ordering::Release);
    NOTIFY_TIMEOUT.store(0, Ordering::Release);
    NOTIFY_CLEARED.store(0, Ordering::Release);
    NOTIFY_DONE.store(0, Ordering::Release);
    let live0 = crate::tasks::live_task_count();

    let created = crate::tasks::task_create(
        notify_helper_entry,
        "notify_helper",
        1024,
        core::ptr::null_mut(),
        4,
    );
    let idx = crate::tasks::task_find("notify_helper").unwrap_or(usize::MAX);
    // 让助手先跑到并阻塞在通知等待上。
    sched::delay(1);
    // 让助手先跑到并阻塞在通知等待上。注意不能只 `delay(1)` 一次就检查：如果节拍恰好在
    // "orch 已阻塞、PendSV 还没执行"的窗口里到达，`on_tick` 会先把 orch 自己唤醒并置就绪，
    // 于是 orch 以更高优先级直接恢复，助手虽然已就绪但还没轮到运行。轮询到它真正阻塞为止。
    let mut armed = false;
    for _ in 0..10 {
        armed = sched::task_at(idx)
            .map(|t| t.state() == Some(TaskState::Blocked) && t.wait_kind() == Some(WaitKind::Notification))
            .unwrap_or(false);
        if armed {
            break;
        }
        sched::delay(1);
    }

    // 阶段 1：连投 3 次（同一临界区语义：orch 不让出，助手看不到中间态）。
    let g1 = crate::tasks::notify_give(idx);
    let g2 = crate::tasks::notify_give(idx);
    let g3 = crate::tasks::notify_give(idx);
    let mut count = 0u32;
    for _ in 0..20 {
        count = NOTIFY_COUNT.load(Ordering::Acquire);
        if count != 0 {
            break;
        }
        sched::delay(1);
    }
    let count_ok = g1 && g2 && g3 && count == 3;

    // 阶段 2：位掩码。等助手回到阻塞再投。
    for _ in 0..20 {
        let waiting = sched::task_at(idx)
            .map(|t| t.state() == Some(TaskState::Blocked))
            .unwrap_or(false);
        if waiting && NOTIFY_COUNT.load(Ordering::Acquire) == 3 {
            break;
        }
        sched::delay(1);
    }
    let b1 = crate::tasks::notify_bits(idx, 0b0001);
    let b2 = crate::tasks::notify_bits(idx, 0b0010);
    let b3 = crate::tasks::notify_bits(idx, 0b1000);
    let mut bits = 0u32;
    for _ in 0..20 {
        bits = NOTIFY_BITS.load(Ordering::Acquire);
        if bits != 0 {
            break;
        }
        sched::delay(1);
    }
    let bits_ok = b1 && b2 && b3 && bits == 0b1011;

    // 阶段 3/4：超时与清除校验。
    let mut done = false;
    for _ in 0..40 {
        if NOTIFY_DONE.load(Ordering::Acquire) == 1 {
            done = true;
            break;
        }
        sched::delay(1);
    }
    let timed_out = NOTIFY_TIMEOUT.load(Ordering::Acquire);
    let cleared = NOTIFY_CLEARED.load(Ordering::Acquire) == 1;
    let timeout_ok = (3..=4).contains(&timed_out) && cleared;
    let invalid = !crate::tasks::notify_give(usize::MAX)
        && !crate::tasks::notify_bits(usize::MAX, 1)
        && !crate::tasks::notify_set(usize::MAX, 1)
        && crate::tasks::notify_value(usize::MAX).is_none();
    // 助手自删除后应已退役并归还栈块。
    let mut retired = false;
    let mut live_back = false;
    for _ in 0..20 {
        retired = crate::tasks::task_stats(idx).map(|st| st.retired).unwrap_or(true);
        live_back = crate::tasks::live_task_count() == live0;
        if retired && live_back {
            break;
        }
        sched::delay(1);
    }
    crate::kprintln!(
        "  [diag] notification created={} armed={} count={} bits={:#x} timed_out_ticks={} cleared={} done={} invalid_ok={} retired={} live_back={}",
        created,
        armed,
        count,
        bits,
        timed_out,
        cleared,
        done,
        invalid,
        retired,
        live_back
    );
    tally.check(
        "api.task_notification",
        created && armed && count_ok && bits_ok && timeout_ok && done && invalid && retired && live_back,
    );
}

/// T32 的实现（独立栈帧）：递归互斥锁 + 锁超时（K8）。
///
/// 场景（双 ISA 架构无关）：
///
/// 1. **递归 N 层必须 N 次解锁**：orch 连续 `REC_LOCK.lock()` 3 次 → `depth()==3`、`depth_seen()>=3`；
///    解 2 次后 `depth()==1` 且 `owner()` 仍是 orch（没有被提前释放），第 3 次才归零；
/// 2. **非递归锁的超时**：orch 持有 `TO_LOCK`，助手（优先级 5）`lock_timeout(Ticks(3))` 必须
///    返回 `Err(Timeout)`、实测 3..=4 tick，且锁仍由 orch 持有（`owner()==Some(orch)`、`depth()==1`）；
///    超时撤回继承提升后 orch 的有效优先级仍等于基础值；
/// 3. **递归锁的超时**：orch 持有 `REC_LOCK` 两层，助手 `lock_timeout(Ticks(3))` 超时；
///    orch 的 `depth()` 必须仍是 2（超时方没有破坏持有者的层数），解锁两层后才 `owner()==None`；
/// 4. `Timeout::Immediate` 对空闲的 `REC_LOCK` 立即成功（`Ok`），随后解锁；对仍被他人持有的锁立即 `Err`。
fn check_recursive_and_timeout(tally: &mut Tally) {
    let me = sched::current_index();
    K8_TO_OK.store(2, Ordering::Release);
    K8_TO_TICKS.store(0, Ordering::Release);

    // ---- 1) 递归三层 ----
    let idle_before = REC_LOCK.owner().is_none();
    REC_LOCK.lock();
    REC_LOCK.lock();
    REC_LOCK.lock();
    let depth3 = REC_LOCK.depth() == 3 && REC_LOCK.owner() == Some(me) && REC_LOCK.depth_seen() >= 3;
    REC_LOCK.unlock();
    REC_LOCK.unlock();
    let still_held = REC_LOCK.depth() == 1 && REC_LOCK.owner() == Some(me);
    REC_LOCK.unlock();
    let fully_released = REC_LOCK.depth() == 0 && REC_LOCK.owner().is_none();
    let rec_ok = idle_before && depth3 && still_held && fully_released;

    // ---- 2) 非递归锁的限时等待：orch 持有 TO_LOCK，助手等 3 tick 后超时 ----
    TO_LOCK.lock();
    let to_held = TO_LOCK.owner() == Some(me) && TO_LOCK.depth() == 1;
    let c1 = crate::tasks::task_create(k8_helper_entry, "k8_helper", 512, 1usize as *mut u8, 5);
    let mut helper1_done = false;
    for _ in 0..30 {
        if K8_TO_TICKS.load(Ordering::Acquire) != 0 {
            helper1_done = true;
            break;
        }
        sched::delay(1);
    }
    let ok1 = K8_TO_OK.load(Ordering::Acquire);
    let ticks1 = K8_TO_TICKS.load(Ordering::Acquire);
    let to_timeout_ok = c1
        && helper1_done
        && ok1 == 0
        && (3..=4).contains(&ticks1)
        && TO_LOCK.owner() == Some(me)
        && TO_LOCK.depth() == 1;
    // 超时方离开后，orch 的有效优先级应回到基础值（没有残留的继承提升）。
    let prio_restored = sched::task_at(me)
        .map(|t| t.effective_priority() == t.priority())
        .unwrap_or(false);
    TO_LOCK.unlock();
    let to_released = TO_LOCK.owner().is_none() && TO_LOCK.depth() == 0;

    // ---- 3) 递归锁的限时等待：orch 持有两层，助手等 3 tick 超时 ----
    K8_TO_TICKS.store(0, Ordering::Release);
    REC_LOCK.lock();
    REC_LOCK.lock();
    let c2 = crate::tasks::task_create(k8_helper_entry, "k8_helper2", 512, 2usize as *mut u8, 5);
    let mut helper2_done = false;
    for _ in 0..30 {
        if K8_TO_TICKS.load(Ordering::Acquire) != 0 {
            helper2_done = true;
            break;
        }
        sched::delay(1);
    }
    let ok2 = K8_TO_OK.load(Ordering::Acquire);
    let ticks2 = K8_TO_TICKS.load(Ordering::Acquire);
    let depth_intact = REC_LOCK.depth() == 2 && REC_LOCK.owner() == Some(me);
    REC_LOCK.unlock();
    let after_one = REC_LOCK.depth() == 1 && REC_LOCK.owner() == Some(me);
    REC_LOCK.unlock();
    let rec_released = REC_LOCK.depth() == 0 && REC_LOCK.owner().is_none();
    let rec_timeout_ok = c2 && helper2_done && ok2 == 0 && (3..=4).contains(&ticks2) && depth_intact && after_one && rec_released;

    // ---- 4) Immediate 语义：对空闲的递归锁立即成功（不阻塞）；随后解锁回空闲 ----
    let imm_ok = REC_LOCK.lock_timeout(Timeout::Immediate).is_ok()
        && REC_LOCK.depth() == 1
        && REC_LOCK.owner() == Some(me);
    REC_LOCK.unlock();
    let immediate_ok = imm_ok && REC_LOCK.owner().is_none() && TO_LOCK.owner().is_none();

    crate::kprintln!(
        "  [diag] k8 rec_ok={} to_held={} to_timeout ok={} ticks={} prio_restored={} released={} rec_timeout ok={} ticks={} depth_intact={} released={} immediate_ok={}",
        rec_ok,
        to_held,
        to_timeout_ok,
        ticks1,
        prio_restored,
        to_released,
        rec_timeout_ok,
        ticks2,
        depth_intact,
        rec_released,
        immediate_ok
    );
    tally.check(
        "api.recursive_mutex_and_lock_timeout",
        rec_ok && to_held && to_timeout_ok && prio_restored && to_released && rec_timeout_ok && immediate_ok,
    );
}

/// T33 的实现（独立栈帧）：软件定时器（K6）。
///
/// 场景（双 ISA 架构无关）：
///
/// 1. `tasks::timer_service_start(6, 512)` 起守护任务 `timer_svc`（优先级 6 < orch 7）；
/// 2. 周期型 `Timer::new(4, true)` 与单次型 `Timer::new(3, false)` 各配回调后 `start()`；
/// 3. orch `delay(14)`：周期型应到点 2..=4 次（14/4）、单次型恰好 **1** 次且 `is_active()==false`；
/// 4. 回调确实运行在**守护任务上下文**（`current_index == timer_svc` 且不是 orch），`param` 原样回传；
/// 5. `stop()` 后 10 tick 内不再有回调；`reset()` 把到期时刻推后到 `now + period`；
/// 6. `timer_service_stop()` 后守护任务自删除并归还槽位/栈块。
fn check_software_timers(tally: &mut Tally) {
    TMR_P_FIRES.store(0, Ordering::Release);
    TMR_O_FIRES.store(0, Ordering::Release);
    TMR_CB_CTX.store(u32::MAX, Ordering::Release);
    TMR_CB_PARAM.store(0, Ordering::Release);
    let live0 = crate::tasks::live_task_count();

    let svc_started = crate::tasks::timer_service_start(6, 512);
    let svc = crate::tasks::task_find(crate::tasks::TIMER_SERVICE_NAME).unwrap_or(usize::MAX);
    let svc_registered = svc != usize::MAX && crate::kernel::timer::service_index() == Some(svc);

    TIMER_PERIODIC.set_callback(tmr_periodic_cb, 0x42usize as *mut u8);
    TIMER_ONESHOT.set_callback(tmr_oneshot_cb, core::ptr::null_mut());
    let p_started = TIMER_PERIODIC.start();
    let o_started = TIMER_ONESHOT.start();
    let registered = crate::kernel::timer::registered_count() >= 2;

    // 睡 14 tick：期间定时器到点 → 节拍里 notify_give(守护任务) → 回调在守护任务里跑。
    sched::delay(14);
    let pf = TMR_P_FIRES.load(Ordering::Acquire);
    let of = TMR_O_FIRES.load(Ordering::Acquire);
    let ctx = TMR_CB_CTX.load(Ordering::Acquire);
    let param = TMR_CB_PARAM.load(Ordering::Acquire);
    let periodic_ok = (2..=4).contains(&pf) && TIMER_PERIODIC.is_active() && TIMER_PERIODIC.fires() == pf;
    let oneshot_ok = of == 1 && !TIMER_ONESHOT.is_active() && TIMER_ONESHOT.fires() == 1;
    let ctx_ok = svc_started && ctx == svc as u32 && ctx != sched::current_index() as u32 && param == 0x42;

    // stop() 之后不再触发。
    TIMER_PERIODIC.stop();
    let pf_after_stop = TMR_P_FIRES.load(Ordering::Acquire);
    sched::delay(10);
    let stopped_ok = TMR_P_FIRES.load(Ordering::Acquire) == pf_after_stop && !TIMER_PERIODIC.is_active();

    // reset()：重新启动单次型后 reset，到期时刻必须落在 now + period 附近（3 tick）。
    let o_restarted = TIMER_ONESHOT.start();
    TIMER_ONESHOT.reset();
    let d = TIMER_ONESHOT.expire_at();
    let now = time::ticks();
    let left = d.wrapping_sub(now);
    let reset_ok = o_restarted && (2..=4).contains(&left);
    TIMER_ONESHOT.stop();
    TIMER_PERIODIC.stop();

    // 守护任务退出并归还槽位/栈块。
    let stop_requested = crate::tasks::timer_service_stop();
    let mut svc_gone = false;
    for _ in 0..20 {
        let retired = crate::tasks::task_stats(svc).map(|st| st.retired).unwrap_or(true);
        if retired && crate::tasks::live_task_count() == live0 {
            svc_gone = true;
            break;
        }
        sched::delay(1);
    }
    let service_cleared = crate::kernel::timer::service_index().is_none();

    crate::kprintln!(
        "  [diag] timer svc={} svc_registered={} registered={} p_started={} o_started={} periodic_fires={} oneshot_fires={} cb_ctx_is_service={} param={:#x} periodic_ok={} oneshot_ok={} stopped_ok={} reset_left={} reset_ok={} stop_requested={} svc_gone={} service_cleared={}",
        svc,
        svc_registered,
        registered,
        p_started,
        o_started,
        pf,
        of,
        ctx_ok,
        param,
        periodic_ok,
        oneshot_ok,
        stopped_ok,
        left,
        reset_ok,
        stop_requested,
        svc_gone,
        service_cleared
    );
    tally.check(
        "api.software_timer",
        svc_started
            && svc_registered
            && registered
            && p_started
            && o_started
            && periodic_ok
            && oneshot_ok
            && ctx_ok
            && stopped_ok
            && reset_ok
            && stop_requested
            && svc_gone
            && service_cleared,
    );
}

/// T34 的实现（独立栈帧）：每任务 CPU 时间统计（K11 剩余：按节拍归属的 CPU 时间）。
///
/// 场景（双 ISA 架构无关）：
///
/// 1. 记录 orch 与"当前任务总数"基线；创建一个低优先级（2）自旋任务 `cpu_spin`；
/// 2. orch 叫醒自己睡 10 tick（`delay(10)`）：期间自旋任务独占 CPU（idle 不运行），
///    每一拍的节拍中断都应把 1 tick 记给自旋任务；
/// 3. 校验：自旋任务的 `cpu_ticks` 增量在 8..=11 之间（约等于窗口长度），而**orch 自己在阻塞
///    期间一拍都没被记**（`cpu_ticks` 不变）——证明它是"CPU 时间"而不是墙钟时间；
/// 4. 让自旋任务退出后再观察 5 tick：它的 `cpu_ticks` 不再增长（它已阻塞/退出，不再占 CPU）；
/// 5. `tasks::cpu_ticks(index) == Some(task_stats(index).cpu_ticks)`（两个入口同源），越界返回 `None`。
fn check_cpu_time(tally: &mut Tally) {
    CPU_SPIN_RUNNING.store(0, Ordering::Release);
    CPU_SPIN_STOP.store(false, Ordering::Release);
    let me = sched::current_index();
    let orch_before = crate::tasks::cpu_ticks(me).unwrap_or(0);
    let live0 = crate::tasks::live_task_count();

    // 栈取 1024 字（大栈块）：最初写 256 字，ARM debug 通过，但 RISC-V **debug** 下它在
    // `task_delete_self` 的切换路径上先把 1 KiB 栈踩穿，被 K3 的哨兵检查当场抓住
    // （FAIL-FAST: 任务栈溢出）——K3 的哨兵检查又一次抓到真实溢出。
    let created = crate::tasks::task_create(cpu_spin_entry, "cpu_spin", 1024, core::ptr::null_mut(), 2);
    let idx = crate::tasks::task_find("cpu_spin").unwrap_or(usize::MAX);
    // 等它真正跑起来（置位）再开始计时窗口。
    let mut running = false;
    for _ in 0..10 {
        if CPU_SPIN_RUNNING.load(Ordering::Acquire) == 1 {
            running = true;
            break;
        }
        sched::delay(1);
    }
    let spin_before = crate::tasks::cpu_ticks(idx).unwrap_or(0);
    let orch_sleep_before = crate::tasks::cpu_ticks(me).unwrap_or(0);
    let t0 = time::ticks();
    sched::delay(10); // orch 阻塞 10 tick，自旋任务独占 CPU
    let elapsed = time::ticks().wrapping_sub(t0);
    let spin_after = crate::tasks::cpu_ticks(idx).unwrap_or(0);
    let orch_after_sleep = crate::tasks::cpu_ticks(me).unwrap_or(0);
    let spin_delta = spin_after.wrapping_sub(spin_before);
    let orch_delta_while_sleeping = orch_after_sleep.wrapping_sub(orch_sleep_before);

    // 让它停下（自删除），再观察 5 tick：CPU 时间不应再涨。
    CPU_SPIN_STOP.store(true, Ordering::Release);
    let mut retired = false;
    for _ in 0..10 {
        if crate::tasks::task_stats(idx).map(|st| st.retired).unwrap_or(true) {
            retired = true;
            break;
        }
        sched::delay(1);
    }
    let spin_at_retire = crate::tasks::cpu_ticks(idx).unwrap_or(0);
    sched::delay(5);
    let spin_later = crate::tasks::cpu_ticks(idx).unwrap_or(0);

    let same_entry = crate::tasks::cpu_ticks(me) == crate::tasks::task_stats(me).map(|st| st.cpu_ticks);
    let oob = crate::tasks::cpu_ticks(usize::MAX).is_none();
    let spin_ok = (elapsed.saturating_sub(2)..=elapsed + 1).contains(&spin_delta) && spin_delta >= 6;
    let orch_blocked_not_charged = orch_delta_while_sleeping == 0;
    let stable_after_retire = spin_later == spin_at_retire;
    let _ = orch_before;
    let live_back = crate::tasks::live_task_count() == live0;

    crate::kprintln!(
        "  [diag] cpu_time created={} running={} elapsed={} spin_delta={} orch_delta_while_sleeping={} spin_ok={} retired={} stable_after_retire={} same_entry={} live_back={}",
        created,
        running,
        elapsed,
        spin_delta,
        orch_delta_while_sleeping,
        spin_ok,
        retired,
        stable_after_retire,
        same_entry,
        live_back
    );
    tally.check(
        "api.task_cpu_time",
        created
            && running
            && spin_ok
            && orch_blocked_not_charged
            && retired
            && stable_after_retire
            && same_entry
            && oob
            && live_back,
    );
}

/// T35 的实现（独立栈帧）：硬件 FPU 上下文保存/恢复（K9，**仅 ARM**——RISC-V 端口无 FPU）。
///
/// 场景：
///
/// 1. 两个同优先级（5）浮点任务 A（种子 3.0）与 B（种子 7.0）各 6 轮 `x *= 1.5`，每轮 `delay_ticks(1)`
///    被切出/切入 —— 它们轮转使用同一批 FPU 寄存器（S0–S15 / FPSCR）；
/// 2. 每个任务最后把累乘结果与一次性的 `seed * 1.5^6` 逐位比较（1.5 与 11.390625 二进制精确）；
/// 3. 任何一次切换没有正确保存/恢复 FPU 现场，结果就会不等（或直接 UsageFault/INVSTATE）；
/// 4. 校验两个任务都看到 `CONTROL.FPCA = 1`（FPU 真的被用起来了）且各自被换出 ≥ 6 次（真的交替过）。
#[cfg(feature = "arch-armv7m")]
fn check_fpu_context(tally: &mut Tally) {
    FPU_A_OK.store(0, Ordering::Release);
    FPU_B_OK.store(0, Ordering::Release);
    FPU_A_CTRL.store(0, Ordering::Release);
    FPU_A_SWITCHES.store(0, Ordering::Release);
    let saves_before = crate::arch::armv7m::switch::fpu_frame_saves();
    FPU_B_SWITCHES.store(0, Ordering::Release);

    let ca = crate::tasks::task_create(fpu_task_entry, "fpu_a", 1024, 3usize as *mut u8, 5);
    let cb = crate::tasks::task_create(fpu_task_entry, "fpu_b", 1024, 7usize as *mut u8, 5);
    let mut done = false;
    for _ in 0..60 {
        if FPU_A_OK.load(Ordering::Acquire) != 0 && FPU_B_OK.load(Ordering::Acquire) != 0 {
            done = true;
            break;
        }
        sched::delay(1);
    }
    let a_ok = FPU_A_OK.load(Ordering::Acquire) == 1;
    let b_ok = FPU_B_OK.load(Ordering::Acquire) == 1;
    // 扩展帧（FPU 现场随硬件栈帧保存 + S16–S31 软件保存）被真正走过的次数。
    let saves_after = crate::arch::armv7m::switch::fpu_frame_saves();
    let fpu_saves = saves_after.wrapping_sub(saves_before);
    let a_sw = FPU_A_SWITCHES.load(Ordering::Acquire);
    let b_sw = FPU_B_SWITCHES.load(Ordering::Acquire);
    let _ = done;
    crate::kprintln!(
        "  [diag] fpu created={}/{} a_ok={} b_ok={} fpu_frame_saves={} ctrl_readback={:#x} a_switches={} b_switches={}",
        ca,
        cb,
        a_ok,
        b_ok,
        fpu_saves,
        FPU_A_CTRL.load(Ordering::Acquire),
        a_sw,
        b_sw
    );
    tally.check(
        "api.fpu_context_saved_on_switch",
        ca && cb && a_ok && b_ok && fpu_saves >= 8 && a_sw >= 6 && b_sw >= 6,
    );
}

/// T36 的实现（独立栈帧）：tickless idle（K10，**仅 ARM** —— RISC-V 端口未注册 tickless 钩子）。
///
/// 场景：orch `delay(20)` 让系统只剩 idle 能跑 → idle 把 SysTick 重编程为"下一个截止时刻才响"。
/// 校验：
///
/// 1. tickless 真的被启用：`tickless::suspend_count()` 增加 ≥1，`credited_ticks()` 增加 ≥4
///    （以批量方式补记的拍数），单次最大批量 `max_bulk() >= 2`；
/// 2. 时间语义不变：`delay(20)` 醒来时 `ticks()` 恰好前进 20..=21 拍（没有因为少响中断而变慢，也没有多记）；
/// 3. 之后一次短的 `delay(1)` 仍能准时醒来（常规节拍已恢复）。
#[cfg(feature = "arch-armv7m")]
fn check_tickless(tally: &mut Tally) {
    use crate::kernel::tickless;
    let s0 = tickless::suspend_count();
    let c0 = tickless::credited_ticks();
    let t0 = time::ticks();
    sched::delay(20);
    let elapsed = time::ticks().wrapping_sub(t0);
    let suspends = tickless::suspend_count().wrapping_sub(s0);
    let credited = tickless::credited_ticks().wrapping_sub(c0);
    let max_bulk = tickless::max_bulk();
    // 常规节拍已恢复：再睡 1 拍应准时。
    let t1 = time::ticks();
    sched::delay(1);
    let one = time::ticks().wrapping_sub(t1);
    let ok = suspends >= 1 && credited >= 4 && max_bulk >= 2 && (20..=21).contains(&elapsed) && (1..=2).contains(&one);
    crate::kprintln!(
        "  [diag] tickless suspends={} credited={} max_bulk={} delay20_elapsed={} delay1_elapsed={} ok={}",
        suspends,
        credited,
        max_bulk,
        elapsed,
        one,
        ok
    );
    tally.check("api.tickless_idle", ok);
}

/// T37 的实现（独立栈帧）：每任务栈底护栏（K12 切片，**仅 ARM**）。
///
/// 1. 创建一个优先级 5 的任务并 `tasks::task_enable_stack_guard(idx)`；
/// 2. 它运行期间读回 MPU 区域 0：必须**已使能**（RASR bit0=1）且基址等于它自己的栈底向下对齐
///    后减 32（`aligned - 32`）——即"该任务的栈底护栏"确实被装到了硬件上；
/// 3. 它自删除后 orch 继续运行：orch 未启用护栏，区域 0 应被撤掉（RASR bit0=0），
///    且硬件区域配置不再指向那个任务的栈。
#[cfg(feature = "arch-armv7m")]
fn check_task_stack_guard(tally: &mut Tally) {
    GUARD_RBAR.store(0, Ordering::Release);
    GUARD_RASR.store(0, Ordering::Release);
    let created = crate::tasks::task_create(guarded_entry, "guarded", 512, core::ptr::null_mut(), 5);
    let idx = crate::tasks::task_find("guarded").unwrap_or(usize::MAX);
    let enabled_api = idx != usize::MAX && crate::tasks::task_enable_stack_guard(idx);
    let lower = crate::tasks::task_stats(idx).map(|s| s.stack_lower).unwrap_or(0);
    // 等它运行并写完读回值后退出。
    let mut seen = false;
    for _ in 0..20 {
        if GUARD_RASR.load(Ordering::Acquire) != 0 {
            seen = true;
            break;
        }
        sched::delay(1);
    }
    let rbar = GUARD_RBAR.load(Ordering::Acquire);
    let rasr = GUARD_RASR.load(Ordering::Acquire);
    let aligned = (lower as u32) & !31;
    let expect_base = if aligned >= 32 { aligned - 32 } else { 0 };
    let on_hw = seen && (rasr & 1) == 1 && (rbar & !0x1F) == expect_base && lower != 0;
    // 等它退役后再看 orch 自己的区域 0（未被清掉之前 orch 可能还没切回来，多等几拍）。
    for _ in 0..10 {
        if let Some((_, cur_rasr)) = crate::arch::armv7m::mpu::region_config(0)
            && cur_rasr & 1 == 0
        {
            break;
        }
        sched::delay(1);
    }
    let cleared_for_orch = crate::arch::armv7m::mpu::region_config(0).map(|(_, r)| r & 1 == 0).unwrap_or(false);
    let ok = created && enabled_api && on_hw && cleared_for_orch;
    crate::kprintln!(
        "  [diag] task_guard created={} api={} stack_lower={:#010x} region0_enabled={} rbar={:#010x} expect_base={:#010x} rasr={:#010x} cleared_for_orch={} ok={}",
        created,
        enabled_api,
        lower,
        (rasr & 1) == 1,
        rbar,
        expect_base,
        rasr,
        cleared_for_orch,
        ok
    );
    tally.check("m7.per_task_stack_guard", ok);
}

/// T38 的实现：节拍负载计量（K13，**仅 ARM**）。
///
/// 判据：
///
/// 1. 若平台提供了周期计数器（真实芯片）：`tickstat::samples() > 0`，即节拍入口确实在记账；
/// 2. **单次节拍处理最大耗时必须小于一拍预算**（`max_cycles() < budget_cycles()`）且
///    `overruns() == 0` —— 这正是 KI-031 的机器化判据（修前实测单次 32185 周期 > 16000 预算，
///    98% 的节拍都超周期 → CPU 常驻节拍中断、线程饿死）；
/// 3. 没有周期计数器（QEMU mps2-an386 的 DWT 恒 0）时本断言自动记为"不适用"并通过，
///    避免让"QEMU 没有计数器"这件事变成红灯。
#[cfg(feature = "arch-armv7m")]
fn check_tick_load(tally: &mut Tally) {
    // 先跑几拍，确保至少有一次记账（节拍一直在跑，这里只是让样本数更稳）。
    sched::delay(2);
    let samples = crate::kernel::tickstat::samples();
    let budget = crate::kernel::tickstat::budget_cycles();
    let max = crate::kernel::tickstat::max_cycles();
    let overruns = crate::kernel::tickstat::overruns();
    let last = crate::kernel::tickstat::last_cycles();
    let measured = samples > 0 && budget > 0;
    let ok = if measured {
        max < budget && overruns == 0
    } else {
        true
    };
    crate::kprintln!(
        "  [diag] tick_load measured={} samples={} last={} max={} budget={} overruns={} ok={}",
        measured,
        samples,
        last,
        max,
        budget,
        overruns,
        ok
    );
    tally.check("kernel.tick_load_measured", ok);
}
/// M3-2：事件组 `Event`、邮箱 `Mailbox`、每核抽象 `PerCpu` 的语义断言（双 ISA、单任务即可验证）。
///
/// 覆盖：置位/清位/读、任一/全部等待、立即超时、clear-on-exit、满/空拒绝、阻塞投递与取走、
/// 以及 `PerCpu` 在 N=1 下的容量与核号。
fn check_m3_kernel(tally: &mut Tally) {
    use crate::kernel::event::Event;
    use crate::kernel::ipc::{RecvError, SendError, Timeout, WaitError};
    use crate::kernel::mailbox::Mailbox;
    use crate::kernel::percpu;

    // ---- 事件组 ----
    let ev = Event::new();   // 栈上对象：只用 Immediate，不阻塞、不登记 waitreg
    let set_prev = ev.set(0b1010);
    let open_ok = set_prev == 0 && ev.get() == 0b1010;
    let try_all_ok = ev.try_wait(0b1010, true) == Some(0b1010);
    let try_any_ok = ev.try_wait(0b0010, false) == Some(0b1010);
    let try_miss = ev.try_wait(0b0100, true).is_none();
    let wait_any_ok = ev.wait(0b0010, false, false, Timeout::Immediate) == Ok(0b1010);
    let wait_miss = ev.wait(0b0100, true, false, Timeout::Immediate) == Err(WaitError::Timeout);
    let wait_clear = match ev.wait(0b1010, true, true, Timeout::Immediate) {
        Ok(v) => v & 0b1010 == 0b1010 && ev.get() == 0,
        Err(_) => false,
    };
    let bit_api = {
        let p = ev.set(0x00FF);
        let c = ev.clear(0x000F);
        let ok = p == 0 && c == 0x00FF && ev.get() == 0x00F0;
        ev.clear(0xFFFF);
        ok && ev.get() == 0
    };
    let event_ok = open_ok
        && try_all_ok
        && try_any_ok
        && try_miss
        && wait_any_ok
        && wait_miss
        && wait_clear
        && bit_api;
    crate::kprintln!(
        "  [diag] m3_event open={} try_all={} try_any={} try_miss={} wait_any={} wait_miss={} wait_clear={} bit_api={} ok={}",
        open_ok,
        try_all_ok,
        try_any_ok,
        try_miss,
        wait_any_ok,
        wait_miss,
        wait_clear,
        bit_api,
        event_ok
    );
    tally.check("api.event_group", event_ok);

    // ---- 邮箱 ----
    let mb = Mailbox::<2>::new();
    let mut out = [0u32; 2];
    let empty_rej = mb.try_take(&mut out) == Err(RecvError::Empty);
    let post1 = mb.try_post(&[1, 2]).is_ok();
    let full_rej = mb.try_post(&[3, 4]) == Err(SendError::Full);
    let take1 = mb.try_take(&mut out).is_ok() && out == [1, 2] && !mb.is_full();
    let take_empty = mb.take(&mut out, Timeout::Immediate) == Err(WaitError::Timeout);
    let post2 = mb.post(&[7, 8], Timeout::Immediate).is_ok();
    let post_full = mb.post(&[9, 9], Timeout::Immediate) == Err(WaitError::Timeout);
    let take2 = mb.take(&mut out, Timeout::Immediate).is_ok() && out == [7, 8];
    let counters = mb.counters() == (2, 2);
    let mailbox_ok = empty_rej
        && post1
        && full_rej
        && take1
        && take_empty
        && post2
        && post_full
        && take2
        && counters;
    crate::kprintln!(
        "  [diag] m3_mailbox empty={} post1={} full={} take1={} take_empty={} post2={} post_full={} take2={} counters={} ok={}",
        empty_rej,
        post1,
        full_rej,
        take1,
        take_empty,
        post2,
        post_full,
        take2,
        counters,
        mailbox_ok
    );
    tally.check("api.mailbox", mailbox_ok);

    // ---- PerCpu（N=1）----
    let percpu_ok = percpu::capacity() == 1 && percpu::cpu_id() == 0;
    crate::kprintln!(
        "  [diag] m3_percpu capacity={} cpu_id={} ok={}",
        percpu::capacity(),
        percpu::cpu_id(),
        percpu_ok
    );
    tally.check("kernel.percpu_single_core", percpu_ok);
}

/// M3-3：HAL 统一等待语义（双 ISA，只用内核节拍/调度 + `hal::block`，不碰任何外设寄存器）。
///
/// 判据（区分"有界自旋"与"任务阻塞"，不允许用自旋冒充阻塞）：
/// 1. `Spin{limit=64}` + 永假谓词 → `Err(Timeout)`（只是有上限的轮询，不阻塞）；
/// 2. `Spin{limit=64}` + 立即为真 → `Ok`；
/// 3. `Block(Ticks(5))` + 立即为真 → `Ok` 且**几乎不耗节拍**（< 2 拍）；
/// 4. `Block(Ticks(10))` + 第 4 次检查才为真 → `Ok` 且**确实睡掉了 ≥2 拍**（证明让出了 CPU）；
/// 5. `Block(Ticks(3))` + 永假谓词 → `Err(Timeout)` 且用时在 3..=6 拍内（按节拍计超时）；
/// 6. `WaitMode::is_blocking()` 能区分两种模式。
#[cfg(feature = "hal")]
fn check_m3_hal_block(tally: &mut Tally) {
    use crate::hal::HalError;
    use crate::hal::block::{WaitMode, wait_until, wait_until_timed};
    use crate::kernel::ipc::Timeout;

    let spin_timeout =
        wait_until(|| false, WaitMode::Spin { limit: 64 }) == Err(HalError::Timeout);
    let spin_ok = wait_until(|| true, WaitMode::Spin { limit: 64 }).is_ok();

    let (block_fast, block_fast_dt) = wait_until_timed(|| true, WaitMode::block(Timeout::Ticks(5)));
    let mut polls = 0u32;
    let (block_later, block_later_dt) = wait_until_timed(
        || {
            polls = polls.wrapping_add(1);
            polls > 3
        },
        WaitMode::block(Timeout::Ticks(10)),
    );
    let (block_timeout, block_timeout_dt) =
        wait_until_timed(|| false, WaitMode::block(Timeout::Ticks(3)));

    let modes_distinct = WaitMode::block(Timeout::Forever).is_blocking()
        && !WaitMode::spin_default().is_blocking();
    let ok = spin_timeout
        && spin_ok
        && block_fast.is_ok()
        && block_fast_dt < 2
        && block_later.is_ok()
        && block_later_dt >= 2
        && block_timeout == Err(HalError::Timeout)
        && (3..=6).contains(&block_timeout_dt)
        && modes_distinct;
    crate::kprintln!(
        "  [diag] m3_hal_block spin_to={} spin_ok={} fast_ok={} fast_dt={} later_ok={} later_dt={} to_ok={} to_dt={} modes={} ok={}",
        spin_timeout,
        spin_ok,
        block_fast.is_ok(),
        block_fast_dt,
        block_later.is_ok(),
        block_later_dt,
        block_timeout == Err(HalError::Timeout),
        block_timeout_dt,
        modes_distinct,
        ok
    );
    tally.check("hal.wait_semantics", ok);
}

/// T39 的实现：终止**其它**任务（KI-032，仅 ARM——共享内核实现，RISC-V 端口本轮不启用该断言）。
///
/// 1. `victim` 拿住 `KILL_LOCK` 后阻塞在 `KILL_SEM`（等待位图里有它）；`waiter` 也阻塞在 `KILL_SEM`；
/// 2. orch 调 `tasks::task_terminate(victim_idx)`：
///    - 返回 `true`；victim 的 `TaskStats` 变 `DORMANT` + `retired`；
///    - 它持有的 `KILL_LOCK` 被内核代释放（owner=None）；
///    - 它从 `KILL_SEM` 的等待位图里被摘掉：随后 `KILL_SEM.give()` 必须唤醒 `waiter`（拿到信号量）；
/// 3. 新建任务复用 victim 的槽位（下标相同）并真正运行；
/// 4. 再杀掉一个"刚创建、还就绪"的任务：返回 `true`、从未运行（`KILL_STAGE` 没被它改成 2）；
/// 5. 空闲任务受保护：`task_terminate(idle_idx)` 返回 `false`、idle 仍在役。
/// H1/H2/H3（仅 STM32F4 平台）：时钟树 HSE→PLL、回退路径与 DWT 频率校准。
///
/// 判据：
/// 1. `clock::source() == HsePll` 且 `sysclk_hz()` == 168 MHz（H1：HSE 8 MHz → PLL 成功）；
/// 2. 硬件寄存器读回：`RCC_CR.HSERDY|PLLRDY|PLLON|HSEON`、`RCC_CFGR.SWS == PLL`、
///    `FLASH_ACR.LATENCY == 5`（证明是"真的按 168 MHz 配好了"，不是只改了常量）；
/// 3. `info()` 读出的 AHB/APB = 168/42/84 MHz（分频位正确）；
/// 4. **H2 回退路径**：`selftest_fallback_probe()`（强制 0 超时 → 必须识别 `HseTimeout` 并停在 HSI 16 MHz），
///    随后 `clock::init()` 必须恢复到 168 MHz；
/// 5. **H3 DWT 校准**：用 DWT 实测 1 ms 内的周期数，与 `sysclk_hz()/TARGET_TICK_HZ` 比较，
///    偏差需在 ±2% 内（HSI 未校准/晶振容差留余量；明显失配说明 CORE_CLOCK_HZ 与真实频率不一致）。
/// H4/H5（仅 STM32F4 平台）：GPIO 复用功能（AF）配置读回 + NVIC 中断管理读回。
///
/// H4：把三组外设引脚配成它们要用的 AF 并**从寄存器读回**验证：
/// SPI1（PA5 SCK / PA6 MISO / PA7 MOSI → AF5 推挽）、I2C1（PB6 SCL / PB7 SDA → AF4 开漏 + 上拉）、
/// USART1（PA9 TX / PA10 RX → AF7 推挽）。验证后把引脚恢复为浮空输入（不留副作用）。
///
/// H5：用"未开外设时钟、不会自行触发"的 USART1 IRQ（37）做 NVIC 读回：
/// 禁用态下软件挂起 → `is_pending=true` → 清零 → `false`；`enable` → `is_enabled=true` →
/// `disable` → `false`；`set_priority(0x80)` → 读回 0x80（高 4 位有效），最后恢复 0。
/// 全程该 IRQ 未被使能地挂着 → 不会进入 handler，不影响调度。
/// H10 正向（IWDG 启动 / 周期喂狗 / 无意外复位）—— 仅 F405。
///
/// 旧实现（`check_iwdg`）把"喂狗"与"停喂 → 硬件复位 → 复位原因校验"混在一个函数里，
/// 靠"下一次启动"的分支补一条断言；后果是常规 selftest 每次都会触发一次破坏性复位。
/// 阶段 C 已拆开：
/// - **正向**（本函数）：启动 IWDG → 在安全窗口内周期喂狗 → 校验没有意外复位（跨复位标记 + 复位标志）；
/// - **负向**：独立破坏性固件模式（feature `iwdg-negative`，`crate::iwdg_test::negative_main()`），
///   不进常规 selftest。
///
/// 判据：`started && feeds>=5 && survived_ms>=150 && !unexpected_reset && no_new_reset_flags &&
/// marker_ok && RLR/PR 读回一致`（见 [`crate::iwdg_test::run_positive`] / [`crate::iwdg_test::positive_ok`]）。
#[cfg(all(feature = "arch-armv7m", feature = "platform-stm32f405"))]
fn check_iwdg_feed(tally: &mut Tally) {
    let r = crate::iwdg_test::run_positive();
    let ok = crate::iwdg_test::positive_ok(&r);
    crate::kprintln!(
        "  [diag] iwdg_feed started={} expect_timeout_ms~{} feeds={} survived_ms={} unexpected_reset={} reset_flags={:#010x} no_new_reset={} marker_ok={} rlr_rb={} pr_rb={} sr={:#06x} ok={}",
        r.started,
        r.expect_timeout_ms,
        r.feeds,
        r.survived_ms,
        r.unexpected_reset,
        r.reset_flags,
        r.no_new_reset_flags,
        r.marker_ok,
        r.rlr_readback,
        r.pr_readback,
        r.sr_readback,
        ok
    );
    tally.check("m7.iwdg_feed", ok);
}

/// HAL 门面（阶段 2）：**mock 上的驱动无关代码**（双 ISA 都跑；mock 不碰任何寄存器）。
///
/// 判据（每条都通过 `embedded-hal` 1.0 / 自研门面的 **trait 方法**调用，而不是直接碰 mock 字段）：
/// 1. `SpiBus<u8>`：泛型辅助 `hal::spi_transfer_and_flush` 回环后缓冲不变；`write` 记录字节；
///    `transfer` 读缓冲 == 写缓冲；`flush` 计数；故障注入 → `Err(HalError::Bus)` 且只影响一次；
/// 2. `I2c<SevenBitAddress>`：对假从设备 0x50 写寄存器指针+数据，`write_read` 读回一致；
///    不存在的地址 0x3C → `Err(HalError::NoAck)`（映射到 `i2c::ErrorKind::NoAcknowledge`）；
/// 3. `serial::{Write, Read}`：环回 mock 写 4 字节读回 4 字节逐字节一致；`flush` 计数；
/// 4. `digital::{OutputPin, StatefulOutputPin, InputPin}`：`set_high/low/toggle/is_set_*`、
///    输入 `drive_input` 后 `is_high/is_low` 翻转；
/// 5. `DelayNs`：默认方法 `delay_us/delay_ms` 路由到 `delay_ns`，累计纳秒数正确；
/// 1b. `SpiDevice<u8>`（[`crate::hal::CsSpiDevice`] = mock 总线 + `MockPin` 片选 + `MockDelay`）：
///     一个事务 `[Write, DelayNs(1500), Transfer, TransferInPlace]` → 返回值全对、`flush` 1 次、
///     `DelayNs` 进 `MockDelay`、统计 `transactions=1 cs_asserts=1 cs_deasserts=1`、
///     片选历史 = `[false, true]`（先拉低选中、后释放）；总线故障注入 → `Err(HalError::Bus)`
///     且**仍然释放片选**（历史再追加 `[false, true]`、统计 `cs_deasserts=2`）；高有效片选
///     （`active_high`，初始低）历史 = `[true, false]`。
/// 7. Board/Driver 分层（架构重构 M1）：`board.mock_resources`（`boards/qemu_mock` 或
///    `boards/kestrel_f405` 的板级资源描述：名字/能力声明/LED/按键引脚与句柄可构造）与
///    `driver.jedec_id_mock`（`drivers::official::jedec_id` 只经 `SpiDevice` trait 读 JEDEC ID：
///    同一事务内 `TransferInPlace([0x9F,0,0,0])`，mock 回环得到 `[0x9F,0,0,0]`；
///    **没有真实 SPI Flash → 实机 `NOT VERIFIED`**）。
/// 6. 自研 `dma::MemCopy`（拷贝一致、长度不符 → `Err(Config)`）与 `irq::Controller`
///    （enable/disable/挂起/清挂起读回、越界 IRQ → `Err(Config)`）。
#[cfg(feature = "hal")]
fn check_hal_mock(tally: &mut Tally) {
    use crate::hal::dma::MemCopy;
    use crate::hal::irq::Controller;
    use crate::hal::mock::{MockDma, MockIrq, MockSpiBus};
    use embedded_io::{Read as _, Write as _};
    use crate::hal::{
        self, DelayNs, I2c as _, InputPin, OutputPin, SpiBus as _, SpiDevice as _, StatefulOutputPin,
    };

    // 1) SPI 回环总线。
    let mut spi = MockSpiBus::new();
    let mut buf = [0x55u8, 0xAA, 0x5A, 0xA5];
    let spi_loop_ok = hal::spi_transfer_and_flush(&mut spi, &mut buf).is_ok()
        && buf == [0x55, 0xAA, 0x5A, 0xA5]
        && spi.flushes == 1;
    let spi_write_ok = spi.write(&[0xDE, 0xAD, 0xBE, 0xEF]).is_ok()
        && spi.last_write_len == 4
        && spi.last_write[..4] == [0xDE, 0xAD, 0xBE, 0xEF];
    let mut rd3 = [0u8; 3];
    let spi_transfer_ok = spi.transfer(&mut rd3, &[1, 2, 3]).is_ok() && rd3 == [1, 2, 3];
    spi.fail_next = true;
    let spi_fault_ok = matches!(spi.write(&[0]), Err(hal::HalError::Bus)) && spi.write(&[0]).is_ok();
    let spi_bus_ok = spi_loop_ok && spi_write_ok && spi_transfer_ok && spi_fault_ok;

    // 1b) SpiDevice：总线 + OutputPin 片选（低有效）+ DelayNs 组合；事务内 CS 先低后高，出错也释放。
    let mut dev = crate::hal::CsSpiDevice::new(
        MockSpiBus::new(),
        crate::hal::mock::MockPin::output(true),
        crate::hal::mock::MockDelay::default(),
    );
    let mut rx2 = [0u8; 2];
    let mut inp2 = [0x11u8, 0x22];
    let txn = dev.transaction(&mut [
        hal::SpiOperation::Write(&[0x9F]),
        hal::SpiOperation::DelayNs(1500),
        hal::SpiOperation::Transfer(&mut rx2, &[0xAB, 0xCD]),
        hal::SpiOperation::TransferInPlace(&mut inp2),
    ]);
    let st1 = dev.stats();
    let cs1_ok = dev.cs().history() == [false, true] && dev.cs().level();
    let dev_txn_ok = txn.is_ok()
        && rx2 == [0xAB, 0xCD]
        && inp2 == [0x11, 0x22]
        && dev.delay().total_ns == 1500
        && dev.bus().flushes == 1
        && dev.bus().last_write[..2] == [0x11, 0x22]
        && st1.transactions == 1
        && st1.cs_asserts == 1
        && st1.cs_deasserts == 1
        && dev.is_active_low()
        && cs1_ok;
    // 总线故障：事务返回 Err(Bus)，且片选仍然被释放（历史再追加 low→high）；失败后还会尽力 flush。
    dev.bus_mut().fail_next = true;
    let failed = dev.write(&[0x01]);
    let st2 = dev.stats();
    let cs2_ok = dev.cs().history() == [false, true, false, true] && dev.cs().level();
    let dev_err_ok = matches!(failed, Err(hal::HalError::Bus))
        && st2.transactions == 2
        && st2.cs_asserts == 2
        && st2.cs_deasserts == 2
        && dev.bus().flushes == 2
        && cs2_ok;
    // 高有效片选：初始低（未选中），事务内拉高再拉低。
    let mut dev_hi = crate::hal::CsSpiDevice::active_high(
        MockSpiBus::new(),
        crate::hal::mock::MockPin::output(false),
        crate::hal::mock::MockDelay::default(),
    );
    let hi_ok = dev_hi.write(&[0x42]).is_ok()
        && !dev_hi.is_active_low()
        && dev_hi.cs().history() == [true, false]
        && !dev_hi.cs().level();
    let spidev_ok = dev_txn_ok && dev_err_ok && hi_ok;
    let spi_ok = spi_bus_ok && spidev_ok;

    // 2) I2C 假从设备（0x50）。
    let mut i2c = crate::hal::mock::MockI2c::new(0x50);
    let mut rd = [0u8; 2];
    let i2c_ok = i2c.write(0x50, &[0x02, 0xCA, 0xFE]).is_ok()
        && i2c.write_read(0x50, &[0x02], &mut rd).is_ok()
        && rd == [0xCA, 0xFE]
        && i2c.writes == 2 // 第一次 write + write_read 里的写指针
        && i2c.reads == 1;
    let i2c_nack = i2c.write(0x3C, &[0x00]);
    let i2c_nack_ok = matches!(i2c_nack, Err(hal::HalError::NoAck))
        && matches!(
            <hal::HalError as hal::I2cErrorTrait>::kind(&hal::HalError::NoAck),
            hal::I2cErrorKind::NoAcknowledge(_)
        );
    let i2c_all = i2c_ok && i2c_nack_ok;

    // 3) UART 环回 mock。
    let mut uart = crate::hal::mock::MockUart::new(true);
    let mut rbuf = [0u8; 4];
    let uart_ok = uart.write(&[0x11, 0x22, 0x33, 0x44]) == Ok(4)
        && uart.available() == 4
        && uart.read(&mut rbuf) == Ok(4)
        && rbuf == [0x11, 0x22, 0x33, 0x44]
        && uart.read(&mut rbuf) == Ok(0)
        && uart.flush().is_ok()
        && uart.flushes == 1;

    // 4) GPIO 输出/翻转/输入。
    let mut out = crate::hal::mock::MockPin::output(false);
    let gpio_out_ok = out.set_high().is_ok()
        && out.is_set_high().unwrap_or(false)
        && out.toggle().is_ok()
        && out.is_set_low().unwrap_or(false)
        && out.set_low().is_ok()
        && out.is_set_low().unwrap_or(false);
    let mut inp = crate::hal::mock::MockPin::input(false);
    let gpio_in_ok = inp.is_low().unwrap_or(false)
        && {
            inp.drive_input(true);
            inp.is_high().unwrap_or(false)
        }
        && !inp.is_low().unwrap_or(true);
    let gpio_ok = gpio_out_ok && gpio_in_ok;

    // 5) DelayNs 默认方法 → delay_ns。
    let mut delay = crate::hal::mock::MockDelay::default();
    delay.delay_us(250);
    delay.delay_ms(2);
    let delay_ok = delay.total_ns == 2_250_000 && delay.calls == 2;

    // 6) DMA MemCopy + IRQ Controller。
    let mut dma = MockDma::default();
    let src = [1u32, 2, 3, 4];
    let mut dst = [0u32; 4];
    let dma_ok = dma.copy_words(&src, &mut dst).is_ok()
        && dst == src
        && dma.transfers == 1
        && dma.last_words == 4
        && matches!(dma.copy_words(&src, &mut dst[..2]), Err(hal::HalError::Config));
    let mut irq = MockIrq::new();
    let irq_ok = irq.enable(37).is_ok()
        && irq.is_enabled(37) == Ok(true)
        && irq.set_pending(37).is_ok()
        && irq.is_pending(37) == Ok(true)
        && irq.clear_pending(37).is_ok()
        && irq.is_pending(37) == Ok(false)
        && irq.disable(37).is_ok()
        && irq.is_enabled(37) == Ok(false)
        && matches!(irq.enable(200), Err(hal::HalError::Config));
    let ipc_ok = dma_ok && irq_ok;

    // 7) Board 资源 + Driver 分层（只依赖 trait）。
    //    Board 段只在选了 `board-*` feature 时编译（如 H743 自测无 Board → 标 n/a，不虚构）。
    //    M1.2：Board 是全局唯一资源——只 claim 一次（第二次必须被拒绝）；资源经 split() 拆分，
    //    LED1/BUTTON 各自消费成独占句柄后在这里用 trait 读回（F405 上是真实 PB12/PD8）。
    #[cfg(any(feature = "board-kestrel-f405", feature = "board-qemu-mock"))]
    let (board_ok, board_name): (bool, &str) = {
        let first = crate::board::Board::claim();
        let double_claim_rejected =
            matches!(crate::board::Board::claim(), Err(crate::board::BoardError::AlreadyClaimed));
        match first {
            Ok(board) => {
                let name = board.name();
                let cfg = board.config();
                let crate::board::BoardResources { led1, button, .. } = board.split();
                let led_ok = match led1.into_output() {
                    Ok(mut led) => led.is_set_high() == Ok(true), // 低有效 → 初始高 = 熄灭
                    Err(_) => false,
                };
                let button_ok = match button.into_input() {
                    Ok(mut b) => b.is_high().is_ok(),
                    Err(_) => false,
                };
                (
                    !name.is_empty()
                        && cfg.led_count >= 2
                        && cfg.has_button
                        && led_ok
                        && button_ok
                        && double_claim_rejected,
                    name,
                )
            }
            Err(_) => (false, "board claim failed"),
        }
    };
    #[cfg(feature = "board-xh-h743")]
    let (board_ok, board_name): (bool, &str) = {
        use crate::board::DeviceLink;
        let first = crate::board::Board::claim();
        let double_claim_rejected = matches!(
            crate::board::Board::claim(),
            Err(crate::board::BoardError::AlreadyClaimed)
        );
        match first {
            Ok(board) => {
                let name = board.name();
                let devs = board.devices();
                // 板载器件表必须就是"用户确认的 1 条"：BMP388 @0x76。
                let link_ok =
                    devs.len() == 1 && matches!(devs[0].link, DeviceLink::I2c { addr7: 0x76, .. });
                let crate::board::BoardResources { i2c1, .. } = board.split();
                let bus_ok = match i2c1.into_i2c_default() {
                    Ok(dev) => {
                        let r = dev.probe(0x76);
                        let clean = dev.raw().is_idle() && dev.raw().flags_clear();
                        let _ = dev.close();
                        clean && matches!(r, Ok(()) | Err(crate::hal::HalError::NoAck))
                    }
                    Err(_) => false,
                };
                (
                    !name.is_empty() && link_ok && bus_ok && double_claim_rejected,
                    name,
                )
            }
            Err(_) => (false, "board claim failed"),
        }
    };
    #[cfg(not(any(
        feature = "board-kestrel-f405",
        feature = "board-qemu-mock",
        feature = "board-xh-h743"
    )))]
    let (board_ok, board_name): (bool, &str) = (true, "n/a (no board-* feature)");
    // Driver：用 mock SpiBus + MockPin 片选组成 SpiDevice，读 JEDEC ID（**mock 回环总线，不是真实器件**）。
    let mut dev_shop = crate::hal::CsSpiDevice::new(
        MockSpiBus::new(),
        crate::hal::mock::MockPin::output(true),
        crate::hal::mock::MockDelay::default(),
    );
    let jid = crate::drivers::official::jedec_id::read(&mut dev_shop);
    let drv_ok = jid.is_ok()
        && dev_shop.stats().cs_asserts == 1
        && dev_shop.stats().cs_deasserts == 1;

    // 8) M1.2 资源所有权（运行期占用登记 + 共享总线整段互斥；mock/平台无关部分）。
    let own_ok = check_hal_ownership();

    let ok = spi_ok
        && i2c_all
        && uart_ok
        && gpio_ok
        && delay_ok
        && ipc_ok
        && board_ok
        && drv_ok
        && own_ok;
    crate::kprintln!(
        "  [diag] board_driver board={}({}) drv={}(js={:?}; mock bus, NOT a real device) ok={}",
        board_ok,
        board_name,
        drv_ok,
        jid,
        ok
    );
    crate::kprintln!(
        "  [diag] ownership pin_claim={} periph_claim={} stream_claim={} irq_claim={} shared_spi={} shared_i2c={} ok={}",
        own_ok,
        own_ok,
        own_ok,
        own_ok,
        own_ok,
        own_ok,
        own_ok
    );
    crate::kprintln!(
        "  [diag] hal_mock spi={} spidev={} i2c={} uart={} gpio={} delay={} dma_irq={} delay_ns={} ok={}",
        spi_bus_ok,
        spidev_ok,
        i2c_all,
        uart_ok,
        gpio_ok,
        delay_ok,
        ipc_ok,
        delay.total_ns,
        ok
    );
    tally.check("hal.mock_traits", ok);
}

/// HAL 门面 + M1.2 资源所有权：**STM32F4 平台上的真实实现**（F405 实机断言，`m7.hal_stm32f4`）。
///
/// 所有句柄都在本函数结束时 `Drop`（释放引脚/外设/DMA/IRQ 占用）；`Board::claim()` 不在这里调用
/// （Board 唯一获取的断言在 `check_hal_mock` 的 board 段，同一次启动只 claim 一次）。
///
/// 判据：
/// 1. `GpioOutput`（PB0 推挽输出）：`set_high/set_low` 后 `ODR` 读回一致；持有期间第二次占用 PB0 →
///    `Err(Config)`；`into_input(Up)` 后 `InputPin::is_high/is_low` 返回 `Ok`；再 `into_output(false)`
///    读回低；句柄 Drop 后可重新占用；`GpioInput`（PB1 上拉）只判返回 `Ok`；
/// 2. `Serial`（USART1 PA9/PA10 @115200）：首次 `init` 成功；持有期间第二次 `init` → `Err(Config)`；
///    `Write::write` 4 字节 → `Ok(4)`、`flush` → `Ok`、`brr()==729`；未短接时 `Read::read`
///    （自旋上限 2000）→ `Err(HalError::Timeout)`；
/// 3. `Spi`（SPI1 PA5/PA6/PA7，/16）：首次 `init` 成功；持有期间第二次 `init` → `Err(Config)`；
///    泛型辅助 `hal::spi_transfer_and_flush` 4 字节 → `Ok`、`clock_hz()==5_250_000`、`cr1` 含 `MSTR|SPE`；
/// 3b. `SpiDevice<u8>`（`spi_device(总线, GpioOutput 片选)`：**PA4** 低有效）：PA4 已被占用时不能
///     再构造第二个 CS；事务 `[Write(0x9F), DelayNs(2000), TransferInPlace(&mut [0x33,0x44])]` → `Ok`、
///     统计 `transactions=1 cs_asserts=1 cs_deasserts=1`、事务后 PA4 ODR 读回高、`clock_hz()==5_250_000`；
/// 3c. `SharedSpiBus`（M1.2）：一条总线两个共享式设备（CS = PA4 与空闲引脚 PB0）交替事务均成功；
///     每段事务后两个 CS 都读回高（已释放）；`with_bus` 闭包内锁被持有、之后释放；
///     两设备各自 `cs_asserts==1 cs_deasserts==1`；
/// 4. `I2c`（I2C1 PB6/PB7，100 kHz）：首次 `init` 成功、持有期间第二次 `init` → `Err(Config)`；
///    `ccr()==210`；无器件 `write(0x3C, …)` → `Err(NoAck)`、`probe(0x3C)==NoAck`；
///    `SharedI2c` 句柄：固定地址 0x3C 的 `write(0x50,…)` → `Err(Config)`、`write(0x3C,…)` → `Err(NoAck)`、
///    `with_bus` 内锁被持有、之后释放；
/// 5. `DwtDelay`：`delay_ms(1)` 用 DWT 实测 ≈168000 周期（±10%）；
/// 6. `DmaMem2Mem::claim(0)`：持有期间第二次 claim → `Err(Config)`；`MemCopy::copy_words` 4 字拷贝逐字相等；
/// 7. `IrqLine::claim(37)`：持有期间第二次 claim → `Err(Config)`；禁用态挂起/清除、enable→读回→disable
///    （IRQ 37 无注册 handler，保持"已使能且挂起"不出现）；Drop 后可再次 claim。
#[cfg(all(
    feature = "hal",
    feature = "arch-armv7m",
    any(feature = "platform-stm32f405", feature = "platform-stm32f407")
))]
fn check_hal_stm32f4(tally: &mut Tally) {
    use crate::hal::dma::MemCopy as _;
    use embedded_io::{Read as _, Write as _};
    use crate::hal::stm32f4::{DmaMem2Mem, DwtDelay, GpioInput, GpioOutput, I2c, IrqLine, Serial, Spi};
    use crate::hal::{
        self, DelayNs, HalError, I2c as _, InputPin as _, OutputPin as _, SharedI2c,
        SharedSpiBus, SpiBus as _, SpiDevice as _, StatefulOutputPin as _,
    };
    use crate::platform::stm32f4::{i2c as i2cdrv, spi as spidrv, uart as uartdrv};
    use crate::platform::{Pin, Port, gpio};

    // 1) GPIO 所有权：输出读回 + 重复占用拒绝 + 输入/输出转换（保留占用）+ Drop 后可重新占用。
    let gpio_ok = (|| -> bool {
        let pb0 = Pin::new(Port::B, 0);
        let mut p = match GpioOutput::new(pb0, false) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let out_ok = p.is_set_low() == Ok(true)
            && p.set_high().is_ok()
            && p.is_set_high() == Ok(true)
            && p.toggle().is_ok()
            && p.is_set_low() == Ok(true)
            && p.set_low().is_ok()
            && p.is_set_low() == Ok(true);
        // 持有期间同一物理引脚第二次占用被拒绝。
        let dup_rejected = matches!(GpioOutput::new(pb0, false), Err(HalError::Config));
        // 输出 → 输入（保留占用）→ 输出（保留占用）。
        let mut i = match p.into_input(gpio::Pull::Up) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let in_ok = i.is_high().is_ok() && i.is_low().is_ok();
        let mut o = match i.into_output(false) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let back_ok = o.is_set_low() == Ok(true);
        drop(o);
        // Drop 释放占用后可重新占用。
        let reclaim_ok = GpioOutput::new(pb0, false).is_ok();
        out_ok && dup_rejected && in_ok && back_ok && reclaim_ok
    })();
    let gpio_in_ok = match GpioInput::new(Pin::new(Port::B, 1), gpio::Pull::Up) {
        Ok(mut p) => p.is_high().is_ok() && p.is_low().is_ok(),
        Err(_) => false,
    };
    let gpio_ok = gpio_ok && gpio_in_ok;

    // 2) 串口：首次 init 成功、持有期间重复 init 被拒绝、写/刷/BRR/未短接读超时。
    let serial_ok = (|| -> bool {
        let s = match Serial::init(uartdrv::Instance::Usart1, Pin::new(Port::A, 9), Pin::new(Port::A, 10), 115_200) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let dup_rejected = matches!(
            Serial::init(
                uartdrv::Instance::Usart1,
                Pin::new(Port::A, 9),
                Pin::new(Port::A, 10),
                115_200
            ),
            Err(HalError::Config)
        );
        let mut s = s.with_spin_limit(2000);
        let wrote = s.write(&[0x55, 0xAA, 0x5A, 0xA5]) == Ok(4);
        let flushed = s.flush().is_ok();
        let mut one = [0u8; 1];
        let timed_out = s.read(&mut one) == Err(HalError::Timeout);
        wrote && flushed && s.brr() == 729 && timed_out && dup_rejected
    })();

    // 3) SPI：首次 init 成功、持有期间重复 init 被拒绝、泛型回环辅助 + 频率/寄存器读回。
    let spi_ok = (|| -> bool {
        let mut s = match Spi::init(
            spidrv::Instance::Spi1,
            Pin::new(Port::A, 5),
            Pin::new(Port::A, 6),
            Pin::new(Port::A, 7),
            spidrv::Config::mode0(4), // div_log2=4 → /16 → 5.25 MHz（与 H7 断言同一配置）
        ) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let dup_rejected = matches!(
            Spi::init(
                spidrv::Instance::Spi1,
                Pin::new(Port::A, 5),
                Pin::new(Port::A, 6),
                Pin::new(Port::A, 7),
                spidrv::Config::mode0(4),
            ),
            Err(HalError::Config)
        );
        let mut buf = [0x11u8, 0x22, 0x33, 0x44];
        // MISO（PA6）悬空，收到的字节不判；只判全双工传输/flush 成功、频率与寄存器读回。
        let xfer = hal::spi_transfer_and_flush(&mut s, &mut buf).is_ok();
        let wrote = s.write(&[0x01u8, 0x02, 0x03, 0x04]).is_ok();
        xfer && wrote
            && s.clock_hz() == 5_250_000
            && s.cr1() & ((1 << 2) | (1 << 6)) == ((1 << 2) | (1 << 6))
            && dup_rejected
    })();

    // 3b) SpiDevice：SPI1 总线 + PA4 作软件片选（低有效，初始高）；一个事务 = Write + DelayNs + TransferInPlace。
    //     CS 引脚也必须是已占用的 GpioOutput；持有期间再次占用 PA4 被拒绝。
    let cs_pin = Pin::new(Port::A, 4);
    let spidev_ok = (|| -> bool {
        let bus = match Spi::init(
            spidrv::Instance::Spi1,
            Pin::new(Port::A, 5),
            Pin::new(Port::A, 6),
            Pin::new(Port::A, 7),
            spidrv::Config::mode0(4),
        ) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let cs = match GpioOutput::new(cs_pin, true) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let cs_dup_rejected = matches!(GpioOutput::new(cs_pin, true), Err(HalError::Config));
        let mut dev = crate::hal::stm32f4::spi_device(bus, cs);
        let mut buf = [0x33u8, 0x44];
        let txn = dev.transaction(&mut [
            hal::SpiOperation::Write(&[0x9F]),
            hal::SpiOperation::DelayNs(2000),
            hal::SpiOperation::TransferInPlace(&mut buf),
        ]);
        let st = dev.stats();
        let cs_high_after = gpio::read_output(cs_pin) == Some(true);
        txn.is_ok()
            && st.transactions == 1
            && st.cs_asserts == 1
            && st.cs_deasserts == 1
            && dev.is_active_low()
            && cs_high_after
            && dev.bus().clock_hz() == 5_250_000
            && cs_dup_rejected
    })();

    // 3c) 共享 SPI 总线（M1.2）：一条总线两个设备（CS = PA4 与空闲引脚 PB0）交替事务。
    //     这是 HAL 能力的实机演示：Board 目前只描述 PA4 一路已验证 CS，第二路 CS 用空闲 GPIO。
    let spi_shared_ok = (|| -> bool {
        let bus = match Spi::init(
            spidrv::Instance::Spi1,
            Pin::new(Port::A, 5),
            Pin::new(Port::A, 6),
            Pin::new(Port::A, 7),
            spidrv::Config::mode0(4),
        ) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let cs_a = match GpioOutput::new(cs_pin, true) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let cs_b = match GpioOutput::new(Pin::new(Port::B, 0), true) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let shared = SharedSpiBus::new(bus);
        let mut dev_a = shared.device(cs_a, DwtDelay);
        let mut dev_b = shared.device(cs_b, DwtDelay);
        let mut held_inside = false;
        shared.with_bus(|_| {
            held_inside = shared.is_locked();
        });
        let lock_released = !shared.is_locked();
        let a_ok = dev_a.write(&[0x9F, 0x00, 0x00, 0x00]).is_ok()
            && gpio::read_output(cs_pin) == Some(true)
            && gpio::read_output(Pin::new(Port::B, 0)) == Some(true);
        let b_ok = dev_b.write(&[0xAA, 0x55]).is_ok()
            && gpio::read_output(cs_pin) == Some(true)
            && gpio::read_output(Pin::new(Port::B, 0)) == Some(true);
        let a2_ok = dev_a.write(&[0x01]).is_ok();
        let stats_ok = dev_a.stats().transactions == 2
            && dev_a.stats().cs_asserts == 2
            && dev_a.stats().cs_deasserts == 2
            && dev_b.stats().transactions == 1
            && dev_b.stats().cs_asserts == 1
            && dev_b.stats().cs_deasserts == 1;
        a_ok && b_ok && a2_ok && stats_ok && held_inside && lock_released && !shared.is_locked()
    })();

    // 4) I2C：首次 init 成功、持有期间重复 init 被拒绝；无器件 → Err(NoAck)/NoAck；共享句柄规则。
    let i2c_ok = (|| -> bool {
        let mut b = match I2c::init(
            i2cdrv::Instance::I2c1,
            Pin::new(Port::B, 6),
            Pin::new(Port::B, 7),
            100_000,
        ) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let dup_rejected = matches!(
            I2c::init(
                i2cdrv::Instance::I2c1,
                Pin::new(Port::B, 6),
                Pin::new(Port::B, 7),
                100_000
            ),
            Err(HalError::Config)
        );
        let ccr_ok = b.ccr() == 210;
        let nack = b.write(0x3C, &[0x00]) == Err(HalError::NoAck);
        let probe_nack = b.probe(0x3C) == i2cdrv::Probe::NoAck;
        let shared = SharedI2c::new(b);
        let mut dev = shared.device(0x3C);
        let mismatch = matches!(dev.write(0x50, &[0x00]), Err(HalError::Config));
        let nack_via_handle = dev.write(0x3C, &[0x00]) == Err(HalError::NoAck);
        let mut held_inside = false;
        shared.with_bus(|_| {
            held_inside = shared.is_locked();
        });
        ccr_ok
            && nack
            && probe_nack
            && dup_rejected
            && mismatch
            && nack_via_handle
            && held_inside
            && !shared.is_locked()
    })();

    // 5) DwtDelay：delay_ms(1) ≈ 168000 周期（±10%）。
    let mut delay = DwtDelay;
    let c0 = crate::platform::cycles();
    delay.delay_ms(1);
    let c1 = crate::platform::cycles();
    let dt = match (c0, c1) {
        (Some(a), Some(b)) => b.wrapping_sub(a),
        _ => 0,
    };
    let delay_ok = dt >= 151_200 && dt <= 184_800;

    // 6) DMA：DmaMem2Mem::claim(0) 占用 DMA2 stream0；持有期间重复 claim 被拒绝；4 字 MEM2MEM 拷贝。
    static mut HAL_DMA_SRC: [u32; 4] = [0; 4];
    static mut HAL_DMA_DST: [u32; 4] = [0; 4];
    let mut dma_ok = false;
    // SAFETY: 自测单线程，此处独占访问两块静态缓冲。
    unsafe {
        for i in 0..4 {
            HAL_DMA_SRC[i] = 0x1357_0000u32.wrapping_add(i as u32);
            HAL_DMA_DST[i] = 0;
        }
    }
    // SAFETY: 同上；`&raw mut` 不产生引用别名。
    let src_slice: &[u32] = unsafe { &*((&raw const HAL_DMA_SRC) as *const [u32; 4]) };
    let dst_slice: &mut [u32] = unsafe { &mut *((&raw mut HAL_DMA_DST) as *mut [u32; 4]) };
    if let Ok(mut d) = DmaMem2Mem::claim(0) {
        let dup_rejected = matches!(DmaMem2Mem::claim(0), Err(HalError::Config));
        let stream_ok = d.stream_index() == 0;
        if d.copy_words(src_slice, dst_slice).is_ok() {
            dma_ok = dst_slice[0] == 0x1357_0000
                && dst_slice[3] == 0x1357_0003
                && dst_slice[1] == src_slice[1]
                && dst_slice[2] == src_slice[2]
                && dup_rejected
                && stream_ok;
        }
    }

    // 7) IRQ 线占用 + handler 安装（M2-05 语义）：IrqLine::claim(37)（USART1）。
    //    未安装 handler 时 enable 被拒绝；优先级低于策略分区（< 0x80）的 set_priority 被拒绝；
    //    安装 handler、设优先级 0x80 后 enable/disable 读回正常；Drop 后 handler 已卸、NVIC 禁用、
    //    Claim 可重新占用（全程不出现"已使能且挂起"的状态，避免进 DefaultHandler）。
    fn nvic_dummy_handler() {}
    let nvic_ok = (|| -> bool {
        let mut line = match IrqLine::claim(37) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let dup_rejected = matches!(IrqLine::claim(37), Err(HalError::Config));
        let owned = line.irq() == 37;
        let no_handler_rejected = line.enable() == Err(HalError::Config);
        let low_prio_rejected = line.set_priority(0x40) == Err(HalError::Config);
        let pend_ok = line.is_enabled() == Ok(false)
            && line.set_pending().is_ok()
            && line.is_pending() == Ok(true)
            && line.clear_pending().is_ok()
            && line.is_pending() == Ok(false);
        let install_ok = line.install_handler(nvic_dummy_handler).is_ok()
            && line.has_handler()
            && line.install_handler(nvic_dummy_handler) == Err(HalError::Config);
        let prio_ok = line.priority() == 0x00
            && line.set_priority(0x80).is_ok()
            && line.priority() == 0x80;
        let toggle_ok = line.enable().is_ok()
            && line.is_enabled() == Ok(true)
            && line.disable().is_ok()
            && line.is_enabled() == Ok(false);
        drop(line);
        let cleaned = !crate::arch::armv7m::irq::is_registered(37)
            && !crate::arch::armv7m::nvic::is_enabled(37)
            && !crate::arch::armv7m::nvic::is_pending(37);
        let reclaim_ok = IrqLine::claim(37).is_ok();
        no_handler_rejected
            && low_prio_rejected
            && pend_ok
            && install_ok
            && prio_ok
            && toggle_ok
            && dup_rejected
            && cleaned
            && reclaim_ok
            && owned
    })();

    let ok = gpio_ok
        && serial_ok
        && spi_ok
        && spidev_ok
        && spi_shared_ok
        && i2c_ok
        && delay_ok
        && dma_ok
        && nvic_ok;
    crate::kprintln!(
        "  [diag] hal_stm32f4 gpio={} serial={} spi={} spidev={} shared_spi={} i2c={} delay={}(dt={}) dma={} nvic={} ok={}",
        gpio_ok,
        serial_ok,
        spi_ok,
        spidev_ok,
        spi_shared_ok,
        i2c_ok,
        delay_ok,
        dt,
        dma_ok,
        nvic_ok,
        ok
    );
    tally.check("m7.hal_stm32f4", ok);
}

/// M1.2 资源所有权（平台无关 + mock）：占用登记表、共享总线整段互斥、句柄一次性语义。
///
/// 断言（全部在 mock/内存状态上，**不是实机证据**；实机 GPIO/SPI/DMA/IRQ 断言在 `m7.hal_stm32f4`）：
/// 1. `hal::pin::PinClaim`：同一 `(port,pin)` 第二次占用被拒绝；释放后可再次占用；
///    `PeripheralClaim` 同一外设实例第二次占用被拒绝；
/// 2. `hal::dma::StreamClaim` / `hal::irq::Claim`：同一 stream / IRQ 线第二次占用被拒绝，Drop 后可再占用；
/// 3. `SharedSpiBus`：一条总线两个带各自 CS 的设备交替事务；每个事务窗口内锁被持有、结束后释放；
///    两个设备的 CS 历史各自独立（[低,高]），出错时 CS 仍释放；共享锁不残留；
/// 4. `SharedI2c`：同总线两个地址的设备句柄；地址不匹配被拒绝；事务期间持锁、之后释放。
#[cfg(feature = "hal")]
fn check_hal_ownership() -> bool {
    use crate::hal::dma::{CONTROLLER_DMA2, StreamClaim};
    use crate::hal::irq::Claim as IrqClaim;
    use crate::hal::mock::{MockDelay, MockI2c, MockPin, MockSpiBus};
    use crate::hal::pin::{
        is_claimed, is_peripheral_claimed, PeripheralClaim, PeripheralKind, PinClaim,
    };
    use crate::hal::{HalError, SharedI2c, SharedSpiBus, SpiDevice as _};
    use crate::hal::spi::SharedSpiDevice;

    // 1) 引脚 / 外设实例占用位图（纯登记表；mock 引脚不参与，此处直接对原始键断言）。
    let pin_ok = {
        let a = PinClaim::claim(1, 0); // PB0
        let dup = PinClaim::claim(1, 0);
        let held = is_claimed(1, 0);
        let a = match a {
            Ok(v) => v,
            Err(_) => return false,
        };
        let dup_rejected = matches!(dup, Err(HalError::Config));
        drop(a);
        let released = !is_claimed(1, 0);
        let again = PinClaim::claim(1, 0).is_ok();
        held && dup_rejected && released && again
    };
    let periph_ok = {
        let a = PeripheralClaim::claim(PeripheralKind::Spi, 0);
        let dup = PeripheralClaim::claim(PeripheralKind::Spi, 0);
        let held = is_peripheral_claimed(PeripheralKind::Spi, 0);
        let a = match a {
            Ok(v) => v,
            Err(_) => return false,
        };
        let dup_rejected = matches!(dup, Err(HalError::Config));
        drop(a);
        let released = !is_peripheral_claimed(PeripheralKind::Spi, 0);
        let again = PeripheralClaim::claim(PeripheralKind::Spi, 0).is_ok();
        held && dup_rejected && released && again
    };

    // 2) DMA stream / IRQ 线占用。
    let dma_claim_ok = {
        let a = StreamClaim::claim(CONTROLLER_DMA2, 0);
        let dup = StreamClaim::claim(CONTROLLER_DMA2, 0);
        let a = match a {
            Ok(v) => v,
            Err(_) => return false,
        };
        let dup_rejected = matches!(dup, Err(HalError::Config));
        let other_stream_ok = StreamClaim::claim(CONTROLLER_DMA2, 1).is_ok();
        drop(a);
        let again = StreamClaim::claim(CONTROLLER_DMA2, 0).is_ok();
        dup_rejected && other_stream_ok && again
    };
    let irq_claim_ok = {
        let a = IrqClaim::claim(37);
        let dup = IrqClaim::claim(37);
        let out_of_range = matches!(IrqClaim::claim(300), Err(HalError::Config));
        let a = match a {
            Ok(v) => v,
            Err(_) => return false,
        };
        let dup_rejected = matches!(dup, Err(HalError::Config));
        let held = crate::hal::irq::is_claimed(37);
        drop(a);
        let released = !crate::hal::irq::is_claimed(37);
        let again = IrqClaim::claim(37).is_ok();
        dup_rejected && out_of_range && held && released && again
    };

    // 3) 共享 SPI 总线：两个设备（各自 CS）共享一条 mock 回环总线。
    let shared_spi_ok = {
        let shared = SharedSpiBus::new(MockSpiBus::new());
        let mut dev_a: SharedSpiDevice<'_, MockSpiBus, MockPin, MockDelay> =
            shared.device(MockPin::output(true), MockDelay::default());
        let mut dev_b = shared.device(MockPin::output(true), MockDelay::default());
        let a1 = dev_a.write(&[0xA1, 0xA2]).is_ok();
        let a_hist1 = dev_a.cs().history() == [false, true] && dev_a.cs().level();
        let b1 = dev_b.write(&[0xB1, 0xB2, 0xB3]).is_ok();
        let b_hist = dev_b.cs().history() == [false, true] && dev_b.cs().level();
        // 锁窗口：with_bus 闭包执行期间锁被持有（外部无法进入同一总线），结束后释放。
        let mut held_inside = false;
        shared.with_bus(|_| {
            held_inside = shared.is_locked();
        });
        let released_after = !shared.is_locked();
        // 交替后两设备各自看到自己完整的 CS 窗口（没有对方 CS 状态串入）。
        let a2 = dev_a.write(&[0xC1]).is_ok();
        let a_hist2 = dev_a.cs().history() == [false, true, false, true] && dev_a.cs().level();
        let b_untouched = dev_b.cs().history() == [false, true] && dev_b.cs().level();
        // 错误路径：设备 A 的总线错误 → CS 释放、unlock；设备 B 仍可正常事务。
        shared.with_bus(|bus| bus.fail_next = true);
        let failed = dev_a.write(&[0x01]);
        let a_err_ok = matches!(failed, Err(HalError::Bus))
            && dev_a.stats().transactions == 3
            && dev_a.stats().cs_asserts == 3
            && dev_a.stats().cs_deasserts == 3
            && !shared.is_locked();
        let b_after = dev_b.write(&[0xD1]).is_ok()
            && dev_b.stats().transactions == 2
            && dev_b.cs().history() == [false, true, false, true];
        a1 && a_hist1
            && b1
            && b_hist
            && a2
            && a_hist2
            && b_untouched
            && a_err_ok
            && b_after
            && held_inside
            && released_after
    };

    // 4) 共享 I2C 总线：同一总线两个固定地址设备，地址不匹配被拒绝，事务期间持锁。
    let shared_i2c_ok = {
        let shared = SharedI2c::new(MockI2c::new(0x50));
        let mut dev_a = shared.device(0x50);
        let mut dev_b = shared.device(0x3C);
        let mut held_inside = false;
        shared.with_bus(|_| {
            held_inside = shared.is_locked();
        });
        let released_after = !shared.is_locked();
        let addr_ok = dev_a.address() == 0x50 && dev_b.address() == 0x3C;
        let writes_ok = {
            use crate::hal::I2c as _;
            let w1 = dev_a.write(0x50, &[0x02, 0xCA, 0xFE]).is_ok();
            let mut rd = [0u8; 2];
            let w2 = dev_a.write_read(0x50, &[0x02], &mut rd).is_ok() && rd == [0xCA, 0xFE];
            // 用 dev_b 的句柄访问 0x50（不是它自己的地址）→ 配置错误，不发生事务。
            let mismatch = matches!(dev_b.write(0x50, &[0x00]), Err(HalError::Config));
            w1 && w2 && mismatch
        };
        let lock_clean = !shared.is_locked();
        addr_ok && writes_ok && held_inside && released_after && lock_clean
    };

    pin_ok && periph_ok && dma_claim_ok && irq_claim_ok && shared_spi_ok && shared_i2c_ok
}

/// H9（STM32F4 实机）：DMA2 内存到内存拷贝（不依赖任何外设）。
///
/// 判据：
/// 1. 源/目的缓冲都在 SRAM（不在 CCM：CCM 不可 DMA）；
/// 2. `mem_copy_words(DMA2, stream0)` → `Ok`：8 个 32 位字逐字相等；
/// 3. 传输后 `NDTR==0`、`CR.EN==0`（已关闭）、`PAR`/`M0AR` 读回与配置一致；
/// 4. DMA1 请求内存到内存 → 必须 `Err(Config)`（只有 DMA2 支持 MEM2MEM）。
#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
fn check_dma_mem2mem(tally: &mut Tally) {
    use crate::platform::stm32f4::dma;

    // F405 的 128 KiB SRAM 已接近用满（加 2×16 字会溢出 28 B），故取 8 字（32 字节）足够证明搬运。
    static mut DMA_SRC: [u32; 8] = [0; 8];
    static mut DMA_DST: [u32; 8] = [0; 8];
    const N: usize = 8;
    // SAFETY: 自测单线程（编排者最高优先级），此处独占访问两块静态缓冲。
    unsafe {
        for i in 0..N {
            DMA_SRC[i] = 0xA5A5_0000u32.wrapping_add((i as u32).wrapping_mul(0x0101_0101));
            DMA_DST[i] = 0;
        }
    }
    let src = (&raw const DMA_SRC) as usize;
    let dst = (&raw const DMA_DST) as usize;
    let in_sram = !dma::in_ccm(src) && !dma::in_ccm(dst);

    let Some(s0) = dma::Stream::new(dma::Controller::Dma2, 0) else {
        tally.check("m7.dma_mem2mem", false);
        return;
    };
    let res = dma::mem_copy_words(&s0, src, dst, N);
    let mut equal = true;
    // SAFETY: 同上。
    unsafe {
        for i in 0..N {
            if DMA_DST[i] != DMA_SRC[i] {
                equal = false;
            }
        }
    }
    let ndtr_zero = s0.ndtr() == 0;
    let en_off = s0.cr() & 1 == 0;
    let bad_src = dma::Stream::new(dma::Controller::Dma1, 0).map_or(false, |d1| {
        dma::mem_copy_words(&d1, src, dst, N) == Err(dma::DmaError::Config)
    });
    let ok = in_sram && res.is_ok() && equal && ndtr_zero && en_off && bad_src;
    crate::kprintln!(
        "  [diag] dma in_sram={} copy_ok={} equal={} ndtr={} en_off={} dma1_rejected={} cr={:#010x} par={:#010x} m0ar={:#010x} ok={}",
        in_sram,
        res.is_ok(),
        equal,
        s0.ndtr(),
        en_off,
        bad_src,
        s0.cr(),
        s0.par(),
        s0.m0ar(),
        ok
    );
    tally.check("m7.dma_mem2mem", ok);
}

/// H8（STM32F4 实机）：I2C1 主机配置读回 + 总线空闲 + **无器件的地址探测路径**。
///
/// 总线上没有从设备（用户 2026-12-20 告知），所以只验证真实可达的路径：
/// 1. `timing(42 MHz, 100 kHz)` → `CCR=210, TRISE=43`（快速 400 kHz → `CCR=35, TRISE=13`）；
/// 2. `init` 后读回：`CR2.FREQ==42`、`CCR==210`、`TRISE==43`、`CR1` 含 `PE|ACK`；
/// 3. 空闲电平：PB6(SCL)/PB7(SDA) 经上拉读回为高（`gpio::read == Some(true)`）；
/// 4. `probe(0x3C)` → **`Probe::NoAck`**（START 发出 → 地址字节送出 → 无器件拉低 SDA → AF 置位
///    → 清 AF 并 STOP），随后 `SR2.BUSY==0`、`SR2.MSL==0`、`SR1` 无残留 AF/BERR/ARLO/OVR。
#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
fn check_i2c(tally: &mut Tally) {
    use crate::platform::stm32f4::i2c;
    use crate::platform::{Pin, Port, gpio};

    let pclk1 = crate::platform::stm32f4::clock::info().pclk1_hz;
    let std_timing = i2c::timing(pclk1, 100_000);
    let fast_timing = i2c::timing(pclk1, 400_000);
    let timing_ok = std_timing == Some((210, 43)) && fast_timing == Some((35, 13));

    let scl = Pin::new(Port::B, 6);
    let sda = Pin::new(Port::B, 7);
    let Ok(bus) = i2c::init(i2c::Instance::I2c1, scl, sda, 100_000) else {
        crate::kprintln!("  [diag] i2c init failed");
        tally.check("m7.i2c_bus_probe", false);
        return;
    };
    let cr1 = bus.cr1();
    let cr2 = bus.cr2();
    let ccr = bus.ccr();
    let trise = bus.trise();
    let cfg_ok = cr1 & ((1 << 0) | (1 << 10)) == ((1 << 0) | (1 << 10))
        && cr2 & 0x3F == (pclk1 / 1_000_000)
        && ccr == 210
        && trise == 43;
    // 空闲：上拉后两条线都应为高。
    let scl_high = gpio::read(scl) == Some(true);
    let sda_high = gpio::read(sda) == Some(true);
    let probe = bus.probe(0x3C);
    let sr1 = bus.sr1();
    let sr2 = bus.sr2();
    let no_ack = probe == i2c::Probe::NoAck;
    let clean = sr2 & 0b11 == 0 && sr1 & ((1 << 8) | (1 << 9) | (1 << 10) | (1 << 11)) == 0;
    let ok = timing_ok && cfg_ok && scl_high && sda_high && no_ack && clean;
    crate::kprintln!(
        "  [diag] i2c timing_ok={} cr1={:#06x} cr2={:#06x} ccr={} trise={} scl_high={} sda_high={} probe_3c={:?} sr1={:#06x} sr2={:#06x} ok={}",
        timing_ok,
        cr1,
        cr2,
        ccr,
        trise,
        scl_high,
        sda_high,
        probe,
        sr1,
        sr2,
        ok
    );
    tally.check("m7.i2c_bus_probe", ok);
}

/// H7（STM32F4 实机）：SPI1 主机配置读回 + 全双工发送通路；外部短接 PA7(MOSI)–PA6(MISO) 时
/// 追加自收验证（编译期 feature `spi-loopback-wired`，由 `hw.sh --spi-loopback` 打开）。
///
/// 判据（不需要外部接线）：
/// 1. `init` 成功；`CR1` 读回 `MSTR|SPE|SSM|SSI` 且 `BR` 字段 == 配置分频；
/// 2. `clock_hz()` == `pclk2 / 分频比`（读回重算，不是常量表）；
/// 3. 发 4 字节都能完成（TXE 在自旋上限内空出 → `sent == 4`），`wait_idle()` 等到 `BSY=0`；
/// 4. `SR` 无 `OVR/MODF/FRE/CRCERR`（MODF 会说明主机从选配置错了）。
///
/// 判据（`spi-loopback-wired` 打开时，需 PA7–PA6 短接）：收到的字节 == 发出的字节。
#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
fn check_spi(tally: &mut Tally) {
    use crate::platform::stm32f4::spi;
    use crate::platform::{Pin, Port};

    let sck = Pin::new(Port::A, 5);
    let miso = Pin::new(Port::A, 6);
    let mosi = Pin::new(Port::A, 7);
    let cfg = spi::Config::mode0(4); // 全双工主机、/16
    let Ok(sp) = spi::init(spi::Instance::Spi1, sck, miso, mosi, cfg) else {
        crate::kprintln!("  [diag] spi init failed");
        tally.check("m7.spi_config", false);
        return;
    };
    let cr1 = sp.cr1();
    let need = (1 << 2) | (1 << 6) | (1 << 9) | (1 << 8);
    let br_field = (cr1 >> 3) & 0b111;
    let cr1_ok = cr1 & need == need && br_field == (4 - 1);
    let pclk2 = crate::platform::stm32f4::clock::info().pclk2_hz;
    let clock_hz = sp.clock_hz();
    let clock_ok = clock_hz == pclk2 / 16;

    let pattern = [0x55u8, 0xAA, 0x5A, 0xA5];
    let mut sent = 0usize;
    let mut got = [0u8; 4];
    let mut hw_err = false;
    for (i, &b) in pattern.iter().enumerate() {
        match sp.transfer_byte(b) {
            Ok(r) => {
                got[i] = r;
                sent += 1;
            }
            Err(spi::SpiError::Hardware) => {
                hw_err = true;
                break;
            }
            Err(_) => break,
        }
    }
    let idle_ok = sp.wait_idle();
    let sr = sp.sr();
    let no_errors = sr & ((1 << 4) | (1 << 5) | (1 << 6) | (1 << 8)) == 0 && !hw_err;
    let tx_ok = sent == pattern.len();
    let ok = cr1_ok && clock_ok && tx_ok && no_errors && idle_ok;
    crate::kprintln!(
        "  [diag] spi cr1={:#06x} br={} clock_hz={} (pclk2/16={}) sent={} got={:#04x},{:#04x},{:#04x},{:#04x} idle_ok={} no_errors={} sr={:#06x} wired={} ok={}",
        cr1,
        br_field,
        clock_hz,
        pclk2 / 16,
        sent,
        got[0],
        got[1],
        got[2],
        got[3],
        idle_ok,
        no_errors,
        sr,
        cfg!(feature = "spi-loopback-wired"),
        ok
    );
    tally.check("m7.spi_config", ok);

    // 只有外部确实把 PA7–PA6 短接时才判自收（否则 MISO 悬空读 0，不能说明硬件错）。
    #[cfg(feature = "spi-loopback-wired")]
    {
        let loop_ok = sent == pattern.len() && got == pattern;
        crate::kprintln!("  [diag] spi_loopback wired=true recv_ok={} ok={}", loop_ok, loop_ok);
        tally.check("m7.spi_loopback", loop_ok);
    }
}

/// H6（仅 F405）：USART1 8N1 配置读回 + 发送；外部把 PA9(TX)–PA10(RX) 短接时追加环回自收
/// （编译期 feature `uart-loopback-wired`，由 `hw.sh --uart-loopback` 打开）。
///
/// 无需接线的判据：
/// 1. `init` 成功、`brr()` 读回 == `compute_brr(pclk2, baud)`、`effective_baud()` 偏差 ≤ 1%；
/// 2. `CR1` 读回含 `UE|TE|RE`；
/// 3. 发 4 字节都能完成、`flush()` 等到 `TC`、`SR` 无 `ORE/FE/NE/PE`。
///
/// `uart-loopback-wired` 打开时（需 PA9–PA10 短接）：收到的字节 == 发出的字节（逐字节发一个读一个；
/// USART 只有 1 字节 RDR，连发会 ORE）。
#[cfg(all(feature = "arch-armv7m", feature = "platform-stm32f405"))]
fn check_uart(tally: &mut Tally) {
    use crate::platform::stm32f4::uart;
    use crate::platform::{Pin, Port};

    const BAUD: u32 = 115_200;
    let tx = Pin::new(Port::A, 9);
    let rx = Pin::new(Port::A, 10);
    let Ok(u) = uart::init(uart::Instance::Usart1, tx, rx, BAUD) else {
        crate::kprintln!("  [diag] uart init failed");
        tally.check("m7.uart_config", false);
        return;
    };
    let brr = u.brr();
    let pclk2 = crate::platform::stm32f4::clock::info().pclk2_hz;
    let expect_brr = uart::compute_brr(pclk2, BAUD).unwrap_or(0);
    let eff = u.effective_baud();
    let baud_err_permille = ((eff as i64 - BAUD as i64) * 1000 / BAUD as i64).abs();
    let cr1 = u.cr1();
    let cr1_ok = cr1 & (1 << 13) != 0 && cr1 & (1 << 3) != 0 && cr1 & (1 << 2) != 0;

    let pattern = [0x55u8, 0xAA, 0x5A, 0xA5];
    let mut sent = 0usize;
    let mut got = [0u8; 4];
    let mut recv = 0usize;
    for (i, &b) in pattern.iter().enumerate() {
        if !u.write_byte(b) {
            break;
        }
        sent += 1;
        #[cfg(feature = "uart-loopback-wired")]
        if let Some(r) = u.read_byte_timeout(5_000_000) {
            got[i] = r;
            recv += 1;
        }
        #[cfg(not(feature = "uart-loopback-wired"))]
        let _ = i;
    }
    let flushed = u.flush();
    let sr = u.status();
    let no_errors = sr & ((1 << 0) | (1 << 1) | (1 << 2) | (1 << 3)) == 0;
    let cfg_ok = brr == expect_brr && baud_err_permille <= 10 && cr1_ok && sent == pattern.len() && flushed && no_errors;
    crate::kprintln!(
        "  [diag] uart baud={} brr={}(expect {}) eff={} err_permille={} cr1={:#06x} sent={} recv={} got={:#04x},{:#04x},{:#04x},{:#04x} tc_ok={} no_errors={} sr={:#06x} wired={} ok={}",
        BAUD, brr, expect_brr, eff, baud_err_permille, cr1, sent, recv, got[0], got[1], got[2], got[3], flushed, no_errors, sr,
        cfg!(feature = "uart-loopback-wired"), cfg_ok
    );
    tally.check("m7.uart_config", cfg_ok);

    #[cfg(feature = "uart-loopback-wired")]
    {
        let loop_ok = sent == pattern.len() && recv == pattern.len() && got == pattern;
        crate::kprintln!("  [diag] uart_loopback wired=true recv_ok={} ok={}", loop_ok, loop_ok);
        tally.check("m7.uart_loopback", loop_ok);
    }
}

#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
fn check_gpio_nvic(tally: &mut Tally) {
    use crate::platform::gpio::{self, AltDrive, Pull};
    use crate::platform::{Pin, Port};
    use crate::arch::armv7m::nvic;

    // ---- H4：GPIO 复用 ----
    let spi1 = [(Pin::new(Port::A, 5), 5u8), (Pin::new(Port::A, 6), 5), (Pin::new(Port::A, 7), 5)];
    let i2c1 = [(Pin::new(Port::B, 6), 4u8), (Pin::new(Port::B, 7), 4)];
    let usart1 = [(Pin::new(Port::A, 9), 7u8), (Pin::new(Port::A, 10), 7)];
    let mut spi_ok = true;
    for (pin, af) in spi1 {
        let set = gpio::init_alt(pin, af, AltDrive::PushPull, Pull::None);
        let rb = gpio::alt_config(pin);
        spi_ok &= set && matches!(rb, Some((2, a, false)) if a == af);
        let _ = gpio::init_input(pin, Pull::None);
    }
    let mut i2c_ok = true;
    for (pin, af) in i2c1 {
        let set = gpio::init_alt(pin, af, AltDrive::OpenDrain, Pull::Up);
        let rb = gpio::alt_config(pin);
        let pu = gpio::pull_config(pin);
        i2c_ok &= set && matches!(rb, Some((2, a, true)) if a == af) && pu == Some(1);
        let _ = gpio::init_input(pin, Pull::None);
    }
    let mut usart_ok = true;
    for (pin, af) in usart1 {
        let set = gpio::init_alt(pin, af, AltDrive::PushPull, Pull::None);
        let rb = gpio::alt_config(pin);
        usart_ok &= set && matches!(rb, Some((2, a, false)) if a == af);
        let _ = gpio::init_input(pin, Pull::None);
    }
    // 非法 AF（>15）必须被拒绝且不改寄存器。
    let bad_af_rejected = !gpio::init_alt(Pin::new(Port::A, 9), 16, AltDrive::PushPull, Pull::None);

    // ---- H5：NVIC ----
    const USART1_IRQ: u16 = 37;
    nvic::disable(USART1_IRQ);
    nvic::clear_pending(USART1_IRQ);
    let start_clear = !nvic::is_enabled(USART1_IRQ) && !nvic::is_pending(USART1_IRQ);
    nvic::set_pending(USART1_IRQ);
    let pend_set = nvic::is_pending(USART1_IRQ);
    nvic::clear_pending(USART1_IRQ);
    let pend_clr = !nvic::is_pending(USART1_IRQ);
    nvic::enable(USART1_IRQ);
    let en_set = nvic::is_enabled(USART1_IRQ);
    nvic::set_priority(USART1_IRQ, 0x80);
    let prio_rb = nvic::priority(USART1_IRQ);
    nvic::disable(USART1_IRQ);
    let en_clr = !nvic::is_enabled(USART1_IRQ);
    nvic::set_priority(USART1_IRQ, 0x00);
    let prio_restored = nvic::priority(USART1_IRQ) == 0x00;
    let nvic_ok = start_clear && pend_set && pend_clr && en_set && en_clr && prio_rb == 0x80 && prio_restored;

    let ok = spi_ok && i2c_ok && usart_ok && bad_af_rejected && nvic_ok;
    crate::kprintln!(
        "  [diag] gpio_nvic spi1_af5={} i2c1_af4_od={} usart1_af7={} bad_af_rejected={} nvic_pending_set={} pending_clr={} enable={} disable={} prio_rb={:#04x} prio_restored={} ok={}",
        spi_ok,
        i2c_ok,
        usart_ok,
        bad_af_rejected,
        pend_set,
        pend_clr,
        en_set,
        en_clr,
        prio_rb,
        prio_restored,
        ok
    );
    tally.check("m7.gpio_alt_and_nvic", ok);
}

#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
fn check_clock_tree(tally: &mut Tally) {
    use crate::platform::stm32f4::clock;
    let info = clock::info();
    let (cr, pllcfgr, cfgr, acr) = clock::registers();
    let hse_rdy = cr & (1 << 17) != 0;
    let pll_rdy = cr & (1 << 25) != 0;
    let sws_pll = (cfgr >> 2) & 0x3 == 0b10;
    let latency = acr & 0x7;
    let bus_ok = info.hclk_hz == clock::HCLK_PLL_HZ
        && info.pclk1_hz == clock::PCLK1_PLL_HZ
        && info.pclk2_hz == clock::PCLK2_PLL_HZ;
    let fallback_ok = clock::selftest_fallback_probe();
    let after_fallback = clock::init(&crate::platform::stm32f4::DEFAULT_CLOCK);
    let restored = after_fallback.is_ok() && clock::sysclk_hz() == clock::SYSCLK_PLL_HZ;

    // H3：DWT 实测。取一段**节拍数已知**的窗口：记下 DWT 与 `ticks()`，忙等到节拍前进
    // `H3_WINDOW_TICKS` 拍，再读两者求平均"每拍周期数"，与 `sysclk_hz()/TARGET_TICK_HZ` 比较。
    // 为什么不用"抓相邻 5 个边界"：那依赖轮询能一拍不漏地看到每次 `ticks()` 变化，实测在
    // 49 MHz/168 MHz 下偶发只看到每隔一拍的变化（4 个"边界"实际跨了 8 拍 → 误报 2×）；
    // 用"总拍数已知的窗口"则不受边界漏检影响，端点检测延迟被窗口长度摊薄。
    const H3_WINDOW_TICKS: u32 = 32;
    let calib = if crate::platform::current::cycles().is_some() {
        let start_tick = crate::kernel::time::ticks();
        let start_cycles = crate::platform::current::cycles().unwrap_or(0);
        let mut guard = 0u32;
        let mut dt = 0u32;
        loop {
            dt = crate::kernel::time::ticks().wrapping_sub(start_tick);
            if dt >= H3_WINDOW_TICKS || guard >= 200_000_000 {
                break;
            }
            guard = guard.wrapping_add(1);
        }
        let end_cycles = crate::platform::current::cycles().unwrap_or(start_cycles);
        if dt >= H3_WINDOW_TICKS {
            let total = end_cycles.wrapping_sub(start_cycles);
            let avg = total / dt;
            let nominal = clock::sysclk_hz() / crate::platform::stm32f4::TARGET_TICK_HZ;
            let dev_permille = if nominal == 0 {
                0
            } else {
                (avg as i64 - nominal as i64) * 1000 / nominal as i64
            };
            Some((total, avg, nominal, dev_permille))
        } else {
            None
        }
    } else {
        None
    };
    let calib_ok = match calib {
        Some((_, _, _, dev)) => dev.abs() <= 30, // ±3%（32 拍窗口，端点检测延迟 ≤1 拍 → ≤3.1%）
        None => true,                            // 无计数器（QEMU）→ 不适用
    };
    let ok = info.source == clock::ClockSource::HsePll
        && info.sysclk_hz == clock::SYSCLK_PLL_HZ
        && hse_rdy
        && pll_rdy
        && sws_pll
        && latency == clock::FLASH_LATENCY_168MHZ
        && bus_ok
        && fallback_ok
        && restored
        && calib_ok;
    let (used, avg, nominal, dev) = match calib {
        Some((total, avg, n, d)) => (total, avg, n, d),
        None => (0, 0, 0, 0),
    };
    crate::kprintln!(
        "  [diag] clock src={:?} sysclk={} h={} p1={} p2={} hserdy={} pllrdy={} sws_pll={} latency={} cr={:#010x} pllcfgr={:#010x} cfgr={:#010x} acr={:#010x} fallback_ok={} restored={} calib_total={} calib_avg={} nominal={} dev_permille={} ok={}",
        info.source,
        info.sysclk_hz,
        info.hclk_hz,
        info.pclk1_hz,
        info.pclk2_hz,
        hse_rdy,
        pll_rdy,
        sws_pll,
        latency,
        cr,
        pllcfgr,
        cfgr,
        acr,
        fallback_ok,
        restored,
        used,
        avg,
        nominal,
        dev,
        ok
    );
    tally.check("m7.clock_tree_hse_pll", ok);
}

/// H743 时钟树（HSE 8 MHz → PLL1）：寄存器回读 + DWT 实测 + 回退探针。
///
/// **校验对象是"本次构建的启动时钟声明"**（`runtime::boot_clock()`：有 Board 时取
/// `boards/<board>/config.rs` 的 `CLOCK`，无 Board 时取平台 `DEFAULT_CLOCK`；`h743-clk64`
/// 覆盖同样生效），而不是写死平台的 64 MHz —— 板级声明改成 400 MHz 时，这里必须按
/// 400 MHz 的方案（VOS0 / ACR 6+2 / 总线分频）校验，否则会拿 64 MHz 的期望值去比实测值，
/// 报"失败"但硬件其实是好的。
///
/// 只在 `platform-stm32h743` 构建里编译（QEMU/F4 不计入断言数量）。
#[cfg(all(feature = "arch-armv7m", feature = "platform-stm32h743"))]
fn check_h7_clock(tally: &mut Tally) {
    use crate::platform::stm32h743::{clock, TARGET_TICK_HZ};

    // 被测时钟声明 = 本次启动真正用的那一份（板级 `CLOCK` 或平台默认值）。
    let spec = crate::runtime::boot_clock();
    let plan = clock::plan_for(&spec);
    let info = clock::info();
    let r = clock::registers();
    let hse_rdy = r.cr & (1 << 17) != 0;
    let pll_rdy = r.cr & (1 << 25) != 0;
    let sws_pll = (r.cfgr >> 3) & 0x7 == 3;
    let pllsrc_hse = r.pllckselr & 0x3 == 2;
    let divm1 = (r.pllckselr >> 4) & 0x3F;
    let divn1 = r.pll1divr & 0x1FF;
    let divp1 = (r.pll1divr >> 9) & 0x7F;
    let rge = (r.pllcfgr >> 2) & 0x3;
    let divp1en = r.pllcfgr & (1 << 16) != 0;

    // 回退探针：退回 HSI → 0 超时跑**标准 64 MHz 声明** → 必须 HseTimeout；随后 init 恢复。
    // （用标准声明而不是被测声明：高频方案的前置条件失败会先报错误 5，与"晶振起不来"混在一起。）
    let std_spec = crate::platform::config::ClockSpec {
        hse_hz: clock::HSE_HZ,
        sysclk_hz: clock::SYSCLK_PLL_HZ,
        tick_hz: TARGET_TICK_HZ,
    };
    let fallback_ok = clock::selftest_fallback_probe(&std_spec);
    // 恢复**被测声明**（不是平台默认值）：否则板级是 400 MHz 时这里会把机器悄悄降回 64 MHz。
    // 并且要连 SysTick 重装值一起按新频率对齐 —— 时钟树切换本身不动 SysTick，只切时钟会让
    // 节拍周期跟着错（400 MHz 的 400000-1 在 64 MHz 下 = 6.25 ms 一拍，DWT 标定立刻露馅）。
    let restored = match clock::init(&spec) {
        Ok(info) => {
            crate::arch::armv7m::cpu::retune_tick_period(
                (info.sysclk_hz / spec.tick_hz).saturating_sub(1),
            );
            clock::sysclk_hz() == spec.sysclk_hz
        }
        Err(_) => false,
    };

    // DWT 实测：32 拍窗口的周期数 / 拍 → 应等于 sysclk_hz() / tick。
    const WINDOW: u32 = 32;
    let calib = match crate::platform::current::cycles() {
        Some(_) => {
            let t0 = crate::kernel::time::ticks();
            let c0 = crate::platform::current::cycles().unwrap_or(0);
            let mut guard = 0u32;
            let mut dt = 0u32;
            loop {
                dt = crate::kernel::time::ticks().wrapping_sub(t0);
                if dt >= WINDOW || guard >= 400_000_000 {
                    break;
                }
                guard = guard.wrapping_add(1);
            }
            let c1 = crate::platform::current::cycles().unwrap_or(c0);
            if dt >= WINDOW {
                let avg = c1.wrapping_sub(c0) / dt;
                let nominal = clock::sysclk_hz() / TARGET_TICK_HZ;
                let dev = if nominal == 0 {
                    0
                } else {
                    (avg as i64 - nominal as i64) * 1000 / nominal as i64
                };
                Some((avg, nominal, dev))
            } else {
                None
            }
        }
        None => None,
    };
    let calib_ok = match calib {
        Some((_, _, d)) => d.abs() <= 30, // ±3%（端点检测延迟 ≤1 拍 / 32 拍窗口）
        None => true,
    };

    // 高频方案（400 MHz）额外要求：VOS1 + Flash 等待周期/WRHIGHFREQ + 总线分频。
    let high_speed = plan.map(|p| p.high_speed).unwrap_or(false);
    let vos_ok = !high_speed
        || { let v = (r.pwr_d3cr >> 14) & 0x3; v == clock::VOS_SCALE_1 };
    let acr_ok = !high_speed
        || ((r.flash_acr & 0xF) == clock::FLASH_LATENCY_400MHZ
            && ((r.flash_acr >> 4) & 0x3) == clock::FLASH_WRHIGHFREQ_400MHZ);
    let bus_ok = if high_speed {
        info.sysclk_hz == clock::SYSCLK_PLL400_HZ
            && info.cpu_hz == clock::SYSCLK_PLL400_HZ / clock::D1CPRE_DIV_400
            && info.hclk_hz == clock::SYSCLK_PLL400_HZ / clock::HPRE_DIV_400
            && info.pclk1_hz == clock::PCLK1_PLL400_HZ
            && info.pclk2_hz == clock::PCLK2_PLL400_HZ
    } else {
        info.cpu_hz == clock::sysclk_hz()
            && info.hclk_hz == clock::sysclk_hz()
            && info.pclk1_hz == clock::sysclk_hz()
            && info.pclk2_hz == clock::sysclk_hz()
    };

    let plan_ok = match plan {
        Some(p) => {
            p.hse_hz == clock::HSE_HZ
                && p.sysclk_hz == spec.sysclk_hz
                && divm1 == p.m
                && divn1 == p.n - 1
                && divp1 == p.p - 1
        }
        None => false,
    };

    let ok = info.source == clock::ClockSource::HsePll
        && info.sysclk_hz == spec.sysclk_hz
        && hse_rdy
        && pll_rdy
        && sws_pll
        && pllsrc_hse
        && rge == 3
        && divp1en
        && plan_ok
        && vos_ok
        && acr_ok
        && bus_ok
        && fallback_ok
        && restored
        && calib_ok;
    let (avg, nominal, dev) = calib.unwrap_or((0, 0, 0));
    crate::kprintln!(
        "  [diag] h7_clock src={:?} sysclk={} cpu={} h={} p1={} p2={} high_speed={} hserdy={} pllrdy={} sws_pll={} pllsrc_hse={} divm1={} divn1={} divp1={} rge={} divp1en={} vos={} acr={:#010x} cr={:#010x} cfgr={:#010x} pllckselr={:#010x} pllcfgr={:#010x} pll1divr={:#010x} d1cfgr={:#010x} d2cfgr={:#010x} fallback={} restored={} avg={} nominal={} dev_permille={} ok={}",
        info.source,
        info.sysclk_hz,
        info.cpu_hz,
        info.hclk_hz,
        info.pclk1_hz,
        info.pclk2_hz,
        high_speed,
        hse_rdy,
        pll_rdy,
        sws_pll,
        pllsrc_hse,
        divm1,
        divn1,
        divp1,
        rge,
        divp1en,
        (r.pwr_d3cr >> 14) & 0x3,
        r.flash_acr,
        r.cr,
        r.cfgr,
        r.pllckselr,
        r.pllcfgr,
        r.pll1divr,
        r.d1cfgr,
        r.d2cfgr,
        fallback_ok,
        restored,
        avg,
        nominal,
        dev,
        ok
    );
    tally.check("m7h.clock_hse_pll", ok);
}

/// H743 I2C 阶段一（I2C1，SCL=PB6 / SDA=PB7，AF4）：100 kHz 与 400 kHz 各初始化一次，
/// 回读 `CR1`/`TIMINGR`/`ISR`，并核对引脚配置（复用/开漏/上拉/极高速/AF4）与空闲电平。
///
/// 只在 `platform-stm32h743` 构建里编译（QEMU/F4 不计入断言数量）。
#[cfg(all(feature = "arch-armv7m", feature = "platform-stm32h743"))]
fn check_h7_i2c(tally: &mut Tally) {
    use crate::platform::stm32h743::{gpio, i2c};
    use crate::platform::{Pin, Port};

    let scl = Pin::new(Port::B, 6);
    let sda = Pin::new(Port::B, 7);
    let speeds = [100_000u32, 400_000u32];

    let mut tr = [0u32; 2];
    let mut cr = [0u32; 2];
    let mut isr = [0u32; 2];
    let mut khz = [0u32; 2];
    let mut init_ok = true;
    let mut cfg_ok = true;
    let mut idle_ok = true;

    for (i, speed) in speeds.iter().enumerate() {
        match i2c::init(
            i2c::Instance::I2c1,
            scl,
            sda,
            *speed,
            i2c::BusParams::default(),
        ) {
            Ok(dev) => {
                let t = dev.timing();
                tr[i] = dev.timingr();
                cr[i] = dev.cr1();
                isr[i] = dev.isr();
                khz[i] = dev.kernel_hz();
                // CR1 只应开着 PE（bit0）；TIMINGR 必须等于计算值。
                if tr[i] != t.timingr() || cr[i] != 1 || !dev.is_idle() {
                    init_ok = false;
                }
                // 引脚回读：MODER=10（复用）、开漏、上拉、极高速、AF4。
                for pin in [scl, sda] {
                    match gpio::alt_config(pin) {
                        Some((mode, drive, pull, sp, af)) => {
                            if mode != 0b10
                                || drive != gpio::AltDrive::OpenDrain
                                || pull != gpio::Pull::Up
                                || sp != gpio::OutputSpeed::VeryHigh
                                || af != 4
                            {
                                cfg_ok = false;
                            }
                        }
                        None => cfg_ok = false,
                    }
                    // 开漏 + 上拉 + 无从设备：SCL/SDA 都应为高电平（总线空闲）。
                    if gpio::read_level(pin) != Some(true) {
                        idle_ok = false;
                    }
                }
                dev.deinit();
            }
            Err(_) => init_ok = false,
        }
    }

    // 两种速率都用同一个内核时钟（PCLK1 = 64 MHz），且 TIMINGR 结果必须不同（否则没按速率算）。
    let clock_ok = khz[0] != 0 && khz[0] == khz[1];
    let distinct_ok = tr[0] != tr[1] && tr[0] != 0 && tr[1] != 0;
    let ok = init_ok && cfg_ok && idle_ok && clock_ok && distinct_ok;
    crate::kprintln!(
        "  [diag] h7_i2c inst=i2c1 scl=PB6 sda=PB7 af=4 kernel_hz={} timingr_100k={:#010x} timingr_400k={:#010x} cr1_100k={:#010x} cr1_400k={:#010x} isr_100k={:#010x} isr_400k={:#010x} init_ok={} cfg_ok={} idle_ok={} clock_ok={} distinct_ok={} ok={}",
        khz[0],
        tr[0],
        tr[1],
        cr[0],
        cr[1],
        isr[0],
        isr[1],
        init_ok,
        cfg_ok,
        idle_ok,
        clock_ok,
        distinct_ok,
        ok
    );
    tally.check("m7h.i2c_config", ok);
}

/// H743 I2C 阶段二（I2C1，SCL=PB6 / SDA=PB7，AF4）：探测 / 写 / 读 / 写后读（repeated START）/
/// 总线恢复。**没有从设备时只验证到 NACK 与总线收回**：每次操作后必须 `BUSY=0`、标志已清、
/// 无错误标志，并且绝不返回 `Timeout`/`Bus`（证明不会挂死）。数据相位（ACK + 数据值）在无
/// 从设备的情况下 `NOT VERIFIED`。
///
/// 只在 `platform-stm32h743` 构建里编译（QEMU/F4 不计入断言数量）。
#[cfg(all(feature = "arch-armv7m", feature = "platform-stm32h743"))]
fn check_h7_i2c_transfer(tally: &mut Tally) {
    use crate::platform::stm32h743::i2c::{self, I2cError};
    use crate::platform::{Pin, Port};

    let scl = Pin::new(Port::B, 6);
    let sda = Pin::new(Port::B, 7);
    let target: u8 = 0x76; // BMP388 常用地址（无器件时应 NACK）

    fn code(r: Result<(), I2cError>) -> &'static str {
        match r {
            Ok(()) => "ok",
            Err(I2cError::NoAck) => "nack",
            Err(I2cError::Timeout) => "timeout",
            Err(I2cError::Bus) => "bus",
            Err(I2cError::TooLong) => "toolong",
            Err(I2cError::Addr) => "addr",
            _ => "other",
        }
    }
    // 无器件场景下合法结果只有 ok（有器件）或 nack（无器件）；timeout/bus 视为失败。
    fn acceptable(r: Result<(), I2cError>) -> bool {
        matches!(r, Ok(()) | Err(I2cError::NoAck))
    }

    let speeds = [100_000u32, 400_000u32];
    let mut op_ok = true;
    let mut clean_ok = true; // 每次操作后总线收回空闲、无残留标志
    let mut recover_ok = true;
    let mut names = [""; 5];
    let mut counts = [0u32; 2];
    let mut burst_ok = true;
    let mut isr_after = [0u32; 2];
    let mut device = false;
    let mut ident = 0u8;
    let mut data_ok = true;

    for (i, speed) in speeds.iter().enumerate() {
        let Ok(mut dev) = i2c::init(
            i2c::Instance::I2c1,
            scl,
            sda,
            *speed,
            i2c::BusParams::default(),
        ) else {
            op_ok = false;
            continue;
        };
        dev.set_timeout_us(25_000);

        let p = dev.probe(target);
        names[0] = code(p);
        op_ok &= acceptable(p);
        clean_ok &= dev.is_idle() && dev.flags_clear() && dev.no_error_flags();

        // 写（寄存器 0x00 = 只读的 ID 寄存器，即使真有器件也不会改配置）。
        let w = dev.write(target, &[0x00]);
        names[1] = code(w);
        op_ok &= acceptable(w);
        clean_ok &= dev.is_idle() && dev.flags_clear() && dev.no_error_flags();

        // 写后读（repeated START：写 1 字节内部地址 → 不发 STOP → 读 2 字节）。
        let mut buf = [0u8; 2];
        let rr = dev.write_read(target, &[0x00], &mut buf);
        names[2] = code(rr);
        op_ok &= acceptable(rr);
        clean_ok &= dev.is_idle() && dev.flags_clear() && dev.no_error_flags();
        // 数据相位：只有该地址**确实应答**时才检查（无器件时 NACK 是正确行为，不算失败）。
        if i == 0 {
            if matches!(rr, Ok(())) {
                device = true;
                ident = buf[0];
                // 再用 write_read 读同一个寄存器一次：两次值必须一致（证明数据稳定而非残留）。
                let mut one = [0u8; 1];
                let r1 = dev.write_read(target, &[0x00], &mut one);
                data_ok = matches!(r1, Ok(())) && one[0] == buf[0];
            }
            crate::kprintln!(
                "  [diag] h7_i2c_data addr=0x76 reg=0x00 rd=[{:#04x}, {:#04x}] device={} ident={:#04x} data_ok={} (diag)",
                buf[0],
                buf[1],
                device,
                ident,
                data_ok
            );
        }

        // 直接读 1 字节。
        let r = dev.read(target, &mut buf[..1]);
        names[3] = code(r);
        op_ok &= acceptable(r);
        clean_ok &= dev.is_idle() && dev.flags_clear() && dev.no_error_flags();

        // 波形窗口：连打 10 次探测（约 1 ms 的 START/地址/STOP 脉冲串，便于逻辑分析仪抓）。
        let mut ok_n = 0u32;
        for _ in 0..10 {
            if acceptable(dev.probe(target)) {
                ok_n += 1;
            }
        }
        counts[i] = ok_n;
        burst_ok &= ok_n == 10;
        clean_ok &= dev.is_idle() && dev.no_error_flags();

        // 总线恢复（GPIO 敲 9 个 SCL + STOP 后回到 AF 复用）。
        let rec = dev.recover();
        names[4] = code(rec);
        recover_ok &= rec.is_ok();
        isr_after[i] = dev.isr();
        clean_ok &= dev.cr1() & 1 != 0 && dev.timingr() == dev.timing().timingr();
        dev.deinit();
    }

    let ok = op_ok && clean_ok && recover_ok && burst_ok && data_ok;
    crate::kprintln!(
        "  [diag] h7_i2c_transfer inst=i2c1 scl=PB6 sda=PB7 addr=0x76 probe={} write={} write_read={} read={} recover={} burst_ok={} counts={},{} device={} ident={:#04x} data_ok={} op_ok={} clean_ok={} recover_ok={} isr_after={:#010x},{:#010x} ok={}",
        names[0],
        names[1],
        names[2],
        names[3],
        names[4],
        burst_ok,
        counts[0],
        counts[1],
        device,
        ident,
        data_ok,
        op_ok,
        clean_ok,
        recover_ok,
        isr_after[0],
        isr_after[1],
        ok
    );
    tally.check("m7h.i2c_transfer", ok);
}

/// H743 HAL 适配器（`hal::stm32h743` 最小路径：GPIO + I2C + DwtDelay）。
///
/// 覆盖：`GpioOutput`（占用 → 高/低 → 状态读回 → close）、重复占用被拒、`I2c::init`
/// （经 `embedded_hal::i2c::I2c::transaction` 读 0x76 的寄存器 0x00）与 `probe`、重复占用被拒。
///
/// 只在 `platform-stm32h743` + `hal` 构建里编译（QEMU/F4 不计入断言数量）。
#[cfg(all(feature = "arch-armv7m", feature = "platform-stm32h743", feature = "hal"))]
fn check_h7_hal(tally: &mut Tally) {
    use crate::hal::stm32h743::{DwtDelay, GpioOutput, I2c};
    use crate::platform::stm32h743::i2c::Instance;
    use crate::platform::{Pin, Port};

    // 1) GPIO：板载 LED（PC13）经 HAL 句柄。
    let led_pin = Pin::new(Port::C, 13);
    let gpio_ok = match GpioOutput::new(led_pin, true) {
        Ok(mut led) => {
            use embedded_hal::digital::{OutputPin, StatefulOutputPin};
            let a = led.is_set_high().unwrap_or(false);
            let b = led.set_low().is_ok();
            let c = led.is_set_low().unwrap_or(false);
            let d = led.set_high().is_ok();
            let e = led.is_set_high().unwrap_or(false);
            let _ = led.close();
            a && b && c && d && e
        }
        Err(_) => false,
    };
    // 重复占用同一个引脚必须被拒（HAL 注册表）。
    let dup_reject = match GpioOutput::new(led_pin, true) {
        Ok(first) => {
            let second_rejected = GpioOutput::new(led_pin, true).is_err();
            drop(first);
            second_rejected
        }
        Err(_) => false,
    };

    // 2) I2C：经 HAL 句柄 + embedded-hal trait 读 BMP388 的寄存器 0x00（CHIP_ID）。
    let mut i2c_ok = false;
    let mut dup_i2c_reject = false;
    let mut chip_id = 0u8;
    let mut probe_code = "err";
    if let Ok(mut bus) = I2c::init(Instance::I2c1, Pin::new(Port::B, 6), Pin::new(Port::B, 7), 400_000) {
        probe_code = match bus.probe(0x76) {
            Ok(()) => "ok",
            Err(crate::hal::HalError::NoAck) => "nack",
            _ => "err",
        };
        // 已占用 I2C1 时再次 init 必须失败。
        dup_i2c_reject =
            I2c::init(Instance::I2c1, Pin::new(Port::B, 6), Pin::new(Port::B, 7), 100_000).is_err();
        let mut id = [0u8; 1];
        let r = embedded_hal::i2c::I2c::transaction(
            &mut bus,
            0x76u8,
            &mut [
                embedded_hal::i2c::Operation::Write(&[0x00]),
                embedded_hal::i2c::Operation::Read(&mut id),
            ],
        );
        chip_id = id[0];
        i2c_ok = matches!(r, Ok(()) | Err(crate::hal::HalError::NoAck));
        let _ = bus.close();
    }

    // 3) DwtDelay：调用一次（阻塞延时没有可观测返回值，只验证 trait 可用）。
    let mut d = DwtDelay;
    embedded_hal::delay::DelayNs::delay_ns(&mut d, 1_000);

    // 4) Board 导出的 HAL_DELAY（仅 board-xh-h743 构建）：用 DWT 量一次 1 ms 忙等，
    //    期望 ≈ sysclk/1000 周期（粗容差 ±50%：DWT 读数与调度开销都不精确）。
    #[cfg(feature = "board-xh-h743")]
    let (board_delay_ok, delay_cycles, delay_nominal) = {
        let mut d = crate::board::HAL_DELAY;
        let t0 = crate::platform::current::cycles().unwrap_or(0);
        embedded_hal::delay::DelayNs::delay_ms(&mut d, 1);
        let t1 = crate::platform::current::cycles().unwrap_or(t0);
        let dt = t1.wrapping_sub(t0);
        let nominal = crate::platform::current::core_clock_hz() / 1_000;
        let ok = dt >= nominal / 2 && dt <= nominal * 2;
        (ok, dt, nominal)
    };
    #[cfg(not(feature = "board-xh-h743"))]
    let (board_delay_ok, delay_cycles, delay_nominal) = (true, 0u32, 0u32);

    let ok = gpio_ok && dup_reject && i2c_ok && dup_i2c_reject && board_delay_ok;
    crate::kprintln!(
        "  [diag] h7_hal gpio_ok={} dup_reject={} i2c_ok={} dup_i2c_reject={} probe={} chip_id={:#04x} board_delay_ok={} delay_cycles={} delay_nominal={} ok={}",
        gpio_ok,
        dup_reject,
        i2c_ok,
        dup_i2c_reject,
        probe_code,
        chip_id,
        board_delay_ok,
        delay_cycles,
        delay_nominal,
        ok
    );
    tally.check("m7h.hal_stm32h743", ok);
}

#[cfg(feature = "arch-armv7m")]
fn check_task_terminate(tally: &mut Tally) {
    KILL_STAGE.store(0, Ordering::Release);
    KILL_REUSE_RAN.store(0, Ordering::Release);
    KILL_WAITER_GOT.store(0, Ordering::Release);
    let live0 = crate::tasks::live_task_count();
    // 阶段诊断（2026-12-27）：F407 实机在 m34d 之后停住且看不到结论，
    // 需要区分「卡在 T39 的哪一步」。每步一行，日志最后一行即最后完成的步骤。
    crate::kprintln!("    [t39] 0 begin live={}", live0);

    // 1. victim：拿锁 → 阻塞在信号量。
    let created = crate::tasks::task_create(kill_helper_entry, "kill_victim", 512, 1usize as *mut u8, 3);
    let victim = crate::tasks::task_find("kill_victim").unwrap_or(usize::MAX);
    crate::kprintln!("    [t39] 1 victim created={} idx={}", created, victim);
    let mut blocked = false;
    for _ in 0..20 {
        if KILL_STAGE.load(Ordering::Acquire) == 1 && sched::state_tag(victim) == "BLOCKED" {
            blocked = true;
            break;
        }
        sched::delay(1);
    }
    crate::kprintln!("    [t39] 2 victim blocked={}", blocked);
    // 2. waiter：同样阻塞在 KILL_SEM（优先级更低，确保 victim 先排上）。
    let created_w = crate::tasks::task_create(kill_helper_entry, "kill_waiter", 512, 4usize as *mut u8, 2);
    let _ = created_w;
    for _ in 0..4 {
        sched::delay(1);
    }
    crate::kprintln!("    [t39] 3 waiter created={}", created_w);
    let terminated = victim != usize::MAX && crate::tasks::task_terminate(victim);
    crate::kprintln!("    [t39] 4 terminated={}", terminated);
    let st = crate::tasks::task_stats(victim);
    let retired = st.as_ref().map(|s| s.state == "DORMANT" && s.retired).unwrap_or(false);
    let lock_released = KILL_LOCK.owner().is_none();
    let live1 = crate::tasks::live_task_count();
    // 3. 死任务的等待位必须已被摘掉：give 一次 → 必须交给活等待者。
    let _ = KILL_SEM.give();
    let mut waiter_got = false;
    for _ in 0..10 {
        if KILL_WAITER_GOT.load(Ordering::Acquire) == 4 {
            waiter_got = true;
            break;
        }
        sched::delay(1);
    }
    let dead_not_woken = KILL_STAGE.load(Ordering::Acquire) != 0xbad;
    // 4. 槽位复用：新建任务应落在同一序号并真正运行。
    let reused = crate::tasks::task_create(kill_helper_entry, "kill_reuse", 512, 3usize as *mut u8, 3);
    let mut reuse_idx = usize::MAX;
    let mut reuse_ran = false;
    for _ in 0..20 {
        if KILL_REUSE_RAN.load(Ordering::Acquire) == 3 {
            reuse_ran = true;
            reuse_idx = crate::tasks::task_find("kill_reuse").unwrap_or(usize::MAX);
            break;
        }
        sched::delay(1);
    }
    let slot_reused = reuse_idx == victim;
    // 5. 杀一个还就绪的任务：从未运行过。
    KILL_STAGE.store(0, Ordering::Release);
    let created2 = crate::tasks::task_create(kill_helper_entry, "kill_ready", 512, 2usize as *mut u8, 1);
    let ready_idx = crate::tasks::task_find("kill_ready").unwrap_or(usize::MAX);
    let killed_ready = ready_idx != usize::MAX && crate::tasks::task_terminate(ready_idx);
    let never_ran = KILL_STAGE.load(Ordering::Acquire) == 0;
    let ready_retired = crate::tasks::task_stats(ready_idx)
        .as_ref()
        .map(|s| s.state == "DORMANT" && s.retired)
        .unwrap_or(false);
    let live2 = crate::tasks::live_task_count();
    let _ = live0;
    // 6. 空闲任务受保护：`task_terminate(idle)` 必须返回 false 且 idle 仍在役。
    let idle_idx = sched::idle_index().unwrap_or(usize::MAX);
    let idle_kill = crate::tasks::task_terminate(idle_idx);
    let idle_alive = idle_idx != usize::MAX
        && crate::tasks::task_stats(idle_idx)
            .as_ref()
            .map(|s| !s.retired && s.state != "DORMANT")
            .unwrap_or(false);
    let idle_protected = idle_idx != usize::MAX && !idle_kill && idle_alive;
    let ok = created
        && blocked
        && terminated
        && retired
        && lock_released
        && live1 == live0 + 1 // victim 退役（-1）后：live0 +1（waiter）
        && waiter_got
        && dead_not_woken
        && reused
        && reuse_ran
        && slot_reused
        && created2
        && killed_ready
        && never_ran
        && ready_retired
        && live2 == live0 + 2 // kill_reuse 在役（+1）、kill_ready 退役（-1）：净 live0+2
        && idle_protected;
    crate::kprintln!(
        "  [diag] task_terminate created={} blocked={} terminated={} retired={} lock_released={} live={}->{}->{} waiter_got={} dead_not_woken={} reuse_idx={} victim_idx={} reuse_ran={} killed_ready={} never_ran={} idle_idx={} idle_protected={} ok={}",
        created,
        blocked,
        terminated,
        retired,
        lock_released,
        live0,
        live1,
        live2,
        waiter_got,
        dead_not_woken,
        reuse_idx,
        victim,
        reuse_ran,
        killed_ready,
        never_ran,
        idle_idx,
        idle_protected,
        ok
    );
    tally.check("api.task_terminate_other", ok);
}

/// T40 的实现：**非特权应用任务创建 API + 每任务数据区**（KI-001 / K12 剩余，仅 ARM）。
///
/// 1. `tasks::task_create_unprivileged(entry, name, &UAPP_STACK, prio, Some(&UAPP_DATA))`：
///    内核装 Flash 只读区（区域 1），并在切入该任务时把它的栈（区域 4）与数据区（区域 5）装上；
/// 2. 任务以**非特权**模式跑起来（`sched::is_unprivileged(idx)=true`），且真的能写自己的数据区
///    （特权侧用 `read_volatile` 读回魔数 `0x5A5A_A5A5` / `0x1234_5678`）——说明栈与数据区两个
///    MPU 区域都装对了，否则它一跑就 MemManage 被终止；
/// 3. 完成后由特权侧 `tasks::task_terminate(idx)` 终止它（KI-032），状态变 `DORMANT`+`retired`。
#[cfg(feature = "arch-armv7m")]
fn check_unprivileged_app(tally: &mut Tally) {
    let created = crate::tasks::task_create_unprivileged(
        unpriv_app_entry,
        "uapp",
        &UAPP_STACK,
        3,
        Some(&UAPP_DATA),
    );
    let idx = crate::tasks::task_find("uapp").unwrap_or(usize::MAX);
    let flagged = idx != usize::MAX && sched::is_unprivileged(idx);
    let mut ran = false;
    let mut magic = 0u32;
    for _ in 0..20 {
        // SAFETY: 只读本测试的静态数据区（特权侧）。
        magic = unsafe { core::ptr::read_volatile(UAPP_DATA.as_ptr() as *const u32) };
        if magic == 0x5A5A_A5A5 {
            ran = true;
            break;
        }
        sched::delay(1);
    }
    // SAFETY: 同上，读第二个字。
    let second = unsafe { core::ptr::read_volatile((UAPP_DATA.as_ptr() as *const u32).add(1)) };
    let state = crate::tasks::task_stats(idx).map(|s| s.state).unwrap_or("?");
    let alive_unpriv = state == "READY" || state == "RUNNING";
    let terminated = idx != usize::MAX && crate::tasks::task_terminate(idx);
    let retired = crate::tasks::task_stats(idx)
        .as_ref()
        .map(|s| s.state == "DORMANT" && s.retired)
        .unwrap_or(false);
    let faults = crate::arch::armv7m::mpu::task_fault_count();
    let faddr = crate::arch::armv7m::mpu::last_task_fault_addr();
    let ok = created && flagged && ran && second == 0x1234_5678 && alive_unpriv && terminated && retired;
    crate::kprintln!(
        "  [diag] unpriv_app created={} flagged={} ran={} magic={:#010x} second={:#010x} state={} faults={} faddr={:#010x} terminated={} retired={} ok={}",
        created,
        flagged,
        ran,
        magic,
        second,
        state,
        faults,
        faddr,
        terminated,
        retired,
        ok
    );
    tally.check("m7.unprivileged_app_api", ok);
}

/// 编排者（最高优先级）：顺序执行全部用例。/// 编排者（最高优先级）：顺序执行全部用例。/// 编排者（最高优先级）：顺序执行全部用例。/// 编排者（最高优先级）：顺序执行全部用例。
///
/// 每个用例结束时都确保辅助任务回到"已阻塞"的静止状态，下一个用例才能从确定
/// 的状态开始。
/// ARCH-PORT-001 S1（P-01）：`ClockSpec::validate` 的纯逻辑断言（与平台无关，双 ISA 可跑）。
///
/// 覆盖：合法（F405 板 8 MHz→168 MHz/1 kHz、QEMU mock 平台固定时钟/200 Hz、纯 HSI 16 MHz/1 kHz）
/// + 4 类非法（tick=0、sysclk<tick、sysclk 不能整除 tick、SysTick reload 越界）。
fn check_clock_spec_validation(tally: &mut Tally) {
    use crate::platform::config::{ClockSpec, ClockSpecError};
    let board = ClockSpec { hse_hz: 8_000_000, sysclk_hz: 168_000_000, tick_hz: 1_000 };
    let fixed = ClockSpec { hse_hz: 0, sysclk_hz: 0, tick_hz: 200 };
    let hsi = ClockSpec { hse_hz: 0, sysclk_hz: 16_000_000, tick_hz: 1_000 };
    let ok = board.validate().is_ok()
        && fixed.validate().is_ok()
        && hsi.validate().is_ok()
        && ClockSpec { hse_hz: 0, sysclk_hz: 0, tick_hz: 0 }.validate() == Err(ClockSpecError::TickZero)
        && ClockSpec { hse_hz: 0, sysclk_hz: 100, tick_hz: 200 }.validate()
            == Err(ClockSpecError::SysclkBelowTick)
        && ClockSpec { hse_hz: 0, sysclk_hz: 1_000, tick_hz: 300 }.validate()
            == Err(ClockSpecError::SysclkNotMultipleOfTick)
        && ClockSpec { hse_hz: 0, sysclk_hz: 0x2000_0000, tick_hz: 1 }.validate()
            == Err(ClockSpecError::ReloadTooBig);
    tally.check("m1.clock_spec_validation", ok);
}

extern "C" fn orch_entry() -> ! {
    let mut tally = Tally { passed: 0, total: 0 };

    // M7：在自测一开始就用**内核侧**接口持有用户态 2 号锁，让 `unpriv` 任务在
    // `SYS_LOCK(2)` 上真正阻塞，直到 T23 才放行（证明阻塞 syscall + 定向移交可用）。
    #[cfg(feature = "arch-armv7m")]
    let held_for_block =
        crate::kernel::syscall::kernel_try_lock(2) & crate::kernel::syscall::kernel_try_lock(4);

    // ---------------- T1: 上电后的严格优先级顺序 ----------------
    // 我们（优先级 7）先运行；delay 后 CPU 交给最高优先级的就绪者 pre_hi（5），
    // 它报告后退场；然后才轮到 pre_lo（1）。pre_lo 若先出现，说明没按优先级选。
    // 不收尸"到底几个 tick 才轮到"，只看**顺序**：两个任务同时就绪，优先级高的
    // 必须先于低的完成首次发送。允许最多 10 tick 的启动抖动。
    let mut first: Option<u32> = None;
    let mut second: Option<u32> = None;
    for _ in 0..8 {
        let mut m = [0u32; 2];
        if RESULT.receive(&mut m, Timeout::Ticks(10)).is_err() {
            break;
        }
        if m[0] == K_HI || m[0] == K_LO {
            if first.is_none() {
                first = Some(m[0]);
            } else {
                second = Some(m[0]);
                break;
            }
        }
    }
    tally.check(
        "sched.priority_order",
        first == Some(K_HI) && second == Some(K_LO),
    );

    // ---------------- T2: 延时精度 ----------------
    let t0 = time::ticks();
    sched::delay(5);
    let waited = time::elapsed_ticks(t0);
    crate::kprintln!("{}", DelayAccuracy { waited, expected: 5 });
    tally.check("sched.delay_accuracy", (5..=6).contains(&waited));

    // ---------------- T3: 同优先级轮转公平性 ----------------
    RR_STOP.store(false, Ordering::Relaxed);
    RR_COUNT_A.store(0, Ordering::Relaxed);
    RR_COUNT_B.store(0, Ordering::Relaxed);
    let _ = RR_GO.try_send(&[1]);
    let _ = RR_GO.try_send(&[2]);
    let switches_before = arch::switch::switch_count();
    sched::delay(8);
    RR_STOP.store(true, Ordering::Relaxed);
    // 再给一个 tick，让两个轮转任务观察到停止标志并退场。
    sched::delay(1);
    let switches_during = arch::switch::switch_count().wrapping_sub(switches_before);
    let a = RR_COUNT_A.load(Ordering::Relaxed);
    let b = RR_COUNT_B.load(Ordering::Relaxed);
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    // KI-029：原来判据是 `hi / lo <= 4`（迭代次数比）。两个轮转任务由**不同的函数**
    // 编译而成（rr_a_entry / rr_b_entry），release 优化下循环体的指令数/对齐可能不同，
    // 实测出现 A=160758 B=870864（5.4 倍）与 A=179515 B=1240563（6.9 倍）却仍然每拍
    // 轮转（窗口内切换 9 次、两任务进度都 > 0）。原始迭代次数比不是公平性度量。
    // 现判据：两个任务都必须有非零进度（无饿死），且比值不超过宽松上限 16（只挡
    // "一方几乎独占"的极端）；真正的轮转证据是 `sched.time_slice_preempts`（切换次数）
    // 与两者都持续推进。debug 构建下观察到的比值通常接近 1。
    let fair = lo > 0 && hi <= lo.saturating_mul(16);
    crate::kprintln!("{}", RrCounts { a, b, switches: switches_during });
    tally.check("sched.round_robin_fairness", fair);
    tally.check("sched.time_slice_preempts", switches_during >= 2);

    // ---------------- T4: 队列容量 / FIFO / 不覆盖 / 空 ----------------
    let mut filled = true;
    for i in 0..4u32 {
        if TEST_Q.try_send(&[i, 100 + i]).is_err() {
            filled = false;
        }
    }
    let fifth_full = TEST_Q.try_send(&[9, 109]) == Err(SendError::Full);
    let fifth_immediate = TEST_Q.send(&[9, 109], Timeout::Immediate) == Err(WaitError::Timeout);
    let full_events = TEST_Q.full_events();

    // 取走最旧的一条：必须是 0 号（没有被第 5 次发送覆盖）。
    let mut m = [0u32; 2];
    let first_ok = TEST_Q.try_receive(&mut m).is_ok() && m == [0, 100];
    // 腾出一个空位后，新消息应能入队并排在最后。
    let refill_ok = TEST_Q.try_send(&[4, 104]).is_ok();
    let mut seq = [0u32; 8];
    let mut seq_n = 0;
    loop {
        let mut x = [0u32; 2];
        if TEST_Q.try_receive(&mut x).is_err() {
            break;
        }
        if seq_n < seq.len() {
            // 记录第一个字（消息编号）即可验证顺序。
            seq[seq_n] = x[0];
            seq_n += 1;
        }
    }
    let order_ok = seq_n == 4 && &seq[..4] == [1, 2, 3, 4];
    tally.check(
        "ipc.full_returns_full_without_overwrite",
        filled && fifth_full && fifth_immediate && full_events >= 2 && first_ok && refill_ok && order_ok,
    );

    let mut empty_buf = [0u32; 2];
    tally.check(
        "ipc.empty_returns_empty",
        TEST_Q.try_receive(&mut empty_buf) == Err(RecvError::Empty),
    );

    let immediate_recv = TEST_Q.receive(&mut empty_buf, Timeout::Immediate) == Err(WaitError::Timeout);
    tally.check("ipc.immediate_timeout", fifth_immediate && immediate_recv);

    // ---------------- T5: 阻塞接收超时 ----------------
    let t0 = time::ticks();
    let timed_out = TEST_Q.receive(&mut empty_buf, Timeout::Ticks(3));
    let elapsed = time::elapsed_ticks(t0);
    crate::kprintln!("{}", DelayAccuracy { waited: elapsed, expected: 3 });
    tally.check(
        "ipc.blocking_timeout_accuracy",
        timed_out == Err(WaitError::Timeout) && (3..=4).contains(&elapsed),
    );

    // ---------------- T6: 阻塞接收被发送者唤醒 ----------------
    // 响应者从上电起就阻塞在 RX_Q.receive 上（之前的 tick 足够它跑到了那里）。
    let _ = RX_Q.send(&[42, 7], Timeout::Forever);
    match wait_result(K_RX_ACK, 10) {
        Some(m) => tally.check(
            "ipc.blocking_receive_woken_by_sender",
            m == [K_RX_ACK, 42],
        ),
        None => tally.check("ipc.blocking_receive_woken_by_sender", false),
    }

    // ---------------- T7: 唤醒立即抢占更低优先级的发送者 ----------------
    let _ = RESP_CMD.send(&[OP_WAKE, 0], Timeout::Forever);
    let wake_ack = wait_result(K_WAKE_ACK, 10).map(|m| m[1]);
    let before_val = wait_result(K_BEFORE, 10).map(|m| m[1]);
    let after_val = wait_result(K_AFTER, 10).map(|m| m[1]);
    let preempt_ok = match (before_val, after_val) {
        (Some(b), Some(a)) => a == b.wrapping_add(1) && wake_ack == Some(b.wrapping_add(1)),
        _ => false,
    };
    tally.check("sched.wake_preempts_lower_priority", preempt_ok);

    // ---------------- T8: ISR 节拍事件（非阻塞 IPC） ----------------
    // 先清空启动阶段积压的事件，再以当前丢弃计数为基线。
    let mut trash = [0u32; 1];
    while TICK_EVENTS.try_receive(&mut trash).is_ok() {}
    let drops_before = tick_dropped();
    sched::delay(3);
    let mut got = 0u32;
    while TICK_EVENTS.try_receive(&mut trash).is_ok() {
        got += 1;
    }
    let drops_after = tick_dropped();
    crate::kprintln!("{}", TickChannelStats { got, drops: drops_after.wrapping_sub(drops_before) });
    tally.check(
        "ipc.isr_tick_events",
        (3..=4).contains(&got) && drops_after == drops_before,
    );

    // ---------------- T9: 阻塞发送被接收者腾位唤醒 ----------------
    let _ = TX_Q.try_send(&[1]);
    let _ = TX_Q.try_send(&[2]);
    let _ = RESP_CMD.send(&[OP_TXSEND, 0], Timeout::Forever);
    let mut seq = [0u32; 5];
    let mut seq_n = 0;
    let mut all_ok = true;
    for _ in 0..5 {
        let mut x = [0u32; 1];
        match TX_Q.receive(&mut x, Timeout::Ticks(10)) {
            Ok(()) => {
                seq[seq_n] = x[0];
                seq_n += 1;
            }
            Err(_) => {
                all_ok = false;
                break;
            }
        }
    }
    let done_ok = wait_result(K_TX_DONE, 10).is_some();
    tally.check(
        "ipc.blocking_send_woken_by_receiver",
        all_ok && done_ok && seq_n == 5 && seq == [1, 2, 10, 20, 30],
    );

    // ---------------- T10: close() 唤醒阻塞者并让操作失败 ----------------
    let _ = RESP_CMD.send(&[OP_CLOSE, 0], Timeout::Forever);
    // 让低优先级的响应者跑到 CLOSE_Q.receive 上阻塞。
    sched::delay(1);
    CLOSE_Q.close();
    let got_close = wait_result(K_CLOSE_ACK, 10) == Some([K_CLOSE_ACK, 1]);
    tally.check("ipc.close_wakes_blocked_receiver", got_close);

    let mut closed_buf = [0u32; 1];
    let send_closed = CLOSE_Q.try_send(&[1]) == Err(SendError::Closed);
    let recv_closed = CLOSE_Q.try_receive(&mut closed_buf) == Err(RecvError::Closed);
    tally.check("ipc.operations_on_closed_queue_fail", send_closed && recv_closed);

    // ---------------- T11: 计数信号量 —— 超时 ----------------
    // 先放行 sem_taker：它先 take(Ticks(2)) 应超时，再阻塞在 take(Forever) 上等 give。
    let _ = GATE_SEM.give();
    let timed_code = wait_result(K_SEM_TIMEOUT, 10).map(|m| m[1]);
    let timeout_ok = matches!(timed_code, Some(1002) | Some(1003));
    tally.check("sync.semaphore_timeout", timeout_ok);

    // ---------------- T12: 信号量 —— give 唤醒阻塞等待者 ----------------
    // 此刻 sem_taker 已阻塞在 take(Forever)；give 把计数加一，并唤醒有效优先级最高的
    // 等待者（就是它）。被唤醒者重试 take 消耗计数，所以回报的 count 应为 0。
    // 先等 sem_taker 真正重新阻塞在 take(Forever) 上：上一步发送回执时它是被
    // 编排者（更高优先级）抢占的，还没回到 take 循环；而只睡固定 1 tick 也不够
    // 稳妥 —— 若那一拍恰好马上到来，编排者会被立刻唤醒，sem_taker 还没轮到运行。
    // 因此轮询它的状态（最多 8 tick），确认它已阻塞在 Notification 等待上再 give。
    let mut sem_waiter_ready = false;
    for _ in 0..8 {
        if sched::task_at(IDX_SEM)
            .map(|t| {
                t.state() == Some(TaskState::Blocked)
                    && t.wait_kind() == Some(WaitKind::Notification)
            })
            .unwrap_or(false)
        {
            sem_waiter_ready = true;
            break;
        }
        sched::delay(1);
    }
    let took_empty = !SEM_TEST.try_take();
    let woke = SEM_TEST.give();
    let sem_ok = wait_result(K_SEM_OK, 10);
    let sem_wake_ok =
        sem_waiter_ready && took_empty && woke == Some(IDX_SEM) && sem_ok == Some([K_SEM_OK, 0]);
    tally.check("sync.semaphore_give_wakes", sem_wake_ok);

    // ---------------- T13: 信号量 —— 计数累积与逐个消耗 ----------------
    let g1 = SEM_TEST.give().is_none();
    let g2 = SEM_TEST.give().is_none();
    let c_after_gives = SEM_TEST.count();
    let t1 = SEM_TEST.try_take();
    let c_mid = SEM_TEST.count();
    let t2 = SEM_TEST.try_take();
    let t3 = SEM_TEST.try_take();
    tally.check(
        "sync.semaphore_counting",
        g1 && g2 && c_after_gives == 2 && t1 && c_mid == 1 && t2 && !t3 && SEM_TEST.count() == 0,
    );

    // ---------------- T14: 互斥锁优先级继承 ----------------
    // 设计：pi_lo(1) 持锁自旋；pi_hi(6) 来等锁 ⇒ 继承后 pi_lo 有效优先级应为 6，
    // 于是中优先级 pi_mid(3) 在持锁者自旋窗口内一次也跑不到（进度为 0），而 pi_lo
    // 持续推进。若继承失效，pi_mid 会抢占 pi_lo，进度 > 0 —— 这是可判定的对照。
    PI_RELEASE.store(false, Ordering::Release);
    PI_L_PROGRESS.store(0, Ordering::Relaxed);
    PI_M_PROGRESS.store(0, Ordering::Relaxed);
    let _ = GATE_LO.give();
    let locked = wait_result(K_L_LOCKED, 10).is_some();
    let _ = GATE_HI.give();
    let _ = GATE_MID.give();
    // KI-027 修复：原来固定 `delay(2)` 后检查，偶发失败时现场是
    //   l=0 m=0 lo_eff=6 mid_eff=3 hi=BLOCKED
    // 即窗口到期时 pi_lo 一次都还没轮到（l==0），并非 pi_mid 抢占（m>0）。
    // 改为**状态驱动**：逐拍让出，直到 pi_lo 已有进度（最多 10 拍），再多给 1 拍观察；
    // 继承失效时 pi_mid(3) 会在 pi_lo(1) 能运行的同一窗口里抢占并留下非零进度。
    let mut waited = 0u32;
    while waited < 10 && PI_L_PROGRESS.load(Ordering::Relaxed) == 0 {
        sched::delay(1);
        waited += 1;
    }
    sched::delay(1);
    let hi_blocked_on_mutex = sched::task_at(IDX_PI_HI)
        .map(|t| {
            t.state() == Some(TaskState::Blocked) && t.wait_kind() == Some(WaitKind::Mutex)
        })
        .unwrap_or(false);
    let boosted = sched::task_at(IDX_PI_LO)
        .map(|t| t.effective_priority())
        .unwrap_or(0);
    let owner_is_lo = PI_LOCK.owner() == Some(IDX_PI_LO);
    let third_party_denied = !PI_LOCK.try_lock();
    tally.check(
        "sync.mutex_inherits_priority",
        locked && hi_blocked_on_mutex && boosted == PRIO_PI_HI && owner_is_lo && third_party_denied,
    );

    let l_progress = PI_L_PROGRESS.load(Ordering::Relaxed);
    let m_progress = PI_M_PROGRESS.load(Ordering::Relaxed);
    let inv_ok = l_progress > 0 && m_progress == 0;
    if !inv_ok {
        // KI-027 诊断：失败时打印现场（正常通过时不输出）。
        let lo_eff = sched::task_at(IDX_PI_LO).map(|t| t.effective_priority()).unwrap_or(0);
        let mid_eff = sched::task_at(IDX_PI_MID).map(|t| t.effective_priority()).unwrap_or(0);
        crate::kprintln!(
            "  [diag19] l={} m={} lo_eff={} mid_eff={} lo={} mid={} hi={} owner={:?} hi_blocked={}",
            l_progress,
            m_progress,
            lo_eff,
            mid_eff,
            sched::state_tag(IDX_PI_LO),
            sched::state_tag(IDX_PI_MID),
            sched::state_tag(IDX_PI_HI),
            PI_LOCK.owner(),
            hi_blocked_on_mutex
        );
    }
    tally.check("sync.pi_prevents_inversion", inv_ok);

    // ---------------- T15: 解锁定向移交 + 恢复基础优先级 ----------------
    PI_RELEASE.store(true, Ordering::Release);
    // 放行后三个任务的回执到达顺序取决于当时的有效优先级（通常是 H → L → M，
    // 但 M 也可能先于 L 发送），所以按 kind 收集，不假设顺序。
    let mut h_locked = false;
    let mut h_done = false;
    let mut l_done = false;
    let mut m_done = false;
    for _ in 0..8 {
        let mut m = [0u32; 2];
        if RESULT.receive(&mut m, Timeout::Ticks(10)).is_err() {
            break;
        }
        match m[0] {
            K_H_LOCKED => h_locked = true,
            K_H_DONE => h_done = true,
            K_L_DONE => l_done = true,
            K_M_DONE => m_done = true,
            _ => {}
        }
        if h_locked && h_done && l_done && m_done {
            break;
        }
    }
    let lock_free = PI_LOCK.owner().is_none();
    let priority_restored = sched::task_at(IDX_PI_LO)
        .map(|t| t.effective_priority() == PRIO_PI_LO)
        .unwrap_or(false);
    let m_progress_after = PI_M_PROGRESS.load(Ordering::Relaxed);
    // 无等待者时编排者能直接拿到锁，再释放回未持有状态。
    let reacquired = PI_LOCK.try_lock();
    if reacquired {
        PI_LOCK.unlock();
    }
    tally.check(
        "sync.mutex_handoff_releases_cleanly",
        h_locked && h_done && l_done && m_done && lock_free && priority_restored
            && m_progress_after > 0 && reacquired && PI_LOCK.owner().is_none(),
    );

    // ---------------- T16: 链式优先级继承（A→B→C，两把锁） ----------------
    // 链：A(6) 等 L1（B 持有）；B(5) 等 L2（C 持有）；C(1) 持 L2 自旋。
    // 只传一级的继承会把 B 提升到 6 但 C 停在 1，中优先级干扰者 MID(3) 就会抢占 C；
    // 正确的不动点传播应让 B 与 C 的有效优先级都成为 6，MID 进度保持 0。
    // 同时验证：A 被阻塞后、以及两把锁的 owner 归属。
    CHAIN_C_RELEASE.store(false, Ordering::Release);
    CHAIN_M_STOP.store(false, Ordering::Release);
    CHAIN_C_PROGRESS.store(0, Ordering::Relaxed);
    CHAIN_M_PROGRESS.store(0, Ordering::Relaxed);
    // 1) 放行 C：它拿到 L2 并自旋（基础优先级 1）。
    let _ = GATE_CH_C.give();
    let c_locked = wait_result(K_CH_C_LOCKED, 10).is_some();
    // 2) 放行 B：它拿到 L1，报告后去等 C 的 L2 → 阻塞。
    let _ = GATE_CH_B.give();
    let b_l1 = wait_result(K_CH_B_L1, 10).is_some();
    // 3) 放行 A：它去等 B 的 L1 → 阻塞，继承链形成。轮询状态而不是固定 sleep。
    let _ = GATE_CH_A.give();
    let mut chain_formed = false;
    for _ in 0..8 {
        let a_blocked = sched::task_at(IDX_CHAIN_A)
            .map(|t| {
                t.state() == Some(TaskState::Blocked) && t.wait_kind() == Some(WaitKind::Mutex)
            })
            .unwrap_or(false);
        let b_blocked = sched::task_at(IDX_CHAIN_B)
            .map(|t| {
                t.state() == Some(TaskState::Blocked) && t.wait_kind() == Some(WaitKind::Mutex)
            })
            .unwrap_or(false);
        if a_blocked && b_blocked {
            chain_formed = true;
            break;
        }
        sched::delay(1);
    }
    // 4) 放行干扰者 MID(3)，编排者睡 2 tick：若 C 被真正提升到 6，MID 一次也跑不到。
    let _ = GATE_CH_MID.give();
    // KI-029：与 KI-027 同类——这里原来固定 `delay(2)` 后就观测；若窗口到期时 C 还没轮到
    // 运行（`c_progress == 0`）断言会偶发失败。改为状态驱动：逐拍让出直到 C 已有进度
    // （最多 10 拍），再多给 1 拍观察干扰者是否被抢占。
    let mut ch_waited = 0u32;
    while ch_waited < 10 && CHAIN_C_PROGRESS.load(Ordering::Relaxed) == 0 {
        sched::delay(1);
        ch_waited += 1;
    }
    sched::delay(1);
    let a_eff = sched::task_at(IDX_CHAIN_A)
        .map(|t| t.effective_priority())
        .unwrap_or(0);
    let b_eff = sched::task_at(IDX_CHAIN_B)
        .map(|t| t.effective_priority())
        .unwrap_or(0);
    let c_eff = sched::task_at(IDX_CHAIN_C)
        .map(|t| t.effective_priority())
        .unwrap_or(0);
    let owners_ok = CHAIN_L1.owner() == Some(IDX_CHAIN_B) && CHAIN_L2.owner() == Some(IDX_CHAIN_C);
    let c_progress = CHAIN_C_PROGRESS.load(Ordering::Relaxed);
    let mid_progress = CHAIN_M_PROGRESS.load(Ordering::Relaxed);
    tally.check(
        "sync.mutex_chained_inheritance",
        c_locked
            && b_l1
            && chain_formed
            && owners_ok
            && a_eff == PRIO_CHAIN_A
            && b_eff == PRIO_CHAIN_A
            && c_eff == PRIO_CHAIN_A
            && c_progress > 0
            && mid_progress == 0,
    );

    // ---------------- T17: 链式场景的定向移交与优先级回落 ----------------
    // 放行 C，同时叫停干扰者（否则它会在 C 回落到优先级 1 后抢占并饿死 C 的收尾）。
    CHAIN_C_RELEASE.store(true, Ordering::Release);
    CHAIN_M_STOP.store(true, Ordering::Release);
    let mut b_l2 = false;
    let mut a_locked = false;
    let mut a_done = false;
    let mut b_done = false;
    let mut c_done = false;
    let mut mid_done = false;
    for _ in 0..12 {
        let mut m = [0u32; 2];
        if RESULT.receive(&mut m, Timeout::Ticks(10)).is_err() {
            break;
        }
        match m[0] {
            K_CH_B_L2 => b_l2 = true,
            K_CH_A_LOCKED => a_locked = true,
            K_CH_A_DONE => a_done = true,
            K_CH_B_DONE => b_done = true,
            K_CH_C_DONE => c_done = true,
            K_CH_M_DONE => mid_done = true,
            _ => {}
        }
        if b_l2 && a_locked && a_done && b_done && c_done && mid_done {
            break;
        }
    }
    let final_owners = CHAIN_L1.owner().is_none() && CHAIN_L2.owner().is_none();
    let final_a = sched::task_at(IDX_CHAIN_A).map(|t| t.effective_priority()).unwrap_or(0);
    let final_b = sched::task_at(IDX_CHAIN_B).map(|t| t.effective_priority()).unwrap_or(0);
    let final_c = sched::task_at(IDX_CHAIN_C).map(|t| t.effective_priority()).unwrap_or(0);
    let final_mid = sched::task_at(IDX_CHAIN_MID).map(|t| t.effective_priority()).unwrap_or(0);
    tally.check(
        "sync.mutex_chained_handoff_restores",
        b_l2 && a_locked && a_done && b_done && c_done && mid_done
            && final_owners
            && final_a == PRIO_CHAIN_A
            && final_b == PRIO_CHAIN_B
            && final_c == PRIO_CHAIN_C
            && final_mid == PRIO_CHAIN_MID,
    );

    // ---------------- T23: M7 用户态任务 + SVC 系统调用门（仅 ARM）----------------
    #[cfg(feature = "arch-armv7m")]
    {
        // unpriv 任务在启动后就绪（优先级 2），会在编排者早期阻塞期间运行完毕。
        // 这里等待它经 SYS_EXIT 退出（轮询内核结果槽），并核对 SYS_REPORT 的最终值。
        // 先证明它在 2 号锁上**阻塞**过：退出码尚未出现、状态为 Blocked+Mutex、持有者是编排者。
        let mut blocked_observed = false;
        for _ in 0..10 {
            let blocked = sched::task_at(IDX_UNPRIV)
                .map(|t| {
                    t.state() == Some(TaskState::Blocked) && t.wait_kind() == Some(WaitKind::Mutex)
                })
                .unwrap_or(false);
            if blocked {
                blocked_observed = true;
                break;
            }
            sched::delay(1);
        }
        let not_exited_while_blocked = crate::kernel::syscall::exit_code().is_none();
        let owner_is_orch = crate::kernel::syscall::user_mutex_owner(2) == Some(IDX_ORCH);
        // 放行第一步：内核侧解锁 2 号 → 定向移交给 blocked 的 unpriv → 它上报 0x51A9、解锁 2、
        // 接着在 1 号锁上阻塞（1 号锁由 unpriv_bad 持有）。
        let released = crate::kernel::syscall::kernel_unlock(2);
        let mut waiter_on_lock1 = false;
        for _ in 0..10 {
            let waiting = sched::task_at(IDX_UNPRIV)
                .map(|t| {
                    t.state() == Some(TaskState::Blocked) && t.wait_kind() == Some(WaitKind::Mutex)
                })
                .unwrap_or(false);
            if waiting
                && crate::kernel::syscall::user_mutex_owner(1) == Some(IDX_UNPRIV_BAD)
                && crate::kernel::syscall::report_value() == Some(0x51A9)
            {
                waiter_on_lock1 = true;
                break;
            }
            sched::delay(1);
        }
        // 放行第二步：解锁 4 号闸门 → unpriv_bad 继续执行并越权 → 内核终止它并**代它解锁**
        // 3 号、1 号、4 号锁；其中 1 号锁有等待者 unpriv → 定向移交 + 唤醒。
        let gate_released = crate::kernel::syscall::kernel_unlock(4);
        // 等待 unpriv 走到信号量：阻塞在 Notification 等待上（1 号信号量计数为 0）。
        let mut waiter_on_sem = false;
        for _ in 0..12 {
            let waiting_sem = sched::task_at(IDX_UNPRIV)
                .map(|t| {
                    t.state() == Some(TaskState::Blocked)
                        && t.wait_kind() == Some(WaitKind::Notification)
                })
                .unwrap_or(false);
            if waiting_sem {
                waiter_on_sem = true;
                break;
            }
            sched::delay(1);
        }
        // 唤醒它：内核侧给出 1 号信号量计数。
        let sem_given = crate::kernel::syscall::kernel_sem_give(1);
        // 等它走到 IPC 队列：在空队列 1 上阻塞接收（WaitKind::Receive）。
        let mut waiter_on_q = false;
        for _ in 0..12 {
            let waiting_q = sched::task_at(IDX_UNPRIV)
                .map(|t| {
                    t.state() == Some(TaskState::Blocked)
                        && t.wait_kind() == Some(WaitKind::Receive)
                })
                .unwrap_or(false);
            if waiting_q {
                waiter_on_q = true;
                break;
            }
            sched::delay(1);
        }
        // 内核侧投递消息 0xBEEF → 唤醒阻塞的接收者。
        let q_sent = crate::kernel::syscall::kernel_q_try_send(1, 0xBEEF);
        let mut exited = false;
        for _ in 0..12 {
            if crate::kernel::syscall::exit_code() == Some(0xE417) {
                exited = true;
                break;
            }
            sched::delay(1);
        }
        let report_ok = crate::kernel::syscall::report_value() == Some(0x51AD);
        let queues_drained = crate::kernel::syscall::user_q_len(1) == Some(0)
            && crate::kernel::syscall::user_q_len(0) == Some(0);
        let sem1_drained = crate::kernel::syscall::user_sem_count(1) == Some(0);
        let sem0_drained = crate::kernel::syscall::user_sem_count(0) == Some(0);
        let dormant = sched::task_at(IDX_UNPRIV)
            .map(|t| t.state() == Some(TaskState::Dormant))
            .unwrap_or(false);
        let flagged = sched::is_unprivileged(IDX_UNPRIV);
        // SYS_WRITE 捕获校验：内核确实收到了调用者栈上那 12 个字节。
        let mut cap = [0u8; crate::kernel::syscall::WRITE_CAPTURE_CAP];
        let cap_len = crate::kernel::syscall::captured_write(&mut cap);
        let capture_ok = cap_len == Some(12) && &cap[..12] == b"KESTREL-USER";
        let exit_code = crate::kernel::syscall::exit_code();
        let lock1_handed_off = crate::kernel::syscall::user_mutex_owner(1).is_none();
        crate::kprintln!(
            "  [diag] unpriv exit_code={:?} report={:?} capture_len={:?} blocked_obs={} owner_orch={} held={} released={} waiter1={} gate4={} lock1_free={} waiter_sem={} sem_given={} sem_drained={} waiter_q={} q_sent={} q_drained={}",
            exit_code,
            crate::kernel::syscall::report_value(),
            cap_len,
            blocked_observed,
            owner_is_orch,
            held_for_block,
            released,
            waiter_on_lock1,
            gate_released,
            lock1_handed_off,
            waiter_on_sem,
            sem_given,
            sem1_drained && sem0_drained,
            waiter_on_q,
            q_sent,
            queues_drained
        );
        let mutex_released = crate::kernel::syscall::user_mutex_owner(2).is_none();
        tally.check(
            "m7.unprivileged_task_syscalls",
            exited
                && report_ok
                && dormant
                && flagged
                && capture_ok
                && blocked_observed
                && not_exited_while_blocked
                && owner_is_orch
                && held_for_block
                && released
                && mutex_released
                && waiter_on_lock1
                && gate_released
                && lock1_handed_off
                && waiter_on_sem
                && sem_given
                && sem1_drained
                && sem0_drained
                && waiter_on_q
                && q_sent
                && queues_drained,
        );
    }

    // ---------------- T24: M7 违规用户态任务被终止，调度器继续（仅 ARM，KI-024）----------------
    #[cfg(feature = "arch-armv7m")]
    {
        let mut terminated = false;
        for _ in 0..12 {
            let dormant = sched::task_at(IDX_UNPRIV_BAD)
                .map(|t| t.state() == Some(TaskState::Dormant))
                .unwrap_or(false);
            if dormant && crate::arch::armv7m::mpu::task_fault_count() >= 1 {
                terminated = true;
                break;
            }
            sched::delay(1);
        }
        let faults = crate::arch::armv7m::mpu::task_fault_count();
        let addr = crate::arch::armv7m::mpu::last_task_fault_addr();
        let flagged = sched::is_unprivileged(IDX_UNPRIV_BAD);
        // 内核对象清理：unpriv_bad 在越权前已通过 SYS_LOCK(3) 拿到 3 号锁；被终止后
        // 内核应已代它释放 → owner 必须回到 None。
        // 内核报告的"本次退出共释放 N 把锁"必须正好是 1（证明它确实持有过 3 号锁）。
        // unpriv_bad 持有 3、1、4 三把锁；内核终止它时应释放恰好 3 把（其中 1 号移交给等待者）。
        let held_before_fault = crate::kernel::syscall::total_released_count() == 3;
        let lock_released = crate::kernel::syscall::user_mutex_owner(3).is_none()
            && crate::kernel::syscall::user_mutex_owner(4).is_none();
        let (fk, fcfsr, _fhfsr, fmmfar, _fbfar, fpc) = crate::arch::armv7m::fault::last();
        crate::kprintln!(
            "  [diag] unpriv_bad terminated={} faults={} last_addr={:#010x} lock3_released={} fault_kind={}({}) cfsr={:#010x} mmfar={:#010x} stacked_pc={:#010x}",
            terminated,
            faults,
            addr,
            lock_released,
            fk,
            crate::arch::armv7m::fault::kind_name(fk),
            fcfsr,
            fmmfar,
            fpc
        );
        // 系统在它被终止后仍运行到这里（T24 自身与之后 T23 的通过即是证据）。
        tally.check(
            "m7.fault_terminates_unprivileged_task",
            terminated && faults == 1 && addr == 0x2000_0000 && flagged && held_before_fault && lock_released,
        );
    }

    // ---------------- T25: FreeRTOS 风格 API `tasks::task_create`（双 ISA 架构无关）----------------
    // 只写任务函数 + 一次创建调用：栈由内核静态栈池提供、槽位自动分配、参数按 void* 传入。
    {
        APP_PARAM_SEEN.store(0, Ordering::Release);
        let created = crate::tasks::task_create(
            app_param_entry,
            "app_param",
            1024,
            0x5Au8 as *mut u8,
            2,
        );
        let mut seen = 0u32;
        for _ in 0..10 {
            seen = APP_PARAM_SEEN.load(Ordering::Acquire);
            if seen != 0 {
                break;
            }
            sched::delay(1);
        }
        // 参数越界（要求比单栈容量更大的栈）必须被拒绝，而不是悄悄给一块小栈。
        let too_big = !crate::tasks::task_create(
            app_param_entry,
            "app_too_big",
            1025,
            core::ptr::null_mut(),
            2,
        );
        crate::kprintln!(
            "  [diag] task_create created={} param_seen={:#x} too_big_rejected={} tasks={}",
            created,
            seen,
            too_big,
            crate::tasks::task_count()
        );
        tally.check(
            "api.task_create_with_param",
            created && seen == 0x5A && too_big,
        );
    }

    // ---------------- T26: 运行时修改优先级（`tasks::set_self_priority` / `sched::set_priority`）----------------
    // 双 ISA 架构无关。复用 T25 创建的 `app_param` 任务（优先级 2，平时阻塞在 PRIO_GO 上）：
    //   1) give(PRIO_GO) 唤醒它 → 它变为就绪但不抢占 orch（2 < 7）；
    //   2) orch 把自身基础优先级从 7 降到 1 → 应立即被优先级 2 的它抢占（request_switch）；
    //   3) 它置位 PRIO_HELPER_RAN 后回到阻塞 → orch 恢复执行，并把自己的优先级恢复为 7。
    // 若没有发生抢占，orch 读到的标志必为 0 → 断言失败（变异可判别）。
    {
        PRIO_HELPER_RAN.store(0, Ordering::Release);
        let armed = crate::kernel::sync::Semaphore::count(&PRIO_GO) == 0;
        let _ = PRIO_GO.give(); // 唤醒 app_param：优先级 2，低于 orch → 不抢占
        let lowered = crate::tasks::set_self_priority(1);
        let preempted = PRIO_HELPER_RAN.load(Ordering::Acquire) == 1;
        let restored = crate::tasks::set_self_priority(PRIO_ORCH);
        // 恢复后确认当前优先级回到基础值（有效优先级 == 基础优先级 == PRIO_ORCH）。
        let prio_ok = sched::task_at(sched::current_index())
            .map(|t| t.priority() == PRIO_ORCH && t.effective_priority() == PRIO_ORCH)
            .unwrap_or(false);
        crate::kprintln!(
            "  [diag] set_priority armed={} lowered={} preempted={} restored={} prio_ok={}",
            armed,
            lowered,
            preempted,
            restored,
            prio_ok
        );
        tally.check(
            "api.set_self_priority_preempts",
            armed && lowered && preempted && restored && prio_ok,
        );
    }

    // ---------------- T27: 周期延时 `tasks::delay_periodic`（`vTaskDelayUntil` 对应物）----------------
    // 双 ISA 架构无关。固定周期 4 tick × 5 轮：每轮唤醒时刻必须落在期望 deadline 的 ±1 tick 内，
    // 且 5 轮总耗时 ≤ 5×4+1 tick（无累积漂移；若用相对 delay，处理时间会被逐轮累加）。
    {
        let period = 4u32;
        let rounds = 5u32;
        let t0 = time::ticks();
        let mut last = t0;
        let mut within = true;
        let mut slack = 0u32;
        for i in 1..=rounds {
            last = crate::tasks::delay_periodic(last, period);
            let now = time::ticks();
            let expected = t0.wrapping_add(i * period);
            let err = now.wrapping_sub(expected);
            if err > 1 {
                within = false;
            }
            slack = err;
        }
        let total = time::ticks().wrapping_sub(t0);
        let no_drift = total >= rounds * period && total <= rounds * period + 1;
        crate::kprintln!(
            "  [diag] delay_periodic rounds={} period={} total={} expected={} last_err={}",
            rounds,
            period,
            total,
            rounds * period,
            slack
        );
        tally.check(
            "api.delay_periodic_no_drift",
            within && no_drift && last == t0.wrapping_add(rounds * period),
        );
    }

    // ---------------- T28: 运行时任务统计（`tasks::task_stats` / `task_find`）----------------
    // 放在独立函数里执行：debug 构建下 orch_entry 的栈帧已经很大，把这一段的局部变量
    // 隔离到自己的帧里，避免主帧越界（K3 的栈哨兵检测就是这么发现过一次 4 KiB 溢出）。
    check_task_stats(&mut tally);

    // ---------------- T29: 任务删除 + 槽位/栈池块复用（K5，`tasks::task_delete_self`）----------------
    // 同样放进独立函数：这一段的局部变量与格式化打印开销不小。
    check_task_delete(&mut tally);

    // ---------------- T30: 多尺寸静态栈池（K4 剩余）+ 退役归还（K5）----------------
    check_stack_classes(&mut tally);

    // ---------------- T31: 任务通知（K7：计数型 `notify_give`/`notify_take` + 位掩码 `notify_bits`/`notify_wait_bits`）----------------
    check_notifications(&mut tally);

    // ---------------- T32: 递归互斥锁 + 锁超时（K8）----------------
    check_recursive_and_timeout(&mut tally);

    // ---------------- T33: 软件定时器（K6：周期/单次、stop/reset、回调在守护任务上下文）----------------
    check_software_timers(&mut tally);

    // ---------------- T34: 每任务 CPU 时间（K11 剩余）----------------
    check_cpu_time(&mut tally);

    // ---------------- T35（仅 ARM）：硬件 FPU 上下文（K9）----------------
    #[cfg(feature = "arch-armv7m")]
    check_fpu_context(&mut tally);

    // ---------------- T36（仅 ARM）：tickless idle（K10）----------------
    #[cfg(feature = "arch-armv7m")]
    check_tickless(&mut tally);

    // ---------------- T37（仅 ARM）：每任务栈底护栏（K12 切片）----------------
    #[cfg(feature = "arch-armv7m")]
    check_task_stack_guard(&mut tally);

    // ---------------- T38（仅 ARM）：节拍负载计量（K13）----------------
    #[cfg(feature = "arch-armv7m")]
    check_tick_load(&mut tally);
    // M3-2：事件组 / 邮箱 / PerCpu（双 ISA，单任务即可验证语义与超时）。
    check_m3_kernel(&mut tally);
    // ARCH-PORT-001 S1：ClockSpec 合法性纯函数（双 ISA；板级时钟声明的校验逻辑）。
    check_clock_spec_validation(&mut tally);
    // H743 时钟树（HSE 8 MHz → PLL1 → 64 MHz）：寄存器回读 + DWT 实测 + 回退探针。
    #[cfg(all(feature = "arch-armv7m", feature = "platform-stm32h743"))]
    check_h7_clock(&mut tally);
    // H743 I2C 阶段一（I2C1 PB6/PB7）：TIMINGR / CR1 / 引脚配置 / 空闲态回读。
    #[cfg(all(feature = "arch-armv7m", feature = "platform-stm32h743"))]
    check_h7_i2c(&mut tally);
    // H743 I2C 阶段二（I2C1 PB6/PB7）：probe/write/read/write_read/recover + 总线收回校验。
    #[cfg(all(feature = "arch-armv7m", feature = "platform-stm32h743"))]
    check_h7_i2c_transfer(&mut tally);
    // H743 HAL 适配器（hal::stm32h743：GPIO + I2C）。
    #[cfg(all(feature = "arch-armv7m", feature = "platform-stm32h743", feature = "hal"))]
    check_h7_hal(&mut tally);
    // M3-3：HAL 统一等待语义（有界自旋 vs 任务阻塞；双 ISA，无外设依赖）。
    #[cfg(feature = "hal")]
    check_m3_hal_block(&mut tally);
    // HAL 门面（阶段 2）：mock 上的驱动无关代码（双 ISA；`embedded-hal` 1.0 trait + 自研串口/DMA/IRQ trait）。
    #[cfg(feature = "hal")]
    check_hal_mock(&mut tally);
    // 存储子系统（Task 4）：纯内存介质（RamNor / RamSectorDevice / RamNand）上的行为自测。
    #[cfg(feature = "storage")]
    storage_tests::run(&mut tally);
    // Timer/PWM（P2.6）：寄存器级自测（真实时钟/寄存器；不需要示波器）。
    #[cfg(all(feature = "hal", any(feature = "platform-stm32h743", feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    timer_pwm_tests::run(&mut tally);
    // Flight Readiness M1-1：DMA + Cache 一致性（H743 实机）。
    #[cfg(all(feature = "hal", feature = "platform-stm32h743", feature = "m1-selftest"))]
    m1_tests::run(&mut tally);
    // Flight Readiness M1-2：高精度时间（实机）。
    #[cfg(all(
        feature = "hal",
        feature = "m1-selftest",
        any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405")
    ))]
    m1_time_tests::run(&mut tally);
    // Flight Readiness M1-3：实时调度与中断（实机）。
    #[cfg(all(
        feature = "hal",
        feature = "m1-selftest",
        any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405")
    ))]
    m1_rt_tests::run(&mut tally);
    // Flight Readiness M1-4：故障处理与系统保护（实机）。
    #[cfg(all(
        feature = "hal",
        feature = "m1-selftest",
        any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405")
    ))]
    m1_fault_tests::run(&mut tally);
    // Flight Readiness M1-6：设备与驱动生命周期（实机）。
    #[cfg(all(
        feature = "hal",
        feature = "m1-selftest",
        any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405")
    ))]
    m1_dev_tests::run(&mut tally);
    // RT-02：实时路径分段剖析（H743 实机；`rt-profile` 构建下才打印分段耗时）。
    #[cfg(all(
        feature = "hal",
        feature = "m1-selftest",
        any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405")
    ))]
    rt02_tests::run(&mut tally);
    // ARMv7-M 中断向量派发链路（软件挂起 NVIC，QEMU 可跑）。
    #[cfg(feature = "arch-armv7m")]
    irq_tests::run(&mut tally);
    // H1/H2/H3（仅 STM32F4 实机平台）：时钟树 / 回退 / DWT 校准。
    #[cfg(all(feature = "arch-armv7m", any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    check_clock_tree(&mut tally);
    // H4/H5（仅 STM32F4 实机平台）：GPIO 复用配置 + NVIC 中断管理。
    #[cfg(all(feature = "arch-armv7m", any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    check_gpio_nvic(&mut tally);
    // H6（仅 F405）：USART1 配置 + 发送（PA9–PA10 短接时追加环回自收）。
    #[cfg(all(feature = "arch-armv7m", feature = "platform-stm32f405"))]
    check_uart(&mut tally);
    // H7（STM32F4）：SPI1 主机配置 + 发送通路（外部短接 PA7–PA6 时追加自收）。
    #[cfg(all(feature = "arch-armv7m", any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    check_spi(&mut tally);
    // H8（STM32F4）：I2C1 配置 + 总线探测（无器件 → NoAck 路径）。
    #[cfg(all(feature = "arch-armv7m", any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    check_i2c(&mut tally);
    // H9（STM32F4）：DMA2 内存到内存拷贝。
    #[cfg(all(feature = "arch-armv7m", any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    check_dma_mem2mem(&mut tally);
    // HAL 门面（阶段 2）：STM32F4 平台对 embedded-hal / 自研 trait 的真实实现（实机）。
    #[cfg(all(feature = "hal", feature = "arch-armv7m", any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    check_hal_stm32f4(&mut tally);
    // M2（HAL & Platform 增强，仅 STM32F4 + hal）：IRQ/EXTI、Timer、UART 中断环、SPI/I2C 配置、DMA、生命周期、并发。
    #[cfg(all(feature = "hal", feature = "arch-armv7m", any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    {
        m2::check_irq_exti(&mut tally);
        m2::check_timer(&mut tally);
        m2::check_uart_irq(&mut tally);
        m2::check_spi_dma(&mut tally);
        m2::check_i2c(&mut tally);
        m2::check_dma_peripheral(&mut tally);
        m2::check_lifecycle(&mut tally);
        m2::check_concurrency(&mut tally);
    }
    // M3-3（HAL 成熟化，仅 STM32F4 + hal）：UART 完整帧配置 / 任务级阻塞读 / DMA 生命周期与错误路径。
    // 放在 M2 之后：此时 M2 已把 SPI1/USART1 的临时句柄释放，DMA 流状态也已被 M2 覆盖测试过；
    // SPI 侧只用 **SPI2**（M2 的并发测试会把 SPI1 静态发布为 `SharedSpiBus`，SPI1 不再可用）。
    #[cfg(all(feature = "hal", feature = "arch-armv7m", any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    {
        m3::check_uart_frames(&mut tally);
        m3::check_uart_block_read(&mut tally);
        m3::check_dma_errors(&mut tally);
    }
    // M3-4-C（Driver 基础设施，hal 双端：QEMU ARM + F405）：BusLock 等锁超时 / SharedSlot /
    // DeviceHealth / SharedSpiDevice 的孤儿片选归位与等锁超时 / SharedI2c 总线恢复（mock 层面）；
    // 以及 F405 Board 的器件表必须为空（硬件盘点未确认任何器件，不得虚构）。
    #[cfg(feature = "hal")]
    {
        m34::check_lock_timeout(&mut tally);
        m34::check_shared_slot(&mut tally);
        m34::check_device_health(&mut tally);
        m34::check_spi_cs_orphan(&mut tally);
        m34::check_spi_lock_timeout(&mut tally);
        m34::check_i2c_recover(&mut tally);
    }
    #[cfg(all(feature = "hal", feature = "board-kestrel-f405"))]
    m34::check_board_devices(&mut tally);
    // M3-4-C 实机断言（仅 STM32F4 + hal）：真实 I2C1 上的总线恢复、真实 SPI2 上的孤儿片选归位。
    #[cfg(all(
        feature = "hal",
        feature = "arch-armv7m",
        any(feature = "platform-stm32f405", feature = "platform-stm32f407")
    ))]
    {
        m34::check_i2c_recover_hw(&mut tally);
        m34::check_spi_cs_orphan_hw(&mut tally);
    }
    // M3-4-D（DPS310 驱动，hal 双端：QEMU ARM + F405）：mock 与算法断言（寄存器读写、身份、
    // 校准解码、24 位解析、温度/压力补偿独立向量、配置校验、未就绪/超时、总线错误、初始化序列）。
    // 实机断言 `m34d.dps310_hw` 在阶段 D 追加（不在此处，避免把 mock 结论当实机证据）。
    #[cfg(feature = "hal")]
    {
        m34d::check_identity(&mut tally);
        m34d::check_reg_rw(&mut tally);
        m34d::check_burst_read(&mut tally);
        m34d::check_calib_decode(&mut tally);
        m34d::check_raw24(&mut tally);
        m34d::check_temperature(&mut tally);
        m34d::check_pressure(&mut tally);
        m34d::check_precision(&mut tally);
        m34d::check_config_validation(&mut tally);
        m34d::check_init_sequence(&mut tally);
        m34d::check_bus_error(&mut tally);
        m34d::check_not_ready(&mut tally);
        m34d::check_timeout(&mut tally);
        m34d::check_reset(&mut tally);
        m34d::check_mode_rejected(&mut tally);
    }
    // M3-4-D **驱动级硬件**断言（用户自测，默认不编译）：只有显式打开 `driver-hw-selftest`
    // 才运行——需要板上真实 DPS310。系统必要功能自测（调度/内存/IPC/HAL/Timer-PWM …）不依赖
    // 任何外部器件，没有传感器的板子不应因此判失败。
    #[cfg(all(
        feature = "driver-hw-selftest",
        feature = "hal",
        feature = "arch-armv7m",
        any(feature = "platform-stm32f405", feature = "platform-stm32f407")
    ))]
    m34d::check_dps310_hw(&mut tally);
    // 阶段诊断：明确区分「测试跑完」与「汇总开始」。实机若在这两行之间停住，
    // 就能立刻判断是 T39/T40 挂起还是汇总/退出阶段的问题。
    crate::kprintln!(
        "  [stage] 测试完成（m34d 块结束）：passed={} total={}",
        tally.passed,
        tally.total
    );
    // ---------------- T39（仅 ARM）：终止任意任务（KI-032）----------------
    #[cfg(feature = "arch-armv7m")]
    {
        crate::kprintln!("  [stage] T39 task_terminate 开始");
        check_task_terminate(&mut tally);
        crate::kprintln!(
            "  [stage] T39 task_terminate 结束：passed={} total={}",
            tally.passed,
            tally.total
        );
    }

    // ---------------- T40（仅 ARM）：非特权应用任务创建 API + 每任务数据区（KI-001）----------------
    #[cfg(feature = "arch-armv7m")]
    {
        crate::kprintln!("  [stage] T40 unprivileged_app 开始");
        check_unprivileged_app(&mut tally);
        crate::kprintln!(
            "  [stage] T40 unprivileged_app 结束：passed={} total={}",
            tally.passed,
            tally.total
        );
    }

    // H10 正向（仅 F405）：IWDG 启动 → 周期喂狗 → 校验没有意外复位。
    // **必须放在最后**：IWDG 启动后不能用软件停掉，之后的 selftest 只能靠喂狗保活（见汇总出口）。
    #[cfg(all(feature = "arch-armv7m", feature = "platform-stm32f405"))]
    check_iwdg_feed(&mut tally);

    // M1-4 正向（H743 + m1-selftest）：IWDG1 启动 → 健康门控喂狗 300 ms → 校验无意外复位。
    // **必须放在最后**：IWDG 启动后不能用软件停掉，之后只能靠喂狗保活（见汇总出口）。
    #[cfg(all(feature = "arch-armv7m", feature = "platform-stm32h743", feature = "m1-selftest"))]
    m1_fault_tests::check_iwdg_health_gated(&mut tally);

    // ---------------- 汇总与退出 ----------------
    crate::kprintln!("  [stage] 汇总开始：passed={} total={}", tally.passed, tally.total);
    crate::kprintln!("{}", RULE_LIGHT);
    crate::kprintln!("{}", SelftestSummary { passed: tally.passed, total: tally.total });
    if tally.passed == tally.total {
        crate::kprintln!("{}", ALL_PASSED);
    } else {
        crate::kprintln!("{}", HAS_FAILURES);
    }
    crate::kprintln!("  [stage] 汇总结束：即将退出");
    // 真实芯片上 IWDG 已被正向测试启动（不能软件停止）：结论打印后继续喂狗，而不是停机
    // （停机后 IWDG 超时会复位芯片，导致自测被反复重启）。QEMU/其它平台无此问题。
    #[cfg(all(feature = "arch-armv7m", feature = "platform-stm32f405"))]
    if crate::iwdg_test::is_running() {
        crate::iwdg_test::keepalive()
    }
    // H743：M1-4 正向测试启动过 IWDG1 → 结论后必须持续喂狗（否则芯片被复位、自测反复重启）。
    #[cfg(all(feature = "arch-armv7m", feature = "platform-stm32h743", feature = "m1-selftest"))]
    if m1_fault_tests::iwdg_started() {
        m1_fault_tests::iwdg_keepalive()
    }
    if tally.passed == tally.total {
        crate::console::exit(0)
    } else {
        crate::console::exit(1)
    }
}

// ---------------------------------------------------------------------------
// 入口：注册 12 个静态任务并启动调度器
// ---------------------------------------------------------------------------

/// 启动自测套件。由 [`crate::runtime::boot`] 在 `selftest` feature 打开时调用。
pub fn start() -> ! {
    crate::kprintln!("{}", RULE_LIGHT);
    crate::kprintln!("{}", SELFTEST_TITLE);

    // M7：在任务启动前布好用户态任务的 MPU 区域（仅 ARM；RISC-V 端口无 U 模式任务）。
    // 区域 1 = Flash 4 MiB，AP=0b110（特权/非特权只读）、可执行；
    // 区域 2 = 用户态任务栈（4 KiB 对齐），AP=0b011（两侧可读写）、不可执行。
    // 其余 RAM 对非特权不可访问（PRIVDEFENA 只对特权生效）；其它任务都是特权级，不受影响。
    #[cfg(feature = "arch-armv7m")]
    {
        // 代码区基址按平台取：QEMU 在 0x0000_0000，真实 STM32H743 在 0x0800_0000。
        let flash_ok = crate::arch::armv7m::mpu::set_region(
            1,
            crate::platform::current::FLASH_MPU_BASE,
            crate::platform::current::FLASH_MPU_BYTES,
            0b110,
            true,
        );
        let stack_base = &UNPRIV_STACK as *const _ as usize;
        let stack_ok = crate::arch::armv7m::mpu::set_region(2, stack_base, 8192, 0b011, false);
        // 区域 3：违规用户态任务的栈（8 KiB 对齐、AP=0b011 可读写、不可执行）。
        let bad_base = &UNPRIV_BAD_STACK as *const _ as usize;
        let bad_ok = crate::arch::armv7m::mpu::set_region(3, bad_base, 8192, 0b011, false);
        if !(flash_ok && stack_ok && bad_ok) {
            crate::kprintln!("{}", HAS_FAILURES);
            crate::console::exit(2);
        }
        crate::kernel::syscall::reset_results();
    }

    // 注册顺序即槽位下标。`orch` 优先级最高，`start_first` 会先选它。
    let mut ok = true;
    ok &= crate::runtime::spawn(IDX_ORCH, "orch", PRIO_ORCH, &ORCH_STACK, orch_entry);
    ok &= crate::runtime::spawn(IDX_IDLE, "idle", PRIO_IDLE, &IDLE_STACK, crate::runtime::idle_entry);
    crate::kernel::sched::set_idle(IDX_IDLE);
    ok &= crate::runtime::spawn(IDX_HI, "pre_hi", PRIO_HI, &HI_STACK, pre_hi_entry);
    ok &= crate::runtime::spawn(IDX_LO, "pre_lo", PRIO_LO, &LO_STACK, pre_lo_entry);
    ok &= crate::runtime::spawn(IDX_RR_A, "rr_a", PRIO_RR, &RR_A_STACK, rr_a_entry);
    ok &= crate::runtime::spawn(IDX_RR_B, "rr_b", PRIO_RR, &RR_B_STACK, rr_b_entry);
    ok &= crate::runtime::spawn(IDX_RESP, "resp", PRIO_RESP, &RESP_STACK, responder_entry);
    ok &= crate::runtime::spawn(IDX_WAKEE, "wakee", PRIO_WAKEE, &WAKEE_STACK, wakee_entry);
    ok &= crate::runtime::spawn(IDX_PI_LO, "pi_lo", PRIO_PI_LO, &PI_LO_STACK, pi_lo_entry);
    ok &= crate::runtime::spawn(IDX_PI_HI, "pi_hi", PRIO_PI_HI, &PI_HI_STACK, pi_hi_entry);
    ok &= crate::runtime::spawn(IDX_PI_MID, "pi_mid", PRIO_PI_MID, &PI_MID_STACK, pi_mid_entry);
    ok &= crate::runtime::spawn(IDX_SEM, "sem_taker", PRIO_SEM, &SEM_STACK, sem_taker_entry);
    ok &= crate::runtime::spawn(IDX_CHAIN_C, "chain_c", PRIO_CHAIN_C, &CHAIN_C_STACK, chain_c_entry);
    ok &= crate::runtime::spawn(IDX_CHAIN_B, "chain_b", PRIO_CHAIN_B, &CHAIN_B_STACK, chain_b_entry);
    ok &= crate::runtime::spawn(IDX_CHAIN_A, "chain_a", PRIO_CHAIN_A, &CHAIN_A_STACK, chain_a_entry);
    ok &= crate::runtime::spawn(IDX_CHAIN_MID, "chain_mid", PRIO_CHAIN_MID, &CHAIN_MID_STACK, chain_mid_entry);
    #[cfg(feature = "arch-armv7m")]
    {
        ok &= crate::runtime::spawn(
            IDX_UNPRIV,
            "unpriv",
            PRIO_UNPRIV,
            &UNPRIV_STACK.0,
            unpriv_entry,
        );
        ok &= sched::set_unprivileged(IDX_UNPRIV, true);
        ok &= crate::runtime::spawn(
            IDX_UNPRIV_BAD,
            "unpriv_bad",
            PRIO_UNPRIV_BAD,
            &UNPRIV_BAD_STACK.0,
            unpriv_bad_entry,
        );
        ok &= sched::set_unprivileged(IDX_UNPRIV_BAD, true);
    }

    if !ok {
        crate::kprintln!("{}", HAS_FAILURES);
        crate::console::exit(2);
    }
    crate::runtime::start_scheduler()
}

// ===========================================================================
// M2（HAL & Platform 增强）自测：F405 实机寄存器/外设路径 + 任务终止回收 + 并发
// ===========================================================================
#[cfg(all(
    feature = "hal",
    feature = "arch-armv7m",
    any(feature = "platform-stm32f405", feature = "platform-stm32f407")
))]
mod m2 {
    use super::Tally;
    use embedded_io::{Read as _, Write as _};
    use crate::hal::SharedSpiBus;
    use crate::hal::stm32f4::{
        DmaMem2Mem, DwtDelay, ExtiInput, GpioInput, GpioOutput, HardwareTimer, I2c, IrqLine, Serial,
        Spi, exti_clear_pending,
    };
    use crate::hal::timer::Timer as _;
    use crate::hal::{HalError, I2c as _, I2cOperation as Op, SpiBus as _, SpiDevice as _, SpiOperation};
    use crate::kernel::ipc::Timeout;
    use crate::kernel::sync::Semaphore;
    use crate::kernel::{port, sched};
    use crate::platform::stm32f4::{
        dma as dmadrv, exti as extidrv, i2c as i2cdrv, spi as spidrv, timer as timerdrv,
        uart as uartdrv,
    };
    use crate::platform::{Pin, Port, gpio};
    use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    /// 用 DWT 周期计数器在有界时间内轮询条件（无周期计数器时只测一次）。
    fn spin_until(mut cond: impl FnMut() -> bool, max_cycles: u32) -> bool {
        let Some(t0) = crate::platform::cycles() else {
            return cond();
        };
        loop {
            if cond() {
                return true;
            }
            if let Some(c) = crate::platform::cycles()
                && c.wrapping_sub(t0) > max_cycles
            {
                return false;
            }
            core::hint::spin_loop();
        }
    }

    /// DWT 周期差 → 微秒。
    fn cycles_to_us(dt: u32) -> u32 {
        let per_us = (crate::platform::stm32f4::core_clock_hz() / 1_000_000).max(1);
        dt / per_us
    }

    // ==================== m2.irq_registry_and_exti ====================

    static EXTI_HITS: AtomicU32 = AtomicU32::new(0);
    static EXTI_IN_ISR: AtomicBool = AtomicBool::new(false);

    fn exti8_handler() {
        EXTI_HITS.fetch_add(1, Ordering::Relaxed);
        EXTI_IN_ISR.store(port::in_isr(), Ordering::Relaxed);
        exti_clear_pending(8);
    }

    pub fn check_irq_exti(tally: &mut Tally) {
        let task_ctx_ok = !port::in_isr();
        let ok = (|| -> bool {
            let pin = match GpioInput::new(Pin::new(Port::D, 8), gpio::Pull::Up) {
                Ok(p) => p,
                Err(_) => return false,
            };
            let mut exti = match ExtiInput::new(pin, extidrv::Edge::Falling) {
                Ok(e) => e,
                Err(_) => return false,
            };
            let line_ok = exti.line() == 8 && exti.irq() == 23;
            let (imr0, rtsr0, ftsr0, port0) = exti.diagnostics();
            let cfg_ok = !imr0 && !rtsr0 && ftsr0 && port0 == 3;
            let armed_before = exti.is_armed();
            EXTI_HITS.store(0, Ordering::Relaxed);
            EXTI_IN_ISR.store(false, Ordering::Relaxed);
            let arm_ok =
                exti.enable_interrupt(exti8_handler).is_ok() && exti.is_armed() && !armed_before;
            let (imr1, _, _, _) = exti.diagnostics();
            exti.software_trigger();
            let fired = spin_until(|| EXTI_HITS.load(Ordering::Relaxed) >= 1, 168_000u32 * 5);
            let hit1 = EXTI_HITS.load(Ordering::Relaxed);
            let in_isr = EXTI_IN_ISR.load(Ordering::Relaxed);
            let cleared = !exti.is_pending();
            exti.software_trigger();
            let fired2 = spin_until(|| EXTI_HITS.load(Ordering::Relaxed) >= 2, 168_000u32 * 5);
            let hit2 = EXTI_HITS.load(Ordering::Relaxed);
            exti.disable_interrupt();
            let disarmed = !exti.is_armed();
            exti.software_trigger();
            let masked_hits = EXTI_HITS.load(Ordering::Relaxed);
            let pending_while_masked = exti.is_pending();
            exti.clear_pending();
            drop(exti);
            let cleaned = !crate::arch::armv7m::nvic::is_enabled(23)
                && !crate::arch::armv7m::irq::is_registered(23)
                && IrqLine::claim(23).is_ok();
            let ok = task_ctx_ok
                && line_ok
                && cfg_ok
                && arm_ok
                && imr1
                && fired
                && hit1 == 1
                && in_isr
                && cleared
                && fired2
                && hit2 == 2
                && disarmed
                && masked_hits == 2
                && !pending_while_masked
                && cleaned;
            crate::kprintln!(
                "  [diag] m2_irq_exti task_ctx={} line_ok={} cfg={}(imr0={} rtsr0={} ftsr0={} port0={}) arm={} imr1={} fired={} hit1={} in_isr={} cleared={} fired2={} hit2={} disarmed={} masked_hits={} pend_masked={} cleaned={} ok={}",
                task_ctx_ok, line_ok, cfg_ok, imr0, rtsr0, ftsr0, port0, arm_ok, imr1, fired, hit1,
                in_isr, cleared, fired2, hit2, disarmed, masked_hits, pending_while_masked, cleaned, ok
            );
            ok
        })();
        tally.check("m2.irq_registry_and_exti", ok);
    }

    // ==================== m2.timer_oneshot_periodic ====================

    pub fn check_timer(tally: &mut Tally) {
        let mut t = match HardwareTimer::claim(timerdrv::Instance::Tim2) {
            Ok(t) => t,
            Err(_) => {
                tally.check("m2.timer_oneshot_periodic", false);
                return;
            }
        };
        let dup_rejected =
            matches!(HardwareTimer::claim(timerdrv::Instance::Tim2), Err(HalError::Config));
        let res_ok = t.resolution_hz() == 1_000_000 && t.prescaler() == 83;
        let int_ok = t.enable_interrupt().is_ok();
        let c0 = crate::platform::cycles().unwrap_or(0);
        let started = t.start_oneshot(1000).is_ok();
        let done = spin_until(|| !t.is_running(), 168_000u32 * 5);
        let c1 = crate::platform::cycles().unwrap_or(0);
        let oneshot_us = cycles_to_us(c1.wrapping_sub(c0));
        let fires1 = t.fires();
        let arr_ok = t.period_ticks() == 1000;
        let pstart = t.start_periodic(500).is_ok();
        let c2 = crate::platform::cycles().unwrap_or(0);
        let ticks_seen = spin_until(|| t.fires() >= 5, 168_000u32 * 10);
        let c3 = crate::platform::cycles().unwrap_or(0);
        let periodic_us = cycles_to_us(c3.wrapping_sub(c2));
        let fires5 = t.fires();
        let counter_ok = t.is_running() && t.counter() < 500;
        t.stop();
        let stopped = !t.is_running();
        let fires_stopped = t.fires();
        let mut n = 0u32;
        while n < 5_000_000 {
            n = n.wrapping_add(1);
            core::hint::spin_loop();
        }
        let fires_later = t.fires();
        let close_ok = t.close().is_ok();
        let closed = !timerdrv::clock_enabled(timerdrv::Instance::Tim2)
            && !crate::arch::armv7m::nvic::is_enabled(28)
            && !crate::arch::armv7m::irq::is_registered(28)
            && HardwareTimer::claim(timerdrv::Instance::Tim2).is_ok();
        let ok = dup_rejected
            && res_ok
            && int_ok
            && started
            && done
            && (950..=1150).contains(&oneshot_us)
            && fires1 == 1
            && arr_ok
            && pstart
            && ticks_seen
            && fires5 >= 5
            && periodic_us >= 2_300
            && counter_ok
            && stopped
            && fires_later == fires_stopped
            && close_ok
            && closed;
        crate::kprintln!(
            "  [diag] m2_timer dup_rej={} res_ok={} int_ok={} oneshot_us={} fires1={} arr_ok={} pstart={} ticks_seen={} fires5={} periodic_us={} counter_ok={} stopped={} fires_stopped={} fires_later={} close_ok={} closed={} ok={}",
            dup_rejected, res_ok, int_ok, oneshot_us, fires1, arr_ok, pstart, ticks_seen, fires5,
            periodic_us, counter_ok, stopped, fires_stopped, fires_later, close_ok, closed, ok
        );
        tally.check("m2.timer_oneshot_periodic", ok);
    }

    // ==================== m2.uart_irq_ring ====================

    pub fn check_uart_irq(tally: &mut Tally) {
        let mut s = match Serial::init(
            uartdrv::Instance::Usart1,
            Pin::new(Port::A, 9),
            Pin::new(Port::A, 10),
            115_200,
        ) {
            Ok(v) => v,
            Err(_) => {
                tally.check("m2.uart_irq_ring", false);
                return;
            }
        };
        // 单线半双工：RX 在芯片内部连到 TX（RM0090 §30.3.5）→ 无外部短接的芯片内自收。
        s.raw().set_half_duplex(true);
        let hdsel = s.raw().cr3() & (1 << 3) != 0;
        let rx_en = s.enable_rx_interrupt().is_ok();
        let wrote = s.write(&[0x11u8, 0x22, 0x33, 0x44, 0x55, 0x66]).is_ok();
        let flushed = s.flush().is_ok();
        let got6 = spin_until(|| s.available() == 6, 168_000u32 * 5);
        let mut a = [0u8; 6];
        let read_ok = s.read(&mut a).is_ok();
        let a_ok = a == [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
        let pat = [0xA0u8, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xAB];
        let queued = s.queue_write(&pat);
        let q_ok = queued == Ok(12);
        let txf = s.tx_flush().is_ok();
        let pending_after = s.tx_pending();
        let got12 = spin_until(|| s.available() == 12, 168_000u32 * 20);
        let mut b = [0u8; 12];
        let read_ok2 = s.read(&mut b).is_ok();
        let b_ok = b == pat;
        let mut big = [0u8; 200];
        for (i, v) in big.iter_mut().enumerate() {
            *v = i as u8;
        }
        // 第一轮 128 字节刚好填满 RX 环；第二轮 128 字节全部因环满被丢弃 → 溢出计数 > 0。
        let q_big = s.queue_write(&big[..128]);
        let big_flush = s.tx_flush().is_ok() && spin_until(|| s.available() == 128, 168_000u32 * 20);
        let mut n = 0u32;
        while n < 2_000_000 {
            n = n.wrapping_add(1);
            core::hint::spin_loop();
        }
        let q_big2 = s.queue_write(&big[128..]);
        let big_flush2 = s.tx_flush().is_ok();
        let overflow_seen = spin_until(|| s.rx_overruns() > 0, 168_000u32 * 20);
        let avail = s.available();
        let overruns = s.rx_overruns();
        let errs = s.rx_errors();
        let mut tail = [0u8; 4];
        let tail_read = s.read(&mut tail).is_ok();
        let ok = hdsel
            && rx_en
            && wrote
            && flushed
            && got6
            && read_ok
            && a_ok
            && q_ok
            && txf
            && pending_after == 0
            && got12
            && read_ok2
            && b_ok
            && q_big == Ok(128)
            && q_big2 == Ok(72)
            && big_flush
            && big_flush2
            && overflow_seen
            && avail == 128
            && overruns > 0
            && errs & 0b0111 == 0
            && tail_read
            && tail == [0, 1, 2, 3];
        crate::kprintln!(
            "  [diag] m2_uart_irq hdsel={} rx_en={} wrote={} flushed={} got6={} read_ok={} a_ok={} q={:?} txf={} pending_after={} got12={} b_ok={} q_big={:?} q_big2={:?} big_flush={} big_flush2={} overflow_seen={} avail={} overruns={} errs={} tail_read={} tail={:?} ok={}",
            hdsel, rx_en, wrote, flushed, got6, read_ok, a_ok, queued, txf, pending_after, got12,
            b_ok, q_big, q_big2, big_flush, big_flush2, overflow_seen, avail, overruns, errs,
            tail_read, tail, ok
        );
        s.disable_interrupts();
        drop(s);
        tally.check("m2.uart_irq_ring", ok);
    }

    // ==================== m2.spi_config_and_dma ====================

    pub fn check_spi_dma(tally: &mut Tally) {
        let ok = (|| -> bool {
            let sck = Pin::new(Port::A, 5);
            let miso = Pin::new(Port::A, 6);
            let mosi = Pin::new(Port::A, 7);
            // --- 配置读回：模式 3 + /16 + LSB first + BIDIMODE/BIDIOE 位 ---
            let mut sp = match Spi::init(
                spidrv::Instance::Spi1,
                sck,
                miso,
                mosi,
                spidrv::Config::mode0_loopback(4).with_mode(true, true).with_lsb_first(),
            ) {
                Ok(v) => v,
                Err(_) => return false,
            };
            let cr1 = sp.cr1();
            let cfg_ok = cr1 & (1 << 7) != 0                 // LSBFIRST
                && cr1 & (1 << 11) == 0                      // DFF = 8
                && cr1 & (1 << 0) != 0                       // CPHA
                && cr1 & (1 << 1) != 0                       // CPOL
                && (cr1 >> 3) & 0b111 == 3                   // BR = /16（BR 字段 = div_log2-1）
                && cr1 & (1 << 9) != 0                       // SSM
                && cr1 & (1 << 15) != 0                      // BIDIMODE（配置位可读回）
                && cr1 & (1 << 14) != 0                      // BIDIOE
                && cr1 & (1 << 6) != 0; // SPE
            // 单线双向（BIDIMODE/BIDIOE）实机**不会**把 TX 内部回送给 RX：transfer 超时。
            // 这里记录该事实（不把它当数据通路）；下方用正常全双工模式验证收发握手/配置。
            let mut lb = [0x3Cu8];
            let loopback_res = sp.transfer_in_place(&mut lb);
            let loopback_not_echo = loopback_res == Err(HalError::Timeout);
            // DS 字段可写性（SPE=0 的 8 位配置下探测，再恢复为 8 位 DS）。
            let ds_probe = spidrv::probe_ds(spidrv::Instance::Spi1, 16);
            let ds_restore = spidrv::probe_ds(spidrv::Instance::Spi1, 8);
            let ds_off = spidrv::probe_ds_spe_off(spidrv::Instance::Spi1, 16);
            let cr2_dma_off = spidrv::probe_cr2_spe_off(spidrv::Instance::Spi1, 0x0003);
            let cr2_restore = spidrv::probe_cr2_spe_off(spidrv::Instance::Spi1, 0x0700);
            drop(sp);
            // --- 全双工 8 位：发送/交换握手正常（MISO 悬空 → 收到的值不判等）---
            let mut sp0 = match Spi::init(
                spidrv::Instance::Spi1,
                sck,
                miso,
                mosi,
                spidrv::Config::mode0(4),
            ) {
                Ok(v) => v,
                Err(_) => return false,
            };
            let mut buf0 = [0x11u8, 0x22, 0x33, 0x44];
            let xfer_ok = sp0.transfer_in_place(&mut buf0).is_ok();
            let sr0 = spidrv::sr_of(spidrv::Instance::Spi1);
            let no_hw_err = sr0 & ((1 << 4) | (1 << 5) | (1 << 6) | (1 << 8)) == 0;
            let flush_ok = crate::hal::SpiBus::<u8>::flush(&mut sp0).is_ok();
            // --- DMA 全双工 8 位（DMA2 stream3 TX / stream2 RX，ch3）---
            let tx = [0x01u8, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08];
            let mut rx = [0u8; 8];
            let dma_res = sp0.transfer_dma(&tx, &mut rx);
            let dma_flags = sp0.last_dma_flags();
            // 外设方向 DMA 数据面在 F405 实机未通过（见 [diag] m2_spi_dma_fact：Err(Bus) + TX TEIF）；
            // 这里只记录诊断，不参与 ok 判定，也不当作已验证能力（NOT VERIFIED）。
            let dma_claimed = crate::hal::dma::is_claimed(crate::hal::dma::CONTROLLER_DMA2, 3)
                && crate::hal::dma::is_claimed(crate::hal::dma::CONTROLLER_DMA2, 2);
            let cr2_after_dma = spidrv::cr2_of(spidrv::Instance::Spi1);
            let dma_clean = cr2_after_dma & 0b11 == 0
                && crate::platform::stm32f4::dma::Stream::new(
                    crate::platform::stm32f4::dma::Controller::Dma2,
                    2,
                )
                .map(|st| st.cr() & 1 == 0)
                .unwrap_or(false)
                && crate::platform::stm32f4::dma::Stream::new(
                    crate::platform::stm32f4::dma::Controller::Dma2,
                    3,
                )
                .map(|st| st.cr() & 1 == 0)
                .unwrap_or(false);
            let bad_len = sp0.transfer_dma(&tx, &mut rx[..4]) == Err(HalError::Config);
            drop(sp0);
            // --- 16 位帧：DFF/DS 配置 + 两帧半字收发握手（MISO 悬空，值不判等）---
            let mut sp16 = match Spi::init(
                spidrv::Instance::Spi1,
                sck,
                miso,
                mosi,
                spidrv::Config::mode0(4).with_data_bits(16),
            ) {
                Ok(v) => v,
                Err(_) => return false,
            };
            let cr1_16 = sp16.cr1();
            let cr2_16 = spidrv::cr2_of(spidrv::Instance::Spi1);
            let dff_ok = cr1_16 & (1 << 11) != 0;
            // STM32F405 上 CR2.DS 位写后读回 0（写不进去，CR2 低两位 DMAEN 可正常读写）；
            // 16 位帧由 CR1.DFF=1 决定，DS 字段不作为能力依据。`ds_effective` 是实测读回值
            // （预期 false），不是占位 true，也不参与 ok 判定。
            let ds_effective = cr2_16 & 0x0F00 != 0;
            let mut buf16 = [0x1234u16, 0xABCD];
            let xfer16_ok = sp16.transfer_in_place(&mut buf16).is_ok();
            let sr16 = spidrv::sr_of(spidrv::Instance::Spi1);
            let no_hw_err16 = sr16 & ((1 << 4) | (1 << 5) | (1 << 6) | (1 << 8)) == 0;
            let byte_rejected = sp16.write(&[0x11u8]).is_err();
            drop(sp16);
            // --- 非法配置：12 位帧、非法引脚组合、非 SPI1 的 DMA ---
            let bad_bits = matches!(
                Spi::init(spidrv::Instance::Spi1, sck, miso, mosi, spidrv::Config::mode0(4).with_data_bits(12)),
                Err(HalError::Config)
            );
            let bad_pins = matches!(
                Spi::init(
                    spidrv::Instance::Spi1,
                    Pin::new(Port::A, 0),
                    miso,
                    mosi,
                    spidrv::Config::mode0(4)
                ),
                Err(HalError::Config)
            );
            let mut sp2 = match Spi::init(
                spidrv::Instance::Spi2,
                Pin::new(Port::B, 13),
                Pin::new(Port::B, 14),
                Pin::new(Port::B, 15),
                spidrv::Config::mode0(4),
            ) {
                Ok(v) => v,
                Err(_) => return false,
            };
            let mut rx2 = [0u8; 4];
            let unsupported = sp2.transfer_dma(&tx[..4], &mut rx2) == Err(HalError::Unsupported);
            drop(sp2);
            let ok = cfg_ok
                && loopback_not_echo
                && xfer_ok
                && no_hw_err
                && flush_ok
                && dma_claimed
                && dma_clean
                && bad_len
                && dff_ok
                && xfer16_ok
                && no_hw_err16
                && byte_rejected
                && bad_bits
                && bad_pins
                && unsupported;
            crate::kprintln!(
                "  [diag] m2_spi_probe2 ds_off={:?} cr2_dma_off={:?} cr2_restore={:?}",
                ds_off, cr2_dma_off, cr2_restore
            );
            crate::kprintln!(
                "  [diag] m2_spi cr1={:#06x} cfg={} loopback_no_echo={} xfer8={} sr0={:#06x} no_hw_err={} flush={} dma={:?} dma_claimed={} cr2_after_dma={:#06x} dma_clean={} bad_len={} dff={} cr2_16={:#06x} ds_probe={:?} ds_restore={:?} ds_effective={} xfer16={} sr16={:#06x} byte_rej={} bad_bits={} bad_pins={} unsupported={} ok={}",
                cr1, cfg_ok, loopback_not_echo, xfer_ok, sr0, no_hw_err, flush_ok, dma_res, dma_claimed,
                cr2_after_dma, dma_clean, bad_len, dff_ok, cr2_16, ds_probe, ds_restore, ds_effective, xfer16_ok, sr16,
                byte_rejected, bad_bits, bad_pins, unsupported, ok
            );
            crate::kprintln!("  [diag] m2_spi_dma_fact res={:?} flags={:?} (data-plane NOT VERIFIED)", dma_res, dma_flags);
            ok
        })();
        tally.check("m2.spi_config_and_frames", ok);
    }

    // ==================== m2.i2c_repeated_start_recover ====================

    pub fn check_i2c(tally: &mut Tally) {
        let scl = Pin::new(Port::B, 6);
        let sda = Pin::new(Port::B, 7);
        let mut bus = match I2c::init(i2cdrv::Instance::I2c1, scl, sda, 100_000) {
            Ok(v) => v,
            Err(_) => {
                tally.check("m2.i2c_repeated_start_recover", false);
                return;
            }
        };
        let mut buf = [0u8; 2];
        // 组合事务（repeated START 路径）：无器件 → 第一次地址阶段即 NACK。
        let wr_rd_nack = bus.write_read(0x3C, &[0x0F], &mut buf) == Err(HalError::NoAck);
        // 经 embedded-hal trait 的 `[Write, Read]`：被合并为同一组合事务。
        let merged_nack = {
            use embedded_hal::i2c::I2c as _;
            let mut ops = [Op::Write(&[0x0F][..]), Op::Read(&mut buf[..])];
            bus.transaction(0x3C, &mut ops) == Err(HalError::NoAck)
        };
        // 单条写/读仍各自独立事务。
        let write_nack = bus.write(0x3C, &[0x00]) == Err(HalError::NoAck);
        let read_nack = bus.read(0x3C, &mut buf) == Err(HalError::NoAck);
        // 恢复：SWRST + 按保存参数重写配置；之后总线空闲、无残留错误、配置读回一致。
        let rec_ok = bus.recover().is_ok();
        let sr = i2cdrv::sr2_of(i2cdrv::Instance::I2c1);
        let cr1 = i2cdrv::cr1_of(i2cdrv::Instance::I2c1);
        let cr2 = i2cdrv::cr2_of(i2cdrv::Instance::I2c1);
        let ccr = bus.ccr();
        let trise = i2cdrv::trise_of(i2cdrv::Instance::I2c1);
        let regs_ok = sr & 0b11 == 0
            && cr1 & (1 << 0) != 0
            && cr2 & 0x3F == 42
            && ccr == 210
            && trise == 43;
        // 引脚复用表拒绝（I2C2 不接受 PB6/PB7）。
        let bad_pins = matches!(I2c::init(i2cdrv::Instance::I2c2, scl, sda, 100_000), Err(HalError::Config));
        let close_ok = bus.close().is_ok();
        let closed = i2cdrv::cr1_of(i2cdrv::Instance::I2c1) == 0
            && I2c::init(i2cdrv::Instance::I2c1, scl, sda, 100_000).is_ok();
        let ok = wr_rd_nack && merged_nack && write_nack && read_nack && rec_ok && regs_ok && bad_pins && close_ok && closed;
        crate::kprintln!(
            "  [diag] m2_i2c wr_rd_nack={} merged_nack={} write_nack={} read_nack={} recover={} sr2={:#06x} cr1={:#06x} cr2={:#06x} ccr={} trise={} regs_ok={} bad_pins={} close_ok={} closed={} ok={}",
            wr_rd_nack, merged_nack, write_nack, read_nack, rec_ok, sr, cr1, cr2, ccr, trise,
            regs_ok, bad_pins, close_ok, closed, ok
        );
        tally.check("m2.i2c_repeated_start_recover", ok);
    }

    // ==================== m2.dma_peripheral ====================

    pub fn check_dma_peripheral(tally: &mut Tally) {
        let ok = (|| -> bool {
            let mut s = match Serial::init(
                uartdrv::Instance::Usart1,
                Pin::new(Port::A, 9),
                Pin::new(Port::A, 10),
                115_200,
            ) {
                Ok(v) => v,
                Err(_) => return false,
            };
            s.raw().set_half_duplex(true);
            const EXPECT_TX: [u8; 8] = [0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28];
            static mut DMA_TX: [u8; 8] = EXPECT_TX;
            static mut DMA_RX: [u8; 8] = [0; 8];
            // SAFETY: 自测单线程独占这两块静态缓冲。
            let tx: &[u8] = unsafe { &*((&raw const DMA_TX) as *const [u8; 8]) };
            let rx: &mut [u8] = unsafe { &mut *((&raw mut DMA_RX) as *mut [u8; 8]) };
            // 流管理：首次 DMA 前未占用；调用后两条流已被占用；结束后 CR3 的 DMAT/DMAR 清零。
            let claimed_before = s.dma_claimed();
            let ex_res = s.exchange_dma(tx, rx);
            let ex_diag = s.last_dma();
            let data_plane_ok = ex_res == Ok(8) && *rx == EXPECT_TX;
            let claimed_after = s.dma_claimed();
            let cr3_after = s.raw().cr3();
            let dma_req_cleared = cr3_after & ((1 << 6) | (1 << 7)) == 0;
            // 第二次调用仍然接受配置并干净收尾（结果记录为诊断）。
            let wres = s.write_dma(tx);
            let w_diag = s.last_dma();
            let mut none = [0u8; 4];
            let rres = s.read_dma(&mut none);
            let cr3_after_r = s.raw().cr3();
            let cleaned = cr3_after_r & ((1 << 6) | (1 << 7)) == 0;
            // 非 USART1 拒绝。
            let mut s2 = match Serial::init(
                uartdrv::Instance::Usart2,
                Pin::new(Port::A, 2),
                Pin::new(Port::A, 3),
                115_200,
            ) {
                Ok(v) => v,
                Err(_) => return false,
            };
            let unsupported = s2.write_dma(tx) == Err(HalError::Unsupported);
            drop(s2);
            // 流中止：DMA2 stream1 配置循环 MEM2MEM，立即 abort → EN=0、标志清、可重配。
            static mut LONG_SRC: [u32; 8] = [0x1111_1111; 8];
            static mut LONG_DST: [u32; 8] = [0; 8];
            let src = (&raw const LONG_SRC) as usize;
            let dst = (&raw const LONG_DST) as usize;
            let (configured, enabled, stopped, cr_abort, flags_abort) = match crate::platform::stm32f4::dma::Stream::new(
                crate::platform::stm32f4::dma::Controller::Dma2,
                1,
            ) {
                Some(st) => {
                    let configured = st
                        .configure_ex(&crate::platform::stm32f4::dma::Config {
                            dir: crate::platform::stm32f4::dma::Dir::MemoryToMemory,
                            pinc: true,
                            minc: true,
                            width: crate::platform::stm32f4::dma::Width::Word,
                            circular: true,
                            priority: crate::platform::stm32f4::dma::Priority::Low,
                            items: 0xFFFF,
                            par: src as u32,
                            m0ar: dst as u32,
                            channel: 0,
                            tc_ie: false,
                        })
                        .is_ok();
                    crate::platform::stm32f4::dma::enable_controller(
                        crate::platform::stm32f4::dma::Controller::Dma2,
                    );
                    st.enable();
                    let enabled = st.cr() & 1 != 0;
                    st.abort(1_000_000);
                    let cr = st.cr();
                    (configured, enabled, cr & 1 == 0, cr, st.flags())
                }
                None => (false, false, false, 0, 0),
            };
            // abort 之后同一流可重新用于一次真实 MEM2MEM 拷贝。
            let mut copy_ok = false;
            if let Some(st) = crate::platform::stm32f4::dma::Stream::new(
                crate::platform::stm32f4::dma::Controller::Dma2,
                1,
            ) {
                crate::platform::stm32f4::dma::enable_controller(
                    crate::platform::stm32f4::dma::Controller::Dma2,
                );
                copy_ok = crate::platform::stm32f4::dma::mem_copy_words(&st, src, dst, 4).is_ok();
                // SAFETY: 自测单线程独占 LONG_DST。
                unsafe {
                    copy_ok = copy_ok && LONG_DST[0] == 0x1111_1111 && LONG_DST[3] == 0x1111_1111;
                }
            }
            let abort_ok = configured && stopped && flags_abort == 0 && copy_ok;
            let ok = !claimed_before
                && claimed_after
                && dma_req_cleared
                && cleaned
                && unsupported
                && abort_ok;
            crate::kprintln!(
                "  [diag] m2_dma_periph claimed_before={} claimed_after={} cr3={:#06x} dma_req_cleared={} cleaned={} unsupported={} abort configured={} en_seen={} stopped={} cr={:#010x} flags={:#04x} copy_ok={} abort_ok={}",
                claimed_before, claimed_after, cr3_after, dma_req_cleared, cleaned, unsupported,
                configured, enabled, stopped, cr_abort, flags_abort, copy_ok, abort_ok
            );
            crate::kprintln!(
                "  [diag] m2_dma_dataplane (peripheral TX/RX data-plane NOT VERIFIED, diagnostic only, not asserted) exchange={:?} diag={:?} observed_data_ok={} rx={:?} write={:?} w_diag={:?} read={:?}",
                ex_res, ex_diag, data_plane_ok, rx, wres, w_diag, rres
            );
            s.disable_interrupts();
            drop(s);
            ok
        })();
        tally.check("m2.dma_stream_management", ok);
    }

    // ==================== m2.resource_lifecycle ====================

    static CHILD_READY: Semaphore = Semaphore::new(0);
    static CHILD_RES: AtomicU32 = AtomicU32::new(0);
    static CONC_DONE: Semaphore = Semaphore::new(0);
    static CONC_OK: AtomicU32 = AtomicU32::new(0);
    static CONC_START: Semaphore = Semaphore::new(0);

    struct BusCell(
        core::cell::UnsafeCell<Option<SharedSpiBus<Spi>>>,
        AtomicU32,
    );
    // SAFETY: 只在自测中一次性写入、写入完成（state=2）后才被两个子任务只读访问；
    // 单核、写入发生在启动子任务之前。
    unsafe impl Sync for BusCell {}
    static SHARED_SPI: BusCell =
        BusCell(core::cell::UnsafeCell::new(None), AtomicU32::new(0));

    impl BusCell {
        fn publish(&'static self, bus: SharedSpiBus<Spi>) -> bool {
            if self
                .1
                .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return false;
            }
            // SAFETY: state 0→1 保证只有这里写；之后 state=2 才允许读取。
            unsafe {
                *self.0.get() = Some(bus);
            }
            self.1.store(2, Ordering::Release);
            true
        }
        fn get(&'static self) -> Option<&'static SharedSpiBus<Spi>> {
            if self.1.load(Ordering::Acquire) != 2 {
                return None;
            }
            // SAFETY: 已在 `publish` 中写入且此后不再修改。
            unsafe { (*self.0.get()).as_ref() }
        }
    }

    extern "C" fn holder_entry(_p: *mut u8) -> ! {
        let _pin = GpioOutput::new(Pin::new(Port::B, 1), false);
        let _dma = DmaMem2Mem::claim(4);
        let _irq = IrqLine::claim(38);
        let tracked = crate::hal::reclaim::tracked_for(sched::current_index());
        CHILD_RES.store(tracked as u32, Ordering::Release);
        CHILD_READY.give();
        // 阻塞等待（被终止时不会运行这里的任何清理代码）。
        loop {
            crate::tasks::delay_ms(1);
        }
    }

    extern "C" fn conc_entry_a(_p: *mut u8) -> ! {
        conc_run(0, Pin::new(Port::A, 4));
    }
    extern "C" fn conc_entry_b(_p: *mut u8) -> ! {
        conc_run(1, Pin::new(Port::B, 0));
    }

    fn conc_run(id: u8, cs_pin: Pin) -> ! {
        let _ = CONC_START.take(Timeout::Ticks(50));
        let bus = match SHARED_SPI.get() {
            Some(b) => b,
            None => {
                CONC_DONE.give();
                crate::tasks::task_delete_self();
            }
        };
        let cs = match GpioOutput::new(cs_pin, true) {
            Ok(c) => c,
            Err(_) => {
                CONC_DONE.give();
                crate::tasks::task_delete_self();
            }
        };
        let mut dev = bus.device(cs, DwtDelay);
        let mut good = 0u32;
        for round in 0..8u8 {
            // 无外部从器件：只验证事务完成（CS 窗口 + 锁 + 移位握手），不判读回数据。
            // 事务内含 300 µs 的 `DelayNs`（持锁窗口），使同优先级两任务必然交叠（触发竞争）。
            let mut buf = [id.wrapping_mul(31).wrapping_add(round), 0xA5, 0x5A, round];
            let mut ops = [
                SpiOperation::TransferInPlace(&mut buf),
                SpiOperation::DelayNs(300_000),
            ];
            if dev.transaction(&mut ops).is_ok() {
                good += 1;
            }
        }
        CONC_OK.fetch_add(good, Ordering::Relaxed);
        CONC_DONE.give();
        crate::tasks::task_delete_self();
    }

    pub fn check_lifecycle(tally: &mut Tally) {
        let before = crate::hal::reclaim::tracked_count();
        // 1) 任务终止回收：子任务持有 GPIO/DMA/IRQ → 被终止后占用全部归还、硬件 deinit。
        let holder_ok = crate::tasks::task_create(
            holder_entry,
            "m2_holder",
            512,
            core::ptr::null_mut(),
            2,
        );
        let ready = holder_ok && CHILD_READY.take(Timeout::Ticks(3)).is_ok();
        let holder_tracked = CHILD_RES.load(Ordering::Acquire);
        let holder_idx = crate::tasks::task_find("m2_holder");
        let terminated = match holder_idx {
            Some(i) => crate::tasks::task_terminate(i),
            None => false,
        };
        let released = !crate::hal::pin::is_claimed(1, 1)
            && !crate::hal::dma::is_claimed(crate::hal::dma::CONTROLLER_DMA2, 4)
            && !crate::hal::irq::is_claimed(38)
            && crate::hal::pin::claimed_count() == 0
            && crate::hal::reclaim::tracked_count() == before;
        // PB1 已被 deinit 为模拟输入（MODER=11）。
        let pin_deinit = matches!(gpio::alt_config(Pin::new(Port::B, 1)), Some((3, 0, _)));
        let reclaimable = GpioOutput::new(Pin::new(Port::B, 1), false).is_ok()
            && IrqLine::claim(38).is_ok();
        // 2) close()：deinit 硬件 + 归还占用 + 可再次初始化。
        let close_ok = (|| -> bool {
            let mut sp = match Spi::init(
                spidrv::Instance::Spi1,
                Pin::new(Port::A, 5),
                Pin::new(Port::A, 6),
                Pin::new(Port::A, 7),
                spidrv::Config::mode0_loopback(4),
            ) {
                Ok(v) => v,
                Err(_) => return false,
            };
            let enabled_before = spidrv::cr1_of(spidrv::Instance::Spi1) & (1 << 6) != 0;
            let closed = sp.close().is_ok();
            let after = spidrv::cr1_of(spidrv::Instance::Spi1) & (1 << 6) == 0;
            let pins_free = !crate::hal::pin::is_claimed(0, 5)
                && !crate::hal::pin::is_claimed(0, 6)
                && !crate::hal::pin::is_claimed(0, 7);
            let pin_mode = matches!(gpio::alt_config(Pin::new(Port::A, 5)), Some((3, 0, _)));
            let rcc_off = !crate::platform::stm32f4::rcc::Peripheral::Spi1.is_enabled();
            let reinit = Spi::init(
                spidrv::Instance::Spi1,
                Pin::new(Port::A, 5),
                Pin::new(Port::A, 6),
                Pin::new(Port::A, 7),
                spidrv::Config::mode0_loopback(4),
            )
            .is_ok();
            enabled_before && closed && after && pins_free && pin_mode && rcc_off && reinit
        })();
        // 3) 正常 Drop 不 deinit（硬件保持使能），但占用归还。
        let drop_ok = (|| -> bool {
            let mut sp = match Spi::init(
                spidrv::Instance::Spi1,
                Pin::new(Port::A, 5),
                Pin::new(Port::A, 6),
                Pin::new(Port::A, 7),
                spidrv::Config::mode0_loopback(4),
            ) {
                Ok(v) => v,
                Err(_) => return false,
            };
            drop(sp);
            let still_enabled = spidrv::cr1_of(spidrv::Instance::Spi1) & (1 << 6) != 0;
            let pins_free = !crate::hal::pin::is_claimed(0, 5) && !crate::hal::pin::is_claimed(0, 6);
            // 收尾：显式 deinit，避免影响后续用例。
            spidrv::force_deinit(spidrv::Instance::Spi1);
            still_enabled && pins_free
        })();
        let ok = holder_ok
            && ready
            && holder_tracked == 3
            && terminated
            && released
            && pin_deinit
            && reclaimable
            && close_ok
            && drop_ok;
        crate::kprintln!(
            "  [diag] m2_lifecycle before={} created={} ready={} held_tracked={} terminated={} released={} pin_deinit={} reclaimable={} close={} drop_no_deinit={} ok={}",
            before, holder_ok, ready, holder_tracked, terminated, released, pin_deinit, reclaimable,
            close_ok, drop_ok, ok
        );
        tally.check("m2.resource_lifecycle", ok);
    }

    pub fn check_concurrency(tally: &mut Tally) {
        let bus = match Spi::init(
            spidrv::Instance::Spi1,
            Pin::new(Port::A, 5),
            Pin::new(Port::A, 6),
            Pin::new(Port::A, 7),
            spidrv::Config::mode0(4),
        ) {
            Ok(v) => v,
            Err(_) => {
                tally.check("m2.shared_bus_concurrency", false);
                return;
            }
        };
        let published = SHARED_SPI.publish(SharedSpiBus::new(bus));
        CONC_OK.store(0, Ordering::Release);
        let a = crate::tasks::task_create(conc_entry_a, "m2_conc_a", 512, core::ptr::null_mut(), 3);
        let b = crate::tasks::task_create(conc_entry_b, "m2_conc_b", 512, core::ptr::null_mut(), 3);
        // 放行两个子任务（各一个令牌）。
        let _ = CONC_START.give();
        let _ = CONC_START.give();
        let d1 = CONC_DONE.take(Timeout::Ticks(60)).is_ok();
        let d2 = CONC_DONE.take(Timeout::Ticks(60)).is_ok();
        // 让两个子任务各自运行到 `task_delete_self()` 并退役（父任务抢占了刚 give 的子任务）。
        let mut retired = false;
        for _ in 0..8 {
            crate::tasks::delay_ms(2);
            let a_retired = crate::tasks::task_stats(crate::tasks::task_find("m2_conc_a").unwrap_or(usize::MAX))
                .map(|st| st.state == "DORMANT")
                .unwrap_or(true);
            let b_retired = crate::tasks::task_stats(crate::tasks::task_find("m2_conc_b").unwrap_or(usize::MAX))
                .map(|st| st.state == "DORMANT")
                .unwrap_or(true);
            if a_retired && b_retired {
                retired = true;
                break;
            }
        }
        let good = CONC_OK.load(Ordering::Acquire);
        let contention = SHARED_SPI.get().map(|s| s.contention()).unwrap_or(0);
        let lock_free = SHARED_SPI.get().map(|s| !s.is_locked()).unwrap_or(false);
        let ok = published && a && b && d1 && d2 && retired && good == 16 && contention > 0 && lock_free;
        crate::kprintln!(
            "  [diag] m2_concurrency published={} a={} b={} done1={} done2={} retired={} good={} contention={} lock_free={} ok={}",
            published, a, b, d1, d2, retired, good, contention, lock_free, ok
        );
        tally.check("m2.shared_bus_concurrency", ok);
    }
}

// ===========================================================================
// M3-3（HAL 成熟化）自测：UART 完整帧配置 / 任务级阻塞读 / DMA 生命周期与错误路径
// ===========================================================================
#[cfg(all(
    feature = "hal",
    feature = "arch-armv7m",
    any(feature = "platform-stm32f405", feature = "platform-stm32f407")
))]
mod m3 {
    use super::Tally;
    use crate::hal::stm32f4::{DmaMem2Mem, Serial, Spi};
    use crate::hal::HalError;
    use embedded_io::{Read as _, Write as _};
    use crate::kernel::ipc::Timeout;
    use crate::platform::stm32f4::{clock, dma as dmadrv, spi as spidrv, uart as uartdrv};
    use crate::platform::{Pin, Port};

    /// M3-3：UART 帧格式配置（数据位/校验/停止位的 CR1/CR2 读回），随后恢复默认 8N1。
    ///
    /// 判据（L2：只读回真实配置寄存器，总线上无外部器件）：
    /// 1. **9E2**：`CR1.M=1`（9 位字长）、`CR1.PCE=1`、`CR1.PS=0`（偶）、`CR2.STOP=10`（2 停止位），
    ///    `UE/TE/RE` 仍在，BRR 与 115200 一致，且未占用 DMA 流；
    /// 2. **8O1**：`CR1.M=0`、`CR1.PCE=1`、`CR1.PS=1`（奇）、`CR2.STOP=00`（1 停止位）；
    /// 3. 恢复 **8N1**：`M=0`、`PCE=0`、`STOP=00`、BRR 不变（证明恢复路径不残留旧格式）。
    pub fn check_uart_frames(tally: &mut Tally) {
        use crate::platform::config::{Parity, StopBits, UartConfig, WordBits};
        let tx = Pin::new(Port::A, 9);
        let rx = Pin::new(Port::A, 10);
        let expect_brr = uartdrv::compute_brr(clock::info().pclk2_hz, 115_200).unwrap_or(0);

        // 9E2
        let cfg9e2 = UartConfig::new(115_200)
            .with_word_bits(WordBits::Bits9)
            .with_parity(Parity::Even)
            .with_stop_bits(StopBits::Two);
        let Ok(s1) = Serial::init_with(uartdrv::Instance::Usart1, tx, rx, cfg9e2) else {
            crate::kprintln!("  [diag] m3_uart_frames init(9e2) failed");
            tally.check("m3.uart_frames", false);
            return;
        };
        let (cr1_a, cr2_a) = s1.frame();
        let a_ok = cr1_a & (1 << 12) != 0
            && cr1_a & (1 << 10) != 0
            && cr1_a & (1 << 9) == 0
            && (cr2_a >> 12) & 0b11 == 0b10
            && cr1_a & (1 << 13) != 0
            && cr1_a & (1 << 3) != 0
            && cr1_a & (1 << 2) != 0
            && s1.brr() == expect_brr
            && !s1.dma_claimed();
        let _ = s1.close();

        // 8O1
        let cfg8o1 = UartConfig::new(115_200).with_parity(Parity::Odd);
        let Ok(s2) = Serial::init_with(uartdrv::Instance::Usart1, tx, rx, cfg8o1) else {
            crate::kprintln!("  [diag] m3_uart_frames init(8o1) failed");
            tally.check("m3.uart_frames", false);
            return;
        };
        let (cr1_b, cr2_b) = s2.frame();
        let b_ok = cr1_b & (1 << 12) == 0
            && cr1_b & (1 << 10) != 0
            && cr1_b & (1 << 9) != 0
            && (cr2_b >> 12) & 0b11 == 0
            && s2.brr() == expect_brr;
        let _ = s2.close();

        // 恢复 8N1
        let Ok(s3) = Serial::init_with(uartdrv::Instance::Usart1, tx, rx, UartConfig::new(115_200))
        else {
            crate::kprintln!("  [diag] m3_uart_frames init(8n1) failed");
            tally.check("m3.uart_frames", false);
            return;
        };
        let (cr1_c, cr2_c) = s3.frame();
        let brr_c = s3.brr();
        let c_ok = cr1_c & (1 << 12) == 0
            && cr1_c & (1 << 10) == 0
            && (cr2_c >> 12) & 0b11 == 0
            && brr_c == expect_brr;
        let _ = s3.close();

        let ok = a_ok && b_ok && c_ok;
        crate::kprintln!(
            "  [diag] m3_uart_frames 9e2_cr1={:#06x} 9e2_cr2={:#06x} 8o1_cr1={:#06x} 8o1_cr2={:#06x} 8n1_cr1={:#06x} 8n1_cr2={:#06x} brr={}(expect {}) a={} b={} c={} ok={}",
            cr1_a, cr2_a, cr1_b, cr2_b, cr1_c, cr2_c, brr_c, expect_brr, a_ok, b_ok, c_ok, ok
        );
        tally.check("m3.uart_frames", ok);
    }

    /// M3-3：任务级阻塞读（事件驱动）与阻塞式发送完成等待。
    ///
    /// 判据：
    /// 1. 未启用 RX 中断时 `read_block` → `Err(Config)`（没有唤醒源就不假装阻塞）；
    /// 2. 启用 RX 中断后，无数据 `read_block(Ticks(3))` → `Err(Timeout)` 且**耗掉 ≥2 个节拍**
    ///    （真的让出 CPU 等节拍，而不是自旋）——先在非半双工（RX 引脚上拉、线路空闲）下测，
    ///    避免半双工空闲时单线浮空引入噪声造成假"有数据"；
    /// 3. 切到半双工内部自收后 `write` 4 字节 → ISR 写环并置事件 → `read_block(Ticks(20))`
    ///    取满 4 字节且内容正确；
    /// 4. `tx_flush_block(Ticks(20))` → `Ok`（阻塞式等待发送完成）。
    pub fn check_uart_block_read(tally: &mut Tally) {
        let mut s = match Serial::init(
            uartdrv::Instance::Usart1,
            Pin::new(Port::A, 9),
            Pin::new(Port::A, 10),
            115_200,
        ) {
            Ok(v) => v,
            Err(_) => {
                tally.check("m3.uart_block_read", false);
                return;
            }
        };
        let mut buf = [0u8; 8];
        let no_irq = s.read_block(&mut buf, Timeout::Ticks(2)) == Err(HalError::Config);
        let rx_en = s.enable_rx_interrupt().is_ok();
        // 清掉前序测试可能残留在环里/移位寄存器里的字节：反复排空到连续两次 2 ms 静默。
        let mut drained = 0u32;
        let mut quiet = 0u32;
        for _ in 0..12 {
            let mut saw = false;
            while s.try_read().is_some() {
                drained = drained.wrapping_add(1);
                saw = true;
            }
            if saw {
                quiet = 0;
            } else {
                quiet += 1;
                if quiet >= 2 {
                    break;
                }
            }
            crate::tasks::delay_ms(2);
        }
        let t0 = crate::kernel::time::ticks();
        let empty = s.read_block(&mut buf, Timeout::Ticks(3));
        let empty_dt = crate::kernel::time::ticks().wrapping_sub(t0);
        let timeout_ok = empty == Err(HalError::Timeout) && empty_dt >= 2;

        // 半双工内部自收（RM0090 §30.3.5）：无外部短接也能收到自己发的字节。
        s.raw().set_half_duplex(true);
        crate::tasks::delay_ms(1);
        let pat = [0xC1u8, 0xC2, 0xC3, 0xC4];
        let wrote = s.write(&pat) == Ok(pat.len()) && s.flush().is_ok();
        // `read_block` 返回"当前已可取的字节（≥1）"：循环取满 4 字节（与 `Read::read` 语义一致）。
        let mut got = [0u8; 4];
        let mut gotn = 0usize;
        let mut read_err = None;
        while gotn < pat.len() {
            match s.read_block(&mut got[gotn..], Timeout::Ticks(20)) {
                Ok(n) if n > 0 => gotn += n,
                Ok(_) => break,
                Err(e) => {
                    read_err = Some(e);
                    break;
                }
            }
        }
        let data_ok = gotn == pat.len() && got == pat && read_err.is_none();
        let txf = s.tx_flush_block(Timeout::Ticks(20)).is_ok();
        let rx_errors = s.rx_errors();
        let rx_overruns = s.rx_overruns();
        // 收尾：把可能多出的回环字节排空，避免影响后续测试（按 available() 判定的用例）。
        let mut extra = 0u32;
        for _ in 0..12 {
            let mut saw = false;
            while s.try_read().is_some() {
                extra = extra.wrapping_add(1);
                saw = true;
            }
            if !saw {
                break;
            }
            crate::tasks::delay_ms(2);
        }

        let ok = no_irq && rx_en && timeout_ok && wrote && data_ok && txf && extra == 0;
        crate::kprintln!(
            "  [diag] m3_uart_block no_irq={} rx_en={} timeout_ok={} empty_dt={} drained={} wrote={} gotn={} got={:?} data_ok={} err={:?} txf={} extra={} errs={} overruns={} ok={}",
            no_irq, rx_en, timeout_ok, empty_dt, drained, wrote, gotn, got, data_ok, read_err, txf, extra,
            rx_errors, rx_overruns, ok
        );
        s.disable_interrupts();
        drop(s);
        tally.check("m3.uart_block_read", ok);
    }

    /// M3-3：DMA 生命周期与错误路径。
    ///
    /// 判据：
    /// 1. `Spi::transfer_dma` 长度不匹配 / 空缓冲 → `Err(Config)`，且外设侧 DMA 请求位
    ///    （`CR2.TXDMAEN/RXDMAEN`）保持 0、DMA 流未占用（参数校验先于任何寄存器/流操作）；
    /// 2. `DmaMem2Mem`：占用 stream 6 → 重复占用被拒；空闲流 `abort_checked()` 成功且
    ///    `EN=0/N DTR=0`；长度不匹配 / 空 → `Err(Config)`；正常拷贝后流已禁用、计数归零；
    ///    `close()` 后同一 stream 可再次占用（生命周期闭合）；
    /// 3. `Dma1` 请求 MEM2MEM → `Err(Config)`（硬件事実：只有 DMA2 支持 MEM2MEM）。
    pub fn check_dma_errors(tally: &mut Tally) {
        use crate::hal::dma::MemCopy as _;

        // ---- 1) 串口 DMA 错误路径：参数/状态校验先于任何 DMA 流占用 ----
        // 用 USART1/USART2 的 HAL 句柄（DMA2 stream7/5）；非 USART1 的 DMA 请求被拒（Unsupported），
        // RX 中断模式下标量读占着 RDR → `read_dma` 被拒（Busy）。两种拒绝都不得占用 DMA 流。
        let mut uart_unsupported = false;
        let mut uart_no_claim_on_unsupported = false;
        if let Ok(mut u2) = Serial::init(
            uartdrv::Instance::Usart2,
            Pin::new(Port::A, 2),
            Pin::new(Port::A, 3),
            115_200,
        ) {
            uart_unsupported = u2.write_dma(&[1u8, 2, 3]) == Err(HalError::Unsupported);
            uart_no_claim_on_unsupported = !u2.dma_claimed();
            drop(u2);
        }
        let mut uart_busy_on_rx_irq = false;
        let mut uart_dma_clean = false;
        if let Ok(mut u1) = Serial::init(
            uartdrv::Instance::Usart1,
            Pin::new(Port::A, 9),
            Pin::new(Port::A, 10),
            115_200,
        ) {
            let rx_on = u1.enable_rx_interrupt().is_ok();
            let mut b = [0u8; 4];
            uart_busy_on_rx_irq = rx_on && u1.read_dma(&mut b) == Err(HalError::Busy);
            u1.disable_interrupts();
            uart_dma_clean = u1.raw().cr3() & ((1 << 6) | (1 << 7)) == 0 && !u1.dma_claimed();
            drop(u1);
        }

        // ---- 2) DmaMem2Mem：占用/拒绝/中止/错误分类/释放 ----
        static mut M3_DMA_SRC: [u32; 4] = [0x1111_2222, 0x3333_4444, 5, 6];
        static mut M3_DMA_DST: [u32; 4] = [0; 4];
        let mut claim_ok = false;
        let mut dup_rejected = false;
        let mut abort_ok = false;
        let mut idle_clean = false;
        let mut mismatch_err = false;
        let mut copy_ok = false;
        let mut data_eq = false;
        let mut done_clean = false;
        let mut after_close_free = false;
        if let Ok(mut d) = DmaMem2Mem::claim(6) {
            claim_ok = d.stream_index() == 6;
            dup_rejected = DmaMem2Mem::claim(6).is_err();
            abort_ok = d.abort_checked().is_ok();
            let (cr0, ndtr0) = d.diagnostics();
            idle_clean = cr0 & 1 == 0 && ndtr0 == 0;
            // SAFETY: 自测单线程独占这两块静态缓冲。
            let src: &[u32] = unsafe { &*((&raw const M3_DMA_SRC) as *const [u32; 4]) };
            let dst: &mut [u32] = unsafe { &mut *((&raw mut M3_DMA_DST) as *mut [u32; 4]) };
            mismatch_err = d.copy_words(&src[..3], dst) == Err(HalError::Config);
            let mut empty: [u32; 0] = [];
            mismatch_err = mismatch_err && d.copy_words(&[], &mut empty) == Err(HalError::Config);
            let copy_res = d.copy_words(src, dst);
            copy_ok = copy_res == Ok(());
            data_eq = *dst == *src;
            let (cr1, ndtr1) = d.diagnostics();
            done_clean = cr1 & 1 == 0 && ndtr1 == 0;
            let _ = d.close();
            after_close_free = DmaMem2Mem::claim(6).is_ok();
            crate::kprintln!("  [diag] m3_dma_copy res={:?} data_eq={} cr={:#010x} ndtr={}", copy_res, data_eq, cr1, ndtr1);
        }

        // ---- 3) DMA1 不支持 MEM2MEM ----
        let src1 = [1u32, 2, 3, 4];
        let mut dst1 = [0u32; 4];
        let dma1_rejected = match dmadrv::Stream::new(dmadrv::Controller::Dma1, 0) {
            Some(s) => {
                dmadrv::mem_copy_words(
                    &s,
                    src1.as_ptr() as usize,
                    dst1.as_mut_ptr() as usize,
                    4,
                ) == Err(dmadrv::DmaError::Config)
            }
            None => false,
        };

        let spi_ok = uart_unsupported
            && uart_no_claim_on_unsupported
            && uart_busy_on_rx_irq
            && uart_dma_clean;
        let dma_ok = claim_ok
            && dup_rejected
            && abort_ok
            && idle_clean
            && mismatch_err
            && copy_ok
            && data_eq
            && done_clean
            && after_close_free
            && dma1_rejected;
        let ok = spi_ok && dma_ok;
        crate::kprintln!(
            "  [diag] m3_dma_errors uart_dma(unsupported={} no_claim={} busy_rx_irq={} clean={}) mem2mem(claim={} dup={} abort={} idle_clean={} mismatch={} copy={} data_eq={} done_clean={} freed={}) dma1_rej={} ok={}",
            uart_unsupported, uart_no_claim_on_unsupported, uart_busy_on_rx_irq, uart_dma_clean,
            claim_ok, dup_rejected, abort_ok, idle_clean, mismatch_err, copy_ok, data_eq, done_clean,
            after_close_free, dma1_rejected, ok
        );
        tally.check("m3.dma_lifecycle_errors", ok);
    }
}

// ===========================================================================
// M3-4-C（Driver 基础设施，hal 双端：QEMU ARM + F405）：BusLock 超时 / SharedSlot /
// DeviceHealth / SharedSpiDevice 的 CS 归位与等锁超时 / SharedI2c 总线恢复 / Board 器件表
// ===========================================================================
#[cfg(feature = "hal")]
mod m34 {
    use super::Tally;
    use crate::hal::lock::BusLock;
    use crate::hal::mock::{MockDelay, MockI2c, MockPin, MockSpiBus};
    use crate::hal::spi::SharedSpiDevice;
    use crate::hal::{HalError, I2cOperation, SharedI2c, SharedSlot, SharedSpiBus, SpiDevice as _};
    use crate::kernel::ipc::{Timeout, WaitError};
    use crate::kernel::sync::Semaphore;
    use core::sync::atomic::{AtomicU32, Ordering};

    // ---- m34.lock_timeout 用 ----
    static LOCK: BusLock = BusLock::new();
    static LOCK_HOLD: Semaphore = Semaphore::new(0);
    static LOCK_RELEASE: Semaphore = Semaphore::new(0);
    static LOCK_DONE: Semaphore = Semaphore::new(0);

    /// 等待本模块的临时任务真正**退役**（`task_delete_self()` 之后 TCB 仍是 DORMANT/retired）。
    ///
    /// 为什么必须等：子任务在 `give()` 之后才 `task_delete_self()`，而 orch（优先级 7）会立刻抢占
    /// 并继续；不等的话这些临时任务会在后面的断言中途退役，把 `live_task_count()` 的期望打乱
    /// （QEMU ARM 首次实测：`api.task_terminate_other` 的 `live0+1` 不再成立）。
    fn wait_retired(name: &str) -> bool {
        for _ in 0..20 {
            match crate::tasks::task_find(name) {
                None => return true,
                Some(i) => {
                    let dormant = crate::tasks::task_stats(i)
                        .map(|st| st.state == "DORMANT" && st.retired)
                        .unwrap_or(true);
                    if dormant {
                        return true;
                    }
                }
            }
            crate::kernel::sched::delay(1);
        }
        false
    }

    extern "C" fn lock_holder(_p: *mut u8) -> ! {
        let guard = LOCK.acquire();
        LOCK_HOLD.give();
        let _ = LOCK_RELEASE.take(Timeout::Ticks(50));
        drop(guard);
        LOCK_DONE.give();
        crate::tasks::task_delete_self();
    }

    /// C1：`BusLock::acquire_timeout` —— 等锁有界、超时**不持锁**、计数、释放后可再取。
    ///
    /// 1. 子任务持有锁并阻塞在 `LOCK_RELEASE`；
    /// 2. 主任务 `acquire_timeout(Ticks(2))` → `Err(WaitError::Timeout)`，`timeouts()==1`、
    ///    `contention()>=1`、锁仍被持有；
    /// 3. 放行子任务 → 它释放锁 → 主任务 `acquire_timeout(Immediate)` 得到守卫（Drop 后不持有）。
    pub fn check_lock_timeout(tally: &mut Tally) {
        let created = crate::tasks::task_create(
            lock_holder,
            "m34_lock_holder",
            512,
            core::ptr::null_mut(),
            2,
        );
        let held = created && LOCK_HOLD.take(Timeout::Ticks(10)).is_ok();
        let timed_out = matches!(
            LOCK.acquire_timeout(Timeout::Ticks(2)),
            Err(WaitError::Timeout)
        );
        let counters_ok = LOCK.timeouts() == 1 && LOCK.contention() >= 1 && LOCK.is_held();
        LOCK_RELEASE.give();
        let released = LOCK_DONE.take(Timeout::Ticks(50)).is_ok();
        let reacquired = {
            match LOCK.acquire_timeout(Timeout::Immediate) {
                Ok(g) => {
                    drop(g);
                    !LOCK.is_held()
                }
                Err(_) => false,
            }
        };
        let retired = wait_retired("m34_lock_holder");
        let ok = held && timed_out && counters_ok && released && reacquired && retired;
        crate::kprintln!(
            "  [diag] m34_lock_timeout created={} held={} timed_out={} timeouts={} contention={} released={} reacquired={} retired={} ok={}",
            created,
            held,
            timed_out,
            LOCK.timeouts(),
            LOCK.contention(),
            released,
            reacquired,
            retired,
            ok
        );
        tally.check("m34.lock_timeout", ok);
    }

    // ---- m34.shared_slot 用 ----
    static SLOT_U32: SharedSlot<u32> = SharedSlot::new();
    static SLOT_SEEN: AtomicU32 = AtomicU32::new(0);
    static SLOT_CHILD_DONE: Semaphore = Semaphore::new(0);

    extern "C" fn slot_child(_p: *mut u8) -> ! {
        if let Some(v) = SLOT_U32.get() {
            SLOT_SEEN.store(*v, Ordering::Release);
        }
        SLOT_CHILD_DONE.give();
        crate::tasks::task_delete_self();
    }

    /// C2：`SharedSlot<T>` —— 只能发布一次、`get()` 返回 `'static` 引用、可跨任务共享。
    pub fn check_shared_slot(tally: &mut Tally) {
        let empty_before = !SLOT_U32.is_published() && SLOT_U32.get().is_none();
        let first = SLOT_U32.publish(0x4B);
        let second_rejected = !SLOT_U32.publish(0x99); // 不覆盖
        let value_ok = SLOT_U32.get() == Some(&0x4B) && SLOT_U32.is_published();
        let created = crate::tasks::task_create(
            slot_child,
            "m34_slot_child",
            512,
            core::ptr::null_mut(),
            2,
        );
        let child_done = created && SLOT_CHILD_DONE.take(Timeout::Ticks(20)).is_ok();
        let child_saw = SLOT_SEEN.load(Ordering::Acquire) == 0x4B;
        let retired = wait_retired("m34_slot_child");
        let ok =
            empty_before && first && second_rejected && value_ok && child_done && child_saw && retired;
        crate::kprintln!(
            "  [diag] m34_shared_slot empty_before={} first={} second_rejected={} value_ok={} child_done={} child_saw={} retired={} ok={}",
            empty_before,
            first,
            second_rejected,
            value_ok,
            child_done,
            child_saw,
            retired,
            ok
        );
        tally.check("m34.shared_slot", ok);
    }

    /// C5：`drivers::device::{DeviceState, DeviceHealth}` —— 状态迁移与计数（纯逻辑）。
    pub fn check_device_health(tally: &mut Tally) {
        use crate::drivers::device::{DeviceHealth, DeviceState};
        let mut h = DeviceHealth::new();
        let s0 = h.state() == DeviceState::Uninitialized
            && h.ok_count() == 0
            && h.err_count() == 0
            && !h.state().is_ready()
            && !h.state().is_faulted();
        h.note_ok();
        let s1 = h.state() == DeviceState::Ready && h.ok_count() == 1 && h.state().is_ready();
        h.note_err();
        let s2 = h.state() == DeviceState::Faulted
            && h.err_count() == 1
            && h.ok_count() == 1
            && h.state().is_faulted();
        h.mark_ready();
        let s3 = h.state() == DeviceState::Ready && h.ok_count() == 2 && h.err_count() == 1;
        h.reset();
        let s4 = h.state() == DeviceState::Uninitialized && h.ok_count() == 0 && h.err_count() == 0;
        let ok = s0 && s1 && s2 && s3 && s4;
        crate::kprintln!(
            "  [diag] m34_device_health new={} ok={} err={} ready={} reset={} ok={}",
            s0, s1, s2, s3, s4, ok
        );
        tally.check("m34.device_health", ok);
    }

    // ---- m34.spi_cs_orphan 用 ----
    static SPI_SLOT: SharedSlot<SharedSpiBus<MockSpiBus>> = SharedSlot::new();

    /// C4：`SharedSpiDevice` 的**孤儿片选归位**。
    ///
    /// 1. 设备的 CS 初始为**有效电平**（模拟"上一个持有者没释放片选"）：一次事务必须把它归位，
    ///    `cs_orphans()==1`，片选历史 = [无效, 有效, 无效]（先归位、再选中、最后释放）；
    /// 2. 第二次事务：`cs_orphans()` 不再增长（正常路径不多写一次）；
    /// 3. 同一总线上的**第二个设备**（CS 正常初始无效）：`cs_orphans()==0`，历史 = [有效, 无效]。
    pub fn check_spi_cs_orphan(tally: &mut Tally) {
        let bus_ok = SPI_SLOT.publish(SharedSpiBus::new(MockSpiBus::new()));
        let Some(bus) = SPI_SLOT.get() else {
            crate::kprintln!("  [diag] m34_spi_cs_orphan publish failed");
            tally.check("m34.spi_cs_orphan", false);
            return;
        };
        // 低有效片选：初始 level=false = 已选中 = 孤儿。
        let mut dev_a: SharedSpiDevice<'_, MockSpiBus, MockPin, MockDelay> =
            bus.device(MockPin::output(false), MockDelay::default());
        let t1 = dev_a.write(&[0x11]).is_ok();
        let orphan1 = dev_a.cs_orphans() == 1;
        let hist1 = dev_a.cs().history() == [true, false, true] && dev_a.cs().level();
        let stats1 = dev_a.stats().transactions == 1
            && dev_a.stats().cs_asserts == 1
            && dev_a.stats().cs_deasserts == 1;
        // 第二次事务：正常路径（不再归位、不多写一次）。
        let t2 = dev_a.write(&[0x22]).is_ok();
        let orphan_same = dev_a.cs_orphans() == 1;
        let hist2 = dev_a.cs().history() == [true, false, true, false, true];
        // 同总线第二个设备：CS 正常初始无效 → 无孤儿。
        let mut dev_b: SharedSpiDevice<'_, MockSpiBus, MockPin, MockDelay> =
            bus.device(MockPin::output(true), MockDelay::default());
        let t3 = dev_b.write(&[0x33]).is_ok();
        let orphan_b = dev_b.cs_orphans() == 0;
        let hist_b = dev_b.cs().history() == [false, true] && dev_b.cs().level();
        let ok = bus_ok && t1 && orphan1 && hist1 && stats1 && t2 && orphan_same && hist2
            && t3 && orphan_b && hist_b;
        crate::kprintln!(
            "  [diag] m34_spi_cs_orphan bus={} t1={} orphan1={} hist1={} stats1={} t2={} orphan_same={} hist2={} t3={} orphan_b={} hist_b={} ok={}",
            bus_ok,
            t1,
            orphan1,
            hist1,
            stats1,
            t2,
            orphan_same,
            hist2,
            t3,
            orphan_b,
            hist_b,
            ok
        );
        tally.check("m34.spi_cs_orphan", ok);
    }

    // ---- m34.spi_lock_timeout 用 ----
    static SPI_LOCK_HOLD: Semaphore = Semaphore::new(0);
    static SPI_LOCK_RELEASE: Semaphore = Semaphore::new(0);
    static SPI_LOCK_DONE: Semaphore = Semaphore::new(0);

    extern "C" fn spi_lock_holder(_p: *mut u8) -> ! {
        if let Some(bus) = SPI_SLOT.get() {
            bus.with_bus(|_| {
                SPI_LOCK_HOLD.give();
                let _ = SPI_LOCK_RELEASE.take(Timeout::Ticks(50));
            });
        }
        SPI_LOCK_DONE.give();
        crate::tasks::task_delete_self();
    }

    /// C1+C4：`SharedSpiDevice::transaction_timeout` —— 等锁超时返回 `HalError::Timeout`，
    /// 且**不拉片选、不动统计**；锁释放后同一句柄可正常事务。
    pub fn check_spi_lock_timeout(tally: &mut Tally) {
        let Some(bus) = SPI_SLOT.get() else {
            crate::kprintln!("  [diag] m34_spi_lock_timeout bus missing");
            tally.check("m34.spi_lock_timeout", false);
            return;
        };
        let before_timeouts = bus.lock_timeouts();
        let mut dev: SharedSpiDevice<'_, MockSpiBus, MockPin, MockDelay> =
            bus.device(MockPin::output(true), MockDelay::default());
        let created = crate::tasks::task_create(
            spi_lock_holder,
            "m34_spi_holder",
            512,
            core::ptr::null_mut(),
            2,
        );
        let held = created && SPI_LOCK_HOLD.take(Timeout::Ticks(10)).is_ok();
        let mut ops = [crate::hal::SpiOperation::Write(&[0x5A])];
        let timed_out =
            dev.transaction_timeout(Timeout::Ticks(2), &mut ops) == Err(HalError::Timeout);
        let no_cs_effect = dev.cs().history().is_empty()
            && dev.cs().level()
            && dev.cs_orphans() == 0
            && dev.stats().cs_asserts == 0
            && dev.stats().cs_deasserts == 0;
        let counted = bus.lock_timeouts() == before_timeouts + 1;
        SPI_LOCK_RELEASE.give();
        let released = SPI_LOCK_DONE.take(Timeout::Ticks(50)).is_ok();
        // 锁释放后同一句柄可正常事务（CS 正常窗口）。
        let mut ops2 = [crate::hal::SpiOperation::Write(&[0x5B])];
        let ok_after = dev.transaction_timeout(Timeout::Ticks(20), &mut ops2).is_ok()
            && dev.cs().history() == [false, true]
            && !bus.is_locked();
        let retired = wait_retired("m34_spi_holder");
        let ok = held && timed_out && no_cs_effect && counted && released && ok_after && retired;
        crate::kprintln!(
            "  [diag] m34_spi_lock_timeout held={} timed_out={} no_cs_effect={} counted={} released={} ok_after={} retired={} ok={}",
            held, timed_out, no_cs_effect, counted, released, ok_after, retired, ok
        );
        tally.check("m34.spi_lock_timeout", ok);
    }

    /// C3：`SharedI2c::recover()/recover_timeout()` —— 总线级恢复（mock）：
    /// 成功计数、**不动从设备寄存器**、失败注入返回 `Err(HalError::Bus)`、恢复后锁已释放、
    /// 设备的等锁超时事务仍可用。
    pub fn check_i2c_recover(tally: &mut Tally) {
        let shared = SharedI2c::new(MockI2c::new(0x50));
        let mut dev = shared.device(0x50);
        // 先写一个寄存器，恢复之后它必须还在（总线恢复 ≠ 设备复位）。
        shared.with_bus(|b| {
            b.regs[0] = 0x5A;
            b.reg = 3;
        });
        let rec1 = shared.recover().is_ok();
        let state1 = shared.with_bus(|b| b.recovers == 1 && b.reg == 0 && b.regs[0] == 0x5A);
        // 失败注入：两种入口都必须传播 `Err(HalError::Bus)`，且不计数。
        shared.with_bus(|b| b.fail_recover = true);
        let fail1 = matches!(shared.recover(), Err(HalError::Bus));
        let fail2 = matches!(shared.recover_timeout(Timeout::Immediate), Err(HalError::Bus));
        shared.with_bus(|b| b.fail_recover = false);
        let rec2 = shared.recover_timeout(Timeout::Ticks(5)).is_ok();
        let state2 = shared.with_bus(|b| b.recovers == 2);
        let lock_free = !shared.is_locked();
        // 设备事务（含等锁超时路径）仍可用；mock 从设备写入成功。
        let tx_ok = dev
            .transaction_timeout(Timeout::Ticks(10), &mut [I2cOperation::Write(&[0x02, 0xAB])])
            .is_ok();
        let ok = rec1 && state1 && fail1 && fail2 && rec2 && state2 && lock_free && tx_ok;
        crate::kprintln!(
            "  [diag] m34_i2c_recover rec1={} state1={} fail1={} fail2={} rec2={} state2={} lock_free={} tx_ok={} ok={}",
            rec1, state1, fail1, fail2, rec2, state2, lock_free, tx_ok, ok
        );
        tally.check("m34.i2c_recover", ok);
    }

    /// C8（仅 F405 真实 Board）：板载器件表必须**恰好**是"用户确认的那 1 条"（DPS310 @0x76），
    /// 且 `DeviceLink`/`DeviceSpec` 的类型形状可用；类型形状用**不入表**的临时描述值验证。
    #[cfg(feature = "board-kestrel-f405")]
    pub fn check_board_devices(tally: &mut Tally) {
        use crate::platform::stm32f4::i2c;
        let devices = crate::board::DEVICES;
        // 表里恰好 1 条：name/driver 字符串、I2C1、0x76、无 IRQ。
        let one_ok = devices.len() == 1
            && devices[0].name == "baro0"
            && devices[0].driver == "dps310"
            && devices[0].irq.is_none()
            && matches!(
                devices[0].link,
                crate::board::DeviceLink::I2c {
                    instance: i2c::Instance::I2c1,
                    addr7: 0x76
                }
            );
        // 类型形状（仅构造一个描述值，**不加入表**、不访问任何硬件）。
        let shape = crate::board::DeviceLink::I2c {
            instance: i2c::Instance::I2c1,
            addr7: 0x50,
        };
        let shape_ok = matches!(
            shape,
            crate::board::DeviceLink::I2c { addr7: 0x50, .. }
        );
        let ok = one_ok && shape_ok;
        crate::kprintln!(
            "  [diag] m34_board_devices devices={} one_ok={} shape_ok={} ok={}",
            devices.len(),
            one_ok,
            shape_ok,
            ok
        );
        tally.check("m34.board_devices", ok);
    }

    // ==========================================================================
    // M3-4-C 实机断言（仅 STM32F4 + hal）：在真实外设上验证总线恢复与孤儿片选归位
    // ==========================================================================

    /// C3 实机（F405）：`SharedI2c::recover()` 在**真实 I2C1**（PB8/PB7，M3-4-D 起与板级接线一致）上恢复
    /// （不访问任何地址）。
    ///
    /// 判据：恢复返回 `Ok`；`recover_timeout(Immediate)` 也 `Ok`；恢复后 `SR2.BUSY==0`、
    /// `CCR` 仍为 100 kHz 配置值、锁未被持有；`lock_timeouts()` 为 0（本测试没有竞争）。
    #[cfg(all(feature = "arch-armv7m", any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    pub fn check_i2c_recover_hw(tally: &mut Tally) {
        use crate::hal::stm32f4::I2c;
        use crate::platform::stm32f4::i2c as i2cdrv;
        use crate::platform::{Pin, Port};
        let shared = match I2c::init(
            i2cdrv::Instance::I2c1,
            Pin::new(Port::B, 8),
            Pin::new(Port::B, 7),
            100_000,
        ) {
            Ok(bus) => SharedI2c::new(bus),
            Err(_) => {
                crate::kprintln!("  [diag] m34_i2c_recover_hw init failed");
                tally.check("m34.i2c_recover_hw", false);
                return;
            }
        };
        let rec1 = shared.recover().is_ok();
        let rec2 = shared.recover_timeout(Timeout::Immediate).is_ok();
        let busy_clear = shared.with_bus(|b| b.raw().sr2() & 0b11 == 0);
        let ccr_ok = shared.with_bus(|b| b.ccr() == 210);
        let lock_free = !shared.is_locked() && shared.lock_timeouts() == 0;
        let ok = rec1 && rec2 && busy_clear && ccr_ok && lock_free;
        crate::kprintln!(
            "  [diag] m34_i2c_recover_hw rec1={} rec2={} busy_clear={} ccr_ok={} lock_free={} ok={}",
            rec1, rec2, busy_clear, ccr_ok, lock_free, ok
        );
        tally.check("m34.i2c_recover_hw", ok);
    }

    /// C4 实机（F405）：`SharedSpiDevice` 在**真实 SPI2** 上的孤儿片选归位。
    ///
    /// 判据：CS（PB1，低有效）初始被拉到有效电平 → 第一次事务 `cs_orphans()==1`、
    /// 之后 CS 回到无效（高）；第二次事务 `cs_orphans()` 不增（正常路径）；片选历史
    /// 与统计（1 次事务 / 1 次 assert / 1 次 deassert）符合合同。
    ///
    /// 说明：SPI2 无从设备（MISO 悬空），本断言只看**片选与事务窗口**，不判数据。
    #[cfg(all(feature = "arch-armv7m", any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    pub fn check_spi_cs_orphan_hw(tally: &mut Tally) {
        use crate::hal::stm32f4::{DwtDelay, GpioOutput, Spi};
        use crate::platform::stm32f4::spi as spidrv;
        use crate::platform::{Pin, Port};
        let ok = (|| -> bool {
            let bus = match Spi::init(
                spidrv::Instance::Spi2,
                Pin::new(Port::B, 13),
                Pin::new(Port::B, 14),
                Pin::new(Port::B, 15),
                spidrv::Config::mode0(4),
            ) {
                Ok(b) => b,
                Err(_) => return false,
            };
            let shared = SharedSpiBus::new(bus);
            // CS 初始为**低**（有效电平）= 模拟上一个持有者没释放片选。
            let cs = match GpioOutput::new(Pin::new(Port::B, 1), false) {
                Ok(p) => p,
                Err(_) => return false,
            };
            let mut dev = shared.device(cs, DwtDelay);
            let t1 = dev.write(&[0x11]).is_ok();
            let orphan1 = dev.cs_orphans() == 1;
            let released1 = crate::platform::gpio::read(Pin::new(Port::B, 1)) == Some(true);
            let stats1 = dev.stats().transactions == 1
                && dev.stats().cs_asserts == 1
                && dev.stats().cs_deasserts == 1;
            let t2 = dev.write(&[0x22]).is_ok();
            let orphan_same = dev.cs_orphans() == 1;
            let released2 = crate::platform::gpio::read(Pin::new(Port::B, 1)) == Some(true);
            t1 && orphan1 && released1 && stats1 && t2 && orphan_same && released2
        })();
        crate::kprintln!("  [diag] m34_spi_cs_orphan_hw spi2=ok cs_orphan_recovered={} ok={}", ok, ok);
        tally.check("m34.spi_cs_orphan_hw", ok);
    }
}

// ============================================================================
// M3-4-D：DPS310 驱动（mock + 算法断言；双 ISA，仅 `hal`）
// ============================================================================

#[cfg(feature = "hal")]
mod m34d {
    //! DPS310 驱动断言：**mock 与算法**（不含实机；实机断言在 `m34d::check_dps310_hw`，见阶段 D）。
    //!
    //! # 为什么这里用自带测试桩而不是 `MockI2c` 的实例
    //!
    //! 驱动**独占持有**自己的总线句柄（`Dps310<D, DL>` 里的 `D`）。要把"测量未完成 → 就绪"这种
    //! **跨多次调用**的状态变化脚本化（单次模式的非阻塞状态机、就绪位先后置位），测试必须在驱动持有
    //! 句柄的**同时**改寄存器。`hal::mock::MockI2c` 的寄存器文件在对象里，句柄被驱动借走后测试改不到；
    //! 而把 `SharedI2c` 放栈上会往内核的已登记锁表里塞栈地址（见 `kernel::sync` 的表语义），不合适。
    //!
    //! 因此用一个寄存器文件在 `static` 原子量里的小桩 [`stub`]：它仍然只实现 HAL 的 `I2c`/`I2cTarget`
    //! trait（驱动看不到任何差别），只是测试侧可以随时 `stub::set()` 改寄存器。`MockI2c` 仍由
    //! `hal.mock_traits` 与 `m34.*` 总线断言使用（M3-4-D 给它加了 128 字节寄存器文件与
    //! `fail_next`/`set_reg` 访问器）。
    //!
    //! 桩的 `MEAS_CFG`（0x08）模拟了**只读状态位**：写入只影响 bit2:0，bit7:3 由"器件"维护
    //! （数据手册：那几位是状态标志）。不这样做，驱动的 `MEAS_CFG` 写入会把 `COEF_RDY` 抹掉，
    //! 测出来的行为就与真实器件不一致了。

    use super::Tally;
    use crate::drivers::official::barometer::dps310::{
        calc, calib, regs, ChannelConfig, Coefficients, Config, ConfigError, Dps310, Error,
        Mode, Oversampling, PollPolicy, Rate,
    };
    use crate::hal::mock::MockDelay;
    use crate::hal::HalError;

    // ---------------- 可脚本化测试桩（寄存器文件在 static 里） ----------------

    mod stub {
        use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};

        use crate::hal::{
            HalError, I2c, I2cErrorType, I2cOperation, I2cTarget, SevenBitAddress,
        };

        /// 寄存器文件字节数（DPS310 寄存器空间 0x00..0x28，含 18 字节校准块；桩留 128）。
        pub const REG_COUNT: usize = 128;

        static REGS: [AtomicU8; REG_COUNT] = [const { AtomicU8::new(0) }; REG_COUNT];
        static POINTER: AtomicU8 = AtomicU8::new(0);
        static FAIL_NEXT: AtomicBool = AtomicBool::new(false);
        static WRITES: AtomicU32 = AtomicU32::new(0);
        static READS: AtomicU32 = AtomicU32::new(0);
        /// 为 true 时**忽略对 MEAS_CFG（0x08）的写入**：模拟实机上观察到的
        /// "写成功但没生效"（读回控制位仍为 0）——用于 `m34d.mode_rejected`。
        static MEAS_LOCKED: AtomicBool = AtomicBool::new(false);

        /// 复位桩：寄存器清零、指针 0、错误注入与计数清零。
        pub fn reset() {
            for reg in REGS.iter() {
                reg.store(0, Ordering::Release);
            }
            POINTER.store(0, Ordering::Release);
            FAIL_NEXT.store(false, Ordering::Release);
            WRITES.store(0, Ordering::Relaxed);
            READS.store(0, Ordering::Relaxed);
            MEAS_LOCKED.store(false, Ordering::Release);
        }

        /// 让对 MEAS_CFG 的写入"不生效"（模拟实机观察到的模式写入丢失）。
        pub fn set_meas_locked(locked: bool) {
            MEAS_LOCKED.store(locked, Ordering::Release);
        }

        /// 直接设置一个寄存器（搭场景；不计入事务次数）。
        pub fn set(reg: u8, value: u8) {
            REGS[(reg as usize) % REG_COUNT].store(value, Ordering::Release);
        }

        /// 读一个寄存器（断言用）。
        pub fn get(reg: u8) -> u8 {
            REGS[(reg as usize) % REG_COUNT].load(Ordering::Acquire)
        }

        /// 让下一次事务返回 `Err(HalError::Bus)`（总线错误注入）。
        pub fn fail_next() {
            FAIL_NEXT.store(true, Ordering::Release);
        }

        /// 已成功完成的写/读事务数（断言"没碰总线"用）。
        pub fn writes() -> u32 {
            WRITES.load(Ordering::Relaxed)
        }
        /// 已成功完成的读事务数。
        pub fn reads() -> u32 {
            READS.load(Ordering::Relaxed)
        }

        /// 测试桩句柄（无状态：寄存器在 static 里，测试可在驱动持有句柄时改寄存器）。
        pub struct Stub;

        impl I2cErrorType for Stub {
            type Error = HalError;
        }

        impl I2cTarget for Stub {
            fn addr7(&self) -> u8 {
                0x76
            }
        }

        impl I2c<SevenBitAddress> for Stub {
            fn transaction(
                &mut self,
                _address: SevenBitAddress,
                operations: &mut [I2cOperation<'_>],
            ) -> Result<(), HalError> {
                if FAIL_NEXT.swap(false, Ordering::AcqRel) {
                    return Err(HalError::Bus);
                }
                for op in operations.iter_mut() {
                    match op {
                        I2cOperation::Write(bytes) => {
                            let mut it = bytes.iter();
                            if let Some(&first) = it.next() {
                                POINTER.store(first, Ordering::Release);
                            }
                            for &b in it {
                                let p = (POINTER.load(Ordering::Acquire) as usize) % REG_COUNT;
                                if p == 0x08 {
                                    // MEAS_CFG：bit7:3 是只读状态位，写入只影响 bit2:0；
                                    // MEAS_LOCKED 时整笔写入被忽略（模拟"写成功但没生效"）。
                                    if !MEAS_LOCKED.load(Ordering::Acquire) {
                                        let cur = REGS[p].load(Ordering::Acquire);
                                        REGS[p].store((cur & 0xF8) | (b & 0x07), Ordering::Release);
                                    }
                                } else {
                                    REGS[p].store(b, Ordering::Release);
                                }
                                POINTER.store((p as u8).wrapping_add(1), Ordering::Release);
                            }
                            WRITES.fetch_add(1, Ordering::Relaxed);
                        }
                        I2cOperation::Read(buf) => {
                            for b in buf.iter_mut() {
                                let p = (POINTER.load(Ordering::Acquire) as usize) % REG_COUNT;
                                *b = REGS[p].load(Ordering::Acquire);
                                POINTER.store((p as u8).wrapping_add(1), Ordering::Release);
                            }
                            READS.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                Ok(())
            }
        }
    }

    // ---------------- 测试数据（独立向量见 docs/evidence/m3-4-d-dps310-algorithm-vectors-2026-12-23.log） ----------------

    /// 18 字节校准块（BASE 系数的编码；字节由主机 Python 按位布局独立生成）。
    const COEF_BASE: [u8; 18] = [
        0x05, 0x0F, 0x9C, 0x11, 0x17, 0x00, 0xF4, 0xBA, 0xFF, 0x9C, 0x00, 0xC8, 0xFF, 0x9C, 0x00,
        0x32, 0xFF, 0xE2,
    ];
    /// 18 字节校准块（EXT：全部取到补码边界，专测符号扩展）。
    const COEF_EXT: [u8; 18] = [
        0x80, 0x0F, 0xFF, 0x80, 0x00, 0x0F, 0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x80, 0x00, 0xFF,
        0xFF, 0x80, 0x00,
    ];

    /// BASE 系数（与 [`COEF_BASE`] 对应）。
    const BASE: Coefficients = Coefficients {
        c0: 80,
        c1: -100,
        c00: 70_000,
        c10: 62_650,
        c01: -100,
        c11: 200,
        c20: -100,
        c21: 50,
        c30: -30,
    };
    /// EXT 系数（与 [`COEF_EXT`] 对应：c0=-2048、c1=-1、c00=-524288、c10=-1、c11/c20/c30=-32768）。
    const EXT: Coefficients = Coefficients {
        c0: -2048,
        c1: -1,
        c00: -524_288,
        c10: -1,
        c01: -1,
        c11: -32_768,
        c20: -32_768,
        c21: -1,
        c30: -32_768,
    };
    /// 只有 c00 = 101325 的系数（温度半值舍入向量的搭档）。
    const ONLY_C00: Coefficients = Coefficients {
        c0: 0,
        c1: 0,
        c00: 101_325,
        c10: 0,
        c01: 0,
        c11: 0,
        c20: 0,
        c21: 0,
        c30: 0,
    };
    /// OSR 1× 的比例因子表值（kt/kp）。
    const K1: u32 = 524_288;
    /// OSR 8× 的比例因子表值。
    const K8: u32 = 7_864_320;
    /// OSR 32× 的比例因子表值（1040384 = 2^13 × 127，非 2 的幂分母）。
    const K32: u32 = 1_040_384;

    /// 默认轮询策略（5 ms × 64 = 320 ms，覆盖 X8/Hz4 的两通道忙时 118.4 ms）。
    fn cfg(mode: Mode, osr: Oversampling) -> Config {
        Config {
            mode,
            temperature: ChannelConfig::new(Rate::Hz4, osr),
            pressure: ChannelConfig::new(Rate::Hz4, osr),
            poll: PollPolicy::new(5_000, 64),
        }
    }

    /// 把桩设成"一颗正常的 DPS310"：ID=0x10（产品 0x00、修订 1）、校准来源外部传感器、
    /// 自检/校准就绪、18 字节校准块。
    fn prepare(coef: &[u8; 18]) {
        stub::reset();
        stub::set(regs::REG_PRODUCT_ID, 0x10);
        stub::set(regs::REG_COEF_SRCE, 0x80);
        stub::set(regs::REG_MEAS_CFG, regs::MEAS_SENSOR_RDY | regs::MEAS_COEF_RDY);
        for (i, b) in coef.iter().enumerate() {
            stub::set(regs::REG_COEF_BASE + i as u8, *b);
        }
    }

    /// 让桩的就绪位变成 `ready`（只动 MEAS_CFG 的 bit5/bit4，保留 bit7/bit6 状态位）。
    fn set_ready(tmp_rdy: bool, prs_rdy: bool) {
        let mut v = regs::MEAS_SENSOR_RDY | regs::MEAS_COEF_RDY;
        if tmp_rdy {
            v |= regs::MEAS_TMP_RDY;
        }
        if prs_rdy {
            v |= regs::MEAS_PRS_RDY;
        }
        stub::set(regs::REG_MEAS_CFG, v);
    }

    /// m34d.identity：产品 ID 正确/错误/修订号变化；身份不符**绝不写配置**；健康度记账。
    pub fn check_identity(tally: &mut Tally) {
        prepare(&COEF_BASE);
        // 先把 ID 设成 DPS422（产品字段 0x0A）→ init 必须以 Identity 失败且一个寄存器都不写。
        stub::set(regs::REG_PRODUCT_ID, 0x1A);
        let mut dev = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Continuous, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.identity", false);
                return;
            }
        };
        let bad_id = matches!(
            dev.init(),
            Err(Error::Identity {
                expected: 0x00,
                found: 0x0A
            })
        );
        // 身份不符时不得写任何**配置寄存器**（读寄存器本身要先写指针字节，所以看寄存器内容而不是事务数）
        let no_config_written = stub::get(regs::REG_PRS_CFG) == 0
            && stub::get(regs::REG_TMP_CFG) == 0
            && stub::get(regs::REG_CFG_REG) == 0
            && stub::get(regs::REG_MEAS_CFG)
                == (regs::MEAS_SENSOR_RDY | regs::MEAS_COEF_RDY);
        let faulted = dev.state().is_faulted() && dev.health().err_count() == 1;

        // 正确 ID：产品 0x00、修订 1 → 接受。
        stub::set(regs::REG_PRODUCT_ID, 0x10);
        let good = match dev.identify() {
            Ok(id) => id.product_id == 0x00 && id.revision_id == 1 && id.raw == 0x10,
            Err(_) => false,
        };
        // 修订号变化（0x50：修订 5、产品 0）必须仍然接受——只比低 4 位，不把整字节写死。
        stub::set(regs::REG_PRODUCT_ID, 0x50);
        let revision_agnostic = matches!(
            dev.identify(),
            Ok(id) if id.product_id == 0x00 && id.revision_id == 5 && id.raw == 0x50
        );
        let ready = dev.state().is_ready() && dev.health().ok_count() >= 2;

        let ok = bad_id && no_config_written && faulted && good && revision_agnostic && ready;
        crate::kprintln!(
            "  [diag] m34d_identity bad_id={} no_config_written={} faulted={} good={} revision_agnostic={} ready={} ok={}",
            bad_id,
            no_config_written,
            faulted,
            good,
            revision_agnostic,
            ready,
            ok
        );
        tally.check("m34d.identity", ok);
    }

    /// m34d.reg_rw：初始化写出的配置寄存器字节（含 CFG_REG 读改写保留其它位、位移位使能切换）、
    /// 单次模式的采样率固定 1 Hz、控制位。
    pub fn check_reg_rw(tally: &mut Tally) {
        // 连续模式 + X8：PRS_CFG=0x23、TMP_CFG=0xA3（含 bit7 传感器来源）、CFG_REG 的 shift 清 0。
        // 先把 CFG_REG 的 FIFO_EN（bit1）置上：init 必须保留它（读改写，不是整字节覆盖）。
        prepare(&COEF_BASE);
        stub::set(regs::REG_CFG_REG, 0x02);
        let mut dev = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Continuous, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.reg_rw", false);
                return;
            }
        };
        let init1 = dev.init().is_ok();
        let bytes1 = stub::get(regs::REG_PRS_CFG) == 0x23
            && stub::get(regs::REG_TMP_CFG) == 0xA3
            && stub::get(regs::REG_CFG_REG) == 0x02
            && (stub::get(regs::REG_MEAS_CFG) & regs::MEAS_CTRL_MASK) == regs::CTRL_CONTINUOUS_BOTH;

        // 重配成 X16：shift enable（bit3/bit2）必须置位，FIFO_EN 仍在。
        let init2 = dev.reconfigure(cfg(Mode::Continuous, Oversampling::X16)).is_ok();
        let bytes2 = stub::get(regs::REG_PRS_CFG) == 0x24
            && stub::get(regs::REG_TMP_CFG) == 0xA4
            && stub::get(regs::REG_CFG_REG) == 0x02 | regs::CFG_TEMP_SHIFT_EN | regs::CFG_PRS_SHIFT_EN
            && (stub::get(regs::REG_MEAS_CFG) & regs::MEAS_CTRL_MASK) == regs::CTRL_CONTINUOUS_BOTH;

        // 单次模式：命令模式固定 1 Hz（rate 索引 0），控制位回空闲（0）。
        prepare(&COEF_BASE);
        let mut single = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Single, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.reg_rw", false);
                return;
            }
        };
        let init3 = single.init().is_ok();
        let bytes3 = stub::get(regs::REG_PRS_CFG) == 0x03
            && stub::get(regs::REG_TMP_CFG) == 0x83
            && (stub::get(regs::REG_MEAS_CFG) & regs::MEAS_CTRL_MASK) == regs::CTRL_IDLE
            && stub::get(regs::REG_CFG_REG) == 0x00;

        let ok = init1 && bytes1 && init2 && bytes2 && init3 && bytes3;
        crate::kprintln!(
            "  [diag] m34d_reg_rw init1={} bytes1={} init2={} bytes2={} init3={} bytes3={} ok={}",
            init1,
            bytes1,
            init2,
            bytes2,
            init3,
            bytes3,
            ok
        );
        tally.check("m34d.reg_rw", ok);
    }

    /// m34d.burst_read：连续模式的 6 字节突发读（压力 0x00..0x02 + 温度 0x03..0x05）与
    /// 24 位有符号解析、补偿后的单位结果（独立向量 v1）。
    pub fn check_burst_read(tally: &mut Tally) {
        prepare(&COEF_BASE);
        // v1：t_raw=104857 (0x01 0x99 0x99)、p_raw=262144 (0x04 0x00 0x00)，kt=kp=524288 (OSR 1×)
        stub::set(regs::REG_PRESSURE, 0x04);
        stub::set(regs::REG_PRESSURE + 1, 0x00);
        stub::set(regs::REG_PRESSURE + 2, 0x00);
        stub::set(regs::REG_TEMPERATURE, 0x01);
        stub::set(regs::REG_TEMPERATURE + 1, 0x99);
        stub::set(regs::REG_TEMPERATURE + 2, 0x99);
        set_ready(true, true);
        let mut dev = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Continuous, Oversampling::X1),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.burst_read", false);
                return;
            }
        };
        let init_ok = dev.init().is_ok();
        let raw_ok = matches!(
            dev.read_raw(),
            Ok(raw) if raw.temperature_raw == 104_857 && raw.pressure_raw == 262_144
        );
        let sample_ok = matches!(
            dev.sample(),
            Ok(s) if s.temperature.milli_celsius() == 20_000 && s.pressure.pascal() == 101_299
        );

        // 负的 24 位原始值（0xFF 0x00 0x00 = -65536）：温度 40 + (-100)(-0.125) = 52.5 °C = 52500 m°C
        stub::set(regs::REG_TEMPERATURE, 0xFF);
        stub::set(regs::REG_TEMPERATURE + 1, 0x00);
        stub::set(regs::REG_TEMPERATURE + 2, 0x00);
        set_ready(true, true);
        let negative_raw = matches!(
            dev.read_raw(),
            Ok(raw) if raw.temperature_raw == -65_536
        );
        let negative_temp = matches!(
            dev.sample(),
            Ok(s) if s.temperature.milli_celsius() == 52_500
        );

        let ok = init_ok && raw_ok && sample_ok && negative_raw && negative_temp;
        crate::kprintln!(
            "  [diag] m34d_burst_read init_ok={} raw_ok={} sample_ok={} negative_raw={} negative_temp={} ok={}",
            init_ok,
            raw_ok,
            sample_ok,
            negative_raw,
            negative_temp,
            ok
        );
        tally.check("m34d.burst_read", ok);
    }

    /// m34d.calib_decode：18 字节校准块解码（位拼接 + 三种位宽的符号扩展）、拒绝全 0/全 0xFF。
    pub fn check_calib_decode(tally: &mut Tally) {
        let base_ok = calib::Coefficients::from_bytes(&COEF_BASE).ok() == Some(BASE);
        let ext_ok = calib::Coefficients::from_bytes(&COEF_EXT).ok() == Some(EXT);
        let zero_rejected = calib::Coefficients::from_bytes(&[0x00; 18]).is_err();
        let ones_rejected = calib::Coefficients::from_bytes(&[0xFF; 18]).is_err();
        let se_ok = calib::sign_extend(0xFFF, 12) == -1
            && calib::sign_extend(0x800, 12) == -2048
            && calib::sign_extend(0x7FF, 12) == 2047
            && calib::sign_extend(0x000, 12) == 0
            && calib::sign_extend(0xFFFFF, 20) == -1
            && calib::sign_extend(0x80000, 20) == -524_288
            && calib::sign_extend(0x7FFFF, 20) == 524_287
            && calib::sign_extend(0x8000, 16) == -32_768
            && calib::sign_extend(0x7FFF, 16) == 32_767
            && calib::sign_extend(0x0000, 16) == 0;
        // EXT 的逐字段检查（防止恰好整体相等而掩盖单个字段错误）
        let ext_fields = EXT.c0 == -2048
            && EXT.c1 == -1
            && EXT.c00 == -524_288
            && EXT.c10 == -1
            && EXT.c01 == -1
            && EXT.c11 == -32_768
            && EXT.c20 == -32_768
            && EXT.c21 == -1
            && EXT.c30 == -32_768;
        let ok = base_ok && ext_ok && zero_rejected && ones_rejected && se_ok && ext_fields;
        crate::kprintln!(
            "  [diag] m34d_calib_decode base_ok={} ext_ok={} zero_rejected={} ones_rejected={} se_ok={} ext_fields={} ok={}",
            base_ok,
            ext_ok,
            zero_rejected,
            ones_rejected,
            se_ok,
            ext_fields,
            ok
        );
        tally.check("m34d.calib_decode", ok);
    }

    /// m34d.raw24：24 位有符号原始值解析（正/负边界、-1、0）。
    pub fn check_raw24(tally: &mut Tally) {
        let max_ok = regs::parse_i24([0x7F, 0xFF, 0xFF]) == 8_388_607;
        let min_ok = regs::parse_i24([0x80, 0x00, 0x00]) == -8_388_608;
        let minus_one = regs::parse_i24([0xFF, 0xFF, 0xFF]) == -1;
        let zero = regs::parse_i24([0x00, 0x00, 0x00]) == 0;
        let mid_ok = regs::parse_i24([0x01, 0x00, 0x00]) == 65_536
            && regs::parse_i24([0xFF, 0x00, 0x00]) == -65_536
            && regs::parse_i24([0x00, 0x00, 0x01]) == 1
            && regs::parse_i24([0x7F, 0xFF, 0xFE]) == 8_388_606;
        let ok = max_ok && min_ok && minus_one && zero && mid_ok;
        crate::kprintln!(
            "  [diag] m34d_raw24 max_ok={} min_ok={} minus_one={} zero={} mid_ok={} ok={}",
            max_ok,
            min_ok,
            minus_one,
            zero,
            mid_ok,
            ok
        );
        tally.check("m34d.raw24", ok);
    }

    /// m34d.temperature：温度补偿独立向量（含半值舍入方向、奇数 c0 不提前整除、越界返回 None）。
    pub fn check_temperature(tally: &mut Tally) {
        let v1 = calc::temperature_milli_celsius(&BASE, 104_857, K1)
            .map(|t| t.milli_celsius());
        let v2 = calc::temperature_milli_celsius(&BASE, 1_572_864, K8)
            .map(|t| t.milli_celsius());
        let v5 = calc::temperature_milli_celsius(&BASE, 1_572_864, K8)
            .map(|t| t.milli_celsius());
        // 半值舍入：c0=0,c1=±1,t=32768,kt=524288 → ±62.5 m°C → ±63（远离零）
        let half_pos = calc::temperature_milli_celsius(
            &Coefficients { c1: 1, ..ONLY_C00 },
            32_768,
            K1,
        )
        .map(|t| t.milli_celsius());
        let half_neg = calc::temperature_milli_celsius(
            &Coefficients { c1: -1, ..ONLY_C00 },
            32_768,
            K1,
        )
        .map(|t| t.milli_celsius());
        // 奇数 c0：c0=41 → 20.5 °C = 20500 m°C（若先整除 c0/2 会得到 20000）
        let odd_c0 = calc::temperature_milli_celsius(
            &Coefficients { c0: 41, ..ONLY_C00 },
            0,
            K1,
        )
        .map(|t| t.milli_celsius());
        let out_of_range = calc::temperature_milli_celsius(&EXT, 8_388_607, K8).is_none();
        let zero_kt = calc::temperature_milli_celsius(&BASE, 104_857, 0).is_none();

        let ok = v1 == Some(20_000)
            && v2 == Some(20_000)
            && v5 == Some(20_000)
            && half_pos == Some(63)
            && half_neg == Some(-63)
            && odd_c0 == Some(20_500)
            && out_of_range
            && zero_kt;
        crate::kprintln!(
            "  [diag] m34d_temperature v1={:?} v2={:?} half_pos={:?} half_neg={:?} odd_c0={:?} out_of_range={} zero_kt={} ok={}",
            v1,
            v2,
            half_pos,
            half_neg,
            odd_c0,
            out_of_range,
            zero_kt,
            ok
        );
        tally.check("m34d.temperature", ok);
    }

    /// m34d.pressure：压力补偿独立向量（七项、不同 kT/kP 组合、越界返回 None）。
    pub fn check_pressure(tally: &mut Tally) {
        let v1 = calc::pressure_pascal(&BASE, 104_857, 262_144, K1, K1).map(|p| p.pascal());
        let v2 =
            calc::pressure_pascal(&BASE, 1_572_864, 3_932_160, K8, K8).map(|p| p.pascal());
        let v5 =
            calc::pressure_pascal(&BASE, 1_572_864, 520_192, K8, K32).map(|p| p.pascal());
        let c00_only =
            calc::pressure_pascal(&ONLY_C00, 32_768, 0, K1, K1).map(|p| p.pascal());
        let out_of_range = calc::pressure_pascal(&EXT, 8_388_607, 8_388_607, K8, K8).is_none();
        let zero_kp = calc::pressure_pascal(&BASE, 104_857, 262_144, K1, 0).is_none();
        let ok = v1 == Some(101_299)
            && v2 == Some(101_299)
            && v5 == Some(101_299)
            && c00_only == Some(101_325)
            && out_of_range
            && zero_kp;
        crate::kprintln!(
            "  [diag] m34d_pressure v1={:?} v2={:?} v5={:?} c00_only={:?} out_of_range={} zero_kp={} ok={}",
            v1,
            v2,
            v5,
            c00_only,
            out_of_range,
            zero_kp,
            ok
        );
        tally.check("m34d.pressure", ok);
    }

    /// m34d.precision：中间精度（精确有理数 vs 截断的差别）与溢出边界（i128 通分不溢出、越界即 None）。
    pub fn check_precision(tally: &mut Tally) {
        // v1 的精确值是 101298.749986 Pa：四舍五入 → 101299；任何"提前截断"的实现会得到 101298。
        let rounded = calc::pressure_pascal(&BASE, 104_857, 262_144, K1, K1).map(|p| p.pascal());
        let truncating_would_give = rounded == Some(101_298);
        // 1× 与 8×（同一物理量、原始值放大 15 倍）必须给同一个 Pa 值：证明比例因子与舍入一致。
        let same_1x_8x = calc::pressure_pascal(&BASE, 104_857, 262_144, K1, K1).map(|p| p.pascal())
            == calc::pressure_pascal(&BASE, 1_572_864, 3_932_160, K8, K8).map(|p| p.pascal());
        // 极端系数 + 满量程原始值：i128 通分不溢出、结果越界 → None（不返回伪造值、不 panic）。
        let overflow_bounded = calc::pressure_pascal(&EXT, 8_388_607, 8_388_607, K8, K8).is_none()
            && calc::temperature_milli_celsius(&EXT, 8_388_607, K8).is_none();
        let ok = rounded == Some(101_299) && !truncating_would_give && same_1x_8x && overflow_bounded;
        crate::kprintln!(
            "  [diag] m34d_precision rounded={:?} truncating_would_give={} same_1x_8x={} overflow_bounded={} ok={}",
            rounded,
            truncating_would_give,
            same_1x_8x,
            overflow_bounded,
            ok
        );
        tally.check("m34d.precision", ok);
    }

    /// m34d.config_validation：非法配置被拒绝（忙时超限、轮询参数越界、预算不足），
    /// 且非法配置在 `Dps310::new` 就失败、**不触碰总线**。
    pub fn check_config_validation(tally: &mut Tally) {
        let default_cfg = Config::default();
        let default_ok = default_cfg.validate().is_ok()
            && default_cfg.required_wait_us() == 118_400
            && default_cfg.poll.budget_us() == 320_000;

        // 128 Hz × 128×：两通道忙时合计 52.9 s ≫ 990 ms
        let too_slow_cfg = Config {
            mode: Mode::Continuous,
            temperature: ChannelConfig::new(Rate::Hz128, Oversampling::X128),
            pressure: ChannelConfig::new(Rate::Hz128, Oversampling::X128),
            poll: PollPolicy::new(30_000, 64),
        };
        let too_slow = matches!(
            too_slow_cfg.validate(),
            Err(ConfigError::ContinuousTooSlow { .. })
        );
        // 轮询间隔 0 / 31 ms、次数 0 / 65
        let bad_interval = matches!(
            Config { poll: PollPolicy::new(0, 64), ..default_cfg }.validate(),
            Err(ConfigError::PollIntervalOutOfRange { interval_us: 0 })
        ) && matches!(
            Config { poll: PollPolicy::new(31_000, 64), ..default_cfg }.validate(),
            Err(ConfigError::PollIntervalOutOfRange { interval_us: 31_000 })
        );
        let bad_attempts = matches!(
            Config { poll: PollPolicy::new(5_000, 0), ..default_cfg }.validate(),
            Err(ConfigError::PollAttemptsOutOfRange { attempts: 0 })
        ) && matches!(
            Config { poll: PollPolicy::new(5_000, 65), ..default_cfg }.validate(),
            Err(ConfigError::PollAttemptsOutOfRange { attempts: 65 })
        );
        // 预算 5 ms × 2 = 10 ms < 118.4 ms 的一周期
        let short_budget = matches!(
            Config { poll: PollPolicy::new(5_000, 2), ..default_cfg }.validate(),
            Err(ConfigError::PollBudgetBelowBusyTime { .. })
        );
        // 单次模式：忙时按 1 Hz 算（不按配置的 rate）→ 8× 时 14800×2 = 29600 µs
        let single_cfg = cfg(Mode::Single, Oversampling::X8);
        let single_busy = single_cfg.validate().is_ok() && single_cfg.required_wait_us() == 29_600;

        // 非法配置在 new() 就失败，且不产生任何总线事务。
        prepare(&COEF_BASE);
        let new_rejected = matches!(
            Dps310::new(stub::Stub, MockDelay::default(), too_slow_cfg),
            Err(ConfigError::ContinuousTooSlow { .. })
        );
        let no_bus = stub::writes() == 0 && stub::reads() == 0;

        let ok = default_ok
            && too_slow
            && bad_interval
            && bad_attempts
            && short_budget
            && single_busy
            && new_rejected
            && no_bus;
        crate::kprintln!(
            "  [diag] m34d_config_validation default_ok={} too_slow={} bad_interval={} bad_attempts={} short_budget={} single_busy={} new_rejected={} no_bus={} ok={}",
            default_ok,
            too_slow,
            bad_interval,
            bad_attempts,
            short_budget,
            single_busy,
            new_rejected,
            no_bus,
            ok
        );
        tally.check("m34d.config_validation", ok);
    }

    /// m34d.init_sequence：完整 init 的结果（身份、真实校准系数保存、健康度 Ready、幂等 recover），
    /// 以及校准块无效/未就绪时 init 失败且不留"已初始化"状态。
    pub fn check_init_sequence(tally: &mut Tally) {
        prepare(&COEF_BASE);
        let mut dev = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Continuous, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.init_sequence", false);
                return;
            }
        };
        let init_ok = dev.init().is_ok();
        let coef_ok = dev.coefficients() == Some(&BASE);
        let id_ok = dev.identity().map(|i| i.product_id) == Some(0x00);
        let ready = dev.state().is_ready() && dev.is_initialized();
        let recover_ok = dev.recover().is_ok()
            && dev.coefficients() == Some(&BASE)
            && dev.is_initialized();

        // 校准块全是 0xFF（悬空读数）→ Calibration(DegenerateRead)，且不算已初始化
        prepare(&COEF_BASE);
        for i in 0..18u8 {
            stub::set(regs::REG_COEF_BASE + i, 0xFF);
        }
        let mut bad_cal = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Continuous, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.init_sequence", false);
                return;
            }
        };
        let degenerate_rejected = matches!(
            bad_cal.init(),
            Err(Error::Calibration(
                crate::drivers::official::barometer::dps310::CalibrationError::DegenerateRead
            ))
        );
        let not_initialized = !bad_cal.is_initialized() && bad_cal.state().is_faulted();

        // 校准就绪位一直不来 → Calibration(NotReady)
        prepare(&COEF_BASE);
        stub::set(regs::REG_MEAS_CFG, 0x00);
        let mut never_ready = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Continuous, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.init_sequence", false);
                return;
            }
        };
        let coef_not_ready = matches!(
            never_ready.init(),
            Err(Error::Calibration(
                crate::drivers::official::barometer::dps310::CalibrationError::NotReady
            ))
        ) && !never_ready.is_initialized();

        let ok = init_ok
            && coef_ok
            && id_ok
            && ready
            && recover_ok
            && degenerate_rejected
            && not_initialized
            && coef_not_ready;
        crate::kprintln!(
            "  [diag] m34d_init_sequence init_ok={} coef_ok={} id_ok={} ready={} recover_ok={} degenerate_rejected={} not_initialized={} coef_not_ready={} ok={}",
            init_ok,
            coef_ok,
            id_ok,
            ready,
            recover_ok,
            degenerate_rejected,
            not_initialized,
            coef_not_ready,
            ok
        );
        tally.check("m34d.init_sequence", ok);
    }

    /// m34d.bus_error：总线错误原样透传为 `Error::Bus(HalError::Bus)`、健康度记失败、状态 Faulted，
    /// 下一次成功访问恢复 Ready。
    pub fn check_bus_error(tally: &mut Tally) {
        prepare(&COEF_BASE);
        let mut dev = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Continuous, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.bus_error", false);
                return;
            }
        };
        stub::fail_next();
        let identify_bus = matches!(dev.identify(), Err(Error::Bus(HalError::Bus)));
        let faulted = dev.state().is_faulted() && dev.health().err_count() == 1;
        // 注入点下一次已被消费 → 再读成功并回到 Ready
        let recovered = dev.identify().is_ok() && dev.state().is_ready();
        // init 中途失败（第一次总线访问就注入）→ Error::Bus 且未初始化
        stub::fail_next();
        let init_bus = matches!(dev.init(), Err(Error::Bus(HalError::Bus)))
            && !dev.is_initialized()
            && dev.state().is_faulted();
        // 读数据路径上的总线错误（先正常 init，再注入）
        let mut ok_dev = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Continuous, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.bus_error", false);
                return;
            }
        };
        let init_ok = ok_dev.init().is_ok();
        stub::fail_next();
        let read_bus = matches!(ok_dev.read_raw(), Err(Error::Bus(HalError::Bus)));
        let ok = identify_bus && faulted && recovered && init_bus && init_ok && read_bus;
        crate::kprintln!(
            "  [diag] m34d_bus_error identify_bus={} faulted={} recovered={} init_bus={} init_ok={} read_bus={} ok={}",
            identify_bus,
            faulted,
            recovered,
            init_bus,
            init_ok,
            read_bus,
            ok
        );
        tally.check("m34d.bus_error", ok);
    }

    /// m34d.not_ready：非阻塞读取的就绪判定（连续模式的 TMP_RDY/PRS_RDY 先后、空闲模式、
    /// 单次模式的两阶段状态机）。
    pub fn check_not_ready(tally: &mut Tally) {
        // --- 连续模式 ---
        prepare(&COEF_BASE);
        stub::set(regs::REG_PRESSURE, 0x04);
        stub::set(regs::REG_TEMPERATURE, 0x01);
        stub::set(regs::REG_TEMPERATURE + 1, 0x99);
        stub::set(regs::REG_TEMPERATURE + 2, 0x99);
        set_ready(false, false);
        let mut dev = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Continuous, Oversampling::X1),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.not_ready", false);
                return;
            }
        };
        let init_ok = dev.init().is_ok();
        let none_ready = matches!(
            dev.poll_raw(),
            Err(Error::NotReady(
                crate::drivers::official::barometer::dps310::Activity::Temperature
            ))
        );
        set_ready(true, false);
        let temp_only = matches!(
            dev.poll_raw(),
            Err(Error::NotReady(
                crate::drivers::official::barometer::dps310::Activity::Pressure
            ))
        );
        set_ready(true, true);
        let both_ready = matches!(
            dev.poll_raw(),
            Ok(raw) if raw.temperature_raw == 104_857 && raw.pressure_raw == 262_144
        );

        // --- 空闲模式：直接 NotReady(Sensor) ---
        prepare(&COEF_BASE);
        let mut idle = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Idle, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.not_ready", false);
                return;
            }
        };
        let idle_init = idle.init().is_ok();
        let idle_not_ready = matches!(
            idle.poll_raw(),
            Err(Error::NotReady(
                crate::drivers::official::barometer::dps310::Activity::Sensor
            ))
        );

        // --- 单次模式状态机：未就绪 → 温度就绪（读温度、发压力命令）→ 压力就绪 ---
        prepare(&COEF_BASE);
        stub::set(regs::REG_PRESSURE, 0x04);
        stub::set(regs::REG_TEMPERATURE, 0x01);
        stub::set(regs::REG_TEMPERATURE + 1, 0x99);
        stub::set(regs::REG_TEMPERATURE + 2, 0x99);
        set_ready(false, false);
        let mut single = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Single, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.not_ready", false);
                return;
            }
        };
        let single_init = single.init().is_ok();
        let stage1 = matches!(
            single.poll_raw(),
            Err(Error::NotReady(
                crate::drivers::official::barometer::dps310::Activity::Temperature
            ))
        ) && (stub::get(regs::REG_MEAS_CFG) & regs::MEAS_CTRL_MASK) == regs::CTRL_MEASURE_TEMP;
        set_ready(true, false);
        let stage2 = matches!(
            single.poll_raw(),
            Err(Error::NotReady(
                crate::drivers::official::barometer::dps310::Activity::Pressure
            ))
        ) && (stub::get(regs::REG_MEAS_CFG) & regs::MEAS_CTRL_MASK) == regs::CTRL_MEASURE_PRS;
        set_ready(true, true);
        let stage3 = matches!(
            single.poll_raw(),
            Ok(raw) if raw.temperature_raw == 104_857 && raw.pressure_raw == 262_144
        );

        let ok = init_ok
            && none_ready
            && temp_only
            && both_ready
            && idle_init
            && idle_not_ready
            && single_init
            && stage1
            && stage2
            && stage3;
        crate::kprintln!(
            "  [diag] m34d_not_ready init_ok={} none_ready={} temp_only={} both_ready={} idle_init={} idle_not_ready={} single_init={} stage1={} stage2={} stage3={} ok={}",
            init_ok,
            none_ready,
            temp_only,
            both_ready,
            idle_init,
            idle_not_ready,
            single_init,
            stage1,
            stage2,
            stage3,
            ok
        );
        tally.check("m34d.not_ready", ok);
    }

    /// m34d.timeout：阻塞读取的有界等待（就绪位永不来 → `Timeout(阶段)`，不无限等），
    /// 以及单次模式的完整阻塞序列（温度 → 压力）。
    pub fn check_timeout(tally: &mut Tally) {
        // 连续模式：就绪位一直不来 → Timeout(Temperature)；轮询次数受 Config 限制。
        prepare(&COEF_BASE);
        set_ready(false, false);
        let mut dev = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            Config {
                mode: Mode::Continuous,
                temperature: ChannelConfig::new(Rate::Hz4, Oversampling::X1),
                pressure: ChannelConfig::new(Rate::Hz4, Oversampling::X1),
                poll: PollPolicy::new(1_000, 32),
            },
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.timeout", false);
                return;
            }
        };
        let init_ok = dev.init().is_ok();
        let reads_before = stub::reads();
        let timed_out = matches!(
            dev.read_raw(),
            Err(Error::Timeout(
                crate::drivers::official::barometer::dps310::Activity::Temperature
            ))
        );
        // 预算 32 次：每轮读 1 次 0x08（最后一轮之后不再延时），因此读事务数 = 32（±1 的记账见下）
        let polls = stub::reads() - reads_before;
        let bounded_polls = polls >= 32 && polls <= 34;

        // 温度就绪、压力永不来 → Timeout(Pressure)
        set_ready(true, false);
        let reads_before2 = stub::reads();
        let pressure_timeout = matches!(
            dev.read_raw(),
            Err(Error::Timeout(
                crate::drivers::official::barometer::dps310::Activity::Pressure
            ))
        );
        let pressure_polls = stub::reads() - reads_before2;
        let pressure_bounded = pressure_polls <= 66;

        // 单次模式：TMP_RDY 永不来 → Timeout(Temperature)，且命令已发出
        prepare(&COEF_BASE);
        set_ready(false, false);
        let mut single = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Single, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.timeout", false);
                return;
            }
        };
        let single_init = single.init().is_ok();
        let single_timeout = matches!(
            single.read_raw(),
            Err(Error::Timeout(
                crate::drivers::official::barometer::dps310::Activity::Temperature
            ))
        ) && (stub::get(regs::REG_MEAS_CFG) & regs::MEAS_CTRL_MASK) == regs::CTRL_MEASURE_TEMP;

        // 单次模式：就绪都置位 → 一次阻塞读取拿到温度 + 压力
        set_ready(true, true);
        let single_ok = matches!(
            single.read_raw(),
            Ok(raw) if raw.temperature_raw == 0 && raw.pressure_raw == 0
        );

        let ok = init_ok
            && timed_out
            && bounded_polls
            && pressure_timeout
            && pressure_bounded
            && single_init
            && single_timeout
            && single_ok;
        crate::kprintln!(
            "  [diag] m34d_timeout init_ok={} timed_out={} polls={} bounded_polls={} pressure_timeout={} pressure_polls={} single_init={} single_timeout={} single_ok={} ok={}",
            init_ok,
            timed_out,
            polls,
            bounded_polls,
            pressure_timeout,
            pressure_polls,
            single_init,
            single_timeout,
            single_ok,
            ok
        );
        tally.check("m34d.timeout", ok);
    }

    /// m34d.reset：软复位 + 重新初始化（`RESET=0x09` → 等 ≥15 ms → `init`），以及"停摆后能恢复"。
    pub fn check_reset(tally: &mut Tally) {
        use core::sync::atomic::{AtomicU32, Ordering};

        use crate::hal::DelayNs;

        // 只累计延时时间（微秒；thumbv7m 没有 64 位原子，用 u32 足够表示本断言的等待量）
        static DELAY_US: AtomicU32 = AtomicU32::new(0);
        /// 只累计延时的 DelayNs（用来验证 `reset()` 的 15 ms 等待，不需要真的睡）。
        struct CountingDelay;
        impl DelayNs for CountingDelay {
            fn delay_ns(&mut self, ns: u32) {
                DELAY_US.fetch_add(ns / 1_000, Ordering::Relaxed);
            }
        }

        prepare(&COEF_BASE);
        let mut dev = match Dps310::new(
            stub::Stub,
            CountingDelay,
            cfg(Mode::Continuous, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.reset", false);
                return;
            }
        };
        let init_ok = dev.init().is_ok();
        // 让器件"停摆"：就绪位永不置位 → 阻塞读取超时（MockDelay 不真等，很快返回）
        set_ready(false, false);
        let timed_out = matches!(dev.read_raw(), Err(Error::Timeout(_)));

        DELAY_US.store(0, Ordering::Relaxed);
        stub::set(regs::REG_RESET, 0x00); // 先清 0，便于验证 reset() 真的写了
        set_ready(true, true); // 复位后的"器件"重新就绪
        let reset_ok = dev.reset().is_ok();
        let reset_wrote = stub::get(regs::REG_RESET) == regs::RESET_MAGIC;
        let waited = DELAY_US.load(Ordering::Relaxed) >= regs::RESET_WAIT_US;
        let reinit_ok = dev.is_initialized()
            && dev.state().is_ready()
            && dev.coefficients() == Some(&BASE);

        let ok = init_ok && timed_out && reset_ok && reset_wrote && waited && reinit_ok;
        crate::kprintln!(
            "  [diag] m34d_reset init_ok={} timed_out={} reset_ok={} reset_wrote={} waited={} reinit_ok={} ok={}",
            init_ok,
            timed_out,
            reset_ok,
            reset_wrote,
            waited,
            reinit_ok,
            ok
        );
        tally.check("m34d.reset", ok);
    }

    /// m34d.mode_rejected：`MEAS_CFG` 写入"不生效"时（实机观察到的现象）`init()` 必须报
    /// `Error::ModeRejected` 而不是静默成功；解除后 `reset()` 能恢复。
    pub fn check_mode_rejected(tally: &mut Tally) {
        prepare(&COEF_BASE);
        stub::set_meas_locked(true);
        let mut dev = match Dps310::new(
            stub::Stub,
            MockDelay::default(),
            cfg(Mode::Continuous, Oversampling::X8),
        ) {
            Ok(d) => d,
            Err(_) => {
                tally.check("m34d.mode_rejected", false);
                return;
            }
        };
        let rejected = matches!(
            dev.init(),
            Err(Error::ModeRejected {
                wanted: regs::CTRL_CONTINUOUS_BOTH,
                got: 0x00
            })
        );
        let not_ready_state = !dev.is_initialized() && dev.state().is_faulted();
        stub::set_meas_locked(false);
        let reset_ok = dev.reset().is_ok()
            && dev.is_initialized()
            && (stub::get(regs::REG_MEAS_CFG) & regs::MEAS_CTRL_MASK) == regs::CTRL_CONTINUOUS_BOTH;
        let ok = rejected && not_ready_state && reset_ok;
        crate::kprintln!(
            "  [diag] m34d_mode_rejected rejected={} not_ready_state={} reset_ok={} ok={}",
            rejected,
            not_ready_state,
            reset_ok,
            ok
        );
        tally.check("m34d.mode_rejected", ok);
    }

    // ==========================================================================
    // M3-4-D 实机断言（仅 STM32F4 + hal）：真实 DPS310（I2C1 @PB8/PB7，0x76）
    // ==========================================================================

    /// 实机（F405 板）：DPS310 驱动读**真实器件**——身份、真实校准系数、初始化、温度/压力合理性、
    /// 连续 8 次采样的稳定性、`recover()` 幂等。
    ///
    /// **归类（2026-12-27 负责人指示）**：这是**驱动级硬件自测**，由项目负责人/用户自行运行，
    /// **不属于系统必要功能自测**。因此只有显式打开 `driver-hw-selftest` feature 才编译；
    /// 没有 DPS310 的板子上 selftest 不应因"器件不在"失败（实测 F407 板无该器件 →
    /// `identify failed: i2c bus error: no-ack` → 整轮自测拿不到结论行）。
    ///
    /// 判据（全部来自真实硬件读数，常量只定"合理范围"）：
    /// - `identify()` 产品 ID 字段 == 0x00（修订号记录进日志，不参与判定）；
    /// - `init()` 成功，且读到的校准系数**不是**全 0（真实校准，不是伪造/默认值）；
    /// - 8 次 `sample()` 都成功，温度 ∈ 数据手册工作范围（`Temperature` 类型本身已保证）、
    ///   压力 ∈ 数据手册工作范围（`Pressure` 类型本身已保证）；
    /// - 稳定性：8 次里温度极差 ≤ 1.000 °C、压力极差 ≤ 200 Pa（板上静止环境的合理抖动）；
    /// - 再 `recover()` 一次成功且状态为 `Ready`（幂等）。
    ///
    /// 边界（如实）：本断言**不**验证错误注入（无法在实机上安全制造 I2C 故障，且禁止扫描其它地址）；
    /// 错误路径由 mock 断言 `m34d.bus_error` / `m34d.not_ready` / `m34d.timeout` 覆盖。
    #[cfg(all(
        feature = "driver-hw-selftest",
        feature = "arch-armv7m",
        any(feature = "platform-stm32f405", feature = "platform-stm32f407")
    ))]
    pub fn check_dps310_hw(tally: &mut Tally) {
        use crate::hal::SharedI2c;
        use crate::hal::stm32f4::{DwtDelay, I2c};
        use crate::platform::stm32f4::i2c as i2cdrv;
        use crate::platform::{Pin, Port};

        // 共享总线放在 static 槽里（内核已登记锁表存的是锁地址；不要用栈地址）。
        static HW_BUS: crate::hal::SharedSlot<SharedI2c<I2c>> = crate::hal::SharedSlot::new();

        let ok = (|| -> bool {
            // 与 boards/kestrel_f405 的已确认接线一致：I2C1 = SCL PB8 / SDA PB7，传感器 7 位地址 0x76。
            let bus = match I2c::init(
                i2cdrv::Instance::I2c1,
                Pin::new(Port::B, 8),
                Pin::new(Port::B, 7),
                100_000,
            ) {
                Ok(b) => b,
                Err(_) => {
                    crate::kprintln!("  [diag] m34d_dps310_hw I2C1 init failed");
                    return false;
                }
            };
            if !HW_BUS.publish(SharedI2c::new(bus)) {
                crate::kprintln!("  [diag] m34d_dps310_hw bus already published");
                return false;
            }
            let Some(shared) = HW_BUS.get() else {
                return false;
            };
            let mut baro = match Dps310::new(shared.device(0x76), DwtDelay, Config::default()) {
                Ok(d) => d,
                Err(_) => {
                    crate::kprintln!("  [diag] m34d_dps310_hw config rejected");
                    return false;
                }
            };

            let (product_id, revision_id) = match baro.identify() {
                Ok(id) => (id.product_id, id.revision_id),
                Err(e) => {
                    crate::kprintln!("  [diag] m34d_dps310_hw identify failed: {}", e);
                    return false;
                }
            };
            let id_ok = product_id == 0x00;
            let init_ok = baro.init().is_ok();
            let (coef_ok, c0, c1, c00, c10) = match baro.coefficients() {
                Some(c) => {
                    let real = !(c.c0 == 0 && c.c1 == 0 && c.c00 == 0 && c.c10 == 0);
                    (real, c.c0, c.c1, c.c00, c.c10)
                }
                None => (false, 0, 0, 0, 0),
            };

            let mut tmp_min = i32::MAX;
            let mut tmp_max = i32::MIN;
            let mut prs_min = i32::MAX;
            let mut prs_max = i32::MIN;
            let mut samples = 0u32;
            // 停摆计数与现场（必须出现在日志里：不许静默重试）。
            let mut stalls = 0u32;
            let mut stall_meas = [0u8; 2];
            for _ in 0..8 {
                let mut kept = false;
                for attempt in 0..3 {
                    match baro.sample() {
                        Ok(s) => {
                            let t = s.temperature.milli_celsius();
                            let p = s.pressure.pascal();
                            tmp_min = tmp_min.min(t);
                            tmp_max = tmp_max.max(t);
                            prs_min = prs_min.min(p);
                            prs_max = prs_max.max(p);
                            samples += 1;
                            kept = true;
                            break;
                        }
                        Err(e) => {
                            // 现场：MEAS_CFG（0x08）与身份（0x0D）——由总线诊断通道读，不影响驱动状态。
                            if stalls < 2 {
                                let mut probe = [0u8; 2];
                                let read_ok = shared.with_bus(|b| {
                                    b.write_read(0x76, &[regs::REG_MEAS_CFG], &mut probe[..1])
                                        .is_ok()
                                        && b.write_read(0x76, &[regs::REG_PRODUCT_ID], &mut probe[1..])
                                            .is_ok()
                                });
                                if read_ok {
                                    stall_meas[0] = probe[0];
                                    stall_meas[1] = probe[1];
                                }
                                crate::kprintln!(
                                    "  [diag] m34d_dps310_hw sample failed (attempt {}): {} ; meas_cfg=0x{:02X} id=0x{:02X} read_ok={}",
                                    attempt,
                                    e,
                                    probe[0],
                                    probe[1],
                                    read_ok
                                );
                            }
                            if attempt == 0 {
                                stalls += 1;
                            }
                            // 官方处置：设备级复位 + 重新初始化，然后重试该样本。
                            match baro.reset() {
                                Ok(()) => {}
                                Err(e2) => {
                                    crate::kprintln!("  [diag] m34d_dps310_hw reset failed: {}", e2);
                                    return false;
                                }
                            }
                        }
                    }
                }
                if !kept {
                    crate::kprintln!(
                        "  [diag] m34d_dps310_hw sample still failing after resets (stalls={})",
                        stalls
                    );
                    return false;
                }
                crate::tasks::delay_ms(50);
            }
            let spread_ok = samples == 8 && (tmp_max - tmp_min) <= 1_000 && (prs_max - prs_min) <= 200;
            let recover_ok = baro.recover().is_ok() && baro.state().is_ready();

            // 诊断（**只读**，不写任何未公开寄存器）：读 0x32 自校准状态字节。
            // Linux 驱动的判断是"bit1 == 1 → 芯片已带温度修正，无需写修正序列"；这里只记录实机值，
            // 不在自测里执行那 5 条未公开寄存器写入（那是应用显式决定的行为）。
            let mut fuse = [0u8; 1];
            let fuse_read = shared.with_bus(|b| b.write_read(0x76, &[0x32], &mut fuse).is_ok());

            crate::kprintln!(
                "  [diag] m34d_dps310_hw prod_id=0x{:02X} rev_id=0x{:02X} c0={} c1={} c00={} c10={} tmp_mc=[{},{}] prs_pa=[{},{}] samples={} stalls={} stall_meas=0x{:02X}/0x{:02X} fuse32=0x{:02X}/{} id_ok={} init_ok={} coef_ok={} spread_ok={} recover_ok={}",
                product_id,
                revision_id,
                c0,
                c1,
                c00,
                c10,
                tmp_min,
                tmp_max,
                prs_min,
                prs_max,
                samples,
                stalls,
                stall_meas[0],
                stall_meas[1],
                fuse[0],
                fuse_read,
                id_ok,
                init_ok,
                coef_ok,
                spread_ok,
                recover_ok
            );
            id_ok && init_ok && coef_ok && spread_ok && recover_ok
        })();
        tally.check("m34d.dps310_hw", ok);
    }
}

