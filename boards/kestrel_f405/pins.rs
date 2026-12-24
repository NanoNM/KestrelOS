//! kestrel-f405 板级引脚映射（纯常量，不写寄存器）。
//!
//! 依据：LED/按键来自迁移前用户代码 `user/my_led.rs`（2026-12-21/22 实机运行；该示例已于 2026-12-24 删除，引脚事实不变）；
//! 外设引脚来自 H4–H9 实机验证（`m7.gpio_alt_and_nvic`、`m7.uart_config`、`m7.spi_config`、
//! `m7.i2c_bus_probe`、`m7.hal_stm32f4`）。未验证的连接不在此虚构。
//!
//! **M3-4-D 修正**：I2C1 的 SCL 由 PB6 改为 **PB8**。依据是用户确认的板级硬件事实（DPS310 气压计
//! 接在 I2C1：SCL=PB8、SDA=PB7、SDO 10 kΩ 下拉 → 7 位地址 0x76，见
//! `docs/architecture/m3-4-d-dps310-audit.md` §1）。PB8+PB7 同为 AF4 合法组合
//! （`platform::stm32f4::pinmux::i2c_pins`），与旧记录 PB6 不冲突：PB6/PB7 也仍是合法组合，
//! 只是**这块板实际走 PB8**。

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

/// I2C1 时钟（AF4 开漏 + 上拉）：**PB8**（用户确认的板级接线，DPS310 气压计）。
pub const I2C1_SCL: Pin = Pin::new(Port::B, 8);
/// I2C1 数据（AF4 开漏 + 上拉）：PB7。
pub const I2C1_SDA: Pin = Pin::new(Port::B, 7);
