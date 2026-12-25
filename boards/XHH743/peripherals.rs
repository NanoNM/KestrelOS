//! XH-H743 板级外设实例与引脚组织（**单一外设事实来源**，纯描述）。
//!
//! 最小路径：本板只描述 **I2C1**（H743 平台目前只有 i2c 的外设驱动；spi/uart 尚未实现，
//! 因此不写进 Board，避免虚构）。实例枚举来自 `platform::stm32h743::i2c`，引脚来自本板
//! `pins` 模块，默认配置来自 `platform::config`。
//!
//! I2C 的 AF 号由 `platform::stm32h743::pinmux` 唯一给出（I2C1 在 PB6/PB7 上是 **AF4**）。

use super::pins;
use crate::platform::Pin;
use crate::platform::config::{I2cConfig, DEFAULT_I2C_HZ};
use crate::platform::stm32h743::i2c;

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

/// 本板可用外设集合（最小路径：只有 I2C1）。
#[derive(Clone, Copy)]
pub struct BoardPeripherals {
    /// I2C1（PB6/PB7；BMP388 气压计 @0x76 挂在这条总线上，见 `devices.rs`）。
    pub i2c1: I2cPins,
}

/// 板级外设表（实例 + 引脚 + 默认配置的唯一事实来源）。
pub const BOARD_PERIPHERALS: BoardPeripherals = BoardPeripherals {
    i2c1: I2cPins {
        instance: i2c::Instance::I2c1,
        scl: pins::I2C1_SCL,
        sda: pins::I2C1_SDA,
        default_cfg: I2cConfig::new(DEFAULT_I2C_HZ),
    },
};
