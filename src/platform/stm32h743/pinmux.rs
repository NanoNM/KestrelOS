//! STM32H743 引脚复用（AF）表 —— I2C（阶段一）+ USART/UART（2026-12-26 补）。
//!
//! writer NanoNM（人类）2026-12-25 留的占位；2026-12-26 补齐 I2C 部分，同日补 USART/UART。
//!
//! # 依据
//!
//! RM0433 数据手册「Alternate function mapping」表：H743 上 **I2C1/I2C2/I2C3/I2C4 的
//! SCL/SDA 都在 AF4**（除 I2C4 借用 PB6/PB7 时是 AF6）。USART1/2/3/6、UART7 的 TX/RX 是
//! **AF7**（USART1 的 PB14/PB15 例外，是 AF4）；UART4/5/8 是 **AF8**。
//! 本文件只列已核实的常见引脚对；[`i2c_pins`]/[`usart_pins`] 只做「这组引脚能不能当该实例的
//! SCL/SDA（TX/RX）」的**校验**，不决定用哪一组。
//!
//! **未实机验证**：AF 号来自 RM0433 表（不是实测）；实机能否收发取决于板级接线。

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

// ---------------------------------------------------------------------------
// USART / UART（异步模式，TX/RX 两根线）
// ---------------------------------------------------------------------------

/// 串口实例（与 `platform::stm32h743::uart::Instance` 对应）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Usart {
    /// USART1（TX ∈ PA9/PB14，RX ∈ PA10/PB15）。
    Usart1,
    /// USART2（TX ∈ PA2/PD5，RX ∈ PA3/PD6）。
    Usart2,
    /// USART3（TX ∈ PB10/PD8/PC10，RX ∈ PB11/PD9/PC11）。
    Usart3,
    /// UART4（TX ∈ PA0/PC10，RX ∈ PA1/PC11）—— AF8。
    Uart4,
    /// UART5（TX = PC12，RX = PD2）—— AF8。
    Uart5,
    /// USART6（TX ∈ PC6/PG14，RX ∈ PC7/PG9）。
    Usart6,
    /// UART7（TX ∈ PE8/PF7，RX ∈ PE7/PF6）。
    Uart7,
    /// UART8（TX ∈ PE1，RX ∈ PE0）—— AF8。
    Uart8,
}

#[inline]
fn is(pin: Pin, port: Port, number: u8) -> bool {
    pin.port == port && pin.number == number
}

/// `(tx, rx)` 是否是该实例的合法 TX/RX 复用引脚（RM0433 AF 表）。
pub fn usart_pins(usart: Usart, tx: Pin, rx: Pin) -> bool {
    let (tx_ok, rx_ok) = match usart {
        Usart::Usart1 => (
            is(tx, Port::A, 9) || is(tx, Port::B, 14),
            is(rx, Port::A, 10) || is(rx, Port::B, 15),
        ),
        Usart::Usart2 => (
            is(tx, Port::A, 2) || is(tx, Port::D, 5),
            is(rx, Port::A, 3) || is(rx, Port::D, 6),
        ),
        Usart::Usart3 => (
            is(tx, Port::B, 10) || is(tx, Port::D, 8) || is(tx, Port::C, 10),
            is(rx, Port::B, 11) || is(rx, Port::D, 9) || is(rx, Port::C, 11),
        ),
        Usart::Uart4 => (
            is(tx, Port::A, 0) || is(tx, Port::C, 10),
            is(rx, Port::A, 1) || is(rx, Port::C, 11),
        ),
        Usart::Uart5 => (is(tx, Port::C, 12), is(rx, Port::D, 2)),
        Usart::Usart6 => (
            is(tx, Port::C, 6) || is(tx, Port::G, 14),
            is(rx, Port::C, 7) || is(rx, Port::G, 9),
        ),
        Usart::Uart7 => (
            is(tx, Port::E, 8) || is(tx, Port::F, 7),
            is(rx, Port::E, 7) || is(rx, Port::F, 6),
        ),
        Usart::Uart8 => (is(tx, Port::E, 1), is(rx, Port::E, 0)),
    };
    tx_ok && rx_ok
}

/// USART/UART 的复用功能号：USART1 的 PB14/PB15 是 **AF4**（其余 USART1 引脚 AF7）；
/// USART2/3/6 与 UART7 为 AF7；UART4/5/8 为 AF8。引脚不属于该实例 → `None`。
pub fn af_for_usart(usart: Usart, tx: Pin, rx: Pin) -> Option<u8> {
    if !usart_pins(usart, tx, rx) {
        return None;
    }
    Some(match usart {
        Usart::Usart1 => {
            if is(tx, Port::B, 14) || is(rx, Port::B, 15) {
                4
            } else {
                7
            }
        }
        Usart::Usart2 | Usart::Usart3 | Usart::Usart6 | Usart::Uart7 => 7,
        Usart::Uart4 | Usart::Uart5 | Usart::Uart8 => 8,
    })
}

// ---------------------------------------------------------------------------
// SPI（主机，模式 0–3）
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// TIM（定时器通道引脚）—— 按**引脚**核对 AF，不按实例推断
// ---------------------------------------------------------------------------

/// 定时器实例（与 `platform::stm32h743::timer::Instance` 的通道用途相关的子集）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tim {
    /// TIM1（高级定时器）。
    Tim1,
    Tim2,
    Tim5,
    Tim15,
}

/// 通道号（1..=4）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimChannel {
    Ch1,
    Ch2,
    Ch3,
    Ch4,
}

/// `(tim, channel, pin)` 的复用功能号；不在已核对表里 → `None`。
///
/// 依据：ST **STM32H743 数据手册（DS12110）AF 表第 89 页**逐行核对（每行 AF0..AF15 共 16 列）：
///
/// | 引脚 | AF | 信号 |
/// | --- | --- | --- |
/// | PA0 | 1 | TIM2_CH1 / TIM2_ETR |
/// | PA1 | 1 | TIM2_CH2 |
/// | PA2 | 1 | TIM2_CH3 |
/// | **PA3** | **1** | **TIM2_CH4**（首个实机 PWM 引脚，设计书 §八） |
/// | PA3 | 2 | TIM5_CH4 |
/// | PA3 | 4 | TIM15_CH2 |
///
/// **未列入的引脚一律返回 `None`**（宁缺勿猜）：后续每加一个引脚都要按同一页表核对后再登记。
pub fn af_for_tim(inst: Tim, channel: TimChannel, pin: Pin) -> Option<u8> {
    use TimChannel::*;
    match (inst, channel) {
        (Tim::Tim2, Ch1) if is(pin, Port::A, 0) => Some(1),
        (Tim::Tim2, Ch2) if is(pin, Port::A, 1) => Some(1),
        (Tim::Tim2, Ch3) if is(pin, Port::A, 2) => Some(1),
        (Tim::Tim2, Ch4) if is(pin, Port::A, 3) => Some(1),
        (Tim::Tim5, Ch1) if is(pin, Port::A, 0) => Some(2),
        (Tim::Tim5, Ch2) if is(pin, Port::A, 1) => Some(2),
        (Tim::Tim5, Ch4) if is(pin, Port::A, 3) => Some(2),
        (Tim::Tim15, Ch2) if is(pin, Port::A, 3) => Some(4),
        // TIM1（高级）：PA8 = TIM1_CH1 / AF1（H743 数据手册 AF 表第 89 页）。
        (Tim::Tim1, Ch1) if is(pin, Port::A, 8) => Some(1),
        (Tim::Tim1, Ch2) if is(pin, Port::A, 9) => Some(1),
        (Tim::Tim1, Ch3) if is(pin, Port::A, 10) => Some(1),
        (Tim::Tim1, Ch4) if is(pin, Port::A, 11) => Some(1),
        _ => None,
    }
}

/// 把 `timer::Instance` / `timer::Channel` 映射到本模块的 [`Tim`] / [`TimChannel`] 并查表。
///
/// 只覆盖已核对过的实例（TIM2/TIM5/TIM15 的部分通道）；其它实例返回 `None`。
pub fn af_for_tim_instance(
    inst: crate::platform::stm32h743::timer::Instance,
    channel: crate::platform::stm32h743::timer::Channel,
    pin: Pin,
) -> Option<u8> {
    use crate::platform::stm32h743::timer::{Channel, Instance};
    let t = match inst {
        Instance::Tim2 => Tim::Tim2,
        Instance::Tim5 => Tim::Tim5,
        Instance::Tim1 => Tim::Tim1,
        _ => return None,
    };
    let c = match channel {
        Channel::Ch1 => TimChannel::Ch1,
        Channel::Ch2 => TimChannel::Ch2,
        Channel::Ch3 => TimChannel::Ch3,
        Channel::Ch4 => TimChannel::Ch4,
    };
    af_for_tim(t, c, pin)
}

/// 高级定时器的**互补**引脚查表（`CHxN`）。
///
/// 只登记已按数据手册 AF 表逐列核对过的：TIM1_CH1N ∈ PA7 = AF1（第 89 页）。
/// 表外引脚一律 `None`（宁缺势猜）。
pub fn af_for_tim_complementary(
    inst: crate::platform::stm32h743::timer::Instance,
    channel: crate::platform::stm32h743::timer::Channel,
    pin: Pin,
) -> Option<u8> {
    use crate::platform::stm32h743::timer::{Channel, Instance};
    match (inst, channel) {
        (Instance::Tim1, Channel::Ch1) if is(pin, Port::A, 7) => Some(1),
        _ => None,
    }
}

/// 高级定时器的 **Break 输入**引脚查表（`BKIN`）。
///
/// 只登记已按数据手册 AF 表第 89 页核对过的：TIM1_BKIN ∈ PA6 = AF1。
pub fn af_for_tim_break(
    inst: crate::platform::stm32h743::timer::Instance,
    pin: Pin,
) -> Option<u8> {
    use crate::platform::stm32h743::timer::Instance;
    match inst {
        Instance::Tim1 if is(pin, Port::A, 6) => Some(1),
        _ => None,
    }
}

/// SPI 实例（与 `platform::stm32h743::spi::Instance` 对应）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spi {
    Spi1,
    Spi2,
    Spi3,
    /// SPI4（SCK ∈ PE2/PE12，MISO ∈ PE5/PE13，MOSI ∈ PE6/PE14）—— AF5。
    Spi4,
    /// SPI5（SCK ∈ PF7/PH6，MISO ∈ PF8/PH7，MOSI ∈ PF9）—— AF5。
    Spi5,
    /// SPI6（SCK = PG13，MISO = PG12，MOSI = PG14）—— AF5。
    Spi6,
}

/// `(sck, miso, mosi)` 是否是该 SPI 实例的合法复用引脚（RM0433 AF 表）。
///
/// `miso` 必须是 MISO 或 `sck`/`mosi` 中的某个引脚？——**不支持**半双工/单线组合：
/// 三个引脚都必须属于该实例的合法集合（收不到数据的 SPI 无法用于 NOR 读回）。
pub fn spi_pins(spi: Spi, sck: Pin, miso: Pin, mosi: Pin) -> bool {
    let (sck_ok, miso_ok, mosi_ok) = match spi {
        Spi::Spi1 => (
            is(sck, Port::A, 5) || is(sck, Port::B, 3),
            is(miso, Port::A, 6) || is(miso, Port::B, 4),
            is(mosi, Port::A, 7) || is(mosi, Port::B, 5),
        ),
        Spi::Spi2 => (
            is(sck, Port::B, 13) || is(sck, Port::B, 10),
            is(miso, Port::B, 14) || is(miso, Port::C, 2),
            is(mosi, Port::B, 15) || is(mosi, Port::C, 3),
        ),
        Spi::Spi3 => (
            is(sck, Port::B, 3) || is(sck, Port::C, 10),
            is(miso, Port::B, 4) || is(miso, Port::C, 11),
            // PB2 也是 SPI3_MOSI（AF6）：由 ST STM32_open_pin_data 的
            // `mcu/STM32H743IITx.xml` 核对（该 XML 的 PB2 只列出 SPI3_MOSI 一个 SPI 信号），
            // 2026-12-26 板上 W25N01GV 就接在 PB2，实机读 JEDEC ID 通过。
            is(mosi, Port::B, 2) || is(mosi, Port::B, 5) || is(mosi, Port::C, 12),
        ),
        Spi::Spi4 => (
            is(sck, Port::E, 2) || is(sck, Port::E, 12),
            is(miso, Port::E, 5) || is(miso, Port::E, 13),
            is(mosi, Port::E, 6) || is(mosi, Port::E, 14),
        ),
        Spi::Spi5 => (
            is(sck, Port::F, 7) || is(sck, Port::H, 6),
            is(miso, Port::F, 8) || is(miso, Port::H, 7),
            is(mosi, Port::F, 9),
        ),
        Spi::Spi6 => (
            is(sck, Port::G, 13),
            is(miso, Port::G, 12),
            is(mosi, Port::G, 14),
        ),
    };
    sck_ok && miso_ok && mosi_ok
}

/// SPI 的复用功能号 —— **每个引脚单独给**（`(sck, miso, mosi)`）。
///
/// # 为什么不是「每个实例一个 AF」
///
/// 2026-12-26 接 W25N01GV（SPI3：PC10/PC11/PB2）时实测：三个引脚**不是同一个 AF**。
/// 依据 ST 的 `STM32H743` 数据手册复用表（AF0..AF15 每行 16 列）与 ST HAL
/// `stm32h7xx_hal_gpio_ex.h`（该头同时定义 `GPIO_AF5_SPI3` / `GPIO_AF6_SPI3` / `GPIO_AF7_SPI3`）：
///
/// | SPI3 信号 | 引脚 | AF |
/// | --- | --- | --- |
/// | SCK | PB3 / PC10 | 6 |
/// | MISO | PB4 / PC11 | 6 |
/// | MOSI | **PB2 / PB5** | **7** |
/// | MOSI | PC12 | 6 |
///
/// 实机证据：按 AF6 配 PB2 时芯片完全不应答（JEDEC ID 读回 `FF FF FF`）；把 PB2 改成 AF7 后
/// 立刻读到 `EF AA 21`。所以对 SPI3 的 MOSI **必须按引脚区分**。SPI1/2/4/5/6 目前仍按 AF5
/// 处理（没有实机验证过其它实例，标 `NOT VERIFIED`）。
///
/// `(sck, miso, mosi)` 不属于该实例 → `None`。
pub fn af_for_spi(spi: Spi, sck: Pin, miso: Pin, mosi: Pin) -> Option<(u8, u8, u8)> {
    if !spi_pins(spi, sck, miso, mosi) {
        return None;
    }
    Some(match spi {
        Spi::Spi3 => {
            let sck_af = 6;
            let miso_af = 6;
            let mosi_af = if is(mosi, Port::B, 2) || is(mosi, Port::B, 5) {
                7
            } else {
                6
            };
            (sck_af, miso_af, mosi_af)
        }
        _ => (5, 5, 5),
    })
}
