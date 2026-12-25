//! STM32F4 HAL 的 IRQ 线句柄（`IrqLine`：占用 + NVIC 优先级/使能 + Drop 释放）。

use super::ownership::*;
use crate::arch::armv7m::nvic;
use crate::hal::HalError;
use crate::hal::irq as hal_irq;
use crate::hal::reclaim::Tracked;

// ============================ IRQ ============================

/// 一条**已被占用**的 IRQ 线（[`crate::hal::irq::Claim`]，`!Copy`/`!Clone`）。
///
/// M2-05：`install_handler(fn())` 把 handler 装入 `arch::armv7m::irq` 的固定槽位表；`enable()`
/// 要求已安装 handler 且当前优先级在策略分区内（`>= PERIPHERAL_PRIO_MIN`，否则 `Err(Config)` —
/// 请先 `set_priority`）；`Drop` 自动关 NVIC、清挂起、卸 handler、释放占用（不再留下
/// "已使能但无人负责"的中断线）。
#[derive(Debug)]
pub struct IrqLine {
    claim: hal_irq::Claim,
    handler: Option<crate::arch::armv7m::irq::Handler>,
    reclaim: Option<Tracked>,
}

/// 内部构造用：不登记回收记录（嵌入到 `Serial`/`HardwareTimer`/`ExtiInput` 等外层句柄里）。
impl IrqLine {
    pub(super) fn claim_internal(irq: u16) -> Result<Self, HalError> {
        Ok(Self {
            claim: hal_irq::Claim::claim(irq)?,
            handler: None,
            reclaim: None,
        })
    }
}

impl IrqLine {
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
    pub fn install_handler(&mut self, handler: crate::arch::armv7m::irq::Handler) -> Result<(), HalError> {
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
    /// 使能 NVIC 线。要求：已安装 handler；当前优先级数值 `>= PERIPHERAL_PRIO_MIN`（策略分区）。
    /// 否则返回 `Err(Config)`（不做任何修改）。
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
    /// 设置优先级。`prio < PERIPHERAL_PRIO_MIN`（比策略分区更紧急）→ `Err(Config)`，不写寄存器。
    ///
    /// 说明：Cortex-M 数值越小越紧急；本内核把 `0x00..0x7F` 保留给内核/故障路径，外设用
    /// `0x80..=0xFF`。这是**项目策略分区**，不是硬件强制；SysTick/PendSV 仍为最低 (`0xFF`)。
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
        crate::kernel::port::critical(|| release_irq(pack([(irq & 0xFF) as u8, (irq >> 8) as u8, 0, 0])));
        core::mem::forget(self);
        Ok(())
    }
}

impl Drop for IrqLine {
    /// 安全收尾：关 NVIC、清挂起、卸 handler（若有），然后释放占用登记。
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
