//! M3-1：外设配置结构（Platform 层统一定义，HAL 再导出为统一入口）。
//!
//! # 为什么放在 platform 而不是 hal
//!
//! 分层方向是 hal → platform，`src/platform/` 不得引用上层模块（`run.sh --check` 机械检查）。
//! 配置结构若定义在 hal，platform 驱动就无法直接接收它。这里是**纯描述**（无寄存器、无芯片细节），
//! 由 Board 提供默认值、Application 按需覆盖、HAL 适配器接收、Platform 驱动转换到寄存器。
//!
//! # 当前能力边界（如实）
//!
//! - **UART**：仅 8N1；`UartConfig` 目前只有波特率，数据位/校验/停止位在 M3-3 扩展。
//! - **SPI**：复用 [`crate::platform::stm32f4::spi::Config`]（分频指数/CPOL/CPHA/位序/位宽/自环），
//!   这里只做类型别名 [`SpiConfig`]，不重复定义。
//! - **I2C**：7 位地址，速率 `clock_hz`。
//! - **Timer**：单次/周期 + 周期 tick 数。
//! - **DMA**：复用 [`crate::platform::stm32f4::dma::Config`]，这里只做类型别名 [`DmaConfig`]。

/// UART 配置（当前仅支持 8N1）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct UartConfig {
    /// 波特率（bit/s）。合法范围由平台按总线时钟校验（`compute_brr`）。
    pub baud: u32,
}

impl UartConfig {
    /// 以波特率构造（8N1）。
    pub const fn new(baud: u32) -> Self {
        Self { baud }
    }
}

/// 板级/应用默认的 UART 波特率（`boards/kestrel_f405` 的 `BOARD_PERIPHERALS` 使用）。
pub const DEFAULT_UART_BAUD: u32 = 115_200;

/// I2C 配置（7 位地址）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct I2cConfig {
    /// SCL 速率（Hz）。平台按总线时钟校验可表示的 CCR。
    pub clock_hz: u32,
}

impl I2cConfig {
    /// 以 SCL 速率构造。
    pub const fn new(clock_hz: u32) -> Self {
        Self { clock_hz }
    }
}

/// 默认 I2C 速率（100 kHz 标准模式）。
pub const DEFAULT_I2C_HZ: u32 = 100_000;

/// Timer 配置：一次定时请求（单次或周期）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TimerConfig {
    /// 定时长度（tick，分辨率见句柄的 `resolution_hz`）。
    pub period_ticks: u32,
    /// `true` = 周期重复；`false` = 单次。
    pub periodic: bool,
}

impl TimerConfig {
    /// 单次定时。
    pub const fn oneshot(period_ticks: u32) -> Self {
        Self { period_ticks, periodic: false }
    }
    /// 周期定时。
    pub const fn periodic(period_ticks: u32) -> Self {
        Self { period_ticks, periodic: true }
    }
}

/// SPI 配置别名：唯一结构定义在 [`crate::platform::stm32f4::spi::Config`]。
#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
pub type SpiConfig = crate::platform::stm32f4::spi::Config;

/// DMA 配置别名：唯一结构定义在 [`crate::platform::stm32f4::dma::Config`]。
#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
pub type DmaConfig = crate::platform::stm32f4::dma::Config;
