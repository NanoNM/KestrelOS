//! M2-02：外设引脚复用合法性表（PinMux / AF）—— 只接受数据手册确认的 `(实例, 引脚)` 组合。
//!
//! # 为什么需要
//!
//! `platform::gpio::init_alt(pin, af, …)` 是底层原语：它只校验 `af <= 15` 并把 AF 字段写进
//! `AFRL/AFRH`，**不会**知道该引脚是否真的连到那个外设（RM0090 Table 9 的复用功能映射）。
//! 基线驱动直接在任意引脚上写 AF 号，写错时外设"初始化成功"却永远不动 —— HAL 抽象把
//! 芯片限制藏了起来。本表让各驱动 `init` 在不合法时返回 `Pin` 错误（HAL 映射为 `Config`）。
//!
//! # 范围（如实）
//!
//! 只收录 STM32F405/F407（同属 RM0090，LQFP64 封装常见引脚）**本仓库驱动实际使用 AF 号**的组合：
//! USART1..3 用 AF7；SPI1..3 用 AF5；I2C1..3 用 AF4。未收录的实例/引脚一律返回 `false`（拒绝），
//! 而不是猜测。`gpio::init_alt` 仍是平台底层原语（自测 `m7.gpio_alt_and_nvic` 直接使用它，
//! 可写任意 AF 做寄存器读回，不受本表约束）。

use crate::platform::Pin;

#[inline]
fn is(pin: Pin, port: u8, number: u8) -> bool {
    pin.port.index() as u8 == port && pin.number == number
}

const A: u8 = 0;
const B: u8 = 1;
const C: u8 = 2;
const D: u8 = 3;

/// USART 实例（与 `platform::stm32f4::uart::Instance` 对应）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Usart {
    /// USART1（TX ∈ PA9/PB6，RX ∈ PA10/PB7）。
    Usart1,
    /// USART2（TX ∈ PA2/PD5，RX ∈ PA3/PD6）。
    Usart2,
    /// USART3（TX ∈ PB10/PC10/PD8，RX ∈ PB11/PC11/PD9）。
    Usart3,
}

/// SPI 实例。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spi {
    /// SPI1（SCK ∈ PA5/PB3，MISO ∈ PA6/PB4，MOSI ∈ PA7/PB5）。
    Spi1,
    /// SPI2（SCK ∈ PB13/PB10，MISO ∈ PB14/PC2，MOSI ∈ PB15/PC3）。
    Spi2,
    /// SPI3（SCK ∈ PB3/PC10，MISO ∈ PB4/PC11，MOSI ∈ PB5/PC12）。
    Spi3,
}

/// I2C 实例。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum I2c {
    /// I2C1（SCL ∈ PB6/PB8，SDA ∈ PB7/PB9）。
    I2c1,
    /// I2C2（SCL = PB10，SDA = PB11）。
    I2c2,
    /// I2C3（SCL = PA8，SDA = PC9）。
    I2c3,
}

/// `(tx, rx)` 是否是该 USART 实例的合法 TX/RX 复用引脚（AF7）。
pub fn usart_pins(inst: Usart, tx: Pin, rx: Pin) -> bool {
    let (tx_ok, rx_ok) = match inst {
        Usart::Usart1 => (is(tx, A, 9) || is(tx, B, 6), is(rx, A, 10) || is(rx, B, 7)),
        Usart::Usart2 => (is(tx, A, 2) || is(tx, D, 5), is(rx, A, 3) || is(rx, D, 6)),
        Usart::Usart3 => (
            is(tx, B, 10) || is(tx, C, 10) || is(tx, D, 8),
            is(rx, B, 11) || is(rx, C, 11) || is(rx, D, 9),
        ),
    };
    tx_ok && rx_ok
}

/// `(sck, miso, mosi)` 是否是该 SPI 实例的合法复用引脚（AF5）。
pub fn spi_pins(inst: Spi, sck: Pin, miso: Pin, mosi: Pin) -> bool {
    match inst {
        Spi::Spi1 => {
            (is(sck, A, 5) || is(sck, B, 3))
                && (is(miso, A, 6) || is(miso, B, 4))
                && (is(mosi, A, 7) || is(mosi, B, 5))
        }
        Spi::Spi2 => {
            (is(sck, B, 13) || is(sck, B, 10))
                && (is(miso, B, 14) || is(miso, C, 2))
                && (is(mosi, B, 15) || is(mosi, C, 3))
        }
        Spi::Spi3 => {
            (is(sck, B, 3) || is(sck, C, 10))
                && (is(miso, B, 4) || is(miso, C, 11))
                && (is(mosi, B, 5) || is(mosi, C, 12))
        }
    }
}

/// `(scl, sda)` 是否是该 I2C 实例的合法复用引脚（AF4，开漏）。
pub fn i2c_pins(inst: I2c, scl: Pin, sda: Pin) -> bool {
    match inst {
        I2c::I2c1 => (is(scl, B, 6) || is(scl, B, 8)) && (is(sda, B, 7) || is(sda, B, 9)),
        I2c::I2c2 => is(scl, B, 10) && is(sda, B, 11),
        I2c::I2c3 => is(scl, A, 8) && is(sda, C, 9),
    }
}

// ---------------------------------------------------------------------------
// M3-1：AF 号的**唯一来源**。
//
// 以前 `uart.rs` 写死 `init_alt(..., 7, ...)`、`spi.rs` 写死 5、`i2c.rs` 写死 4，
// 与上面合法性表的注释重复。现在驱动一律调用下面的函数，改 AF 只需改这里一处。
// ---------------------------------------------------------------------------

/// USART 的复用功能号（RM0090：AF7）。
pub const fn af_for_usart(_inst: Usart) -> u8 {
    7
}

/// SPI 的复用功能号（RM0090：AF5）。
pub const fn af_for_spi(_inst: Spi) -> u8 {
    5
}

/// I2C 的复用功能号（RM0090：AF4）。
pub const fn af_for_i2c(_inst: I2c) -> u8 {
    4
}
