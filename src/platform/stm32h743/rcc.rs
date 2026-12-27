//! STM32H743 外设时钟门控（RCC 的 `*ENR` / `*RSTR` 寄存器）。
//!
//! writer NanoNM（人类）2026年12月25日；补齐映射与访问函数：2026-12-26。
//!
//! 只做"使能/关闭/复位外设时钟"这一件事 —— 不初始化外设本身（那是 `platform/stm32h743`
//! 各外设模块 / HAL 的事）。

use core::ptr::{read_volatile, write_volatile};

const RCC_BASE: u32 = 0x5802_4400;

const AHB3RSTR: u32 = RCC_BASE + 0x07c;
const AHB1RSTR: u32 = RCC_BASE + 0x080;
const AHB2RSTR: u32 = RCC_BASE + 0x084;
const AHB4RSTR: u32 = RCC_BASE + 0x088;
const APB3RSTR: u32 = RCC_BASE + 0x08c;
const APB1LRSTR: u32 = RCC_BASE + 0x090;
const APB1HRSTR: u32 = RCC_BASE + 0x094;
const APB2RSTR: u32 = RCC_BASE + 0x098;
const APB4RSTR: u32 = RCC_BASE + 0x09C;

const AHB3ENR: u32 = RCC_BASE + 0x0D4;
const AHB1ENR: u32 = RCC_BASE + 0x0D8;
const AHB2ENR: u32 = RCC_BASE + 0x0DC;
const AHB4ENR: u32 = RCC_BASE + 0x0E0;
const APB3ENR: u32 = RCC_BASE + 0x0E4;
const APB1LENR: u32 = RCC_BASE + 0x0E8;
const APB1HENR: u32 = RCC_BASE + 0x0EC;
const APB2ENR: u32 = RCC_BASE + 0x0F0;
const APB4ENR: u32 = RCC_BASE + 0x0F4;

/// H743 的外设（只列本仓库用到/将用到的；需要时再加）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Peripheral {
    /// GPIOA..GPIOK → `0..=10`（**AHB4ENR** 的 bit0..bit10；不是 AHB1）。
    Gpio(u8),

    I2c1,
    I2c2,
    I2c3,
    I2c4,

    Spi1,
    Spi2,
    Spi3,
    Spi4,
    Spi5,
    Spi6,

    Usart1,
    Usart2,
    Usart3,
    Uart4,
    Uart5,
    Usart6,
    Uart7,
    Uart8,

    /// ADC1/ADC2（AHB1ENR bit5，共用一位；1.0 P2 新增）。
    Adc1,
    Adc2,

    /// TIM2..TIM5（APB1LENR bit0..bit3）。
    Tim2,
    Tim3,
    Tim4,
    Tim5,
    /// TIM1（高级定时器，APB2ENR bit0；**未实机验证**）。
    Tim1,
    /// TIM8（高级定时器，APB2ENR bit1；**未实机验证**）。
    Tim8,

    Dma1,
    Dma2,
}

impl Peripheral {
    /// 返回 `(使能寄存器, 复位寄存器, 位掩码)`；GPIO 端口号越界 → `None`。
    fn loc(self) -> Option<(u32, u32, u32)> {
        Some(match self {
            // H743：GPIOA..GPIOK 在 AHB4（AHB4ENR bit0..bit10 / AHB4RSTR 同名位）。
            Peripheral::Gpio(i) if i <= 10 => (AHB4ENR, AHB4RSTR, 1 << i),
            Peripheral::Gpio(_) => return None,

            // I2C1..3 → APB1LENR 的 bit21..23；I2C4 → APB4ENR bit7。
            Peripheral::I2c1 => (APB1LENR, APB1LRSTR, 1 << 21),
            Peripheral::I2c2 => (APB1LENR, APB1LRSTR, 1 << 22),
            Peripheral::I2c3 => (APB1LENR, APB1LRSTR, 1 << 23),
            Peripheral::I2c4 => (APB4ENR, APB4RSTR, 1 << 7),

            // SPI1 → APB2ENR bit12；SPI2/3 → APB1LENR bit14/15；SPI4/5 → APB2ENR bit13/20；
            // SPI6 → APB4ENR bit5。
            Peripheral::Spi1 => (APB2ENR, APB2RSTR, 1 << 12),
            Peripheral::Spi2 => (APB1LENR, APB1LRSTR, 1 << 14),
            Peripheral::Spi3 => (APB1LENR, APB1LRSTR, 1 << 15),
            Peripheral::Spi4 => (APB2ENR, APB2RSTR, 1 << 13),
            Peripheral::Spi5 => (APB2ENR, APB2RSTR, 1 << 20),
            Peripheral::Spi6 => (APB4ENR, APB4RSTR, 1 << 5),

            // USART1/6 与 UART9/USART10 → APB2ENR bit4..7；
            // USART2/3、UART4/5 → APB1LENR bit17..20；UART7/8 → APB1LENR bit30/31。
            Peripheral::Usart1 => (APB2ENR, APB2RSTR, 1 << 4),
            Peripheral::Usart6 => (APB2ENR, APB2RSTR, 1 << 5),
            Peripheral::Usart2 => (APB1LENR, APB1LRSTR, 1 << 17),
            Peripheral::Usart3 => (APB1LENR, APB1LRSTR, 1 << 18),
            Peripheral::Uart4 => (APB1LENR, APB1LRSTR, 1 << 19),
            Peripheral::Uart5 => (APB1LENR, APB1LRSTR, 1 << 20),
            Peripheral::Uart7 => (APB1LENR, APB1LRSTR, 1 << 30),
            Peripheral::Uart8 => (APB1LENR, APB1LRSTR, 1 << 31),

            // DMA1/2 → AHB1ENR bit0/1。
            Peripheral::Dma1 => (AHB1ENR, AHB1RSTR, 1 << 0),
            Peripheral::Dma2 => (AHB1ENR, AHB1RSTR, 1 << 1),

            // ADC1/ADC2 → AHB1ENR bit5（同一使能位）。
            Peripheral::Adc1 | Peripheral::Adc2 => (AHB1ENR, AHB1RSTR, 1 << 5),

            // TIM2..TIM5 → APB1LENR bit0..bit3。
            Peripheral::Tim2 => (APB1LENR, APB1LRSTR, 1 << 0),
            Peripheral::Tim3 => (APB1LENR, APB1LRSTR, 1 << 1),
            Peripheral::Tim4 => (APB1LENR, APB1LRSTR, 1 << 2),
            Peripheral::Tim5 => (APB1LENR, APB1LRSTR, 1 << 3),
            // TIM1/TIM8 → APB2ENR bit0/bit1（H743 CMSIS 头 RCC_APB2ENR_TIM1EN/TIM8EN）。
            Peripheral::Tim1 => (APB2ENR, APB2RSTR, 1 << 0),
            Peripheral::Tim8 => (APB2ENR, APB2RSTR, 1 << 1),
        })
    }

    /// 打开该外设的时钟（`*ENR` 对应位置 1）。
    pub fn enable(self) {
        if let Some((enr, _, mask)) = self.loc() {
            unsafe {
                let v = read_volatile(enr as *const u32);
                write_volatile(enr as *mut u32, v | mask);
                // 占位读回：保证写已经生效（编译器/流水线不会把它优化掉）。
                let _ = read_volatile(enr as *const u32);
            }
        }
    }

    /// 关闭该外设的时钟（`*ENR` 对应位清 0）。
    pub fn disable(self) {
        if let Some((enr, _, mask)) = self.loc() {
            unsafe {
                let v = read_volatile(enr as *const u32);
                write_volatile(enr as *mut u32, v & !mask);
                let _ = read_volatile(enr as *const u32);
            }
        }
    }

    /// 复位一次该外设（`*RSTR` 对应位置 1 再清 0）。
    pub fn reset(self) {
        if let Some((_, rstr, mask)) = self.loc() {
            unsafe {
                let v = read_volatile(rstr as *const u32);
                write_volatile(rstr as *mut u32, v | mask);
                let v = read_volatile(rstr as *const u32);
                write_volatile(rstr as *mut u32, v & !mask);
            }
        }
    }

    /// 该外设的时钟当前是否使能（读回 `*ENR`）。
    pub fn is_enabled(self) -> bool {
        match self.loc() {
            Some((enr, _, mask)) => unsafe { read_volatile(enr as *const u32) & mask != 0 },
            None => false,
        }
    }

    /// 该外设所在的总线（诊断/时钟换算用）。
    pub fn bus(self) -> Bus {
        match self {
            Peripheral::Gpio(_) => Bus::Ahb4,
            Peripheral::Dma1 | Peripheral::Dma2 => Bus::Ahb1,
            Peripheral::I2c1 | Peripheral::I2c2 | Peripheral::I2c3 => Bus::Apb1,
            Peripheral::Spi2 | Peripheral::Spi3 => Bus::Apb1,
            Peripheral::Usart2
            | Peripheral::Usart3
            | Peripheral::Uart4
            | Peripheral::Uart5
            | Peripheral::Uart7
            | Peripheral::Uart8 => Bus::Apb1,
            Peripheral::Spi1 | Peripheral::Spi4 | Peripheral::Spi5 => Bus::Apb2,
            Peripheral::Usart1 | Peripheral::Usart6 => Bus::Apb2,
            Peripheral::I2c4 | Peripheral::Spi6 => Bus::Apb4,
            Peripheral::Tim2 | Peripheral::Tim3 | Peripheral::Tim4 | Peripheral::Tim5 => Bus::Apb1,
            Peripheral::Tim1 | Peripheral::Tim8 => Bus::Apb2,
            Peripheral::Adc1 | Peripheral::Adc2 => Bus::Ahb1,
        }
    }
}

/// 外设挂的总线（H7 有 4 条 APB 与多条 AHB；本仓库只用得到这几种）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bus {
    Ahb1,
    Ahb4,
    Apb1,
    Apb2,
    Apb4,
}

// 上面 bus() 的 match 引用到未覆盖的组合时会走 `_` 哨兵；这里把未使用的寄存器常量标成
// "有意保留"（AHB2/AHB3/APB3/APB1H 的 ENR/RSTR 在将来加外设时用；现在只读不写）。
const _: [u32; 6] = [AHB2RSTR, AHB3RSTR, APB3RSTR, APB1HRSTR, AHB2ENR, AHB3ENR];
const _: [u32; 2] = [APB3ENR, APB1HENR];
