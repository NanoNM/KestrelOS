//! RT-02：内核实时路径的**分段**周期剖析（诊断设施，仅 `rt-profile` 构建有数据）。
//!
//! # 为什么需要它
//!
//! 既有 [`crate::kernel::tickstat`] 只回答"一拍总共花了多少周期"，不回答"花在谁身上"。
//! RT-02 的第一阶段要求把节拍中断、上下文切换、临界区**逐段**拆开，看每一段的最小/平均/
//! P99/最大耗时，才能判断优化该往哪儿打（而不是靠猜）。
//!
//! # 计量单位与数据来源
//!
//! 全部是 **CPU 周期**（不是微秒）：由调用方用平台注册的周期计数器取差值后交给 [`record`]。
//! 本模块不认识任何寄存器（内核模块不允许出现架构名），换算只用 [`crate::kernel::hires`]。
//!
//! # 代价（测量自己会拖慢测量）
//!
//! 每次 [`record`] 是若干条**普通**存读（sum / 极值 / 直方图桶），`stamp` 是一次周期计数器读；
//! 实测一次 `record` ≈ 20 周期（早期原子版 ≈ 130 周期，会把 `tick_total` 抬高近一倍）。
//! 在一个节拍中断里插 8 个分段仍是可观开销，因此：
//!
//! - **只在 `rt-profile` 构建里插点**（`#[cfg(feature = "rt-profile")]`），默认/回归构建零开销；
//! - 优化前后都用**同一个** `rt-profile` 构建对比，测量开销两边相同，差值才是真实收益；
//! - 需要"不带测量"的数字时看 `m1-selftest` 的 `tickstat` / `irq_off` 统计（它们只有各自那一处打点）。
//!
//! # 直方图与 P99
//!
//! 每个分段维护一张 40 桶直方图：0–1023 周期按 32 周期线性分桶；1024 周期以上按 2 的幂分桶
//! （1024–2047、2048–4095 … 到 2^17 以上并收尾）。**P50/P99 报告的是桶的**上界**（保守值）**，
//! 不是精确分位点；min/max/avg 是精确值。这样取舍是为了让 ISR 里只做一次桶下标计算。
//!
//! # 与计数器的关系
//!
//! `count` 不单独存：它等于直方图各桶之和（读的时候累加）。sum 是 `u32` 累加（`thumbv7em-none-eabi`
//! 没有 64 位原子），**窗口内累计超过 2^32 周期会回绕**：64 MHz 下 ≈ 67 s。自测窗口远短于此，
//! 需要长时间统计时先读一次再 [`reset`]。

/// 分段数量上限（调用方按常量下标写，越界自动忽略）。
pub const STAGES: usize = 40;

/// 直方图桶数（0–31 = 线性 32 周期/桶；32–39 = 2 的幂桶）。
pub const BUCKETS: usize = 40;

// ---------------------------------------------------------------------------
// 分段编号（节拍中断 / 调度 / 切换 / 临界区）——名字只在 [`stage_name`] 里出现
// ---------------------------------------------------------------------------

/// 节拍处理全程（入口取时 → 处理结束）。
pub const SEG_TICK_TOTAL: usize = 0;
/// `tickless::on_tick_isr()`（取走批量标记）。
pub const SEG_TICK_TICKLESS: usize = 1;
/// 批量到期时的补记 + 逐拍发布（`time::advance` + `publish_skipped`）。
pub const SEG_TICK_BULK: usize = 2;
/// `hires::on_tick()`（节拍快照 seqlock）。
pub const SEG_TICK_HIRES: usize = 3;
/// `time::on_tick()` 的节拍自增部分。
pub const SEG_TICK_TIME: usize = 4;
/// `ipc::publish_tick()`（节拍事件的队列发布）。
pub const SEG_TICK_IPC: usize = 5;
/// `sched::on_tick()` 全程。
pub const SEG_TICK_SCHED: usize = 6;
/// `sched::on_tick()` 内的超时唤醒段。
pub const SEG_SCHED_TIMEOUT: usize = 7;
/// `sched::on_tick()` 内的软件定时器段。
pub const SEG_SCHED_TIMER: usize = 8;
/// `sched::on_tick()` 内的时间片/记账段。
pub const SEG_SCHED_SLICE: usize = 9;
/// `sched::on_tick()` 内的就绪位图优先级比较段。
pub const SEG_SCHED_PRIO: usize = 10;
/// `tickstat::record()`。
pub const SEG_TICK_STAT: usize = 11;
/// 上下文切换的 Rust 决策部分（参数保存后、恢复前）。
pub const SEG_CTX_SWITCH: usize = 12;
/// 切换里的线程特权级/内存区域更新。
pub const SEG_CTX_PRIV: usize = 13;
/// 最外层临界区长度（关中断时长）。
pub const SEG_CRITICAL: usize = 14;
/// `timer::on_tick()` 内部扫描。
pub const SEG_TIMER_SCAN: usize = 15;
/// 空闲路径：tickless 进入（`tickless::prepare`）。
pub const SEG_IDLE_PREPARE: usize = 16;
/// 空闲路径：tickless 退出（`tickless::resume`）。
pub const SEG_IDLE_RESUME: usize = 17;

/// 下面是任务上下文里量到的内核操作（`rt02` 微基准用，不占 ISR 路径）。
/// 信号量 `give`。
pub const SEG_OP_SEM_GIVE: usize = 18;
/// 阻塞延时 `delay(1)` 全程（含让出与切回）。
pub const SEG_OP_DELAY1: usize = 19;
/// 互斥锁 `lock`（无竞争路径）。
pub const SEG_OP_MUTEX_LOCK: usize = 20;
/// 任务创建 `task_create` 全程。
pub const SEG_OP_TASK_CREATE: usize = 21;
/// 任务级唤醒（`notify_give`）全程。
pub const SEG_OP_NOTIFY_GIVE: usize = 22;
/// 队列非阻塞发送 `Queue::try_send` 全程。
pub const SEG_OP_QUEUE_SEND: usize = 23;
/// 任务级 `delay(1)` 的**阻塞前段**（进临界区 → 置阻塞 → 请求切换）。
pub const SEG_OP_BLOCK_PATH: usize = 24;
/// 任务级 `delay(1)` 的**唤醒后段**（被切换回来之后的剩余部分）。
pub const SEG_OP_WAKE_PATH: usize = 25;
/// 调度器：`block_current` 全程。
pub const SEG_SCHED_BLOCK: usize = 26;
/// 调度器：`on_tick` 里"请求切换"（向端口发出重新调度请求）。
pub const SEG_SCHED_REQUEST: usize = 27;
/// 上下文切换：`on_context_saved` 内的选任务段。
pub const SEG_CTX_PICK: usize = 28;
/// 上下文切换：`on_context_saved` 内的栈哨兵检查 + 记账段。
pub const SEG_CTX_SAVE: usize = 29;
/// 节拍中断的异常进入→第一行 Rust（诊断；含硬件压栈）。
pub const SEG_TICK_ENTRY: usize = 30;
/// 空闲任务：`cpu::idle()`（wfi）之外的空闲循环体。
pub const SEG_IDLE_LOOP: usize = 31;
/// `sched::on_tick`：把"本拍唤醒"落到状态机上的临界区段（阶段 2）。
pub const SEG_SCHED_WAKE_APPLY: usize = 32;

/// 分段名字（打印/报告用）。
pub fn stage_name(stage: usize) -> &'static str {
    match stage {
        SEG_TICK_TOTAL => "tick_total",
        SEG_TICK_TICKLESS => "tick_tickless_hook",
        SEG_TICK_BULK => "tick_bulk_credit",
        SEG_TICK_HIRES => "tick_hires_snapshot",
        SEG_TICK_TIME => "tick_time_incr",
        SEG_TICK_IPC => "tick_ipc_publish",
        SEG_TICK_SCHED => "tick_sched",
        SEG_SCHED_TIMEOUT => "sched_timeout_scan",
        SEG_SCHED_TIMER => "sched_timer_scan",
        SEG_SCHED_SLICE => "sched_slice_account",
        SEG_SCHED_PRIO => "sched_prio_check",
        SEG_TICK_STAT => "tick_stat_record",
        SEG_CTX_SWITCH => "ctx_switch_decision",
        SEG_CTX_PRIV => "ctx_switch_priv",
        SEG_CRITICAL => "critical_section",
        SEG_TIMER_SCAN => "timer_scan",
        SEG_IDLE_PREPARE => "idle_prepare",
        SEG_IDLE_RESUME => "idle_resume",
        SEG_OP_SEM_GIVE => "op_sem_give",
        SEG_OP_DELAY1 => "op_delay1",
        SEG_OP_MUTEX_LOCK => "op_mutex_lock",
        SEG_OP_TASK_CREATE => "op_task_create",
        SEG_OP_NOTIFY_GIVE => "op_notify_give",
        SEG_OP_QUEUE_SEND => "op_queue_send",
        SEG_OP_BLOCK_PATH => "op_block_path",
        SEG_OP_WAKE_PATH => "op_wake_path",
        SEG_SCHED_BLOCK => "sched_block",
        SEG_SCHED_REQUEST => "sched_request_switch",
        SEG_CTX_PICK => "ctx_pick_next",
        SEG_CTX_SAVE => "ctx_save_account",
        SEG_TICK_ENTRY => "tick_entry",
        SEG_IDLE_LOOP => "idle_loop",
        SEG_SCHED_WAKE_APPLY => "sched_wake_apply",
        _ => "?",
    }
}

// ---------------------------------------------------------------------------
// 存储：每个分段 sum + 极值 + 一张直方图（全部静态，无堆；普通存取）
// ---------------------------------------------------------------------------

pub struct Segment {
    /// `sum` / `hist` 也改成**普通读-算-写**（不再是原子读改写）。
    ///
    /// # 为什么可以（单写者纪律）
    ///
    /// 每个分段在任一时刻只可能有一个执行流在写：
    /// - 节拍分段只在节拍中断里写；节拍与上下文切换异常同为最低优先级、互不抢占；
    /// - 操作分段只在任务上下文写，同一时刻只有一个任务在跑；
    /// - `critical_section` 的写发生在中断仍屏蔽的区段里（`irq_restore` 里写），
    ///   且只记最外层 —— 不可能与节拍中断或别的任务交错；
    /// - 不同分段之间互不干扰（各写各的 `Segment`）。
    ///
    /// 原来每次 `record` 是 **2 条原子读改写**（`sum` + 桶），在 64 MHz 无 Cache 的 H743 上
    /// 实测一次 `record` 的总代价 ≈ 130 周期：这比 `tick_tickless_hook` 那种 3 条指令的
    /// 分段本身还贵 40 倍，导致"分段数字"里混着大量测量开销、`tick_total` 被抬高近一倍
    /// （实测 6685 vs 真实 ~3670）。改普通存取后单次 `record` ≈ 20 周期，分段数字才解释得通。
    sum: core::cell::Cell<u32>,
    hist: [core::cell::Cell<u32>; BUCKETS],
    /// 精确的 min/max（直方图只能给桶边界，调优时需要真实极值）。
    extremes: core::cell::UnsafeCell<(u32, u32)>,
}

impl Segment {
    const NEW: Self = Self {
        sum: core::cell::Cell::new(0),
        hist: [const { core::cell::Cell::new(0) }; BUCKETS],
        extremes: core::cell::UnsafeCell::new((u32::MAX, 0)),
    };

    /// 取 min/max 的可变引用（调用方必须满足"无并发写者"，见字段文档）。
    #[inline]
    fn extremes(&self) -> *mut (u32, u32) {
        self.extremes.get()
    }
}

// SAFETY: 并发纪律见 `Segment` 的字段文档：每个分段任一时刻只有一个写者；读侧（`snapshot`）
// 只在自测的编排者任务里单线程调用（此时没有别的任务在写同一分段）。
unsafe impl Sync for Segment {}

static TABLE: [Segment; STAGES] = [const { Segment::NEW }; STAGES];

/// 把周期数落到直方图桶：< 1024 按 32 周期线性分桶，>= 1024 按 2 的幂分桶（顶桶收尾）。
#[inline]
fn bucket(cycles: u32) -> usize {
    if cycles < 1024 {
        (cycles / 32) as usize
    } else {
        let l = 31 - cycles.leading_zeros(); // floor(log2(cycles))
        (32 + (l - 10).min(7)) as usize
    }
}

/// 桶的下界。
#[inline]
pub fn bucket_lower(b: usize) -> u32 {
    if b < 32 {
        (b as u32) * 32
    } else {
        1u32 << (10 + (b as u32 - 32))
    }
}

/// 桶的上界（P50/P99 报告值，保守取上界）。
#[inline]
pub fn bucket_upper(b: usize) -> u32 {
    if b < 32 {
        (b as u32 + 1) * 32 - 1
    } else {
        (1u32 << (10 + (b as u32 - 32) + 1)).saturating_sub(1)
    }
}

/// 读一次周期计数器当作时间戳（无周期计数器的平台返回 0）。
#[inline]
pub fn stamp() -> u32 {
    crate::kernel::hires::cycles_now().unwrap_or(0)
}

/// 记一次分段耗时。
///
/// 全部是普通读-算-写（见 [`Segment`] 的"单写者纪律"）：实测一次 `record` ≈ 20 周期
/// （对比原子版 ≈ 130 周期）。打点仍然不是免费的，但已经比它所测量的多数分段小一个量级。
#[inline]
pub fn record(stage: usize, cycles: u32) {
    if stage >= STAGES {
        return;
    }
    let s = &TABLE[stage];
    // 极值：普通存取（无并发写者）。
    unsafe {
        let e = &mut *s.extremes();
        if cycles < e.0 {
            e.0 = cycles;
        }
        if cycles > e.1 {
            e.1 = cycles;
        }
    }
    s.sum.set(s.sum.get().wrapping_add(cycles));
    let b = bucket(cycles);
    s.hist[b].set(s.hist[b].get().wrapping_add(1));
}

/// 从时间戳 `t0` 到现在的耗时记入 `stage`。
#[inline]
pub fn record_since(stage: usize, t0: u32) {
    let now = stamp();
    record(stage, now.wrapping_sub(t0));
}

/// 清空全部分段统计（窗口测量开始前调用）。
pub fn reset() {
    for s in TABLE.iter() {
        s.sum.set(0);
        for h in s.hist.iter() {
            h.set(0);
        }
        // SAFETY: 见 [`Segment::extremes`] 的并发纪律。
        unsafe {
            let e = &mut *s.extremes();
            e.0 = u32::MAX;
            e.1 = 0;
        }
    }
}

/// 一个分段的读取快照（读的时候累加直方图得到 count / 分位点）。
#[derive(Clone, Copy)]
pub struct Snapshot {
    pub count: u32,
    pub sum: u32,
    pub min: u32,
    pub max: u32,
    /// 50% 分位（桶上界；0 样本时为 0）。
    pub p50: u32,
    /// 99% 分位（桶上界；0 样本时为 0）。
    pub p99: u32,
    /// 平均（`sum / count`，取整；0 样本时为 0）。
    pub avg: u32,
}

/// 读一个分段的快照。`count == 0` 表示这个分段在窗口内没跑过。
pub fn snapshot(stage: usize) -> Snapshot {
    if stage >= STAGES {
        return Snapshot { count: 0, sum: 0, min: 0, max: 0, p50: 0, p99: 0, avg: 0 };
    }
    let s = &TABLE[stage];
    let sum = s.sum.get();
    // SAFETY: 见 [`Segment`] 的并发纪律（读侧单线程）。
    let (min, max) = unsafe { *s.extremes() };
    let mut count: u32 = 0;
    let mut hist = [0u32; BUCKETS];
    let mut last = 0usize;
    for (i, h) in s.hist.iter().enumerate() {
        let v = h.get();
        hist[i] = v;
        if v != 0 {
            last = i;
        }
        count = count.saturating_add(v);
    }
    let quantile = |num: u32, den: u32| -> u32 {
        if count == 0 {
            return 0;
        }
        // 目标名次 = ceil(num * count / den)，至少 1。
        let want = ((count as u64 * num as u64 + den as u64 - 1) / den as u64).max(1) as u32;
        let mut cum = 0u32;
        for (i, &v) in hist.iter().enumerate() {
            cum = cum.saturating_add(v);
            if cum >= want {
                return bucket_upper(i);
            }
        }
        bucket_upper(last)
    };
    Snapshot {
        count,
        sum,
        min: if count == 0 { 0 } else { min },
        max: if count == 0 { 0 } else { max },
        p50: quantile(1, 2),
        p99: quantile(99, 100),
        avg: if count == 0 { 0 } else { sum / count },
    }
}

/// 周期 → 微秒（向下取整），用高精度时钟的周期率换算。
#[inline]
pub fn cycles_to_us(cycles: u32) -> u32 {
    crate::kernel::hires::cycles_to_us(cycles)
}
