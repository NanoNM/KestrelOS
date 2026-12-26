//! STM32H743 HAL 的 IRQ 线句柄（`IrqLine`）与 EXTI 输入（`ExtiInput`）。
//!
//! 2026-12-26 新增（H7 全层级完善阶段）。**未实机验证**。
//!
//! `IrqLine` 的内容与 F4 版本同构（都用架构层的 `arch::armv7m::irq` 槽位表 +
//! `arch::armv7m::nvic` + `hal::irq::Claim`）：中断控制器是 Cortex-M7 的 NVIC，与具体
//! STM32 系列无关，因此这里没有"重写一套"的必要；差异只在回收键与 `exti` 平台驱动。

use crate::arch::armv7m::nvic;
use crate::hal::irq as hal_irq;
use crate::hal::reclaim::Tracked;
use crate::hal::HalError;
use crate::platform::stm32h743::exti;

use super::gpio::GpioInput;
use super::ownership::{pack, release_irq, track};

// ============================ IRQ ============================

/// 一条**已被占用**的 IRQ 线（[`crate::hal::irq::Claim`]，`!Copy`/`!Clone`）。
///
/// `install_handler(fn())` 把 handler 装入 `arch::armv7m::irq` 的固定槽位表；`enable()` 要求
/// 已安装 handler 且优先级不高于策略分区上限（`>= PERIPHERAL_PRIO_MIN`）；`Drop` 自动关
/// NVIC、清挂起、卸 handler、释放占用。
pub struct IrqLine {
    claim: hal_irq::Claim,
    handler: Option<crate::arch::armv7m::irq::Handler>,
    reclaim: Option<Tracked>,
}

impl IrqLine {
    /// 内部构造用：不登记回收记录（嵌入到外层句柄里）。
    pub(super) fn claim_internal(irq: u16) -> Result<Self, HalError> {
        Ok(Self {
            claim: hal_irq::Claim::claim(irq)?,
            handler: None,
            reclaim: None,
        })
    }

    /// 占用 IRQ 线 `irq`（独立句柄；登记任务终止回收）。
    pub fn claim(irq: u16) -> Result<Self, HalError> {
        let claim = hal_irq::Claim::claim(irq)?;
        let reclaim = track(
            pack([(irq & 0xFF) as u8, (irq >> 8) as u8, 0, 0]),
            release_irq,
        );
        Ok(Self {
            claim,
            handler: None,
            reclaim,
        })
    }

    /// 被占用的 IRQ 号。
    pub fn irq(&self) -> u16 {
        self.claim.irq()
    }

    /// 为这条线安装 handler（`fn()`，在 ISR 上下文运行）。重复安装 → `Err(Config)`。
    pub fn install_handler(
        &mut self,
        handler: crate::arch::armv7m::irq::Handler,
    ) -> Result<(), HalError> {
        if self.handler.is_some() || self.irq() >= 240 {
            return Err(HalError::Config);
        }
        crate::arch::armv7m::irq::register(self.irq(), handler).map_err(|_| HalError::Config)?;
        self.handler = Some(handler);
        Ok(())
    }

    /// 卸载 handler（若当前登记的就是本句柄安装的）。返回是否卸掉了。
    pub fn uninstall_handler(&mut self) -> bool {
        if let Some(h) = self.handler.take() {
            crate::arch::armv7m::irq::unregister(self.irq(), h)
        } else {
            false
        }
    }

    /// 是否已安装 handler。
    pub fn has_handler(&self) -> bool {
        self.handler.is_some()
    }

    /// 使能 NVIC 线。要求：已安装 handler；当前优先级数值 `>= PERIPHERAL_PRIO_MIN`。
    pub fn enable(&self) -> Result<(), HalError> {
        if self.handler.is_none() {
            return Err(HalError::Config);
        }
        if nvic::priority(self.irq()) < crate::arch::armv7m::PERIPHERAL_PRIO_MIN {
            return Err(HalError::Config);
        }
        nvic::enable(self.irq());
        Ok(())
    }

    /// 禁用 NVIC 线（同时清挂起，避免重新使能时立刻进中断）。
    pub fn disable(&self) -> Result<(), HalError> {
        nvic::disable(self.irq());
        nvic::clear_pending(self.irq());
        Ok(())
    }

    /// 是否使能。
    pub fn is_enabled(&self) -> Result<bool, HalError> {
        Ok(nvic::is_enabled(self.irq()))
    }

    /// 软件挂起。
    pub fn set_pending(&self) -> Result<(), HalError> {
        nvic::set_pending(self.irq());
        Ok(())
    }

    /// 清除挂起。
    pub fn clear_pending(&self) -> Result<(), HalError> {
        nvic::clear_pending(self.irq());
        Ok(())
    }

    /// 是否挂起。
    pub fn is_pending(&self) -> Result<bool, HalError> {
        Ok(nvic::is_pending(self.irq()))
    }

    /// 当前优先级（读回 NVIC IPR）。
    pub fn priority(&self) -> u8 {
        nvic::priority(self.irq())
    }

    /// 设置优先级。`prio < PERIPHERAL_PRIO_MIN` → `Err(Config)`，不写寄存器。
    pub fn set_priority(&self, prio: u8) -> Result<(), HalError> {
        if prio < crate::arch::armv7m::PERIPHERAL_PRIO_MIN {
            return Err(HalError::Config);
        }
        nvic::set_priority(self.irq(), prio);
        Ok(())
    }

    /// 显式关闭：关 NVIC、清挂起、卸 handler、释放占用与回收记录。
    pub fn close(self) -> Result<(), HalError> {
        let irq = self.irq();
        crate::kernel::port::critical(|| {
            release_irq(pack([(irq & 0xFF) as u8, (irq >> 8) as u8, 0, 0]))
        });
        core::mem::forget(self);
        Ok(())
    }
}

impl Drop for IrqLine {
    fn drop(&mut self) {
        nvic::disable(self.irq());
        nvic::clear_pending(self.irq());
        self.uninstall_handler();
    }
}

impl crate::hal::reclaim::TrackedResource for IrqLine {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

// ============================ EXTI ============================

/// HAL 的 EXTI 输入引脚：`GpioInput` + EXTI 线 + 占用一条 IRQ 线。
///
/// `new(pin, edge)`：占用 IRQ（由引脚号决定）+ 配置 SYSCFG/EXTI，初始屏蔽。
/// `enable_interrupt(handler)`：安装 handler（ISR 内必须用 [`exti_clear_pending`] 清挂起位）
/// → EXTI 解除屏蔽 → NVIC 使能（优先级默认 `PERIPHERAL_PRIO_DEFAULT`）。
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
        let line_no = pin.pin().number;
        let irq = exti::irq_for_line(line_no).ok_or(HalError::Config)?;
        let line = exti::Exti::init(pin.pin().port, line_no, edge).map_err(|_| HalError::Config)?;
        let irq_line = IrqLine::claim_internal(irq)?;
        irq_line.set_priority(crate::arch::armv7m::PERIPHERAL_PRIO_DEFAULT)?;
        Ok(Self {
            pin,
            line,
            irq: Some(irq_line),
            armed: false,
        })
    }

    /// 本句柄的 EXTI 线号。
    pub fn line(&self) -> u8 {
        self.line.line()
    }

    /// 对应 NVIC IRQ 号。
    pub fn irq(&self) -> u16 {
        self.line.irq()
    }

    /// 安装 handler、解除 EXTI 屏蔽并使能 NVIC。
    pub fn enable_interrupt(
        &mut self,
        handler: crate::arch::armv7m::irq::Handler,
    ) -> Result<(), HalError> {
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

    /// 软件触发本线（写 `SWIER1`；真实硬件 EXTI 路径，不依赖引脚电平）。
    pub fn software_trigger(&self) {
        self.line.software_trigger();
    }

    /// 是否已解除屏蔽。
    pub fn is_armed(&self) -> bool {
        self.armed && self.line.is_enabled()
    }

    /// 读引脚电平。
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
        self.irq = None;
        self.line.disable();
        self.line.clear_pending();
    }
}

/// ISR 内清 EXTI 线 `line` 的挂起位（供 `fn()` handler 使用）。
pub fn exti_clear_pending(line: u8) {
    exti::clear_pending_raw(line);
}
