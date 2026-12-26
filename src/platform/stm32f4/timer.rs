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
}

impl Instance {
    /// 实例下标 0..3（HAL 回收/静态计数用）。
    pub const fn index(self) -> usize {
        match self {
            Instance::Tim2 => 0,
            Instance::Tim3 => 1,
            Instance::Tim4 => 2,
            Instance::Tim5 => 3,
        }
    }
    fn base(self) -> u32 {
        match self {
            Instance::Tim2 => 0x4000_0000,
            Instance::Tim3 => 0x4000_0400,
            Instance::Tim4 => 0x4000_0800,
            Instance::Tim5 => 0x4000_0C00,
        }
    }
    fn rcc(self) -> Peripheral {
        match self {
            Instance::Tim2 => Peripheral::Tim2,
            Instance::Tim3 => Peripheral::Tim3,
            Instance::Tim4 => Peripheral::Tim4,
            Instance::Tim5 => Peripheral::Tim5,
        }
    }
    /// NVIC 中断号（TIM2=28、TIM3=29、TIM4=30、TIM5=50）。
    pub const fn irq(self) -> u16 {
        match self {
            Instance::Tim2 => 28,
            Instance::Tim3 => 29,
            Instance::Tim4 => 30,
            Instance::Tim5 => 50,
        }
    }
    /// 最大自动重装值（TIM2/TIM5 32 位、TIM3/TIM4 16 位）。
    pub const fn max_period(self) -> u32 {
        match self {
            Instance::Tim2 | Instance::Tim5 => u32::MAX,
            Instance::Tim3 | Instance::Tim4 => 0xFFFF,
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
        // TIM2..TIM5 都在 APB1 定时器组（APB1 预分频 ≠1 → 2×PCLK1；当前 84 MHz）。
        let timer_clk = clock::timer_clocks().apb1_timer_hz;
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
        wr(base + 0x28, psc & 0xFFFF);
        wr(base + 0x2C, inst.max_period().min(0xFFFF_FFFF));
        // UG：立刻把 PSC 装入预分频器影子寄存器（并产生一次更新，随后清 UIF）。
        wr(base + 0x14, EGR_UG);
        wr(base + 0x10, 0);
        let tick_hz = timer_clk / (psc + 1);
        Ok(Timer { inst, tick_hz })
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
        // 定时器计数时钟（不是 1 µs 基准）：由 PSC/ARR 组合出目标频率。
        let timer_clk = clock::timer_clocks().apb1_timer_hz;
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
        // 产生更新事件装载 PSC/ARR/CCR 影子寄存器，然后启动计数。
        wr(base + 0x14, EGR_UG);
        wr(base + 0x10, rd(base + 0x10) & !SR_UIF);
        wr(base + 0x00, rd(base + 0x00) | CR1_CEN);
        Ok(())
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
