//! RT-02 实时路径剖析（H743 实机，`rt-profile` 构建才有分段数据）。
//!
//! 这个模块**只负责测量与报告**，不做任何优化断言：优化前后的对比要靠同一套测量
//! （同一个 `rt-profile` 构建）跑两次。真正的达标判据在第二阶段随优化一起落地
//! （见 `rt02.tick_*` 系列），因此第一阶段不会把"还没优化"误报成"回归"。
//!
//! 两条测量：
//! 1. [`profile_window`]：跑一段"每拍唤醒一个任务"的负载（1 kHz），把节拍中断 / 调度 /
//!    上下文切换 / 临界区各分段的最小/平均/P50/P99/最大耗时打出来（单位 CPU 周期 + µs）；
//! 2. [`op_microbench`]：在任务上下文里量几个临界区密集的内核操作（信号量 give、互斥锁、
//!    通知、队列发送）的耗时分布 —— 用来回答"最长关中断是哪个操作造成的"。

use super::Tally;

/// 分段剖析窗口：拍数与负载。
const WINDOW_TICKS: u32 = 1000;

/// 跑 RT-02 剖析测量。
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
