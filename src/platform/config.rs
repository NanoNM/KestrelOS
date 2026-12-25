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
//! - **UART**：帧格式 `word_bits`（8/9）、`parity`（无/偶/奇）、`stop_bits`（1/2）+ `baud`；
//!   `OVER8` 固定 16 倍过采样（M3-3 扩展，默认仍是 8N1）。9 位数据 + 校验 = 8 数据 + 校验位，
//!   由平台按 `CR1.M/PCE/PS` 与 `CR2.STOP` 表达；不支持的组合返回 `Config` 错误。
//! - **SPI**：复用 [`crate::platform::stm32f4::spi::Config`]（分频指数/CPOL/CPHA/位序/位宽/自环），
//!   这里只做类型别名 [`SpiConfig`]，不重复定义。
//! - **I2C**：7 位地址，速率 `clock_hz`。
//! - **Timer**：单次/周期 + 周期 tick 数（PWM/输入捕获未实现，见 M3-3 评估文档）。
//! - **DMA**：复用 [`crate::platform::stm32f4::dma::Config`]，这里只做类型别名 [`DmaConfig`]。

/// UART 数据位宽。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WordBits {
    /// 8 个数据位（`CR1.M = 0`）。
    #[default]
    Bits8,
    /// 9 个数据位（`CR1.M = 1`）；启用校验时 `M = 1` 表示 8 数据 + 校验。
    Bits9,
}

impl WordBits {
    /// 位宽数值。
    pub const fn bits(self) -> u8 {
        match self {
            WordBits::Bits8 => 8,
            WordBits::Bits9 => 9,
        }
    }
}

/// UART 校验方式（`CR1.PCE`/`CR1.PS`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Parity {
    /// 无校验（`PCE = 0`）。
    #[default]
    None,
    /// 偶校验（`PCE = 1`、`PS = 0`）。
    Even,
    /// 奇校验（`PCE = 1`、`PS = 1`）。
    Odd,
}

impl Parity {
    /// 是否启用校验。
    pub const fn enabled(self) -> bool {
        !matches!(self, Parity::None)
    }
}

/// UART 停止位（`CR2.STOP`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum StopBits {
    /// 1 个停止位（`STOP = 00`）。
    #[default]
    One,
    /// 2 个停止位（`STOP = 10`）。
    Two,
}

/// UART 配置：波特率 + 帧格式（默认 8N1）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct UartConfig {
    /// 波特率（bit/s）。合法范围由平台按总线时钟校验（`compute_brr`）。
    pub baud: u32,
    /// 数据位宽。
    pub word_bits: WordBits,
    /// 校验方式。
    pub parity: Parity,
    /// 停止位。
    pub stop_bits: StopBits,
}

impl UartConfig {
    /// 以波特率构造（8N1，与 M3-1 之前的行为一致）。
    pub const fn new(baud: u32) -> Self {
        Self {
            baud,
            word_bits: WordBits::Bits8,
            parity: Parity::None,
            stop_bits: StopBits::One,
        }
    }
    /// 覆盖数据位宽。
    pub const fn with_word_bits(mut self, w: WordBits) -> Self {
        self.word_bits = w;
        self
    }
    /// 覆盖校验方式。
    pub const fn with_parity(mut self, p: Parity) -> Self {
        self.parity = p;
        self
    }
    /// 覆盖停止位。
    pub const fn with_stop_bits(mut self, s: StopBits) -> Self {
        self.stop_bits = s;
        self
    }
    /// 是否为 8N1（默认帧格式）。
    pub const fn is_8n1(self) -> bool {
        matches!(self.word_bits, WordBits::Bits8)
            && matches!(self.parity, Parity::None)
            && matches!(self.stop_bits, StopBits::One)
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

// ---------------------------------------------------------------------------
// ARCH-PORT-001 S1（P-01）：板级时钟声明（Board → Runtime → Platform 的唯一时钟事实源）
// ---------------------------------------------------------------------------

/// 板级时钟声明：`Board` 声明 → `runtime::boot` 传给 `Platform`（`init_with`）。
///
/// 约定：
/// - `hse_hz == 0`：不使用外部晶振（只用芯片内部 RC）；
/// - `sysclk_hz == 0`：由平台固定时钟决定（仅仿真平台使用；真实芯片平台要求给出具体值）；
/// - `tick_hz`：系统节拍频率（传给 `kernel::time::set_ticks_per_second`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ClockSpec {
    /// 外部晶振频率（Hz）；0 = 不用外部晶振。
    pub hse_hz: u32,
    /// 目标 SYSCLK（Hz）；0 = 平台固定时钟。
    pub sysclk_hz: u32,
    /// 系统节拍频率（Hz）。
    pub tick_hz: u32,
}

/// [`ClockSpec`] 的校验错误（平台无关部分；平台相关支持性由各平台的 `spec_supported` 判定）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClockSpecError {
    /// `tick_hz == 0`。
    TickZero,
    /// `sysclk_hz` 小于 `tick_hz`。
    SysclkBelowTick,
    /// `sysclk_hz` 不能被 `tick_hz` 整除（节拍会长期漂移）。
    SysclkNotMultipleOfTick,
    /// SysTick 重装值 `sysclk_hz / tick_hz - 1` 超出 24 位。
    ReloadTooBig,
    /// 该时钟组合不被平台支持（例如 PLL 不能产生该 SYSCLK）。
    Unsupported,
}

impl ClockSpec {
    /// 平台无关的合法性校验（`const`：可在 Board 里做编译期断言）。
    pub const fn validate(&self) -> Result<(), ClockSpecError> {
        if self.tick_hz == 0 {
            return Err(ClockSpecError::TickZero);
        }
        if self.sysclk_hz == 0 {
            // 平台固定时钟：只要求 tick 非零（平台另做整除/范围校验）。
            return Ok(());
        }
        if self.sysclk_hz < self.tick_hz {
            return Err(ClockSpecError::SysclkBelowTick);
        }
        if self.sysclk_hz % self.tick_hz != 0 {
            return Err(ClockSpecError::SysclkNotMultipleOfTick);
        }
        if self.sysclk_hz / self.tick_hz - 1 > 0x00FF_FFFF {
            return Err(ClockSpecError::ReloadTooBig);
        }
        Ok(())
    }
}
