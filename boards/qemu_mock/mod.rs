//! # QEMU mock Board（`boards/qemu_mock/`）—— **仅用于仿真平台的应用构建**
//!
//! 这是"没有真实 GPIO 的 QEMU 平台"上的占位 Board：它**不描述任何真实开发板**，只让同一份
//! Application 代码在 QEMU ARM / QEMU RISC-V 上以 mock 引脚编译运行（原示例 `my_led.rs` 已于 2026-12-24 删除；当前示例 `baro_logger.rs` 仅 F405，QEMU 应用无默认任务）。
//! Board 提供的引脚句柄是 `hal::mock::MockPin`（电平只存在内存里，**不是实机验证**）。
//!
//! 真实硬件证据一律来自 `boards/kestrel_f405` + `platform-stm32f405`（F405 实机）。
//! 其它 QEMU/仿真目标无需新增 Board 时可复用本模块。
//!
//! M1.2：与 F405 板同形——`Board::claim()` 全局唯一、`Board` 不可复制、`split()` 给出 move-only
//! 资源包装。mock 引脚没有物理引脚，**不参与** `hal::pin` 的物理占用位图（仿真下唯一性只由类型层
//! 保证）；生产代码的硬件保护仍以 F405 实机证据为准。

#[cfg(not(feature = "hal"))]
compile_error!("board-qemu-mock 需要 hal feature（使用 hal::mock 引脚）");

mod config;
mod pins;

pub use config::{BoardConfig, CLOCK};

use core::sync::atomic::{AtomicBool, Ordering};

use crate::hal::HalError;
use crate::hal::mock::MockPin;
use crate::platform::Pin;

/// LED 资源描述（私有）。
#[derive(Clone, Copy)]
struct Led {
    pin: Pin,
    active_low: bool,
}

/// 按键资源描述（私有）。
#[derive(Clone, Copy)]
struct Button {
    pin: Pin,
    pull_up: bool,
}

/// LED 集合（私有）。
#[derive(Clone, Copy)]
struct Leds {
    led1: Led,
    led2: Led,
}

/// mock 板交给应用的 LED 输出句柄类型（**仿真内存状态，不是硬件**）。
pub type HalLedOutput = MockPin;
/// mock 板交给应用的按键输入句柄类型（**仿真内存状态，不是硬件**）。
pub type HalButtonInput = MockPin;

/// QEMU mock 板的资源令牌：`!Copy`/`!Clone`，只能 `claim()` 一次。
pub struct Board {
    name: &'static str,
    config: BoardConfig,
    leds: Leds,
    button: Button,
}

/// 板级错误（与 F405 板同形）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardError {
    /// 板上没有该资源（mock 板未提供）。
    NotPresent,
    /// 该资源需要的外设在这个平台不可用。
    Unsupported,
    /// `Board::claim()` 已经成功调用过一次。
    AlreadyClaimed,
}

static BOARD_CLAIMED: AtomicBool = AtomicBool::new(false);

impl Board {
    /// 获取 mock 板资源：全局只成功一次。只由 `runtime::boot` 调用。
    pub fn claim() -> Result<Board, BoardError> {
        match BOARD_CLAIMED.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => Ok(Board {
                name: config::BOARD_NAME,
                config: config::BOARD_CONFIG,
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
            }),
            Err(_) => Err(BoardError::AlreadyClaimed),
        }
    }
    /// 板名（明确标注 mock/仿真）。
    pub fn name(&self) -> &'static str {
        self.name
    }
    /// 板级配置快照（纯值）。
    pub fn config(&self) -> BoardConfig {
        self.config
    }
    /// 拆分成 move-only 资源包装（纯内存对象，不碰任何寄存器）。
    pub fn split(self) -> BoardResources {
        let Board { leds, button, .. } = self;
        BoardResources {
            led1: LedResource { led: leds.led1 },
            led2: LedResource { led: leds.led2 },
            button: ButtonResource { button },
        }
    }
}

/// mock 板资源包装集合（`!Copy`；该板没有真实外设，只有三个 mock 引脚）。
pub struct BoardResources {
    /// mock LED1。
    pub led1: LedResource,
    /// mock LED2。
    pub led2: LedResource,
    /// mock 按键。
    pub button: ButtonResource,
}

/// mock LED 资源包装（`!Copy`）。
pub struct LedResource {
    led: Led,
}

impl LedResource {
    /// 文档化引脚标号（仅记录）。
    pub fn pin(&self) -> Pin {
        self.led.pin
    }
    /// 低有效（与真实板一致）。
    pub fn is_active_low(&self) -> bool {
        self.led.active_low
    }
    /// 消费资源，返回 mock 输出引脚（初始为熄灭 = 高）。
    pub fn into_output(self) -> Result<HalLedOutput, HalError> {
        Ok(MockPin::output(self.led.active_low))
    }
}

/// mock 按键资源包装（`!Copy`）。
pub struct ButtonResource {
    button: Button,
}

impl ButtonResource {
    /// 文档化引脚标号（仅记录）。
    pub fn pin(&self) -> Pin {
        self.button.pin
    }
    /// 消费资源，返回 mock 输入引脚（上拉 = 初始高）。
    pub fn into_input(self) -> Result<HalButtonInput, HalError> {
        Ok(MockPin::input(self.button.pull_up))
    }
}
