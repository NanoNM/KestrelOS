//! kestrel-f405 板级配置与能力声明（纯常量）。

/// 板名。
pub const BOARD_NAME: &str = "kestrel-f405 (STM32F405RG, 8 MHz HSE -> PLL 168 MHz, RTT console)";

/// 板级配置。
#[derive(Clone, Copy)]
pub struct BoardConfig {
    /// 目标系统节拍（Hz）——由 Platform 的 `TARGET_TICK_HZ` 落实，这里只是板级期望值。
    pub tick_hz: u32,
    /// 板载晶振 HSE（Hz）；0 表示未使用外部晶振。
    pub hse_hz: u32,
    /// 是否使用 SEGGER RTT（SWD）作为控制台。
    pub console_rtt: bool,
    /// 板载 LED 数量。
    pub led_count: u8,
    /// 是否有用户按键。
    pub has_button: bool,
    /// 是否有可用的 USART1（仅引脚已接出；环回需外部短接 PA9–PA10）。
    pub has_usart1: bool,
    /// 是否有可用的 SPI1（自收需外部短接 PA7–PA6）。
    pub has_spi1: bool,
    /// 是否有可用的 I2C1（总线上**无器件**，只验证过 NoAck 路径）。
    pub has_i2c1: bool,
    /// 板上是否已确认连接任何 I2C 从器件（当前实机扫描结果为无）。
    pub has_i2c_devices: bool,
}

/// 本板配置（与 `platform::stm32f4` / `hal::stm32f4` 的实机证据一致）。
pub const BOARD_CONFIG: BoardConfig = BoardConfig {
    tick_hz: 1_000,
    hse_hz: 8_000_000,
    console_rtt: true,
    led_count: 2,
    has_button: true,
    has_usart1: true,
    has_spi1: true,
    has_i2c1: true,
    has_i2c_devices: false,
};
