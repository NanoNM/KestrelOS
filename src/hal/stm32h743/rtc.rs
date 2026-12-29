//! STM32H743 HAL 的 RTC（`Rtc`：BCD 日历读写，LSI/LSE 时钟）。
//!
//! 2026-12-26 新增（1.0 P2）。底层是 `platform::stm32h743::rtc`（RTC v2 寄存器）。
//!
//! # 能力与限制（如实）
//!
//! - 独占唯一的 RTC 实例（`PeripheralClaim::Rtc`，序号 0）；`Drop` **不**关时钟（备份域时钟
//!   关掉就会丢日历，保守起见不碰 BDCR）。
//! - `new(clock)` 初始化（选 LSI 或尝试 LSE、写 `PRER` 得 1 Hz、等 `RSF`）；
//!   `datetime()` 读、`set_datetime()` 写。
//! - **没有**闹钟/唤醒/时间戳/校准/亚秒；**未实机验证**（无 LSE 晶振、无实机走时证据）。
//! - RTC 是全局单例：第二个 `Rtc::new` 会 `Err(Config)`（占用表拦住）。

use crate::hal::pin::{PeripheralClaim, PeripheralKind};
use crate::hal::reclaim::Tracked;
use crate::hal::HalError;
use crate::platform::stm32h743::rtc;

use super::ownership::{pack, release_rtc, track};

/// HAL 的 RTC 句柄（`!Copy`/`!Clone`）。
pub struct Rtc {
    claim: PeripheralClaim,
    reclaim: Option<Tracked>,
}

impl core::fmt::Debug for Rtc {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Rtc").finish()
    }
}

impl Rtc {
    /// 占用 RTC 并初始化（`clock` = LSI 或 LSE）。
    pub fn new(clock: rtc::RtcClock) -> Result<Self, HalError> {
        let claim = PeripheralClaim::claim(PeripheralKind::Rtc, 0)?;
        rtc::init(clock).map_err(map_rtc_error)?;
        let reclaim = track(pack([0, 0, 10, 0]), release_rtc);
        Ok(Self { claim, reclaim })
    }

    /// 读当前日期时间。
    pub fn datetime(&self) -> Result<rtc::DateTime, HalError> {
        rtc::datetime().map_err(map_rtc_error)
    }

    /// 写日期时间。
    pub fn set_datetime(&self, dt: &rtc::DateTime) -> Result<(), HalError> {
        rtc::set_datetime(dt).map_err(map_rtc_error)
    }

    /// 诊断：读 `RCC_BDCR`。
    pub fn bdcr(&self) -> u32 {
        rtc::bdcr()
    }

    /// 诊断：读 `RTC_ISR`。
    pub fn isr(&self) -> u32 {
        rtc::isr()
    }

    /// 显式关闭：只释放占用（**不**关 RTC 时钟，避免丢日历）。
    pub fn close(self) -> Result<(), HalError> {
        crate::kernel::port::critical(|| release_rtc(pack([0, 0, 10, 0])));
        core::mem::forget(self);
        Ok(())
    }
}

impl Drop for Rtc {
    fn drop(&mut self) {
        let _ = (&self.claim, &self.reclaim);
    }
}

impl crate::hal::reclaim::TrackedResource for Rtc {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

/// 平台 RTC 错误 → [`HalError`]。
fn map_rtc_error(e: rtc::RtcError) -> HalError {
    match e {
        rtc::RtcError::Timeout => HalError::Timeout,
        rtc::RtcError::Invalid => HalError::Config,
    }
}
