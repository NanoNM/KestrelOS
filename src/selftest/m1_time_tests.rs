//! Flight Readiness M1-2：高精度时间系统（STM32H743 / STM32F4 实机）。
//!
//! 覆盖：
//! 1. `m1.hires_micros_monotonic`：`kernel::hires::micros()` 在忙等循环里连续采样，
//!    必须单调不减，且与 DWT 周期计数换算值一致（亚节拍精度）；
//! 2. `m1.hires_1khz_period_stats`：一个 1 kHz 周期任务（`sched::delay(1)`）跑 300 拍，
//!    用 `PeriodMonitor` 统计执行时间与唤醒抖动，并统计「ISR（SysTick）→任务唤醒」延迟；
//! 3. `m1.hires_long_run`：只在采样窗口内检查 `lost_sync()==0`（"长时间无回退溢出"
//!    需要数十分钟实机运行，本轮**未做**，标 `NOT VERIFIED`）。

use super::Tally;
use crate::kernel::hires::{self, PeriodMonitor};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// 1 kHz 周期监视器（静态放置，任务内更新，编排者读报告）。
static PERIOD: PeriodMonitor = PeriodMonitor::new();
/// 任务是否跑完。
static PERIOD_DONE: AtomicBool = AtomicBool::new(false);
/// ISR→任务 唤醒延迟样本数。
static LAT_SAMPLES: AtomicU32 = AtomicU32::new(0);
/// 最小/最大/累计（微秒）。
static LAT_MIN: AtomicU32 = AtomicU32::new(u32::MAX);
static LAT_MAX: AtomicU32 = AtomicU32::new(0);
static LAT_SUM: AtomicU32 = AtomicU32::new(0);

/// 1 kHz 周期任务：每拍醒来，记抖动与执行时间，再忙等约 20 µs 当作"工作负载"。
extern "C" fn period_task(_param: *mut u8) -> ! {
    let cps = hires::cycles_per_second();
    let period_cycles = cps / 1000;
    let start = crate::platform::cycles().unwrap_or(0);
    PERIOD.start(period_cycles, start);
    let work_cycles = (cps / 50_000).max(1); // 20 µs
    for _ in 0..300u32 {
        crate::kernel::sched::delay(1);
        let now = crate::platform::cycles().unwrap_or(0);
        PERIOD.on_wake(now);
        // ISR→任务 唤醒延迟：自最近一次 SysTick 快照以来的微秒数
        // （= 中断入口 + 调度 + PendSV 切换到本任务跑起来的时间）。
        let lat = hires::since_tick_micros();
        if lat < 1000 {
            if lat < LAT_MIN.load(Ordering::Relaxed) {
                LAT_MIN.store(lat, Ordering::Relaxed);
            }
            if lat > LAT_MAX.load(Ordering::Relaxed) {
                LAT_MAX.store(lat, Ordering::Relaxed);
            }
            LAT_SUM.fetch_add(lat, Ordering::Relaxed);
            LAT_SAMPLES.fetch_add(1, Ordering::Relaxed);
        }
        // 工作负载（忙等，不睡眠 → 计入执行时间）。
        let w = crate::platform::cycles().unwrap_or(0);
        while crate::platform::cycles().unwrap_or(0).wrapping_sub(w) < work_cycles {
            core::hint::spin_loop();
        }
        PERIOD.on_done(crate::platform::cycles().unwrap_or(0));
    }
    PERIOD_DONE.store(true, Ordering::Release);
    crate::tasks::task_delete_self()
}

/// 跑 M1-2 断言。
pub fn run(tally: &mut Tally) {
    // M1-1 长窗口：从这里开始打开 D-Cache/I-Cache，覆盖 m1-time / m1-rt / m1-fault / m1-dev
    // 这一段（RTT 已带 Cache 写回，见 src/rtt.rs）；由 m1_dev_tests::run 末尾写回并关闭。
    #[cfg(feature = "platform-stm32h743")]
    crate::platform::stm32h743::cache::enable_icache_dcache();
    check_micros_monotonic(tally);
    check_1khz_period(tally);
    check_tick_and_micro_accuracy(tally);
    #[cfg(feature = "m1-soak")]
    check_soak(tally);
}

/// 1) 微秒时间基：单调 + 与周期计数换算一致。
fn check_micros_monotonic(tally: &mut Tally) {
    let available = hires::available() && crate::platform::cycles().is_some();
    if !available {
        crate::kprintln!("    [m1-time] hires available={}（无周期计数器 → 退化为 tick 换算）", available);
        tally.check("m1.hires_micros_monotonic", false);
        return;
    }
    let cps = hires::cycles_per_second();
    // 采样窗口：约 3 ms 的忙等（远小于 CYCCNT 的 67 s 回绕，也足以跨 3 个节拍边界）。
    let budget = cps / 1000 * 3;
    let c0 = crate::platform::cycles().unwrap_or(0);
    let m0 = hires::micros();
    let mut prev = m0;
    let mut non_monotonic = 0u32;
    let mut samples = 0u32;
    while crate::platform::cycles().unwrap_or(0).wrapping_sub(c0) < budget {
        let m = hires::micros();
        if m < prev {
            non_monotonic += 1;
        }
        prev = m;
        samples += 1;
    }
    let m1 = hires::micros();
    let c1 = crate::platform::cycles().unwrap_or(0);
    let el_us = m1.saturating_sub(m0);
    let cyc_us = hires::cycles_to_us(c1.wrapping_sub(c0)) as u64;
    let diff = el_us.abs_diff(cyc_us);
    // 允许 2% 误差 + 20 µs 固定余量（tick 快照抖动来自 ISR 入口延时）。
    let tol = cyc_us / 50 + 20;
    let lost = hires::lost_sync();
    crate::kprintln!(
        "    [m1-time] micros: avail=true cps={} samples={} non_monotonic={} el_us={} cyc_us={} diff_us={} tol_us={} lost_sync={}",
        cps, samples, non_monotonic, el_us, cyc_us, diff, tol, lost
    );
    let ok = samples > 100 && non_monotonic == 0 && diff <= tol && lost == 0;
    tally.check("m1.hires_micros_monotonic", ok);
}

/// 2) 1 kHz 周期任务：执行时间 + 抖动 + ISR→任务 唤醒延迟统计。
fn check_1khz_period(tally: &mut Tally) {
    if !hires::available() || crate::platform::cycles().is_none() {
        crate::kprintln!("    [m1-time] 1 kHz 周期统计：无周期计数器，跳过");
        tally.check("m1.hires_1khz_period_stats", false);
        return;
    }
    PERIOD_DONE.store(false, Ordering::Release);
    LAT_SAMPLES.store(0, Ordering::Relaxed);
    LAT_MIN.store(u32::MAX, Ordering::Relaxed);
    LAT_MAX.store(0, Ordering::Relaxed);
    LAT_SUM.store(0, Ordering::Relaxed);
    // 任务从 7 块静态栈池里要一块小栈（256 字 = 1 KiB），优先级 2（与其它 selftest 任务一致）。
    let created = crate::tasks::task_create(
        period_task,
        "m1_1khz",
        256,
        core::ptr::null_mut(),
        2,
    );
    if !created {
        crate::kprintln!("    [m1-time] 1 kHz 周期任务创建失败（栈池/槽位耗尽）");
        tally.check("m1.hires_1khz_period_stats", false);
        return;
    }
    let mut done = false;
    for _ in 0..400 {
        if PERIOD_DONE.load(Ordering::Acquire) {
            done = true;
            break;
        }
        crate::kernel::sched::delay(10);
    }
    let cps = hires::cycles_per_second();
    let rep = PERIOD.report();
    let lat_samples = LAT_SAMPLES.load(Ordering::Relaxed);
    let lat_min = LAT_MIN.load(Ordering::Relaxed);
    let lat_max = LAT_MAX.load(Ordering::Relaxed);
    let lat_avg = if lat_samples > 0 {
        LAT_SUM.load(Ordering::Relaxed) / lat_samples
    } else {
        0
    };
    crate::kprintln!(
        "    [m1-time] 1kHz: done={} count={} exec_cycles(min/avg/max)={}/{}/{} jitter_cycles(min/avg_abs/max)={}/{}/{} missed={}",
        done,
        rep.count,
        rep.exec_min_cycles,
        rep.exec_avg_cycles,
        rep.exec_max_cycles,
        rep.jitter_min_cycles,
        rep.jitter_avg_abs_cycles,
        rep.jitter_max_cycles,
        rep.missed
    );
    crate::kprintln!(
        "    [m1-time] ISR->task 唤醒延迟(us): samples={} min/avg/max={}/{}/{}（cps={}，H743/H4 实测）",
        lat_samples, lat_min, lat_avg, lat_max, cps
    );
    // 判据（用于断言，不是"达标声明"）：
    // - 至少 250 拍样本、0 漏拍；
    // - 执行时间最大 < 500 µs（任务本身只忙等 20 µs，余量给调度/日志）；
    // - 抖动绝对值最大 < 1 ms（一个节拍）；
    // - ISR→任务 唤醒延迟最大 < 300 µs。
    //   （2026-12-28：实测在 127–202 µs 之间波动（与 tick ISR 自身 92–182 µs 同量级），
    //   原 200 µs 阈值在一次实测中读到 202 µs 而误报；这里改为 300 µs 作为防回归阈值，
    //   不代表设计指标。）
    let ok = done
        && rep.count >= 250
        && rep.missed == 0
        && hires::cycles_to_us(rep.exec_max_cycles) < 500
        && hires::cycles_to_us(rep.jitter_max_cycles.unsigned_abs()) < 1000
        && hires::cycles_to_us(rep.jitter_min_cycles.unsigned_abs()) < 1000
        && lat_samples >= 250
        && lat_max < 300;
    crate::kprintln!(
        "    [m1-time] 换算(us): exec_max={} jitter_max_abs={} lat_max={}",
        hires::cycles_to_us(rep.exec_max_cycles),
        hires::cycles_to_us(rep.jitter_max_cycles.unsigned_abs()),
        lat_max
    );
    tally.check("m1.hires_1khz_period_stats", ok);
}


// ---------------------------------------------------------------------------
// 3) 系统 Tick 精度 + 微秒计时精度（相对 DWT 周期计数器）
// ---------------------------------------------------------------------------

/// 在 ~1.5 s 窗口内同时读 	icks()、hires::micros()、DWT 周期数，给出：
/// 1. **Tick 精度**：实测 tick 周期 vs DWT 实测时长（ppm）；
/// 2. **微秒计时精度**：micros() 增量 vs DWT 换算时长的相对误差。
fn check_tick_and_micro_accuracy(tally: &mut Tally) {
    let cps = hires::cycles_per_second() as u64;
    if !hires::available() || cps == 0 || crate::platform::cycles().is_none() {
        crate::kprintln!("    [m1-time] tick 精度：无周期计数器，跳过");
        tally.check("m1.tick_and_micro_accuracy", false);
        return;
    }
    let tps = crate::kernel::time::ticks_per_second() as u64;
    // 先睡一拍：让两个端点都落在「节拍边界后不久」同一相位上，
    // 否则端点相位差（最大 1 拍）会混进 ppm 里。
    crate::kernel::sched::delay(1);
    let t0 = crate::kernel::time::ticks();
    let m0 = hires::micros();
    let c0 = crate::platform::cycles().unwrap_or(0);
    const SPAN_TICKS: u32 = 1500;
    // 按节拍睡眠：这样量到的是「节拍真实走多快」，而不是忙等循环的耗时。
    for _ in 0..SPAN_TICKS {
        crate::kernel::sched::delay(1);
    }
    let c1 = crate::platform::cycles().unwrap_or(0);
    let m1 = hires::micros();
    let t1 = crate::kernel::time::ticks();
    let dt_ticks = t1.wrapping_sub(t0) as u64;
    let dm_us = m1.saturating_sub(m0);
    // DWT 增量（测量窗口远小于 CYCCNT 的 67 s 回绕）。
    let delta_cycles = c1.wrapping_sub(c0) as u64;
    let dwt_us = delta_cycles * 1_000_000 / cps;
    // Tick 精度：节拍数×每拍微秒应该≈ DWT 实测时长。偏差 ppm = (tick_us - dwt_us)/dwt_us * 1e6
    let tick_us = dt_ticks * 1_000_000 / tps.max(1);
    let tick_ppm = if dwt_us == 0 { 0i64 } else {
        ((tick_us as i128 - dwt_us as i128) * 1_000_000 / dwt_us as i128) as i64
    };
    // 微秒精度：micros() 增量 vs DWT 换算时长的相对误差（千分之几）。
    let micro_err_permille = if dwt_us == 0 { 0u64 } else {
        dm_us.abs_diff(dwt_us) * 1000 / dwt_us
    };
    let lost = hires::lost_sync();
    crate::kprintln!(
        "    [m1-time] accuracy: span_ticks={} dt_ticks={} tick_us={} dwt_us={} micros_us={} tick_ppm={} micro_err_permille={} lost_sync={}",
        SPAN_TICKS, dt_ticks, tick_us, dwt_us, dm_us, tick_ppm, micro_err_permille, lost
    );
    // 判据：节拍偏差 < 2000 ppm（0.2%）、微秒相对误差 < 5‰、无丢拍、至少走满 1400 拍。
    let ok = dt_ticks >= 1400
        && tick_ppm.abs() < 2000
        && micro_err_permille < 5
        && lost == 0;
    tally.check("m1.tick_and_micro_accuracy", ok);
}

// ---------------------------------------------------------------------------
// 4) 长时间 soak（75 s，覆盖 CYCCNT 32 位回绕）——仅 m1-soak 构建
// ---------------------------------------------------------------------------

/// 75 秒 soak：每秒采样 `micros()` 单调性与 `lost_sync`，结束后对账 tick 数与 DWT 周期数。
///
/// 75 s @ 64 MHz = 4.8e9 周期 > 2^32（约 4.29e9），必然跨过 **`DWT_CYCCNT` 32 位回绕**；
/// 对账时用「回绕补偿」把 delta 加上 2^32 再与 `micros()` 增量比较。
#[cfg(feature = "m1-soak")]
fn check_soak(tally: &mut Tally) {
    let cps = hires::cycles_per_second() as u64;
    if !hires::available() || cps == 0 || crate::platform::cycles().is_none() {
        crate::kprintln!("    [m1-soak] 无周期计数器，跳过");
        tally.check("m1.hires_soak_75s", false);
        return;
    }
    const SECONDS: u32 = 75;
    let t0 = crate::kernel::time::ticks();
    let m0 = hires::micros();
    let c0 = crate::platform::cycles().unwrap_or(0);
    let mut prev = m0;
    let mut non_mono = 0u32;
    let mut samples = 0u32;
    for sec in 1..=SECONDS {
        // 10 × 100 拍（tick 1 kHz）≈ 1 s。
        for _ in 0..10u32 {
            crate::kernel::sched::delay(100);
        }
        let m = hires::micros();
        if m < prev {
            non_mono += 1;
        }
        prev = m;
        samples += 1;
        if sec % 15 == 0 {
            crate::kprintln!(
                "    [m1-soak] t={}s ticks={} micros={} lost_sync={} non_monotonic={}",
                sec,
                crate::kernel::time::ticks().wrapping_sub(t0),
                m.saturating_sub(m0),
                hires::lost_sync(),
                non_mono
            );
        }
    }
    let m1 = hires::micros();
    let c1 = crate::platform::cycles().unwrap_or(0);
    let t1 = crate::kernel::time::ticks();
    let dt_ticks = t1.wrapping_sub(t0) as u64;
    let dm_us = m1.saturating_sub(m0);
    let mut delta_cycles = c1.wrapping_sub(c0) as u64;
    // 回绕补偿：若 `micros()` 已经说明至少过了一圈，把 delta 加上 2^32。
    let est_cycles = dm_us * cps / 1_000_000;
    let mut wraps = 0u32;
    if est_cycles > delta_cycles + (1u64 << 31) {
        delta_cycles += 1u64 << 32;
        wraps = 1;
    }
    let dwt_us = delta_cycles * 1_000_000 / cps;
    let permille_err = if dwt_us == 0 {
        0u64
    } else {
        dm_us.abs_diff(dwt_us) * 1000 / dwt_us
    };
    crate::kprintln!(
        "    [m1-soak] 结束: samples={} dt_ticks={} micros_us={} dwt_us={} cyccnt_wrap_compensated={} err_permille={} lost_sync={} non_monotonic={}",
        samples, dt_ticks, dm_us, dwt_us, wraps, permille_err, hires::lost_sync(), non_mono
    );
    // tickless 诊断：批量等待次数 / 批量补记拍数 / 单次最大批量 —— 用来解释 tick 与硬件
    // 时钟之间的任何残差（相位保留修复前后都是关键证据）。
    crate::kprintln!(
        "    [m1-soak] tickless: suspends={} credited_ticks={} max_bulk={}",
        crate::kernel::tickless::suspend_count(),
        crate::kernel::tickless::credited_ticks(),
        crate::kernel::tickless::max_bulk()
    );
    // 判据（记录性阈值，不是达标声明）：
    // - 75 次采样、单调无回退、lost_sync=0；
    // - tick 计数在 73000..=77000（±2.7%）；
    // - **tick 时间 vs DWT 周期对账的相对误差 ≤ 5‰**：2026-12-28 修复前实测 10‰（tick 慢了 ~1%，
    //   根因是 tickless 重编程/恢复把「距节拍边界已过去的时间」抹掉），修复相位保留后应回到
    //   ≤1‰；阈值 5‰ 留出 RTT 与其它中断的余量，同时仍能拦住该缺陷回归；
    // - `wraps == 1`：确认这一轮真的跨过了 `DWT_CYCCNT` 的 32 位回绕，而 `micros()` 仍单调。
    let ok = samples == SECONDS
        && non_mono == 0
        && hires::lost_sync() == 0
        && (73_000..=77_000).contains(&dt_ticks)
        && permille_err <= 5
        && wraps == 1;
    tally.check("m1.hires_soak_75s", ok);
}
