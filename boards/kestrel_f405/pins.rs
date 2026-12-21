//! kestrel-f405 板级引脚映射（纯常量，不写寄存器）。
//!
//! 依据：LED/按键来自迁移前用户代码 `user/my_led.rs`（2026-12-21/22 实机运行）；
//! 外设引脚来自 H4–H9 实机验证（`m7.gpio_alt_and_nvic`、`m7.uart_config`、`m7.spi_config`、
//! `m7.i2c_bus_probe`、`m7.hal_stm32f4`）。未验证的连接不在此虚构。

use crate::platform::{Pin, Port};

/// LED1（板上丝印 LED1 / 用户确认）：PB12，低电平点亮。
pub const LED1: Pin = Pin::new(Port::B, 12);
/// LED2：PB13，低电平点亮。
pub const LED2: Pin = Pin::new(Port::B, 13);
/// 按键：PD8，上拉输入，按下读到低电平。
pub const BUTTON: Pin = Pin::new(Port::D, 8);

/// USART1 默认引脚（AF7）。
pub const USART1_TX: Pin = Pin::new(Port::A, 9);
/// USART1 默认引脚（AF7）。
pub const USART1_RX: Pin = Pin::new(Port::A, 10);

/// SPI1 时钟（AF5）。
pub const SPI1_SCK: Pin = Pin::new(Port::A, 5);
/// SPI1 主入从出（AF5）。
pub const SPI1_MISO: Pin = Pin::new(Port::A, 6);
/// SPI1 主出从入（AF5）。
pub const SPI1_MOSI: Pin = Pin::new(Port::A, 7);
/// SPI1 软件片选（普通推挽输出，初始高 = 未选中；`hal::stm32f4::spi_device` 使用）。
pub const SPI1_CS: Pin = Pin::new(Port::A, 4);

/// I2C1 时钟（AF4 开漏 + 上拉）。
pub const I2C1_SCL: Pin = Pin::new(Port::B, 6);
/// I2C1 数据（AF4 开漏 + 上拉）。
pub const I2C1_SDA: Pin = Pin::new(Port::B, 7);

/// 板级引脚表（kestrel-f405 的引脚在编译期固定为上面的常量；此类型仅作资源分组/文档用途）。
#[derive(Clone, Copy)]
pub struct BoardPins;
