//! STM32H743 HAL 的 PWM 通道（`PwmChannel` + `embedded_hal::pwm::SetDutyCycle`）。
//!
//! 2026-12-26 新增（1.0 P2）。底层是 `platform::stm32h743::timer` 的 **PWM 模式 1**
//! （`CCMR` 的 `OCxM=110` + `OCxPE=1`、`CCER.CCxE`、`CCRx`、`PSC/ARR`）。
//!
//! # 能力与限制（如实）
//!
//! - 一个 `PwmChannel` 独占**整个定时器实例**（TIM2..TIM5）的一个通道；`PeripheralClaim::Timer`
//!   是按实例占用的——同一实例第二次 `new` 会 `Err(Config)`。`release_timer` 键的第 3 字节
//!   用 8 与 F4 侧区分（H7 的 `HardwareTimer` 用 7）。
//! - `max_duty_cycle() == 1000`（千分比），`set_duty_cycle(d)` 的值域 0..=1000。
//! - **未实机验证**：没有示波器/引脚验证；频率与占空比的寄存器换算只在代码层面成立。
//! - 无死区/互补输出（那是 TIM1/TIM8 高级定时器的 BDTR 特性，本模块只用 TIM2..TIM5）。
//! - 无输入捕获/输出比较其它模式。

use crate::hal::pin::{PeripheralClaim, PeripheralKind};
use crate::hal::reclaim::Tracked;
use crate::hal::HalError;
use crate::platform::stm32h743::timer::{self, Channel};

use super::ownership::{pack, release_timer, track};

/// PWM 占空比满量程（千分比）。
pub const PWM_MAX_DUTY: u16 = 1000;

/// 一个 PWM 输出通道（`!Copy`/`!Clone`）。
pub struct PwmChannel {
    timer: timer::Timer,
    channel: Channel,
    claim: PeripheralClaim,
    reclaim: Option<Tracked>,
    freq_hz: u32,
    duty: u16,
}

impl core::fmt::Debug for PwmChannel {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PwmChannel")
            .field("inst", &self.timer.instance())
            .field("channel", &self.channel)
            .field("freq_hz", &self.freq_hz)
            .field("duty", &self.duty)
            .finish()
    }
}

impl PwmChannel {
    /// 占用 `inst` 并配置 `channel` 为 PWM（`freq_hz`、`duty_permille` 0..=1000），随后启动计数。
    pub fn new(
        inst: timer::Instance,
        channel: Channel,
        freq_hz: u32,
        duty_permille: u16,
    ) -> Result<Self, HalError> {
        let idx = inst.index() as u8;
        let claim = PeripheralClaim::claim(PeripheralKind::Timer, idx)?;
        let timer = timer::init(inst).map_err(|_| HalError::Config)?;
        timer
            .configure_pwm(channel, freq_hz, duty_permille)
            .map_err(|_| HalError::Config)?;
        let reclaim = track(pack([idx, 0, 8, 0]), release_timer);
        Ok(Self {
            timer,
            channel,
            claim,
            reclaim,
            freq_hz,
            duty: duty_permille.min(PWM_MAX_DUTY),
        })
    }

    /// 定时器实例。
    pub fn instance(&self) -> timer::Instance {
        self.timer.instance()
    }

    /// 通道号。
    pub fn channel(&self) -> Channel {
        self.channel
    }

    /// 当前频率（Hz）。
    pub fn frequency_hz(&self) -> u32 {
        self.freq_hz
    }

    /// 当前占空比（千分比）。
    pub fn duty_permille(&self) -> u16 {
        self.duty
    }

    /// 读回 `CCRx`（诊断）。
    pub fn duty_raw(&self) -> u32 {
        self.timer.duty_raw(self.channel)
    }

    /// 改变频率（保持当前占空比）。
    pub fn set_frequency_hz(&mut self, freq_hz: u32) -> Result<(), HalError> {
        self.timer
            .configure_pwm(self.channel, freq_hz, self.duty)
            .map_err(|_| HalError::Config)?;
        self.freq_hz = freq_hz;
        Ok(())
    }

    /// 关闭通道输出（清 `CCER.CCxE`，停止计数）。
    pub fn disable(&mut self) {
        self.timer.stop();
        self.timer.disable_channel(self.channel);
    }

    /// 重新使能通道输出并启动计数（参数已配置好时用）。
    pub fn enable(&mut self) -> Result<(), HalError> {
        self.timer
            .configure_pwm(self.channel, self.freq_hz, self.duty)
            .map_err(|_| HalError::Config)
    }

    /// 显式关闭：停表、关通道、关时钟门控、释放占用与回收记录。
    pub fn close(self) -> Result<(), HalError> {
        self.timer.disable_channel(self.channel);
        let key = pack([self.timer.instance().index() as u8, 0, 8, 0]);
        self.timer.deinit();
        crate::kernel::port::critical(|| release_timer(key));
        core::mem::forget(self);
        Ok(())
    }
}

impl Drop for PwmChannel {
    fn drop(&mut self) {
        // 保守：`Drop` 不关时钟（可能是任务退役），只停输出。
        self.timer.disable_channel(self.channel);
        let _ = (&self.claim, &self.reclaim);
    }
}

impl crate::hal::reclaim::TrackedResource for PwmChannel {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

impl embedded_hal::pwm::ErrorType for PwmChannel {
    type Error = HalError;
}

impl embedded_hal::pwm::SetDutyCycle for PwmChannel {
    fn max_duty_cycle(&self) -> u16 {
        PWM_MAX_DUTY
    }

    fn set_duty_cycle(&mut self, duty: u16) -> Result<(), Self::Error> {
        let duty = duty.min(PWM_MAX_DUTY);
        self.timer.set_duty_permille(self.channel, duty);
        self.duty = duty;
        Ok(())
    }
}
