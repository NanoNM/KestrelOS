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

// ---------------------------------------------------------------------------
// TIMER-PWM-FINAL-001 P5：Timer 引脚 AF 表（F405/F407）
//
// 依据：ST **STM32F405xx/STM32F407xx 数据手册 DS8626 Rev 12，Table 9 “Alternate function
// mapping”**（PDF 第 64–66 页，Port A / Port B / Port C），逐行按 AF0..AF15 共 16 列核对。
// 表头（AF 列含义）：
//   AF1 = TIM1/TIM2、AF2 = TIM3/4/5、AF3 = TIM8/9/10/11。
// 只登记**已逐列核对过**且 LQFP64 封装实际引出（ST open pin data
// `STM32F405RGTx.xml`，64 引脚）的引脚；表外一律 `None`（宁缺勿猜）。
//
// | 引脚 | AF | 信号（DS8626 Table 9 原文） |
// | --- | --- | --- |
// | PA0 | 1 / 2 | TIM2_CH1_ETR / TIM5_CH1 |
// | PA1 | 1 / 2 | TIM2_CH2 / TIM5_CH2 |
// | PA2 | 1 / 2 | TIM2_CH3 / TIM5_CH3 |
// | PA3 | 1 / 2 | TIM2_CH4 / TIM5_CH4 |
// | PA6 | 1 / 2 / 3 | TIM1_BKIN / TIM3_CH1 / TIM8_BKIN |
// | PA7 | 1 / 2 / 3 | TIM1_CH1N / TIM3_CH2 / TIM8_CH1N |
// | PA8 | 1 | TIM1_CH1 |
// | PA9 | 1 | TIM1_CH2 |
// | PA10 | 1 | TIM1_CH3 |
// | PA11 | 1 | TIM1_CH4 |
// | PB0 | 1 / 2 / 3 | TIM1_CH2N / TIM3_CH3 / TIM8_CH2N |
// | PB1 | 1 / 2 / 3 | TIM1_CH3N / TIM3_CH4 / TIM8_CH3N |
// | PB6 | 2 | TIM4_CH1 |
// | PB7 | 2 | TIM4_CH2 |
// | PB8 | 2 | TIM4_CH3 |
// | PB9 | 2 | TIM4_CH4 |
// | PB12 | 1 | TIM1_BKIN |
// | PB13 | 1 | TIM1_CH1N |
// | PB14 | 1 / 3 | TIM1_CH2N / TIM8_CH2N |
// | PB15 | 1 / 3 | TIM1_CH3N / TIM8_CH3N |
// | PC6 | 2 / 3 | TIM3_CH1 / TIM8_CH1 |
// | PC7 | 2 / 3 | TIM3_CH2 / TIM8_CH2 |
// | PC8 | 2 / 3 | TIM3_CH3 / TIM8_CH3 |
// | PC9 | 2 / 3 | TIM3_CH4 / TIM8_CH4 |
// ---------------------------------------------------------------------------

/// 定时器实例（与 `platform::stm32f4::timer::Instance` 对应）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tim {
    /// TIM1（高级定时器，APB2）。
    Tim1,
    /// TIM2（32 位通用，APB1）。
    Tim2,
    /// TIM3（通用，APB1）。
    Tim3,
    /// TIM4（通用，APB1）。
    Tim4,
    /// TIM5（32 位通用，APB1）。
    Tim5,
    /// TIM8（高级定时器，APB2）。
    Tim8,
}

/// 通道号（1..=4）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimChannel {
    Ch1,
    Ch2,
    Ch3,
    Ch4,
}

/// `(tim, channel, pin)` 的复用功能号（DS8626 Rev 12 Table 9）；表外 → `None`。
pub fn af_for_tim(inst: Tim, channel: TimChannel, pin: Pin) -> Option<u8> {
    use TimChannel::*;
    match (inst, channel) {
        // AF1：TIM2（PA0..PA3、PA15、PB3、PB10、PB11）
        (Tim::Tim2, Ch1) if is(pin, A, 0) || is(pin, A, 15) => Some(1),
        (Tim::Tim2, Ch2) if is(pin, A, 1) || is(pin, B, 3) => Some(1),
        (Tim::Tim2, Ch3) if is(pin, A, 2) || is(pin, B, 10) => Some(1),
        (Tim::Tim2, Ch4) if is(pin, A, 3) || is(pin, B, 11) => Some(1),
        // AF2：TIM3（PA6/PA7、PB0/PB1、PB4/PB5、PC6..PC9）
        (Tim::Tim3, Ch1) if is(pin, A, 6) || is(pin, B, 4) || is(pin, C, 6) => Some(2),
        (Tim::Tim3, Ch2) if is(pin, A, 7) || is(pin, B, 5) || is(pin, C, 7) => Some(2),
        (Tim::Tim3, Ch3) if is(pin, B, 0) || is(pin, C, 8) => Some(2),
        (Tim::Tim3, Ch4) if is(pin, B, 1) || is(pin, C, 9) => Some(2),
        // AF2：TIM4（PB6..PB9）
        (Tim::Tim4, Ch1) if is(pin, B, 6) => Some(2),
        (Tim::Tim4, Ch2) if is(pin, B, 7) => Some(2),
        (Tim::Tim4, Ch3) if is(pin, B, 8) => Some(2),
        (Tim::Tim4, Ch4) if is(pin, B, 9) => Some(2),
        // AF2：TIM5（PA0..PA3）
        (Tim::Tim5, Ch1) if is(pin, A, 0) => Some(2),
        (Tim::Tim5, Ch2) if is(pin, A, 1) => Some(2),
        (Tim::Tim5, Ch3) if is(pin, A, 2) => Some(2),
        (Tim::Tim5, Ch4) if is(pin, A, 3) => Some(2),
        // AF1：TIM1（PA8..PA11）
        (Tim::Tim1, Ch1) if is(pin, A, 8) => Some(1),
        (Tim::Tim1, Ch2) if is(pin, A, 9) => Some(1),
        (Tim::Tim1, Ch3) if is(pin, A, 10) => Some(1),
        (Tim::Tim1, Ch4) if is(pin, A, 11) => Some(1),
        // AF3：TIM8（PC6..PC9）
        (Tim::Tim8, Ch1) if is(pin, C, 6) => Some(3),
        (Tim::Tim8, Ch2) if is(pin, C, 7) => Some(3),
        (Tim::Tim8, Ch3) if is(pin, C, 8) => Some(3),
        (Tim::Tim8, Ch4) if is(pin, C, 9) => Some(3),
        _ => None,
    }
}

/// 把 `timer::Instance` / `timer::Channel` 映射到 [`Tim`] / [`TimChannel`] 并查表。
pub fn af_for_tim_instance(
    inst: crate::platform::stm32f4::timer::Instance,
    channel: crate::platform::stm32f4::timer::Channel,
    pin: Pin,
) -> Option<u8> {
    use crate::platform::stm32f4::timer::{Channel, Instance};
    let t = match inst {
        Instance::Tim1 => Tim::Tim1,
        Instance::Tim2 => Tim::Tim2,
        Instance::Tim3 => Tim::Tim3,
        Instance::Tim4 => Tim::Tim4,
        Instance::Tim5 => Tim::Tim5,
        Instance::Tim8 => Tim::Tim8,
    };
    let c = match channel {
        Channel::Ch1 => TimChannel::Ch1,
        Channel::Ch2 => TimChannel::Ch2,
        Channel::Ch3 => TimChannel::Ch3,
        Channel::Ch4 => TimChannel::Ch4,
    };
    af_for_tim(t, c, pin)
}

/// 高级定时器的**互补**引脚查表（`CHxN`）；依据同上（DS8626 Rev 12 Table 9）。
///
/// | 引脚 | AF | 信号 |
/// | --- | --- | --- |
/// | PA7 | 1 | TIM1_CH1N |
/// | PB0 | 1 | TIM1_CH2N |
/// | PB1 | 1 | TIM1_CH3N |
/// | PB13 | 1 | TIM1_CH1N |
/// | PB14 | 1 | TIM1_CH2N |
/// | PB15 | 1 | TIM1_CH3N |
/// | PA7 | 3 | TIM8_CH1N |
/// | PB0 | 3 | TIM8_CH2N |
/// | PB1 | 3 | TIM8_CH3N |
/// | PB14 | 3 | TIM8_CH2N |
/// | PB15 | 3 | TIM8_CH3N |
pub fn af_for_tim_complementary(
    inst: crate::platform::stm32f4::timer::Instance,
    channel: crate::platform::stm32f4::timer::Channel,
    pin: Pin,
) -> Option<u8> {
    use crate::platform::stm32f4::timer::{Channel, Instance};
    match (inst, channel) {
        (Instance::Tim1, Channel::Ch1) if is(pin, A, 7) || is(pin, B, 13) => Some(1),
        (Instance::Tim1, Channel::Ch2) if is(pin, B, 0) || is(pin, B, 14) => Some(1),
        (Instance::Tim1, Channel::Ch3) if is(pin, B, 1) || is(pin, B, 15) => Some(1),
        (Instance::Tim8, Channel::Ch1) if is(pin, A, 7) => Some(3),
        (Instance::Tim8, Channel::Ch2) if is(pin, B, 0) || is(pin, B, 14) => Some(3),
        (Instance::Tim8, Channel::Ch3) if is(pin, B, 1) || is(pin, B, 15) => Some(3),
        _ => None,
    }
}

/// 高级定时器的 **Break 输入**引脚查表（`BKIN`）。
///
/// DS8626 Rev 12 Table 9：PA6 = TIM1_BKIN(AF1) / TIM8_BKIN(AF3)，PB12 = TIM1_BKIN(AF1)。
pub fn af_for_tim_break(inst: crate::platform::stm32f4::timer::Instance, pin: Pin) -> Option<u8> {
    use crate::platform::stm32f4::timer::Instance;
    match inst {
        Instance::Tim1 if is(pin, A, 6) || is(pin, B, 12) => Some(1),
        Instance::Tim8 if is(pin, A, 6) => Some(3),
        _ => None,
    }
}
