//! # QEMU mock Board（`boards/qemu_mock/`）—— **仅用于仿真平台的应用构建**
//!
//! 这是"没有真实 GPIO 的 QEMU 平台"上的占位 Board：它**不描述任何真实开发板**，只让同一份
//! Application 代码（`applications/examples/my_led.rs`）在 QEMU ARM / QEMU RISC-V 上编译运行。
//! Board 提供的引脚句柄是 `hal::mock::MockPin`（电平只存在内存里，**不是实机验证**）。
//!
//! 真实硬件证据一律来自 `boards/kestrel_f405` + `platform-stm32f405`（F405 实机）。
//! 其它 QEMU/仿真目标无需新增 Board 时可复用本模块。

#[cfg(not(feature = "hal"))]
compile_error!("board-qemu-mock 需要 hal feature（使用 hal::mock 引脚）");

pub mod config;
pub mod pins;

pub use config::BoardConfig;
pub use pins::BoardPins;

use crate::platform::Pin;

/// 板级 LED（仿真板上只有 mock 电平）。
#[derive(Clone, Copy)]
pub struct Led {
    /// 文档化的引脚标号（与 kestrel-f405 同名，便于同一份应用代码复用；QEMU 上无实际 GPIO）。
    pub pin: Pin,
    /// 低电平点亮（与真实板一致）。
    pub active_low: bool,
}

/// 板级按键。
#[derive(Clone, Copy)]
pub struct Button {
    /// 文档化引脚。
    pub pin: Pin,
    /// 使用上拉（MockPin 初始读数高 = 未按下）。
    pub pull_up: bool,
}

/// LED 集合。
#[derive(Clone, Copy)]
pub struct Leds {
    /// LED1。
    pub led1: Led,
    /// LED2。
    pub led2: Led,
}

/// QEMU mock 板：资源描述与 `kestrel-f405` 对齐（引脚标号仅作记录，没有真实硬件）。
#[derive(Clone, Copy)]
pub struct Board {
    /// 板名（明确标注 mock）。
    pub name: &'static str,
    /// LED。
    pub leds: Leds,
    /// 按键。
    pub button: Button,
    /// 板级配置。
    pub config: BoardConfig,
}

impl Board {
    /// 取 mock 板资源（纯数据）。
    pub const fn take() -> Board {
        Board {
            name: config::BOARD_NAME,
            leds: Leds {
                led1: Led {
                    pin: pins::LED1,
                    active_low: true,
                },
                led2: Led {
                    pin: pins::LED2,
                    active_low: true,
                },
            },
            button: Button {
                pin: pins::BUTTON,
                pull_up: true,
            },
            config: config::BOARD_CONFIG,
        }
    }
}

/// 本板通过 HAL mock 提供的 GPIO 句柄类型（**不是硬件**）。
pub type HalPin = crate::hal::mock::MockPin;

impl Board {
    /// 返回 mock LED 输出句柄（初始为熄灭）。
    pub fn led_output(&self, led: Led) -> Option<HalPin> {
        Some(HalPin::output(led.active_low))
    }

    /// 返回 mock 按键输入句柄（上拉 = 初始高）。
    pub fn button_input(&self, button: Button) -> Option<HalPin> {
        Some(HalPin::input(button.pull_up))
    }
}
