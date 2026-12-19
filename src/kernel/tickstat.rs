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
//! 每次 `record` 是 3~4 条原子读改写，只发生在节拍中断里；不分配、不阻塞、不打印。

use core::sync::atomic::{AtomicU32, Ordering};

/// 已记录的样本数（节拍处理次数）。
static SAMPLES: AtomicU32 = AtomicU32::new(0);
/// 最近一次节拍处理的耗时（CPU 周期）。
static LAST_CYCLES: AtomicU32 = AtomicU32::new(0);
/// 观测到的单次节拍处理最大耗时（CPU 周期）。
static MAX_CYCLES: AtomicU32 = AtomicU32::new(0);
/// 耗时超过一拍预算的次数（"节拍超周期"）。
static OVERRUNS: AtomicU32 = AtomicU32::new(0);
/// 最近一次判定使用的预算（一拍 = 多少 CPU 周期；0 = 未提供）。
static BUDGET_CYCLES: AtomicU32 = AtomicU32::new(0);

/// 记录一次节拍处理的耗时。
///
/// - `used_cycles`：本次处理从入口到记账点经过的 CPU 周期数（调用方用 `wrapping_sub` 求差）；
/// - `budget_cycles`：一拍对应的周期数（即节拍周期）；为 0 时只记账不判超周期。
///
/// 可重入安全：各计数器独立原子更新；并发（理论上只有一个节拍源）不会破坏单调性。
#[inline]
pub fn record(used_cycles: u32, budget_cycles: u32) {
    SAMPLES.fetch_add(1, Ordering::Relaxed);
    LAST_CYCLES.store(used_cycles, Ordering::Release);
    // 最大值的无锁更新：只增不减。
    let mut prev = MAX_CYCLES.load(Ordering::Relaxed);
    while used_cycles > prev {
        match MAX_CYCLES.compare_exchange_weak(prev, used_cycles, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => break,
            Err(cur) => prev = cur,
        }
    }
    if budget_cycles != 0 {
        BUDGET_CYCLES.store(budget_cycles, Ordering::Relaxed);
        if used_cycles > budget_cycles {
            OVERRUNS.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// 已记录的样本数。0 表示当前端口/平台没有提供周期计数器（或从未进入过节拍处理）。
#[inline]
pub fn samples() -> u32 {
    SAMPLES.load(Ordering::Acquire)
}

/// 最近一次节拍处理的耗时（CPU 周期）。
#[inline]
pub fn last_cycles() -> u32 {
    LAST_CYCLES.load(Ordering::Acquire)
}

/// 观测到的单次节拍处理最大耗时（CPU 周期）。
#[inline]
pub fn max_cycles() -> u32 {
    MAX_CYCLES.load(Ordering::Acquire)
}

/// 节拍超周期次数（耗时 > 一拍预算）。
#[inline]
pub fn overruns() -> u32 {
    OVERRUNS.load(Ordering::Acquire)
}

/// 最近一次判定使用的一拍预算（CPU 周期；0 = 未提供）。
#[inline]
pub fn budget_cycles() -> u32 {
    BUDGET_CYCLES.load(Ordering::Acquire)
}

/// 清空全部统计（自测/诊断用）。
pub fn reset() {
    SAMPLES.store(0, Ordering::Release);
    LAST_CYCLES.store(0, Ordering::Release);
    MAX_CYCLES.store(0, Ordering::Release);
    OVERRUNS.store(0, Ordering::Release);
    BUDGET_CYCLES.store(0, Ordering::Release);
}

/// 是否已经观测到超周期（便捷判定）。
#[inline]
pub fn overloaded() -> bool {
    overruns() > 0
}
