//! STM32F4 HAL 的硬件定时器（`HardwareTimer` + TIM2..TIM5 IRQ 分发）。

use super::ownership::*;
use super::irq::IrqLine;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use crate::arch::armv7m::nvic;
use crate::platform::stm32f4::timer;
use crate::hal::HalError;
use crate::hal::pin::{PeripheralClaim, PeripheralKind};
use crate::hal::reclaim::Tracked;

// ============================ Timer（M2-06） ============================

/// 每个定时器实例的中断计数（`HardwareTimer::fires`）。
pub(super) static TIMER_FIRES: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
/// 可选用户回调指针（0 = 无）。
pub(super) static TIMER_CALLBACK: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

fn timer_irq(idx: usize) {
    let inst = match idx {
        0 => timer::Instance::Tim2,
        1 => timer::Instance::Tim3,
        2 => timer::Instance::Tim4,
        _ => timer::Instance::Tim5,
    };
    // 清更新标志（SR.UIF 写 0）。只有本实例中断会进来。
    timer::clear_update_flag(inst);
    TIMER_FIRES[idx].fetch_add(1, Ordering::Relaxed);
    let cb = TIMER_CALLBACK[idx].load(Ordering::Acquire);
    if cb != 0 {
        // SAFETY: 只可能来自 `HardwareTimer::set_callback` 存入的 `fn()`。
        let f: fn() = unsafe { core::mem::transmute::<usize, fn()>(cb) };
        f();
    }
}

fn tim2_irq() {
    timer_irq(0);
}
fn tim3_irq() {
    timer_irq(1);
}
fn tim4_irq() {
    timer_irq(2);
}
fn tim5_irq() {
    timer_irq(3);
}
static TIMER_IRQ_HANDLERS: [crate::arch::armv7m::irq::Handler; 4] = [tim2_irq, tim3_irq, tim4_irq, tim5_irq];

/// HAL 硬件定时器（`hal::timer::Timer` 的 STM32F4 实现，TIM2..TIM5，1 µs 计数分辨率）。
///
/// `claim(inst)` 占用 `PeripheralKind::Timer(inst)` + 该实例的 IRQ 线（但不使能 NVIC、不自动
/// 安装 handler）；`enable_interrupt()` 安装平台 trampoline 并开始计数中断；`fires()` 由 ISR
/// 递增；`stop()` 只停计数；`close()` deinit（停表、关中断、关时钟、恢复占用）。
#[derive(Debug)]
pub struct HardwareTimer {
    timer: timer::Timer,
    claim: PeripheralClaim,
    irq: IrqLine,
    reclaim: Option<Tracked>,
    interrupt_on: bool,
}

impl HardwareTimer {
    /// 占用 TIM 实例与其 IRQ，并配置为 1 µs 计数基准（不启动计数、不使能中断）。
    pub fn claim(inst: timer::Instance) -> Result<Self, HalError> {
        let idx = inst.index() as u8;
        let claim = PeripheralClaim::claim(PeripheralKind::Timer, idx)?;
        let irq = IrqLine::claim_internal(inst.irq())?;
        let timer = timer::Timer::init(inst).map_err(|_| HalError::Config)?;
        let reclaim = track(pack([idx, 0, 6, 0]), release_timer);
        TIMER_FIRES[inst.index()].store(0, Ordering::Relaxed);
        TIMER_CALLBACK[inst.index()].store(0, Ordering::Release);
        Ok(Self {
            timer,
            claim,
            irq,
            reclaim,
            interrupt_on: false,
        })
    }
    /// 实例。
    pub fn instance(&self) -> timer::Instance {
        self.timer.instance()
    }
    /// 计数分辨率（运行期由实际 PSC 与定时器时钟计算）。
    pub fn resolution_hz(&self) -> u32 {
        self.timer.tick_hz()
    }
    /// 读回预分频寄存器（诊断）。
    pub fn prescaler(&self) -> u32 {
        self.timer.prescaler()
    }
    /// 读回 `CR1`/`DIER`/`SR`（诊断）。
    pub fn registers(&self) -> (u32, u32, u32) {
        (self.timer.cr1(), self.timer.dier(), self.timer.sr())
    }
    /// 读回 `ARR` 对应的周期 tick。
    pub fn period_ticks(&self) -> u32 {
        self.timer.period_ticks()
    }

    /// M3-1：用 `TimerConfig`（单次/周期 + tick 数）启动定时。
    pub fn start_with(
        &mut self,
        cfg: crate::platform::config::TimerConfig,
    ) -> Result<(), HalError> {
        use crate::hal::timer::Timer as _;
        if cfg.periodic {
            self.start_periodic(cfg.period_ticks)
        } else {
            self.start_oneshot(cfg.period_ticks)
        }
    }
    /// 设置 ISR 内调用的用户回调（可选；ISR 内不得阻塞）。`None` 清除。
    pub fn set_callback(&mut self, callback: Option<fn()>) {
        let v = callback.map(|f| f as usize).unwrap_or(0);
        TIMER_CALLBACK[self.instance().index()].store(v, Ordering::Release);
    }
    /// 安装 timer trampoline 为 IRQ handler、设优先级 `0x80` 并启动计数中断。
    pub fn enable_interrupt(&mut self) -> Result<(), HalError> {
        if self.interrupt_on {
            return Ok(());
        }
        let idx = self.instance().index();
        self.irq.set_priority(crate::arch::armv7m::PERIPHERAL_PRIO_DEFAULT)?;
        self.irq.install_handler(TIMER_IRQ_HANDLERS[idx])?;
        TIMER_FIRES[idx].store(0, Ordering::Relaxed);
        self.timer.enable_update_irq();
        nvic::clear_pending(self.instance().irq());
        self.irq.enable()?;
        self.interrupt_on = true;
        Ok(())
    }
    /// 关闭更新中断（DIER.UIE=0、NVIC 禁用、清挂起），保留 handler 安装。
    pub fn disable_interrupt(&mut self) {
        self.timer.disable_update_irq();
        let _ = self.irq.disable();
        self.interrupt_on = false;
    }
    /// 显式关闭：停表、关中断、卸 handler、deinit（关时钟）、释放占用与回收记录。
    pub fn close(self) -> Result<(), HalError> {
        let idx = self.instance().index() as u8;
        crate::kernel::port::critical(|| release_timer(pack([idx, 0, 0, 0])));
        core::mem::forget(self);
        Ok(())
    }
}

impl Drop for HardwareTimer {
    /// 保守收尾：停计数并关中断源（`irq` 字段的 `Drop` 随后关 NVIC、卸 handler）；不关时钟。
    fn drop(&mut self) {
        self.timer.disable_update_irq();
        self.timer.stop();
    }
}

impl crate::hal::timer::ErrorType for HardwareTimer {
    type Error = HalError;
}

impl crate::hal::timer::Timer for HardwareTimer {
    fn resolution_hz(&self) -> u32 {
        self.timer.tick_hz()
    }
    fn start_oneshot(&mut self, ticks: u32) -> Result<(), Self::Error> {
        crate::hal::timer::validate_ticks(ticks)?;
        self.timer.configure(ticks, true).map_err(|_| HalError::Config)?;
        if self.interrupt_on {
            self.timer.enable_update_irq();
        }
        TIMER_FIRES[self.instance().index()].store(0, Ordering::Relaxed);
        self.timer.start();
        Ok(())
    }
    fn start_periodic(&mut self, ticks: u32) -> Result<(), Self::Error> {
        crate::hal::timer::validate_ticks(ticks)?;
        self.timer.configure(ticks, false).map_err(|_| HalError::Config)?;
        if self.interrupt_on {
            self.timer.enable_update_irq();
        }
        TIMER_FIRES[self.instance().index()].store(0, Ordering::Relaxed);
        self.timer.start();
        Ok(())
    }
    fn stop(&mut self) {
        self.timer.stop();
    }
    fn is_running(&self) -> bool {
        self.timer.is_running()
    }
    fn fires(&self) -> u32 {
        TIMER_FIRES[self.instance().index()].load(Ordering::Relaxed)
    }
    fn counter(&self) -> u32 {
        self.timer.counter()
    }
}

impl crate::hal::reclaim::TrackedResource for HardwareTimer {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}
