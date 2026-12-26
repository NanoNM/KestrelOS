//! XH-H743 板级引脚映射（纯常量，不写寄存器）。
//!
//! 依据：I2C1 的引脚 = **PB6 (SCL) / PB7 (SDA)**（AF4，开漏 + 上拉）——2026-12-26 实机自测
//! `m7h.i2c_config` + `m7h.i2c_transfer` 通过（`docs/architecture/stm32h743-i2c-phase1.md`）。
//! 最小路径下本板只描述 I2C1；未验证的连接不在此虚构。

use crate::platform::{Pin, Port};

/// I2C1 时钟（AF4 开漏 + 上拉）：**PB6**（用户确认的板级接线）。
pub const I2C1_SCL: Pin = Pin::new(Port::B, 6);
/// I2C1 数据（AF4 开漏 + 上拉）：**PB7**。
pub const I2C1_SDA: Pin = Pin::new(Port::B, 7);

// ---------------------------------------------------------------------------
// SPI3 + W25N01GV（SPI NAND，2026-12-26 用户声明的板级接线）
// ---------------------------------------------------------------------------
//
// 四个 SPI3 引脚都在 RM0433 的 SPI3 复用集合里（AF6），核对来源：ST 的
// `STM32_open_pin_data/mcu/STM32H743IITx.xml`（PC10=SPI3_SCK、PC11=SPI3_MISO、
// PB2=SPI3_MOSI、PA15=SPI3_NSS）。PA15 走**软件片选**（GPIO 输出），不用硬件 NSS。

/// SPI3 时钟（AF6）：**PC10**。
pub const SPI3_SCK: Pin = Pin::new(Port::C, 10);
/// SPI3 数据入（AF6）：**PC11**。
pub const SPI3_MISO: Pin = Pin::new(Port::C, 11);
/// SPI3 数据出（AF6）：**PB2**（注意：PB2 在 RM0433 的 SPI3 复用表里，之前 H7 pinmux 漏了它，已补）。
pub const SPI3_MOSI: Pin = Pin::new(Port::B, 2);
/// SPI3 软件片选（普通 GPIO 输出，低有效）：**PA15**（复位后是 JTDI，SWD 调试不受影响）。
pub const SPI3_CS: Pin = Pin::new(Port::A, 15);
