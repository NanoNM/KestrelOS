//! kestrel-f405 板级外设实例与引脚组织（**单一外设事实来源**，纯描述）。
//!
//! M3-1 规整化后，本文件是"这块板有哪些外设、各用什么实例/引脚、默认配置是什么"的**唯一位置**：
//! 能力不再由 `config.rs` 的 `has_*` 布尔重复表达；AF 号由
//! [`crate::platform::stm32f4::pinmux`] 唯一给出；驱动不得再写死引脚或 AF。
//!
//! 只列出**已有实机证据**的外设；实例枚举来自 `platform::stm32f4`（MCU 侧类型），
//! 引脚来自本板 `pins` 模块，默认配置来自 `platform::config`。Driver/Application 把这里的
//! 描述交给 HAL 适配器完成初始化。

use super::pins;
use crate::platform::Pin;
use crate::platform::config::{I2cConfig, SpiConfig, UartConfig, DEFAULT_I2C_HZ, DEFAULT_UART_BAUD};
use crate::platform::stm32f4::{i2c, spi, uart};

/// 一组 UART 引脚 + 默认配置。
#[derive(Clone, Copy)]
pub struct UartPins {
    /// 使用的 USART 实例。
    pub instance: uart::Instance,
    /// TX。
    pub tx: Pin,
    /// RX。
    pub rx: Pin,
    /// 板级默认配置（应用可覆盖）。
    pub default_cfg: UartConfig,
}

/// 一组 SPI 引脚（含软件片选）+ 默认配置。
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
    /// 板级默认配置（应用可覆盖）。
    pub default_cfg: SpiConfig,
}

/// 一组 I2C 引脚 + 默认配置。
#[derive(Clone, Copy)]
pub struct I2cPins {
    /// 使用的 I2C 实例。
    pub instance: i2c::Instance,
    /// SCL。
    pub scl: Pin,
    /// SDA。
    pub sda: Pin,
    /// 板级默认配置（应用可覆盖）。
    pub default_cfg: I2cConfig,
}

/// 本板可用外设集合。
#[derive(Clone, Copy)]
pub struct BoardPeripherals {
    /// USART1（PA9/PA10）。
    pub usart1: UartPins,
    /// SPI1（PA5/PA6/PA7 + 片选 PA4）。
    pub spi1: SpiPins,
    /// I2C1（PB8/PB7；DPS310 气压计 @0x76 挂在这条总线上，见 `devices.rs`）。
    pub i2c1: I2cPins,
}

/// 板级外设表（实例 + 引脚 + 默认配置的唯一事实来源）。
pub const BOARD_PERIPHERALS: BoardPeripherals = BoardPeripherals {
    usart1: UartPins {
        instance: uart::Instance::Usart1,
        tx: pins::USART1_TX,
        rx: pins::USART1_RX,
        default_cfg: UartConfig::new(DEFAULT_UART_BAUD),
    },
    spi1: SpiPins {
        instance: spi::Instance::Spi1,
        sck: pins::SPI1_SCK,
        miso: pins::SPI1_MISO,
        mosi: pins::SPI1_MOSI,
        cs: pins::SPI1_CS,
        default_cfg: SpiConfig::mode0(4),
    },
    i2c1: I2cPins {
        instance: i2c::Instance::I2c1,
        scl: pins::I2C1_SCL,
        sda: pins::I2C1_SDA,
        default_cfg: I2cConfig::new(DEFAULT_I2C_HZ),
    },
};