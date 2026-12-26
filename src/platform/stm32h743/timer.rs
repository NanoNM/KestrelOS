//! STM32H743 基本/通用定时器（TIM2..TIM5，32 位）—— 1 µs 计数基准。
//!
//! 2026-12-26 新增（H7 全层级完善阶段）。**未实机验证**。
//!
//! # 硬件事实（RM0433 §54；偏移/位域与 F4 的 TIM 相同）
//!
//! | 实例 | 基址 | 总线 | RCC 使能 | NVIC IRQ |
//! | --- | --- | --- | --- | --- |
//! | TIM2 | 0x4000_0000 | APB1 | APB1LENR bit0 | 28 |
//! | TIM3 | 0x4000_0400 | APB1 | APB1LENR bit1 | 29 |
//! | TIM4 | 0x4000_0800 | APB1 | APB1LENR bit2 | 30 |
//! | TIM5 | 0x4000_0C00 | APB1 | APB1LENR bit3 | 50 |
//!
//! 寄存器：CR1 +0x00、DIER +0x0C、SR +0x10、EGR +0x14、CNT +0x24、PSC +0x28、ARR +0x2C。
//!
//! 计数时钟取 `clock::timer_clocks().apb1_timer_hz`（APB1 预分频 ≠ 1 时 = 2×PCLK1）；
//! `PSC = 定时器时钟 / 1 MHz - 1`，因此 `tick_hz()` 是**运行期换算**出来的，不是常量。
//!
//! # 范围（如实）
//!
//! 只做**时基**：单次/周期计数、更新标志的读/清、预分频与自动重装。
//! **没有** PWM/输出比较/输入捕获/编码器（`CCMR/CCER/CCR` 不碰），**没有** NVIC/ISR
//! 接线（更新中断由 HAL 层以**轮询**方式计数，见 `hal::stm32h743::timer`）。

use core::ptr::{read_volatile, write_volatile};

use super::{clock, rcc};

// ---- 实例 ------------------------------------------------------------------

const TIM2_BASE: u32 = 0x4000_0000;
const TIM3_BASE: u32 = 0x4000_0400;
const TIM4_BASE: u32 = 0x4000_0800;
const TIM5_BASE: u32 = 0x4000_0C00;

/// 目标计数分辨率：1 µs / tick。
pub const TICK_HZ: u32 = 1_000_000;

/// 输出比较 / PWM 通道（TIM2..TIM5 各有 4 个）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Channel {
    Ch1,
    Ch2,
    Ch3,
    Ch4,
}

impl Channel {
    /// `CCRx` 偏移（CCR1 +0x34、CCR2 +0x38、CCR3 +0x3C、CCR4 +0x40）。
    pub const fn ccr_offset(self) -> u32 {
        match self {
            Channel::Ch1 => 0x34,
            Channel::Ch2 => 0x38,
            Channel::Ch3 => 0x3C,
            Channel::Ch4 => 0x40,
        }
    }

    /// `CCER` 里的 `CCxE` 位号（0/4/8/12）。
    pub const fn ccer_bit(self) -> u32 {
        match self {
            Channel::Ch1 => 0,
            Channel::Ch2 => 4,
            Channel::Ch3 => 8,
            Channel::Ch4 => 12,
        }
    }
}

/// 定时器实例（TIM2..TIM5）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Instance {
    Tim2,
    Tim3,
    Tim4,
    Tim5,
}

impl Instance {
    /// 寄存器基址。
    pub fn base(self) -> u32 {
        match self {
            Instance::Tim2 => TIM2_BASE,
            Instance::Tim3 => TIM3_BASE,
            Instance::Tim4 => TIM4_BASE,
            Instance::Tim5 => TIM5_BASE,
        }
    }

    /// 序号 0..=3（HAL 注册表 `PeripheralKind::Timer` 用）。
    pub fn index(self) -> usize {
        match self {
            Instance::Tim2 => 0,
            Instance::Tim3 => 1,
            Instance::Tim4 => 2,
            Instance::Tim5 => 3,
        }
    }

    /// NVIC 中断号（H7 与 F4 相同：TIM2=28、TIM3=29、TIM4=30、TIM5=50）。
    pub fn irq(self) -> u16 {
        match self {
            Instance::Tim2 => 28,
            Instance::Tim3 => 29,
            Instance::Tim4 => 30,
            Instance::Tim5 => 50,
        }
    }

    /// 最大周期 tick（32 位计数器 → `ARR` 全 1）。
    pub fn max_period(self) -> u32 {
        u32::MAX
    }

    fn peripheral(self) -> rcc::Peripheral {
        match self {
            Instance::Tim2 => rcc::Peripheral::Tim2,
            Instance::Tim3 => rcc::Peripheral::Tim3,
            Instance::Tim4 => rcc::Peripheral::Tim4,
            Instance::Tim5 => rcc::Peripheral::Tim5,
        }
    }
}

// ---- 寄存器偏移与位域 --------------------------------------------------------

const CR1: u32 = 0x00;
const DIER: u32 = 0x0C;
const CCMR1: u32 = 0x18;
const CCMR2: u32 = 0x1C;
const CCER: u32 = 0x20;
const PSC: u32 = 0x28;
const ARR: u32 = 0x2C;
const SR: u32 = 0x10;
const EGR: u32 = 0x14;
const CNT: u32 = 0x24;

/// `CR1.CEN`（bit0）：计数器使能。
const CR1_CEN: u32 = 1 << 0;
/// `CR1.URS`（bit2）：只有计数器溢出/下溢才产生更新事件（`UG` 不置 `UIF`）。
const CR1_URS: u32 = 1 << 2;
/// `CR1.OPM`（bit3）：单次模式（下一个更新事件后清 `CEN`）。
const CR1_OPM: u32 = 1 << 3;
/// `CR1.ARPE`（bit7）：自动重装预装载。
const CR1_ARPE: u32 = 1 << 7;
/// `DIER.UIE`（bit0）。
const DIER_UIE: u32 = 1 << 0;
/// `SR.UIF`（bit0）。
const SR_UIF: u32 = 1 << 0;
/// `EGR.UG`（bit0）：软件产生更新事件（载入 `PSC`/`ARR`）。
const EGR_UG: u32 = 1 << 0;

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: 定时器寄存器固定地址；调用方保证外设时钟已使能。
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

/// 定时器平台错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimerError {
    /// `period_ticks == 0` / 超过实例上限 / `PSC` 超过 16 位 / 时钟不可达。
    Config,
}

/// 已初始化的定时器时基（`!Copy`）。
#[derive(Debug)]
pub struct Timer {
    inst: Instance,
    base: u32,
    tick_hz: u32,
    prescaler: u32,
}

/// 初始化定时器并配上 1 µs 计数基准（`PSC = APB1 定时器时钟 / 1 MHz - 1`）。
pub fn init(inst: Instance) -> Result<Timer, TimerError> {
    let clk = clock::timer_clocks().apb1_timer_hz;
    if clk < TICK_HZ {
        return Err(TimerError::Config);
    }
    let psc = clk / TICK_HZ - 1;
    if psc > 0xFFFF {
        return Err(TimerError::Config);
    }
    inst.peripheral().enable();
    let base = inst.base();
    wr(base + CR1, 0); // 停止计数
    wr(base + DIER, 0); // 关中断
    wr(base + PSC, psc);
    wr(base + ARR, 0xFFFF);
    wr(base + CNT, 0);
    // URS=1 → 下面的 UG 不会置 UIF；随后清一次 UIF 兜底。
    wr(base + CR1, CR1_URS);
    wr(base + EGR, EGR_UG);
    wr(base + SR, 0);
    Ok(Timer {
        inst,
        base,
        tick_hz: clk / (psc + 1),
        prescaler: psc,
    })
}

impl Timer {
    /// 实例。
    pub fn instance(&self) -> Instance {
        self.inst
    }

    /// 实际计数分辨率（Hz）。
    pub fn tick_hz(&self) -> u32 {
        self.tick_hz
    }

    /// 预分频寄存器值（`PSC`）。
    pub fn prescaler(&self) -> u32 {
        self.prescaler
    }

    /// 当前周期 tick（`ARR + 1`）。
    pub fn period_ticks(&self) -> u32 {
        rd(self.base + ARR).wrapping_add(1)
    }

    /// 当前计数值。
    pub fn counter(&self) -> u32 {
        rd(self.base + CNT)
    }

    /// `CR1` 读回（诊断）。
    pub fn cr1(&self) -> u32 {
        rd(self.base + CR1)
    }

    /// `DIER` 读回（诊断）。
    pub fn dier(&self) -> u32 {
        rd(self.base + DIER)
    }

    /// `SR` 读回（诊断）。
    pub fn sr(&self) -> u32 {
        rd(self.base + SR)
    }

    /// 配置周期（`period_ticks` 个 tick）与单次/周期模式（不启动计数）。
    pub fn configure(&self, period_ticks: u32, one_pulse: bool) -> Result<(), TimerError> {
        if period_ticks == 0 || period_ticks > self.inst.max_period() {
            return Err(TimerError::Config);
        }
        let cr1 = rd(self.base + CR1);
        wr(self.base + CR1, cr1 & !CR1_CEN);
        wr(self.base + ARR, period_ticks - 1);
        wr(self.base + CNT, 0);
        let mut next = CR1_URS;
        if one_pulse {
            next |= CR1_OPM;
        }
        wr(self.base + CR1, next);
        wr(self.base + EGR, EGR_UG);
        wr(self.base + SR, 0);
        Ok(())
    }

    /// 启动计数（保持已配置的模式）。
    pub fn start(&self) {
        let cr1 = rd(self.base + CR1);
        wr(self.base + CR1, cr1 | CR1_CEN);
    }

    /// 停止计数（保持配置）。
    pub fn stop(&self) {
        let cr1 = rd(self.base + CR1);
        wr(self.base + CR1, cr1 & !CR1_CEN);
    }

    /// 是否正在计数（`CR1.CEN`）。
    pub fn is_running(&self) -> bool {
        rd(self.base + CR1) & CR1_CEN != 0
    }

    /// 使能更新中断（只置 `DIER.UIE`，NVIC/ISR 由 HAL 层负责；H7 当前**未**接线）。
    pub fn enable_update_irq(&self) {
        let v = rd(self.base + DIER);
        wr(self.base + DIER, v | DIER_UIE);
    }

    /// 关更新中断。
    pub fn disable_update_irq(&self) {
        let v = rd(self.base + DIER);
        wr(self.base + DIER, v & !DIER_UIE);
    }

    /// 更新标志是否挂起（`SR.UIF`）。
    pub fn update_pending(&self) -> bool {
        rd(self.base + SR) & SR_UIF != 0
    }

    /// 清更新标志。
    pub fn clear_update(&self) {
        let v = rd(self.base + SR);
        wr(self.base + SR, v & !SR_UIF);
    }

    /// 计数器清零。
    pub fn reset_counter(&self) {
        wr(self.base + CNT, 0);
    }

    // -----------------------------------------------------------------
    // PWM（输出比较通道 1..4，PWM 模式 1）—— 2026-12-26 新增（1.0 P2）
    // -----------------------------------------------------------------

    /// 配置 `channel` 为 **PWM 模式 1**（`OCxM=110` + `OCxPE=1` 预装载）并设定频率与占空比。
    ///
    /// 频率 `f = timer_clk / ((PSC+1) × (ARR+1))`（H7 的 TIM2..TIM5 寄存器布局与 F4 相同，
    /// 计数时钟取 `clock::timer_clocks().apb1_timer_hz` 的运行期读数）。
    /// 占空比 `duty_permille` 为千分比 0..=1000，`CCR = (ARR+1) × duty / 1000`。
    /// 配置前停表、配置后启动；只碰本通道的 `CCMR` 字段与 `CCER.CCxE`。
    pub fn configure_pwm(
        &self,
        channel: Channel,
        freq_hz: u32,
        duty_permille: u16,
    ) -> Result<(), TimerError> {
        if freq_hz == 0 || duty_permille > 1000 {
            return Err(TimerError::Config);
        }
        let timer_clk = clock::timer_clocks().apb1_timer_hz;
        if timer_clk == 0 {
            return Err(TimerError::Config);
        }
        let mut psc: u32 = 0;
        let arr: u32 = loop {
            let ticks = (timer_clk + freq_hz / 2) / (freq_hz * (psc + 1));
            if ticks >= 2 && ticks - 1 <= self.inst.max_period() {
                break ticks - 1;
            }
            if psc >= 0xFFFF {
                return Err(TimerError::Config);
            }
            psc += 1;
        };
        let base = self.base;
        let cr1 = rd(base + CR1);
        wr(base + CR1, cr1 & !CR1_CEN);
        wr(base + PSC, psc);
        wr(base + CR1, (cr1 & !CR1_CEN) | CR1_ARPE);
        wr(base + ARR, arr);
        // CCMR 字段：CH1/CH2 在 CCMR1（+0x18），CH3/CH4 在 CCMR2（+0x1C）；每通道 8 位：
        // CCxS=00（输出）、bit3 OCxPE、bit6:4 OCxM=110（PWM 模式 1）。
        let (ccmr, shift) = match channel {
            Channel::Ch1 => (CCMR1, 0u32),
            Channel::Ch2 => (CCMR1, 8),
            Channel::Ch3 => (CCMR2, 0),
            Channel::Ch4 => (CCMR2, 8),
        };
        let field_mask: u32 = 0xFF << shift;
        let ocxm: u32 = 0b110 << (shift + 4);
        let ocpe: u32 = 1 << (shift + 3);
        let v = rd(base + ccmr);
        wr(base + ccmr, (v & !field_mask) | ocxm | ocpe);
        let ccer_bit = channel.ccer_bit();
        let ccer = rd(base + CCER);
        wr(base + CCER, ccer | (1 << ccer_bit));
        self.set_duty_permille(channel, duty_permille);
        // 产生更新事件装载 PSC/ARR/CCR 影子，然后启动计数。
        wr(base + EGR, EGR_UG);
        wr(base + SR, rd(base + SR) & !SR_UIF);
        wr(base + CR1, rd(base + CR1) | CR1_CEN);
        Ok(())
    }

    /// 写占空比（千分比 0..=1000）；`> 1000` 按 1000 处理。只写 `CCRx`（预装载在下一个更新事件生效）。
    pub fn set_duty_permille(&self, channel: Channel, duty_permille: u16) {
        let base = self.base;
        let arr = rd(base + ARR);
        let duty = duty_permille.min(1000) as u32;
        let ccr = (arr.saturating_add(1)).saturating_mul(duty) / 1000;
        wr(base + channel.ccr_offset(), ccr);
    }

    /// 直接写 `CCRx` 原始值。
    pub fn set_duty_raw(&self, channel: Channel, ccr: u32) {
        wr(self.base + channel.ccr_offset(), ccr);
    }

    /// 读回 `CCRx`（诊断）。
    pub fn duty_raw(&self, channel: Channel) -> u32 {
        rd(self.base + channel.ccr_offset())
    }

    /// 通道输出是否使能（读 `CCER.CCxE`）。
    pub fn channel_enabled(&self, channel: Channel) -> bool {
        rd(self.base + CCER) & (1 << channel.ccer_bit()) != 0
    }

    /// 关闭某通道输出（清 `CCER.CCxE`）。
    pub fn disable_channel(&self, channel: Channel) {
        let v = rd(self.base + CCER);
        wr(self.base + CCER, v & !(1 << channel.ccer_bit()));
    }

    /// 关闭：停表、关中断、清配置、关时钟门控。
    pub fn deinit(&self) {
        wr(self.base + CR1, 0);
        wr(self.base + DIER, 0);
        wr(self.base + SR, 0);
        self.inst.peripheral().disable();
    }
}

/// 清某个实例的更新标志（不依赖句柄）。
pub fn clear_update_flag(inst: Instance) {
    let base = inst.base();
    let v = rd(base + SR);
    wr(base + SR, v & !SR_UIF);
}

/// 该实例的时钟门控是否已打开（诊断）。
pub fn clock_enabled(inst: Instance) -> bool {
    inst.peripheral().is_enabled()
}
