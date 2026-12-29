//! M2-02：STM32F4 外设时钟与复位模型（RCC）。
//!
//! # 为什么集中
//!
//! 基线里每个驱动各自读改写 `RCC_*ENR` 的某一位（H6/H7/H8/H9 的历史写法），既重复又只有
//! "开"没有"关/复位"。本模块把外设 → (总线, 位号) 的映射集中到一处，供平台驱动与 HAL 的
//! `close()/deinit()` 共用；驱动不再直接写 RCC 寄存器。
//!
//! # 寄存器事实（RM0090 §7.3）
//!
//! - 基址 `0x4002_3800`；`AHB1ENR +0x30`、`APB1ENR +0x40`、`APB2ENR +0x44`；
//!   对应的复位寄存器 `AHB1RSTR +0x10`、`APB1RSTR +0x20`、`APB2RSTR +0x24`（写 1 复位、写 0 释放）。
//! - AHB1：GPIOA..GPIOI = bit0..8，DMA1 = bit21，DMA2 = bit22。
//! - APB1：TIM2..TIM5 = bit0..3；SPI2 = bit14，SPI3 = bit15；USART2 = bit17，USART3 = bit18；
//!   I2C1 = bit21，I2C2 = bit22，I2C3 = bit23。
//! - APB2：USART1 = bit4，SPI1 = bit12，SYSCFG = bit14。
//!
//! # 语义与边界
//!
//! - `enable` 置位后按既有的短忙等（64 次 `spin_loop`）等外设时钟生效；`is_enabled` 读回 RCC 位。
//! - `disable` 只清使能位（不再访问该外设寄存器）；`reset` 置位再释放对应 RSTR 位（外设寄存器回到复位值）。
//! - 内核/平台时钟树（HSE/PLL/SYSCLK/SysTick）的初始化在 [`super::clock`]/[`super`]，**不**归本模块；
//!   本模块只管理外设门控。
//! - 单核假设：读改写非原子，调用者应在任务/初始化上下文；ISR 内不调用（HAL 文档已约束）。

use core::ptr::{read_volatile, write_volatile};

const RCC_BASE: u32 = 0x4002_3800;
const AHB1RSTR: u32 = RCC_BASE + 0x10;
const APB1RSTR: u32 = RCC_BASE + 0x20;
const APB2RSTR: u32 = RCC_BASE + 0x24;
const AHB1ENR: u32 = RCC_BASE + 0x30;
const APB1ENR: u32 = RCC_BASE + 0x40;
const APB2ENR: u32 = RCC_BASE + 0x44;

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: RCC 寄存器为固定内存映射地址。
    unsafe { read_volatile(addr as *const u32) }
}
#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

/// 受 RCC 门控的外设实例（只列 M2 范围内使用的）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Peripheral {
    /// GPIO 端口（0 = A … 8 = I）。
    Gpio(u8),
    /// SPI1。
    Spi1,
    /// SPI2。
    Spi2,
    /// SPI3。
    Spi3,
    /// I2C1。
    I2c1,
    /// I2C2。
    I2c2,
    /// I2C3。
    I2c3,
    /// USART1。
    Usart1,
    /// USART2。
    Usart2,
    /// USART3。
    Usart3,
    /// DMA1。
    Dma1,
    /// DMA2。
    Dma2,
    /// TIM2。
    Tim2,
    /// TIM3。
    Tim3,
    /// TIM4。
    Tim4,
    /// TIM5。
    Tim5,
    /// TIM1（高级定时器，APB2ENR bit0；**未实机验证**）。
    Tim1,
    /// TIM8（高级定时器，APB2ENR bit1；**未实机验证**）。
    Tim8,
    /// SYSCFG（EXTI 端口选择）。
    SysCfg,
    /// ADC1（APB2ENR bit8，ADC 时钟；1.0 P2 新增）。
    Adc1,
    /// ADC2（APB2ENR bit9）。
    Adc2,
    /// ADC3（APB2ENR bit10）。
    Adc3,
}

impl Peripheral {
    /// `(ENR 地址, RSTR 地址, 位掩码)`；非法 GPIO 端口号返回 `None`。
    fn loc(self) -> Option<(u32, u32, u32)> {
        Some(match self {
            Peripheral::Gpio(i) if i < 9 => (AHB1ENR, AHB1RSTR, 1 << i),
            Peripheral::Gpio(_) => return None,
            Peripheral::Dma1 => (AHB1ENR, AHB1RSTR, 1 << 21),
            Peripheral::Dma2 => (AHB1ENR, AHB1RSTR, 1 << 22),
            Peripheral::Tim2 => (APB1ENR, APB1RSTR, 1 << 0),
            Peripheral::Tim3 => (APB1ENR, APB1RSTR, 1 << 1),
            Peripheral::Tim4 => (APB1ENR, APB1RSTR, 1 << 2),
            Peripheral::Tim5 => (APB1ENR, APB1RSTR, 1 << 3),
            // TIM1/TIM8 → APB2ENR bit0/bit1（RM0090 §7.3.2；F405/F407 头文件 RCC_APB2ENR_TIM1EN/TIM8EN）。
            Peripheral::Tim1 => (APB2ENR, APB2RSTR, 1 << 0),
            Peripheral::Tim8 => (APB2ENR, APB2RSTR, 1 << 1),
            Peripheral::Spi1 => (APB2ENR, APB2RSTR, 1 << 12),
            Peripheral::Spi2 => (APB1ENR, APB1RSTR, 1 << 14),
            Peripheral::Spi3 => (APB1ENR, APB1RSTR, 1 << 15),
            Peripheral::Usart1 => (APB2ENR, APB2RSTR, 1 << 4),
            Peripheral::Usart2 => (APB1ENR, APB1RSTR, 1 << 17),
            Peripheral::Usart3 => (APB1ENR, APB1RSTR, 1 << 18),
            Peripheral::I2c1 => (APB1ENR, APB1RSTR, 1 << 21),
            Peripheral::I2c2 => (APB1ENR, APB1RSTR, 1 << 22),
            Peripheral::I2c3 => (APB1ENR, APB1RSTR, 1 << 23),
            Peripheral::SysCfg => (APB2ENR, APB2RSTR, 1 << 14),
            Peripheral::Adc1 => (APB2ENR, APB2RSTR, 1 << 8),
            Peripheral::Adc2 => (APB2ENR, APB2RSTR, 1 << 9),
            Peripheral::Adc3 => (APB2ENR, APB2RSTR, 1 << 10),
        })
    }

    /// 打开外设时钟（已开则不重复写）；端口号非法时无操作。
    pub fn enable(self) {
        if let Some((enr, _, mask)) = self.loc() {
            let v = rd(enr);
            if v & mask == 0 {
                wr(enr, v | mask);
                for _ in 0..64 {
                    core::hint::spin_loop();
                }
            }
        }
    }

    /// 关闭外设时钟（清 ENR 位）。调用前应确保外设已停止使用。
    pub fn disable(self) {
        if let Some((enr, _, mask)) = self.loc() {
            let v = rd(enr);
            if v & mask != 0 {
                wr(enr, v & !mask);
            }
        }
    }

    /// 外设时钟当前是否使能（读回）。
    pub fn is_enabled(self) -> bool {
        match self.loc() {
            Some((enr, _, mask)) => rd(enr) & mask != 0,
            None => false,
        }
    }

    /// 外设复位：RSTR 置位 → 清位（寄存器回到复位值）。仅当原本已使能时钟时有效。
    pub fn reset(self) {
        if let Some((_, rstr, mask)) = self.loc() {
            wr(rstr, rd(rstr) | mask);
            wr(rstr, rd(rstr) & !mask);
        }
    }
}

/// 直接读回 `RCC_AHB1ENR`（诊断）。
pub fn ahb1enr() -> u32 {
    rd(AHB1ENR)
}
/// 直接读回 `RCC_APB1ENR`（诊断）。
pub fn apb1enr() -> u32 {
    rd(APB1ENR)
}
/// 直接读回 `RCC_APB2ENR`（诊断）。
pub fn apb2enr() -> u32 {
    rd(APB2ENR)
}
