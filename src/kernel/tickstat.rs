//! 节拍负载计量（诊断设施，K13）：记录每一次节拍中断处理占用了多少 CPU 周期。
//!
//! # 为什么需要它
//!
//! KI-031 的根因是"debug 构建下每拍内核记账工作超过 1 ms 节拍周期 → 节拍中断在退出前又被挂起 →
//! CPU 常驻节拍处理、线程模式饿死"。当时的证据是靠 SWD 读 `TICK_COUNT` 的增长速率反推的
//! （≈572 拍/s ⇒ ≈1.75 ms/拍）。本模块把这件事变成**内核自己就能报告**的数字：
//! 每次节拍处理结束时记下耗时，超过一拍预算就计一次"超周期"。
//!
//! # 架构无关性
//!
//! 内核不知道周期计数器在哪个寄存器：**谁有计数器谁调用 [`record`]**（ARM 端口的节拍入口
//! 在真实芯片上调用；没有计数器的平台/端口不调用，`samples()` 保持 0）。模块只做整数记账，
//! 全部是 32 位原子量（在只有 32 位原子指令的 RISC-V 上也能编译）。
//!
//! # 开销
//!
//! RT-02.4 起 `record` 只做普通读-算-写（不再有原子读改写），只发生在节拍中断里；
//! 不分配、不阻塞、不打印。读侧（`samples()` 等）先关中断取一致快照。

/// 记录一次节拍处理的耗时。
///
/// - `used_cycles`：本次处理从入口到记账点经过的 CPU 周期数（调用方用 `wrapping_sub` 求差）；
/// - `budget_cycles`：一拍对应的周期数（即节拍周期）；为 0 时只记账不判超周期。
///
/// 可重入安全：各计数器独立原子更新；并发（理论上只有一个节拍源）不会破坏单调性。
#[inline]
pub fn record(used_cycles: u32, budget_cycles: u32) {
    // RT-02.4：全部改成**普通读-算-写**。写者只有一个（节拍中断），读者是诊断/自测；
    // 32 位对齐单字读写在本架构上是原子的，不会读到撕裂值。
    //
    // 原来每次都 `fetch_add` + 一个 CAS 循环求 max：实测这一项在 64 MHz 无 Cache 的 H743 上
    // 占一次节拍处理的可观比例（几次 `ldrex/strex` 各几十到上百周期）。而 `tickstat` 本身就是
    // **测量设施**，它不能比它测量的对象还贵。
    unsafe {
        let s = STATS.get();
        (*s).0 = (*s).0.wrapping_add(1); // samples
        (*s).1 = used_cycles; // last
        if used_cycles > (*s).2 {
            (*s).2 = used_cycles; // max
        }
        if budget_cycles != 0 {
            (*s).3 = budget_cycles;
            if used_cycles > budget_cycles {
                (*s).4 = (*s).4.wrapping_add(1); // overruns
            }
        }
    }
}

/// 内部累计器：`(samples, last, max, budget, overruns)`。见 [`record`] 的并发说明。
struct TickStats(core::cell::UnsafeCell<(u32, u32, u32, u32, u32)>);
// SAFETY: 写者唯一（节拍中断），读者只做普通读；读之前调用方会先取一致快照（见 `snapshot`）。
unsafe impl Sync for TickStats {}

impl TickStats {
    #[inline]
    fn get(&'static self) -> *mut (u32, u32, u32, u32, u32) {
        self.0.get()
    }
}

static STATS: TickStats = TickStats(core::cell::UnsafeCell::new((0, 0, 0, 0, 0)));

/// 一次性读取全部计数（读之前关中断，保证是同一时刻的一致快照）。
fn snapshot() -> (u32, u32, u32, u32, u32) {
    let prev = crate::kernel::port::critical(|| unsafe { *STATS.get() });
    prev
}

/// 已记录的样本数。0 表示当前端口/平台没有提供周期计数器（或从未进入过节拍处理）。
#[inline]
pub fn samples() -> u32 {
    snapshot().0
}

/// 最近一次节拍处理的耗时（CPU 周期）。
#[inline]
pub fn last_cycles() -> u32 {
    snapshot().1
}

/// 观测到的单次节拍处理最大耗时（CPU 周期）。
#[inline]
pub fn max_cycles() -> u32 {
    snapshot().2
}

/// 节拍超周期次数（耗时 > 一拍预算）。
#[inline]
pub fn overruns() -> u32 {
    snapshot().4
}

/// 最近一次判定使用的一拍预算（CPU 周期；0 = 未提供）。
#[inline]
pub fn budget_cycles() -> u32 {
    snapshot().3
}

/// 清空全部统计（自测/诊断用）。
pub fn reset() {
    crate::kernel::port::critical(|| unsafe {
        let s = STATS.get();
        *s = (0, 0, 0, 0, 0);
    });
}

/// 是否已经观测到超周期（便捷判定）。
#[inline]
pub fn overloaded() -> bool {
    overruns() > 0
}
