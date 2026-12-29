//! K10：tickless idle —— 空闲（只有 idle 任务能跑）时把节拍定时器改成"下一个截止时刻才响"。
//!
//! # 为什么值得做
//!
//! 常规定时节拍每 `1/hz` 秒中断一次（QEMU/H743 1 kHz → 1 ms 一次）。当系统里没有任何就绪的
//! 业务任务时，空闲任务会一遍遍 `wfi` → 被节拍唤醒 → 记账 → 再 `wfi`：每一次都是"什么都没发生"
//! 的中断开销与功耗。tickless 的做法是：进入空闲前算出**最近一个将来会发生的事情**（某个阻塞
//! 任务的超时/延时到期，或某个软件定时器到点），把节拍定时器重编程为"那么多拍之后才到期"，
//! 中途不再响；被唤醒时再把时间补记回 `ticks()`，保证所有基于绝对 tick 的延时/超时语义不变。
//!
//! # 分层
//!
//! - 本模块（架构无关）：算还要睡多久、维护批量记账的状态与诊断计数；
//! - 端口钩子（[`crate::kernel::port::install_tickless`]）：真正去写定时器寄存器，并能在被
//!   **提前**唤醒（不是定时器到期，而是别的中断把任务叫醒）时算出"已经过去了多少拍"；
//! - 架构端口的节拍中断入口：在常规的 `time::on_tick()` 之前先问一句 [`on_tick_isr`]——
//!   若这是一个"批量到期"的中断，就额外补记 `bulk - 1` 拍（合计 `bulk` 拍）。
//!
//! # 边界
//!
//! - 只对支持重编程的端口生效（当前是 ARM 端口的 SysTick；RISC-V 端口未注册钩子 →
//!   [`prepare`] 直接返回 `None`，空闲时仍逐拍节拍，行为与以前完全一致）；
//! - 单次最长睡 [`MAX_SLEEP_TICKS`] 拍（给"永久阻塞、无任何定时器"的空闲一个上界，保证
//!   `ticks()` 不会长期停滞）；
//! - 只按"最近截止时刻"计算：不能预知外部中断何时到，但被提前唤醒时由端口读出已过拍数补记；
//! - 补记的拍不发 `TICK_EVENTS` 队列事件（见 [`crate::kernel::time::advance`]）。

use core::sync::atomic::{AtomicU32, Ordering};

use crate::kernel::port;
use crate::kernel::sched;
use crate::kernel::time;

/// 单次空闲最长睡多少拍（上界）。
///
/// 取 32：QEMU 200 Hz → 160 ms、H743 1 kHz → 32 ms。足够看到明显的"省掉的中断"，又不至于
/// 让没有任何等待者的空闲长时间不记账。
pub const MAX_SLEEP_TICKS: u32 = 32;

/// 进入 tickless 批量等待的次数（诊断/自测：证明真的启用了）。
static SUSPENDS: AtomicU32 = AtomicU32::new(0);
/// 以"批量"方式补记的拍数合计（不含常规单拍中断）。
static CREDITED: AtomicU32 = AtomicU32::new(0);
/// 单次批量等待覆盖过的最大拍数。
static MAX_BULK: AtomicU32 = AtomicU32::new(0);
/// 当前处于"批量等待"中时，那次 reprogram 覆盖的拍数（0 = 不在批量等待）。
/// 节拍中断入口用 [`on_tick_isr`] 取走它：取到非 0 说明这次中断就是批量到期。
static BULK_IN_FLIGHT: AtomicU32 = AtomicU32::new(0);

/// 进入 tickless 的次数（诊断）。
#[inline]
pub fn suspend_count() -> u32 {
    SUSPENDS.load(Ordering::Relaxed)
}

/// 以批量方式补记的拍数合计（诊断）。
#[inline]
pub fn credited_ticks() -> u32 {
    CREDITED.load(Ordering::Relaxed)
}

/// 单次批量等待覆盖过的最大拍数（诊断）。
#[inline]
pub fn max_bulk() -> u32 {
    MAX_BULK.load(Ordering::Relaxed)
}

/// 当前是否正处于一次批量等待里（诊断）。
#[inline]
pub fn bulk_in_flight() -> u32 {
    BULK_IN_FLIGHT.load(Ordering::Relaxed)
}

/// 进入空闲之前调用：如果条件合适，把节拍定时器改成"`n` 拍后到期"并返回 `Some(n)`。
///
/// 条件：
///
/// 1. 端口注册了 tickless 钩子、调度器已启动；
/// 2. 最近的将来事件（阻塞任务的 `wake_tick`、软件定时器的到期时刻）距现在 ≥ 2 拍——
///    只差 1 拍就到期的话，重编程没有意义（等一拍就到了）；
/// 3. 端口接受重编程（返回实际覆盖拍数 > 0）。
///
/// 返回 `Some(n)` 后调用方应当立刻执行 `wfi` 之类的空闲等待；醒来后必须调用 [`resume`]。
/// 返回 `None` 表示"照常逐拍节拍"，调用方照旧空闲等待即可。
pub fn prepare() -> Option<u32> {
    #[cfg(feature = "rt-profile")]
    let p0 = crate::kernel::rtprof::stamp();
    let r = prepare_inner();
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_IDLE_PREPARE, p0);
    r
}

fn prepare_inner() -> Option<u32> {
    if !port::tickless_installed() || !sched::is_started() {
        return None;
    }
    // 只有在"没有任何就绪任务"（idle 是唯一能跑的）时才值得拉长节拍。若已有就绪任务
    // （例如刚被批量唤醒、切换请求还挂着），立即返回 None，避免把定时器留在批量模式而切走。
    if sched::highest_ready_priority().is_some() {
        return None;
    }
    let now = time::ticks();
    // 换算成"还有多少拍到最近的将来事件"。
    let until_next = sched::next_wakeup().map(|d| d.wrapping_sub(now)).unwrap_or(MAX_SLEEP_TICKS);
    // 回绕/已过期（差值巨大）按"马上就要"处理；上限截到 MAX_SLEEP_TICKS。
    let want = if until_next == 0 || until_next > 0x8000_0000 {
        1
    } else {
        until_next.min(MAX_SLEEP_TICKS)
    };
    if want < 2 {
        return None;
    }
    let programmed = port::tick_reprogram(want)?;
    BULK_IN_FLIGHT.store(programmed, Ordering::Release);
    SUSPENDS.fetch_add(1, Ordering::Relaxed);
    Some(programmed)
}

/// 节拍中断入口调用（**在 `time::on_tick()` 之前**）：若这次中断正是批量到期，取走批量拍数
/// 并返回 `Some(bulk)`；否则返回 `None`（普通单拍节拍）。读取即清零。
///
/// 调用方对 `Some(bulk)` 的处理：先 `time::advance(bulk - 1)`，再照常 `time::on_tick()`
/// （那一拍 +1）→ 合计 `bulk` 拍，并且随后的 `sched::on_tick()` 会一次性把所有到期任务唤醒。
#[inline]
pub fn on_tick_isr() -> Option<u32> {
    // RT-02.4：先做一次普通 load。绝大多数拍里没有"批量等待"（BULK_IN_FLIGHT == 0），
    // 这样省掉一次原子读改写（`swap` 是 ldrex/strex，64 MHz 无 Cache 下值几十到上百周期）。
    // 只有确实处在批量等待中才去交换清零。
    if BULK_IN_FLIGHT.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let bulk = BULK_IN_FLIGHT.swap(0, Ordering::AcqRel);
    if bulk == 0 {
        None
    } else {
        Some(bulk)
    }
}

/// 把被批量跨过的拍按顺序发布到节拍事件通道（保持"每拍一个事件"的对外语义；队列满时照常丢弃并计数）。
///
/// 在 `time::advance(n)` 之后调用：`first` 是补记前的 tick 值，`n` 是补记的拍数。
pub fn publish_skipped(first: u32, n: u32) {
    let mut k = 1;
    while k <= n {
        let _ = crate::kernel::ipc::publish_tick(first.wrapping_add(k));
        k += 1;
    }
}

/// 记录一次批量补记（供 [`resume`] 与架构端口的节拍入口在补记后调用，纯诊断）。
#[inline]
pub fn note_credited(n: u32) {
    if n > 0 {
        CREDITED.fetch_add(n, Ordering::Relaxed);
        let prev = MAX_BULK.load(Ordering::Relaxed);
        if n > prev {
            MAX_BULK.store(n, Ordering::Relaxed);
        }
    }
}

/// 空闲等待返回后调用：结束批量等待的状态，并把**被提前唤醒**时已经过去的拍数补记回来。
///
/// - 正常到期：节拍中断已由 [`on_tick_isr`] 取走批量标记并补记完毕；这里只需恢复常规节拍；
/// - 提前被别的中断唤醒（如外部中断唤醒了更高优先级任务）：由端口算出已经过去的拍数，
///   补记到 `ticks()` 并唤醒所有到期任务。
pub fn resume(programmed: u32) {
    #[cfg(feature = "rt-profile")]
    let p0 = crate::kernel::rtprof::stamp();
    let was_bulk = BULK_IN_FLIGHT.swap(0, Ordering::AcqRel) != 0;
    let elapsed = if was_bulk {
        // 还没到期：读端口算已过的拍数（不会超过 programmed）。
        port::tick_elapsed().min(programmed)
    } else {
        0
    };
    // 只有「被提前唤醒」时定时器还停在拉长的周期里，必须恢复逐拍。
    // 正常批量到期时 SysTick ISR（KI-036 路径）已经把 SysTick 恢复成逐拍；这里再写一次会
    // 把「节拍边界 → ISR 返回 → 调度 → 空闲循环」这段时间从硬件相位里抹掉，长期累积就是
    // tick 比硬件慢（2026-12-28 M1 soak 实测 ~1%，见 flight-readiness-m1-time.md）。
    if was_bulk {
        port::tick_rearm();
    }
    if elapsed > 0 {
        let first = time::ticks();
        time::advance(elapsed);
        publish_skipped(first, elapsed);
        note_credited(elapsed);
        // 一次性唤醒所有到期任务（与 on_tick 的超时扫描相同），并在需要时请求切换。
        if sched::wake_expired() {
            port::request_switch();
        }
    }
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_IDLE_RESUME, p0);
}
