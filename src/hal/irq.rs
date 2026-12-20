//! 中断控制器门面 trait（HAL 自研；`embedded-hal` 1.0 没有 IRQ trait）。
//!
//! 抽象 NVIC 的最小操作集：使能/禁用、挂起/清除挂起、读回。平台实现见
//! [`super::stm32f4::Nvic`]（包装 `arch::armv7m::nvic`），mock 见 [`super::mock::MockIrq`]。

/// 中断控制器。
pub trait Controller {
    /// 错误类型。
    type Error;
    /// 使能中断号 `irq`。
    fn enable(&mut self, irq: u16) -> Result<(), Self::Error>;
    /// 禁用中断号 `irq`。
    fn disable(&mut self, irq: u16) -> Result<(), Self::Error>;
    /// 查询 `irq` 是否使能。
    fn is_enabled(&self, irq: u16) -> Result<bool, Self::Error>;
    /// 软件挂起 `irq`。
    fn set_pending(&mut self, irq: u16) -> Result<(), Self::Error>;
    /// 清除 `irq` 的挂起位。
    fn clear_pending(&mut self, irq: u16) -> Result<(), Self::Error>;
    /// 查询 `irq` 是否挂起。
    fn is_pending(&self, irq: u16) -> Result<bool, Self::Error>;
}
