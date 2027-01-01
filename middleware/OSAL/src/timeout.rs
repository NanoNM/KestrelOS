//! OSAL 公共超时类型与换算规则。
//!
//! 语义统一（`design.md` §4.2）：
//!
//! - 所有阻塞类接口都用 [`Timeout`] 表达等待策略，**不用** OS 专有的 tick 数；
//! - 超时是"上限"不是"下限"：允许提前返回（事件先到），不允许超过上限继续等；
//! - 超时返回 [`crate::OsalError::Timeout`]，且**操作没有发生**；
//! - `Finite(Duration::ZERO)` 等价于 [`Timeout::NoWait`]（不阻塞），适配器必须先做
//!   归一化（[`Timeout::normalized`]）；
//! - `Forever` 表示"直到成功或对象关闭"，实现上可以无限重试。

use core::time::Duration;

/// OSAL 统一超时策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Timeout {
    /// 不等待：立即尝试一次，失败即返回（`WouldBlock`/`Timeout`）。
    NoWait,

    /// 最多等待给定墙钟时长。
    ///
    /// `Duration::ZERO` 与 [`Timeout::NoWait`] 等价（见 [`Timeout::normalized`]）。
    Finite(Duration),

    /// 一直等到操作成功，或对象被关闭/销毁。
    Forever,
}

impl Timeout {
    /// 永远等待。
    pub const FOREVER: Self = Self::Forever;

    /// 不等待。
    pub const NO_WAIT: Self = Self::NoWait;

    /// 毫秒超时。
    pub const fn from_millis(millis: u64) -> Self {
        Self::Finite(Duration::from_millis(millis))
    }

    /// 微秒超时。
    pub const fn from_micros(micros: u64) -> Self {
        Self::Finite(Duration::from_micros(micros))
    }

    /// 是否永不等待（`NoWait`，或 `Finite(0)`）。
    pub const fn is_no_wait(self) -> bool {
        match self {
            Self::NoWait => true,
            Self::Finite(d) => d.is_zero(),
            Self::Forever => false,
        }
    }

    /// 是否无限等待。
    pub const fn is_forever(self) -> bool {
        matches!(self, Self::Forever)
    }

    /// 归一化：`Finite(0)` → `NoWait`。
    pub const fn normalized(self) -> Self {
        if self.is_no_wait() {
            Self::NoWait
        } else {
            self
        }
    }

    /// 等待时长的上界；`Forever` 返回 `None`，`NoWait` 返回 `Some(ZERO)`。
    pub const fn duration(self) -> Option<Duration> {
        match self {
            Self::NoWait => Some(Duration::ZERO),
            Self::Finite(d) => Some(d),
            Self::Forever => None,
        }
    }

    /// 把等待上界换算成节拍数（**向上取整**，至少 1 拍；`Forever` 返回 `None`）。
    ///
    /// 取整方向是契约的一部分：向下取整会让"等待 1 ms"在 100 Hz 节拍下变成 0 拍，
    /// 也就是不等待——那就不再是"最多等这么久"，而是"根本不等"。
    ///
    /// 结果超过 `u32::MAX` 拍时饱和到 `u32::MAX`；`ticks_per_second == 0` 视为未配置，
    /// 同样返回 `u32::MAX`（调用方应先保证节拍已配置）。
    pub fn to_ticks(self, ticks_per_second: u32) -> Option<u32> {
        let duration = match self.normalized() {
            Self::NoWait => return Some(0),
            Self::Forever => return None,
            Self::Finite(d) => d,
        };
        if ticks_per_second == 0 {
            return Some(u32::MAX);
        }
        let micros = duration.as_micros();
        let hz = ticks_per_second as u128;
        // ceil(micros * hz / 1_000_000)，用 u128 防溢出。
        let ticks = (micros * hz).div_ceil(1_000_000);
        Some(if ticks > u32::MAX as u128 {
            u32::MAX
        } else {
            ticks as u32
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_duration_is_no_wait() {
        assert!(Timeout::NoWait.is_no_wait());
        assert!(Timeout::Finite(Duration::ZERO).is_no_wait());
        assert_eq!(Timeout::Finite(Duration::ZERO).normalized(), Timeout::NoWait);
        assert!(!Timeout::Finite(Duration::from_nanos(1)).is_no_wait());
        assert!(!Timeout::Forever.is_no_wait());
        assert!(Timeout::Forever.is_forever());
    }

    #[test]
    fn duration_accessor() {
        assert_eq!(Timeout::NoWait.duration(), Some(Duration::ZERO));
        assert_eq!(Timeout::Forever.duration(), None);
        assert_eq!(
            Timeout::from_millis(5).duration(),
            Some(Duration::from_millis(5))
        );
        assert_eq!(Timeout::from_micros(7).duration(), Some(Duration::from_micros(7)));
    }

    #[test]
    fn tick_conversion_rounds_up() {
        assert_eq!(Timeout::NoWait.to_ticks(1000), Some(0));
        assert_eq!(Timeout::Forever.to_ticks(1000), None);
        // 1 ms @ 1000 Hz = 1 拍。
        assert_eq!(Timeout::from_millis(1).to_ticks(1000), Some(1));
        // 1 ms @ 100 Hz = 0.1 拍 → 向上取整 1 拍（不能变成"不等"）。
        assert_eq!(Timeout::from_millis(1).to_ticks(100), Some(1));
        // 15 ms @ 100 Hz = 1.5 拍 → 2 拍。
        assert_eq!(Timeout::from_millis(15).to_ticks(100), Some(2));
        // 1 µs @ 1 kHz = 0.001 拍 → 1 拍。
        assert_eq!(Timeout::from_micros(1).to_ticks(1000), Some(1));
        // 恰好整数时不额外加一拍。
        assert_eq!(Timeout::from_millis(2).to_ticks(1000), Some(2));
    }

    #[test]
    fn tick_conversion_saturates() {
        assert_eq!(Timeout::from_millis(1).to_ticks(0), Some(u32::MAX));
        // 5000 s @ 1000 Hz = 5_000_000 拍（远未饱和）。
        assert_eq!(
            Timeout::Finite(Duration::from_secs(5_000)).to_ticks(1000),
            Some(5_000_000)
        );
        // 5_000_000 s @ 1000 Hz = 5e9 拍 > u32::MAX → 饱和。
        assert_eq!(
            Timeout::Finite(Duration::from_secs(5_000_000)).to_ticks(1000),
            Some(u32::MAX)
        );
    }
}
