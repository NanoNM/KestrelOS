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
//! | [`Serial`] | `embedded_io::{Read, Write, ReadReady, WriteReady}` | [`crate::platform::stm32h743::uart`]（占用 TX/RX 两个引脚） |
//! | [`DwtDelay`] | `delay::DelayNs` | `platform::cycles()`（DWT） |
//!
//! # 当前范围（最小路径，不虚构）
//!
//! 有驱动的是 **GPIO**、**I2C**（阶段一/阶段二）与 **USART/UART 轮询**（2026-12-26 新增，
//! **未实机验证**）。外设驱动现已覆盖 GPIO、I2C、USART/UART、SPI、TIM2..TIM5、EXTI、IWDG1、
//! DMA（仅内存到内存）与 Clock；ADC / RTC / PWM 仍未实现。新增外设**全部未实机验证**。
//!
//! # 所有权
//!
//! 句柄都是唯一所有者（`!Copy`/`!Clone`）：构造时占用物理资源（GPIO 引脚 / 外设实例），
//! `Drop` 时释放占用；运行期重复占用会撞上 HAL 的注册表（`hal::pin`）得到 `Err(HalError::Config)`。

mod adc;
mod delay;
mod dma;
/// DMA 安全缓冲区（M1-1：32 字节对齐 + 缓存维护钩子）。
pub mod dma_buffer;
mod gpio;
mod i2c;
mod irq;
mod ownership;
mod pwm;
mod rtc;
mod serial;
mod spi;
mod timer;

pub use delay::DwtDelay;
pub use adc::Adc1;
pub use dma::DmaMem2Mem;
pub use gpio::{GpioInput, GpioOutput};
pub use i2c::I2c;
pub use irq::{exti_clear_pending, ExtiInput, IrqLine};
mod timer_p3;
pub use pwm::{PwmChannel, PWM_MAX_DUTY};
pub use timer_p3::{CaptureChannel, CompareChannel};
mod timer_p3b;
pub use timer_p3b::{EncoderChannel, OnePulseChannel, PwmInputChannel, SyncMaster};
mod timer_irq;
pub use timer_irq::TimerUpdateIrq;
mod timer_dma;
pub use timer_dma::TimerDmaBinding;
pub use serial::Serial;
pub use rtc::Rtc;
pub use spi::{spi_device, Spi, SpiDeviceCs};
pub use timer::{HardwareTimer, Stm32h743Clock};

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

/// 串口平台错误 → [`HalError`]：引脚/帧格式/波特率/回执都归 `Config`（配置不成立），
/// 没有超时类错误（`TEACK/REACK` 未回执同样说明配置/时钟没生效）。
fn map_uart_error(e: crate::platform::stm32h743::uart::UartError) -> HalError {
    use crate::platform::stm32h743::uart::UartError as E;
    match e {
        E::Pin | E::Baud | E::Frame | E::Ack => HalError::Config,
    }
}

