//! STM32H743 引脚复用（AF）表 —— 目前只含 I2C（阶段一）；UART/SPI 后续按需补。
//!
//! writer NanoNM（人类）2026-12-25 留的占位；2026-12-26 补齐 I2C 部分。
//!
//! # 依据
//!
//! RM0433 数据手册「Alternate function mapping」表：H743 上 **I2C1/I2C2/I2C3/I2C4 的
//! SCL/SDA 都在 AF4**（除 I2C4 借用 PB6/PB7 时是 AF6）。本文件只列已核实的常见引脚对；
//! [`i2c_pins`] 只做「这组引脚能不能当该实例的 SCL/SDA」的**校验**，不决定用哪一组。

use crate::platform::{Pin, Port};

/// 可用的 I2C 实例（1..4）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum I2c {
    I2c1,
    I2c2,
    I2c3,
    I2c4,
}

const I2C1_PINS: [(Pin, Pin); 2] = [
    (Pin::new(Port::B, 6), Pin::new(Port::B, 7)),
    (Pin::new(Port::B, 8), Pin::new(Port::B, 9)),
];
/// I2C2：(PB10,PB11)、(PF1,PF0)、(PH4,PH5) —— AF4。
const I2C2_PINS: [(Pin, Pin); 3] = [
    (Pin::new(Port::B, 10), Pin::new(Port::B, 11)),
    (Pin::new(Port::F, 1), Pin::new(Port::F, 0)),
    (Pin::new(Port::H, 4), Pin::new(Port::H, 5)),
];
/// I2C3：(PA8,PC9)、(PH7,PH8) —— AF4。
const I2C3_PINS: [(Pin, Pin); 2] = [
    (Pin::new(Port::A, 8), Pin::new(Port::C, 9)),
    (Pin::new(Port::H, 7), Pin::new(Port::H, 8)),
];
/// I2C4：(PB6,PB7)（**AF6**）、(PD12,PD13)、(PF14,PF15)、(PH11,PH12) —— 后三对 AF4。
const I2C4_PINS: [(Pin, Pin); 4] = [
    (Pin::new(Port::B, 6), Pin::new(Port::B, 7)),
    (Pin::new(Port::D, 12), Pin::new(Port::D, 13)),
    (Pin::new(Port::F, 14), Pin::new(Port::F, 15)),
    (Pin::new(Port::H, 11), Pin::new(Port::H, 12)),
];

impl I2c {
    /// 该实例的 SCL/SDA 常用引脚对（`(SCL, SDA)`）；AF 号见 [`af_for_pins`]。
    pub fn pins(self) -> &'static [(Pin, Pin)] {
        match self {
            I2c::I2c1 => &I2C1_PINS,
            I2c::I2c2 => &I2C2_PINS,
            I2c::I2c3 => &I2C3_PINS,
            I2c::I2c4 => &I2C4_PINS,
        }
    }

    /// 通用 AF 号：H743 的 I2C1~I2C4 均为 AF4（I2C4 的 PB6/PB7 为 AF6，见 [`af_for_pins`]）。
    pub fn af(self) -> u8 {
        4
    }
}

/// 给定实例与引脚，返回该组的 AF 号（AF4；I2C4 的 PB6/PB7 为 AF6），不是合法引脚对则 `None`。
pub fn af_for_pins(i2c: I2c, scl: Pin, sda: Pin) -> Option<u8> {
    let listed = i2c.pins().iter().any(|&(s, d)| s == scl && d == sda);
    if !listed {
        return None;
    }
    // I2C4 在 PB6/PB7 上是 AF6（其余都是 AF4）。
    if i2c == I2c::I2c4
        && scl == Pin::new(Port::B, 6)
        && sda == Pin::new(Port::B, 7)
    {
        return Some(6);
    }
    Some(i2c.af())
}

/// 这组引脚能否作为该实例的 SCL/SDA。
pub fn i2c_pins(i2c: I2c, scl: Pin, sda: Pin) -> bool {
    af_for_pins(i2c, scl, sda).is_some()
}
