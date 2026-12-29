//! STM32H743 Timer 更新中断句柄（P1：中断必须有**真实可执行**的处理路径）。
//!
//! 与其它句柄的分工：
//! - `platform::stm32h743::timer` 负责 `DIER.UIE` / `SR.UIF` / `EGR.UG` 这些寄存器位；
//! - `hal::timer::register_timer_handler` / `dispatch_timer_irq` 是中立的派发表；
//! - 本模块把**平台 IRQ 向量**接起来：为每个实例提供固定 trampoline（清 `UIF` → 派发），
//!   通过 `hal::stm32h743::irq::Line` 占用 NVIC 线并安装它，再负责使能/关闭。
//!
//! # 能力与限制（如实）
//!
//! - 只接**更新事件（UP）**这一条中断；`CCxIF` / `BIF` / `TIF` 的向量尚未接（未做）。
//! - NVIC 优先级必须 `>= arch::armv7m::PERIPHERAL_PRIO_MIN`（由 `irq::Line` 强制）。
//! - 回调运行在 ISR 上下文：不得阻塞、不得 `kprintln` 刷屏。
//! - 实机验证：H743 `selftest` 的 `timer.irq_path_executes`（见 `docs/evidence/`）。

use crate::arch::armv7m::irq::Handler;
use crate::hal::pin::TimerInstanceLease;
use crate::hal::timer::{dispatch_timer_irq, register_timer_handler, reset_timer_isr_count};
use crate::hal::HalError;
use crate::platform::stm32h743::timer::{self, Instance};

fn trampoline(inst: Instance) {
    timer::clear_update_flag(inst);
    dispatch_timer_irq(inst.index() as u8);
}

fn trampoline_tim2() {
    trampoline(Instance::Tim2);
}
fn trampoline_tim3() {
    trampoline(Instance::Tim3);
}
fn trampoline_tim4() {
    trampoline(Instance::Tim4);
}
fn trampoline_tim5() {
    trampoline(Instance::Tim5);
}
fn trampoline_tim1() {
    trampoline(Instance::Tim1);
}
fn trampoline_tim8() {
    trampoline(Instance::Tim8);
}

fn trampoline_for(inst: Instance) -> Handler {
    match inst {
        Instance::Tim2 => trampoline_tim2,
        Instance::Tim3 => trampoline_tim3,
        Instance::Tim4 => trampoline_tim4,
        Instance::Tim5 => trampoline_tim5,
        Instance::Tim1 => trampoline_tim1,
        Instance::Tim8 => trampoline_tim8,
    }
}

/// 定时器更新中断句柄。
pub struct TimerUpdateIrq {
    inst: Instance,
    line: super::irq::IrqLine,
    _lease: TimerInstanceLease,
}

impl TimerUpdateIrq {
    /// 占用实例（共享租约）与该实例的 NVIC 线，安装固定 trampoline（**不**使能）。
    ///
    /// `priority` 必须 `>= PERIPHERAL_PRIO_MIN`，否则 `Err(HalError::Config)`。
    pub fn new(inst: Instance, priority: u8) -> Result<Self, HalError> {
        let idx = inst.index() as u8;
        let lease = TimerInstanceLease::acquire(idx)?;
        let mut line = super::irq::IrqLine::claim(inst.irq())?;
        line.set_priority(priority)?;
        line.install_handler(trampoline_for(inst))?;
        Ok(Self {
            inst,
            line,
            _lease: lease,
        })
    }

    /// 实例。
    pub fn instance(&self) -> Instance {
        self.inst
    }

    /// NVIC 线号。
    pub fn irq(&self) -> u16 {
        self.line.irq()
    }

    /// 登记回调（`fn()`，在 ISR 上下文执行）；重复登记 → `Busy`。
    pub fn register(&mut self, handler: fn()) -> Result<(), HalError> {
        register_timer_handler(self.inst.index() as u8, handler)
    }

    /// 清 ISR 进入计数（断言用）。
    pub fn reset_isr_count(&self) {
        reset_timer_isr_count(self.inst.index() as u8);
    }

    /// 使能 NVIC 线（先 `register` 再调用；要求平台侧已经置 `DIER.UIE`）。
    pub fn enable(&mut self) -> Result<(), HalError> {
        self.line.enable()
    }

    /// 关闭 NVIC 线。
    pub fn disable(&mut self) -> Result<(), HalError> {
        self.line.disable()
    }


    /// NVIC 线是否使能（诊断）。
    pub fn line_is_enabled(&self) -> bool {
        self.line.is_enabled().unwrap_or(false)
    }

    /// NVIC 线是否挂起（诊断）。
    pub fn line_is_pending(&self) -> bool {
        self.line.is_pending().unwrap_or(false)
    }

    /// 软件挂起该中断线（用于验证向量→trampoline→派发的真实 ISR 路径）。
    pub fn line_set_pending(&mut self) -> Result<(), HalError> {
        self.line.set_pending()
    }

    /// 当前 NVIC 优先级（诊断）。
    pub fn priority(&self) -> u8 {
        self.line.priority()
    }

    /// 使能 `DIER.UIE` 并打开 NVIC（计时器需自行 `configure` + `start`）。
    pub fn enable_update_irq(&self, timer: &timer::Timer) -> Result<(), HalError> {
        timer.enable_update_irq();
        self.line.enable()
    }

    /// 关闭 `DIER.UIE` 与 NVIC。
    pub fn disable_update_irq(&self, timer: &timer::Timer) -> Result<(), HalError> {
        timer.disable_update_irq();
        self.line.disable()
    }
}
