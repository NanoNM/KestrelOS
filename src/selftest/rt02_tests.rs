//! RT-02 实时路径剖析与实时性测量（H743 实机）。
//!
//! 两类内容：
//!
//! **A. 分段剖析（仅 `rt-profile` 构建）**
//! 1. [`profile_window`]：跑一段"每拍唤醒一个任务"的负载（1 kHz），把节拍中断 / 调度 /
//!    上下文切换 / 临界区各分段的最小/平均/P50/P99/最大耗时打出来（单位 CPU 周期）；
//! 2. [`op_microbench`]：在任务上下文里量几个临界区密集的内核操作（信号量 give、互斥锁、
//!    通知、队列发送）的耗时分布。
//!
//! **B. 独立测量基准（RT-02.4 新增，任何 `m1-selftest` 构建都跑）**
//! 3. [`isr_to_task_latency`]：**纯 ISR→任务唤醒延迟**——软件挂起一条 NVIC 线，ISR 里打
//!    DWT 时间戳后 `give` 一个信号量；被唤醒任务的优先级**高于**编排者，所以中断返回时
//!    PendSV 立即切过去，测量端不再混入"编排者先跑一段/等下一拍"的时间（与既有
//!    `m1.hi_prio_wake_latency` 的区别正在这里，那个指标把编排者的 `delay(1)` 路径也算进去了）；
//! 4. [`tick_jitter`]：**1 kHz Tick 抖动**——一个高于编排者的周期任务 `delay(1)` 跑 300 拍，
//!    用 DWT 记每次唤醒时刻，统计"唤醒间隔 − 标称 1 ms"的抖动（min/avg_abs/max）；
//! 5. [`api_request_latency`]：**请求 API 延迟**——任务级一次性往返（发送 → 对端任务收到并应答 →
//!    原任务收到应答）的端到端延迟，作为"请求/响应"型 API（队列 + 信号量）的独立基线。

use super::Tally;

/// 分段剖析窗口：拍数与负载。
const WINDOW_TICKS: u32 = 1000;

/// 跑 RT-02 测量与剖析。
pub fn run(tally: &mut Tally) {
    #[cfg(feature = "rt-profile")]
    {
        profile_window();
        op_microbench(tally);
    }
    #[cfg(not(feature = "rt-profile"))]
    {
        let _ = tally;
        crate::kprintln!("    [rt02] 未启用 rt-profile（分段剖析关闭），跳过");
    }
    // RT-02.4 的独立测量基准：与 rt-profile 无关，任何 m1-selftest 构建都跑。
    isr_to_task_latency(tally);
    tick_jitter(tally);
    api_request_latency(tally);
}

/// 打印一个分段的统计行（只报周期数：64 MHz 下 1 µs = 64 周期，换算留给报告）。
///
/// 参数刻意压到 7 个：本项目的 `kprintln!` 格式化在调用者栈上分配缓冲区，自测编排者任务的栈
/// 已经用掉约 1/3，少几个格式化参数就少一份溢出风险。
#[cfg(feature = "rt-profile")]
fn print_stage(stage: usize) {
    use crate::kernel::rtprof;
    let s = rtprof::snapshot(stage);
    if s.count == 0 {
        return;
    }
    crate::kprintln!(
        "    [rt02-prof] {:<22} n={:<6} min={:<6} avg={:<6} p50={:<6} p99={:<6} max={:<6} cycles",
        rtprof::stage_name(stage),
        s.count,
        s.min,
        s.avg,
        s.p50,
        s.p99,
        s.max,
    );
}

/// 剖析窗口：1000 个节拍，每拍用 `delay(1)` 让编排者阻塞再被唤醒（每拍一次切换）。
#[cfg(feature = "rt-profile")]
fn profile_window() {
    use crate::kernel::rtprof;
    if crate::platform::cycles().is_none() {
        crate::kprintln!("    [rt02] 无周期计数器，跳过分段剖析");
        return;
    }
    rtprof::reset();
    // RT-02 独立项 A 的测量条件：前序 M1 用例在结束时会**把 Cache 关掉**（回到无 Cache 基准），
    // 所以这里按 feature 重新打开"取指配置"（I-Cache + Flash 预取），使 `h743-fast-fetch` 的
    // A/B 对比真的作用在剖析窗口里。D-Cache 保持关闭（与本轮所有测量一致）。
    #[cfg(all(feature = "platform-stm32h743", feature = "h743-fast-fetch"))]
    {
        let _ = crate::platform::stm32h743::clock::enable_flash_prefetch();
        crate::platform::stm32h743::cache::enable_icache_only();
    }
    // 上限测量（`rt02-measure-dcache`）：在窗口里连 D-Cache 一起打开，窗口结束写回并关闭。
    // 只用于回答"如果数据访问也命中 Cache 会怎样"，不是一个默认配置提案。
    #[cfg(all(feature = "platform-stm32h743", feature = "rt02-measure-dcache"))]
    {
        crate::platform::stm32h743::cache::enable_icache_dcache();
    }
    // 编排者任务自己的栈水位：`rt-profile` 构建下如果这里贴近上限，说明打印本身就可能是
    // "栈溢出"的来源，必须让报告能看出来（而不是被当成内核缺陷）。
    {
        let cur = crate::kernel::sched::current_index();
        if let Some(s) = crate::tasks::task_stats(cur) {
            crate::kprintln!(
                "    [rt02-prof] stack: name={} used={} cap={} words",
                s.name,
                s.stack_used_words,
                s.stack_capacity_words
            );
        }
    }
    for _ in 0..WINDOW_TICKS {
        crate::kernel::sched::delay(1);
    }
    // 测量环境（RT-02 报告要求的"统一测试条件"）：主频 / 时钟源 / Flash 等待周期 / Cache 状态 / 任务数。
    #[cfg(feature = "platform-stm32h743")]
    {
        use crate::platform::stm32h743::clock;
        let info = clock::info();
        let acr = clock::registers().flash_acr;
        let (icache, dcache) = crate::platform::stm32h743::cache::cache_state();
        crate::kprintln!(
            "    [rt02-prof] env: sysclk={} cpu={} hclk={} pclk1={} pclk2={}",
            info.sysclk_hz,
            info.cpu_hz,
            info.hclk_hz,
            info.pclk1_hz,
            info.pclk2_hz
        );
        crate::kprintln!(
            "    [rt02-prof] env2: source={:?} flash_acr={:#010x} icache={} dcache={} tasks={}",
            info.source,
            acr,
            icache,
            dcache,
            crate::kernel::sched::task_count()
        );
    }
    crate::kprintln!(
        "    [rt02-prof] window: ticks={} load=delay(1)/每拍  cpu_hz={}",
        WINDOW_TICKS,
        crate::kernel::hires::cycles_per_second()
    );
    for stage in 0..rtprof::STAGES {
        print_stage(stage);
    }
    // 窗口结束：如果临时打开过 D-Cache，写回并关闭（回到无 Cache 基准，不影响后续用例）。
    #[cfg(all(feature = "platform-stm32h743", feature = "rt02-measure-dcache"))]
    {
        crate::platform::stm32h743::cache::clean_invalidate_all();
        crate::platform::stm32h743::cache::disable_icache_dcache();
    }
}

/// 任务上下文的关键内核操作微基准（各 200–500 次）。
#[cfg(feature = "rt-profile")]
fn op_microbench(tally: &mut Tally) {
    use crate::kernel::rtprof;
    use crate::kernel::sync::{Mutex, Semaphore};

    if crate::platform::cycles().is_none() {
        tally.check("rt02.op_microbench", false);
        return;
    }
    static SEM: Semaphore = Semaphore::new(0);
    static MUTEX: Mutex = Mutex::new();
    static QUEUE: crate::kernel::ipc::Queue<8, 1> = crate::kernel::ipc::Queue::new();

    // 信号量 give（无等待者 → 只有临界区 + 记账）。
    for _ in 0..500u32 {
        let t0 = rtprof::stamp();
        let _ = SEM.give();
        rtprof::record(rtprof::SEG_OP_SEM_GIVE, rtprof::stamp().wrapping_sub(t0));
    }
    // 互斥锁 lock + unlock（无竞争）。
    for _ in 0..500u32 {
        let t0 = rtprof::stamp();
        MUTEX.lock();
        rtprof::record(rtprof::SEG_OP_MUTEX_LOCK, rtprof::stamp().wrapping_sub(t0));
        MUTEX.unlock();
    }
    // 任务通知给一个不在等待的任务（临界区 + 派发判断）。
    for _ in 0..500u32 {
        let t0 = rtprof::stamp();
        let _ = crate::kernel::sched::notify_give(0);
        rtprof::record(rtprof::SEG_OP_NOTIFY_GIVE, rtprof::stamp().wrapping_sub(t0));
    }
    // 队列非阻塞发送（自己独占的队列，前 8 次入队、其余走"满"分支）。
    for _ in 0..500u32 {
        let t0 = rtprof::stamp();
        let _ = QUEUE.try_send(&[42]);
        rtprof::record(rtprof::SEG_OP_QUEUE_SEND, rtprof::stamp().wrapping_sub(t0));
    }
    // `delay(1)` 的两段：阻塞前段（进临界区 → 置阻塞 → 请求切换）与唤醒后段。
    // 这两段一起构成"1 kHz 周期任务"的实际工作路径，也是抖动的主要来源。
    for _ in 0..300u32 {
        let t0 = rtprof::stamp();
        crate::kernel::sched::delay(1);
        let t1 = rtprof::stamp();
        rtprof::record(rtprof::SEG_OP_DELAY1, t1.wrapping_sub(t0));
    }
    crate::kprintln!("    [rt02-prof] op microbench (task context, 500 samples each):");
    for stage in [
        rtprof::SEG_OP_SEM_GIVE,
        rtprof::SEG_OP_MUTEX_LOCK,
        rtprof::SEG_OP_NOTIFY_GIVE,
        rtprof::SEG_OP_QUEUE_SEND,
        rtprof::SEG_OP_DELAY1,
        rtprof::SEG_SCHED_BLOCK,
    ] {
        print_stage(stage);
    }
    let ok = rtprof::snapshot(rtprof::SEG_OP_SEM_GIVE).count == 500
        && rtprof::snapshot(rtprof::SEG_OP_MUTEX_LOCK).count == 500
        && rtprof::snapshot(rtprof::SEG_OP_QUEUE_SEND).count == 500;
    tally.check("rt02.op_microbench", ok);
}

// ---------------------------------------------------------------------------
// B. RT-02.4 独立测量基准
// ---------------------------------------------------------------------------

/// 采样统计器（最小/最大/累计/计数），ISR 与任务都可写；读在编排者上下文。
struct LatStats {
    min: core::sync::atomic::AtomicU32,
    max: core::sync::atomic::AtomicU32,
    sum: core::sync::atomic::AtomicU32,
    n: core::sync::atomic::AtomicU32,
}

impl LatStats {
    const fn new() -> Self {
        Self {
            min: core::sync::atomic::AtomicU32::new(u32::MAX),
            max: core::sync::atomic::AtomicU32::new(0),
            sum: core::sync::atomic::AtomicU32::new(0),
            n: core::sync::atomic::AtomicU32::new(0),
        }
    }

    fn reset(&self) {
        use core::sync::atomic::Ordering;
        self.min.store(u32::MAX, Ordering::Relaxed);
        self.max.store(0, Ordering::Relaxed);
        self.sum.store(0, Ordering::Relaxed);
        self.n.store(0, Ordering::Relaxed);
    }

    #[inline]
    fn record(&self, v: u32) {
        use core::sync::atomic::Ordering;
        self.min.fetch_min(v, Ordering::Relaxed);
        self.max.fetch_max(v, Ordering::Relaxed);
        self.sum.fetch_add(v, Ordering::Relaxed);
        self.n.fetch_add(1, Ordering::Relaxed);
    }

    fn report(&self) -> (u32, u32, u32, u32) {
        use core::sync::atomic::Ordering;
        let n = self.n.load(Ordering::Relaxed);
        let min = self.min.load(Ordering::Relaxed);
        let max = self.max.load(Ordering::Relaxed);
        let avg = if n > 0 { self.sum.load(Ordering::Relaxed) / n } else { 0 };
        (n, if n == 0 { 0 } else { min }, avg, max)
    }
}

// ---- 3) 纯 ISR→任务唤醒延迟 ----

static ISR_STAMP: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static WAKE_SEM: crate::kernel::sync::Semaphore = crate::kernel::sync::Semaphore::new(0);
static ISR_LAT: LatStats = LatStats::new();
static ISR_LAT_DONE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// 高优先级采样任务（优先级 8，高于编排者 7）：被 ISR 唤醒后立刻记下 DWT 时间差。
extern "C" fn isr_lat_task(_p: *mut u8) -> ! {
    use crate::kernel::ipc::Timeout;
    loop {
        if WAKE_SEM.take(Timeout::Forever).is_err() {
            break;
        }
        let now = crate::platform::cycles().unwrap_or(0);
        let stamp = ISR_STAMP.load(core::sync::atomic::Ordering::Acquire);
        ISR_LAT.record(now.wrapping_sub(stamp));
        if ISR_LAT.n.load(core::sync::atomic::Ordering::Relaxed) >= 200 {
            break;
        }
    }
    ISR_LAT_DONE.store(true, core::sync::atomic::Ordering::Release);
    crate::tasks::task_delete_self()
}

/// ISR：打点后唤醒采样任务。**不含任何会阻塞/打印的操作。**
fn isr_lat_isr() {
    ISR_STAMP.store(crate::platform::cycles().unwrap_or(0), core::sync::atomic::Ordering::Release);
    let _ = WAKE_SEM.give();
}

/// 纯 ISR→任务唤醒延迟：**采样任务的优先级高于编排者**，所以 ISR 返回时 PendSV 立刻切到它，
/// 不夹带"编排者跑一段再让出"的时间。这是与 `m1.hi_prio_wake_latency` 的口径区别。
fn isr_to_task_latency(tally: &mut Tally) {
    use crate::arch::armv7m::{irq, nvic};
    if crate::platform::cycles().is_none() {
        crate::kprintln!("    [rt02] isr_to_task: 无周期计数器，跳过");
        tally.check("rt02.isr_to_task_latency", false);
        return;
    }
    let irq_no: u16 = 31;
    if irq::register(irq_no, isr_lat_isr).is_err() {
        crate::kprintln!("    [rt02] isr_to_task: IRQ {} 被占用，跳过", irq_no);
        tally.check("rt02.isr_to_task_latency", false);
        return;
    }
    nvic::set_priority(irq_no, crate::arch::armv7m::PERIPHERAL_PRIO_MIN);
    nvic::clear_pending(irq_no);
    nvic::enable(irq_no);

    ISR_LAT.reset();
    ISR_LAT_DONE.store(false, core::sync::atomic::Ordering::Release);
    // 优先级 8 高于编排者（7）：唤醒后立刻抢占编排者，测得的就是"ISR 返回 → 任务第一条指令"。
    let created = crate::tasks::task_create(isr_lat_task, "rt02_isr", 256, core::ptr::null_mut(), 8);
    let mut armed = false;
    if created {
        armed = true;
        for _ in 0..300u32 {
            nvic::set_pending(irq_no);
            // 编排者阻塞 1 拍，把 CPU 让给刚被唤醒的采样任务（它最高优先级时本来就会抢占，
            // 这里再 sleep 一拍只是为了让"编排者不再持有 CPU"这件事确定发生）。
            crate::kernel::sched::delay(1);
            if ISR_LAT.n.load(core::sync::atomic::Ordering::Relaxed) >= 200 {
                break;
            }
        }
    }
    nvic::disable(irq_no);
    nvic::clear_pending(irq_no);
    let _ = irq::unregister(irq_no, isr_lat_isr);
    let done = ISR_LAT_DONE.load(core::sync::atomic::Ordering::Acquire);
    let (n, min, avg, max) = ISR_LAT.report();
    let cps = crate::kernel::hires::cycles_per_second();
    crate::kprintln!(
        "    [rt02] isr_to_task: created={} done={} samples={} min/avg/max={}/{}/{} cycles ({}us={} cps)",
        created,
        done,
        n,
        min,
        avg,
        max,
        crate::kernel::hires::cycles_to_us(max),
        cps
    );
    // 判据（防回归；任务书对"ISR→任务响应"只要求**建立独立测量基准**，没有数值指标）：
    // 至少 150 个样本、最大延迟 < 100 µs（当前基线约 75 µs @64 MHz）。
    let ok = armed && n >= 150 && max > 0 && crate::kernel::hires::cycles_to_us(max) < 100;
    tally.check("rt02.isr_to_task_latency", ok);
}

// ---- 4) 1 kHz Tick 抖动 ----

static JITTER: LatStats = LatStats::new();
static JITTER_DONE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static TICK_PERIOD_CYCLES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// 采样任务**在自己退出前**读走的静默窗口快照。
///
/// 为什么由采样任务自己读、而不是编排者读：采样任务在设完 `JITTER_DONE` 之后要
/// `task_delete_self()`，而**任务销毁**（`exit_current` → 释放锁/回收 HAL 资源）本身带一段
/// 较长的临界区（实测 ~65 µs）。如果编排者等醒来再读 `irq_off_stats`，这段"销毁"就会混进
/// "稳态运行时的最长关中断"里，量到的其实是**收尾**而不是**实时路径**。
///
/// 口径对称：任务的**创建**与**销毁**都不计入窗口（创建同样在采样任务复位计数器之前），
/// 窗口 = 采样任务从复位计数器到最后一个样本之间的这 300 拍稳态运行。
static QUIET: [core::sync::atomic::AtomicU32; 9] = [const { core::sync::atomic::AtomicU32::new(0) }; 9];

/// 高优先级（8，高于编排者）的 1 kHz 周期任务：每拍醒一次，记唤醒间隔与标称周期的差。
///
/// 之所以要"高于编排者"：编排者一旦在同一拍被唤醒并先跑，采样任务就会看到额外的延迟，
/// 那种抖动来自测试负载而不是内核。这里让采样任务抢占编排者。
extern "C" fn jitter_task(_p: *mut u8) -> ! {
    let period = TICK_PERIOD_CYCLES.load(core::sync::atomic::Ordering::Relaxed);
    // 统计窗口从**任务自己这里**开始：这样 `task_create`（含一段较长的临界区）不会混进
    // 静默窗口的"最长关中断 / SysTick 时长"里。
    crate::kernel::tickstat::reset();
    crate::arch::armv7m::cpu::irq_off_reset();
    // 第一拍只用来**建立基准**：任务刚创建时与第一个节拍边界的相位是任意的，
    // 把它计入抖动会得到一个 (0 … 1 拍) 的假极值（实测 26401 cycles 的离群值就是它）。
    crate::kernel::sched::delay(1);
    let mut last = crate::platform::cycles().unwrap_or(0);
    for _ in 0..300u32 {
        crate::kernel::sched::delay(1);
        let now = crate::platform::cycles().unwrap_or(0);
        let interval = now.wrapping_sub(last);
        last = now;
        // 抖动 = 实际间隔 − 标称一拍（带符号，取绝对值统计）。
        let d = interval as i64 - period as i64;
        JITTER.record(d.unsigned_abs() as u32);
    }
    // 窗口收尾：在**任务销毁之前**把统计读走（见 `QUIET` 的说明）。
    // 顺序：先读 irq_off（它内部会关一次中断，不影响已读值），再读节拍、再读长临界区诊断。
    {
        use core::sync::atomic::Ordering;
        let (irq_max, irq_samples, irq_sum) = crate::arch::armv7m::cpu::irq_off_stats();
        let tick_samples = crate::kernel::tickstat::samples();
        let tick_max = crate::kernel::tickstat::max_cycles();
        let tick_last = crate::kernel::tickstat::last_cycles();
        let (lc_used, lc_ctx, lc_tick) = crate::arch::armv7m::cpu::long_critical();
        QUIET[0].store(irq_max, Ordering::Relaxed);
        QUIET[1].store(irq_samples, Ordering::Relaxed);
        QUIET[2].store(irq_sum, Ordering::Relaxed);
        QUIET[3].store(tick_samples, Ordering::Relaxed);
        QUIET[4].store(tick_max, Ordering::Relaxed);
        QUIET[5].store(tick_last, Ordering::Relaxed);
        QUIET[6].store(lc_used, Ordering::Relaxed);
        QUIET[7].store(lc_ctx, Ordering::Relaxed);
        QUIET[8].store(lc_tick, Ordering::Relaxed);
    }
    JITTER_DONE.store(true, core::sync::atomic::Ordering::Release);
    crate::tasks::task_delete_self()
}

/// 1 kHz Tick 抖动：采样任务独占 CPU（优先级最高），每拍 `delay(1)`。
fn tick_jitter(tally: &mut Tally) {
    let cps = crate::kernel::hires::cycles_per_second();
    let tps = crate::kernel::time::ticks_per_second();
    if cps == 0 || tps == 0 {
        crate::kprintln!("    [rt02] tick_jitter: 无周期计数器或节拍未配置，跳过");
        tally.check("rt02.tick_jitter", false);
        return;
    }
    TICK_PERIOD_CYCLES.store(cps / tps, core::sync::atomic::Ordering::Release);
    JITTER.reset();
    JITTER_DONE.store(false, core::sync::atomic::Ordering::Release);
    // 静默窗口（RT-02.4 验收口径）：
    // - 只有采样任务在按 1 kHz 周期跑，编排者睡 5 拍才醒一次；
    // - 期间没有 10 kHz TIM3 之类的其它中断源 —— `m1.isr_wake_no_loss_pressure` 那种
    //   外部中断会抢占 SysTick（优先级 0x80 < 0xFF），把"节拍处理时长"抬成"节拍+ISR"，
    //   不是节拍本身的耗时。
    // 采样窗口的计数器复位在采样任务内部完成（见 `jitter_task`），因此不含 `task_create`。
    let created = crate::tasks::task_create(jitter_task, "rt02_jit", 256, core::ptr::null_mut(), 8);
    let mut done = false;
    if created {
        for _ in 0..120u32 {
            if JITTER_DONE.load(core::sync::atomic::Ordering::Acquire) {
                done = true;
                break;
            }
            crate::kernel::sched::delay(5);
        }
    }
    let (n, min, avg, max) = JITTER.report();
    // 静默窗口的快照由采样任务自己在退出前读走（见 `QUIET`）：不含任务销毁的临界区。
    let (irq_max, irq_samples, irq_sum) = {
        use core::sync::atomic::Ordering;
        (
            QUIET[0].load(Ordering::Relaxed),
            QUIET[1].load(Ordering::Relaxed),
            QUIET[2].load(Ordering::Relaxed),
        )
    };
    let (tick_samples, tick_max, tick_last) = {
        use core::sync::atomic::Ordering;
        (
            QUIET[3].load(Ordering::Relaxed),
            QUIET[4].load(Ordering::Relaxed),
            QUIET[5].load(Ordering::Relaxed),
        )
    };
    crate::kprintln!(
        "    [rt02] tick_jitter: created={} done={} samples={} period={} cycles",
        created,
        done,
        n,
        TICK_PERIOD_CYCLES.load(core::sync::atomic::Ordering::Relaxed)
    );
    crate::kprintln!(
        "    [rt02] tick_jitter: abs(min/avg/max)={}/{}/{} cycles = {}/{}/{} us",
        min,
        avg,
        max,
        crate::kernel::hires::cycles_to_us(min),
        crate::kernel::hires::cycles_to_us(avg),
        crate::kernel::hires::cycles_to_us(max)
    );
    crate::kprintln!(
        "    [rt02] quiet_window: tick_samples={} tick_last={} tick_max={} ({}.{} us) irq_off_samples={} irq_off_avg={} irq_off_max={} ({}.{} us)",
        tick_samples,
        tick_last,
        tick_max,
        crate::kernel::hires::cycles_to_us(tick_max),
        crate::kernel::hires::cycles_to_us(tick_max) % 1000 / 100,
        irq_samples,
        if irq_samples > 0 { crate::kernel::hires::cycles_to_us(irq_sum / irq_samples) } else { 0 },
        irq_max,
        crate::kernel::hires::cycles_to_us(irq_max),
        crate::kernel::hires::cycles_to_us(irq_max) % 1000 / 100
    );
    // 判据 1：Tick 抖动 ≤ ±5 µs。
    let limit_us_cycles = (cps / 1_000_000).saturating_mul(5);
    let jitter_ok = created && done && n >= 250 && max > 0 && max <= limit_us_cycles;
    // 判据 2：SysTick ISR 最长耗时 < 50 µs（RT-02.4 验收目标）。
    //
    // 注意：`rt-profile` 构建在节拍/切换/临界区里插了分段打点（实测每拍多 ~2k 周期、每个
    // 临界区多 ~300 周期），绝对时长**不能**用来判定这三个指标 —— 它们以非 `rt-profile` 的
    // `m1-selftest` 构建为准（`scripts/rt02-measure.sh` 的 rt-profile 构建只做分段归因）。
    // 阈值本身不变；本构建照旧把数字打出来供对照。
    let tick_limit = (cps / 1_000_000).saturating_mul(50);
    let tick_ok = created && done && tick_samples >= 200 && tick_max > 0 && tick_max <= tick_limit;
    // 判据 3：最长关中断 < 15 µs（同窗口、同一批临界区）。
    let irq_limit = (cps / 1_000_000).saturating_mul(15);
    let irq_ok = created && done && irq_samples >= 200 && irq_max > 0 && irq_max <= irq_limit;
    crate::kprintln!(
        "    [rt02] systick_isr_max: max={} cycles ({} us) limit={} cycles (50 us) ok={}",
        tick_max,
        crate::kernel::hires::cycles_to_us(tick_max),
        tick_limit,
        tick_ok
    );
    let (lc_used, lc_ctx, lc_tick) = {
        use core::sync::atomic::Ordering;
        (
            QUIET[6].load(Ordering::Relaxed),
            QUIET[7].load(Ordering::Relaxed),
            QUIET[8].load(Ordering::Relaxed),
        )
    };
    crate::kprintln!(
        "    [rt02] long_critical: used={} task={}({}) ipsr={} tick={} live={}",
        lc_used,
        lc_ctx & 0xFF,
        crate::kernel::sched::task_name((lc_ctx & 0xFF) as usize).unwrap_or("?"),
        lc_ctx >> 8,
        lc_tick,
        crate::tasks::live_task_count()
    );
    crate::kprintln!(
        "    [rt02] irq_off_max: max={} cycles ({} us) limit={} cycles (15 us) ok={}",
        irq_max,
        crate::kernel::hires::cycles_to_us(irq_max),
        irq_limit,
        irq_ok
    );
    #[cfg(not(feature = "rt-profile"))]
    {
        tally.check("rt02.tick_jitter", jitter_ok);
        tally.check("rt02.systick_isr_max", tick_ok);
        tally.check("rt02.irq_off_max", irq_ok);
    }
    #[cfg(feature = "rt-profile")]
    {
        // rt-profile 构建：三个绝对时长判据不在这里评估（见上面的说明），只打诊断。
        let _ = (&mut *tally, jitter_ok, tick_ok, irq_ok);
        crate::kprintln!(
            "    [rt02] (rt-profile 构建：绝对时长含打点开销，tick_jitter/systick_isr_max/irq_off_max 的判据在非 rt-profile 构建评估)"
        );
    }
}

// ---- 5) 请求 API 延迟（任务级一次性往返） ----

static REQ_Q: crate::kernel::ipc::Queue<4, 1> = crate::kernel::ipc::Queue::new();
static RESP_Q: crate::kernel::ipc::Queue<4, 1> = crate::kernel::ipc::Queue::new();
static REQ_RTT: LatStats = LatStats::new();
static REQ_DONE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// 服务任务：等一条请求，回一条应答（优先级 5，低于编排者 7，因此不会抢占编排者）。
extern "C" fn req_server(_p: *mut u8) -> ! {
    use crate::kernel::ipc::Timeout;
    loop {
        let mut msg = [0u32; 1];
        if REQ_Q.receive(&mut msg, Timeout::Forever).is_err() {
            break;
        }
        if msg[0] == 0xFFFF_FFFF {
            break; // 停机命令
        }
        if RESP_Q.try_send(&[msg[0] ^ 0xA5A5_5A5A]).is_err() {
            break;
        }
    }
    REQ_DONE.store(true, core::sync::atomic::Ordering::Release);
    crate::tasks::task_delete_self()
}

/// 请求 API 延迟：编排者发请求 → 服务任务收到并回包 → 编排者收到应答的端到端往返（200 次）。
fn api_request_latency(tally: &mut Tally) {
    use crate::kernel::ipc::Timeout;
    if crate::platform::cycles().is_none() {
        crate::kprintln!("    [rt02] api_request: 无周期计数器，跳过");
        tally.check("rt02.api_request_latency", false);
        return;
    }
    REQ_RTT.reset();
    REQ_DONE.store(false, core::sync::atomic::Ordering::Release);
    let created = crate::tasks::task_create(req_server, "rt02_srv", 256, core::ptr::null_mut(), 5);
    let mut got = 0u32;
    if created {
        for i in 0..200u32 {
            let t0 = crate::platform::cycles().unwrap_or(0);
            if REQ_Q.try_send(&[i]).is_err() {
                break;
            }
            let mut resp = [0u32; 1];
            if RESP_Q.receive(&mut resp, Timeout::Ticks(5)).is_err() {
                break;
            }
            let t1 = crate::platform::cycles().unwrap_or(0);
            if resp[0] != i ^ 0xA5A5_5A5A {
                break;
            }
            REQ_RTT.record(t1.wrapping_sub(t0));
            got += 1;
        }
        // 停机命令，等它退出（释放栈块）再统计。
        let _ = REQ_Q.try_send(&[0xFFFF_FFFF]);
        for _ in 0..20u32 {
            if REQ_DONE.load(core::sync::atomic::Ordering::Acquire) {
                break;
            }
            crate::kernel::sched::delay(1);
        }
    }
    let (n, min, avg, max) = REQ_RTT.report();
    crate::kprintln!(
        "    [rt02] api_request: created={} samples={} min/avg/max={}/{}/{} cycles = {}/{}/{} us",
        created,
        n,
        min,
        avg,
        max,
        crate::kernel::hires::cycles_to_us(min),
        crate::kernel::hires::cycles_to_us(avg),
        crate::kernel::hires::cycles_to_us(max)
    );
    let done = REQ_DONE.load(core::sync::atomic::Ordering::Acquire);
    // 判据（防回归）：≥150 次成功往返、最大往返 < 1 ms（64000 cycles @64 MHz）。
    let tick_cycles = crate::kernel::hires::cycles_per_second() / 1000;
    let ok = created && n >= 150 && got >= 150 && max > 0 && max < tick_cycles && done;
    tally.check("rt02.api_request_latency", ok);
}
