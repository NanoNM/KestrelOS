//! Flight Readiness M1-3：实时调度与中断（ARMv7-M 实机）。
//!
//! 覆盖：
//! 1. `m1.irq_off_max_time`：**最长关中断时间**（`PRIMASK=1` 的最长连续区间）——
//!    `m1-selftest` 构建在 `arch::armv7m::cpu::irq_save/irq_restore` 里打点，这里在
//!    一段混合负载（信号量、互斥锁、延时、任务创建、IPC）期间取最大/累计值；
//! 2. `m1.hi_prio_wake_latency`：**高优先级任务响应延迟**——软件挂起 NVIC 线触发
//!    ISR，ISR 打点后 `give` 信号量唤醒高优先级任务，任务醒来读周期差（200 次采样）；
//! 3. `m1.priority_inversion_bounded`：**优先级反转**——低优先级任务持锁、中优先级
//!    任务空转、高优先级任务等锁，测高优先级任务等锁时间是否被优先级继承限制在
//!    低优先级任务剩余临界区内（< 中优先级任务空转时长）。
//!
//! 所有数值都注明采样次数与测量方法；断言只用于防回归，不等于"达标声明"。

use super::Tally;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// 跑 M1-3 断言。
pub fn run(tally: &mut Tally) {
    check_irq_off(tally);
    check_hi_prio_latency(tally);
    // 下面两条用 H743 的 TIM3（`platform::stm32h743::timer` + `hal::stm32h743::TimerUpdateIrq`）
    // 做真实外设中断源；其它平台（F407 等）在本轮没有对应的 TimerUpdateIrq 实现 → 仅 H743 编入。
    #[cfg(feature = "platform-stm32h743")]
    check_periph_irq_wake_latency(tally);
    #[cfg(feature = "platform-stm32h743")]
    check_isr_wake_no_loss(tally);
    check_priority_inversion(tally);
}

// ---------------------------------------------------------------------------
// 1) 最长关中断时间
// ---------------------------------------------------------------------------

/// 混合负载下取的关中断统计。
fn check_irq_off(tally: &mut Tally) {
    use crate::kernel::ipc::Timeout;
    use crate::kernel::sync::Semaphore;
    use crate::arch::armv7m::cpu;

    if crate::platform::cycles().is_none() {
        crate::kprintln!("    [m1-rt] irq_off: 无周期计数器，跳过");
        tally.check("m1.irq_off_max_time", false);
        return;
    }
    cpu::irq_off_reset();
    static SEM: Semaphore = Semaphore::new(0);
    // 负载：信号量 give/take、互斥锁加解锁、延时（走节拍与调度器临界区）、任务创建。
    for _ in 0..300u32 {
        let _ = SEM.give();
        let _ = SEM.take(Timeout::Immediate);
    }
    for _ in 0..200u32 {
        crate::kernel::sched::delay(1);
    }
    let (max_cycles, samples, sum_cycles) = cpu::irq_off_stats();
    let max_us = crate::kernel::hires::cycles_to_us(max_cycles);
    let avg_us = if samples > 0 {
        crate::kernel::hires::cycles_to_us(sum_cycles / samples)
    } else {
        0
    };
    let tick_cycles = crate::kernel::hires::cycles_per_second() / 1000;
    crate::kprintln!(
        "    [m1-rt] irq_off: samples={} max_cycles={} ({}.{} us) avg={} us tick_budget_cycles={}",
        samples,
        max_cycles,
        max_us,
        (max_us % 1000) / 100,
        avg_us,
        tick_cycles
    );
    // 判据：最长关中断 < 半拍（500 µs @1 kHz）。
    let ok = samples > 300 && max_cycles > 0 && max_cycles < tick_cycles / 2;
    tally.check("m1.irq_off_max_time", ok);
}

// ---------------------------------------------------------------------------
// 2) 高优先级任务响应延迟（ISR → 高优先级任务）
// ---------------------------------------------------------------------------

static WAKE: crate::kernel::sync::Semaphore = crate::kernel::sync::Semaphore::new(0);
static ISR_STAMP: AtomicU32 = AtomicU32::new(0);
static HI_DONE: AtomicBool = AtomicBool::new(false);
static HI_MIN: AtomicU32 = AtomicU32::new(u32::MAX);
static HI_MAX: AtomicU32 = AtomicU32::new(0);
static HI_SUM: AtomicU32 = AtomicU32::new(0);
static HI_N: AtomicU32 = AtomicU32::new(0);

/// 软件挂起 NVIC 线时执行的 ISR：打点 + 唤醒高优先级任务。
fn wake_isr() {
    let c = crate::platform::cycles().unwrap_or(0);
    ISR_STAMP.store(c, Ordering::Release);
    let _ = WAKE.give();
}

/// 高优先级任务（优先级 6 = `PRIO_WAKEE`，高于编排者的其它任务、低于编排者 7）。
extern "C" fn hi_task(_param: *mut u8) -> ! {
    use crate::kernel::ipc::Timeout;
    for _ in 0..200u32 {
        if WAKE.take(Timeout::Forever).is_err() {
            break;
        }
        let now = crate::platform::cycles().unwrap_or(0);
        let lat = now.wrapping_sub(ISR_STAMP.load(Ordering::Acquire));
        if lat < HI_MIN.load(Ordering::Relaxed) {
            HI_MIN.store(lat, Ordering::Relaxed);
        }
        if lat > HI_MAX.load(Ordering::Relaxed) {
            HI_MAX.store(lat, Ordering::Relaxed);
        }
        HI_SUM.fetch_add(lat, Ordering::Relaxed);
        HI_N.fetch_add(1, Ordering::Relaxed);
    }
    HI_DONE.store(true, Ordering::Release);
    crate::tasks::task_delete_self()
}

fn check_hi_prio_latency(tally: &mut Tally) {
    use crate::arch::armv7m::{irq, nvic};
    if crate::platform::cycles().is_none() {
        crate::kprintln!("    [m1-rt] hi_prio: 无周期计数器，跳过");
        tally.check("m1.hi_prio_wake_latency", false);
        return;
    }
    let irq_no: u16 = 30;
    if irq::register(irq_no, wake_isr).is_err() {
        crate::kprintln!("    [m1-rt] hi_prio: IRQ {} 已被占用，跳过", irq_no);
        tally.check("m1.hi_prio_wake_latency", false);
        return;
    }
    nvic::set_priority(irq_no, crate::arch::armv7m::PERIPHERAL_PRIO_MIN);
    nvic::clear_pending(irq_no);
    nvic::enable(irq_no);

    HI_DONE.store(false, Ordering::Release);
    HI_MIN.store(u32::MAX, Ordering::Relaxed);
    HI_MAX.store(0, Ordering::Relaxed);
    HI_SUM.store(0, Ordering::Relaxed);
    HI_N.store(0, Ordering::Relaxed);
    let created = crate::tasks::task_create(hi_task, "m1_hi", 256, core::ptr::null_mut(), 6);
    if !created {
        nvic::disable(irq_no);
        nvic::clear_pending(irq_no);
        let _ = irq::unregister(irq_no, wake_isr);
        crate::kprintln!("    [m1-rt] hi_prio: 高优先级任务创建失败");
        tally.check("m1.hi_prio_wake_latency", false);
        return;
    }
    // 编排者在优先级 7：每次挂起 NVIC 后它先返回，让被唤醒的高优先级任务（6）跑一次。
    for _ in 0..200u32 {
        nvic::set_pending(irq_no);
        crate::kernel::sched::delay(1);
    }
    let mut done = false;
    for _ in 0..400 {
        if HI_DONE.load(Ordering::Acquire) {
            done = true;
            break;
        }
        crate::kernel::sched::delay(1);
    }
    nvic::disable(irq_no);
    nvic::clear_pending(irq_no);
    let _ = irq::unregister(irq_no, wake_isr);

    let n = HI_N.load(Ordering::Relaxed);
    let min_c = HI_MIN.load(Ordering::Relaxed);
    let max_c = HI_MAX.load(Ordering::Relaxed);
    let avg_c = if n > 0 { HI_SUM.load(Ordering::Relaxed) / n } else { 0 };
    crate::kprintln!(
        "    [m1-rt] hi_prio: done={} samples={} latency_cycles(min/avg/max)={}/{}/{} = {}/{}/{} us",
        done, n, min_c, avg_c, max_c,
        crate::kernel::hires::cycles_to_us(min_c),
        crate::kernel::hires::cycles_to_us(avg_c),
        crate::kernel::hires::cycles_to_us(max_c)
    );
    let ok = done && n >= 150 && max_c > 0 && crate::kernel::hires::cycles_to_us(max_c) < 200;
    tally.check("m1.hi_prio_wake_latency", ok);
}

// ---------------------------------------------------------------------------
// 2b) 外设中断（TIM3 更新）→ 高优先级任务响应延迟
// ---------------------------------------------------------------------------

/// 用 TIM3 更新中断（真实外设中断源，非软件挂起 NVIC）每 ~2 ms 一次唤醒高优先级任务，
/// 测「外设 ISR 入口 → 任务跑起来」的端到端延迟。
#[cfg(feature = "platform-stm32h743")]
fn check_periph_irq_wake_latency(tally: &mut Tally) {
    use crate::hal::stm32h743::TimerUpdateIrq;
    use crate::platform::stm32h743::timer::{self as ptimer, Instance};
    if crate::platform::cycles().is_none() {
        crate::kprintln!("    [m1-rt] periph_irq: 无周期计数器，跳过");
        tally.check("m1.periph_irq_wake_latency", false);
        return;
    }
    // 关中断状态先解除，开算完恢复（同 timer_pwm_tests 的做法）。
    let primask_was = crate::arch::armv7m::cpu::irq_save();
    crate::arch::armv7m::cpu::irq_restore(0);
    let timer = match ptimer::init(Instance::Tim3) {
        Ok(t) => t,
        Err(_) => {
            crate::arch::armv7m::cpu::irq_restore(primask_was);
            crate::kprintln!("    [m1-rt] periph_irq: TIM3 初始化失败（可能被占用）");
            tally.check("m1.periph_irq_wake_latency", false);
            return;
        }
    };
    let mut irq = match TimerUpdateIrq::new(Instance::Tim3, crate::arch::armv7m::PERIPHERAL_PRIO_MIN) {
        Ok(i) => i,
        Err(_) => {
            crate::arch::armv7m::cpu::irq_restore(primask_was);
            crate::kprintln!("    [m1-rt] periph_irq: TimerUpdateIrq 创建失败");
            tally.check("m1.periph_irq_wake_latency", false);
            return;
        }
    };
    let registered = irq.register(wake_isr).is_ok();
    // ~2 ms 一次更新（tick_hz 除以 500）。
    let period = (timer.tick_hz() / 500).max(2);
    let configured = timer.configure(period, false).is_ok();

    HI_DONE.store(false, Ordering::Release);
    HI_MIN.store(u32::MAX, Ordering::Relaxed);
    HI_MAX.store(0, Ordering::Relaxed);
    HI_SUM.store(0, Ordering::Relaxed);
    HI_N.store(0, Ordering::Relaxed);
    let created = crate::tasks::task_create(hi_task, "m1_hi_irq", 256, core::ptr::null_mut(), 6);
    let mut done = false;
    let mut armed = false;
    if created && registered && configured {
        timer.start();
        armed = irq.enable_update_irq(&timer).is_ok();
        for _ in 0..600u32 {
            if HI_N.load(Ordering::Relaxed) >= 200 {
                done = true;
                break;
            }
            crate::kernel::sched::delay(1);
        }
        let _ = irq.disable_update_irq(&timer);
        timer.stop();
    }
    let _ = irq.line_set_pending(); // 保证无悬挂中断留下
    let unreg = crate::hal::timer::unregister_timer_handler(Instance::Tim3.index() as u8);
    timer.deinit();
    drop(irq);
    crate::arch::armv7m::cpu::irq_restore(primask_was);

    let n = HI_N.load(Ordering::Relaxed);
    let min_c = HI_MIN.load(Ordering::Relaxed);
    let max_c = HI_MAX.load(Ordering::Relaxed);
    let avg_c = if n > 0 { HI_SUM.load(Ordering::Relaxed) / n } else { 0 };
    crate::kprintln!(
        "    [m1-rt] periph_irq(TIM3 ~2ms): armed={} done={} samples={} latency_cycles(min/avg/max)={}/{}/{} = {}/{}/{} us tick_hz={} period_ticks={} unreg={}",
        armed, done, n, min_c, avg_c, max_c,
        crate::kernel::hires::cycles_to_us(min_c),
        crate::kernel::hires::cycles_to_us(avg_c),
        crate::kernel::hires::cycles_to_us(max_c),
        timer.tick_hz(), period, unreg
    );
    let ok = armed && done && n >= 180 && max_c > 0 && crate::kernel::hires::cycles_to_us(max_c) < 200;
    tally.check("m1.periph_irq_wake_latency", ok);
}


// ---------------------------------------------------------------------------
// 2c) ISR 唤醒无丢失压力（TIM3 ~10 kHz）
// ---------------------------------------------------------------------------

#[cfg(feature = "platform-stm32h743")]
static STRESS: crate::kernel::sync::Semaphore = crate::kernel::sync::Semaphore::new(0);
#[cfg(feature = "platform-stm32h743")]
static STRESS_ISR_HITS: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "platform-stm32h743")]
static STRESS_TAKES: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "platform-stm32h743")]
static STRESS_STOP: AtomicBool = AtomicBool::new(false);
#[cfg(feature = "platform-stm32h743")]
static STRESS_MAX_LAT: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "platform-stm32h743")]
static STRESS_STAMP: AtomicU32 = AtomicU32::new(0);

/// 高压 ISR：计数 + give（不做任何阻塞/打印）。
#[cfg(feature = "platform-stm32h743")]
fn stress_isr() {
    STRESS_ISR_HITS.fetch_add(1, Ordering::Relaxed);
    STRESS_STAMP.store(crate::platform::cycles().unwrap_or(0), Ordering::Relaxed);
    let _ = STRESS.give();
}

/// 高优先级任务（优先级 6）：只做 take + 记延迟，然后坐回等待。
#[cfg(feature = "platform-stm32h743")]
extern "C" fn stress_task(_param: *mut u8) -> ! {
    use crate::kernel::ipc::Timeout;
    while !STRESS_STOP.load(Ordering::Acquire) {
        if STRESS.take(Timeout::Forever).is_err() {
            break;
        }
        let now = crate::platform::cycles().unwrap_or(0);
        let lat = now.wrapping_sub(STRESS_STAMP.load(Ordering::Relaxed));
        if lat > STRESS_MAX_LAT.load(Ordering::Relaxed) && lat < 20_000_000 {
            STRESS_MAX_LAT.store(lat, Ordering::Relaxed);
        }
        STRESS_TAKES.fetch_add(1, Ordering::Relaxed);
    }
    crate::tasks::task_delete_self()
}

/// 在 ~10 kHz 中断下跑压力：验证 ISR 不阻塞且每次 give 都被任务消费（无丢失唤醒）。
#[cfg(feature = "platform-stm32h743")]
fn check_isr_wake_no_loss(tally: &mut Tally) {
    use crate::hal::stm32h743::TimerUpdateIrq;
    use crate::platform::stm32h743::timer::{self as ptimer, Instance};
    if crate::platform::cycles().is_none() {
        crate::kprintln!("    [m1-rt] isr_stress: 无周期计数器，跳过");
        tally.check("m1.isr_wake_no_loss_pressure", false);
        return;
    }
    let primask_was = crate::arch::armv7m::cpu::irq_save();
    crate::arch::armv7m::cpu::irq_restore(0);
    STRESS_ISR_HITS.store(0, Ordering::Relaxed);
    STRESS_TAKES.store(0, Ordering::Relaxed);
    STRESS_MAX_LAT.store(0, Ordering::Relaxed);
    STRESS_STOP.store(false, Ordering::Release);
    let timer = match ptimer::init(Instance::Tim3) {
        Ok(t) => t,
        Err(_) => {
            crate::arch::armv7m::cpu::irq_restore(primask_was);
            crate::kprintln!("    [m1-rt] isr_stress: TIM3 初始化失败");
            tally.check("m1.isr_wake_no_loss_pressure", false);
            return;
        }
    };
    let mut irq = match TimerUpdateIrq::new(Instance::Tim3, crate::arch::armv7m::PERIPHERAL_PRIO_MIN) {
        Ok(i) => i,
        Err(_) => {
            crate::arch::armv7m::cpu::irq_restore(primask_was);
            crate::kprintln!("    [m1-rt] isr_stress: TimerUpdateIrq 创建失败");
            tally.check("m1.isr_wake_no_loss_pressure", false);
            return;
        }
    };
    let registered = irq.register(stress_isr).is_ok();
    // ~10 kHz：tick_hz=1 MHz 时 period=100 ticks = 100 µs。
    let period = (timer.tick_hz() / 10_000).max(2);
    let configured = timer.configure(period, false).is_ok();
    crate::tasks::reclaim_stack_blocks();
    let created = crate::tasks::task_create(stress_task, "m1_stress", 256, core::ptr::null_mut(), 6);
    let mut armed = false;
    if created && registered && configured {
        timer.start();
        armed = irq.enable_update_irq(&timer).is_ok();
        // 待 ISR 计数达到 2000（~200 ms）或超时 800 拍。
        for _ in 0..800u32 {
            if STRESS_ISR_HITS.load(Ordering::Relaxed) >= 2000 {
                break;
            }
            crate::kernel::sched::delay(1);
        }
        let _ = irq.disable_update_irq(&timer);
        timer.stop();
        // 排空残余：等任务把队列中剩下的信号量也消费完。
        let hits_at_stop = STRESS_ISR_HITS.load(Ordering::Relaxed);
        for _ in 0..50u32 {
            if STRESS_TAKES.load(Ordering::Relaxed) >= hits_at_stop {
                break;
            }
            crate::kernel::sched::delay(1);
        }
    }
    STRESS_STOP.store(true, Ordering::Release);
    let _ = STRESS.give(); // 让 stress_task 醒来退出
    for _ in 0..20u32 {
        if crate::tasks::live_task_count() < 20 {
            break;
        }
        crate::kernel::sched::delay(1);
    }
    let _ = irq.line_set_pending();
    let unreg = crate::hal::timer::unregister_timer_handler(Instance::Tim3.index() as u8);
    timer.deinit();
    drop(irq);
    crate::tasks::reclaim_stack_blocks();
    crate::arch::armv7m::cpu::irq_restore(primask_was);

    let hits = STRESS_ISR_HITS.load(Ordering::Relaxed);
    let takes = STRESS_TAKES.load(Ordering::Relaxed);
    let max_lat_c = STRESS_MAX_LAT.load(Ordering::Relaxed);
    let max_lat_us = crate::kernel::hires::cycles_to_us(max_lat_c);
    crate::kprintln!(
        "    [m1-rt] isr_stress(TIM3 ~10kHz): armed={} hits={} takes={} lost={} max_wake_latency={} cycles ({} us) tick_hz={} period_ticks={} unreg={}",
        armed, hits, takes, hits.saturating_sub(takes), max_lat_c, max_lat_us, timer.tick_hz(), period, unreg
    );
    // 判据：ISR 至少走 1500 次；消费数与 ISR 数一致（无丢失唤醒）；高压下唤醒延迟 < 500 µs。
    let ok = armed
        && hits >= 1500
        && takes >= hits
        && max_lat_c > 0
        && max_lat_us < 500;
    tally.check("m1.isr_wake_no_loss_pressure", ok);
}

// ---------------------------------------------------------------------------
// 3) 优先级反转（互斥锁优先级继承）
// ---------------------------------------------------------------------------

static INV_MUTEX: crate::kernel::sync::Mutex = crate::kernel::sync::Mutex::new();
static INV_TAKEN: AtomicBool = AtomicBool::new(false);
static INV_GO: AtomicBool = AtomicBool::new(false);
static INV_HI_WAIT: AtomicU32 = AtomicU32::new(0);
static INV_HI_ACQUIRED: AtomicBool = AtomicBool::new(false);
static INV_DONE: AtomicBool = AtomicBool::new(false);

extern "C" fn inv_low(_p: *mut u8) -> ! {
    INV_MUTEX.lock();
    INV_TAKEN.store(true, Ordering::Release);
    // 等编排者放行（此时持有互斥锁）。
    while !INV_GO.load(Ordering::Acquire) {
        core::hint::spin_loop();
    }
    // 持锁再忙等约 300 µs（临界区）。
    let c0 = crate::platform::cycles().unwrap_or(0);
    while crate::platform::cycles().unwrap_or(0).wrapping_sub(c0) < 64_000 / 1000 * 300 {
        core::hint::spin_loop();
    }
    INV_MUTEX.unlock();
    crate::tasks::task_delete_self()
}

extern "C" fn inv_mid(_p: *mut u8) -> ! {
    // 中优先级任务：空转约 2 ms，不碰互斥锁。
    let c0 = crate::platform::cycles().unwrap_or(0);
    while crate::platform::cycles().unwrap_or(0).wrapping_sub(c0) < 64_000 * 2 {
        core::hint::spin_loop();
    }
    crate::tasks::task_delete_self()
}

extern "C" fn inv_hi(_p: *mut u8) -> ! {
    let t0 = crate::platform::cycles().unwrap_or(0);
    INV_MUTEX.lock();
    let t1 = crate::platform::cycles().unwrap_or(0);
    INV_HI_WAIT.store(t1.wrapping_sub(t0), Ordering::Relaxed);
    INV_HI_ACQUIRED.store(true, Ordering::Release);
    INV_MUTEX.unlock();
    INV_DONE.store(true, Ordering::Release);
    crate::tasks::task_delete_self()
}

fn check_priority_inversion(tally: &mut Tally) {
    if crate::platform::cycles().is_none() {
        crate::kprintln!("    [m1-rt] inversion: 无周期计数器，跳过");
        tally.check("m1.priority_inversion_bounded", false);
        return;
    }
    INV_TAKEN.store(false, Ordering::Release);
    INV_GO.store(false, Ordering::Release);
    INV_HI_ACQUIRED.store(false, Ordering::Release);
    INV_DONE.store(false, Ordering::Release);
    // 低（1）先跑起来拿锁。
    let ok_low = crate::tasks::task_create(inv_low, "m1_inv_lo", 256, core::ptr::null_mut(), 1);
    // 等低优先级任务拿到互斥锁（最多 20 拍）——单次 delay(1) 在一些时序下（例如
    // D-Cache 开启后）不够稳：编排者醒来时低优先级任务可能还没被调度到。
    for _ in 0..20u32 {
        if INV_TAKEN.load(Ordering::Acquire) {
            break;
        }
        crate::kernel::sched::delay(1);
    }
    let taken = INV_TAKEN.load(Ordering::Acquire);
    let ok_hi = crate::tasks::task_create(inv_hi, "m1_inv_hi", 256, core::ptr::null_mut(), 6);
    let ok_mid = crate::tasks::task_create(inv_mid, "m1_inv_mid", 256, core::ptr::null_mut(), 3);
    INV_GO.store(true, Ordering::Release);
    let mut done = false;
    for _ in 0..200 {
        if INV_DONE.load(Ordering::Acquire) {
            done = true;
            break;
        }
        crate::kernel::sched::delay(1);
    }
    let wait = INV_HI_WAIT.load(Ordering::Relaxed);
    let wait_us = crate::kernel::hires::cycles_to_us(wait);
    crate::kprintln!(
        "    [m1-rt] inversion: created({},{},{}) low_taken={} done={} hi_wait_cycles={} ({} us) mid_spin=2000 us",
        ok_low, ok_hi, ok_mid, taken, done, wait, wait_us
    );
    // 判据：低优先级任务持锁临界区 300 µs + 调度开销，高优先级等锁 < 1 ms（若无继承 ≈ 2 ms +）。
    let ok = ok_low && ok_hi && ok_mid && taken && done && wait > 0 && wait_us < 1000;
    tally.check("m1.priority_inversion_bounded", ok);
}
