//! M1-2：高精度单调时钟（与节拍解耦的微秒时间基）。
//!
//! # 为什么需要它
//!
//! 系统节拍（[`crate::kernel::time::ticks`]）只有 1 kHz，即 1 ms 分辨率。飞控的需求
//! （M1-2）是：
//!
//! - **微秒级单调时间**（对时间戳、周期抖动统计、ISR→任务延迟测量都要用到）；
//! - **与节拍解耦**：节拍勾走归勾走（调度器用的仍是 tick），微秒时间由 **CPU 周期计数器**
//!   （Cortex-M 的 `DWT_CYCCNT`）提供，分辨率 = 1/CPU 频率（H743 64 MHz 上 15.625 ns）；
//! - **ISR 与任务都可调用**：全无锁、无等待、不改任何调度语义。
//!
//! # 实现要点
//!
//! `DWT_CYCCNT` 是 32 位自由运行计数器（64 MHz 下约 67 s 回绕）。本模块在每个 SysTick
//! 入口（`SysTick()` handler 的第一件事）把 `(节拍数, 周期数)` 成对快照进 seqlock，
//! 于是任意读者只要算「快照之后经过的周期数 / 每秒周期数」就得到亚节拍精度的时间：
//!
//! ```text
//! micros = snapshot_ticks * (1_000_000 / ticks_per_second)
//!        + (now_cycles - snapshot_cycles) / (cycles_per_second / 1_000_000)
//! ```
//!
//! 因为快照每拍都会刷新，读者看到的 `now_cycles - snapshot_cycles` 正常不会超过
//! 一拍（`cycles_per_second / ticks_per_second`）的若干倍。如果它真的超过了 2 拍
//! （例如中断被长时间关闭、或有人停了 SysTick），本模块**不瞎猜**：记一次
//! [`lost_sync`] 计数并退化为 `ticks` 换算的整毫秒值（仍然单调、不会倒退回绕）。
//!
//! # 单调性
//!
//! 两项都只增不减（节拍递增、周期差取 `wrapping_sub` 且被上界钳制），因此
//! [`micros`] 在「没有丢拍」的正常路径上是单调不减的；丢拍路径只会把读数**钳到
//! tick 换算值**，仍然不小于同一快照下的读数。
//!
//! # 没有周期计数器的平台（QEMU/RISC-V）
//!
//! [`init`] 不会被调用 → [`available`] 为 `false`，[`micros`] 退化为
//! `ticks * 1_000_000 / ticks_per_second`（毫秒粒度）。调用方应检查 [`available`]
//! 再报告精度。
//!
//! # 1 kHz 周期任务的执行时间与抖动统计
//!
//! 用 [`PeriodMonitor`]（静态放置即可，`!Copy`、内部原子量）：`on_wake(now_cycles)`
//! 记唤醒时刻并算与上一拍的抖动，`on_done(now_cycles)` 记执行时间。各统计量都是
//! 无锁累加（`min/max/sum` + 计数），适合在任意上下文更新，报数时用
//! [`PeriodMonitor::report`] 一次取走。

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};

/// 每秒的 CPU 周期数（0 = 尚未 [`init`]）。
static CYCLES_PER_SECOND: AtomicU32 = AtomicU32::new(0);
/// `now_cycles` 函数指针（由平台注册；见 [`init`]）。
static NOW_CYCLES_FN: AtomicUsize = AtomicUsize::new(0);
/// 周期计数器是否已启用（[`init`] 成功后为 true）。
static READY: AtomicBool = AtomicBool::new(false);

/// 快照的 seqlock 序号（写者：SysTick ISR；读者：任意上下文）。
static SEQ: AtomicU32 = AtomicU32::new(0);
/// 快照时的节拍数（`kernel::time::ticks()`）。
static SNAP_TICKS: AtomicU32 = AtomicU32::new(0);
/// 快照时的周期数（`DWT_CYCCNT`）。
static SNAP_CYCLES: AtomicU32 = AtomicU32::new(0);

/// 因快照过期（> 2 拍）而退化为 tick 换算的次数。
static LOST_SYNC: AtomicU32 = AtomicU32::new(0);

/// 初始化高精度时钟。由平台 `init()` 在启动周期计数器**之后**调用一次。
///
/// `cycles_per_second`：CPU 周期计数器的频率（= 内核时钟 Hz）。`now_cycles`：读当前
/// 周期数的函数（Cortex-M 上就是 `arch::armv7m::cpu::cycles`）。
///
/// 传 0 或不调用 → 本模块保持不可用状态（`micros()` 退化为 tick 换算）。
pub fn init(cycles_per_second: u32, now_cycles: fn() -> u32) {
    if cycles_per_second == 0 {
        return;
    }
    CYCLES_PER_SECOND.store(cycles_per_second, Ordering::Relaxed);
    NOW_CYCLES_FN.store(now_cycles as usize, Ordering::Relaxed);
    // 初始快照：节拍 0 + 当前周期计数（让第一次 micros() 不至于读到一个陈旧快照）。
    let c = now_cycles();
    SEQ.store(1, Ordering::Relaxed);
    SNAP_TICKS.store(crate::kernel::time::ticks(), Ordering::Relaxed);
    SNAP_CYCLES.store(c, Ordering::Relaxed);
    SEQ.store(2, Ordering::Relaxed);
    READY.store(true, Ordering::Release);
}

/// 高精度时钟是否可用（周期计数器已启用且已 [`init`]）。
#[inline]
pub fn available() -> bool {
    READY.load(Ordering::Acquire)
}

/// 读一次周期计数器（RT-02 剖析用：分段计时的公共时间戳源）。
///
/// 返回 `None` 表示本平台没有周期计数器（或还没 [`init`]）——调用方应退化为不计量。
/// 无锁、常数时间、任意上下文可调用。
#[inline]
pub fn cycles_now() -> Option<u32> {
    if !READY.load(Ordering::Acquire) {
        return None;
    }
    let f = NOW_CYCLES_FN.load(Ordering::Relaxed);
    if f == 0 {
        return None;
    }
    // SAFETY: `f` 只会由 `init` 写成 `fn() -> u32` 的地址。
    let func: fn() -> u32 = unsafe { core::mem::transmute(f) };
    Some(func())
}

/// 每秒的 CPU 周期数（0 = 不可用）。
#[inline]
pub fn cycles_per_second() -> u32 {
    CYCLES_PER_SECOND.load(Ordering::Relaxed)
}

/// 每秒多少个 `micros()` 计数单位（固定 1_000_000）。
const US_PER_SECOND: u64 = 1_000_000;

/// SysTick 入口的钩子：把「本拍完成后的节拍数 + 当前周期数」成对发布为快照。
///
/// **只能由架构端口的 SysTick handler 调用**（中断上下文），且必须在
/// `kernel::time::on_tick()` **之前**调用——函数内部已把 `ticks()` 加 1 当作快照值。
/// 常数时间、无锁、无等待。
#[inline]
pub fn on_tick(tick_cycles: u32) {
    // 快照记录「本拍完成后的 tick 数」（`ticks()` 在 `time::on_tick()` 里才 +1）。
    // 这是 2026-12-28 实机修正：快照若用增量前的 tick 数，基准会早一拍，
    // `micros()` 会被单调兜底钳到整毫秒（el_us 恰好 3000 而不是 3025）→ 亚节拍分辨率丢失。
    //
    // RT-02.4：序号改成普通读-算-写（写者唯一 = 节拍中断），省掉两次 `ldrex/strex`；
    // 两次 `Release` 屏障保留 —— 它们是 seqlock 正确性的核心（读者据此判断"读到的
    // ticks/cycles 是不是同一份快照"），不能省。
    let t = crate::kernel::time::ticks().wrapping_add(1);
    let s = SEQ.load(Ordering::Relaxed);
    SEQ.store(s.wrapping_add(1), Ordering::Relaxed); // 奇：写入中
    core::sync::atomic::fence(Ordering::Release);
    SNAP_TICKS.store(t, Ordering::Relaxed);
    SNAP_CYCLES.store(tick_cycles, Ordering::Relaxed);
    core::sync::atomic::fence(Ordering::Release);
    SEQ.store(s.wrapping_add(2), Ordering::Relaxed); // 偶：写完
}

/// 读快照的 seqlock 读者：返回 `(ticks, cycles)`。写入中时重试。
#[inline]
fn read_snapshot() -> (u32, u32) {
    loop {
        let s1 = SEQ.load(Ordering::Acquire);
        if s1 & 1 != 0 {
            core::hint::spin_loop();
            continue;
        }
        let t = SNAP_TICKS.load(Ordering::Relaxed);
        let c = SNAP_CYCLES.load(Ordering::Relaxed);
        if SEQ.load(Ordering::Acquire) == s1 {
            return (t, c);
        }
    }
}

#[inline]
fn now_cycles() -> u32 {
    let f = NOW_CYCLES_FN.load(Ordering::Relaxed);
    if f == 0 {
        return 0;
    }
    // SAFETY: `f` 只会由 `init` 写成 `fn() -> u32` 的地址（见 `init`）。
    let func: fn() -> u32 = unsafe { core::mem::transmute(f) };
    func()
}

/// 自启动以来的微秒数（64 位，单调不减）。
///
/// - 周期计数器可用：节拍快照 + 亚节拍周期数（分辨率 1/CPU 频率）。
/// - 不可用（QEMU/RISC-V）：`ticks * 1_000_000 / ticks_per_second`（毫秒粒度）。
/// - 快照超过 2 拍没刷新（长时间关中断/停节拍）：计一次 [`lost_sync`] 并退化为
///   `ticks` 换算值。
///
/// 任意上下文（任务/ISR）可调用；无锁、常数时间。
pub fn micros() -> u64 {
    let tps = crate::kernel::time::ticks_per_second() as u64;
    if tps == 0 {
        return 0;
    }
    let ticks_now = crate::kernel::time::ticks() as u64;
    let tick_us = ticks_now * US_PER_SECOND / tps;
    let cps = CYCLES_PER_SECOND.load(Ordering::Relaxed) as u64;
    if !READY.load(Ordering::Acquire) || cps == 0 {
        return tick_us;
    }
    let (snap_ticks, snap_cycles) = read_snapshot();
    let base_us = snap_ticks as u64 * US_PER_SECOND / tps;
    let delta = now_cycles().wrapping_sub(snap_cycles) as u64;
    // 一拍对应多少周期；快照过期（> 2 拍）视为丢拍 → 退化。
    let period_cycles = cps / tps;
    if delta > period_cycles.saturating_mul(2) {
        LOST_SYNC.fetch_add(1, Ordering::Relaxed);
        return tick_us;
    }
    let v = base_us + delta * US_PER_SECOND / cps;
    // 单调兜底：绝不返回比 tick 换算值更小的数（节拍已前进而快照没刷新时）。
    if v < tick_us { tick_us } else { v }
}

/// 自 [`init`] 以来因快照过期而退化的次数（诊断）。
#[inline]
pub fn lost_sync() -> u32 {
    LOST_SYNC.load(Ordering::Relaxed)
}

/// 把周期数换算成微秒（向下取整）。
#[inline]
pub fn cycles_to_us(cycles: u32) -> u32 {
    let cps = CYCLES_PER_SECOND.load(Ordering::Relaxed) as u64;
    if cps == 0 {
        return 0;
    }
    (cycles as u64 * US_PER_SECOND / cps) as u32
}

/// 两个 `micros()` 采样值的差（`since` 为过去的采样）。回绕安全（u64 不会回绕）。
#[inline]
pub fn elapsed_micros(since: u64) -> u64 {
    micros().saturating_sub(since)
}

/// 自最近一次节拍快照以来的微秒数。
///
/// 这就是「节拍 ISR 入口 → 当前时刻」的延迟：包含中断入口、调度器处理、
/// 上下文切换到被唤醒任务的全部时间。任务在 `delay(1)` 返回后立即调用它，就得到
/// 「ISR→任务唤醒延迟」。
///
/// 快照过期（> 2 拍）时退化为 `(ticks - snap_ticks) * 每拍微秒数`。
#[inline]
pub fn since_tick_micros() -> u32 {
    let tps = crate::kernel::time::ticks_per_second() as u64;
    if tps == 0 {
        return 0;
    }
    let tick_us = US_PER_SECOND / tps;
    let cps = CYCLES_PER_SECOND.load(Ordering::Relaxed) as u64;
    if !READY.load(Ordering::Acquire) || cps == 0 {
        return 0;
    }
    let (snap_ticks, snap_cycles) = read_snapshot();
    let delta = now_cycles().wrapping_sub(snap_cycles) as u64;
    let period_cycles = cps / tps;
    if delta > period_cycles.saturating_mul(2) {
        return ((crate::kernel::time::ticks().wrapping_sub(snap_ticks)) as u64 * tick_us) as u32;
    }
    (delta * US_PER_SECOND / cps) as u32
}

// ---------------------------------------------------------------------------
// 周期任务监视器（M1-2：执行时间 + 抖动统计）
// ---------------------------------------------------------------------------

/// 一次周期任务监视的报告（全部为周期数/微秒的统计值）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeriodReport {
    /// 记录到的唤醒次数。
    pub count: u32,
    /// 执行时间：最小/最大/平均（周期）。
    pub exec_min_cycles: u32,
    pub exec_max_cycles: u32,
    pub exec_avg_cycles: u32,
    /// 与理想周期相比的唤醒抖动：最小/最大（带符号，周期）。
    pub jitter_min_cycles: i32,
    pub jitter_max_cycles: i32,
    /// 抖动的平均绝对值（周期）。
    pub jitter_avg_abs_cycles: u32,
    /// 唤醒间隔超过 1.5 个理想周期（漏拍）的次数。
    pub missed: u32,
}

/// 1 kHz 周期任务的执行时间与抖动统计器。
///
/// 用法（在周期任务里）：
///
/// ```text
/// let now = arch::armv7m::cpu::cycles();
/// let _j = MON.on_wake(now);   // 记唤醒时刻 + 相对理想周期的抖动
/// // ... 任务体 ...
/// MON.on_done(arch::armv7m::cpu::cycles()); // 记执行时间
/// ```
///
/// 全部统计量用原子量累加，`!Copy`；可静态放置。`on_wake`/`on_done` 可在任务或
/// ISR 上下文调用（无锁、无等待）。
pub struct PeriodMonitor {
    /// 理想周期（周期数）。0 = 尚未 [`PeriodMonitor::start`]。
    period_cycles: AtomicU32,
    /// 上一次唤醒的周期数（0 = 尚无基准）。
    last_wake: AtomicU32,
    /// 本次唤醒的周期数（`on_done` 用来算执行时间）。
    wake_cycles: AtomicU32,
    count: AtomicU32,
    exec_min: AtomicU32,
    exec_max: AtomicU32,
    exec_sum: AtomicU32,
    jitter_min: AtomicI32,
    jitter_max: AtomicI32,
    jitter_abs_sum: AtomicU32,
    missed: AtomicU32,
}

impl PeriodMonitor {
    /// 常量构造（静态放置用）。
    pub const fn new() -> Self {
        Self {
            period_cycles: AtomicU32::new(0),
            last_wake: AtomicU32::new(0),
            wake_cycles: AtomicU32::new(0),
            count: AtomicU32::new(0),
            exec_min: AtomicU32::new(u32::MAX),
            exec_max: AtomicU32::new(0),
            exec_sum: AtomicU32::new(0),
            jitter_min: AtomicI32::new(i32::MAX),
            jitter_max: AtomicI32::new(i32::MIN),
            jitter_abs_sum: AtomicU32::new(0),
            missed: AtomicU32::new(0),
        }
    }

    /// 重置并设定理想周期（周期数 = 每秒周期数 / 任务频率）。
    pub fn start(&self, period_cycles: u32, now_cycles: u32) {
        self.period_cycles.store(period_cycles, Ordering::Relaxed);
        // 0 = 「尚无基准」：第一次 `on_wake` 只建立基准。
        self.last_wake.store(0, Ordering::Relaxed);
        self.wake_cycles.store(0, Ordering::Relaxed);
        self.count.store(0, Ordering::Relaxed);
        self.exec_min.store(u32::MAX, Ordering::Relaxed);
        self.exec_max.store(0, Ordering::Relaxed);
        self.exec_sum.store(0, Ordering::Relaxed);
        self.jitter_min.store(i32::MAX, Ordering::Relaxed);
        self.jitter_max.store(i32::MIN, Ordering::Relaxed);
        self.jitter_abs_sum.store(0, Ordering::Relaxed);
        self.missed.store(0, Ordering::Relaxed);
    }

    /// 记录一次唤醒。返回相对理想周期的抖动（周期数，负 = 早到，正 = 迟到）。
    ///
    /// 第一次调用（`start` 之后）只建立基准，不计抖动。
    pub fn on_wake(&self, now_cycles: u32) -> i32 {
        let period = self.period_cycles.load(Ordering::Relaxed);
        let last = self.last_wake.load(Ordering::Relaxed);
        // 第一次唤醒只建立基准：`start()` 与第一拍之间的相位本来就不是一个完整周期，
        // 计进去会把 min/max 拉到无意义的值。
        if period == 0 || last == 0 {
            self.last_wake.store(now_cycles, Ordering::Relaxed);
            self.wake_cycles.store(now_cycles, Ordering::Relaxed);
            return 0;
        }
        // 实际间隔 - 理想周期（都是 32 位，用 wrapping 后转 i32）。
        let jitter = (now_cycles.wrapping_sub(last) as i32).wrapping_sub(period as i32);
        if jitter < self.jitter_min.load(Ordering::Relaxed) {
            self.jitter_min.store(jitter, Ordering::Relaxed);
        }
        if jitter > self.jitter_max.load(Ordering::Relaxed) {
            self.jitter_max.store(jitter, Ordering::Relaxed);
        }
        let abs = jitter.unsigned_abs();
        self.jitter_abs_sum.fetch_add(abs, Ordering::Relaxed);
        // 漏拍：间隔超过 1.5 个理想周期（jitter > period/2）。
        if jitter > (period / 2) as i32 {
            self.missed.fetch_add(1, Ordering::Relaxed);
        }
        self.count.fetch_add(1, Ordering::Relaxed);
        self.last_wake.store(now_cycles, Ordering::Relaxed);
        self.wake_cycles.store(now_cycles, Ordering::Relaxed);
        jitter
    }

    /// 记录本次唤醒对应任务的执行时间（周期数）。
    pub fn on_done(&self, now_cycles: u32) {
        let wake = self.wake_cycles.load(Ordering::Relaxed);
        let exec = now_cycles.wrapping_sub(wake);
        if exec < self.exec_min.load(Ordering::Relaxed) {
            self.exec_min.store(exec, Ordering::Relaxed);
        }
        if exec > self.exec_max.load(Ordering::Relaxed) {
            self.exec_max.store(exec, Ordering::Relaxed);
        }
        self.exec_sum.fetch_add(exec, Ordering::Relaxed);
    }

    /// 取走统计报告。
    pub fn report(&self) -> PeriodReport {
        let count = self.count.load(Ordering::Relaxed);
        let n = if count == 0 { 1 } else { count };
        let exec_min = self.exec_min.load(Ordering::Relaxed);
        PeriodReport {
            count,
            exec_min_cycles: if exec_min == u32::MAX { 0 } else { exec_min },
            exec_max_cycles: self.exec_max.load(Ordering::Relaxed),
            exec_avg_cycles: self.exec_sum.load(Ordering::Relaxed) / n,
            jitter_min_cycles: {
                let v = self.jitter_min.load(Ordering::Relaxed);
                if v == i32::MAX { 0 } else { v }
            },
            jitter_max_cycles: {
                let v = self.jitter_max.load(Ordering::Relaxed);
                if v == i32::MIN { 0 } else { v }
            },
            jitter_avg_abs_cycles: self.jitter_abs_sum.load(Ordering::Relaxed) / n,
            missed: self.missed.load(Ordering::Relaxed),
        }
    }
}
