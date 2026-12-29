//! M2-06：STM32F4 通用定时器时基驱动（TIM2..TIM5）—— 单次/周期、1 µs 计数分辨率、更新中断。
//!
//! # 寄存器事实（RM0090 §17.4）
//!
//! - TIM2 `0x4000_0000`、TIM3 `0x4000_0400`、TIM4 `0x4000_0800`、TIM5 `0x4000_0C00`（APB1）；
//!   `RCC_APB1ENR` bit0..3；NVIC IRQ：TIM2=28、TIM3=29、TIM4=30、TIM5=50。
//! - 偏移：`CR1 +0x00`、`CR2 +0x04`、`SMCR +0x08`、`DIER +0x0C`、`SR +0x10`、`EGR +0x14`、
//!   `CCMR1 +0x18`、`CCMR2 +0x1C`、`CCER +0x20`、`CNT +0x24`、`PSC +0x28`、`ARR +0x2C`。
//! - `CR1`：CEN bit0、UDIS bit1、URS bit2、OPM（单脉冲）bit3、DIR bit4、CMS bit5..6、ARPE bit7。
//! - `DIER`：UIE bit0；`SR`：UIF bit0；`EGR`：UG bit0（写 1 产生更新事件，装载 PSC/ARR 影子）。
//! - 定时器时钟见 [`super::clock::timer_clocks`]：APB1 预分频 ≠1 → 2×PCLK1（当前 84 MHz）。
//!   本驱动把 PSC 设为 `timer_clk / 1 MHz − 1` → 计数分辨率固定 **1 µs**（运行期按时钟读回计算；
//!   HSI 回退时自动变为 7）。周期上限由实例位宽决定：TIM2/TIM5 32 位（ARR ≤ 0xFFFF_FFFF），
//!   TIM3/TIM4 16 位（ARR ≤ 0xFFFF）。
//! - 只有时基（更新事件/中断）被本驱动使用；PWM/输入捕获/输出比较未实现（`CCMR/CCER` 保持复位值）。
//!
//! # 生命周期
//!
//! [`Timer::init`] 打开时钟并配置 PSC（此时 CEN=0、UIE=0、不产生中断）。[`Timer::configure`]
//! 在停表状态写 ARR 与 OPM；[`Timer::start`] 置 CEN；[`Timer::stop`] 清 CEN；[`Timer::deinit`]
//! 停表、清 DIER/SR、关时钟。`Drop` **不**碰硬件（与 HAL 的保守 Drop 规则一致），由调用方
//! 显式 `deinit`/`close`。

use core::ptr::{read_volatile, write_volatile};

use super::clock;
use super::rcc::{self, Peripheral};

const CR1_CEN: u32 = 1 << 0;
const CR1_URS: u32 = 1 << 2;
const CR1_OPM: u32 = 1 << 3;
const DIER_UIE: u32 = 1 << 0;
const SR_UIF: u32 = 1 << 0;
const EGR_UG: u32 = 1 << 0;

/// 目标计数分辨率：1 µs / tick（1 MHz）。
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

/// 定时器实例。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Instance {
    /// TIM2（32 位；IRQ 28）。
    Tim2,
    /// TIM3（16 位；IRQ 29）。
    Tim3,
    /// TIM4（16 位；IRQ 30）。
    Tim4,
    /// TIM5（32 位；IRQ 50）。
    Tim5,
    /// TIM1（**高级定时器**：16 位、APB2 定时器时钟、带 BDTR/互补/死区/Break；更新 IRQ 25 =
    /// `TIM1_UP_TIM10`，另有 BRK 24 / TRG_COM 26 / CC 27 三条）。
    Tim1,
    /// TIM8（**高级定时器**：16 位、APB2 定时器时钟；更新 IRQ 44 = `TIM8_UP_TIM13`，
    /// 另有 BRK 43 / TRG_COM 45 / CC 46）。
    Tim8,
}

impl Instance {
    /// 实例下标：TIM2..TIM5 = 0..3，TIM1 = 4、TIM8 = 5（HAL `PeripheralKind::Timer` 位图用）。
    pub const fn index(self) -> usize {
        match self {
            Instance::Tim2 => 0,
            Instance::Tim3 => 1,
            Instance::Tim4 => 2,
            Instance::Tim5 => 3,
            Instance::Tim1 => 4,
            Instance::Tim8 => 5,
        }
    }

    /// 是否**高级定时器**（TIM1/TIM8：带 `BDTR`（MOE/死区/Break）、互补输出、APB2 定时器时钟）。
    pub const fn is_advanced(self) -> bool {
        matches!(self, Instance::Tim1 | Instance::Tim8)
    }

    /// 该实例的计数时钟（Hz）：TIM2..TIM5 走 APB1 定时器时钟、TIM1/TIM8 走 APB2 定时器时钟
    /// （`clock::timer_clocks()` 的 APB 预分频 ×2 规则）。运行期读回，不缓存。
    pub fn timer_clock_hz(self) -> u32 {
        let c = clock::timer_clocks();
        if self.is_advanced() {
            c.apb2_timer_hz
        } else {
            c.apb1_timer_hz
        }
    }
    fn base(self) -> u32 {
        match self {
            Instance::Tim2 => 0x4000_0000,
            Instance::Tim3 => 0x4000_0400,
            Instance::Tim4 => 0x4000_0800,
            Instance::Tim5 => 0x4000_0C00,
            // RM0090 / STM32F405xx 头：TIM1_BASE = APB2PERIPH_BASE + 0x0000、
            // TIM8_BASE = APB2PERIPH_BASE + 0x0400（APB2PERIPH_BASE = 0x4001_0000）。
            Instance::Tim1 => 0x4001_0000,
            Instance::Tim8 => 0x4001_0400,
        }
    }
    fn rcc(self) -> Peripheral {
        match self {
            Instance::Tim2 => Peripheral::Tim2,
            Instance::Tim3 => Peripheral::Tim3,
            Instance::Tim4 => Peripheral::Tim4,
            Instance::Tim5 => Peripheral::Tim5,
            Instance::Tim1 => Peripheral::Tim1,
            Instance::Tim8 => Peripheral::Tim8,
        }
    }
    /// NVIC 中断号（更新事件那条）：TIM2=28、TIM3=29、TIM4=30、TIM5=50；
    /// 高级定时器取其 **UP** 中断：TIM1=25（`TIM1_UP_TIM10`）、TIM8=44（`TIM8_UP_TIM13`）。
    pub const fn irq(self) -> u16 {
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
    pub const fn max_period(self) -> u32 {
        match self {
            Instance::Tim2 | Instance::Tim5 => u32::MAX,
            Instance::Tim3 | Instance::Tim4 => 0xFFFF,
            Instance::Tim1 | Instance::Tim8 => 0xFFFF,
        }
    }
}

/// 定时器配置/使用错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimerError {
    /// 周期为 0 或超过实例 ARR 位宽；或当前时钟过低无法得到 1 µs 分辨率。
    Config,
    /// 定时器正在运行（`configure` 要求先 `stop`）。
    Busy,
}

/// 已初始化的定时器时基（`!Copy`）。
#[derive(Debug)]
pub struct Timer {
    inst: Instance,
    tick_hz: u32,
}

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: TIMx 固定寄存器地址；调用方已使能时钟。
    unsafe { read_volatile(addr as *const u32) }
}
#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

impl Timer {
    /// 打开实例时钟、配置分频使计数分辨率为 1 µs（`PSC = timer_clk / 1 MHz − 1`）。
    ///
    /// 失败（`TimerError::Config`）：运行期时钟读回 < 1 MHz（无法得到 1 µs 分辨率）。
    pub fn init(inst: Instance) -> Result<Timer, TimerError> {
        // 计数时钟按实例取：TIM2..TIM5 走 APB1，TIM1/TIM8 走 APB2（`timer_clock_hz()`）。
        let timer_clk = inst.timer_clock_hz();
        if timer_clk < TICK_HZ || timer_clk % TICK_HZ != 0 {
            return Err(TimerError::Config);
        }
        let psc = timer_clk / TICK_HZ - 1;
        if psc > 0xFFFF {
            return Err(TimerError::Config);
        }
        inst.rcc().enable();
        let base = inst.base();
        // 先停表并清配置（CR1/DIER/SR）。
        wr(base + 0x00, 0);
        wr(base + 0x0C, 0);
        wr(base + 0x10, 0);
        // 与 H743 侧同一处修正（2026-12-27）：清从模式（SMCR=0）与 TRGO（CR2.MMS=0），
        // 否则上一任句柄留下的同步配置会让计数器只按触发输入走（不回 0 位就不计时）。
        wr(base + 0x08, 0);
        wr(base + 0x04, 0);
        wr(base + 0x28, psc & 0xFFFF);
        wr(base + 0x2C, inst.max_period().min(0xFFFF_FFFF));
        // UG：立刻把 PSC 装入预分频器影子寄存器（并产生一次更新，随后清 UIF）。
        wr(base + 0x14, EGR_UG);
        wr(base + 0x10, 0);
        let tick_hz = timer_clk / (psc + 1);
        Ok(Timer { inst, tick_hz })
    }


    /// **只读挂接**已初始化的实例（不写任何寄存器）：用于同实例的第二个及以后的通道。
    ///
    /// `tick_hz` 与 `prescaler` 按当前硬件读回计算（不是重新写 PSC）。
    pub fn attach(inst: Instance) -> Timer {
        let base = inst.base();
        let psc = (rd(base + 0x28) & 0xFFFF) as u64;
        let clk = inst.timer_clock_hz() as u64;
        let tick = if psc + 1 == 0 { 0 } else { (clk / (psc + 1)) as u32 };
        Timer { inst, tick_hz: tick }
    }

    /// 由当前 `PSC`/`ARR`（以及对齐方式）反算 PWM 频率（Hz）。0 = 无法判定。
    pub fn pwm_frequency_hz(&self) -> u32 {
        let base = self.inst.base();
        let psc = (rd(base + 0x28) & 0xFFFF) as u64 + 1;
        let arr = (rd(base + 0x2C) & 0xFFFF_FFFF) as u64 + 1;
        let clk = self.inst.timer_clock_hz() as u64;
        let center = (rd(base + 0x00) >> 5) & 0b11 != 0;
        let div = if center { 2 } else { 1 };
        let denom = psc.saturating_mul(arr).saturating_mul(div);
        if denom == 0 {
            return 0;
        }
        (clk / denom) as u32
    }

    /// 中心对齐（`CR1.CMS=01`）是否开启。
    pub fn is_center_aligned(&self) -> bool {
        (rd(self.inst.base() + 0x00) >> 5) & 0b11 != 0
    }

    /// 外设实例。
    pub fn instance(&self) -> Instance {
        self.inst
    }
    /// 计数分辨率（Hz）：正常为 1_000_000。
    pub fn tick_hz(&self) -> u32 {
        self.tick_hz
    }
    /// 预分频寄存器读回（诊断）。
    pub fn prescaler(&self) -> u32 {
        rd(self.inst.base() + 0x28) & 0xFFFF
    }
    /// 自动重装寄存器读回换算的周期（tick）：`ARR + 1`。
    pub fn period_ticks(&self) -> u32 {
        rd(self.inst.base() + 0x2C).wrapping_add(1)
    }
    /// 当前计数值读回。
    pub fn counter(&self) -> u32 {
        rd(self.inst.base() + 0x24)
    }
    /// `CR1` 读回。
    pub fn cr1(&self) -> u32 {
        rd(self.inst.base() + 0x00)
    }
    /// `DIER` 读回。
    pub fn dier(&self) -> u32 {
        rd(self.inst.base() + 0x0C)
    }
    /// `SR` 读回。
    pub fn sr(&self) -> u32 {
        rd(self.inst.base() + 0x10)
    }

    /// 配置周期（tick，1 tick = 1 µs）与模式（`one_pulse = true` 单次、`false` 周期）；要求已停表。
    ///
    /// 计数器从 0 计到 `ticks - 1` 后溢出（更新事件），因此一次事件恰好经过 `ticks` 个计数。
    /// `ticks` 允许范围 1..=实例位宽上限（TIM2/TIM5：2^32；TIM3/TIM4：65536）。
    /// `URS = 1`：只有计数器溢出才产生更新中断（UG 软件事件不触发中断）。
    pub fn configure(&self, period_ticks: u32, one_pulse: bool) -> Result<(), TimerError> {
        if period_ticks == 0 || period_ticks > self.inst.max_period().saturating_add(1) {
            return Err(TimerError::Config);
        }
        let arr = period_ticks - 1;
        let base = self.inst.base();
        if rd(base + 0x00) & CR1_CEN != 0 {
            return Err(TimerError::Busy);
        }
        // 不改 DIER（中断使能由 HAL 管理）；清挂起与计数器后写 ARR/CR1。
        wr(base + 0x2C, arr);
        wr(base + 0x24, 0);
        let mut cr1 = CR1_URS;
        if one_pulse {
            cr1 |= CR1_OPM;
        }
        wr(base + 0x00, cr1);
        wr(base + 0x14, EGR_UG);
        wr(base + 0x10, 0);
        Ok(())
    }

    /// 启动计数（`CEN = 1`）。
    pub fn start(&self) {
        let base = self.inst.base();
        wr(base + 0x00, rd(base + 0x00) | CR1_CEN);
    }
    /// 停止计数（`CEN = 0`）；计数寄存器保持当前值。
    pub fn stop(&self) {
        let base = self.inst.base();
        wr(base + 0x00, rd(base + 0x00) & !CR1_CEN);
    }
    /// 是否正在计数。
    pub fn is_running(&self) -> bool {
        rd(self.inst.base() + 0x00) & CR1_CEN != 0
    }
    /// 使能更新中断（`DIER.UIE = 1`）。NVIC 侧由 HAL `IrqLine` 负责。
    pub fn enable_update_irq(&self) {
        let base = self.inst.base();
        wr(base + 0x0C, rd(base + 0x0C) | DIER_UIE);
    }
    /// 关闭更新中断（`DIER.UIE = 0`）。
    pub fn disable_update_irq(&self) {
        let base = self.inst.base();
        wr(base + 0x0C, rd(base + 0x0C) & !DIER_UIE);
    }
    /// 更新中断标志是否置位（`SR.UIF`）。
    pub fn update_pending(&self) -> bool {
        rd(self.inst.base() + 0x10) & SR_UIF != 0
    }
    /// 清更新中断标志（`SR.UIF` 写 0）。
    pub fn clear_update(&self) {
        let base = self.inst.base();
        wr(base + 0x10, rd(base + 0x10) & !SR_UIF);
    }
    /// 重新装载计数值为 0（停表状态下用于再次单次触发）。
    pub fn reset_counter(&self) {
        wr(self.inst.base() + 0x24, 0);
    }

    /// 关闭：停表、关更新中断、清标志、关外设时钟。
    pub fn deinit(&self) {
        self.stop();
        self.disable_update_irq();
        let base = self.inst.base();
        wr(base + 0x10, 0);
        wr(base + 0x00, 0);
        self.inst.rcc().disable();
    }

    // -----------------------------------------------------------------
    // PWM（输出比较通道 1..4，PWM 模式 1）—— 2026-12-26 新增（1.0 P2）
    // -----------------------------------------------------------------

    /// 配置 `channel` 为 **PWM 模式 1**（`OCxM=110` + `OCxPE=1` 预装载），并设定频率与占空比。
    ///
    /// - 频率：`f = timer_clk / ((PSC+1) × (ARR+1))`，其中 `PSC` 由 [`Timer::init`]（1 MHz 基准）
    ///   或本次调用重写，`ARR` 按 `freq_hz` 计算；`freq_hz == 0` 或不落在可达范围 → `Err(Config)`。
    /// - 占空比：`duty_permille` 为千分比（0..=1000），`CCR = (ARR+1) × duty / 1000`；`1000` 表示
    ///   恒高（`CCR = ARR+1`，PWM 模式下输出恒为有效电平）。
    /// - 配置前会停表（`CEN=0`），配置完成后恢复运行（`CEN=1`）。
    ///
    /// 只碰 `CCMR1/CCMR2` 的本通道字段与 `CCER` 的 `CCxE` 位、`CCRx`、`PSC`、`ARR`；其它通道不动。
    pub fn configure_pwm(
        &self,
        channel: Channel,
        freq_hz: u32,
        duty_permille: u16,
    ) -> Result<(), TimerError> {
        use Channel::*;
        if freq_hz == 0 || duty_permille > 1000 {
            return Err(TimerError::Config);
        }
        let base = self.inst.base();
        // 定时器计数时钟（不是 1 µs 基准）：由 PSC/ARR 组合出目标频率；按实例取 APB1/APB2。
        let timer_clk = self.inst.timer_clock_hz();
        if timer_clk == 0 {
            return Err(TimerError::Config);
        }
        // 先试 PSC=0（最高分辨率），算不出有效 ARR 再放大分频。
        // 试 PSC 从 0 开始：ticks = ARR+1 必须落在 2..=实例上限；否则增大 PSC（降计数频率）。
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
        // 停表 → 写时基 → 写通道 → 启动。
        let cr1 = rd(base + 0x00);
        wr(base + 0x00, cr1 & !CR1_CEN);
        wr(base + 0x28, psc);
        // ARPE=1：ARR 预装载，避免更新事件中途改周期产生毛刺。
        wr(base + 0x00, (cr1 & !CR1_CEN) | (1 << 7));
        wr(base + 0x2C, arr);
        // CCMR 字段：CH1/CH2 在 CCMR1（+0x18），CH3/CH4 在 CCMR2（+0x1C）；
        // 每通道 8 位：低 2 位 CCxS=00（输出）、bit3 OCxPE、bit6:4 OCxM=110（PWM 模式 1）、
        // 高半字节留给该寄存器里的另一个通道。
        let (ccmr, shift) = match channel {
            Ch1 => (0x18u32, 0u32),
            Ch2 => (0x18, 8),
            Ch3 => (0x1C, 0),
            Ch4 => (0x1C, 8),
        };
        let field_mask: u32 = 0xFF << shift;
        let ocxm: u32 = 0b110 << (shift + 4);
        let ocpe: u32 = 1 << (shift + 3);
        let v = rd(base + ccmr);
        wr(base + ccmr, (v & !field_mask) | ocxm | ocpe);
        // CCER（+0x20）：CCxE 使能输出，CCxP=0 高有效。
        let ccer_bit = match channel {
            Ch1 => 0u32,
            Ch2 => 4,
            Ch3 => 8,
            Ch4 => 12,
        };
        let ccer = rd(base + 0x20);
        wr(base + 0x20, (ccer & !(1 << ccer_bit)) | (1 << ccer_bit));
        // CCRx 预装载值。
        self.set_duty_permille(channel, duty_permille);
        // 高级定时器**不在这里打开 MOE**（设计书 §5/P2.5：禁止无条件打开主输出）。
        // 需要输出时由调用方显式调用 `enable_main_output()`；否则 CCxE=1 也只在内部走线。
        // 产生更新事件装载 PSC/ARR/CCR 影子寄存器，然后启动计数。
        wr(base + 0x14, EGR_UG);
        wr(base + 0x10, rd(base + 0x10) & !SR_UIF);
        wr(base + 0x00, rd(base + 0x00) | CR1_CEN);
        Ok(())
    }




    /// 计数方向（`CR1.DIR`，bit4：0=向上，1=向下）。
    ///
    /// 只写 `CR1.DIR`，不动 `CMS`/`CEN`。中心对齐（`CMS!=0`）时硬件自己管计数方向，
    /// 不应单独置 `DIR`。
    pub fn set_direction_down(&self, down: bool) -> bool {
        let base = self.inst.base();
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
        rd(self.inst.base() + 0x00) & (1 << 4) != 0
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
        let base = self.inst.base();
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
    ///
    /// 用于同一实例上已经有别的通道在跑时「加入一个新通道」；
    /// 若该通道此前未配置过 CCMR 字段（复位值 00 = 冻结），会写 `OCxM=110`/`OCxPE=1`。
    pub fn configure_channel_only(&self, channel: Channel, duty_permille: u16) {
        let base = self.inst.base();
        let (ccmr, shift) = match channel {
            Channel::Ch1 => (0x18u32, 0u32),
            Channel::Ch2 => (0x18, 8),
            Channel::Ch3 => (0x1C, 0),
            Channel::Ch4 => (0x1C, 8),
        };
        let field_mask: u32 = 0xFF << shift;
        let ocxm: u32 = 0b110 << (shift + 4);
        let ocpe: u32 = 1 << (shift + 3);
        let v = rd(base + ccmr);
        wr(base + ccmr, (v & !field_mask) | ocxm | ocpe);
        let ccer = rd(base + 0x20);
        wr(base + 0x20, ccer | (1 << channel.ccer_bit()));
        self.set_duty_permille(channel, duty_permille);
    }

    /// 写占空比（千分比 0..=1000）。`CCR = (ARR+1) × duty / 1000`；`> 1000` 按 1000 处理。
    ///
    /// 只写 `CCRx`（因 `OCxPE=1`，新值在下一个更新事件生效，无毛刺）。
    pub fn set_duty_permille(&self, channel: Channel, duty_permille: u16) {
        let base = self.inst.base();
        let arr = rd(base + 0x2C);
        let duty = duty_permille.min(1000) as u32;
        let ccr = (arr.saturating_add(1)).saturating_mul(duty) / 1000;
        wr(base + channel.ccr_offset(), ccr);
    }


    // -----------------------------------------------------------------
    // 通道扩展（P2）：极性、对齐、使能掩码、安全停止
    // -----------------------------------------------------------------

    /// 设置通道极性：`active_high=true` → `CCER.CCxP=0`（高有效）；`false` → `CCxP=1`（低有效）。
    pub fn set_polarity(&self, channel: Channel, active_high: bool) {
        let base = self.inst.base();
        let bit = channel.ccer_bit() + 1;
        let v = rd(base + 0x20);
        if active_high {
            wr(base + 0x20, v & !(1 << bit));
        } else {
            wr(base + 0x20, v | (1 << bit));
        }
    }

    /// 当前是否高有效（`CCER.CCxP=0`）。
    pub fn polarity_active_high(&self, channel: Channel) -> bool {
        rd(self.inst.base() + 0x20) & (1 << (channel.ccer_bit() + 1)) == 0
    }

    /// 已使能通道掩码（bit0..3 = CH1..CH4；读 `CCER.CCxE`）。
    pub fn enabled_mask(&self) -> u32 {
        let ccer = rd(self.inst.base() + 0x20);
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

    /// **安全停止**：先清所有通道的 `CCxE`（输出立即回到无效电平），再停表（`CEN=0`），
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
        rd(self.inst.base() + 0x44)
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
        let base = self.inst.base();
        let (ccmr, shift) = match channel {
            Channel::Ch1 => (0x18, 0u32),
            Channel::Ch2 => (0x18, 8),
            Channel::Ch3 => (0x1C, 0),
            Channel::Ch4 => (0x1C, 8),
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
        let mut ccer = rd(base + 0x20);
        ccer |= e | ne;
        ccer = if ccxp_active_low { ccer | p } else { ccer & !p };
        ccer = if ccxnp_active_low { ccer | np } else { ccer & !np };
        wr(base + 0x20, ccer);
        self.set_duty_permille(channel, duty_permille);
        true
    }


    /// `CCER.CCxNE` 是否置位（互补输出使能读回；非高级定时器恒 `false`）。
    pub fn complementary_output_enabled(&self, channel: Channel) -> bool {
        if !self.inst.is_advanced() {
            return false;
        }
        let ne = (1u32 << channel.ccer_bit()) << 2;
        rd(self.inst.base() + 0x20) & ne != 0
    }

    /// 只开/关互补输出使能位 `CCER.CCxNE`（主输出 `CCxE` 不变）；非高级定时器返回 `false`。
    pub fn set_complementary_output(&self, channel: Channel, enable: bool) -> bool {
        if !self.inst.is_advanced() {
            return false;
        }
        let base = self.inst.base();
        let ne = (1u32 << channel.ccer_bit()) << 2;
        let ccer = rd(base + 0x20);
        wr(base + 0x20, if enable { ccer | ne } else { ccer & !ne });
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
        self.inst.is_advanced() && rd(self.inst.base() + 0x10) & (1 << 7) != 0
    }

    /// 清 Break 事件标志 `SR.BIF`。
    pub fn clear_break(&self) {
        if self.inst.is_advanced() {
            let base = self.inst.base();
            wr(base + 0x10, rd(base + 0x10) & !(1 << 7));
        }
    }

    /// 当 `SR.BIF` 置位（Break 触发）后，硬件已自动清 `MOE`，此处读回以确认。
    pub fn main_output_off_by_break(&self) -> bool {
        self.break_pending() && !self.main_output_enabled()
    }

    // -----------------------------------------------------------------
    // P4: Timer DMA (update / compare)
    // -----------------------------------------------------------------

    /// Enable/disable update DMA request (`0x0C.UDE`, bit8).
    pub fn set_dma_update(&self, enable: bool) -> bool {
        let base = self.inst.base();
        let bit = 1u32 << 8;
        let dier = rd(base + 0x0C);
        wr(base + 0x0C, if enable { dier | bit } else { dier & !bit });
        // Write-then-read on H7 peripheral registers can return the old value once
        // (measured 2026-12-26 on BDTR); wait for the bit to actually change.
        for _ in 0..16 {
            if (rd(base + 0x0C) & bit != 0) == enable {
                return true;
            }
        }
        false
    }

    /// Enable/disable one channel's compare DMA request (`0x0C.CCxDE`, bits 9..12).
    pub fn set_dma_compare(&self, channel: Channel, enable: bool) -> bool {
        let base = self.inst.base();
        // DIER: UDE=bit8, CC1DE=bit9 .. CC4DE=bit12.
        let bit = 1u32 << (9 + channel.index_in_instance());
        let dier = rd(base + 0x0C);
        wr(base + 0x0C, if enable { dier | bit } else { dier & !bit });
        // Write-then-read on H7 peripheral registers can return the old value once
        // (measured 2026-12-26 on BDTR); wait for the bit to actually change.
        for _ in 0..16 {
            if (rd(base + 0x0C) & bit != 0) == enable {
                return true;
            }
        }
        false
    }

    /// Configure DMA burst mode (`DCR` 0x48: DBL bits 12:8, DBA bits 4:0) and
    /// `DMAR` (0x4C) base address. Only writes; caller owns the DMA stream.
    pub fn configure_dma_burst(&self, dcr: u32, dmar: u32) {
        wr(self.inst.base() + 0x48, dcr);
        wr(self.inst.base() + 0x4C, dmar);
    }

    /// Read back `DCR`.
    pub fn dcr(&self) -> u32 {
        rd(self.inst.base() + 0x48)
    }

    /// Read back `DMAR`.
    pub fn dmar(&self) -> u32 {
        rd(self.inst.base() + 0x4C)
    }

    /// 最后产生一次更新事件（`EGR.UG`）让影子寄存器落到写好的值；高级定时器同时清 `MOE`。
    ///
    /// 顺序固定为「先断输出、后停表、最后更新」，避免停表瞬间留下高电平或半周期脉冲。
    pub fn safe_stop(&self) {
        let base = self.inst.base();
        let ccer = rd(base + 0x20);
        wr(base + 0x20, ccer & !0x1111);
        let cr1 = rd(base + 0x00);
        wr(base + 0x00, cr1 & !CR1_CEN);
        wr(base + 0x14, EGR_UG);
        wr(base + 0x10, rd(base + 0x10) & !SR_UIF);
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
        let base = self.inst.base();
        let (ccmr, shift) = match channel {
            Channel::Ch1 => (0x18u32, 0u32),
            Channel::Ch2 => (0x18, 8),
            Channel::Ch3 => (0x1C, 0),
            Channel::Ch4 => (0x1C, 8),
        };
        let field_mask: u32 = 0xFF << shift;
        let v = rd(base + ccmr);
        // CCxS=01（输入，TIx），其余位（ICxPSC/ICxF）清 0。
        wr(base + ccmr, (v & !field_mask) | (0b01 << shift));
        let ccer = rd(base + 0x20);
        let bit = channel.ccer_bit();
        let ccer = if rising { ccer & !(1 << (bit + 1)) } else { ccer | (1 << (bit + 1)) };
        wr(base + 0x20, ccer | (1 << bit));
    }

    /// 读回该通道最近一次捕获值（`CCRx`）。
    pub fn capture_raw(&self, channel: Channel) -> u32 {
        rd(self.inst.base() + channel.ccr_offset())
    }

    /// 该通道捕获事件标志（`SR.CCxIF`：bit1..bit4 = CH1..CH4）是否挂起。
    pub fn capture_pending(&self, channel: Channel) -> bool {
        let bit = match channel {
            Channel::Ch1 => 1u32,
            Channel::Ch2 => 2,
            Channel::Ch3 => 3,
            Channel::Ch4 => 4,
        };
        rd(self.inst.base() + 0x10) & (1 << bit) != 0
    }

    /// 清该通道捕获标志（`SR` 写 0 清除对应位）。
    pub fn clear_capture(&self, channel: Channel) {
        let bit = match channel {
            Channel::Ch1 => 1u32,
            Channel::Ch2 => 2,
            Channel::Ch3 => 3,
            Channel::Ch4 => 4,
        };
        let base = self.inst.base();
        let v = rd(self.inst.base() + 0x10);
        wr(self.inst.base() + 0x10, v & !(1 << bit));
    }


    // -----------------------------------------------------------------
    // 输出比较 / PWM 输入 / 编码器（P3，平台层最小集合）
    // -----------------------------------------------------------------

    /// 把 `channel` 配成**输出比较**：`CCMR.CCxS=00`（输出）、`OCxPE=1`、
    /// `active_on_match=true` → `OCxM=001`（匹配时置有效电平）/ `false` → `OCxM=011`（翻转）。
    pub fn configure_output_compare(&self, channel: Channel, active_on_match: bool) {
        let base = self.inst.base();
        let (ccmr, shift) = { match channel { Channel::Ch1 => (0x18u32, 0u32), Channel::Ch2 => (0x18, 8), Channel::Ch3 => (0x1C, 0), Channel::Ch4 => (0x1C, 8) } };
        let field_mask: u32 = 0xFF << shift;
        let ocxm: u32 = if active_on_match { 0b001 << (shift + 4) } else { 0b011 << (shift + 4) };
        let ocpe: u32 = 1 << (shift + 3);
        let v = rd(base + ccmr);
        wr(base + ccmr, (v & !field_mask) | ocxm | ocpe);
        let ccer = rd(base + 0x20);
        wr(base + 0x20, ccer | (1 << channel.ccer_bit()));
    }

    /// 该通道比较匹配标志（`SR.CCxIF`）是否挂起。
    pub fn compare_pending(&self, channel: Channel) -> bool {
        let bit = 1u32 + channel.index_in_instance();
        rd(self.inst.base() + 0x10) & (1 << bit) != 0
    }

    /// 清该通道比较/捕获标志。
    pub fn clear_compare(&self, channel: Channel) {
        let bit = 1u32 + channel.index_in_instance();
        let v = rd(self.inst.base() + 0x10);
        wr(self.inst.base() + 0x10, v & !(1 << bit));
    }

    /// 配成 **PWM 输入测量**（TI1 上升沿复位计数、TI1 下降沿存脉宽）：
    /// `CC1S=01`（TI1→IC1）、`CC2S=10`（TI1→IC2）、`CC1P=0`（上升）、`CC2P=1`（下降）、
    /// `SMCR.TS=101`（TI1FP1 触发）、`SMCR.SMS=100`（复位模式）。
    ///
    /// 之后：周期 = `CCR1 + 1` 个计数、高电平 = `CCR2 + 1` 个计数。
    pub fn configure_pwm_input(&self) {
        let base = self.inst.base();
        // 通道 1/2 都在 CCMR1：低字节 CC1S、次低字节 CC2S。
        let v = rd(base + 0x18);
        let v = (v & !0xFFFF) | 0b01 | (0b10 << 8);
        wr(base + 0x18, v);
        // CC1E/CC2E 使能，CC1P=0（上升），CC2P=1（下降）。
        let ccer = rd(base + 0x20);
        wr(base + 0x20, (ccer | 0b01 | (1 << 4) | (1 << 5)) & !(1 << 1));
        // SMCR：TS=101、SMS=100。偏移 0x08。
        let smcr = rd(base + 0x08);
        wr(base + 0x08, (smcr & !((0b111 << 4) | 0b111)) | (0b101 << 4) | 0b100);
    }

    /// PWM 输入的周期捕获值（`CCR1`，0 基计数）。
    pub fn pwm_input_period_raw(&self) -> u32 {
        rd(self.inst.base() + Channel::Ch1.ccr_offset())
    }

    /// PWM 输入的高电平捕获值（`CCR2`）。
    pub fn pwm_input_pulse_raw(&self) -> u32 {
        rd(self.inst.base() + Channel::Ch2.ccr_offset())
    }

    /// 配成**正交编码器**接口（`SMCR.SMS=001` 编码器模式 1：只按 TI1/TI2 计数），
    /// `CC1S=01`/`CC2S=01`（两路都作输入）、`CC1E/CC2E=1`。位置直接读 `CNT`。
    pub fn configure_encoder(&self, invert: bool) {
        let base = self.inst.base();
        let v = rd(base + 0x18);
        let v = (v & !0xFFFF) | 0b01 | (0b01 << 8);
        wr(base + 0x18, v);
        let ccer = rd(base + 0x20);
        let pol = if invert { (1 << 1) | (1 << 5) } else { 0 };
        wr(base + 0x20, (ccer | 0b01 | (1 << 4) | pol) & !((1 << 1) ^ pol));
        let smcr = rd(base + 0x08);
        wr(base + 0x08, (smcr & !((0b111 << 4) | 0b111)) | 0b001);
    }

    /// 编码器位置（`CNT`）。
    pub fn encoder_position(&self) -> u32 {
        rd(self.inst.base() + 0x24)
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
        let cr1 = rd(base + 0x00);
        wr(base + 0x00, cr1 & !CR1_CEN);
        wr(base + 0x2C, ticks - 1);
        wr(base + 0x24, 0);
        wr(base + 0x00, (cr1 & !(CR1_CEN | CR1_URS)) | CR1_OPM);
        wr(base + 0x14, EGR_UG);
        wr(base + 0x10, rd(base + 0x10) & !SR_UIF);
        wr(base + 0x00, rd(base + 0x00) | CR1_CEN);
        Ok(())
    }

    /// `CR2` 读回（诊断）。
    pub fn cr2(&self) -> u32 {
        rd(self.inst.base() + 0x04)
    }

    /// `SMCR` 读回（诊断）。
    pub fn smcr(&self) -> u32 {
        rd(self.inst.base() + 0x08)
    }

    /// 主模式触发输出选择（`CR2.MMS`，位 6:4）：0=Reset、1=Enable、2=Update、
    /// 3=ComparePulse、4=OC1REF、5=OC2REF、6=OC3REF、7=OC4REF。只写 `CR2`。
    pub fn set_master_trgo(&self, mms: u32) {
        let base = self.inst.base();
        let cr2 = rd(base + 0x04);
        wr(base + 0x04, (cr2 & !(0b111 << 4)) | ((mms & 0b111) << 4));
    }

    /// 从模式同步（`SMCR` 偏移 0x08：`TS` 位 6:4、`SMS` 位 2:0）。只写 `SMCR`。
    pub fn set_slave_sync(&self, ts: u32, sms: u32) {
        let base = self.inst.base();
        let smcr = rd(base + 0x08);
        wr(
            base + 0x08,
            (smcr & !((0b111 << 4) | 0b111)) | ((ts & 0b111) << 4) | (sms & 0b111),
        );
    }

    /// 触发标志 `SR.TIF`（bit6）。
    pub fn trigger_pending(&self) -> bool {
        rd(self.inst.base() + 0x10) & (1 << 6) != 0
    }

    /// 清触发标志 `SR.TIF`（写 0 清零）。
    pub fn clear_trigger(&self) {
        let base = self.inst.base();
        wr(base + 0x10, rd(base + 0x10) & !(1 << 6));
    }

    /// 单脉冲是否完成：计数器已停（`CEN=0`）且更新事件标志置位（`UIF=1`）。
    pub fn one_pulse_finished(&self) -> bool {
        let base = self.inst.base();
        rd(base + 0x00) & CR1_CEN == 0 && rd(base + 0x10) & SR_UIF != 0
    }

    /// 直接写 `CCRx` 原始值（诊断/特殊波形用）。
    pub fn set_duty_raw(&self, channel: Channel, ccr: u32) {
        wr(self.inst.base() + channel.ccr_offset(), ccr);
    }

    /// 读回 `CCRx`（诊断）。
    pub fn duty_raw(&self, channel: Channel) -> u32 {
        rd(self.inst.base() + channel.ccr_offset())
    }

    /// 通道输出是否使能（读 `CCER.CCxE`）。
    pub fn channel_enabled(&self, channel: Channel) -> bool {
        rd(self.inst.base() + 0x20) & (1 << channel.ccer_bit()) != 0
    }

    /// 关闭某通道输出（清 `CCER.CCxE`，不影响其它通道与计数器）。
    pub fn disable_channel(&self, channel: Channel) {
        let base = self.inst.base();
        let v = rd(base + 0x20);
        wr(base + 0x20, v & !(1 << channel.ccer_bit()));
    }

    /// 强制关闭指定实例的寄存器状态（资源回收路径用；不要求持有对象）。
    ///
    /// 资源回收时句柄已随任务终止失效，只能按实例号做寄存器级收尾：停表、关中断、清标志、
    /// 关时钟。幂等。
    pub fn force_deinit(inst: Instance) {
        let base = inst.base();
        // 即便时钟原本关着，写寄存器也安全（只是不生效）；先尝试停表。
        wr(base + 0x00, 0);
        wr(base + 0x0C, 0);
        wr(base + 0x10, 0);
        inst.rcc().disable();
    }
}

/// 中断服务用：清实例的更新中断标志（`SR.UIF` 写 0）。可在 ISR 中调用。
pub fn clear_update_flag(inst: Instance) {
    let base = inst.base();
    wr(base + 0x10, rd(base + 0x10) & !SR_UIF);
}

/// 诊断：给定定时器实例的时钟是否已使能（RCC 位读回）。
pub fn clock_enabled(inst: Instance) -> bool {
    inst.rcc().is_enabled()
}

/// 仅用于诊断/文档核对：复用 RCC 门控查询（避免 `rcc` 未使用告警）。
pub fn peripheral_enabled(inst: Instance) -> bool {
    rcc::Peripheral::is_enabled(inst.rcc())
}
