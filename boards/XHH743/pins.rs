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
