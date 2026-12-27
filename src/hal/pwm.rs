//! KestrelOS 的 PWM 扩展接口（`embedded-hal` 1.0 之外的 Timer/PWM 能力）。
//!
//! # 为什么单独一个模块（不是塞进 `hal::timer::Timer`）
//!
//! `embedded-hal` 1.0 的 PWM 只有 [`embedded_hal::pwm::SetDutyCycle`]（`max_duty_cycle` +
//! `set_duty_cycle`）：**没有周期、没有极性、没有对齐、没有安全停止**。那些能力属于
//! 「定时器通道」而不是「通用定时器」，所以单独成 trait，按通道实现，
//! 由平台 HAL 的 `PwmChannel`（`hal::stm32f4::pwm` / `hal::stm32h743::pwm`）实现。
//!
//! # 所有权与冲突规则（硬约束）
//!
//! 1. **同一 Timer 实例的多个通道共享 PSC/ARR**：改频率会改变同实例所有通道的周期。
//! 2. 因此 [`PwmExt::set_frequency_hz`] 在**同实例还有其它通道处于使能状态**时返回
//!    `Err(HalError::Busy)`，绝不静默改掉别人的周期。
//! 3. **不提供**无条件强制改频率的接口（设计书 §5.3）。需要改周期时，先让同实例所有通道
//!    安全停止，再用 [`PwmExt::reconfigure_period`] 做事务式重配置；检查不过就 `Busy`，
//!    硬件保持原状。
//! 4. 通道级独占由 `hal::pin::ChannelClaim` 保证；实例级由 `TimerInstanceLease` 引用计数保证。
//! 5. 关断顺序固定：先清本通道输出使能（`CCER.CCxE`）再停表（`CR1.CEN=0`），
//!    [`PwmExt::emergency_stop`] 额外产生一次 UG 让影子寄存器落入安全值。

use crate::hal::HalError;

/// PWM 占空比满量程（千分比）。
pub const PWM_MAX_DUTY: u16 = 1000;

/// 输出极性。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Polarity {
    /// 有效电平 = 高（`CCER.CCxP = 0`）。
    ActiveHigh,
    /// 有效电平 = 低（`CCER.CCxP = 1`）。
    ActiveLow,
}

/// 计数对齐方式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Alignment {
    /// 边沿对齐（`CR1.CMS = 00`）：`f = clk / ((PSC+1) × (ARR+1))`。
    Edge,
    /// 中心对齐（`CR1.CMS = 01`，模式 1）：周期 = 2×ARR 个计数，
    /// 即 `f = clk / ((PSC+1) × 2 × ARR)`。
    Center,
}

/// PWM 通道扩展接口（`Error = <Self as embedded_hal::pwm::ErrorType>::Error` 由实现决定，
/// 本仓库统一是 [`HalError`]）。
pub trait PwmExt {
    /// 当前频率（Hz）。
    fn frequency_hz(&self) -> u32;

    /// 当前占空比（千分比 0..=1000）。
    fn duty_permille(&self) -> u16;

    /// 改频率（保持本通道占空比）。**同实例还有其它通道使能 → `Err(HalError::Busy)`**。
    fn set_frequency_hz(&mut self, hz: u32) -> Result<(), HalError>;

    /// **事务式重配置周期**（设计书 §5.4）：只有在同实例**所有**通道输出都已安全停止
    /// （`CCER` 里该实例没有任何 `CCxE`）时才允许改 PSC/ARR；否则 `Err(HalError::Busy)`。
    ///
    /// 顺序：检查所有权 → 检查所有输出已停 → 停计数 → 写 PSC/ARR/CCR → 更新事件 →
    /// 按请求恢复本通道输出。任一检查失败不改硬件。
    fn reconfigure_period(&mut self, hz: u32) -> Result<(), HalError>;

    /// 设置极性（`CCER.CCxP`）。
    fn set_polarity(&mut self, polarity: Polarity) -> Result<(), HalError>;

    /// 当前极性。
    fn polarity(&self) -> Polarity;

    /// 设置对齐方式（会重写时基，冲突规则同 [`PwmExt::set_frequency_hz`]）。
    fn set_alignment(&mut self, alignment: Alignment) -> Result<(), HalError>;

    /// 当前对齐方式。
    fn alignment(&self) -> Alignment;

    /// 使能本通道输出（`CCER.CCxE=1`；实例已在计数时只开该位）。
    fn enable(&mut self) -> Result<(), HalError>;

    /// 关闭本通道输出（只清 `CCER.CCxE`，**不**影响同实例其它通道）。
    fn disable(&mut self) -> Result<(), HalError>;

    /// 安全停止：关本通道输出；若同实例没有其它使能通道，再停表 + 产生更新事件。
    fn emergency_stop(&mut self) -> Result<(), HalError>;

    /// **时钟变化后的重算**：按当前 `timer_clock_hz()` 重新计算 `PSC`/`ARR`，
    /// 保持当前请求频率与占空比。同实例其它通道仍使能 → `Err(HalError::Busy)`。
    fn resync_clock(&mut self) -> Result<(), HalError>;
}

// ---------------------------------------------------------------------
// P4：高级定时器（TIM1/TIM8）扩展契约。
//
// 按「不得把所有能力塞进一个巨型 trait」的约束，这里拆成 4 个**独立小 trait**，
// 都由同一个 `PwmChannel` 句柄实现；非高级定时器调用返回 `Err(HalError::Unsupported)`，
// **绝不**用空实现冒充（不会静默成功）。
// ---------------------------------------------------------------------

/// 主输出闸门（`BDTR.MOE`）。
///
/// 设计书 §P2.5：**禁止无条件打开 MOE**。`configure_pwm` 不会动 MOE；
/// 必须由调用方显式调用 [`MainOutput::set_main_output`] 才把波形送到引脚。
pub trait MainOutput {
    /// 开/关主输出；非高级定时器 → `Err(HalError::Unsupported)`。
    fn set_main_output(&mut self, enable: bool) -> Result<(), HalError>;
    /// 当前 `BDTR.MOE`（非高级定时器恒 `false`）。
    fn main_output_enabled(&self) -> bool;
}

/// 死区时间（`BDTR.DTG`，仅高级定时器）。
pub trait DeadTime {
    /// 按 `t_DTS` tick 数设死区。**不可编码的值 → `Err(HalError::Config)`**（不近似）。
    fn set_dead_time_ticks(&mut self, ticks: u32) -> Result<(), HalError>;
    /// 读回 `DTG` 编码（非高级定时器 `None`）。
    fn dead_time_encoded(&self) -> Option<u8>;
}

/// 互补输出（`CHx` + `CHxN`，仅高级定时器）。
pub trait Complementary {
    /// 打开互补输出并使能 `CCxNE`；`main_active_low`/`complementary_active_low`
    /// 分别写 `CCxP`/`CCxNP`。**不改 MOE**。
    fn enable_complementary(
        &mut self,
        main_active_low: bool,
        complementary_active_low: bool,
    ) -> Result<(), HalError>;
    /// 只清 `CCxNE`（主输出 `CCxE` 保持）。
    fn disable_complementary(&mut self) -> Result<(), HalError>;
    /// `CCxNE` 读回（互补输出是否使能；非高级定时器恒 `false`）。
    fn complementary_enabled(&self) -> bool;
}

/// Break 输入（`BDTR.BKE`/`BKP`/`BKF`，仅高级定时器）。
pub trait BreakInput {
    /// 配置并使能 Break（`filter` 取 0..=7；`polarity_low` = 低电平有效）。
    /// **不改 MOE**。非高级定时器 → `Err(HalError::Unsupported)`。
    fn configure_break(&mut self, polarity_low: bool, filter: u32) -> Result<(), HalError>;
    /// 关 Break 输入（清 `BKE`）。
    fn disable_break(&mut self) -> Result<(), HalError>;
    /// Break 事件标志 `SR.BIF`。
    fn break_pending(&self) -> bool;
    /// 清 Break 标志。
    fn clear_break(&mut self);
}

/// 死区 tick 数 → `DTG` 编码（纯函数，便于测试）；不可编码返回 `None`。
///
/// 覆盖参考手册的四段（`t_DTS` = 1 tick）：
///
/// - `DTG[7:5]=0xx` → `DT = DTG × t_DTS`，`0..=127`；
/// - `DTG[7:5]=10x` → `DT = (64 + DTG[5:0]) × 2 t_DTS`，`128..=254`（步进 2，`DTG=128..=191`）；
/// - `DTG[7:5]=110` → `DT = (32 + DTG[4:0]) × 8 t_DTS`，`256..=504`（步进 8，`DTG=192..=223`）；
/// - `DTG[7:5]=111` → `DT = (32 + DTG[4:0]) × 16 t_DTS`，`512..=1008`（步进 16，`DTG=224..=255`，
///   `1008` 对应 `DTG=255`）。
///
/// 落在步进空隙（如 129、255、505、520、1000）的值**不可编码**，返回 `None`，不近似。
pub fn encode_dead_time_ticks(dt_ticks: u32) -> Option<u8> {
    if dt_ticks == 0 {
        return Some(0);
    }
    if dt_ticks <= 127 {
        return Some(dt_ticks as u8);
    }
    // DTG[7:5] = 10x: DT = (64 + DTG[5:0]) * 2 t_DTS  -> 128..=254 (step 2)
    if (128..=254).contains(&dt_ticks) && dt_ticks % 2 == 0 {
        return Some((128 + (dt_ticks - 128) / 2) as u8);
    }
    // DTG[7:5] = 110: DT = (32 + DTG[4:0]) * 8 t_DTS  -> 256..=504 (step 8)
    if (256..=504).contains(&dt_ticks) && dt_ticks % 8 == 0 {
        return Some((192 + (dt_ticks / 8 - 32)) as u8);
    }
    // DTG[7:5] = 111: DT = (32 + DTG[4:0]) * 16 t_DTS -> 512..=992 (step 32)
    if (512..=1008).contains(&dt_ticks) && dt_ticks % 16 == 0 {
        return Some((224 + (dt_ticks / 16 - 32)) as u8);
    }
    None
}
