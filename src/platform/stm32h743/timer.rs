//! STM32H743 定时器（TIM2..TIM5 通用 + TIM1/TIM8 高级）—— 1 µs 计数基准与 PWM 基础。
//!
//! **2026-12-26 P1/P2 增补**：新增高级定时器 TIM1/TIM8（基址/APB2 定时器时钟/BDTR.MOE）。
//! 高级定时器的死区、互补、Break、四组中断的 BRK/TRG_COM/CC 三条尚未使用（P4）。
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
const TIM1_BASE: u32 = 0x4001_0000;
const TIM8_BASE: u32 = 0x4001_0400;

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

    /// 0 基通道号（0..=3），用于 `SR.CCxIF` 等按通道索引的位。
    pub const fn index_in_instance(self) -> u32 {
        match self {
            Channel::Ch1 => 0,
            Channel::Ch2 => 1,
            Channel::Ch3 => 2,
            Channel::Ch4 => 3,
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
    /// TIM1（**高级定时器**：16 位、APB2 定时器时钟、BDTR/互补/死区/Break；更新 IRQ 25 =
    /// `TIM1_UP`，另有 BRK 24 / TRG_COM 26 / CC 27）。
    Tim1,
    /// TIM8（**高级定时器**：16 位、APB2 定时器时钟；更新 IRQ 44 = `TIM8_UP_TIM13`，
    /// 另有 BRK 43 / TRG_COM 45 / CC 46）。
    Tim8,
}

impl Instance {
    /// 寄存器基址。
    pub fn base(self) -> u32 {
        match self {
            Instance::Tim2 => TIM2_BASE,
            Instance::Tim3 => TIM3_BASE,
            Instance::Tim4 => TIM4_BASE,
            Instance::Tim5 => TIM5_BASE,
            // H743 CMSIS 头：TIM1_BASE = D2_APB2PERIPH_BASE + 0x0000、
            // TIM8_BASE = D2_APB2PERIPH_BASE + 0x0400（D2_APB2PERIPH_BASE = 0x4001_0000）。
            Instance::Tim1 => TIM1_BASE,
            Instance::Tim8 => TIM8_BASE,
        }
    }

    /// 序号 0..=3（HAL 注册表 `PeripheralKind::Timer` 用）。
    pub fn index(self) -> usize {
        match self {
            Instance::Tim2 => 0,
            Instance::Tim3 => 1,
            Instance::Tim4 => 2,
            Instance::Tim5 => 3,
            Instance::Tim1 => 4,
            Instance::Tim8 => 5,
        }
    }

    /// 是否**高级定时器**（TIM1/TIM8：带 `BDTR`、互补输出、APB2 定时器时钟）。
    pub fn is_advanced(self) -> bool {
        matches!(self, Instance::Tim1 | Instance::Tim8)
    }

    /// 该实例的计数时钟（Hz）：TIM2..TIM5 走 APB1、TIM1/TIM8 走 APB2（运行期读回）。
    ///
    /// **注意**：H743 的低功耗/高级定时器还可以选 `RCC_D2CCIP1R.TIMxSEL`（PLL2/3/CSI…），
    /// 本仓库未建模该选择器，因此这里只用 APB 定时器时钟（APB 预分频 ≠1 时 ×2）。
    pub fn timer_clock_hz(self) -> u32 {
        let c = clock::timer_clocks();
        if self.is_advanced() {
            c.apb2_timer_hz
        } else {
            c.apb1_timer_hz
        }
    }

    /// NVIC 中断号（H7 与 F4 相同：TIM2=28、TIM3=29、TIM4=30、TIM5=50）。
    pub fn irq(self) -> u16 {
        match self {
            Instance::Tim2 => 28,
            Instance::Tim3 => 29,
            Instance::Tim4 => 30,
            Instance::Tim5 => 50,
            Instance::Tim1 => 25,
            Instance::Tim8 => 44,
        }
    }

    /// 最大自动重装值（TIM2/TIM5 32 位；TIM3/TIM4 以及高级定时器 TIM1/TIM8 都是 16 位）。
    ///
    /// 与 F4 实现（`src/platform/stm32f4/timer.rs::max_period`）保持同一张位宽表。
    /// 注意：TIM3/TIM4 真实 ARR 只有 16 位 —— 若误报 32 位，在 200 MHz 定时器时钟下
    /// 请求 1 kHz 会算出 ARR=199999 并被硬件截断成 3391（实际输出 58.9 kHz），
    /// 所以 `configure_pwm` 的预分频搜索必须拿到正确的上限才能自动选 PSC。
    pub fn max_period(self) -> u32 {
        match self {
            Instance::Tim2 | Instance::Tim5 => u32::MAX,
            Instance::Tim3 | Instance::Tim4 => 0xFFFF,
            Instance::Tim1 | Instance::Tim8 => 0xFFFF,
        }
    }

    fn peripheral(self) -> rcc::Peripheral {
        match self {
            Instance::Tim2 => rcc::Peripheral::Tim2,
            Instance::Tim3 => rcc::Peripheral::Tim3,
            Instance::Tim4 => rcc::Peripheral::Tim4,
            Instance::Tim5 => rcc::Peripheral::Tim5,
            Instance::Tim1 => rcc::Peripheral::Tim1,
            Instance::Tim8 => rcc::Peripheral::Tim8,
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
    let clk = inst.timer_clock_hz();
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
    // 2026-12-27 实机修正：从模式/TRGO 残留会让计数器只按触发输入走（`CEN=1` 但 `CNT`
    // 永远 0、`UIF` 不置位）。`init` 是“拿到一个干净实例”的入口，这里把 SMCR 与 CR2.MMS
    // 一并清 0，避免上一任句柄（如 `SyncMaster`）留下的同步配置污染后续时基。
    wr(base + 0x08, 0); // SMCR：SMS=0（无从模式）、TS=0
    wr(base + 0x04, 0); // CR2：MMS=0（无 TRGO）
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

    /// **只读挂接**已初始化的实例（不写任何寄存器）：用于同实例的第二个及以后的通道。
    pub fn attach(inst: Instance) -> Timer {
        let base = inst.base();
        let psc = (rd(base + PSC) & 0xFFFF) as u64;
        let clk = inst.timer_clock_hz() as u64;
        let tick = if psc + 1 == 0 { 0 } else { (clk / (psc + 1)) as u32 };
        Timer {
            inst,
            base,
            tick_hz: tick,
            prescaler: psc as u32,
        }
    }

    /// 由当前 `PSC`/`ARR`（以及对齐方式）反算 PWM 频率（Hz）。0 = 无法判定。
    pub fn pwm_frequency_hz(&self) -> u32 {
        let psc = (rd(self.base + PSC) & 0xFFFF) as u64 + 1;
        let arr = (rd(self.base + ARR) & 0xFFFF_FFFF) as u64 + 1;
        let clk = self.inst.timer_clock_hz() as u64;
        let center = (rd(self.base + CR1) >> 5) & 0b11 != 0;
        let div = if center { 2 } else { 1 };
        let denom = psc.saturating_mul(arr).saturating_mul(div);
        if denom == 0 {
            return 0;
        }
        (clk / denom) as u32
    }

    /// 中心对齐（`CR1.CMS=01`）是否开启。
    pub fn is_center_aligned(&self) -> bool {
        (rd(self.base + CR1) >> 5) & 0b11 != 0
    }

    /// 实例。
    pub fn instance(&self) -> Instance {
        self.inst
    }

    /// 实际计数分辨率（Hz）。
    pub fn tick_hz(&self) -> u32 {
        self.tick_hz
    }

    /// 预分频寄存器值（`PSC`）。
    ///
    /// 注释更正：这里**读寄存器**而不是返回 `init` 时缓存的字段。早期实现返回缓存值，
    /// 在 `configure_pwm` 重算时基后读回仍是旧值（实测日志出现 `PSC=63` 而实际 `PSC=0`），
    /// 会让「由 PSC/ARR 反算频率」的证据失真。
    pub fn prescaler(&self) -> u32 {
        rd(self.base + PSC)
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
        let timer_clk = self.inst.timer_clock_hz();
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
        // 高级定时器**不在这里打开 MOE**（设计书 §5/P2.5：禁止无条件打开主输出）。
        // 需要输出时由调用方显式调用 `enable_main_output()`；否则 CCxE=1 也只在内部走线。
        // 产生更新事件装载 PSC/ARR/CCR 影子，然后启动计数。
        wr(base + EGR, EGR_UG);
        wr(base + SR, rd(base + SR) & !SR_UIF);
        wr(base + CR1, rd(base + CR1) | CR1_CEN);
        Ok(())
    }




    /// 计数方向（`CR1.DIR`，bit4：0=向上，1=向下）。
    ///
    /// 只写 `CR1.DIR`，不动 `CMS`/`CEN`。中心对齐（`CMS!=0`）时硬件自己管计数方向，
    /// 不应单独置 `DIR`。
    pub fn set_direction_down(&self, down: bool) -> bool {
        let base = self.base;
        let cr1 = rd(base + 0x00);
        let cms = (cr1 >> 5) & 0b11;
        if cms != 0 {
            return false;
        }
        let dir = 1u32 << 4;
        wr(base + 0x00, if down { cr1 | dir } else { cr1 & !dir });
        // 实测经验：写后立即读可能读到旧值，读回校验重试。
        for _ in 0..16 {
            if (rd(base + 0x00) & dir != 0) == down {
                return true;
            }
        }
        false
    }

    /// 当前计数方向是否向下（`CR1.DIR` 读回）。
    pub fn counting_down(&self) -> bool {
        rd(self.base + 0x00) & (1 << 4) != 0
    }

    /// 中心对齐 PWM（`CR1.CMS=01`，模式 1）：先按边沿对齐算出边沿周期，
    /// 再把 `ARR` 减半、`CMS` 置 01。中心对齐下 `f = clk / ((PSC+1) × 2 × ARR)`，
    /// 因此周期 tick 数（`2×ARR`）与边沿对齐时的 `ARR+1` 相当。
    pub fn configure_pwm_center(
        &self,
        channel: Channel,
        freq_hz: u32,
        duty_permille: u16,
    ) -> Result<(), TimerError> {
        self.configure_pwm(channel, freq_hz, duty_permille)?;
        let base = self.base;
        let edge_ticks = (rd(base + 0x2C) & 0xFFFF_FFFF) + 1;
        let center_arr = edge_ticks / 2;
        if center_arr < 2 {
            return Err(TimerError::Config);
        }
        let cr1 = rd(base + 0x00);
        wr(base + 0x00, (cr1 & !(0b11 << 5)) | (0b01 << 5));
        wr(base + 0x2C, center_arr - 1);
        self.set_duty_permille(channel, duty_permille);
        wr(base + 0x14, EGR_UG);
        wr(base + 0x10, rd(base + 0x10) & !SR_UIF);
        Ok(())
    }

    /// **只配置本通道**（不碰 PSC/ARR）：CCMR 字段 + `CCER.CCxE` + `CCRx`。
    pub fn configure_channel_only(&self, channel: Channel, duty_permille: u16) {
        let (ccmr, shift) = match channel {
            Channel::Ch1 => (CCMR1, 0u32),
            Channel::Ch2 => (CCMR1, 8),
            Channel::Ch3 => (CCMR2, 0),
            Channel::Ch4 => (CCMR2, 8),
        };
        let field_mask: u32 = 0xFF << shift;
        let ocxm: u32 = 0b110 << (shift + 4);
        let ocpe: u32 = 1 << (shift + 3);
        let v = rd(self.base + ccmr);
        wr(self.base + ccmr, (v & !field_mask) | ocxm | ocpe);
        let ccer = rd(self.base + CCER);
        wr(self.base + CCER, ccer | (1 << channel.ccer_bit()));
        self.set_duty_permille(channel, duty_permille);
    }

    /// 写占空比（千分比 0..=1000）；`> 1000` 按 1000 处理。只写 `CCRx`（预装载在下一个更新事件生效）。
    pub fn set_duty_permille(&self, channel: Channel, duty_permille: u16) {
        let base = self.base;
        let arr = rd(base + ARR);
        let duty = duty_permille.min(1000) as u32;
        let ccr = (arr.saturating_add(1)).saturating_mul(duty) / 1000;
        wr(base + channel.ccr_offset(), ccr);
    }


    // -----------------------------------------------------------------
    // 通道扩展（P2）：极性、使能掩码、安全停止
    // -----------------------------------------------------------------

    /// 设置通道极性：`active_high=true` → `CCER.CCxP=0`（高有效）；`false` → `CCxP=1`（低有效）。
    pub fn set_polarity(&self, channel: Channel, active_high: bool) {
        let base = self.base;
        let bit = channel.ccer_bit() + 1;
        let v = rd(base + CCER);
        if active_high {
            wr(base + CCER, v & !(1 << bit));
        } else {
            wr(base + CCER, v | (1 << bit));
        }
    }

    /// 当前是否高有效（`CCER.CCxP=0`）。
    pub fn polarity_active_high(&self, channel: Channel) -> bool {
        rd(self.base + CCER) & (1 << (channel.ccer_bit() + 1)) == 0
    }

    /// 已使能通道掩码（bit0..3 = CH1..CH4；读 `CCER.CCxE`）。
    pub fn enabled_mask(&self) -> u32 {
        let ccer = rd(self.base + CCER);
        let mut m = 0u32;
        for (i, bit) in [0u32, 4, 8, 12].into_iter().enumerate() {
            if ccer & (1 << bit) != 0 {
                m |= 1 << i;
            }
        }
        m
    }


    /// 显式打开/关闭高级定时器的**主输出**（`BDTR.MOE`，偏移 0x44）。
    ///
    /// 设计书 P2.5：**禁止无条件打开 MOE**。只有调用方明确要求"把波形送出去"时才开；
    /// 同时按需要设置 `OSSR/OSSI`（运行/空闲时输出到引脚）。非高级定时器调用返回 `false`。
    pub fn set_main_output(&self, enable: bool) -> bool {
        if !self.inst.is_advanced() {
            return false;
        }
        let base = self.inst.base();
        let bdtr = rd(base + 0x44);
        if enable {
            wr(base + 0x44, bdtr | (1 << 15) | (1 << 11) | (1 << 10));
        } else {
            wr(base + 0x44, bdtr & !(1 << 15));
        }
        // 实测（H743，2026-12-26 21:05）：写 BDTR 后立即读回可能仍读到旧值
        // （外设写缓冲尚未落地：试验里 `after=false` 而紧接的下一次读就是 `true`）。
        // 因此这里读回校验（有限重试），只有确认位真正改变才返回 true。
        for _ in 0..16 {
            if (rd(base + 0x44) & (1 << 15) != 0) == enable {
                return true;
            }
        }
        false
    }

    /// 当前 `BDTR.MOE` 是否置位（非高级定时器恒 `false`）。
    pub fn main_output_enabled(&self) -> bool {
        self.inst.is_advanced() && rd(self.inst.base() + 0x44) & (1 << 15) != 0
    }

    // -----------------------------------------------------------------
    // 高级定时器 P4：互补输出 / 死区 / Break（只写 BDTR 相关字段，MOE 仍由调用方决定）
    // -----------------------------------------------------------------

    /// 死区时间编码（`BDTR.DTG` 低 8 位）。**按参考手册的 4 段公式**编码：
    ///
    /// - `dt_ticks == 0` → `DTG=0`（无死区）；
    /// - `1..=127` → `DTG=dt`（死区 = dt × t_DTS）；
    /// - `128..=254`（偶）→ `DTG = 128 + (dt-128)/2`，死区 = (64+DTG低6位×2) × t_DTS；
    /// - `255` → 最大档（死区 = 32 × (DTG低5位=16) × t_DTS）。
    ///
    /// 返回 `None` = 超出可编码范围（**不近似**，不猜）。`t_DTS` 由 `CR1.CKD` 决定，
    /// 本函数只按 1×t_DTS 计算；调用方若改过 `CKD` 需自行换算。
    pub fn encode_dead_time(dt_ticks: u32) -> Option<u8> {
        if dt_ticks == 0 {
            return Some(0);
        }
        if dt_ticks <= 127 {
            return Some(dt_ticks as u8);
        }
        if (128..=254).contains(&dt_ticks) && dt_ticks % 2 == 0 {
            return Some((128 + (dt_ticks - 128) / 2) as u8);
        }
        if (256..=504).contains(&dt_ticks) && dt_ticks % 8 == 0 {
            return Some((192 + (dt_ticks / 8 - 32)) as u8);
        }
        if (512..=1008).contains(&dt_ticks) && dt_ticks % 16 == 0 {
            return Some((224 + (dt_ticks / 16 - 32)) as u8);
        }
        None
    }

    /// `BDTR` 原值读回（诊断：MOE/OSSR/OSSI/DTG/BKE/BKP）。
    pub fn bdtr(&self) -> u32 {
        rd(self.base + 0x44)
    }

    /// 写死区时间（`BDTR.DTG`）。`dtg` 已是编码后的 8 位值；越界返回 `false`。
    /// 只写 `BDTR`，**不动** `MOE`。
    pub fn set_dead_time_encoded(&self, dtg: u8) -> bool {
        if !self.inst.is_advanced() {
            return false;
        }
        let base = self.inst.base();
        let bdtr = rd(base + 0x44);
        wr(base + 0x44, (bdtr & !0xFF) | dtg as u32);
        true
    }

    /// 按 `t_DTS` tick 数设死区（自动编码）。返回 `false` = 非高级定时器或不可编码。
    pub fn set_dead_time_ticks(&self, dt_ticks: u32) -> bool {
        match Self::encode_dead_time(dt_ticks) {
            Some(dtg) => self.set_dead_time_encoded(dtg),
            None => false,
        }
    }

    /// 读回死区编码（`BDTR.DTG`；非高级定时器返回 `None`）。
    pub fn dead_time_encoded(&self) -> Option<u8> {
        if !self.inst.is_advanced() {
            return None;
        }
        Some((rd(self.inst.base() + 0x44) & 0xFF) as u8)
    }

    /// 把 `channel` 配成**互补 PWM**（`CHx` + `CHxN`）：`CCMR` 走 PWM 模式 1 + 预装载，
    /// `CCER.CCxE=1`、`CCxNE=1`，极性 `ccxp`/`ccxnp` 可分别给。
    ///
    /// 只配置通道与输出使能；**不动 MOE**（设计书 §P2.5）。非高级定时器返回 `false`。
    pub fn configure_complementary(
        &self,
        channel: Channel,
        duty_permille: u16,
        ccxp_active_low: bool,
        ccxnp_active_low: bool,
    ) -> bool {
        if !self.inst.is_advanced() {
            return false;
        }
        let base = self.base;
        let (ccmr, shift) = match channel {
            Channel::Ch1 => (CCMR1, 0u32),
            Channel::Ch2 => (CCMR1, 8),
            Channel::Ch3 => (CCMR2, 0),
            Channel::Ch4 => (CCMR2, 8),
        };
        let field_mask: u32 = 0xFF << shift;
        let v = rd(base + ccmr);
        wr(
            base + ccmr,
            (v & !field_mask) | (0b110 << (shift + 4)) | (1 << (shift + 3)),
        );
        let e = 1u32 << channel.ccer_bit();
        let ne = e << 2;
        let p = e << 1;
        let np = ne << 1;
        let mut ccer = rd(base + CCER);
        ccer |= e | ne;
        ccer = if ccxp_active_low { ccer | p } else { ccer & !p };
        ccer = if ccxnp_active_low { ccer | np } else { ccer & !np };
        wr(base + CCER, ccer);
        self.set_duty_permille(channel, duty_permille);
        true
    }


    /// `CCER.CCxNE` 是否置位（互补输出使能读回；非高级定时器恒 `false`）。
    pub fn complementary_output_enabled(&self, channel: Channel) -> bool {
        if !self.inst.is_advanced() {
            return false;
        }
        let ne = (1u32 << channel.ccer_bit()) << 2;
        rd(self.base + CCER) & ne != 0
    }

    /// 只开/关互补输出使能位 `CCER.CCxNE`（主输出 `CCxE` 不变）；非高级定时器返回 `false`。
    pub fn set_complementary_output(&self, channel: Channel, enable: bool) -> bool {
        if !self.inst.is_advanced() {
            return false;
        }
        let base = self.base;
        let ne = (1u32 << channel.ccer_bit()) << 2;
        let ccer = rd(base + CCER);
        wr(base + CCER, if enable { ccer | ne } else { ccer & !ne });
        true
    }

    /// 配置 Break 输入（`BDTR.BKE`/`BKP`/`BKF`）与自动恢复输出（`BDTR.AOE`）。
    ///
    /// `filter` 是 `BKF` 3 位（0..=7）；`polarity_low` = `BKP=1`（低电平有效）。
    /// 只写 `BDTR`，**不动 MOE**：使能 Break 后仍需调用方显式 `set_main_output(true)`。
    pub fn configure_break(&self, enable: bool, polarity_low: bool, filter: u32) -> bool {
        if !self.inst.is_advanced() {
            return false;
        }
        let base = self.inst.base();
        let mut bdtr = rd(base + 0x44);
        bdtr = (bdtr & !((0b111 << 4) | (1 << 12) | (1 << 13))) | ((filter & 0b111) << 4);
        if enable {
            bdtr |= 1 << 12;
        }
        if polarity_low {
            bdtr |= 1 << 13;
        }
        wr(base + 0x44, bdtr);
        true
    }

    /// Break 事件标志 `SR.BIF`（bit7）。
    pub fn break_pending(&self) -> bool {
        self.inst.is_advanced() && rd(self.inst.base() + SR) & (1 << 7) != 0
    }

    /// 清 Break 事件标志 `SR.BIF`。
    pub fn clear_break(&self) {
        if self.inst.is_advanced() {
            let base = self.inst.base();
            wr(base + SR, rd(base + SR) & !(1 << 7));
        }
    }

    /// 当 `SR.BIF` 置位（Break 触发）后，硬件已自动清 `MOE`，此处读回以确认。
    pub fn main_output_off_by_break(&self) -> bool {
        self.break_pending() && !self.main_output_enabled()
    }

    // -----------------------------------------------------------------
    // P4: Timer DMA (update / compare)
    // -----------------------------------------------------------------

    /// Enable/disable update DMA request (`DIER.UDE`, bit8).
    pub fn set_dma_update(&self, enable: bool) -> bool {
        let base = self.base;
        let bit = 1u32 << 8;
        let dier = rd(base + DIER);
        wr(base + DIER, if enable { dier | bit } else { dier & !bit });
        // Write-then-read on H7 peripheral registers can return the old value once
        // (measured 2026-12-26 on BDTR); wait for the bit to actually change.
        for _ in 0..16 {
            if (rd(base + DIER) & bit != 0) == enable {
                return true;
            }
        }
        false
    }

    /// Enable/disable one channel's compare DMA request (`DIER.CCxDE`, bits 9..12).
    pub fn set_dma_compare(&self, channel: Channel, enable: bool) -> bool {
        let base = self.base;
        // DIER: UDE=bit8, CC1DE=bit9 .. CC4DE=bit12.
        let bit = 1u32 << (9 + channel.index_in_instance());
        let dier = rd(base + DIER);
        wr(base + DIER, if enable { dier | bit } else { dier & !bit });
        // Write-then-read on H7 peripheral registers can return the old value once
        // (measured 2026-12-26 on BDTR); wait for the bit to actually change.
        for _ in 0..16 {
            if (rd(base + DIER) & bit != 0) == enable {
                return true;
            }
        }
        false
    }

    /// Configure DMA burst mode (`DCR` 0x48: DBL bits 12:8, DBA bits 4:0) and
    /// `DMAR` (0x4C) base address. Only writes; caller owns the DMA stream.
    pub fn configure_dma_burst(&self, dcr: u32, dmar: u32) {
        wr(self.base + 0x48, dcr);
        wr(self.base + 0x4C, dmar);
    }

    /// Read back `DCR`.
    pub fn dcr(&self) -> u32 {
        rd(self.base + 0x48)
    }

    /// Read back `DMAR`.
    pub fn dmar(&self) -> u32 {
        rd(self.base + 0x4C)
    }

    /// 安全停止：先清所有通道 `CCxE`，再停表（`CEN=0`），最后 `EGR.UG` 更新影子寄存器；
    /// 高级定时器同时清 `BDTR.MOE`。
    pub fn safe_stop(&self) {
        let base = self.base;
        let ccer = rd(base + CCER);
        wr(base + CCER, ccer & !0x1111);
        let cr1 = rd(base + CR1);
        wr(base + CR1, cr1 & !CR1_CEN);
        wr(base + EGR, EGR_UG);
        wr(base + SR, rd(base + SR) & !SR_UIF);
        if self.inst.is_advanced() {
            let bdtr = rd(base + 0x44);
            wr(base + 0x44, bdtr & !(1 << 15));
        }
    }


    // -----------------------------------------------------------------
    // 输入捕获（P3 第一段，平台层最小集合：寄存器行为，无 HAL trait 接线）
    // -----------------------------------------------------------------

    /// 把 `channel` 配成**输入捕获**：`CCMR.CCxS=01`（TIx 输入）、`CCxE=1`，
    /// `rising=true` 上升沿捕获（`CCxP=0`）/`false` 下降沿（`CCxP=1`）。
    ///
    /// 通道输入滤波（`ICxF`）保持复位值 0（无滤波）；预分频 `ICxPSC` 保持 0（每边沿）。
    pub fn configure_input_capture(&self, channel: Channel, rising: bool) {
        let base = self.base;
        let (ccmr, shift) = match channel {
            Channel::Ch1 => (0x18u32, 0u32),
            Channel::Ch2 => (0x18, 8),
            Channel::Ch3 => (0x1C, 0),
            Channel::Ch4 => (0x1C, 8),
        };
        let field_mask: u32 = 0xFF << shift;
        let v = rd(self.base + ccmr);
        // CCxS=01（输入，TIx），其余位（ICxPSC/ICxF）清 0。
        wr(self.base + ccmr, (v & !field_mask) | (0b01 << shift));
        let ccer = rd(self.base + CCER);
        let bit = channel.ccer_bit();
        let ccer = if rising { ccer & !(1 << (bit + 1)) } else { ccer | (1 << (bit + 1)) };
        wr(self.base + CCER, ccer | (1 << bit));
    }

    /// 读回该通道最近一次捕获值（`CCRx`）。
    pub fn capture_raw(&self, channel: Channel) -> u32 {
        rd(self.base + channel.ccr_offset())
    }

    /// 该通道捕获事件标志（`SR.CCxIF`：bit1..bit4 = CH1..CH4）是否挂起。
    pub fn capture_pending(&self, channel: Channel) -> bool {
        let bit = match channel {
            Channel::Ch1 => 1u32,
            Channel::Ch2 => 2,
            Channel::Ch3 => 3,
            Channel::Ch4 => 4,
        };
        rd(self.base + SR) & (1 << bit) != 0
    }

    /// 清该通道捕获标志（`SR` 写 0 清除对应位）。
    pub fn clear_capture(&self, channel: Channel) {
        let bit = match channel {
            Channel::Ch1 => 1u32,
            Channel::Ch2 => 2,
            Channel::Ch3 => 3,
            Channel::Ch4 => 4,
        };
        let v = rd(self.base + SR);
        wr(self.base + SR, v & !(1 << bit));
    }


    // -----------------------------------------------------------------
    // 输出比较 / PWM 输入 / 编码器（P3，平台层最小集合）
    // -----------------------------------------------------------------

    /// 把 `channel` 配成**输出比较**：`CCMR.CCxS=00`（输出）、`OCxPE=1`、
    /// `active_on_match=true` → `OCxM=001`（匹配时置有效电平）/ `false` → `OCxM=011`（翻转）。
    pub fn configure_output_compare(&self, channel: Channel, active_on_match: bool) {
        let (ccmr, shift) = { match channel { Channel::Ch1 => (CCMR1, 0u32), Channel::Ch2 => (CCMR1, 8), Channel::Ch3 => (CCMR2, 0), Channel::Ch4 => (CCMR2, 8) } };
        let field_mask: u32 = 0xFF << shift;
        let ocxm: u32 = if active_on_match { 0b001 << (shift + 4) } else { 0b011 << (shift + 4) };
        let ocpe: u32 = 1 << (shift + 3);
        let v = rd(self.base + ccmr);
        wr(self.base + ccmr, (v & !field_mask) | ocxm | ocpe);
        let ccer = rd(self.base + CCER);
        wr(self.base + CCER, ccer | (1 << channel.ccer_bit()));
    }

    /// 该通道比较匹配标志（`SR.CCxIF`）是否挂起。
    pub fn compare_pending(&self, channel: Channel) -> bool {
        let bit = 1u32 + channel.index_in_instance();
        rd(self.base + SR) & (1 << bit) != 0
    }

    /// 清该通道比较/捕获标志。
    pub fn clear_compare(&self, channel: Channel) {
        let bit = 1u32 + channel.index_in_instance();
        let v = rd(self.base + SR);
        wr(self.base + SR, v & !(1 << bit));
    }

    /// 配成 **PWM 输入测量**（TI1 上升沿复位计数、TI1 下降沿存脉宽）：
    /// `CC1S=01`（TI1→IC1）、`CC2S=10`（TI1→IC2）、`CC1P=0`（上升）、`CC2P=1`（下降）、
    /// `SMCR.TS=101`（TI1FP1 触发）、`SMCR.SMS=100`（复位模式）。
    ///
    /// 之后：周期 = `CCR1 + 1` 个计数、高电平 = `CCR2 + 1` 个计数。
    pub fn configure_pwm_input(&self) {
        let base = self.base;
        // 通道 1/2 都在 CCMR1：低字节 CC1S、次低字节 CC2S。
        let v = rd(base + CCMR1);
        let v = (v & !0xFFFF) | 0b01 | (0b10 << 8);
        wr(base + CCMR1, v);
        // CC1E/CC2E 使能，CC1P=0（上升），CC2P=1（下降）。
        let ccer = rd(base + CCER);
        wr(base + CCER, (ccer | 0b01 | (1 << 4) | (1 << 5)) & !(1 << 1));
        // SMCR：TS=101、SMS=100。偏移 0x08。
        let smcr = rd(base + 0x08);
        wr(base + 0x08, (smcr & !((0b111 << 4) | 0b111)) | (0b101 << 4) | 0b100);
    }

    /// PWM 输入的周期捕获值（`CCR1`，0 基计数）。
    pub fn pwm_input_period_raw(&self) -> u32 {
        rd(self.base + Channel::Ch1.ccr_offset())
    }

    /// PWM 输入的高电平捕获值（`CCR2`）。
    pub fn pwm_input_pulse_raw(&self) -> u32 {
        rd(self.base + Channel::Ch2.ccr_offset())
    }

    /// 配成**正交编码器**接口（`SMCR.SMS=001` 编码器模式 1：只按 TI1/TI2 计数），
    /// `CC1S=01`/`CC2S=01`（两路都作输入）、`CC1E/CC2E=1`。位置直接读 `CNT`。
    pub fn configure_encoder(&self, invert: bool) {
        let base = self.base;
        let v = rd(base + CCMR1);
        let v = (v & !0xFFFF) | 0b01 | (0b01 << 8);
        wr(base + CCMR1, v);
        let ccer = rd(base + CCER);
        let pol = if invert { (1 << 1) | (1 << 5) } else { 0 };
        wr(base + CCER, (ccer | 0b01 | (1 << 4) | pol) & !((1 << 1) ^ pol));
        let smcr = rd(base + 0x08);
        wr(base + 0x08, (smcr & !((0b111 << 4) | 0b111)) | 0b001);
    }

    /// 编码器位置（`CNT`）。
    pub fn encoder_position(&self) -> u32 {
        rd(self.base + CNT)
    }


    /// 单脉冲（One Pulse）：停表 → 写 ARR(`ticks-1`) → 清 CNT → 置 `OPM=1` → `UG` → 启动。
    ///
    /// 计数到 `ticks` 后硬件自动清 `CEN` 并产生一次更新事件（`SR.UIF=1`）。
    /// `ticks == 0` 或超过实例上限 → `Err(TimerError::Config)`。
    pub fn arm_one_pulse(&self, ticks: u32) -> Result<(), TimerError> {
        if ticks == 0 || ticks - 1 > self.inst.max_period() {
            return Err(TimerError::Config);
        }
        let base = self.inst.base();
        let cr1 = rd(base + CR1);
        wr(base + CR1, cr1 & !CR1_CEN);
        wr(base + ARR, ticks - 1);
        wr(base + CNT, 0);
        wr(base + CR1, (cr1 & !(CR1_CEN | CR1_URS)) | CR1_OPM);
        wr(base + EGR, EGR_UG);
        wr(base + SR, rd(base + SR) & !SR_UIF);
        wr(base + CR1, rd(base + CR1) | CR1_CEN);
        Ok(())
    }

    /// 单脉冲是否完成：计数器已停（`CEN=0`）且更新事件标志置位（`UIF=1`）。
    pub fn one_pulse_finished(&self) -> bool {
        let base = self.inst.base();
        rd(base + CR1) & CR1_CEN == 0 && rd(base + SR) & SR_UIF != 0
    }

    /// `CR2` 读回（诊断）。
    pub fn cr2(&self) -> u32 {
        rd(self.base + 0x04)
    }

    /// `SMCR` 读回（诊断）。
    pub fn smcr(&self) -> u32 {
        rd(self.base + 0x08)
    }

    /// 主模式触发输出选择（`CR2.MMS`，位 6:4）：0=Reset、1=Enable、2=Update、
    /// 3=ComparePulse、4=OC1REF、5=OC2REF、6=OC3REF、7=OC4REF。只写 `CR2`。
    pub fn set_master_trgo(&self, mms: u32) {
        let cr2 = rd(self.base + 0x04);
        wr(self.base + 0x04, (cr2 & !(0b111 << 4)) | ((mms & 0b111) << 4));
    }

    /// 从模式同步（`SMCR` 偏移 0x08：`TS` 位 6:4、`SMS` 位 2:0）。只写 `SMCR`。
    pub fn set_slave_sync(&self, ts: u32, sms: u32) {
        let smcr = rd(self.base + 0x08);
        wr(
            self.base + 0x08,
            (smcr & !((0b111 << 4) | 0b111)) | ((ts & 0b111) << 4) | (sms & 0b111),
        );
    }

    /// 触发标志 `SR.TIF`（bit6）。
    pub fn trigger_pending(&self) -> bool {
        rd(self.base + SR) & (1 << 6) != 0
    }

    /// 清触发标志 `SR.TIF`（写 0 清零）。
    pub fn clear_trigger(&self) {
        wr(self.base + SR, rd(self.base + SR) & !(1 << 6));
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
