//! kestrel-f405 板级配置（纯常量）。
//!
//! **M3-1：能力不再在这里用 `has_*` 布尔重复声明。** 本板有哪些外设、用什么实例/引脚/默认配置，
//! 唯一定义在 [`super::peripherals::BOARD_PERIPHERALS`]。这里只保留与"外设有无"无关的板级事实
//! （节拍、晶振、控制台后端、板载人机部件数量）。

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
    /// 板上是否已确认连接任何 I2C 从器件（M3-4-D 起为 `true`：DPS310 气压计 @0x76，见 `devices.rs`）。
    pub has_i2c_devices: bool,
}

/// 本板配置（与 `platform::stm32f4` / `hal::stm32f4` 的实机证据一致）。
pub const BOARD_CONFIG: BoardConfig = BoardConfig {
    tick_hz: 1_000,
    hse_hz: 8_000_000,
    console_rtt: true,
    led_count: 2,
    has_button: true,
    has_i2c_devices: true,
};