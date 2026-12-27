//! HAL 的 STM32F4 平台实现（把 H4–H9 的寄存器驱动包成 `embedded-hal` / 自研 trait）。
//!
//! 只在 `arch-armv7m` + STM32F4 平台下编译。本模块是**特权代码**（KI-001）：非特权任务不能直接
//! 用它，只能通过内核提供的受控路径。
//!
//! # 所有权（M1.2）
//!
//! 本模块的句柄都是**唯一所有者**：`!Copy`/`!Clone`，构造时占用物理资源（GPIO 引脚 / 外设引脚 /
//! DMA stream / IRQ 线），`Drop` 时释放占用。因此"同一资源被两个所有者持有"在类型层就写不出来；
//! 绕过类型层直接构造的误用会撞上运行期注册表（[`super::pin::PinClaim`]、[`super::dma::StreamClaim`]、
//! [`super::irq::Claim`]）而得到 `Err(HalError::Config)`。详见
//! `docs/architecture/m1-2-ownership-design.md`。
//!
//! | 类型 | 实现的 trait | 底层 |
//! | --- | --- | --- |
//! | [`GpioOutput`] | `digital::{OutputPin, StatefulOutputPin}` | [`crate::platform::gpio`]（占用 1 个引脚） |
//! | [`GpioInput`] | `digital::InputPin` | [`crate::platform::gpio`]（占用 1 个引脚） |
//! | [`Spi`] | `spi::SpiBus<u8>` | `platform::stm32f4::spi`（H7，占用 SCK/MISO/MOSI 三个引脚） |
//! | [`SpiDeviceCs`]（[`spi_device`]） | `spi::SpiDevice<u8>`（总线 + [`GpioOutput`] 片选 + `DwtDelay`） | `hal::spi::CsSpiDevice` 组合（总线独占） |
//! | [`I2c`] | `i2c::I2c<SevenBitAddress>` | `platform::stm32f4::i2c`（H8，占用 SCL/SDA 两个引脚） |
//! | [`Serial`] | [`super::serial::{Read, Write}`] | `platform::stm32f4::uart`（H6，占用 TX/RX 两个引脚） |
//! | [`DwtDelay`] | `delay::DelayNs` | `platform::cycles()`（DWT） |
//! | [`DmaMem2Mem`] | [`super::dma::MemCopy`] | `platform::stm32f4::dma`（H9，仅 DMA2 MEM2MEM，占用 1 个 stream） |
//! | [`IrqLine`] | （无 trait；`Claim` 占用 + NVIC 操作） | [`crate::arch::armv7m::nvic`]（H5，占用 1 条 IRQ 线） |

//! # 文件组织（2026-12-26 拆分）
//!
//! 本适配层按外设拆成子模块（与 `src/platform/stm32f4/` 同构）：`ownership`（所有权簿记）、
//! `gpio`、`spi`、`i2c`、`serial`、`delay`、`dma`、`irq`、`exti`、`timer`、`clock`。
//! 公开路径不变（仍从 `hal::stm32f4::*` 取）。

mod clock;
mod adc;
mod delay;
mod dma;
mod exti;
mod gpio;
mod i2c;
mod irq;
mod ownership;
mod pwm;
mod rtc;
mod serial;
mod spi;
mod timer;

pub use clock::Stm32f4Clock;
pub use adc::Adc1;
pub use delay::DwtDelay;
pub use dma::DmaMem2Mem;
pub use exti::{exti_clear_pending, ExtiInput};
pub use gpio::{GpioInput, GpioOutput};
pub use i2c::I2c;
pub use irq::IrqLine;
mod timer_p3;
pub use pwm::{PwmChannel, PWM_MAX_DUTY};
pub use timer_p3::{CaptureChannel, CompareChannel};
mod timer_p3b;
pub use timer_p3b::{EncoderChannel, OnePulseChannel, PwmInputChannel, SyncMaster};
mod timer_irq;
pub use timer_irq::TimerUpdateIrq;
pub use serial::{Serial, UART_RX_RING_CAP, UART_TX_RING_CAP};
pub use rtc::Rtc;
pub use spi::{spi_device, Spi, SpiDeviceCs};
pub use timer::HardwareTimer;
