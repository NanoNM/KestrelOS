//! kestrel-f405 板级配置（纯常量）。
//!
//! **M3-1**：本板有哪些外设、用什么实例/引脚/默认配置，唯一定义在
//! [`super::peripherals::BOARD_PERIPHERALS`]；板载器件见 [`super::devices::DEVICES`]。
//!
//! **ARCH-PORT-001 S1（P-01/P-12）**：**时钟声明 [`CLOCK`] 是本板时钟/节拍的唯一事实源**，
//! 由 `runtime::boot` 传给 `platform::current::init_with`。这里不再保留没人读的
//! `hse_hz`/`tick_hz`/`console_rtt`/`has_i2c_devices` 字段（S1 清理）；控制台后端由
//! `platform::CONSOLE` 唯一决定（Board 不再声明）。

use crate::platform::config::ClockSpec;

/// 板名。
pub const BOARD_NAME: &str = "kestrel-f405 (STM32F405RG, 8 MHz HSE -> PLL 168 MHz, RTT console)";

/// 板级时钟声明（**唯一事实源**）：HSE 8 MHz → PLL → 168 MHz；系统节拍 1 kHz。
///
/// `runtime::boot` 把它作为 `&CLOCK` 传给 `platform::current::init_with`；平台按它配置时钟树
/// （F4：`pll_for(8 MHz, 168 MHz)`）并按它设置节拍（1 kHz → 实际 SYSCLK 下的 SysTick 重装值）。
/// 非法/平台不支持的组合会在**编译期**失败（见下方断言）。
pub const CLOCK: ClockSpec = ClockSpec {
    hse_hz: 8_000_000,
    sysclk_hz: 168_000_000,
    tick_hz: 1_000,
};

// 编译期校验 1：平台无关合法性（tick 非零、sysclk 整除 tick、SysTick reload 不越界）。
const _: () = assert!(CLOCK.validate().is_ok());
// 编译期校验 2：STM32F4 平台支持该组合（8 MHz HSE → 168 MHz PLL，M=8/N=336/P=2/Q=7）。
const _: () = assert!(crate::platform::stm32f4::clock::spec_supported(&CLOCK));

/// 板级配置（只保留与"外设有无"无关、**有人消费**的板级事实）。
#[derive(Clone, Copy)]
pub struct BoardConfig {
    /// 板载 LED 数量（自测的 `board_driver` 断言使用）。
    pub led_count: u8,
    /// 是否有用户按键（自测使用）。
    pub has_button: bool,
}

/// 本板配置。
pub const BOARD_CONFIG: BoardConfig = BoardConfig {
    led_count: 2,
    has_button: true,
};
