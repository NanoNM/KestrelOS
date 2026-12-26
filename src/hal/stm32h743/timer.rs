//! STM32H743 HAL 的硬件定时器（`HardwareTimer`）+ 时钟剖面（`Stm32h743Clock`）。
//!
//! 2026-12-26 新增（H7 全层级完善阶段）。**未实机验证**。
//!
//! # 与 F4 实现的**实质差异**（不掩饰）
//!
//! F4 的 `HardwareTimer` 走 **IRQ**：`enable_interrupt()` 安装 trampoline、ISR 里清 `UIF`
//! 并递增 `fires()`。H7 这里**没有**接线 NVIC/ISR：`fires()` 是**轮询**语义——每次调用检查
//! `SR.UIF`，若置位则计数 +1 并清标志。因此：
//!
//! - 两次 `fires()` 调用之间发生多次更新事件会被**折叠成 1 次**（订阅式中断不会）；
//! - 更新中断本身（`DIER.UIE`）可以打开，但**没有 handler 消费它**——一旦 `NVIC` 里使能了
//!   该 IRQ 而 handler 不存在，会进默认 handler。因此本适配器**不**使能 NVIC。
//!
//! 需要精确计数的调用方应自行周期读取 `counter()`（1 µs 分辨率）。这点写进
//! `docs/architecture/f4-h7-support-matrix.md`。

use crate::hal::pin::{PeripheralClaim, PeripheralKind};
use crate::hal::reclaim::Tracked;
use crate::hal::HalError;
use crate::platform::stm32h743::timer;

use super::ownership::{pack, release_timer, track};

/// HAL 硬件定时器（`hal::timer::Timer` 的 H743 实现，TIM2..TIM5，1 µs 计数基准，轮询计数）。
pub struct HardwareTimer {
    timer: timer::Timer,
    claim: PeripheralClaim,
    reclaim: Option<Tracked>,
    /// 轮询累计的更新事件次数。
    fires_seen: u32,
}

impl core::fmt::Debug for HardwareTimer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("HardwareTimer")
            .field("inst", &self.timer.instance())
            .field("tick_hz", &self.timer.tick_hz())
            .finish()
    }
}

impl HardwareTimer {
    /// 占用 TIM 实例并配置为 1 µs 计数基准（不启动计数）。
    pub fn claim(inst: timer::Instance) -> Result<Self, HalError> {
        let idx = inst.index() as u8;
        let claim = PeripheralClaim::claim(PeripheralKind::Timer, idx)?;
        let timer = timer::init(inst).map_err(|_| HalError::Config)?;
        let reclaim = track(pack([idx, 0, 7, 0]), release_timer);
        Ok(Self {
            timer,
            claim,
            reclaim,
            fires_seen: 0,
        })
    }

    /// 实例。
    pub fn instance(&self) -> timer::Instance {
        self.timer.instance()
    }

    /// 计数分辨率（运行期换算：APB1 定时器时钟 / (PSC+1)）。
    pub fn resolution_hz(&self) -> u32 {
        self.timer.tick_hz()
    }

    /// 读回预分频（诊断）。
    pub fn prescaler(&self) -> u32 {
        self.timer.prescaler()
    }

    /// 读回 `(CR1, DIER, SR)`（诊断）。
    pub fn registers(&self) -> (u32, u32, u32) {
        (self.timer.cr1(), self.timer.dier(), self.timer.sr())
    }

    /// 读回 `ARR` 对应的周期 tick。
    pub fn period_ticks(&self) -> u32 {
        self.timer.period_ticks()
    }

    /// 用 `TimerConfig` 启动（单次/周期 + tick 数）。
    pub fn start_with(
        &mut self,
        cfg: crate::platform::config::TimerConfig,
    ) -> Result<(), HalError> {
        use crate::hal::timer::Timer as _;
        self.fires_seen = 0;
        if cfg.periodic {
            self.start_periodic(cfg.period_ticks)
        } else {
            self.start_oneshot(cfg.period_ticks)
        }
    }

    /// 轮询更新标志并把观察到的更新事件累加到 `fires()`（由调用方决定何时轮询）。
    pub fn poll_update(&mut self) {
        if self.timer.update_pending() {
            self.timer.clear_update();
            self.fires_seen = self.fires_seen.wrapping_add(1);
        }
    }

    /// 显式关闭：停表 + 关时钟门控 + 释放占用。
    pub fn close(self) -> Result<(), HalError> {
        let key = pack([self.timer.instance().index() as u8, 0, 7, 0]);
        self.timer.deinit();
        crate::kernel::port::critical(|| release_timer(key));
        core::mem::forget(self);
        Ok(())
    }
}

impl Drop for HardwareTimer {
    fn drop(&mut self) {
        // 保守：`Drop` 不关时钟（可能是任务退役），只停计数与中断。
        self.timer.stop();
        self.timer.disable_update_irq();
        let _ = (&self.claim, &self.reclaim);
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
        self.timer
            .configure(ticks, true)
            .map_err(|_| HalError::Config)?;
        self.fires_seen = 0;
        self.timer.start();
        Ok(())
    }

    fn start_periodic(&mut self, ticks: u32) -> Result<(), Self::Error> {
        crate::hal::timer::validate_ticks(ticks)?;
        self.timer
            .configure(ticks, false)
            .map_err(|_| HalError::Config)?;
        self.fires_seen = 0;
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
        // 轮询语义：`&self` 不能清标志，这里只报已观察到的次数（见模块文档）。
        self.fires_seen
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

// ============================ Clock ============================

/// STM32H743 的运行期时钟剖面（`hal::clock::Clock` 实现）：全部字段由寄存器/静态读数换算。
#[derive(Debug, Clone, Copy, Default)]
pub struct Stm32h743Clock;

impl crate::hal::clock::Clock for Stm32h743Clock {
    fn profile(&self) -> crate::hal::clock::ClockProfile {
        let info = crate::platform::stm32h743::clock::info();
        let tc = crate::platform::stm32h743::clock::timer_clocks();
        crate::hal::clock::ClockProfile {
            sysclk_hz: info.sysclk_hz,
            hclk_hz: info.hclk_hz,
            pclk1_hz: info.pclk1_hz,
            pclk2_hz: info.pclk2_hz,
            apb1_timer_hz: tc.apb1_timer_hz,
            apb2_timer_hz: tc.apb2_timer_hz,
        }
    }
}
