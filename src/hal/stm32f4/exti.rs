//! STM32F4 HAL 的 EXTI 输入（`ExtiInput`：外部中断边沿引脚 + 挂起清除）。

use super::gpio::GpioInput;
use super::irq::IrqLine;
use crate::arch::armv7m::nvic;
use crate::platform::stm32f4::exti;
use crate::hal::HalError;

// ============================ EXTI（M2-05） ============================

/// HAL 的 EXTI 输入引脚：`GpioInput` + EXTI 线 + 占用一条 IRQ 线。
///
/// `new(pin, Edge)`：占用 IRQ（由引脚号决定）+ 配置 SYSCFG/EXTI，初始屏蔽。
/// `enable_interrupt(handler)`：安装 `handler`（ISR 内必须清 EXTI 挂起位——用
/// [`exti_clear_pending`]）→ EXTI 解除屏蔽 → NVIC 使能（优先级默认 `0x80`）。
/// `Drop`：禁 NVIC、卸 handler、屏蔽 EXTI 线；引脚占用随 `GpioInput` 释放。
pub struct ExtiInput {
    pin: GpioInput,
    line: exti::Exti,
    irq: Option<IrqLine>,
    armed: bool,
}

impl ExtiInput {
    /// 为 `pin` 建立边沿中断输入（占该线的 IRQ；线与引脚号绑定）。
    pub fn new(pin: GpioInput, edge: exti::Edge) -> Result<Self, HalError> {
        let line_no = pin.pin.number;
        let irq = exti::irq_for_line(line_no).ok_or(HalError::Config)?;
        let line = exti::Exti::init(pin.pin.port, line_no, edge).map_err(|_| HalError::Config)?;
        let mut irq_line = IrqLine::claim_internal(irq)?;
        irq_line.set_priority(crate::arch::armv7m::PERIPHERAL_PRIO_DEFAULT)?;
        Ok(Self {
            pin,
            line,
            irq: Some(irq_line),
            armed: false,
        })
    }
    /// 本句柄的 EXTI 线号 / IRQ 号。
    pub fn line(&self) -> u8 {
        self.line.line()
    }
    /// 对应 NVIC IRQ 号。
    pub fn irq(&self) -> u16 {
        self.line.irq()
    }
    /// 安装 handler、解除 EXTI 屏蔽并使能 NVIC。handler 在 ISR 中运行，必须调用
    /// [`exti_clear_pending`]（或 `clear_pending()` 无法在 `fn()` 中捕获 self，故用自由函数）。
    pub fn enable_interrupt(&mut self, handler: crate::arch::armv7m::irq::Handler) -> Result<(), HalError> {
        let irq = self.irq.as_mut().ok_or(HalError::Config)?;
        if !irq.has_handler() {
            irq.install_handler(handler)?;
        }
        let irq_no = self.line.irq();
        self.line.clear_pending();
        nvic::clear_pending(irq_no);
        self.line.enable();
        irq.enable()?;
        self.armed = true;
        Ok(())
    }
    /// 关闭中断：禁 NVIC、屏蔽 EXTI 线（保留 handler 与配置）。
    pub fn disable_interrupt(&mut self) {
        if let Some(irq) = &self.irq {
            let _ = irq.disable();
        }
        self.line.disable();
        self.armed = false;
    }
    /// EXTI 挂起位是否置位。
    pub fn is_pending(&self) -> bool {
        self.line.is_pending()
    }
    /// 清 EXTI 挂起位。
    pub fn clear_pending(&self) {
        self.line.clear_pending();
    }
    /// 软件触发本线（写 SWIER；真实硬件 EXTI 路径，不依赖引脚电平）。
    pub fn software_trigger(&self) {
        self.line.software_trigger();
    }
    /// 是否已解除屏蔽。
    pub fn is_armed(&self) -> bool {
        self.armed && self.line.is_enabled()
    }
    /// 读引脚电平（转 `InputPin`）。
    pub fn is_high(&mut self) -> Result<bool, HalError> {
        use embedded_hal::digital::InputPin as _;
        self.pin.is_high()
    }
    /// 读引脚电平（低）。
    pub fn is_low(&mut self) -> Result<bool, HalError> {
        use embedded_hal::digital::InputPin as _;
        self.pin.is_low()
    }
    /// 读回 EXTI 寄存器诊断：`(imr_bit, rtsr_bit, ftsr_bit, port_code)`。
    pub fn diagnostics(&self) -> (bool, bool, bool, u32) {
        (
            self.line.imr_bit(),
            self.line.rtsr_bit(),
            self.line.ftsr_bit(),
            self.line.port_code(),
        )
    }
}

impl Drop for ExtiInput {
    fn drop(&mut self) {
        // 先关 NVIC/卸 handler（`irq` 字段的 Drop 也会做同样收尾），再屏蔽线。
        self.irq = None;
        self.line.disable();
        self.line.clear_pending();
    }
}

/// ISR 内清 EXTI 线 `line` 的挂起位（供 `fn()` handler 使用；不需要 `ExtiInput` 的借用）。
pub fn exti_clear_pending(line: u8) {
    exti::clear_pending_raw(line);
}
