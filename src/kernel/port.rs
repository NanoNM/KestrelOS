//! 内核与架构端口之间的唯一契约：**函数指针**，不是类型或寄存器。
//!
//! # 为什么用钩子而不是直接调用 `arch`
//!
//! 依赖方向是 `arch → kernel`：内核不得知道自己跑在什么 CPU 上。但内核有两件事
//! 必须"请求"端口去做：
//!
//! 1. **请求一次重调度**（在安全的异常/陷阱边界真正切换任务）；
//! 2. **进入/退出临界区**（屏蔽/恢复中断）。
//!
//! 若内核直接 `use crate::arch::...`，这个依赖就反了，跨 ISA 复用会立刻失效。
//! 因此改为：**端口在初始化时把自己的函数注册进来**，内核只持有函数指针。
//! 内核代码里因此不出现任何架构标识符，`./run.sh --check` 能机械证明这一点。
//!
//! # 为什么"请求重调度"是惰性的
//!
//! 内核在调度决策点（任务阻塞、让出、唤醒、节拍到达）只需要表达"该重新决策了"。
//! 真正切换必须发生在异常/陷阱上下文的**安全边界**上：
//!
//! - Cortex-M：置 `ICSR.PENDSVSET`，PendSV 会在所有其他中断返回之后再执行；
//! - RISC-V：`ecall` 陷入机器模式陷阱，陷阱处理器完成保存/恢复。
//!
//! 这条"请求 → 边界 → 切换"的纪律，是上下文切换不出错的根本原因。
//! **永远不要在临界区内或中断里直接切换。**
//!
//! # 安装时机
//!
//! 平台初始化（`platform::current::init`）在启动任何任务之前调用 [`install`]。
//! 安装之前内核的调度 API 不可用；`debug_assert` 会让这类顺序错误在开发期
//! 立刻显形，而不是表现为"任务永远不让出"。

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use crate::kernel::percpu::PerCpu;

/// 一次"请在本安全边界重新调度"的请求。
type SwitchHook = fn();

/// 关中断并返回之前的状态（用于嵌套恢复）。
type IrqSaveHook = fn() -> u32;

/// 按保存的状态恢复中断屏蔽。
type IrqRestoreHook = fn(u32);

/// K10 tickless：把节拍定时器改为"`ticks` 拍之后到期"，返回实际覆盖的拍数（0 = 不支持）。
type TickReprogramHook = fn(u32) -> u32;
/// K10 tickless：自上次 reprogram 起已经过的拍数（向下取整，用于被提前唤醒时的补记）。
type TickElapsedHook = fn() -> u32;
/// K10 tickless：恢复 1 拍一周期的常规定时。
type TickRearmHook = fn();

static TICK_REPROGRAM_HOOK: AtomicUsize = AtomicUsize::new(0);
static TICK_ELAPSED_HOOK: AtomicUsize = AtomicUsize::new(0);
static TICK_REARM_HOOK: AtomicUsize = AtomicUsize::new(0);

/// 注册 K10 tickless 的三个可选钩子（端口在启动时调用；未注册 = 不支持 tickless，空闲时照常逐拍节拍）。
pub fn install_tickless(reprogram: TickReprogramHook, elapsed: TickElapsedHook, rearm: TickRearmHook) {
    TICK_ELAPSED_HOOK.store(elapsed as usize, Ordering::Release);
    TICK_REARM_HOOK.store(rearm as usize, Ordering::Release);
    TICK_REPROGRAM_HOOK.store(reprogram as usize, Ordering::Release);
}

/// 端口是否支持 tickless（三个钩子都已注册）。
#[inline]
pub fn tickless_installed() -> bool {
    TICK_REPROGRAM_HOOK.load(Ordering::Acquire) != 0
}

/// 请端口把节拍定时器改成"`ticks` 拍后到期"。`None` = 不支持或参数被拒。
#[inline]
pub fn tick_reprogram(ticks: u32) -> Option<u32> {
    let h = TICK_REPROGRAM_HOOK.load(Ordering::Acquire);
    if h == 0 {
        return None;
    }
    // SAFETY: 地址只来自 `install_tickless` 存入的同签名函数指针。
    let f: TickReprogramHook = unsafe { core::mem::transmute::<usize, TickReprogramHook>(h) };
    let n = f(ticks);
    if n == 0 { None } else { Some(n) }
}

/// 自上次 reprogram 起已经过的拍数（未安装钩子时返回 0）。
#[inline]
pub fn tick_elapsed() -> u32 {
    let h = TICK_ELAPSED_HOOK.load(Ordering::Acquire);
    if h == 0 {
        return 0;
    }
    // SAFETY: 同 `tick_reprogram`。
    let f: TickElapsedHook = unsafe { core::mem::transmute::<usize, TickElapsedHook>(h) };
    f()
}

/// 恢复常规逐拍节拍（未安装钩子时无操作）。
#[inline]
pub fn tick_rearm() {
    let h = TICK_REARM_HOOK.load(Ordering::Acquire);
    if h == 0 {
        return;
    }
    // SAFETY: 同 `tick_reprogram`。
    let f: TickRearmHook = unsafe { core::mem::transmute::<usize, TickRearmHook>(h) };
    f();
}

static SWITCH_HOOK: AtomicUsize = AtomicUsize::new(0);
static IRQ_SAVE_HOOK: AtomicUsize = AtomicUsize::new(0);
static IRQ_RESTORE_HOOK: AtomicUsize = AtomicUsize::new(0);

/// 由端口在启动阶段注册三个钩子。
///
/// # 参数
///
/// - `switch`：请求切换。**不允许**在其中直接切换（见模块文档）；
/// - `irq_save`：关中断并返回"之前是否已屏蔽"之类的令牌；
/// - `irq_restore`：按令牌恢复。必须与 `irq_save` 成对，能被嵌套调用。
///
/// # 为什么允许重复安装
///
/// 同一份代码在多平台热身/自测时可能重复初始化。**后装覆盖先装**是这里唯一的
/// 语义：钩子只是"当前端口的实现"，不是资源。重复安装不会泄漏，也不会让旧钩子
/// 继续被调用。
pub fn install(switch: SwitchHook, irq_save: IrqSaveHook, irq_restore: IrqRestoreHook) {
    IRQ_RESTORE_HOOK.store(irq_restore as usize, Ordering::Release);
    IRQ_SAVE_HOOK.store(irq_save as usize, Ordering::Release);
    SWITCH_HOOK.store(switch as usize, Ordering::Release);
}

/// 端口是否已注册钩子。
#[inline]
pub fn is_installed() -> bool {
    SWITCH_HOOK.load(Ordering::Acquire) != 0
}

/// 当前嵌套临界区深度。只有最外层退出时才允许真正请求切换。
///
/// # 为什么用普通存取（RT-02.4）
///
/// 读写都发生在**中断已屏蔽**的区段里（`save_fn()` 先屏蔽、再改深度；退出时先减深度、
/// 再恢复屏蔽），单核上因此不存在并发写者。原来用 `fetch_add/fetch_sub/swap` 是为了
/// "绝不写错"的保险，但每一次都是一条 `ldrex/strex`（H743 无 D-Cache 时几十到上百周期），
/// 而临界区是节拍与切换路径上最热的入口。改成普通读-算-写后语义完全不变，
/// 唯一约束是：**不得在未屏蔽中断时修改深度**（本模块内所有调用点都满足）。
static CRITICAL_DEPTH: PerCpu<AtomicU32> = PerCpu::new(AtomicU32::new(0));

/// 在临界区内被请求、尚未提交给端口的切换。
static SWITCH_PENDING: PerCpu<AtomicBool> = PerCpu::new(AtomicBool::new(false));

/// 直接调用端口注册的切换钩子（不做延迟）。
fn invoke_switch_hook() {
    let hook = SWITCH_HOOK.load(Ordering::Relaxed);
    if hook == 0 {
        // 启动早期（尚未安装端口）不切换：此时还不存在第二个任务。
        // 用 debug 断言把"忘了装钩子"变成开发期可见的错误。
        debug_assert!(false, "{}", crate::text::ASSERT_PORT_NOT_INSTALLED);
        return;
    }
    // SAFETY: 该地址只可能来自 `install` 存入的 `SwitchHook`（同一进程内）。
    let f: SwitchHook = unsafe { core::mem::transmute::<usize, SwitchHook>(hook) };
    f();
}

/// 请求一次重新调度。
///
/// 可以从中断或任务上下文调用，也可以在"刚刚唤醒了更高优先级任务"之后调用。
/// 重复调用必须是无害的（惰性请求语义），各端口自行保证。
///
/// # 临界区内的调用会被延迟
///
/// 若当前正处于 [`critical`] 之内（包括嵌套调用），本函数只记录一个待处理标志，
/// 等**最外层**临界区恢复中断之后再真正调用端口钩子。原因：
///
/// - 上下文切换绝不能发生在中断被屏蔽的状态下，否则新任务会继承屏蔽状态；
/// - RISC-V 的切换钩子是 `ecall`（同步陷入陷阱），在屏蔽中断的临界区里陷入会
///   让后续任务在 `MIE = 0` 下运行 —— 表现为"一切正常，但定时器再也不触发"。
#[inline]
pub fn request_switch() {
    if CRITICAL_DEPTH.get().load(Ordering::Relaxed) > 0 {
        SWITCH_PENDING.get().store(true, Ordering::Relaxed);
        return;
    }
    invoke_switch_hook();
}

/// 进入临界区：屏蔽中断，执行 `f`，退出时恢复之前的中断状态。
///
/// # 为什么临界区要"保存并恢复"而不是"无条件开中断"
///
/// 嵌套临界区在调度器里很常见（队列操作里唤醒任务，唤醒里改就绪位图）。
/// 若退出时无条件 `enable()`，内层退出就会把外层仍需要的屏蔽提前打开 —— 表现为
/// 极少见的竞态。令牌化恢复是零成本的正确做法。
///
/// # 边界
///
/// 临界区必须短、必须有界、不得调用未知时长的代码（尤其不得打印）。
/// 当前取值：改几个原子量、往固定环形缓冲拷一条消息。**没有循环等待**。
#[inline]
pub fn critical<T>(f: impl FnOnce() -> T) -> T {
    let save = IRQ_SAVE_HOOK.load(Ordering::Relaxed);
    let restore = IRQ_RESTORE_HOOK.load(Ordering::Relaxed);
    if save == 0 || restore == 0 {
        debug_assert!(false, "{}", crate::text::ASSERT_PORT_NOT_INSTALLED);
        return f();
    }
    // SAFETY: 地址来自 `install` 存入的同签名函数指针。
    let save_fn: IrqSaveHook = unsafe { core::mem::transmute::<usize, IrqSaveHook>(save) };
    let restore_fn: IrqRestoreHook =
        unsafe { core::mem::transmute::<usize, IrqRestoreHook>(restore) };
    // 嵌套安全的关键：只有**最外层**临界区负责保存并恢复中断状态。
    //
    // 早期实现每一层都保存/恢复自己的令牌：内层 `irq_save()` 返回的是"已被屏蔽"的
    // 状态，内层退出时 `irq_restore()` 却把它当成"之前未屏蔽"，于是提前开了中断 ——
    // 外层仍在修改多字段调度状态，恰好被节拍中断打断就会破坏不变式。现在内层只
    // 增减深度，不碰中断寄存器；从中断里调用 `critical` 时 `save_fn()` 读到的本来就是
    // 屏蔽态，忽略其令牌也是正确的。
    let token = save_fn();
    let depth_cell = CRITICAL_DEPTH.get();
    let prev_depth = depth_cell.load(Ordering::Relaxed);
    depth_cell.store(prev_depth + 1, Ordering::Relaxed);
    let result = f();
    let depth = depth_cell.load(Ordering::Relaxed) - 1;
    depth_cell.store(depth, Ordering::Relaxed);
    if prev_depth == 0 {
        restore_fn(token);
        if depth == 0 && SWITCH_PENDING.get().load(Ordering::Relaxed) {
            // 最外层临界区已退出、中断已恢复：此刻才是安全的切换点。
            SWITCH_PENDING.get().store(false, Ordering::Relaxed);
            invoke_switch_hook();
        }
    }
    result
}

// ---------------------------------------------------------------------------
// M2-05/M2-09：上下文判别与任务退出钩子（仍是"函数指针契约"，内核不认识实现者）
// ---------------------------------------------------------------------------

/// 上下文判别钩子：`true` = 当前在中断/异常上下文。
type InIsrHook = fn() -> bool;
/// 任务退出钩子：任务 `index` 已退役（不会再被调度、栈不再有效）之后调用。
type TaskExitHook = fn(usize);

static IN_ISR_HOOK: AtomicUsize = AtomicUsize::new(0);
static TASK_EXIT_HOOK: AtomicUsize = AtomicUsize::new(0);

/// 由架构端口在初始化阶段注册"当前是否在 ISR"的判别函数；后装覆盖先装。
/// 未注册时 [`in_isr`] 返回 `false`（RISC-V 端口当前不注册，行为不变）。
pub fn install_in_isr(hook: InIsrHook) {
    IN_ISR_HOOK.store(hook as usize, Ordering::Release);
}

/// 当前是否在中断上下文。任务上下文与未注册时返回 `false`。
#[inline]
pub fn in_isr() -> bool {
    let h = IN_ISR_HOOK.load(Ordering::Acquire);
    if h == 0 {
        return false;
    }
    // SAFETY: 地址只来自 `install_in_isr` 存入的同签名函数指针。
    let f: InIsrHook = unsafe { core::mem::transmute::<usize, InIsrHook>(h) };
    f()
}

/// 注册"任务退出钩子"（M2-09 资源回收用）。内核在任务**退役之后、槽位可能被复用之前**
/// 调用它；后装覆盖先装。
///
/// 契约（钩子实现者必须遵守）：
/// - 在 `port::critical` 临界区内、**中断屏蔽**状态下调用：可运行在线程模式（任务自退出）
///   或 Handler 模式（`SVC`/`MemManage` 里的退出路径）；
/// - **不得阻塞、不得加锁、不得调用内核阻塞 API、不得打印**；只做有界寄存器写与原子操作
///   （外设寄存器写、清占用位），总耗时有界；
/// - 必须可重入/幂等（同一任务可能因故障路径被重复请求退出）；
/// - 钩子无返回值：失败无处上报，应尽力而不 panic。
pub fn install_task_exit(hook: TaskExitHook) {
    TASK_EXIT_HOOK.store(hook as usize, Ordering::Release);
}

/// 内核内部：通知端口某任务已退役。未安装钩子时无操作。
#[inline]
pub fn task_exit(index: usize) {
    let h = TASK_EXIT_HOOK.load(Ordering::Acquire);
    if h == 0 {
        return;
    }
    // SAFETY: 地址只来自 `install_task_exit` 存入的同签名函数指针。
    let f: TaskExitHook = unsafe { core::mem::transmute::<usize, TaskExitHook>(h) };
    f(index);
}

/// 是否已安装任务退出钩子（诊断）。
#[inline]
pub fn task_exit_installed() -> bool {
    TASK_EXIT_HOOK.load(Ordering::Acquire) != 0
}
