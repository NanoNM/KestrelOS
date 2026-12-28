//! 软件定时器（K6）：由节拍驱动的一组"到点记账 + 把到点事件交给守护任务"的原语。
//!
//! # 为什么分两层
//!
//! 定时器的两件事必须分开：
//!
//! 1. **到点判定**（本模块）：在节拍中断里用 O(定时器个数) 的有界扫描比较绝对到期
//!    tick。全部字段是原子量、无锁、无遍历链表、**不调用任何用户代码**；
//! 2. **回调执行**：回调是用户代码，可能耗时、可能拿锁、可能阻塞 —— 绝不能在中断里跑。
//!    因此本模块只把"哪些定时器到点了"记进一个到期位图，并用**任务通知**（K7）叫醒一个
//!    守护任务；守护任务在自己的上下文里取走位图并逐个调用回调。
//!
//! 这与 FreeRTOS 的"守护任务（Timer Service Task）+ 节拍钩子投递"是同一模型：回调在
//! 守护任务上下文执行，因此**回调里可以调用阻塞 API**（但不要在回调里删除守护任务自己）。
//!
//! # 静态分配
//!
//! `Timer` 是 `static` 对象，第一次 [`Timer::start`] 时把自己登记进固定大小的全局表
//! （[`MAX_TIMERS`]）。没有堆、没有创建失败后的清理逻辑：表满时 `start` 返回 `false`
//! 且**不改动**任何状态。
//!
//! # 周期定时器的补拍策略
//!
//! 周期定时器到期后 `expire_at += period`。如果因为中断被长时间屏蔽导致已经落后
//! **一个以上**周期，则改为"从现在起算下一个周期"（`now + period`）而不是连续补发多次回调：
//! 补发会在一次守护任务唤醒里跑多次用户代码，把一个迟到事件放大成 CPU 峰值。
//! 单次定时器到期后自动失活（`active = false`），需要再用要显式 `start`。
//!
//! # 与内核其他模块的关系
//!
//! - 时间基来自 [`crate::kernel::time::ticks`]（绝对 tick、回绕安全比较用
//!   [`crate::kernel::sched::deadline_reached`]）；
//! - 唤醒守护任务用 [`crate::kernel::sched::notify_give`]（K7 的任务通知）；
//! - 本模块不接触任何硬件：节拍中断的入口在架构端口，它调用 `sched::on_tick`，
//!   后者再调用 [`on_tick`]。

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering};

use crate::kernel::sched;
use crate::kernel::time;

/// 能同时登记的软件定时器上限（静态表，无堆）。
pub const MAX_TIMERS: usize = 8;

/// 定时器回调：参数是 [`Timer::set_callback`] 登记时给出的 `param`。
///
/// 运行在**守护任务**上下文（不是中断），所以可以调用阻塞 API。
pub type TimerCallback = extern "C" fn(*mut u8);

/// 尚未登记的槽位下标。
const NO_SLOT: u8 = 0xFF;

/// 一个静态软件定时器。
///
/// ```ignore
/// use crate::kernel::timer::Timer;
///
/// static BLINK: Timer = Timer::new(5, true);   // 每 5 tick（周期型）
///
/// extern "C" fn on_blink(_p: *mut u8) { /* 在守护任务里运行 */ }
///
/// BLINK.set_callback(on_blink, core::ptr::null_mut());
/// BLINK.start();
/// ```
///
/// 构造是 `const fn`，可以直接写成 `static`；之后所有可变字段都是原子量，可在任务或
/// 中断上下文读写（多字段一致性由 [`crate::kernel::port::critical`] 保证）。
pub struct Timer {
    /// 周期（tick）。`set_period` 可在运行期修改，下一次 `start`/`reset` 生效。
    period: AtomicU32,
    /// 绝对到期 tick（`active == false` 时无意义）。
    expire_at: AtomicU32,
    /// 是否在跑。
    active: AtomicBool,
    /// 回调地址（0 = 未设置）。
    callback: AtomicUsize,
    /// 回调参数（不透明整数，原样回传给回调）。
    param: AtomicUsize,
    /// 到点次数（诊断/自测：证明真的被节拍触发过）。
    fires: AtomicU32,
    /// 在全局表里的槽位下标（[`NO_SLOT`] = 未登记）。
    slot: AtomicU8,
    /// `true` = 周期型（到期后自动重装），`false` = 单次型（到期后失活）。
    reload: bool,
}

// SAFETY: 所有可变字段都是原子量；跨字段的一致性由临界区保证（见模块文档）。
unsafe impl Sync for Timer {}

impl Timer {
    /// 创建一个定时器（`const fn`）。
    ///
    /// - `period_ticks`：周期/延时，单位系统节拍；0 会在 `start` 时按 1 处理（避免原地空转）；
    /// - `reload`：`true` = 周期型，`false` = 单次型。
    pub const fn new(period_ticks: u32, reload: bool) -> Self {
        Self {
            period: AtomicU32::new(period_ticks),
            expire_at: AtomicU32::new(0),
            active: AtomicBool::new(false),
            callback: AtomicUsize::new(0),
            param: AtomicUsize::new(0),
            fires: AtomicU32::new(0),
            slot: AtomicU8::new(NO_SLOT),
            reload,
        }
    }

    /// 设置回调与它的参数（只应在 `start` 之前调用）。
    pub fn set_callback(&self, callback: TimerCallback, param: *mut u8) {
        self.param.store(param as usize, Ordering::Release);
        self.callback
            .store(callback as *const () as usize, Ordering::Release);
    }

    /// 修改周期（tick）。对正在跑的定时器，下一次重装/`reset` 才使用新周期。
    pub fn set_period(&self, period_ticks: u32) {
        self.period.store(period_ticks.max(1), Ordering::Release);
    }

    /// 周期（tick）。
    #[inline]
    pub fn period(&self) -> u32 {
        self.period.load(Ordering::Relaxed)
    }

    /// 是否是周期型（`true`）还是单次型。
    #[inline]
    pub fn reload(&self) -> bool {
        self.reload
    }

    /// 是否在跑。
    #[inline]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// 绝对到期 tick（未激活时无意义）。
    #[inline]
    pub fn expire_at(&self) -> u32 {
        self.expire_at.load(Ordering::Relaxed)
    }

    /// 到点次数（诊断/自测）。
    #[inline]
    pub fn fires(&self) -> u32 {
        self.fires.load(Ordering::Relaxed)
    }

    /// 启动（或重启）定时器：登记进全局表、把到期时刻设为"现在 + 周期"、置为激活。
    ///
    /// 返回 `false` 表示全局表已满（[`MAX_TIMERS`]）——此时定时器**不**被激活，也没有
    /// 任何状态被改动（除周期被夹到 ≥1 之外）。
    pub fn start(&self) -> bool {
        crate::kernel::port::critical(|| {
            if !register_slot(self) {
                return false;
            }
            let period = self.period.load(Ordering::Relaxed).max(1);
            self.expire_at
                .store(time::ticks().wrapping_add(period), Ordering::Release);
            self.active.store(true, Ordering::Release);
            // 激活位图同步（RT-02）：位图是"逐槽 active"的缓存，两者在同一个临界区里更新。
            let slot = self.slot.load(Ordering::Acquire);
            if (slot as usize) < MAX_TIMERS && ACTIVE_MASK.fetch_or(1u32 << slot, Ordering::AcqRel) & (1u32 << slot) == 0
            {
                ACTIVE_COUNT.fetch_add(1, Ordering::Relaxed);
            }
            true
        })
    }

    /// 停止定时器（不改变已累计的到点次数）。
    pub fn stop(&self) {
        crate::kernel::port::critical(|| {
            self.active.store(false, Ordering::Release);
            let slot = self.slot.load(Ordering::Acquire);
            if (slot as usize) < MAX_TIMERS
                && ACTIVE_MASK.fetch_and(!(1u32 << slot), Ordering::AcqRel) & (1u32 << slot) != 0
            {
                ACTIVE_COUNT.fetch_sub(1, Ordering::Relaxed);
            }
        })
    }

    /// 重新装填：到期时刻 = 现在 + 周期（不改激活状态）。
    pub fn reset(&self) {
        crate::kernel::port::critical(|| {
            let period = self.period.load(Ordering::Relaxed).max(1);
            self.expire_at
                .store(time::ticks().wrapping_add(period), Ordering::Release);
        })
    }
}

// ---------------------------------------------------------------------------
// 全局表与节拍扫描
// ---------------------------------------------------------------------------

/// 已登记定时器的地址表（0 = 空位）。只有 [`register_slot`] 写入。
static SLOTS: [AtomicUsize; MAX_TIMERS] = [const { AtomicUsize::new(0) }; MAX_TIMERS];

/// 本拍到期的定时器位图（bit i = 全局表第 i 项到期）。守护任务用 [`take_due`] 取走。
static DUE: AtomicU32 = AtomicU32::new(0);

/// **激活位图**：bit i = 全局表第 i 项当前 `active`。RT-02 快速路径的关键。
///
/// 以前节拍扫描无条件下扫 8 个槽位、每个槽位读 `active`/`expire_at` 两个原子量（实测 604 周期，
/// 64 MHz 无 Cache），即使一个定时器都没启动。现在先看这张位图：为 0 就直接返回
/// （一次 load + 一次分支）。位图由 `start`/`stop`/单次到期/派发到期维护，
/// 语义与"逐槽读 active"完全一致（位图只是它的缓存）。
static ACTIVE_MASK: AtomicU32 = AtomicU32::new(0);

/// 已登记的槽位数上界内当前激活的定时器数（诊断：证明快速路径确实按位图走）。
static ACTIVE_COUNT: AtomicU32 = AtomicU32::new(0);

/// 守护任务的任务下标（`usize::MAX` = 未注册，到点后没人被通知）。
static SERVICE: AtomicUsize = AtomicUsize::new(usize::MAX);

/// 守护任务的"退出请求"：置位后守护任务在派发完当前一批到期回调后自行删除（自测/停机用）。
static SERVICE_STOP: AtomicBool = AtomicBool::new(false);

/// 把定时器登记进全局表（幂等）。
fn register_slot(timer: &Timer) -> bool {
    let addr = timer as *const Timer as usize;
    let mut i = 0;
    while i < MAX_TIMERS {
        let cur = SLOTS[i].load(Ordering::Acquire);
        if cur == addr {
            return true;
        }
        if cur == 0 {
            let _ = SLOTS[i].compare_exchange(0, addr, Ordering::AcqRel, Ordering::Acquire);
            timer.slot.store(i as u8, Ordering::Release);
            return true;
        }
        i += 1;
    }
    false
}

/// 当前激活中的软件定时器数（诊断；与 [`ACTIVE_MASK`] 同源）。
#[inline]
pub fn active_count() -> u32 {
    ACTIVE_COUNT.load(Ordering::Relaxed)
}

/// 已登记的定时器个数（诊断）。
pub fn registered_count() -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < MAX_TIMERS {
        if SLOTS[i].load(Ordering::Acquire) != 0 {
            n += 1;
        }
        i += 1;
    }
    n
}

/// 指定守护任务：定时器到点时用任务通知唤醒它（K7）。`None` 表示取消。
pub fn set_service(index: Option<usize>) {
    SERVICE.store(index.unwrap_or(usize::MAX), Ordering::Release);
}

/// 当前守护任务下标（诊断）。
pub fn service_index() -> Option<usize> {
    let s = SERVICE.load(Ordering::Acquire);
    if s == usize::MAX { None } else { Some(s) }
}

/// 请求守护任务在本批回调派发完后退出（自测/停机用）。
pub fn request_service_stop() {
    SERVICE_STOP.store(true, Ordering::Release);
}

/// 守护任务是否收到了退出请求。
#[inline]
pub fn service_stop_requested() -> bool {
    SERVICE_STOP.load(Ordering::Acquire)
}

/// 清掉退出请求（守护任务启动时调用）。
#[inline]
pub fn clear_service_stop() {
    SERVICE_STOP.store(false, Ordering::Release);
}

/// 取走本批到期位图（读取即清零）。
pub fn take_due() -> u32 {
    crate::kernel::port::critical(|| DUE.swap(0, Ordering::AcqRel))
}

/// 当前待派发的到期位图（诊断，不清零）。
#[inline]
pub fn due_mask() -> u32 {
    DUE.load(Ordering::Acquire)
}

/// 下一个到期时刻（所有激活定时器里最早的绝对 tick）；没有激活的定时器时返回 `None`。
///
/// 供诊断与将来的 tickless 空闲（K10）使用。
pub fn next_deadline() -> Option<u32> {
    if ACTIVE_MASK.load(Ordering::Acquire) == 0 {
        return None;
    }
    crate::kernel::port::critical(|| {
        let mut best: Option<u32> = None;
        let mut i = 0;
        while i < MAX_TIMERS {
            if ACTIVE_MASK.load(Ordering::Relaxed) & (1u32 << i) == 0 {
                i += 1;
                continue;
            }
            let addr = SLOTS[i].load(Ordering::Acquire);
            if addr != 0 {
                // SAFETY: 表内地址只由 `register_slot` 从 `&Timer` 取得，参与登记的定时器
                // 都是 `static`（活到程序结束），因此该地址始终指向一个有效的 `Timer`。
                let t = unsafe { &*(addr as *const Timer) };
                if t.is_active() {
                    let d = t.expire_at();
                    if best.is_none_or(|b: u32| {
                        sched::deadline_reached(b, d) && d != b
                    }) {
                        best = Some(d);
                    }
                }
            }
            i += 1;
        }
        best
    })
}

/// 节拍扫描：把本拍到期的定时器记进到期位图、重装周期型/失活单次型，并通知守护任务。
///
/// **在节拍中断里调用**（`sched::on_tick` 内部）。常数时间上界 O(`MAX_TIMERS`)，只用原子
/// 操作，不调用用户代码、不打印、不阻塞 —— 这是中断延迟关键路径的一部分。
///
/// 返回本拍到期的定时器个数（0 = 无事发生，调用方据此决定是否还需要额外唤醒守护任务）。
pub fn on_tick(now: u32) -> u32 {
    // RT-02 快速路径：没有激活的定时器 → 一次 load + 分支就返回（不关中断、不扫表）。
    // 语义与"逐槽读 active 再跳过"完全一致：位图是 active 的缓存，只在同一个临界区里同步。
    if ACTIVE_MASK.load(Ordering::Acquire) == 0 {
        return 0;
    }
    let mut fired = 0u32;
    #[cfg(feature = "rt-profile")]
    let p_scan = crate::kernel::rtprof::stamp();
    crate::kernel::port::critical(|| {
        let mut i = 0;
        while i < MAX_TIMERS {
            // 位图先剪枝：未激活的槽位连 `SLOTS[i]` 都不必读。
            if ACTIVE_MASK.load(Ordering::Relaxed) & (1u32 << i) == 0 {
                i += 1;
                continue;
            }
            let addr = SLOTS[i].load(Ordering::Acquire);
            if addr == 0 {
                i += 1;
                continue;
            }
            // SAFETY: 同 `next_deadline`：表内地址指向活的 `static` 定时器。
            let t = unsafe { &*(addr as *const Timer) };
            if !t.is_active() {
                i += 1;
                continue;
            }
            let deadline = t.expire_at();
            if !sched::deadline_reached(now, deadline) {
                i += 1;
                continue;
            }
            // 到点：记位、计数，然后按周期型/单次型决定后续。
            DUE.fetch_or(1u32 << i, Ordering::AcqRel);
            t.fires.fetch_add(1, Ordering::Relaxed);
            fired += 1;
            if t.reload {
                let period = t.period.load(Ordering::Relaxed).max(1);
                let next = deadline.wrapping_add(period);
                // 已经落后一个以上周期（中断被长时间屏蔽）→ 从现在起算，不连续补拍。
                let expire_at = if sched::deadline_reached(now, next) {
                    now.wrapping_add(period)
                } else {
                    next
                };
                t.expire_at.store(expire_at, Ordering::Release);
            } else {
                t.active.store(false, Ordering::Release);
                // 单次型到期 → 激活位图同步清位（否则下一拍还会被扫描一遍）。
                if ACTIVE_MASK.fetch_and(!(1u32 << i), Ordering::AcqRel) & (1u32 << i) != 0 {
                    ACTIVE_COUNT.fetch_sub(1, Ordering::Relaxed);
                }
            }
            i += 1;
        }
    });
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_TIMER_SCAN, p_scan);
    if fired > 0
        && let Some(svc) = service_index()
    {
        // 用任务通知叫醒守护任务（K7）。通知是可以挂起的：守护任务忙时多次到点会被合并成
        // "至少一次唤醒 + 位图里累积的多个到点位"，不会丢定时器，也不会丢多次通知计数。
        let _ = sched::notify_give(svc);
    }
    fired
}

// ---------------------------------------------------------------------------
// 守护任务的派发
// ---------------------------------------------------------------------------

/// 派发一批到点回调（**必须在守护任务上下文里调用**）。
///
/// 对位图里每一位：取定时器、清掉该位、调用其回调（若设置了）。返回派发的回调个数。
///
/// # 为什么回调在守护任务里跑
///
/// 回调是用户代码，可能耗时/阻塞/拿锁 —— 在中断里跑会破坏实时性与内核不变式（中断里
/// 不能阻塞）。这层隔离与 FreeRTOS 的守护任务完全一致。
///
/// # 回调里不能做的事
///
/// - 不能删除/阻塞守护任务自己（否则这一批派发会半途而废）；
/// - 不要在里面长时间忙等（会推迟同批其它定时器的回调）。
pub fn dispatch_due() -> u32 {
    let mask = take_due();
    let mut dispatched = 0u32;
    let mut bits = mask;
    while bits != 0 {
        let i = bits.trailing_zeros() as usize;
        bits &= bits - 1;
        if i >= MAX_TIMERS {
            continue;
        }
        let addr = SLOTS[i].load(Ordering::Acquire);
        if addr == 0 {
            continue;
        }
        // SAFETY: 同 `next_deadline`。
        let t = unsafe { &*(addr as *const Timer) };
        let cb = t.callback.load(Ordering::Acquire);
        if cb == 0 {
            continue;
        }
        // SAFETY: 地址只由 `Timer::set_callback` 从 `TimerCallback` 取得（同一进程内的函数指针）。
        let f: TimerCallback = unsafe { core::mem::transmute::<usize, TimerCallback>(cb) };
        f(t.param.load(Ordering::Acquire) as *mut u8);
        dispatched += 1;
    }
    dispatched
}

/// 诊断：第 `index` 个登记槽位的定时器指针地址（0 = 空位）。
#[inline]
pub fn slot_address(index: usize) -> usize {
    if index < MAX_TIMERS {
        SLOTS[index].load(Ordering::Acquire)
    } else {
        0
    }
}
