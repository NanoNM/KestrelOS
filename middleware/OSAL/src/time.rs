//! OSAL 时间接口：单调时钟、精度声明、延时。
//!
//! # 为什么 OSAL 自己定义时间点类型
//!
//! `no_std` 下没有 `core::time::Instant`；即便有，它也不保证"自启动以来的微秒数"
//! 这种跨 OS 可移植的语义。OSAL 因此提供 [`crate::Instant`]（`u64` 微秒），
//! 把"时间原点"留给适配器定义，把"单调不减 + 微秒单位"作为契约固定下来。
//!
//! # 禁止由 Middleware 自己算时间
//!
//! Middleware **不得**依赖 `Duration` 累加来估计时间（那会在 tickless idle、
//! 节拍补偿、低功耗休眠时产生漂移）。所有"现在"都来自 [`TimeOps::now`]。
//!
//! 适配器必须处理底层时钟的退化形态（`design.md` §7.3）：节拍计数回绕（KestrelOS
//! 为 `u32` tick，1 kHz 下约 49.7 天）、高分辨率计数器不可用、"失去同步"计数。
//! 这些都必须在适配器内部吸收成"单调的 `u64` 微秒"，而不是把回绕泄漏给 Middleware。

use crate::error::OsalError;
use crate::types::Instant;
use core::time::Duration;

/// 时间接口。
///
/// 上下文约束：
///
/// - [`TimeOps::now`] / [`TimeOps::resolution`]：任意上下文（含 ISR）；
/// - [`TimeOps::delay`] / [`TimeOps::delay_until`]：**任务上下文**；ISR 中调用返回
///   [`OsalError::WrongContext`]。
pub trait TimeOps {
    /// 当前时间点（单调不减，微秒）。
    ///
    /// 任意上下文可调用，包括 ISR（在 ISR 里读时间必须是无阻塞、常数时间的）。
    fn now(&self) -> Instant;

    /// 名义分辨率（时间戳的最小可信刻度）。
    ///
    /// 例：只有 1 kHz 节拍时 `Duration::from_millis(1)`；有 µs 级高分辨率计数器时
    /// 可以是 `Duration::from_micros(1)`。分辨率**不是**精度保证：
    /// 具体抖动由 OS 的节拍/tickless 行为决定。
    ///
    /// 用途：Middleware 用它决定"多小的超时没有意义"（例如小于分辨率的超时会被
    /// 升到 1 个刻度），避免把"等待 1 µs"写成无意义的重试循环。
    fn resolution(&self) -> Duration;

    /// 阻塞延时 `duration`。
    ///
    /// 任务上下文；ISR 中调用返回 `WrongContext`。
    ///
    /// - 允许比请求**更久**（调度与节拍粒度），不允许更短到破坏语义（`duration == 0`
    ///   只做一次让出/立即返回，不睡眠）；
    /// - 不使用 `Timeout`：延时是"必然发生"的等待，没有超时可言。
    fn delay(&self, duration: Duration) -> Result<(), OsalError>;

    /// 阻塞延时到绝对时间点 `deadline`。
    ///
    /// 任务上下文。若 `deadline` 已过（或为当前时刻），立即返回成功。
    /// 用于周期任务消除累积漂移：每周期在上一周期目标时刻上加一个固定 `period`，
    /// 而不是每次都 `delay(period)`。
    fn delay_until(&self, deadline: Instant) -> Result<(), OsalError>;

    /// 从 `since` 到现在经过的时长（默认实现，基于 [`TimeOps::now`]）。
    ///
    /// 适配器可以覆盖为更省事的实现（例如直接读高分辨率计数器），但语义必须相同，
    /// 且必须屏蔽回绕（`later < since` 时不得返回巨大值）。
    fn elapsed_since(&self, since: Instant) -> Duration {
        since.elapsed_to(self.now())
    }

    /// 现在之后 `duration` 的时刻（默认实现；溢出饱和）。
    fn now_plus(&self, duration: Duration) -> Instant {
        self.now().saturating_add(duration)
    }
}
