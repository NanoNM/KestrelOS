//! QEMU mock 板配置（纯常量，明确标注模拟）。
//!
//! **ARCH-PORT-001 S1（P-01/P-12）**：时钟声明 [`CLOCK`] 是本板唯一时钟事实源
//! （`runtime::boot` → `platform::current::init_with`）；本板同时用于 QEMU ARM（25 MHz 核心）与
//! QEMU RISC-V（10 MHz CLINT 时基），所以 `hse_hz = 0`、`sysclk_hz = 0` = "平台固定时钟"，
//! 只声明节拍 `tick_hz = 200`。删除没人读的 `hse_hz`/`tick_hz`/`console_rtt` 字段；
//! 控制台由 `platform::CONSOLE` 唯一决定。

use crate::platform::config::ClockSpec;

/// 板名。
pub const BOARD_NAME: &str =
    "qemu-mock (simulation only: pins are hal::mock::MockPin, NOT hardware)";

/// 板级时钟声明：无外部晶振、平台固定核心时钟、节拍 200 Hz。
///
/// 200 Hz 是 QEMU ARM（mps2-an386）与 QEMU RISC-V（virt，10 MHz 时基）都支持且离线验证过的取值
/// （见 `docs/architecture/` 与 `STATUS.md`）；两个平台都会校验 tick 能整除各自时基。
pub const CLOCK: ClockSpec = ClockSpec {
    hse_hz: 0,
    sysclk_hz: 0,
    tick_hz: 200,
};

// 编译期校验：平台无关合法性（tick 非零；sysclk=0 表示平台固定时钟）。
const _: () = assert!(CLOCK.validate().is_ok());

/// 板级配置（只保留有人消费的板级事实）。
#[derive(Clone, Copy)]
pub struct BoardConfig {
    /// LED 数量（mock 引脚；自测使用）。
    pub led_count: u8,
    /// 是否有按键（mock；自测使用）。
    pub has_button: bool,
}

/// QEMU mock 板配置。
pub const BOARD_CONFIG: BoardConfig = BoardConfig {
    led_count: 2,
    has_button: true,
};
