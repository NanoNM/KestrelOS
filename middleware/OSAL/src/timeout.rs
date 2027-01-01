//! OSAL 公共超时类型与换算规则。
//!
//! 语义统一（`design.md` §4.2）：
//!
//! - 所有阻塞类接口都用 [`Timeout`] 表达等待策略，**不用** OS 专有的 tick 数；
//! - `Finite` 是一次操作的等待预算；高分辨率等待可贴近预算，Tick 等待受节拍粒度限制；
//! - Tick 换算向上取整时，阻塞区间可能比预算多不到一个 Tick，另有调度延迟；
//! - 适配器必须以单调时钟截止时间管理整个操作，唤醒/重试后只等待剩余预算，不得重置完整超时；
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

    /// 等待预算。
    ///
    /// 高分辨率等待应尽量遵守该预算。Tick 驱动的适配器为避免把正时长截断成
    /// 零等待，通常向上取整到 Tick；因此实际阻塞区间可能比预算多不到一个 Tick，
    /// 并可能叠加调度延迟。适配器必须使用单调时钟截止时间，重试时只等待剩余预算。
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

    /// 把等待预算换算成节拍数（**向上取整**，正时长至少 1 拍；`Forever` 返回 `Ok(None)`）。
    ///
    /// 向上取整避免把正时长错误转换成不等待；Tick 粒度带来的潜在超额等待见本模块
    /// 顶部契约。适配器必须结合单调时钟截止时间管理重复唤醒与重试。
    ///
    /// `ticks_per_second == 0` 表示节拍未配置，对有限正时长返回 `InvalidParameter`；
    /// `NoWait` 和 `Forever` 不需要节拍频率，仍分别返回 `Ok(Some(0))` 和 `Ok(None)`。
    /// 超过 `u32::MAX` 拍时饱和到 `u32::MAX`。
    pub fn to_ticks(self, ticks_per_second: u32) -> Result<Option<u32>, crate::OsalError> {
        let duration = match self.normalized() {
            Self::NoWait => return Ok(Some(0)),
            Self::Forever => return Ok(None),
            Self::Finite(d) => d,
        };
        if ticks_per_second == 0 {
            return Err(crate::OsalError::InvalidParameter);
        }
        let nanos = duration.as_nanos();
        let hz = ticks_per_second as u128;
        // ceil(nanos * hz / 1_000_000_000)，避免 as_micros 截断亚微秒余数。
        let ticks = (nanos * hz).div_ceil(1_000_000_000).max(1);
        Ok(Some(if ticks > u32::MAX as u128 {
            u32::MAX
        } else {
            ticks as u32
        }))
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
        assert_eq!(Timeout::NoWait.to_ticks(1000), Ok(Some(0)));
        assert_eq!(Timeout::Forever.to_ticks(0), Ok(None));
        // 1 ms @ 1000 Hz = 1 拍。
        assert_eq!(Timeout::from_millis(1).to_ticks(1000), Ok(Some(1)));
        // 1 ms @ 100 Hz = 0.1 拍 → 向上取整 1 拍（不能变成"不等"）。
        assert_eq!(Timeout::from_millis(1).to_ticks(100), Ok(Some(1)));
        // 15 ms @ 100 Hz = 1.5 拍 → 2 拍。
        assert_eq!(Timeout::from_millis(15).to_ticks(100), Ok(Some(2)));
        // 1 µs @ 1 kHz = 0.001 拍 → 1 拍。
        assert_eq!(Timeout::from_micros(1).to_ticks(1000), Ok(Some(1)));
        // 小于 1 微秒的正时长也必须至少换算为一个 Tick。
        assert_eq!(Timeout::Finite(Duration::from_nanos(1)).to_ticks(1000), Ok(Some(1)));
        // 恰好整数时不额外加一拍。
        assert_eq!(Timeout::from_millis(2).to_ticks(1000), Ok(Some(2)));
        // 超过 Tick 边界的亚微秒余数不能被截断掉。
        assert_eq!(
            Timeout::Finite(Duration::from_nanos(1_000_001)).to_ticks(1000),
            Ok(Some(2))
        );
    }

    #[test]
    fn tick_conversion_saturates() {
        assert_eq!(
            Timeout::from_millis(1).to_ticks(0),
            Err(crate::OsalError::InvalidParameter)
        );
        // 5000 s @ 1000 Hz = 5_000_000 拍（远未饱和）。
        assert_eq!(
            Timeout::Finite(Duration::from_secs(5_000)).to_ticks(1000),
            Ok(Some(5_000_000))
        );
        // 5_000_000 s @ 1000 Hz = 5e9 拍 > u32::MAX → 饱和。
        assert_eq!(
            Timeout::Finite(Duration::from_secs(5_000_000)).to_ticks(1000),
            Ok(Some(u32::MAX))
        );
    }
}
