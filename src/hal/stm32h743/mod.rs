//! HAL 的 STM32H743 平台实现（**最小适配**：GPIO + I2C + 阻塞延时）。
//!
//! 只在 `arch-armv7m` + `platform-stm32h743` 下编译。本模块是**特权代码**（KI-001）：非特权任务
//! 不能直接用它，只能通过内核提供的受控路径。
//!
//! # 与 F4 适配器的关系
//!
//! 结构与 `hal::stm32f4` 一致（按外设分文件、同样的类型名与 trait 实现），但**不共用代码**：
//! 底层是 `platform::stm32h743`（I2C v2：`TIMINGR` + `ISR/ICR`，不是 F4 的 `CCR/TRISE/SR1/SR2`）。
//!
//! | 类型 | 实现的 trait | 底层 |
//! | --- | --- | --- |
//! | [`GpioOutput`] | `digital::{OutputPin, StatefulOutputPin}` | [`crate::platform::gpio`]（占用 1 个引脚） |
//! | [`GpioInput`] | `digital::InputPin` | [`crate::platform::gpio`]（占用 1 个引脚） |
//! | [`I2c`] | `i2c::I2c<SevenBitAddress>` | [`crate::platform::stm32h743::i2c`]（占用 SCL/SDA 两个引脚） |
//! | [`DwtDelay`] | `delay::DelayNs` | `platform::cycles()`（DWT） |
//!
//! # 当前范围（最小路径，不虚构）
//!
//! 只做了 H743 已经有驱动 + 有实机证据的外设：**GPIO** 与 **I2C**（阶段一/阶段二）。
//! SPI / USART / DMA / EXTI / Timer 的 H743 平台驱动还不存在，因此这里没有对应适配器。
//!
//! # 所有权
//!
//! 句柄都是唯一所有者（`!Copy`/`!Clone`）：构造时占用物理资源（GPIO 引脚 / 外设实例），
//! `Drop` 时释放占用；运行期重复占用会撞上 HAL 的注册表（`hal::pin`）得到 `Err(HalError::Config)`。

mod delay;
mod gpio;
mod i2c;
mod ownership;

pub use delay::DwtDelay;
pub use gpio::{GpioInput, GpioOutput};
pub use i2c::I2c;

use super::HalError;

/// 本适配器的错误码头：平台错误 → [`HalError`]。
fn map_i2c_error(e: crate::platform::stm32h743::i2c::I2cError) -> HalError {
    use crate::platform::stm32h743::i2c::I2cError as E;
    match e {
        E::Pin | E::Speed | E::KernelClock | E::Verify | E::Addr | E::TooLong => HalError::Config,
        E::Timeout => HalError::Timeout,
        E::NoAck => HalError::NoAck,
        E::Bus => HalError::Bus,
    }
}

