//! kestrel-f405 板级外设实例与引脚组织（纯描述）。
//!
//! 只列出**已有实机证据**的外设；实例枚举来自 `platform::stm32f4`（MCU 侧的类型），
//! 引脚来自本板 `pins` 模块。Driver/Application 把这里的描述交给 HAL 适配器完成初始化。

use super::pins;
use crate::platform::Pin;
use crate::platform::stm32f4::{i2c, spi, uart};

/// 一组 UART 引脚。
#[derive(Clone, Copy)]
pub struct UartPins {
    /// 使用的 USART 实例。
    pub instance: uart::Instance,
    /// TX。
    pub tx: Pin,
    /// RX。
    pub rx: Pin,
}

/// 一组 SPI 引脚（含软件片选）。
#[derive(Clone, Copy)]
pub struct SpiPins {
    /// 使用的 SPI 实例。
    pub instance: spi::Instance,
    /// SCK。
    pub sck: Pin,
    /// MISO。
    pub miso: Pin,
    /// MOSI。
    pub mosi: Pin,
    /// 软件片选引脚（低有效）。
    pub cs: Pin,
}

/// 一组 I2C 引脚。
#[derive(Clone, Copy)]
pub struct I2cPins {
    /// 使用的 I2C 实例。
    pub instance: i2c::Instance,
    /// SCL。
    pub scl: Pin,
    /// SDA。
    pub sda: Pin,
}

/// 本板可用外设集合。
#[derive(Clone, Copy)]
pub struct BoardPeripherals {
    /// USART1（PA9/PA10）。
    pub usart1: UartPins,
    /// SPI1（PA5/PA6/PA7 + 片选 PA4）。
    pub spi1: SpiPins,
    /// I2C1（PB6/PB7）。
    pub i2c1: I2cPins,
}

/// 板级外设表。
pub const BOARD_PERIPHERALS: BoardPeripherals = BoardPeripherals {
    usart1: UartPins {
        instance: uart::Instance::Usart1,
        tx: pins::USART1_TX,
        rx: pins::USART1_RX,
    },
    spi1: SpiPins {
        instance: spi::Instance::Spi1,
        sck: pins::SPI1_SCK,
        miso: pins::SPI1_MISO,
        mosi: pins::SPI1_MOSI,
        cs: pins::SPI1_CS,
    },
    i2c1: I2cPins {
        instance: i2c::Instance::I2c1,
        scl: pins::I2C1_SCL,
        sda: pins::I2C1_SDA,
    },
};
