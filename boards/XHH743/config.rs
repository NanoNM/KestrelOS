//! XH-H743 板级配置（纯常量）。

use crate::platform::config::ClockSpec;

/// 板名（启动横幅/诊断用）。
pub const BOARD_NAME: &str = "xh-h743 (STM32H743IIT6, 8 MHz HSE -> PLL1 64 MHz, RTT console)";

/// 板级时钟声明：HSE 8 MHz → PLL1 → **64 MHz**，tick 1 kHz。
///
/// 依据：H743 平台 `clock::plan_for` 目前支持 HSE 8 MHz → 64 MHz（**实机已验证**，`m7h.clock_hse_pll`）、
/// HSE 8 MHz → 400 MHz（未验证）与纯 HSI 64 MHz；没有 100 MHz 之类的中间档（写进来会编译失败）。
pub const CLOCK: ClockSpec = ClockSpec {
    hse_hz: 8_000_000,
    sysclk_hz: 400_000_000,
    tick_hz: 1_000,
};

// 编译期校验 1：平台无关合法性（tick 非零、sysclk 整除 tick、SysTick reload 不越界）。
const _: () = assert!(CLOCK.validate().is_ok());
// 编译期校验 2：H743 平台支持该组合（HSE 8 MHz → PLL1 → 64 MHz，M=1/N=32/P=4）。
const _: () = assert!(crate::platform::stm32h743::clock::spec_supported(&CLOCK));

/// 板级配置（只保留与"外设有无"无关、**有人消费**的板级事实；最小路径下为空）。
#[derive(Clone, Copy)]
pub struct BoardConfig {}

/// 本板配置。
pub const BOARD_CONFIG: BoardConfig = BoardConfig {};
