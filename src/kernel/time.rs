//! 内核时间语义：单调递增的系统节拍（tick）。
//!
//! # 这个模块关心什么，不关心什么
//!
//! 关心：*"时间在推进"* 这一抽象事实，以及由它导出的 tick 计数、回绕安全的差值、
//! 毫秒换算。
//!
//! **不关心**：tick 由什么硬件产生。当前是 Cortex-M 的 SysTick，将来某个平台
//! 可能用通用定时器（TIMx）、RISC-V 的 `mtime`、x86 的 HPET/APIC timer，或者
//! 干脆是虚拟化环境提供的时钟。这些差异全部被挡在 [`on_tick`] 这个唯一入口之外。
//!
//! 因此本文件里**不允许**出现任何寄存器名、中断名或芯片型号。这是可移植性约束，
//! 不是风格偏好 —— 详见 [`crate::kernel`] 的模块文档。
//!
//! # 为什么用原子而不是临界区
//!
//! tick 计数会被两类执行流并发访问：
//!
//! 1. **中断上下文**：时钟中断处理函数调用 [`on_tick`] 做自增；
//! 2. **线程上下文**：任务或主循环调用 [`ticks`] / [`elapsed_ticks`] 读取。
//!
//! 在 Cortex-M 上，32 位对齐的 `AtomicU32` 读写各是一条单指令（`LDREX`/`STREX`
//! 编译器会优化为 `LDR`/`STR` 级别的原子性），中断不会让单条 32 位指令执行到一半
//! 就被打断并观察到撕裂值。所以这里不需要关中断。换成 8 位/16 位 MCU 或非对齐
//! 访问时必须重新评估这一点。
//!
//! # 内存序为什么是 Relaxed
//!
//! tick 目前只用于"单调计数 + 求差值"，它不充当"某个数据已经写好"的发布信号，
//! 也不被用来保护其他共享数据。因此不需要 `Acquire`/`Release` 提供的跨变量顺序
//! 保证，`Relaxed` 就够。
//!
//! **将来若引入"tick 到达时某个缓冲区已就绪"这类语义，必须回来把相应的读写升级
//! 为 `Release`/`Acquire`，并在注释里写清是哪一对变量需要成序关系。**

use core::sync::atomic::{AtomicU32, Ordering};

/// 系统节拍计数器。
///
/// - 只有 [`on_tick`] 会写它，且只在中断上下文写；
/// - 单调递增，不做回绕修正（回绕由 [`elapsed_ticks`] 用 `wrapping_sub` 处理）。
///
/// 用 `u32` 而不是 `u64`：32 位目标上 `AtomicU64` 需要锁或者双字原子操作，
/// 在中断里做不划算。1 kHz 下 `u32` 约 49.7 天才回绕一次，对有界差值运算完全够用。
static TICK_COUNT: AtomicU32 = AtomicU32::new(0);

/// 每秒的 tick 数（Hz），由平台在初始化阶段注入。
///
/// 内核**不允许硬编码**这个值：1 kHz 是当前 QEMU 平台的设计选择，不是"内核"的
/// 固有属性。某块板子可能用 100 Hz 以省电，也可能用 10 kHz 以提高调度分辨率。
///
/// 初值 0 表示"尚未初始化"，此时 [`millis`] 会退化为 0 而不是除零 —— 见其文档。
static TICKS_PER_SECOND: AtomicU32 = AtomicU32::new(0);

/// 通知内核"时间向前推进了一个 tick"。
///
/// # 调用者与上下文
///
/// **只能由架构端口的中断处理路径调用**，且在中断上下文（Cortex-M 上是异常
/// handler，运行在处理器栈上）。不是给任务/主循环调用的 API。
///
/// 当前调用链：
///
/// ```text
/// SysTick 异常  →  crate::arch::armv7m::SysTick()  →  kernel::time::on_tick()
/// ```
///
/// 将来接入其他平台时，只需把那条链的最后一跳换成这个函数，内核无需改动。
///
/// # 并发安全
///
/// 可以安全地与任意线程上下文的 [`ticks`] 并发执行：`fetch_add` 是原子的，
/// 读者可能读到"这一次增量生效前"或"生效后"的值，但不会读到中间态。
///
/// # 实时性
///
/// 本函数是中断延迟关键路径的一部分，必须保持为常数时间、无锁、无遍历。
/// 不要在这里加入日志输出、回调分发或任何可能耗时的工作。
#[inline]
pub fn on_tick() {
    // RT-02：分段剖析把「节拍自增」与「节拍事件发布」分开计时（仅 `rt-profile` 构建）。
    #[cfg(feature = "rt-profile")]
    let p_incr = crate::kernel::rtprof::stamp();
    let now = TICK_COUNT.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_TICK_TIME, p_incr);
    // 同时把这一拍发布到有界异步通道（`kernel::ipc::TICK_EVENTS`）。
    // 这是 ISR → 任务的非阻塞 IPC：队列满时显式丢弃并计数，绝不阻塞中断。
    // 它发生在这里而不是架构端口里，因此两个 ISA 共用同一语义。
    #[cfg(feature = "rt-profile")]
    let p_ipc = crate::kernel::rtprof::stamp();
    let _ = crate::kernel::ipc::publish_tick(now);
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_TICK_IPC, p_ipc);
}

/// K10 tickless：一次补记 `n` 拍（`n ≥ 1`）。用于空闲期间节拍定时器被重新编程为多拍后到期：
/// 硬件只产生了一次中断，但时间前进了 `n` 拍。**只应由 tickless 的恢复路径调用**（中断上下文、
/// 临界区内），普通节拍仍走 [`on_tick`]。
///
/// 注意：不向 `TICK_EVENTS` 队列补发这 `n` 拍的节拍事件（那些事件本来就"迟到"了，补发只会
/// 造成突发），语义与节拍事件在队列满时被丢弃一致。
#[inline]
pub fn advance(n: u32) {
    if n > 0 {
        TICK_COUNT.fetch_add(n, Ordering::Relaxed);
    }
}

/// 读取自启动以来的累计 tick 数。
///
/// # 调用者与上下文
///
/// 任意上下文（中断或线程）都可调用。中断里调用不会死锁，因为它不加锁。
///
/// # 回绕语义
///
/// 返回值会在约 2^32 个 tick 后回绕到 0（1 kHz 下约 49.7 天）。**不要直接用
/// `<`、`>` 比较两个 tick 值的大小**，那在回绕点附近会得到错误结论；请改用
/// [`elapsed_ticks`]。只有"绝对时间点排序"这类需求才需要关心回绕，而那属于
/// 未来的延时/超时模块，届时再引入 tick 扩展或 64 位时间。
#[inline]
pub fn ticks() -> u32 {
    TICK_COUNT.load(Ordering::Relaxed)
}

/// 计算从 `since` 那个 tick 到现在经过了多少个 tick。
///
/// # 回绕安全
///
/// 用 `wrapping_sub` 而不是普通减法：只要两次采样的间隔本身小于 2^31 个 tick
/// （1 kHz 下约 24.8 天），结果就总是正确的，即使中途跨过了 `u32` 的回绕点。
///
/// 用法：
///
/// ```text
/// let start = kernel::time::ticks();
/// // ... 做事 ...
/// if kernel::time::elapsed_ticks(start) >= 100 { /* 已过去 100 个 tick */ }
/// ```
///
/// **注意**：这个函数假设 `since` 是"过去的某个采样值"。如果误传入一个未来的
/// 值，得到的是一个巨大的正数（因为回绕），调用方会误判为"已经等了很久"。
#[inline]
pub fn elapsed_ticks(since: u32) -> u32 {
    ticks().wrapping_sub(since)
}

/// 配置每秒的 tick 数。
///
/// # 调用者与上下文
///
/// 由**平台层**在初始化阶段调用一次（`platform::init()` 里），此时还没有任何
/// 任务在跑，也没有并发读者。**不要在运行期重复调用**：当前实现不做一致性检查，
/// 中途改变换算基准会让所有基于毫秒的延时语义跳变。
///
/// # 为什么由平台注入而不是编译期常量
///
/// 因为"每秒多少个 tick"是平台/板级配置（取决于定时器能力与功耗取舍），
/// 不属于架构无关内核。内核只知道"1 秒 = TICKS_PER_SECOND 个 tick"。
pub fn set_ticks_per_second(hz: u32) {
    // 传 0 会让 millis() 的除法失去意义，属于调用方错误；这里静默视为"未配置"，
    // 由 millis() 的文档说明其退化行为，而不是在 no_std 里 panic 掉整个固件。
    TICKS_PER_SECOND.store(hz, Ordering::Relaxed);
}

/// 读取当前配置的每秒 tick 数；返回 0 表示尚未配置。
#[inline]
pub fn ticks_per_second() -> u32 {
    TICKS_PER_SECOND.load(Ordering::Relaxed)
}

/// 把累计 tick 数换算成毫秒。
///
/// # 精度
///
/// 向下取整。例如 TICKS_PER_SECOND = 1000 时，`ticks = 1499` 得 1499 ms？
/// 不 —— 1000 时是 1499 ms；若 TICKS_PER_SECOND = 100 则每个 tick 是 10 ms，
/// 同样公式仍然成立。等式为 `ticks * 1000 / TICKS_PER_SECOND`。
///
/// 因此当 TICKS_PER_SECOND 不是 1000 的因数时（例如 1024），会存在固定的截断
/// 误差，最大不到 1 ms。**需要更高精度或其它粒度时不要修改本函数**，改用
/// [`TickInstant`]：它保存 tick 原值，换算粒度由调用方在解算点决定。
///
/// # 溢出
///
/// 换算在 `u64` 上进行，结果超出 `u32` 时**饱和**到 `u32::MAX` 而不是回绕。
/// 1 kHz 下约 49.7 天见顶；之后读数停在最大值，一眼能看出是"天花板到了"，
/// 比跳回 0 更不容易被误读成"系统刚启动"。
///
/// 32 位目标上的 `u64` 除法需要编译器运行时库支持，但只在换算点发生一次，
/// 不在每次时钟中断里。**不要把这段逻辑搬进中断处理函数。**
///
/// # 未配置时的行为
///
/// `TICKS_PER_SECOND` 仍为 0（平台忘了调 [`set_ticks_per_second`]）时返回 0，
/// 而不是除零 panic。这样"时间语义没起来"表现为毫秒读数恒为 0，是个容易发现的
/// 症状，而不是一个难以定位的硬件异常。
#[inline]
pub fn millis() -> u32 {
    match TickInstant::now().to_millis(ticks_per_second()) {
        Some(ms) => ms.min(u32::MAX as u64) as u32,
        None => 0,
    }
}

/// 一个以 tick 为单位的**绝对时间点**（自启动起算）。
///
/// # 它解决什么问题
///
/// [`ticks`] 给的是裸 `u32`，[`millis`] 给的是**已经缩放成毫秒**的 `u32`。两者
/// 之间缺一层：调用方可能想要微秒、纳秒，或者想要无损的"秒 + 纳秒"分解；而一旦
/// 走 [`millis`]，tick 分辨率就永久丢了（1 kHz 下是 1 ms，1024 Hz 下是
/// 0.9765625 ms，一律被截断）。
///
/// 本类型只保存 tick 原值，换算发生在**调用点**，粒度由调用方挑：
/// [`to_nanos`](Self::to_nanos)、[`to_micros`](Self::to_micros)、
/// [`to_millis`](Self::to_millis)、[`to_secs`](Self::to_secs)，或者用
/// [`split`](Self::split) 拿到未截断的秒 + 纳秒。
///
/// # 为什么是 u64
///
/// `TICK_COUNT` 用 `u32` 是中断上下文的原子成本所迫（见其文档）。一个纯**值
/// 类型**没有这个约束：拷贝就是寄存器搬运。换成 `u64` 换来两点：
///
/// - 1 kHz 下回绕周期从 49.7 天变成约 5.8 亿年，**两个时间点可以直接用 `<`
///   比较**，不必像 [`elapsed_ticks`] 那样靠 `wrapping_sub`；
/// - 将来 tick 真正扩展成 64 位时，本类型 API 不用改。
///
/// # 为什么不用 f64
///
/// 看起来"用小数的毫秒"精度更高，实际上有两处反效果：
///
/// 1. 本 crate 的 target 是 `thumbv7em-none-eabi`（**无 `hf` 后缀，软浮点**），
///    双精度的乘除会链入 `__aeabi_dmul` / `__aeabi_ddiv`，体积与延迟都远大于
///    一条整数除法；软件 `ddiv` 还**不是常数时间**，误用到超时判断路径上会
///    引入不确定延迟。
/// 2. 精度天花板是 tick，不是小数位。1 kHz 下真实分辨率就是 1 ms，
///    `1499.0` 与 `1499.0000001` 携带的信息量完全相同。
///
/// 真需要浮点时，请在**解算模块**里对**差值**做一次转换
/// （`(t1.as_ticks() - t0.as_ticks()) as f64`），不要让它进入内核时间语义，
/// 更不要对绝对值做相减。
///
/// # hz 从哪里来
///
/// 换算方法接受 `hz` 参数而不是内部直接读 [`ticks_per_second`]，是因为解算器
/// 可能需要在 host 上复算或显式固定基准。但**除了解算器，调用方应当传
/// [`ticks_per_second`] 的返回值**：传别的值等于制造第二套时间基准，而本模块
/// 的设计前提是"全系统只有一条时间线"。
///
/// # 已知局限
///
/// [`now`](Self::now) 仍从 `u32` 的 `TICK_COUNT` 取数，所以底层 `u32` 回绕的
/// 那一刻，`now()` 的返回值会跳回 0。要做到无跳变，必须在 [`on_tick`] 里维护
/// 一个回绕世代号（或改成 64 位计数），那是引入长时间运行需求之后的事；当前
/// M3/M4 阶段不引入，是因为多一个跨中断/线程的复合读取会带来真实的一致性成本，
/// 而现阶段的运行时长比 49.7 天短得多。
///
/// **这类"已知局限"要写在这里而不是留给读者猜**：否则将来有人拿它做跨越回绕点
/// 的日志对比，会把跳变当成软件 bug。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TickInstant(u64);

// 本类型是**给调用方用的换算入口**，内核自己不消费 `to_*` 系列（只有
// `millis()` 用 `split()`）。与 task.rs 里 `set_context` / `mark_ready` 同理：
// 接口形态先固定，等 M4/M5 的延时与超时模块来调用。
#[allow(dead_code)]
impl TickInstant {
    /// 由裸 tick 数构造。用于把历史采样值（例如 [`ticks`] 的返回值）提升成本类型。
    #[inline]
    pub const fn from_ticks(raw: u64) -> Self {
        Self(raw)
    }

    /// 取出原始 tick 数。需要与其它模块交换"纯数字"时用它。
    ///
    /// 这是无损的：本类型不保存任何换算结果，因此不存在"取出来已经不是原值"的
    /// 问题。
    #[inline]
    pub const fn as_ticks(self) -> u64 {
        self.0
    }

    /// 采样当前时刻。
    ///
    /// 只是 [`ticks`] 的提升，因此中断与线程上下文都可调用，成本是一次 32 位
    /// load。回绕局限见类型文档。
    #[inline]
    pub fn now() -> Self {
        Self(ticks() as u64)
    }

    /// 从 `earlier` 到 `self` 经过了多少个 tick。
    ///
    /// 用 `saturating_sub` 而不是 `wrapping_sub`：`u64` 在可预见的运行时长内不
    /// 回绕，所以"后者大于前者"只可能是参数传反了。此时返回 0，而不是一个巨大
    /// 的正数 —— 后者会让超时判断误以为"已经等了很久"（[`elapsed_ticks`] 在
    /// `u32` 上就有这个坑，本类型不复刻）。
    #[inline]
    pub fn since(self, earlier: Self) -> u64 {
        self.0.saturating_sub(earlier.0)
    }

    /// 分解成"整秒 + 秒内纳秒"，**不做任何粗粒度截断**（误差 < 1 ns）。
    ///
    /// `hz == 0`（平台尚未调用 [`set_ticks_per_second`]）时返回 `None`，而不是
    /// 退化成 0 —— 让"时间语义没起来"在调用点显形，而不是伪装成一个合法值。
    ///
    /// # 溢出
    ///
    /// 两步都不会溢出：`secs = t / hz` 必不大于 `t`；`rem < hz <= u32::MAX`，
    /// 所以 `rem * 1_000_000_000 < 2^32 × 10^9 ≈ 4.3e18`，仍在 `u64` 范围内。
    /// 也就是说，**不管 `hz` 多大，这里都不需要 `checked_*`** —— 这是选"先取
    /// 余数再缩放"而不是"先乘后除"的直接收益。
    pub fn split(self, hz: u32) -> Option<TimeParts> {
        if hz == 0 {
            return None;
        }
        let hz = hz as u64;
        Some(TimeParts {
            secs: self.0 / hz,
            // 余数单独缩放，最大限度利用整数位宽：最大截断误差 < 1 ns，
            // 比 f64 在该量级上的表示精度还高。
            nanos: (self.0 % hz * 1_000_000_000 / hz) as u32,
        })
    }

    /// 换算成整秒（向下取整）。
    ///
    /// 永远不会溢出，因此只在 `hz == 0` 时返回 `None`。
    #[inline]
    pub fn to_secs(self, hz: u32) -> Option<u64> {
        self.split(hz).map(|parts| parts.secs)
    }

    /// 换算成整毫秒（向下取整）。
    ///
    /// 返回 `None` 有两种原因：`hz == 0`，或结果超出 `u64`。后者在 1 kHz 下需要
    /// 约 5.8 亿年，实际不可达，但仍然用 `checked_*` 写出来 —— 让"不可能"由
    /// 类型表达，而不是靠一句注释约定。
    #[inline]
    pub fn to_millis(self, hz: u32) -> Option<u64> {
        let parts = self.split(hz)?;
        parts
            .secs
            .checked_mul(1_000)?
            .checked_add((parts.nanos / 1_000_000) as u64)
    }

    /// 换算成整微秒（向下取整）。
    ///
    /// 1 kHz 的 tick 粒度是 1000 μs，所以结果的低 3 位恒为 0；这不是 bug，
    /// 而是"换算不能创造分辨率"的直接体现。要真正拿到微秒级时间，需要时钟源
    /// 在 [`on_tick`] 里额外捕获硬件计数器余量，属于时钟源层的工作。
    #[inline]
    pub fn to_micros(self, hz: u32) -> Option<u64> {
        let parts = self.split(hz)?;
        parts
            .secs
            .checked_mul(1_000_000)?
            .checked_add((parts.nanos / 1_000) as u64)
    }

    /// 换算成整纳秒（向下取整）。
    #[inline]
    pub fn to_nanos(self, hz: u32) -> Option<u64> {
        let parts = self.split(hz)?;
        parts.secs.checked_mul(1_000_000_000)?.checked_add(parts.nanos as u64)
    }
}

/// [`TickInstant::split`] 的结果：把 tick 换算成"整秒 + 秒内纳秒"。
///
/// 两个字段都是未截断的整数；`nanos` 保证小于 `1_000_000_000`。要打印成
/// `1.250` 这类形式，用格式参数 `{}.{:09}`，不要为了打印转成浮点 —— 软浮点
/// 目标上 `f64` 的格式化会拖进 `core::fmt` 的 `flt2dec`，体积远大于本模块全部
/// 代码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeParts {
    /// 整秒部分。
    pub secs: u64,
    /// 秒内纳秒，恒 `< 1_000_000_000`。
    pub nanos: u32,
}
