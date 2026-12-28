//! 固定优先级抢占式调度器（M5）。
//!
//! # 职责边界
//!
//! 本模块**只做决策**：维护任务状态、就绪位图、阻塞/超时记账，回答"下一个该跑谁"。
//! 它不碰任何寄存器、不知道栈指针长什么样。上下文句柄对内核是不透明的整数。
//! 真正的保存/恢复在架构端口里；两者之间只通过
//! [`on_context_saved`] → 返回下一个上下文 这一对接口交互。
//!
//! # 调度模型
//!
//! - **单核**、**固定优先级**、**可抢占**：数值越大优先级越高；
//! - **就绪位图**（`u32`，最多 32 个任务，[`MAX_TASKS`] 取 19，见 [`crate::kernel::sched::MAX_TASKS`]）：
//!   选择最高优先级就绪任务的时间复杂度是 O(N)（N ≤ 19），常数上界、无堆、无递归；
//! - **运行中的任务不在就绪位图里**：`READY` 只记录"可运行但没在跑"的任务。
//!   这是本实现最重要的不变式，所有状态迁移都应围绕它检查；
//! - **同优先级时间片轮转**是可选的（[`crate::kernel::task::DEFAULT_TIME_SLICE`]）：
//!   时间片耗尽只会把 CPU 让给**同优先级**的其他就绪任务；若没有同优先级竞争者，
//!   当前任务继续运行，不做无谓切换；
//! - **更高优先级就绪 ⇒ 立即抢占**：无论它是被节拍超时唤醒的，还是被队列/显式
//!   [`wake`] 唤醒的。
//!
//! # 什么时候会"请求切换"
//!
//! | 事件 | 谁调用 | 动作 |
//! | --- | --- | --- |
//! | 节拍到达 | 架构端口的 SysTick/timer 中断 | [`on_tick`] 记账；由端口决定是否切换 |
//! | 任务主动阻塞/让出 | `block_current` / [`yield_now`] | 标状态后经端口钩子请求切换 |
//! | 唤醒（任务或 ISR） | [`wake`] / `wake_highest_waiter` | 置就绪位；若比当前高则请求切换 |
//!
//! 端口钩子见 [`crate::kernel::port`]。内核从不直接切换：它只请求在异常/陷阱
//! 边界切换（Cortex-M 是挂起 PendSV，RISC-V 是陷入陷阱），这样"保存现场"永远
//! 发生在一个干净、完整、与调用栈无关的边界上。
//!
//! # 优先级的两条硬规则
//!
//! 1. **高优先级就绪任务不容忍低优先级任务继续运行**。因此从 ISR 唤醒高优先级
//!    任务会（在 ISR 返回时）立刻切换到它，而不等到下一个 tick。
//! 2. **时间片不是抢占**。高优先级任务即使时间片耗尽，也不会被低优先级任务抢走；
//!    它只会在同优先级的同伴之间轮转。
//!
//! # 已知边界
//!
//! - 没有优先级继承/天花板：互斥锁尚未引入，优先级反转问题留待引入锁时一起设计
//!   （见交接文档 §13.4）。IPC 队列本身不持锁运行用户代码，不存在反转路径；
//! - 没有 `Suspended` 状态与任务退出：静态任务生命周期贯穿整个固件。

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use crate::kernel::percpu::PerCpu;
use crate::kernel::port;
use crate::kernel::task::{Task, TaskState, TaskTable, WaitKind, WakeReason};
use crate::kernel::time;

/// 最大任务数（含空闲任务）。`u32` 位图最多表示 32 个。
///
/// 取 12：自测套件需要 8 个调度/IPC 任务 + 4 个同步原语任务同时驻留；每个任务默认
/// 2 KiB（ARM）/4 KiB（RV32）静态栈，总计几十 KiB，对 QEMU 与普通 MCU 都可接受。
/// 这个数字直接影响 RAM 占用，产品化时应按实际栈水位重新定值。
pub const MAX_TASKS: usize = 19;

/// 位图宽度检查：超过 32 个任务就必须换 `u64`/`[u32; N]`，这里在编译期钉死。
const _: () = assert!(MAX_TASKS <= 32);

/// 全局任务表。槽位由 [`register`] 在启动阶段填充。
static TASKS: PerCpu<TaskTable<MAX_TASKS>> = PerCpu::new(TaskTable::empty());

/// 就绪位图：bit i 置位 ⇔ 任务 i 处于 `Ready` 且可以被选中。
/// **正在运行的任务对应的位必须为 0。**
///
/// # 为什么用普通存取而不是原子读改写（RT-02.4）
///
/// 位图的**写者全部在临界区（`port::critical`）内**——`register`、`block_current`、
/// `on_tick`、`wake*`、`terminate`、`on_context_saved` 无一例外；本内核也只有一个核。
/// 因此写侧不需要 `fetch_or/fetch_and` 的独占语义：一次普通"读-算-写"就足够，
/// 每次省掉一条 `ldrex/strex`（H743 无 D-Cache 时值几十到上百周期）。
/// 读者（[`highest_ready_priority`]、[`ready_mask`]、[`pick_next`]）可能不屏蔽中断，但
/// 32 位对齐单字读在 ARMv7-M 上是原子的，读到的只会是"某一次写之前/之后"的完整值。
///
/// **约束**：新增写者必须要么在临界区内，要么先确认没有并发写者。
static READY: PerCpu<AtomicU32> = PerCpu::new(AtomicU32::new(0));

// ---------------------------------------------------------------------------
// RT-02.4：**就绪任务的优先级索引**（让"最高就绪优先级"从 O(就绪任务数) 变成 O(1)）
// ---------------------------------------------------------------------------
//
// # 为什么
//
// `highest_ready_priority()` 原来要遍历 `READY` 的每一位、逐个读 TCB 的 `effective_priority`。
// 自测/soak 场景里同时就绪的任务有 5–10 个，这一步在节拍路径（`on_tick` 阶段 4 的临界区）
// 与 `should_preempt()` 里都要走；实测它是**最长临界区**（`sched_prio_check` ≈ 610–830 周期，
// 静默窗口 `irq_off_max` = 16 µs）的主要部分，而它其实只是"问一句有没有更高优先级的就绪者"。
//
// # 结构
//
// - `counts[p]`：有效优先级恰好为 `p` 的**就绪**任务个数（`READY` 位图里置位的那些）；
// - `mask[w]`：第 `w` 个 32 位字里，bit `b` 置位 ⇔ `counts[32w+b] > 0`。
//
// 于是"最高就绪优先级"= 从高位字往低位字找第一个非零字、取最高置位位 → 最多 8 次 load。
// 优先级是 `u8`（0..=255），所以 256 个计数 + 8 个字覆盖全部取值，没有"优先级范围"限制。
//
// # 一致性（谁维护它）
//
// 维护点与 `READY` 位图的写者**完全重合**——全部在临界区内：
// - `set_ready_bit` / `clear_ready_bit` 在置位/清位成功时同步加/减计数并更新 `mask`；
// - 有效优先级发生变化（优先级继承重算、`set_priority`）后由 `rebuild_ready_prio()` 全量重建。
//
// 读侧（`highest_ready_priority`）不屏蔽中断：读到的是"某一次写之前/之后"的 32 位字快照，
// 与原来直接读 `READY` 的容忍度相同（偏高的结果最多导致一次多余的重新调度请求，偏低的
// 情况不会发生：位图/计数/掩码的更新都在同一临界区内完成，单核上写后立刻对读者可见）。
struct ReadyPrio {
    counts: core::cell::UnsafeCell<[u16; 256]>,
    /// 非空字位图：bit w 置位 ⇔ `mask[w] != 0`。`highest_ready_priority` 先取它再取对应的
    /// `mask[w]`，一共只需 2 次 load（否则从 w=7 往下数到 w=0 要 8 次，而实际优先级几乎
    /// 都在 0..=31 ⇒ 前 7 次全是空读，反而比旧的全扫描更慢 —— 实测 `ctx_pick_next` 因此
    /// 由 384 涨到 542 周期）。
    words: AtomicU32,
    mask: [AtomicU32; 8],
}
// SAFETY: 写者全在临界区内（见上），读侧只做 32 位对齐原子读。
unsafe impl Sync for ReadyPrio {}

impl ReadyPrio {
    const NEW: Self = Self {
        counts: core::cell::UnsafeCell::new([0u16; 256]),
        words: AtomicU32::new(0),
        mask: [const { AtomicU32::new(0) }; 8],
    };
}

static READY_PRIO: ReadyPrio = ReadyPrio::NEW;

/// 就绪任务里把优先级 `p` 的计数 +1（必须在临界区内、且该任务此前不在就绪位图里）。
#[inline]
fn ready_prio_add(p: u8) {
    let i = p as usize;
    // SAFETY: 写者唯一且在临界区内（见 `ReadyPrio` 的一致性说明）。
    unsafe {
        let c = &mut *READY_PRIO.counts.get();
        c[i] = c[i].saturating_add(1);
    }
    let w = i >> 5;
    let b = 1u32 << (i & 31);
    let m = &READY_PRIO.mask[w];
    m.store(m.load(Ordering::Relaxed) | b, Ordering::Relaxed);
    let wm = &READY_PRIO.words;
    wm.store(wm.load(Ordering::Relaxed) | (1u32 << w), Ordering::Relaxed);
}

/// 就绪任务里把优先级 `p` 的计数 -1；减到 0 时清掉 `mask` 里对应的位。
#[inline]
fn ready_prio_remove(p: u8) {
    let i = p as usize;
    // SAFETY: 同 `ready_prio_add`。
    let left = unsafe {
        let c = &mut *READY_PRIO.counts.get();
        c[i] = c[i].saturating_sub(1);
        c[i]
    };
    if left == 0 {
        let w = i >> 5;
        let b = 1u32 << (i & 31);
        let m = &READY_PRIO.mask[w];
        let new = m.load(Ordering::Relaxed) & !b;
        m.store(new, Ordering::Relaxed);
        if new == 0 {
            let wm = &READY_PRIO.words;
            wm.store(wm.load(Ordering::Relaxed) & !(1u32 << w), Ordering::Relaxed);
        }
    }
}

/// 按当前 `READY` 位图与各任务的有效优先级**全量重建**优先级索引。
///
/// 只在"有效优先级发生变化"的路径上调用（优先级继承重算、`set_priority`），不在节拍常驻路径上。
fn rebuild_ready_prio() {
    // SAFETY: 写者唯一且在临界区内。
    unsafe {
        let c = &mut *READY_PRIO.counts.get();
        c.fill(0);
    }
    for w in READY_PRIO.mask.iter() {
        w.store(0, Ordering::Relaxed);
    }
    READY_PRIO.words.store(0, Ordering::Relaxed);
    let mut pending = READY.get().load(Ordering::Acquire);
    while pending != 0 {
        let i = pending.trailing_zeros() as usize;
        pending &= pending - 1;
        ready_prio_add(priority_of(i));
    }
}


/// RT-02：**有限超时等待者位图**。bit i 置位 ⇔ 任务 i 以有限 `wake_tick` 阻塞着。
///
/// 它让节拍路径不必再"遍历全部 19 个槽位"：绝大多数拍里只有 1–3 个任务带超时，
/// 位图迭代只碰这些位。置位在 [`block_current`]（与 `set_wait` 同一个临界区），
/// 清位在每个唤醒/退出/终止路径（见 [`clear_timeout_bit`]）。位图只作**剪枝**用：
/// 扫描时仍会复核 `Blocked && deadline != 0`，所以位图偏多不会错，只多扫一遍。
///
/// 写者同样全部在临界区内（见 `set_timeout_bit` 的说明），因此也用普通存取。
static TIMED_MASK: PerCpu<AtomicU32> = PerCpu::new(AtomicU32::new(0));

/// RT-02.4：**因互斥锁而阻塞**的任务位图（bit i = 任务 i 以 `WaitKind::Mutex` 阻塞着）。
///
/// 用途只有一个：让 [`recompute_effective_priorities`]（O(N²) 的继承重算）在"没有任何互斥锁
/// 等待者、也没有任何任务被提升过"时**立刻返回**。这是节拍/唤醒路径上最长的一段临界区
/// （实测一次 `Semaphore::give` 唤醒会把最长临界区拉到 ~62 µs），而绝大多数系统状态里
/// 根本不存在锁竞争 —— 快速路径只花一次 load。
static MUTEX_WAIT_MASK: PerCpu<AtomicU32> = PerCpu::new(AtomicU32::new(0));

/// RT-02.4：当前有效优先级高于基础优先级的任务位图（优先级继承生效者的集合）。
///
/// 由 [`recompute_effective_priorities`] 在慢路径末尾算出。与 `MUTEX_WAIT_MASK` 一起构成
/// 快速路径判据：两者都为 0 时，"全部任务的有效优先级 == 基础优先级"是不变式，无需重算。
static ELEVATED_MASK: PerCpu<AtomicU32> = PerCpu::new(AtomicU32::new(0));

#[inline]
fn set_mutex_wait_bit(index: usize) {
    let m = MUTEX_WAIT_MASK.get();
    m.store(m.load(Ordering::Relaxed) | (1u32 << index), Ordering::Relaxed);
}

#[inline]
fn clear_mutex_wait_bit(index: usize) {
    let m = MUTEX_WAIT_MASK.get();
    m.store(m.load(Ordering::Relaxed) & !(1u32 << index), Ordering::Relaxed);
}

/// 诊断：当前有多少个任务因互斥锁阻塞（RT-02.4 审计/断言用）。
#[inline]
pub fn mutex_waiters() -> u32 {
    MUTEX_WAIT_MASK.get().load(Ordering::Relaxed).count_ones()
}

/// 诊断：当前有多少任务带优先级继承提升（RT-02.4 审计/断言用）。
#[inline]
pub fn elevated_tasks() -> u32 {
    ELEVATED_MASK.get().load(Ordering::Relaxed).count_ones()
}

#[inline]
fn set_timeout_bit(index: usize) {
    let m = TIMED_MASK.get();
    m.store(m.load(Ordering::Relaxed) | (1u32 << index), Ordering::Relaxed);
}

#[inline]
fn clear_timeout_bit(index: usize) {
    let m = TIMED_MASK.get();
    m.store(m.load(Ordering::Relaxed) & !(1u32 << index), Ordering::Relaxed);
}

/// 当前运行任务的下标。启动前为 0，启动时由 [`start_first`] 重新选定。
static CURRENT: PerCpu<AtomicUsize> = PerCpu::new(AtomicUsize::new(0));

/// 已注册的任务数。
static COUNT: PerCpu<AtomicUsize> = PerCpu::new(AtomicUsize::new(0));

/// K12：启用了每任务栈底护栏的任务个数。
static GUARDED_TASKS: PerCpu<AtomicUsize> = PerCpu::new(AtomicUsize::new(0));

/// 空闲任务的下标（`usize::MAX` = 尚未登记）。[`terminate`] 拒绝终止它：空闲任务被删掉后，
/// 一旦所有任务都阻塞就再也没有可运行者（调度器选不出任何就绪任务，系统停摆）。
static IDLE_INDEX: PerCpu<AtomicUsize> = PerCpu::new(AtomicUsize::new(usize::MAX));

/// K15（节拍热路径减负）：**已知最早的有限超时截止 tick**（0 = 当前没有任何有限超时等待）。
///
/// 它只是一个**保守下界**缓存：`on_tick` 每拍先看 `now` 是否已到它；没到就跳过对全部槽位的
/// 超时扫描。任何可能让真实最早截止变早的事件（`block_current` 带有限超时）都会用
/// [`note_timeout`] 把它取 min；而事件唤醒/删除任务只会让真实值**变晚**——这时缓存偏早，
/// 最多多触发一次扫描，扫描完由 [`recompute_earliest_timeout`] 校准，不会漏唤醒。
static EARLIEST_TIMEOUT: AtomicU32 = AtomicU32::new(0);

/// 是否已经选定过"第一个运行的任务"。启动早期（仅注册、还没开始调度）为 false。
static STARTED: AtomicBool = AtomicBool::new(false);

// ---------------------------------------------------------------------------
// 小工具
// ---------------------------------------------------------------------------

/// 截止时间是否已到（回绕安全）。`deadline == 0` 表示无限等待，永不到期。
///
/// 语义与 [`crate::kernel::time::elapsed_ticks`] 相同：只要等待区间远小于
/// `2^31` 个 tick（200 Hz 下约 124 天），`wrapping_sub` 的符号位判断就正确。
#[inline]
pub fn deadline_reached(now: u32, deadline: u32) -> bool {
    deadline != 0 && now.wrapping_sub(deadline) < 0x8000_0000
}

#[inline]
fn set_ready_bit(index: usize) {
    let m = READY.get();
    let old = m.load(Ordering::Relaxed);
    let bit = 1u32 << index;
    if old & bit == 0 {
        m.store(old | bit, Ordering::Release);
        // 只有真的从 0→1 才计数（幂等：重复置位不会把优先级索引算重）。
        ready_prio_add(priority_of(index));
    }
}

#[inline]
fn clear_ready_bit(index: usize) {
    let m = READY.get();
    let old = m.load(Ordering::Relaxed);
    let bit = 1u32 << index;
    if old & bit != 0 {
        m.store(old & !bit, Ordering::Release);
        ready_prio_remove(priority_of(index));
    }
}

/// 读取任务 `index` 的**有效**优先级（含优先级继承提升）；不存在的槽返回 0。
///
/// 调度器内部所有比较都必须用有效优先级，否则优先级继承不会生效 —— 这是本模块
/// 最容易写错、也最难在日志里看出来的地方。
#[inline]
fn priority_of(index: usize) -> u8 {
    TASKS.get()
        .get(index)
        .map(|t| t.effective_priority())
        .unwrap_or(0)
}

/// 就绪位图里当前最高优先级。空位图返回 `None`。
///
/// RT-02.4：走 [`READY_PRIO`] 优先级索引（**2 次 32 位 load**：先取"非空字位图"，再取该字的
/// 位掩码），不再遍历就绪任务、不再逐个读 TCB —— 这是节拍路径 `on_tick` 阶段 4 临界区与
/// `should_preempt()` 的主体。
pub fn highest_ready_priority() -> Option<u8> {
    let words = READY_PRIO.words.load(Ordering::Relaxed);
    if words == 0 {
        return None;
    }
    let w = 31 - words.leading_zeros() as usize;
    let m = READY_PRIO.mask[w].load(Ordering::Relaxed);
    if m == 0 {
        // 索引自相矛盾的极端情况（不应发生）：退化为逐字扫描，不返回错误答案。
        let mut k = READY_PRIO.mask.len();
        while k > 0 {
            k -= 1;
            let mm = READY_PRIO.mask[k].load(Ordering::Relaxed);
            if mm != 0 {
                return Some((k as u8) * 32 + (31 - mm.leading_zeros() as u8));
            }
        }
        return None;
    }
    Some((w as u8) * 32 + (31 - m.leading_zeros() as u8))
}

// ---------------------------------------------------------------------------
// 注册与启动
// ---------------------------------------------------------------------------

/// 把一个任务注册为就绪态。
///
/// 允许两种安装方式（K5 起）：
///
/// 1. **追加**：`index == COUNT`（从 0 开始连续注册，启动阶段与首次 `task_create`）；
/// 2. **复用**：`index < COUNT` 且该槽位的 TCB 已**退役**（`Task::is_retired`）——
///    调用 [`TaskTable::replace_at`] 就地把新 TCB 写进旧槽位，`COUNT` 不变。
///
/// 返回 `false` 表示越界、留了空洞、试图覆盖在役任务，或追加时槽位已被占用。注册期间
/// 屏蔽中断：SysTick 在此阶段已经运行，必须避免中断看到"位图已置位但状态还是 Dormant"
/// 的中间态。新任务若比当前运行任务优先级更高，临界区退出时立即被抢占（`xTaskCreate`
/// 的抢占语义）。
pub fn register(index: usize, task: Task) -> bool {
    port::critical(|| {
        let count = COUNT.get().load(Ordering::Acquire);
        if index > count {
            return false;
        }
        task.mark_ready();
        if index == count {
            // 先写状态、再置位图：任何看到位图置位的调度决策都能看到 Ready 状态。
            if !TASKS.get().install_at(index, task) {
                return false;
            }
            COUNT.get().store(index + 1, Ordering::Release);
        } else {
            // 槽位复用：replace_at 内部只接受已退役的 TCB（在役任务返回 false）。
            if !TASKS.get().replace_at(index, task) {
                return false;
            }
        }
        set_ready_bit(index);
        // 新就绪任务优先级高于当前运行任务 ⇒ 立即抢占（与唤醒路径同一判据）。
        if should_preempt() {
            port::request_switch();
        }
        true
    })
}

/// 为新建任务挑一个槽位下标（K5）：优先复用**已退役**的槽位（下标最小者），否则
/// 追加到 `COUNT`；任务表满（`COUNT == MAX_TASKS` 且无退役槽位）返回 `None`。
///
/// 跳过 `CURRENT`：正在 CPU 上执行的那个任务即使已标记退役，也要等它真正被换下
/// （切换发生在下一个异常/陷阱边界）之后才能回收。本函数与随后的 [`register`] 都应在
/// 同一个临界区内调用（`tasks::task_create` 就是这样做的），以免两个创建者选中同一槽位。
pub fn vacant_slot() -> Option<usize> {
    port::critical(|| {
        let count = COUNT.get().load(Ordering::Acquire);
        let cur = CURRENT.get().load(Ordering::Acquire);
        let mut i = 0;
        while i < count {
            if i != cur
                && let Some(t) = TASKS.get().get(i)
                && t.is_retired()
            {
                return Some(i);
            }
            i += 1;
        }
        if count < MAX_TASKS { Some(count) } else { None }
    })
}

/// 已注册的任务数。
#[inline]
pub fn task_count() -> usize {
    COUNT.get().load(Ordering::Acquire)
}

/// 任务表容量（编译期上限）。
#[inline]
pub fn capacity() -> usize {
    MAX_TASKS
}

/// 当前运行任务的槽位下标。
#[inline]
pub fn current_index() -> usize {
    CURRENT.get().load(Ordering::Acquire)
}

/// 取当前任务的 TCB。
pub fn current_task() -> Option<&'static Task> {
    TASKS.get().get(current_index())
}

/// 取第 `index` 个任务的 TCB。
pub fn task_at(index: usize) -> Option<&'static Task> {
    TASKS.get().get(index)
}

/// 槽位下标 → 调试名字。
pub fn task_name(index: usize) -> Option<&'static str> {
    TASKS.get().get(index).map(|t| t.name())
}

/// 当前就绪位图（诊断用）。
pub fn ready_mask() -> u32 {
    READY.get().load(Ordering::Acquire)
}

/// 调度器是否已经选定首个任务。
#[inline]
pub fn is_started() -> bool {
    STARTED.load(Ordering::Acquire)
}

/// 从就绪位图中选出下一个运行的任务：最高优先级优先；同优先级按 `prev` 之后
/// 的循环顺序挑第一个（轮转）。
///
/// # RT-02（P1-1）：改成**位图迭代**，不再扫全表
///
/// 旧实现从 `prev+1` 起循环 `count` 次，每次算 `(prev + offset) % count`（32 位软件除法）
/// 再做一次位图测试；H743 无 Cache 实测 `on_context_saved` 每次 1618 周期，循环占大头。
/// 新实现把就绪位图按 `prev` 切成两段（`hi` = `prev+1..` 的位，`lo` = `..prev` 的位），
/// 用 `trailing_zeros` 只迭代**置位的位**：没有除法、不碰未就绪的槽位，轮转顺序与旧实现
/// 逐位一致（先 `hi` 升序、再 `lo` 升序），同优先级仍是"先遇到的赢"。
///
/// 优先级比较照旧逐个读 `effective_priority`：优先级继承会改变它，不能缓存成静态排序。
///
/// 返回 `None` 表示没有可运行任务（正常运行时不可能：空闲任务永远就绪）。
fn pick_next(prev: usize) -> Option<usize> {
    let mask = READY.get().load(Ordering::Acquire);
    if mask == 0 {
        return None;
    }
    let count = COUNT.get().load(Ordering::Acquire);
    if count == 0 {
        return None;
    }
    // RT-02.4：最高就绪优先级从优先级索引直接取（O(1)），然后在位图里按"从 `prev+1` 起轮转"
    // 的顺序找**第一个**处于该优先级的任务 —— 不再对每个就绪任务做 `best` 比较。
    // 语义与旧实现逐位一致：最高优先级里先遇到的赢（先 `hi` 升序、再 `lo` 升序）。
    //
    // 实测备注（rt-profile）：这条路径的耗时 384（旧全扫描）→ 542（8 字掩码版）→ 443（加了
    // "非空字位图"字后）。也就是说在"就绪任务不多"的典型场景里，索引版并不比全扫描快；
    // 它保留是因为它的收益在别处（`on_tick` 阶段 4 与 `should_preempt` 的
    // `highest_ready_priority()`：`sched_prio_check` 612→536 周期），并且它对"就绪任务多"
    // 的场景是 O(1)。`ctx_pick_next` 若有需要可以回退成全扫描，不影响正确性。
    let maxp = highest_ready_priority()?;
    let start = prev + 1;
    let (hi, lo) = if start < 32 {
        let lower = mask & ((1u32 << start) - 1);
        (mask & !((1u32 << start) - 1), lower)
    } else {
        (0u32, mask)
    };
    for part in [hi, lo] {
        let mut m = part;
        while m != 0 {
            let i = m.trailing_zeros() as usize;
            m &= m - 1;
            if i >= count {
                continue;
            }
            let Some(t) = TASKS.get().get(i) else { continue };
            if t.effective_priority() == maxp {
                return Some(i);
            }
        }
    }
    // 兜底（索引与位图不一致时才可能走到，正常不应发生）：退化为逐任务全扫描，仍保证
    // 选出"最高优先级、同优先级先遇到"的任务，而不是返回 `None` 让调度器空转。
    let mut best: Option<(u8, usize)> = None;
    let mut m = mask;
    while m != 0 {
        let i = m.trailing_zeros() as usize;
        m &= m - 1;
        if i >= count {
            continue;
        }
        let Some(t) = TASKS.get().get(i) else { continue };
        let p = t.effective_priority();
        if best.map_or(true, |(bp, _)| p > bp) {
            best = Some((p, i));
        }
    }
    best.map(|(_, i)| i)
}

/// 启动调度：从全部就绪任务里选出最高优先级者作为首个运行任务。
///
/// 返回 `(槽位下标, 上下文句柄)`；调用方随即将该上下文交给架构端口
/// （`start_first_task`），永不从那里返回。必须在任务全部注册完成后调用一次。
pub fn start_first() -> (usize, usize) {
    let result = port::critical(|| {
        // 初始时所有已注册任务都在就绪位图里，prev 取一个不存在的哨兵位置
        // （COUNT-1）会让轮转从 0 开始扫描；直接用 pick_next 的循环语义：
        let prev = COUNT.get().load(Ordering::Acquire).saturating_sub(1);
        // 为了让同优先级时从 0 号开始，先把 prev 设为 count-1。
        let index = pick_next_from_zero(prev);
        let Some(index) = index else {
            return (0usize, 0usize);
        };
        let Some(task) = TASKS.get().get(index) else {
            return (0, 0);
        };
        clear_ready_bit(index);
        task.mark_running();
        task.reload_slice();
        CURRENT.get().store(index, Ordering::Release);
        STARTED.store(true, Ordering::Release);
        (index, task.context())
    });
    result
}

/// `start_first` 的辅助：从 0 号开始找最高优先级（同优先级取最小下标）。
fn pick_next_from_zero(_prev: usize) -> Option<usize> {
    let mask = READY.get().load(Ordering::Acquire);
    let count = COUNT.get().load(Ordering::Acquire);
    let mut best: Option<(u8, usize)> = None;
    let mut i = 0;
    while i < count {
        if mask & (1u32 << i) != 0
            && let Some(t) = TASKS.get().get(i)
        {
            let p = t.effective_priority();
            if best.map_or(true, |(bp, _)| p > bp) {
                best = Some((p, i));
            }
        }
        i += 1;
    }
    best.map(|(_, i)| i)
}

// ---------------------------------------------------------------------------
// 节拍与抢占
// ---------------------------------------------------------------------------

/// 节拍记账（在时钟中断里调用，**不要**在这里直接切换）。
///
/// 动作：
/// 1. 扫描所有 `Blocked` 且带截止 tick 的任务，到期的唤醒（原因记为 Timeout）；
/// 2. 给当前运行任务的时间片减一；减到 0 时重装，并在存在**同优先级**就绪
///    同伴时记录一次轮转需求；
/// 3. 若最高优先级就绪任务比当前运行任务更高，记录抢占需求。
///
/// 返回 `true` 表示需要端口在本次中断返回前请求重新调度。
///
/// 复杂度 O(N)，N ≤ 8；没有链表、没有堆。
/// K15：有任务以有限超时阻塞时调用——把 `EARLIEST_TIMEOUT` 向下取 min（回绕安全：按距 `now` 的距离比较）。
#[inline]
fn note_timeout(deadline: u32) {
    if deadline == 0 {
        return;
    }
    let now = time::ticks();
    let mut cur = EARLIEST_TIMEOUT.load(Ordering::Acquire);
    loop {
        // cur == 0 表示"没有已知超时"→ 直接取新值；否则仅当新截止更早时才替换。
        let replace = cur == 0 || deadline.wrapping_sub(now) < cur.wrapping_sub(now);
        if !replace {
            return;
        }
        match EARLIEST_TIMEOUT.compare_exchange_weak(cur, deadline, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return,
            Err(actual) => cur = actual,
        }
    }
}

/// K15：重新扫描全部槽位，算出当前最早的有限超时（0 = 没有）。只在"超时确实到点、扫描完"之后调用，
/// 以及测试/诊断需要校准时调用——**不在**每一拍的常驻路径上（这正是减负的意义）。
fn recompute_earliest_timeout() {
    let now = time::ticks();
    let mut best: u32 = 0;
    let mut best_dist: u32 = 0;
    port::critical(|| {
        // RT-02：只迭代带有限超时的任务（[`TIMED_MASK`]）。
        let mut pending = TIMED_MASK.get().load(Ordering::Acquire);
        while pending != 0 {
            let i = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            if let Some(t) = TASKS.get().get(i) {
                let deadline = t.wake_tick();
                if t.state() == Some(TaskState::Blocked) && deadline != 0 {
                    let dist = deadline.wrapping_sub(now);
                    // 距离 ≥ 2^31 视为已经过去（同 deadline_reached 的回绕语义），不参与"将来最近"。
                    if dist < 0x8000_0000 && (best == 0 || dist < best_dist) {
                        best = deadline;
                        best_dist = dist;
                    }
                }
            }
        }
    });
    EARLIEST_TIMEOUT.store(best, Ordering::Release);
}

/// K15 诊断：当前缓存的"最早有限超时截止 tick"（0 = 无）。
#[inline]
pub fn earliest_timeout_hint() -> u32 {
    EARLIEST_TIMEOUT.load(Ordering::Acquire)
}

/// K15 自测/诊断用：强制按全表重算一次最早超时缓存（正常路径由 `on_tick` 在超时触发后自动校准）。
pub fn refresh_timeout_hint() {
    recompute_earliest_timeout();
}

pub fn on_tick() -> bool {
    let mut need = false;
    if !STARTED.load(Ordering::Acquire) {
        return false;
    }
    let now = time::ticks();
    let count = COUNT.get().load(Ordering::Acquire);

    // ── 阶段 1（**不关中断**）：找出本拍需要唤醒的任务，并算出下一个最早超时 ──
    //
    // RT-02.4：原来整段扫描（O(定时等待者) 的状态读 + 唤醒写）都在一个临界区里，实测最长
    // 一次临界区 ~49 µs（rt-profile 构建 4913 周期）。现在把**纯读**的部分搬到临界区外：
    // 单核上 `state()/wake_tick()` 都是 32 位对齐原子读，读到的只是一个快照；真正改状态时
    // 会在阶段 2 的临界区内**重新判据**，所以"读到的快照过期"不会造成错误唤醒或漏唤醒
    // （漏唤醒不可能：新阻塞的任务其截止必然 ≥ now+1，不会在本拍已到期）。
    //
    // 语义与原来逐字一致：判据仍是 `Blocked && deadline != 0 && deadline_reached(now, deadline)`。
    let mut wake_mask: u32 = 0;
    let mut stale_mask: u32 = 0;
    let mut best: u32 = 0;
    let mut best_dist: u32 = u32::MAX;
    let earliest = EARLIEST_TIMEOUT.load(Ordering::Acquire);
    #[cfg(feature = "rt-profile")]
    let p_timeout = crate::kernel::rtprof::stamp();
    let scanned = earliest != 0 && deadline_reached(now, earliest);
    if scanned {
        let mut pending = TIMED_MASK.get().load(Ordering::Acquire);
        while pending != 0 {
            let i = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            if i >= count {
                continue;
            }
            let Some(t) = TASKS.get().get(i) else { continue };
            if t.state() != Some(TaskState::Blocked) {
                // 陈旧位（唤醒/退出路径未清）：记下来，阶段 2 在临界区里清掉（位图写必须在临界区内）。
                stale_mask |= 1u32 << i;
                continue;
            }
            let deadline = t.wake_tick();
            if deadline == 0 {
                continue;
            }
            if deadline_reached(now, deadline) {
                wake_mask |= 1u32 << i;
            } else {
                let dist = deadline.wrapping_sub(now);
                if dist < 0x8000_0000 && dist < best_dist {
                    best = deadline;
                    best_dist = dist;
                }
            }
        }
    }
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_SCHED_TIMEOUT, p_timeout);

    // ── 阶段 2（临界区，只做状态变更）──
    // `scanned == false`（绝大多数拍：没有任何超时到点）时本阶段无事可做，连临界区都不进。
    #[cfg(feature = "rt-profile")]
    let p_wake = if scanned { crate::kernel::rtprof::stamp() } else { 0 };
    if scanned {
        port::critical(|| {
            if stale_mask != 0 {
                let mut s = stale_mask;
                while s != 0 {
                    let i = s.trailing_zeros() as usize;
                    s &= s - 1;
                    // 复核：只有"确实不在限时阻塞"才清位。若在阶段 1 与阶段 2 之间该任务又重新
                    // 以有限超时阻塞了（更高优先级上下文），这里的位必须保留，否则会丢超时唤醒。
                    match TASKS.get().get(i) {
                        Some(t) if t.state() == Some(TaskState::Blocked) && t.wake_tick() != 0 => {}
                        _ => clear_timeout_bit(i),
                    }
                }
            }
            if wake_mask != 0 {
                let mut m = wake_mask;
                while m != 0 {
                    let i = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let Some(t) = TASKS.get().get(i) else { continue };
                    // 重新判据：阶段 1 之后可能有更高优先级中断把它唤醒（事件唤醒已清 timeout 位）。
                    if t.state() != Some(TaskState::Blocked) {
                        continue;
                    }
                    let deadline = t.wake_tick();
                    if deadline == 0 || !deadline_reached(now, deadline) {
                        continue;
                    }
                    t.set_wake_reason(WakeReason::Timeout);
                    t.clear_wait();
                    clear_timeout_bit(i);
                    clear_mutex_wait_bit(i);
                    t.mark_ready();
                    set_ready_bit(i);
                    need = true;
                }
            }
            // 只有**真的做过扫描**才写回下界缓存。无条件写会把缓存清成 0：
            // 于是"下一次到期"永远等不到扫描 → 丢唤醒（RT-02.4 审计抓到过一次，见
            // docs/architecture/rt-02.4-audit.md）。扫描发生但没人到期时 `best` 为 0，是正确值。
            EARLIEST_TIMEOUT.store(best, Ordering::Release);
        });
    }
    #[cfg(feature = "rt-profile")]
    if scanned {
        crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_SCHED_WAKE_APPLY, p_wake);
    }

    // ── 阶段 3：软件定时器（它自带临界区；无激活定时器时只是一次 load）──
    #[cfg(feature = "rt-profile")]
    let p_timer = crate::kernel::rtprof::stamp();
    let _fired = crate::kernel::timer::on_tick(now);
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_SCHED_TIMER, p_timer);

    // ── 阶段 4：时间片与抢占判定 ──
    // RT-02.4：把每拍都做的 CPU 记账（`bump_cpu_ticks` / 时间片递减）**移出临界区**——
    // 这些字段只由调度器（节拍 ISR）写，没有别的写者；剩余的时间片用尽后是否需要轮转、
    // 以及"更高优先级就绪 ⇒ 抢占"这两个**判定**仍在临界区里做完（很短，只有读）。
    #[cfg(feature = "rt-profile")]
    let p_slice = crate::kernel::rtprof::stamp();
    let cur = CURRENT.get().load(Ordering::Relaxed);
    let mut rotate = false;
    let mut cur_prio: Option<u8> = None;
    if let Some(t) = TASKS.get().get(cur) {
        if t.state() == Some(TaskState::Running) {
            // K11：每一拍把 1 tick 的 CPU 时间记给当时正在运行的任务（按需归账，无副作用）。
            t.bump_cpu_ticks();
            cur_prio = Some(t.effective_priority());
            if t.tick_slice() == 0 {
                t.reload_slice();
                rotate = true;
            }
        }
    }
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_SCHED_SLICE, p_slice);

    #[cfg(feature = "rt-profile")]
    let p_prio = crate::kernel::rtprof::stamp();
    port::critical(|| {
        if rotate {
            // 只有存在同优先级就绪同伴时才需要轮转。
            let mut m = READY.get().load(Ordering::Acquire);
            while m != 0 {
                let j = m.trailing_zeros() as usize;
                m &= m - 1;
                if priority_of(j) == cur_prio.unwrap_or(0) {
                    need = true;
                }
            }
        }
        // 更高优先级就绪 ⇒ 抢占。
        let cp = match TASKS.get().get(cur) {
            Some(t) if t.state() == Some(TaskState::Running) => Some(t.effective_priority()),
            _ => cur_prio,
        };
        if let (Some(c), Some(hp)) = (cp, highest_ready_priority()) {
            if hp > c {
                need = true;
            }
        }
    });
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_SCHED_PRIO, p_prio);

    need
}

/// 最近的**将来时刻**（绝对 tick）的一览：所有阻塞任务的截止 tick 与所有软件定时器的到期
/// 时刻里最小的那个。没有任何将来事件时返回 `None`。
///
/// 供 K10 tickless 空闲决定"还要睡多久"用。回绕安全：只做差值比较（`wrapping_sub < 2^31`）。
pub fn next_wakeup() -> Option<u32> {
    let now = time::ticks();
    // RT-02：空闲路径同样只迭代带有限超时的任务。这里先做一次无锁快判：既没有限时等待者、
    // 也没有激活的软件定时器 → 直接返回 `None`，连临界区都不进（空闲任务每圈都会调用它）。
    let timed = TIMED_MASK.get().load(Ordering::Acquire);
    let timers = crate::kernel::timer::active_count();
    if timed == 0 && timers == 0 {
        return None;
    }
    // RT-02.4 快速路径：`EARLIEST_TIMEOUT` 是"最早有限超时"的**保守下界**（只会偏早，不会偏晚）。
    // 空闲睡眠只要不晚于真实最早事件就安全（偏早最多多醒一次）；因此下界已知时不必进临界区
    // 去全扫 `TIMED_MASK` —— 那正是静默窗口里最长的一次关中断（实测 1008 周期 / 15.8 µs）。
    // 下界未知（0）时才退回临界区扫描（此时一般 `TIMED_MASK` 也没有有效位）。
    let hint = EARLIEST_TIMEOUT.load(Ordering::Acquire);
    if timed != 0 && hint != 0 {
        let mut best = Some(hint);
        if timers != 0
            && let Some(d) = crate::kernel::timer::next_deadline()
            && earlier(now, best, d)
        {
            best = Some(d);
        }
        return best;
    }
    port::critical(|| {
        let mut best: Option<u32> = None;
        let mut pending = TIMED_MASK.get().load(Ordering::Acquire);
        while pending != 0 {
            let i = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            if let Some(t) = TASKS.get().get(i) {
                let deadline = t.wake_tick();
                if t.state() == Some(TaskState::Blocked)
                    && deadline != 0
                    && earlier(now, best, deadline)
                {
                    best = Some(deadline);
                }
            }
        }
        if let Some(d) = crate::kernel::timer::next_deadline()
            && earlier(now, best, d)
        {
            best = Some(d);
        }
        // 顺手把下界校准成这次扫描的结果（下一次就走上面那条无锁快路）。
        EARLIEST_TIMEOUT.store(best.unwrap_or(0), Ordering::Release);
        best
    })
}

/// 判断 `candidate` 是否比当前的 `best` 更早（相对 `now` 的差值更小）。
#[inline]
fn earlier(now: u32, best: Option<u32>, candidate: u32) -> bool {
    let cand = candidate.wrapping_sub(now);
    match best {
        None => true,
        Some(b) => cand < b.wrapping_sub(now),
    }
}

/// 把**所有已经到期**的阻塞任务唤醒（一次性批量），返回是否唤醒了任何一个。
///
/// K10 tickless 在"补记了 n 拍"之后调用它：一次扫描就够，不需要真的把 n 个节拍各走一遍。
/// 与 `on_tick` 的超时扫描同一判据（`deadline_reached`）。
pub fn wake_expired() -> bool {
    let mut woke = false;
    port::critical(|| {
        if !STARTED.load(Ordering::Acquire) {
            return;
        }
        let now = time::ticks();
        // RT-02：只迭代带有限超时的任务（同 `on_tick`），不再遍历全部槽位。
        let mut pending = TIMED_MASK.get().load(Ordering::Acquire);
        while pending != 0 {
            let i = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            if let Some(t) = TASKS.get().get(i) {
                let blocked = t.state() == Some(TaskState::Blocked);
                let deadline = t.wake_tick();
                if blocked && deadline != 0 && deadline_reached(now, deadline) {
                    t.set_wake_reason(WakeReason::Timeout);
                    t.clear_wait();
                    clear_timeout_bit(i);
                    clear_mutex_wait_bit(i);
                    t.mark_ready();
                    set_ready_bit(i);
                    woke = true;
                }
            }
        }
        recompute_effective_priorities();
    });
    woke
}

/// 运行时修改任务 `index` 的**基础**优先级（`vTaskPrioritySet` 的对应物）。
///
/// 语义：
/// - 下标越界或槽位尚未注册 → 返回 `false`；否则返回 `true`；
/// - 在临界区内写基础优先级，并立即 `recompute_effective_priorities()`：若该任务正因
///   优先级继承被提升，提升量按新的基础优先级重新计算（不会把旧提升带过去）；
/// - 修改后若存在"应当抢占当前运行任务"的就绪任务（包括刚被降/升优先级的当前任务），
///   立刻 `request_switch()`：当前任务若把自身优先级降到低于某个就绪任务，返回前就会被抢占。
/// - 时间片不变（仍为创建时确定的 `base_slice`）。
pub fn set_priority(index: usize, priority: u8) -> bool {
    port::critical(|| {
        if index >= COUNT.get().load(Ordering::Acquire) {
            return false;
        }
        let Some(t) = TASKS.get().get(index) else {
            return false;
        };
        t.set_priority(priority);
        // RT-02.4：快速路径下不再无条件跑 O(N²) 重算，所以这里必须**同步**把有效优先级
        // 跟着改掉——否则该任务的 effective 会停留在旧值（这正是 `api.set_self_priority_preempts`
        // 抓到的回归：改了基础优先级却没改变调度结果）。若确实有锁继承在生效，
        // 下面的 `recompute_effective_priorities` 会走慢路径按新基础优先级重新传播。
        t.set_effective_priority(priority);
        // 基础/有效优先级都改了 ⇒ 重建就绪优先级索引（否则 O(1) 的 `highest_ready_priority`
        // 仍报旧优先级）。
        rebuild_ready_prio();
        recompute_effective_priorities();
        if should_preempt() {
            port::request_switch();
        }
        true
    })
}

/// 当前是否存在"应当立刻抢占当前任务"的就绪任务。
pub fn should_preempt() -> bool {
    let cur = CURRENT.get().load(Ordering::Acquire);
    match (
        TASKS.get().get(cur).and_then(|t| t.state().map(|s| (s, t.effective_priority()))),
        highest_ready_priority(),
    ) {
        (Some((TaskState::Running, cp)), Some(hp)) => hp > cp,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// 阻塞、让出、唤醒
// ---------------------------------------------------------------------------

/// 依据"谁在等谁的锁"重算所有任务的有效优先级（优先级继承）。
///
/// # 算法
///
/// 1. 每个任务的有效优先级先回到基础优先级；
/// 2. 反复扫描全部槽位：若任务 `t` 处于 `Blocked + WaitKind::Mutex` 且记录着持有者
///    `owner`，把 `t.effective`（可携带上一轮传播来的提升）传播给 `owner`；
/// 3. 直到一轮没有任何变化（不动点），最多 `MAX_TASKS` 轮（提升只能单调上升，必然收敛）。
///
/// # 为什么放在调度器而不是互斥锁里
///
/// TCB 已经有 `wait_owner` 字段，重算只需要"任务状态 + 等待原因 + 持有者下标"，不需要
/// 互斥锁对象的内部结构。这样 `kernel::sync` 只负责锁协议，调度器只负责优先级语义，
/// 两者不必互相依赖。复杂度 O(N²)，N ≤ 12，只在阻塞/唤醒/解锁这些边界上发生，不在节拍路径。
///
/// # 调用时机
///
/// - 任务因互斥锁阻塞时（[`block_current`] 内，标记 Blocked 之后）；
/// - 任何唤醒之后（[`wake`] / [`wake_highest_waiter`] / [`wake_all`] 内）；
/// - 互斥锁解锁/定向移交之后（由 `kernel::sync` 在本函数可见处调用）。
pub fn recompute_effective_priorities() {
    // RT-02.4 快速路径：没有互斥锁等待者，也没有任何任务带着"有效 > 基础"的提升时，
    // "所有任务有效优先级 == 基础优先级"已经成立，整个 O(N²) 重算可以跳过。
    // 这是唤醒路径（信号量 give → wake → 这里）最长临界区的主因，实测可达 ~62 µs。
    let fast = MUTEX_WAIT_MASK.get().load(Ordering::Relaxed) == 0
        && ELEVATED_MASK.get().load(Ordering::Relaxed) == 0;
    if fast {
        return;
    }
    port::critical(|| {
        let count = COUNT.get().load(Ordering::Acquire);
        if count == 0 {
            return;
        }
        let mut i = 0;
        while i < count {
            if let Some(t) = TASKS.get().get(i) {
                t.set_effective_priority(t.priority());
            }
            i += 1;
        }
        // 单调传播到不动点。最多 MAX_TASKS 轮（每轮至少提升一个任务的整数优先级）。
        let mut round = 0;
        loop {
            round += 1;
            let mut changed: bool = false;
            let mut j = 0;
            while j < count {
                if let Some(t) = TASKS.get().get(j) {
                    if t.state() == Some(TaskState::Blocked)
                        && t.wait_kind() == Some(WaitKind::Mutex)
                    {
                        let owner = t.wait_owner();
                        if owner < count
                            && let Some(o) = TASKS.get().get(owner)
                        {
                            let want = t.effective_priority();
                            if o.effective_priority() < want {
                                o.set_effective_priority(want);
                                changed = true;
                            }
                        }
                    }
                }
                j += 1;
            }
            if !changed || round > MAX_TASKS {
                break;
            }
        }
        // 记录"谁被提升了"，供下一次快速路径判定。
        // 注意：这里在临界区内，写者唯一（本函数），普通 load/store 即可。
        let mut elevated: u32 = 0;
        let mut k = 0;
        while k < count {
            if let Some(t) = TASKS.get().get(k) {
                if t.effective_priority() > t.priority() {
                    elevated |= 1u32 << k;
                }
            }
            k += 1;
        }
        ELEVATED_MASK.get().store(elevated, Ordering::Relaxed);
        // 有效优先级变了 ⇒ 就绪任务的优先级索引必须重建（否则 `highest_ready_priority`
        // 会继续报旧值）。本函数不在节拍常驻路径上，O(就绪任务数) 的重建可以接受。
        rebuild_ready_prio();
    });
}

/// 在等待位图里选出**有效优先级最高**的任务（同优先级取下标小者），不唤醒。
///
/// 供互斥锁做"定向移交"用：解锁时必须知道把锁交给谁，才能在同一临界区内把所有权
/// 与就绪位图一次性改好，避免"锁已移交但等待者还没醒"的窗口。
pub fn select_highest_waiter(waiters: u32) -> Option<usize> {
    let mut mask = waiters;
    let mut best: Option<(u8, usize)> = None;
    while mask != 0 {
        let i = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        if i >= MAX_TASKS {
            continue;
        }
        let Some(t) = TASKS.get().get(i) else { continue };
        if t.state() != Some(TaskState::Blocked) {
            continue;
        }
        let p = t.effective_priority();
        if best.map_or(true, |(bp, bi)| p > bp || (p == bp && i < bi)) {
            best = Some((p, i));
        }
    }
    best.map(|(_, i)| i)
}

/// 把当前任务置为阻塞态并请求切换。
///
/// # 参数
///
/// - `kind`：等待原因；决定谁能唤醒它；
/// - `timeout_ticks`：相对超时 tick 数；`0` 表示无限等待；
/// - `obj`：等待对象地址（仅诊断用）。
///
/// 调用者**必须**在返回后重新检查条件（可能被伪唤醒或超时）。本函数不返回值：
/// 当它返回时，任务已经再次被调度运行（或被伪唤醒后仍可继续运行）。
pub fn block_current(kind: WaitKind, timeout_ticks: u32, obj: usize) {
    #[cfg(feature = "rt-profile")]
    let p_blk = crate::kernel::rtprof::stamp();
    port::critical(|| {
        let cur = CURRENT.get().load(Ordering::Relaxed);
        if let Some(t) = TASKS.get().get(cur) {
            let deadline = if timeout_ticks == 0 {
                0
            } else {
                time::ticks().wrapping_add(timeout_ticks).max(1)
            };
            t.set_wait(kind, deadline, obj);
            t.mark_blocked();
            clear_ready_bit(cur);
            // RT-02：有限超时等待者位图（节拍路径只迭代这些位）。
            if deadline != 0 {
                set_timeout_bit(cur);
            } else {
                clear_timeout_bit(cur);
            }
            // RT-02.4：因互斥锁阻塞 → 记录到锁等待位图（优先级继承重算的快速路径判据）。
            if kind == WaitKind::Mutex {
                set_mutex_wait_bit(cur);
            } else {
                clear_mutex_wait_bit(cur);
            }
            // K15：有限超时 → 更新"最早超时下界"缓存。
            note_timeout(deadline);
            // 因互斥锁阻塞时立刻重算继承优先级：持有者可能因此被提升并抢占当前选择。
            if kind == WaitKind::Mutex {
                recompute_effective_priorities();
            }
        }
    });
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_SCHED_BLOCK, p_blk);
    // 在临界区之外请求切换：端口可能同步陷入陷阱（RISC-V），不能在屏蔽中断时做。
    port::request_switch();
}

/// 让出 CPU（仍为就绪态）。同优先级有同伴时会轮转到下一个；否则继续运行。
pub fn yield_now() {
    port::critical(|| {
        let cur = CURRENT.get().load(Ordering::Relaxed);
        if let Some(t) = TASKS.get().get(cur) {
            if t.state() == Some(TaskState::Running) {
                // 置为 Ready，但**不**现在就放进 READY 位图：本任务仍在执行，
                // 直到 on_context_saved 里才真正离开 CPU 并加入位图。
                t.mark_ready();
            }
        }
    });
    port::request_switch();
}

/// K12：打开/关闭任务 `index` 的每任务栈底护栏（架构端口在切入该任务时据此编程 MPU）。
/// 返回 `false` 表示下标越界。
pub fn set_guarded(index: usize, value: bool) -> bool {
    if let Some(t) = TASKS.get().get(index) {
        let old = t.stack_guarded();
        if old != value {
            t.set_stack_guarded(value);
            if value {
                GUARDED_TASKS.get().fetch_add(1, Ordering::AcqRel);
            } else {
                GUARDED_TASKS.get().fetch_sub(1, Ordering::AcqRel);
            }
        }
        true
    } else {
        false
    }
}

/// 至少有一个任务启用了每任务栈底护栏（端口据此决定是否接管 MPU 区域 0）。
#[inline]
pub fn guards_in_use() -> bool {
    GUARDED_TASKS.get().load(Ordering::Acquire) != 0
}

/// 当前运行任务是否启用了栈底护栏（切换路径查询）。
#[inline]
pub fn current_guarded() -> bool {
    TASKS.get()
        .get(CURRENT.get().load(Ordering::Acquire))
        .map(|t| t.stack_guarded())
        .unwrap_or(false)
}

/// 当前运行任务的栈范围 `(lower, upper)`；没有当前任务时 `None`。供端口编程每任务 MPU 护栏。
#[inline]
pub fn current_stack_bounds() -> Option<(usize, usize)> {
    TASKS.get()
        .get(CURRENT.get().load(Ordering::Acquire))
        .map(|t| (t.stack_lower(), t.stack_upper()))
}

/// 设置任务的特权级属性（`true` = 非特权线程模式）。只在任务首次运行之前调用。
///
/// 返回 `false` 表示下标越界。
pub fn set_unprivileged(index: usize, value: bool) -> bool {
    if let Some(t) = TASKS.get().get(index) {
        t.set_unprivileged(value);
        true
    } else {
        false
    }
}

/// 当前运行任务是否以非特权线程模式运行（架构端口在每次切入任务时查询）。
#[inline]
pub fn current_unprivileged() -> bool {
    TASKS.get()
        .get(CURRENT.get().load(Ordering::Acquire))
        .map(|t| t.unprivileged())
        .unwrap_or(false)
}

/// 指定下标的任务是否非特权（端口层查询用）。
#[inline]
/// KI-001：登记任务 `index` 的私有数据区 `[lower, upper)`（字节；`0,0` = 清除）。
pub fn set_data_region(index: usize, lower: usize, upper: usize) -> bool {
    if let Some(t) = TASKS.get().get(index) {
        t.set_data_region(lower, upper);
        true
    } else {
        false
    }
}

/// KI-001：当前运行任务的私有数据区（`None` = 无）。架构端口在切线程时据此装/撤 MPU 数据区。
pub fn current_data_region() -> Option<(usize, usize)> {
    current_task().and_then(|t| t.data_region())
}

pub fn is_unprivileged(index: usize) -> bool {
    TASKS.get().get(index).map(|t| t.unprivileged()).unwrap_or(false)
}

/// 当前任务永久退出（`SYS_EXIT` / 任务删除 / 违规任务终止的统一内核出口）。
///
/// 动作（全部在一个临界区内原子完成）：
///
/// 1. **代释放持有的内核互斥锁**：`sync::release_mutexes_owned_by(cur)` 把当前任务
///    名下的每把锁定向移交给有效优先级最高的等待者（无等待者则置空闲），并重算继承
///    优先级（K5；此前只在系统调用门里对用户态锁做过，KI-024 的剩余部分）。
/// 2. 置为 `Dormant` 并清除等待信息；
/// 3. 标记 **退役**（[`Task::mark_retired`]）：调度器不再选中它，槽位可以由
///    [`register`] 复用（K5）。
///
/// 随后 `port::request_switch()` 请求一次切换：在异常/陷阱边界上 CPU 被交给下一个
/// 就绪任务，本任务再也不会被选中（它已不在就绪位图、也不是 `Running`）。切换请求是
/// **惰性**的，本函数可能返回；调用者返回后不得再假定自己还在运行：应当立即进入不访问
/// 共享状态的死循环（见 `tasks::task_delete_self`）。
pub fn exit_current() {
    port::critical(|| {
        let cur = CURRENT.get().load(Ordering::Relaxed);
        if let Some(t) = TASKS.get().get(cur) {
            // 先移交锁（此时本任务仍是这些锁的 owner 下标），再退役 TCB。
            let _ = crate::kernel::sync::release_mutexes_owned_by(cur);
            t.mark_dormant();
            t.clear_wait();
            clear_timeout_bit(cur);
            clear_mutex_wait_bit(cur);
            t.mark_retired();
            // M2-09：任务已退役（不会再被调度、栈不再有效）→ 在**同一临界区内**（中断仍屏蔽、
            // 槽位尚未被 `task_create` 复用）通知端口回收它经 HAL 登记的资源。钩子只做有界
            // 寄存器写与原子操作，不得阻塞/加锁/打印。
            port::task_exit(cur);
        }
    });
    port::request_switch();
}

/// **终止任意任务**（KI-032：`vTaskDelete(handle)` 的对应物）：让 `index` 退役并把它的槽位/栈块
/// 交还给 `task_create` 复用；调度器继续运行。
///
/// # 语义
///
/// - 目标必须存在且未退役，否则返回 `false`（不报错、不改状态）；
/// - 不能在锁/队列等待中被"半删"：先把目标从它等待对象的等待位图里摘掉（`waitreg`），
///   再代它释放它持有的内核互斥锁与用户态互斥锁（与自删除路径一致）；
/// - 若目标是**当前任务**，转交给 [`exit_current`]（随后由调用方/端口切换走）；
/// - 若目标是 **Idle/空闲任务**（下标 0 之后的 `idle`）没有特判：调用者负责不删它（删了自己
///   就没有可运行者了）。本函数不检查名字。
/// - 目标处于 `Ready`/`Running` 时清就绪位；`Blocked` 时同时清等待状态。
///
/// 返回是否真的终止了一个在役任务。调用者若删的是更高优先级/当前任务，需要自己让出 CPU
/// （内核会在临界区外请求切换）。
/// 登记空闲任务的下标（`tasks::start_scheduler` / 自测套件在注册 idle 后调用）。之后
/// [`terminate`] 会拒绝终止它。
pub fn set_idle(index: usize) {
    IDLE_INDEX.get().store(index, Ordering::Release);
}

/// 空闲任务下标（`None` = 尚未登记）。
pub fn idle_index() -> Option<usize> {
    let i = IDLE_INDEX.get().load(Ordering::Acquire);
    if i == usize::MAX { None } else { Some(i) }
}

pub fn terminate(index: usize) -> bool {
    // 空闲任务不可终止（它是"没有别的任务可跑"时的兜底；删掉它系统就没有可运行者了）。
    if IDLE_INDEX.get().load(Ordering::Acquire) == index {
        return false;
    }
    let me = current_index();
    if index == me {
        // 删自己：走既有自删除路径（它已经负责锁释放、退役与请求切换）。
        exit_current();
        return true;
    }
    let mut did = false;
    let mut preempt = false;
    port::critical(|| {
        let Some(t) = TASKS.get().get(index) else { return };
        if t.is_retired() || t.state() == Some(TaskState::Dormant) {
            return;
        }
        // 1. 先摘掉它在等待对象里的等待位（对象可能之后仍想"唤醒"它）。
        let obj = t.wait_obj();
        if obj != 0 {
            let _ = crate::kernel::waitreg::clear_waiter(obj, index);
        }
        // 2. 代它释放持有的锁（用户态锁 + 内核锁表里的互斥锁）。
        let _ = crate::kernel::syscall::release_user_mutexes_of(index);
        let _ = crate::kernel::sync::release_mutexes_owned_by(index);
        // 3. 退役 TCB（Dormant + retired），清等待、清就绪位。
        t.mark_dormant();
        t.clear_wait();
        clear_timeout_bit(index);
        clear_mutex_wait_bit(index);
        t.mark_retired();
        clear_ready_bit(index);
        // M2-09：目标已退役 → 仍在同一临界区内（中断屏蔽、槽位未复用）回收它经 HAL 登记的
        // 资源。钩子只做有界寄存器写与原子操作，不得阻塞/加锁/打印。
        port::task_exit(index);
        // 4. 继承链可能因为它不再等待而需要重算；若有更高优先级就绪者则请求切换。
        recompute_effective_priorities();
        preempt = should_preempt();
        did = true;
    });
    if did && preempt {
        port::request_switch();
    }
    did
}

/// 仍在役（未退役）的任务数（K5 诊断用）。与 [`task_count`] 的区别：后者是槽位
/// 高水位（`COUNT`），任务删除后不会下降；本函数统计 `COUNT` 范围内未退役的 TCB。
pub fn live_task_count() -> usize {
    port::critical(|| {
        let count = COUNT.get().load(Ordering::Acquire);
        let mut live = 0;
        let mut i = 0;
        while i < count {
            if let Some(t) = TASKS.get().get(i)
                && !t.is_retired()
            {
                live += 1;
            }
            i += 1;
        }
        live
    })
}

/// 把指定任务唤醒（置就绪）。仅对 `Blocked` 任务有效，返回是否真的唤醒。
///
/// 唤醒原因记为 [`WakeReason::Event`]。如果被唤醒者的优先级高于当前运行任务，
/// 在临界区外请求立即抢占。
pub fn wake(index: usize) -> bool {
    if index >= MAX_TASKS {
        return false;
    }
    let mut preempt = false;
    let woke = port::critical(|| {
        let Some(t) = TASKS.get().get(index) else { return false };
        if t.state() != Some(TaskState::Blocked) {
            return false;
        }
        t.set_wake_reason(WakeReason::Event);
        t.clear_wait();
        clear_timeout_bit(index);
        clear_mutex_wait_bit(index);
        t.mark_ready();
        set_ready_bit(index);
        // 等待者不再等待锁 ⇒ 它携带的继承提升要撤回，持有者的有效优先级可能下降。
        recompute_effective_priorities();
        preempt = should_preempt();
        true
    });
    if woke && preempt {
        port::request_switch();
    }
    woke
}

/// 从等待位图里选优先级最高的任务唤醒。队列在"有数据/有空位"时调用。
///
/// 返回被唤醒的任务下标；`None` 表示没有等待者。若有更高优先级任务被唤醒，
/// 在临界区外请求立即抢占。
pub fn wake_highest_waiter(waiters: u32) -> Option<usize> {
    let mut preempt = false;
    let picked = port::critical(|| {
        let Some(index) = select_highest_waiter(waiters) else {
            return None;
        };
        let t = TASKS.get().get(index)?;
        t.set_wake_reason(WakeReason::Event);
        t.clear_wait();
        clear_timeout_bit(index);
        clear_mutex_wait_bit(index);
        t.mark_ready();
        set_ready_bit(index);
        recompute_effective_priorities();
        preempt = should_preempt();
        Some(index)
    });
    if picked.is_some() && preempt {
        port::request_switch();
    }
    picked
}

/// 唤醒等待位图里的**全部**任务（用于队列关闭）。
///
/// 与 [`wake_highest_waiter`] 的区别：关闭是终态，所有等待者都必须被放行，
/// 否则它们会永远睡在一条已经无意义的队列上（死锁）。
pub fn wake_all(waiters: u32) {
    let mut preempt = false;
    port::critical(|| {
        let mut mask = waiters;
        while mask != 0 {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            if i >= MAX_TASKS {
                continue;
            }
            let Some(t) = TASKS.get().get(i) else { continue };
            if t.state() != Some(TaskState::Blocked) {
                continue;
            }
            t.set_wake_reason(WakeReason::Event);
            t.clear_wait();
            clear_timeout_bit(i);
            clear_mutex_wait_bit(i);
            t.mark_ready();
            set_ready_bit(i);
            preempt = true;
        }
        recompute_effective_priorities();
    });
    if preempt && should_preempt() {
        port::request_switch();
    }
}

/// 读取当前任务的唤醒原因（读取即清零）。
pub fn take_wake_reason() -> WakeReason {
    current_task()
        .map(|t| t.take_wake_reason())
        .unwrap_or(WakeReason::None)
}

/// 当前任务此刻是否仍处于阻塞态（用于阻塞 API 在返回后确认是否真的被唤醒）。
pub fn current_is_blocked() -> bool {
    current_task()
        .map(|t| t.state() == Some(TaskState::Blocked))
        .unwrap_or(false)
}

/// 延时 `ticks` 个系统节拍（0 立即返回）。只由超时唤醒，不会被伪唤醒提前返回：
/// 即便被提前唤醒也会继续睡到截止时间。
///
/// 实现为"计算绝对截止 tick，然后循环 `block_current(Delay, remaining)`"——
/// 被提前唤醒时剩余时间自动缩短，不会累积漂移。
pub fn delay(ticks: u32) {
    if ticks == 0 {
        return;
    }
    let deadline = time::ticks().wrapping_add(ticks);
    delay_until(deadline);
}

/// 睡到绝对时刻 `deadline`（回绕安全）。已经到期则立即返回。
pub fn delay_until(deadline: u32) {
    loop {
        let now = time::ticks();
        if deadline_reached(now, deadline) {
            return;
        }
        // 剩余 tick 数（至少 1；若计算为 0 说明已到期，上面已返回）。
        let remaining = deadline.wrapping_sub(now).max(1);
        block_current(WaitKind::Delay, remaining, 0);
        // 被唤醒后回到这里：若已到期则退出循环；若被提前唤醒则继续睡。
    }
}

// ---------------------------------------------------------------------------
// 上下文切换决策（由架构端口的切换例程调用）
// ---------------------------------------------------------------------------

/// 上下文已保存：记账 + 选下一个任务 + 返回它的上下文句柄。
///
/// # 调用者
///
/// 只能由架构端口的上下文切换例程调用（C/C++ ABI：一个整数参数、一个整数
/// 返回值，不做任何可能触发异常的事情）。它在异常/陷阱上下文里运行，中断已被
/// 硬件屏蔽；内部仍使用临界区令牌以保持嵌套安全。
///
/// # 参数与返回值
///
/// - `saved`：刚保存的、**当前任务**的上下文句柄（内核原样存进 TCB）；
/// - 返回：**下一个任务**的上下文句柄。若决定继续运行当前任务，返回值等于
///   `saved`（或当前任务此前保存的句柄）。
///
/// # 状态迁移
///
/// 1. 保存 `saved` 到旧任务的 TCB；
/// 2. 旧任务若仍是 `Running`（被抢占/时间片到期）→ `Ready` 并入位图；
///    若已是 `Ready`（主动让出）→ 入位图；若 `Blocked` → 什么都不做；
/// 3. 选最高优先级就绪任务（同优先级从旧任务之后轮转）；
/// 4. 清除其就绪位、标记 `Running`、重装时间片、更新 `CURRENT`；
/// 5. 返回其上下文句柄。
pub fn on_context_saved(saved: usize) -> usize {
    #[cfg(feature = "rt-profile")]
    let p_sw = crate::kernel::rtprof::stamp();
    let r = port::critical(|| {
        let prev = CURRENT.get().load(Ordering::Acquire);
        let count = COUNT.get().load(Ordering::Acquire);
        if count == 0 || !STARTED.load(Ordering::Acquire) {
            return saved;
        }
        if let Some(prev_task) = TASKS.get().get(prev) {
            #[cfg(feature = "rt-profile")]
            let p_save = crate::kernel::rtprof::stamp();
            // K3 运行时栈溢出检测：被换出的任务栈底哨兵必须完好。任务在运行期间把栈
            // 用到越过下界时，最低一个字会被覆盖 → 在这里（每次换出）发现并快速失败，
            // 而不是让栈悄悄踩坏相邻的静态量。正常路径只多一次 volatile 读 + 比较。
            if !prev_task.stack_guard_intact() {
                // RT-02 诊断增强：明确告诉人"是哪个任务、用了多少栈"。
                // 只增加失败路径上的信息，不改变判定。
                crate::kprintln!(
                    "    [stack] guard broken: task={} index={} used={}/{} words lower={:#010x}",
                    prev_task.name(),
                    prev,
                    prev_task.stack_high_water_words(),
                    prev_task.stack_capacity_words(),
                    prev_task.stack_lower()
                );
                crate::fail_fast(crate::text::ASSERT_STACK_OVERFLOW);
            }
            prev_task.set_context(saved);
            // K11 运行时统计：记一次"被换出"（换出次数可用于粗略比较任务活跃度）。
            prev_task.bump_switches_out();
            match prev_task.state() {
                Some(TaskState::Running) => {
                    prev_task.mark_ready();
                    set_ready_bit(prev);
                }
                Some(TaskState::Ready) => {
                    // 主动让出：状态已是 Ready，但还没进就绪位图。
                    set_ready_bit(prev);
                }
                _ => {
                    // Blocked（或诊断上的异常状态）：不进入就绪位图。
                }
            }
            #[cfg(feature = "rt-profile")]
            crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_CTX_SAVE, p_save);
        }
        #[cfg(feature = "rt-profile")]
        let p_pick = crate::kernel::rtprof::stamp();
        let Some(next) = pick_next(prev) else {
            // 没有任何就绪任务：继续跑原任务（正常运行不会发生，空闲任务兜底）。
            #[cfg(feature = "rt-profile")]
            crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_CTX_PICK, p_pick);
            return saved;
        };
        clear_ready_bit(next);
        if let Some(next_task) = TASKS.get().get(next) {
            next_task.mark_running();
            // 被选中的任务总是获得完整的新时间片。
            next_task.reload_slice();
            CURRENT.get().store(next, Ordering::Release);
            #[cfg(feature = "rt-profile")]
            crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_CTX_PICK, p_pick);
            next_task.context()
        } else {
            #[cfg(feature = "rt-profile")]
            crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_CTX_PICK, p_pick);
            saved
        }
    });
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_CTX_SWITCH, p_sw);
    r
}

// ---------------------------------------------------------------------------
// K7：任务通知（轻量、无对象的直接投递）
// ---------------------------------------------------------------------------

/// 通知投递后是否应唤醒 `index`：只有当它正阻塞在"通知等待"上才唤醒。
///
/// 调用者必须已处于临界区并已写入新的通知值。用 [`WaitKind::Notification`] 识别等待者，
/// 并再确认它确实是"通知等待"而不是信号量等待——两者不会同时发生（一个任务只能阻塞在
/// 一个对象上），但 `WaitKind::Notification` 也被计数信号量复用，因此这里更精确地用
/// `wait_obj`：通知等待者登记的是**自己 TCB 的地址**（见 [`notify_wait_bits`]），信号量
/// 等待者登记的是信号量对象地址，两者不会相等。
fn notify_wake_if_waiting(index: usize) {
    let Some(t) = TASKS.get().get(index) else { return };
    if t.state() == Some(TaskState::Blocked)
        && t.wait_kind() == Some(WaitKind::Notification)
        && t.wait_obj() == t as *const Task as usize
    {
        let _ = wake(index);
    }
}

/// 给任务 `index` **按位或**投递 `bits`（`xTaskNotify(eSetBits)` 的对应物，K7）。
///
/// 无论对方是否正在等待，位都会被记进它的通知值（"挂起通知"语义：先投递、后等待也能收到）。
/// 若对方正阻塞在 [`notify_wait_bits`] 上，则在临界区外触发一次抢占式唤醒。返回 `false`
/// 表示下标非法或该任务已退役。
pub fn notify_bits(index: usize, bits: u32) -> bool {
    let mut done = false;
    port::critical(|| {
        let Some(t) = TASKS.get().get(index) else { return };
        if t.is_retired() {
            return;
        }
        let old = t.notify_or(bits);
        // 位型：只要新值里出现了等待者没有的位，就应该唤醒它；等待者醒来后会自己检查
        // `wait_mask`。这里不预先判断掩码（唤醒是幂等的，重新阻塞由等待方完成）。
        let _ = old;
        notify_wake_if_waiting(index);
        done = true;
    });
    done
}

/// 给任务 `index` 的通知值**加一**（`vTaskNotifyGive` 的对应物，K7，计数型）。
/// 饱和于 `u32::MAX`。返回 `false` 表示下标非法或该任务已退役。
pub fn notify_give(index: usize) -> bool {
    let mut done = false;
    port::critical(|| {
        let Some(t) = TASKS.get().get(index) else { return };
        if t.is_retired() {
            return;
        }
        t.notify_increment();
        notify_wake_if_waiting(index);
        done = true;
    });
    done
}

/// 把任务 `index` 的通知值**直接写成** `value`（`xTaskNotify(eSetValue)` 的对应物，K7）。
/// 返回 `false` 表示下标非法或该任务已退役。
pub fn notify_set(index: usize, value: u32) -> bool {
    let mut done = false;
    port::critical(|| {
        let Some(t) = TASKS.get().get(index) else { return };
        if t.is_retired() {
            return;
        }
        t.notify_store(value);
        notify_wake_if_waiting(index);
        done = true;
    });
    done
}

/// 读任务 `index` 的当前通知值（诊断/自测用；不消费）。`None` = 下标非法或已退役。
pub fn notify_value(index: usize) -> Option<u32> {
    TASKS.get()
        .get(index)
        .filter(|t| !t.is_retired())
        .map(|t| t.notify_value())
}

/// 把 [`crate::kernel::ipc::Timeout`] 换算成本次阻塞要传的"剩余 tick 数"（0 = 无限）。
///
/// 返回 `None` 表示**已经到期**（调用方应直接返回超时）。与信号量/队列里的同一段逻辑
/// 保持一致：绝对截止 tick、回绕安全、不累积漂移。
fn notify_remaining(deadline: Option<u32>) -> Option<u32> {
    match deadline {
        None => Some(0),
        Some(d) => {
            let now = time::ticks();
            let rem = d.wrapping_sub(now);
            if rem == 0 || rem > 0x8000_0000 {
                None
            } else {
                Some(rem.max(1))
            }
        }
    }
}

/// 把 `Timeout` 换算成绝对截止 tick（`None` = 无限等待）。`Immediate` 由调用方单独处理。
fn notify_deadline(timeout: crate::kernel::ipc::Timeout) -> Option<u32> {
    use crate::kernel::ipc::Timeout;
    match timeout {
        Timeout::Forever => None,
        Timeout::Ticks(n) => Some(time::ticks().wrapping_add(n).max(1)),
        // Immediate 不会走到阻塞路径；给一个已到期的哨兵值。
        Timeout::Immediate => Some(time::ticks()),
    }
}

/// 位掩码等待（`xTaskNotifyWait` 的对应物，K7）。
///
/// 阻塞直到当前任务的通知值满足 `value & wait_mask != 0`：成功时返回**清除前**的通知值，
/// 并把 `clear_mask` 指定的位清掉（`clear_mask == 0` 表示不清）。超时（或
/// `Timeout::Immediate` 时条件不满足）返回 `Err(WaitError::Timeout)` 且**不**清除任何位。
///
/// "检查条件 + 进入阻塞"在同一个临界区内完成，所以不会丢通知：投递方先写值再唤醒，
/// 等待方要么在检查时看到新值，要么已经登记为阻塞态而被投递方唤醒。
pub fn notify_wait_bits(
    clear_mask: u32,
    wait_mask: u32,
    timeout: crate::kernel::ipc::Timeout,
) -> Result<u32, crate::kernel::ipc::WaitError> {
    use crate::kernel::ipc::{Timeout, WaitError};
    let deadline = notify_deadline(timeout);
    loop {
        let mut blocked = false;
        let fast = port::critical(|| {
            let Some(t) = current_task() else {
                return Some(Err(WaitError::Timeout));
            };
            let v = t.notify_value();
            if v & wait_mask != 0 {
                if clear_mask != 0 {
                    t.notify_store(v & !clear_mask);
                }
                return Some(Ok(v));
            }
            if matches!(timeout, Timeout::Immediate) {
                return Some(Err(WaitError::Timeout));
            }
            let Some(remaining) = notify_remaining(deadline) else {
                return Some(Err(WaitError::Timeout));
            };
            // 登记：等待原因是 Notification，wait_obj 记成自己的 TCB 地址（见 notify_wake_if_waiting）。
            block_current(WaitKind::Notification, remaining, t as *const Task as usize);
            blocked = true;
            None
        });
        if let Some(result) = fast {
            return result;
        }
        debug_assert!(blocked);
        // 被唤醒（或被超时唤醒）后回到循环顶部重新检查条件/是否到期。
    }
}

/// 计数型等待（`ulTaskNotifyTake` 的对应物，K7）。
///
/// 阻塞直到当前任务的通知值 > 0。成功时：
/// - `clear_on_exit == true`：返回当时的整个计数并把通知值清零；
/// - `clear_on_exit == false`：返回 1 并把计数减一。
///
/// 超时返回 `Err(WaitError::Timeout)`，通知值不变。
pub fn notify_take(
    clear_on_exit: bool,
    timeout: crate::kernel::ipc::Timeout,
) -> Result<u32, crate::kernel::ipc::WaitError> {
    use crate::kernel::ipc::{Timeout, WaitError};
    let deadline = notify_deadline(timeout);
    loop {
        let mut blocked = false;
        let fast = port::critical(|| {
            let Some(t) = current_task() else {
                return Some(Err(WaitError::Timeout));
            };
            let v = t.notify_value();
            if v > 0 {
                if clear_on_exit {
                    t.notify_store(0);
                    return Some(Ok(v));
                }
                t.notify_store(v - 1);
                return Some(Ok(1));
            }
            if matches!(timeout, Timeout::Immediate) {
                return Some(Err(WaitError::Timeout));
            }
            let Some(remaining) = notify_remaining(deadline) else {
                return Some(Err(WaitError::Timeout));
            };
            block_current(WaitKind::Notification, remaining, t as *const Task as usize);
            blocked = true;
            None
        });
        if let Some(result) = fast {
            return result;
        }
        debug_assert!(blocked);
    }
}

// ---------------------------------------------------------------------------
// 调试/诊断
// ---------------------------------------------------------------------------

/// 以人类可读的名字返回状态（只用 ASCII 标识符，供自测/日志用）。
pub fn state_tag(index: usize) -> &'static str {
    match TASKS.get().get(index).and_then(|t| t.state()) {
        Some(TaskState::Dormant) => "DORMANT",
        Some(TaskState::Ready) => "READY",
        Some(TaskState::Running) => "RUNNING",
        Some(TaskState::Blocked) => "BLOCKED",
        None => "?",
    }
}
