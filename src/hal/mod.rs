//! HAL 门面层（阶段 2，**选型 A**：`embedded-hal` 1.0 trait + 本仓库平台实现 + QEMU/主机 mock）。
//!
//! # 分层约定
//!
//! - **内核与架构层不得依赖本模块**：`src/kernel/`、`src/arch/` 里不允许出现 `hal::` 或
//!   `embedded_hal`（`./run.sh --check` 会检查）。内核只认自己的 `platform` 门面与 `arch` 端口。
//! - 本模块**只依赖 trait 定义**（`embedded-hal` 1.0 的 `digital`/`spi`/`i2c`/`delay`），不出现
//!   任何寄存器地址；具体芯片的实现放在子模块（目前只有 [`stm32f4`]，仅 STM32F4 平台编译）。
//! - HAL 实现属于**特权代码**（KI-001）：非特权应用只能通过系统调用/受控门面间接使用外设。
//!
//! # `embedded-hal` 1.0 覆盖与缺口
//!
//! | 能力 | 来源 |
//! | --- | --- |
//! | GPIO 输出/输入/翻转 | `embedded_hal::digital::{OutputPin, StatefulOutputPin, InputPin}` |
//! | SPI 主机总线 | `embedded_hal::spi::SpiBus<u8>` |
//! | SPI 带片选设备 | `embedded_hal::spi::SpiDevice<u8>`，由 [`CsSpiDevice`]（总线 + `OutputPin` 片选 + `DelayNs`）组合实现 |
//! | I2C 主机（7 位地址） | `embedded_hal::i2c::I2c<SevenBitAddress>` |
//! | 阻塞延时 | `embedded_hal::delay::DelayNs` |
//! | 串口收发 | **1.0 已移除 serial 模块** → 本模块自研 [`serial::{Read, Write}`]（与 embedded-io 同形） |
//! | DMA 内存拷贝 | 标准无 DMA trait → 自研 [`dma::MemCopy`] |
//! | 中断控制器 | 标准无 IRQ trait → 自研 [`irq::Controller`]（仅 mock 测试桩实现；实机见 [`stm32f4::IrqLine`]） |
//!
//! # 资源所有权（M1.2）
//!
//! 本模块的句柄都是唯一所有者（`!Copy`/`!Clone`），构造时经 [`pin`]/[`dma`]/[`irq`] 的占用登记表
//! 占用物理资源，`Drop` 释放；[`spi::SharedSpiBus`]/[`i2c::SharedI2c`] 用 [`lock::BusLock`]
//! 提供"整段事务互斥"的共享总线。规则与边界见 `docs/architecture/m1-2-ownership-design.md`。
//!
//! # 用法（面向驱动无关代码）
//!
//! ```ignore
//! use hal::{SpiBus, SpiErrorType};
//! // 不关心背后是 STM32F4 寄存器实现还是 mock：只依赖 trait。
//! fn send_cmd<B: SpiBus<u8>>(bus: &mut B, cmd: &[u8]) -> Result<(), B::Error> {
//!     bus.write(cmd)?;
//!     bus.flush()
//! }
//! ```
//! 自测断言：`hal.mock_traits`（双 ISA，mock 驱动无关代码）与 `m7.hal_stm32f4`（实机绑定）。

#![allow(dead_code)]

pub use embedded_hal::delay::DelayNs;
pub use embedded_hal::digital::{
    Error as DigitalError, ErrorKind as DigitalErrorKind, ErrorType as DigitalErrorType, InputPin,
    OutputPin, PinState, StatefulOutputPin,
};
pub use embedded_hal::i2c::{
    Error as I2cErrorTrait, ErrorKind as I2cErrorKind, ErrorType as I2cErrorType, I2c,
    NoAcknowledgeSource, Operation as I2cOperation, SevenBitAddress,
};
pub use embedded_hal::spi::{
    Error as SpiErrorTrait, ErrorKind as SpiErrorKind, ErrorType as SpiErrorType,
    Operation as SpiOperation, SpiBus, SpiDevice,
};

pub mod block;
/// KestrelOS PWM 扩展接口（极性/对齐/共享周期冲突规则）。
pub mod pwm;
pub mod bus;
pub mod clock;
pub mod delay;
pub mod dma;
pub mod i2c;
pub mod irq;
pub mod lock;
pub mod mock;
pub mod ownership;
pub mod pin;
pub mod reclaim;
pub mod serial;
pub mod slot;
pub mod spi;
pub mod timer;
pub use bus::RecoverableBus;
pub use i2c::{I2cTarget, SharedI2c};
pub use slot::SharedSlot;
pub use spi::{CsSpiDevice, CsStats, SharedSpiBus, SharedSpiDevice};

/// M3-3：统一的等待语义入口（有界自旋 vs 任务阻塞，见 [`block`]）。
pub use block::{wait_until, wait_until_timed, WaitMode, SPIN_LIMIT_DEFAULT};

/// M3-1：统一的外设配置入口。
///
/// 配置结构的唯一实现在 `platform::config`（分层方向是 `hal → platform`），
/// 这里再导出，调用方只需 `hal::config::{UartConfig, SpiConfig, I2cConfig, TimerConfig, DmaConfig}`。
pub use crate::platform::config;
#[cfg(all(
    feature = "arch-armv7m",
    feature = "platform-stm32f4"
))]
pub mod stm32f4;

/// HAL 的 STM32H743 适配器（最小路径：GPIO + I2C + 阻塞延时）。
#[cfg(all(
    feature = "arch-armv7m",
    feature = "platform-stm32h743"
))]
pub mod stm32h743;

/// M1-6：统一设备错误 / 健康状态与重初始化策略。
pub mod device;

/// 泛型回环传输辅助：原地交换 `buf` 的每个字节后再 `flush`。**只依赖 `SpiBus<u8>` trait**，
/// 对 STM32F4 的真实 SPI 与 mock 回环总线同样适用（selftest 的 `hal.mock_traits` 与
/// `m7.hal_stm32f4` 都用它，证明驱动无关代码可复用）。
pub fn spi_transfer_and_flush<B: SpiBus<u8>>(bus: &mut B, buf: &mut [u8]) -> Result<(), B::Error> {
    bus.transfer_in_place(buf)?;
    bus.flush()
}

/// HAL 统一错误类型：一个枚举同时满足 `digital::Error` / `spi::Error` / `i2c::Error` 与
/// `embedded_io::Error`，每种 trait 的 `kind()` 把它映射到各自的标准错误类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HalError {
    /// 外设忙 / 自旋上限内未就绪。
    Busy,
    /// 等待超时（TXE/RXNE/BSY/TC/AF 等标志未在自旋上限内出现）。
    Timeout,
    /// I2C 地址或数据无应答（NACK/AF）。
    NoAck,
    /// 总线/帧错误（仲裁丢失、BERR、溢出、帧错误等硬件错误标志）。
    Bus,
    /// 配置不被支持（非法分频、无法表示的波特率、缺少引脚映射）。
    Config,
    /// 该平台/实例不支持此操作（例如 QEMU 上没有外设）。
    Unsupported,
    /// 接收溢出（UART ORE / SPI OVR）：数据已丢失，调用方应据此重同步。
    Overrun,
}

impl core::fmt::Display for HalError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let s = match self {
            HalError::Busy => "busy",
            HalError::Timeout => "timeout",
            HalError::NoAck => "no-ack",
            HalError::Bus => "bus-error",
            HalError::Config => "config",
            HalError::Unsupported => "unsupported",
            HalError::Overrun => "overrun",
        };
        f.write_str(s)
    }
}

impl DigitalError for HalError {
    fn kind(&self) -> DigitalErrorKind {
        DigitalErrorKind::Other
    }
}

impl SpiErrorTrait for HalError {
    fn kind(&self) -> SpiErrorKind {
        match self {
            HalError::Overrun => SpiErrorKind::Overrun,
            HalError::Busy | HalError::Timeout => SpiErrorKind::Other,
            HalError::Bus | HalError::NoAck => SpiErrorKind::Other,
            HalError::Config => SpiErrorKind::ModeFault,
            HalError::Unsupported => SpiErrorKind::Other,
        }
    }
}

impl I2cErrorTrait for HalError {
    fn kind(&self) -> I2cErrorKind {
        match self {
            HalError::NoAck => I2cErrorKind::NoAcknowledge(NoAcknowledgeSource::Address),
            HalError::Bus => I2cErrorKind::Bus,
            HalError::Overrun => I2cErrorKind::Overrun,
            HalError::Busy | HalError::Timeout => I2cErrorKind::Other,
            HalError::Config | HalError::Unsupported => I2cErrorKind::Other,
        }
    }
}

impl core::error::Error for HalError {}

/// PWM 错误映射（`embedded_hal::pwm::Error`）：标准只定义 `Other` 一类，全部归 `Other`。
impl embedded_hal::pwm::Error for HalError {
    fn kind(&self) -> embedded_hal::pwm::ErrorKind {
        embedded_hal::pwm::ErrorKind::Other
    }
}

/// 串口/字节流错误类别（Task 3：改用 `embedded-io` 的标准错误 trait）。
impl embedded_io::Error for HalError {
    fn kind(&self) -> embedded_io::ErrorKind {
        match self {
            HalError::Busy => embedded_io::ErrorKind::Other,
            HalError::Timeout => embedded_io::ErrorKind::TimedOut,
            HalError::NoAck => embedded_io::ErrorKind::Other,
            HalError::Bus => embedded_io::ErrorKind::InvalidData,
            HalError::Overrun => embedded_io::ErrorKind::Other,
            HalError::Config | HalError::Unsupported => embedded_io::ErrorKind::Unsupported,
        }
    }
}
