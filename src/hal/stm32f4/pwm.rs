//! STM32F4 HAL 的 PWM 通道（`PwmChannel`：`embedded_hal::pwm::SetDutyCycle` + [`PwmExt`]）。
//!
//! 2026-12-26 P2 重写。能力与限制（如实）：
//!
//! - **多通道共享周期**：同一个定时器实例可以由多个 `PwmChannel` 共享（实例引用计数
//!   `TimerInstanceLease` + 通道独占 `ChannelClaim`）。新通道加入时**不改时基**（PSC/ARR），
//!   只写自己的 CCMR 字段/CCER/CCR；若请求频率与实例当前频率不同 → `Err(HalError::Busy)`。
//! - **改频率冲突**：同实例还有别的通道使能 → `set_frequency_hz` 返回 `Busy`；
//!   需要改周期时先让所有通道安全停止，再用 `reconfigure_period`（事务式，设计书 §5.4）。
//! - 极性通过 `CCER.CCxP` 实现；`Alignment::Center` **尚未实现**（`set_alignment` 返回
//!   `Err(HalError::Unsupported)`，不是空实现）。
//! - 高级定时器（TIM1/TIM8）的 `BDTR.MOE` **不自动打开**，由调用方经平台
//!   `set_main_output(true)` 显式打开；因此 `PwmChannel` 本身不碰 MOE。
//! - **未实机验证**（没有示波器/回环证据）。

use crate::hal::pin::{ChannelClaim, TimerInstanceLease};
use crate::hal::pwm::{Alignment, Polarity, PwmExt};
pub use crate::hal::pwm::PWM_MAX_DUTY;
use crate::hal::reclaim::Tracked;
use crate::hal::HalError;
use crate::platform::stm32f4::timer::{self, Channel};

use super::ownership::{pack, release_timer, track};

/// 一个 PWM 输出通道（`!Copy`）。
pub struct PwmChannel {
    timer: timer::Timer,
    inst: timer::Instance,
    channel: Channel,
    lease: Option<TimerInstanceLease>,
    claim: Option<ChannelClaim>,
    /// 输出引脚占用（`None` = 调用方自行管理引脚，例如板级在配 AF 时已登记）。
    pin_claim: Option<crate::hal::pin::PinClaim>,
    reclaim: Option<Tracked>,
    freq_hz: u32,
    duty: u16,
    polarity: Polarity,
    alignment: Alignment,
}

impl core::fmt::Debug for PwmChannel {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PwmChannel")
            .field("inst", &self.inst)
            .field("channel", &self.channel)
            .field("freq_hz", &self.freq_hz)
            .field("duty", &self.duty)
            .finish()
    }
}

/// 通道在实例内的 0 基下标（0..=3）。
pub const fn channel_index(channel: Channel) -> u8 {
    match channel {
        Channel::Ch1 => 0,
        Channel::Ch2 => 1,
        Channel::Ch3 => 2,
        Channel::Ch4 => 3,
    }
}

impl PwmChannel {
    /// 申请一个通道：占用实例（共享）与该通道（独占），并按 `freq_hz` / `duty_permille`
    /// 配置。频率/占空比非法 → `Err(Config)`；实例已有通道且频率不同、或通道/实例被占 →
    /// `Err(Config)`/`Err(Busy)`。
    pub fn new(
        inst: timer::Instance,
        channel: Channel,
        freq_hz: u32,
        duty_permille: u16,
    ) -> Result<Self, HalError> {
        if freq_hz == 0 || duty_permille > PWM_MAX_DUTY {
            return Err(HalError::Config);
        }
        let idx = inst.index() as u8;
        let lease = TimerInstanceLease::acquire(idx)?;
        let claim = ChannelClaim::claim(idx, channel_index(channel))?;
        let duty = duty_permille.min(PWM_MAX_DUTY);
        let timer = if TimerInstanceLease::holders(idx) == 1 {
            // 第一个通道：初始化时基并按请求配置。
            let t = timer::Timer::init(inst).map_err(|_| HalError::Config)?;
            t.configure_pwm(channel, freq_hz, duty)
                .map_err(|_| HalError::Config)?;
            t
        } else {
            // 加入已有实例：不改 PSC/ARR；频率必须与实例当前频率相同。
            let t = timer::Timer::attach(inst);
            let cur = t.pwm_frequency_hz();
            if cur != 0 && cur != freq_hz {
                return Err(HalError::Busy);
            }
            t.configure_channel_only(channel, duty);
            t
        };
        let reclaim = track(pack([idx, channel_index(channel), 8, 0]), release_timer);
        Ok(Self {
            timer,
            inst,
            channel,
            lease: Some(lease),
            claim: Some(claim),
            pin_claim: None,
            reclaim,
            freq_hz,
            duty,
            polarity: Polarity::ActiveHigh,
            alignment: Alignment::Edge,
        })
    }

    /// 定时器实例。
    pub fn instance(&self) -> timer::Instance {
        self.inst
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

    /// 预分频寄存器读回（诊断/证据记录用）。
    pub fn prescaler(&self) -> u32 {
        self.timer.prescaler()
    }

    /// 自动重装寄存器读回（诊断/证据记录用）。
    pub fn period_raw(&self) -> u32 {
        self.timer.period_ticks().saturating_sub(1)
    }

    /// 本通道 `CCRx` 读回（诊断/证据记录用）。
    pub fn compare_raw(&self) -> u32 {
        self.timer.duty_raw(self.channel)
    }

    /// 实例 `CR1` 读回（诊断：CEN/ARPE/CMS 等）。
    pub fn cr1(&self) -> u32 {
        self.timer.cr1()
    }

    /// 实例计数器读回（诊断）。
    pub fn counter(&self) -> u32 {
        self.timer.counter()
    }

    /// 由硬件 PSC/ARR/对齐反算的频率（Hz；0 = 无法判定）。证据记录用。
    pub fn pwm_frequency_hz(&self) -> u32 {
        self.timer.pwm_frequency_hz()
    }

    /// 实例当前使能通道掩码（bit0..3 = CH1..CH4）。
    pub fn enabled_channels(&self) -> u32 {
        self.timer.enabled_mask()
    }

    /// 附带输出引脚的占用登记（板级在配好 AF 后调用；`Drop`/`close` 时释放）。
    pub fn with_pin_claim(mut self, claim: crate::hal::pin::PinClaim) -> Self {
        self.pin_claim = Some(claim);
        self
    }

    /// 同实例是否还有**其它**通道处于使能状态。
    fn other_channels_enabled(&self) -> bool {
        let mask = self.timer.enabled_mask();
        mask & !(1u32 << channel_index(self.channel)) != 0
    }

    /// 显式关闭：停本通道、若没有其它使能通道则安全停止、关时钟门控、释放占用。
    pub fn close(mut self) -> Result<(), HalError> {
        self.timer.disable_channel(self.channel);
        if !self.other_channels_enabled() {
            self.timer.safe_stop();
        }
        let key = pack([self.inst.index() as u8, channel_index(self.channel), 8, 0]);
        self.timer.deinit();
        crate::kernel::port::critical(|| release_timer(key));
        // 先显式释放通道位与实例租约，再 forget 跳过 Drop（Drop 会再写已关时钟的寄存器）。
        // 实机发现：不这样做 `TimerInstanceLease` 引用计数会永久 +1（P2.6 断言
        // `timer.pwm_close_releases` 因此失败）。
        self.lease.take();
        self.claim.take();
        self.pin_claim.take();
        core::mem::forget(self);
        Ok(())
    }
}

impl Drop for PwmChannel {
    fn drop(&mut self) {
        // 保守：Drop 只关本通道输出，不停表、不关时钟（可能还有别的通道在用）。
        self.timer.disable_channel(self.channel);
        let _ = (&self.lease, &self.claim, &self.reclaim);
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

    fn set_duty_cycle(&mut self, duty: u16) -> Result<(), HalError> {
        let duty = duty.min(PWM_MAX_DUTY);
        self.timer.set_duty_permille(self.channel, duty);
        self.duty = duty;
        Ok(())
    }
}

impl PwmExt for PwmChannel {
    fn frequency_hz(&self) -> u32 {
        self.freq_hz
    }

    fn duty_permille(&self) -> u16 {
        self.duty
    }

    fn set_frequency_hz(&mut self, hz: u32) -> Result<(), HalError> {
        if hz == 0 {
            return Err(HalError::Config);
        }
        if self.other_channels_enabled() {
            // 设计书 §5.3：同实例还有其它通道在输出时**不允许**改 PSC/ARR。
            return Err(HalError::Busy);
        }
        self.timer
            .configure_pwm(self.channel, hz, self.duty)
            .map_err(|_| HalError::Config)?;
        self.freq_hz = hz;
        Ok(())
    }

    fn reconfigure_period(&mut self, hz: u32) -> Result<(), HalError> {
        if hz == 0 {
            return Err(HalError::Config);
        }
        // 事务式（设计书 §5.4）：要求该实例**所有**通道输出都已停止，否则 Busy、不动硬件。
        if self.timer.enabled_mask() != 0 {
            return Err(HalError::Busy);
        }
        self.timer
            .configure_pwm(self.channel, hz, self.duty)
            .map_err(|_| HalError::Config)?;
        // 事务结束时保持"输出停止"状态（由调用方 enable 恢复）。
        self.timer.disable_channel(self.channel);
        self.freq_hz = hz;
        Ok(())
    }

    fn set_polarity(&mut self, polarity: Polarity) -> Result<(), HalError> {
        self.timer
            .set_polarity(self.channel, polarity == Polarity::ActiveHigh);
        self.polarity = polarity;
        Ok(())
    }

    fn polarity(&self) -> Polarity {
        self.polarity
    }

    fn set_alignment(&mut self, alignment: Alignment) -> Result<(), HalError> {
        if alignment == self.alignment {
            return Ok(());
        }
        match alignment {
            Alignment::Center => {
                if self.other_channels_enabled() {
                    return Err(HalError::Busy);
                }
                self.timer
                    .configure_pwm_center(self.channel, self.freq_hz, self.duty)
                    .map_err(|_| HalError::Config)?;
                self.alignment = Alignment::Center;
                Ok(())
            }
            Alignment::Edge => {
                if self.other_channels_enabled() {
                    return Err(HalError::Busy);
                }
                self.timer
                    .configure_pwm(self.channel, self.freq_hz, self.duty)
                    .map_err(|_| HalError::Config)?;
                self.alignment = Alignment::Edge;
                Ok(())
            }
        }
    }

    fn alignment(&self) -> Alignment {
        self.alignment
    }

    fn enable(&mut self) -> Result<(), HalError> {
        self.timer.configure_channel_only(self.channel, self.duty);
        Ok(())
    }

    fn disable(&mut self) -> Result<(), HalError> {
        self.timer.disable_channel(self.channel);
        Ok(())
    }

    fn emergency_stop(&mut self) -> Result<(), HalError> {
        self.timer.disable_channel(self.channel);
        if !self.other_channels_enabled() {
            self.timer.safe_stop();
        }
        Ok(())
    }
    fn resync_clock(&mut self) -> Result<(), HalError> {
        if self.other_channels_enabled() {
            return Err(HalError::Busy);
        }
        let freq = self.freq_hz;
        let r = if self.alignment == crate::hal::pwm::Alignment::Center {
            self.timer.configure_pwm_center(self.channel, freq, self.duty)
        } else {
            self.timer.configure_pwm(self.channel, freq, self.duty)
        };
        r.map_err(|_| HalError::Config)
    }

}

// ---------------------------------------------------------------------
// P4：高级定时器扩展（TIM1/TIM8）。非高级定时器一律 `Err(Unsupported)`，
// 不返回假成功。
// ---------------------------------------------------------------------

impl crate::hal::pwm::MainOutput for PwmChannel {
    fn set_main_output(&mut self, enable: bool) -> Result<(), HalError> {
        if self.timer.set_main_output(enable) {
            Ok(())
        } else {
            Err(HalError::Unsupported)
        }
    }
    fn main_output_enabled(&self) -> bool {
        self.timer.main_output_enabled()
    }
}

impl crate::hal::pwm::DeadTime for PwmChannel {
    fn set_dead_time_ticks(&mut self, ticks: u32) -> Result<(), HalError> {
        if !self.inst.is_advanced() {
            return Err(HalError::Unsupported);
        }
        if self.timer.set_dead_time_ticks(ticks) {
            Ok(())
        } else {
            Err(HalError::Config)
        }
    }
    fn dead_time_encoded(&self) -> Option<u8> {
        self.timer.dead_time_encoded()
    }
}

impl crate::hal::pwm::Complementary for PwmChannel {
    fn enable_complementary(
        &mut self,
        main_active_low: bool,
        complementary_active_low: bool,
    ) -> Result<(), HalError> {
        if !self
            .timer
            .configure_complementary(self.channel, self.duty, main_active_low, complementary_active_low)
        {
            return Err(HalError::Unsupported);
        }
        self.polarity = if main_active_low {
            crate::hal::pwm::Polarity::ActiveLow
        } else {
            crate::hal::pwm::Polarity::ActiveHigh
        };
        Ok(())
    }
    fn disable_complementary(&mut self) -> Result<(), HalError> {
        if self.timer.set_complementary_output(self.channel, false) {
            Ok(())
        } else {
            Err(HalError::Unsupported)
        }
    }
    fn complementary_enabled(&self) -> bool {
        self.timer.complementary_output_enabled(self.channel)
    }
}

impl crate::hal::pwm::BreakInput for PwmChannel {
    fn configure_break(&mut self, polarity_low: bool, filter: u32) -> Result<(), HalError> {
        if filter > 7 {
            return Err(HalError::Config);
        }
        if self.timer.configure_break(true, polarity_low, filter) {
            Ok(())
        } else {
            Err(HalError::Unsupported)
        }
    }
    fn disable_break(&mut self) -> Result<(), HalError> {
        if self.timer.configure_break(false, false, 0) {
            Ok(())
        } else {
            Err(HalError::Unsupported)
        }
    }
    fn break_pending(&self) -> bool {
        self.timer.break_pending()
    }
    fn clear_break(&mut self) {
        self.timer.clear_break();
    }
}

impl crate::hal::timer::ErrorType for PwmChannel {
    type Error = HalError;
}

impl crate::hal::timer::TimerDma for PwmChannel {
    fn set_update_dma(&mut self, enable: bool) -> Result<(), HalError> {
        self.timer.set_dma_update(enable);
        Ok(())
    }
    fn set_compare_dma(&mut self, enable: bool) -> Result<(), HalError> {
        self.timer.set_dma_compare(self.channel, enable);
        Ok(())
    }
    fn configure_dma_burst(&mut self, dcr: u32, dmar: u32) -> Result<(), HalError> {
        self.timer.configure_dma_burst(dcr, dmar);
        Ok(())
    }
    fn dma_request_bits(&self) -> u32 {
        self.timer.dier()
    }
}
