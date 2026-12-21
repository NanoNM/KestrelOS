//! # F405 Board（`boards/kestrel_f405/`）—— 板级硬件描述与资源组织
//!
//! 本模块只描述**这块板子上真实存在的硬件**，并提供给 Application 使用的资源句柄。
//! 它**不做任何 GPIO 寄存器操作**（那是 Platform 的职责），也不实现任何器件协议
//! （那是 Driver 的职责）。
//!
//! # 板级事实来源
//!
//! | 事实 | 值 | 依据 |
//! | --- | --- | --- |
//! | LED1 | **PB12**，推挽输出、低电平点亮 | 用户代码 `user/my_led.rs`（迁移前）声明，2026-12-21/22 实机运行 |
//! | LED2 | **PB13**，推挽输出、低电平点亮 | 同上 |
//! | 按键 BUTTON | **PD8**，上拉输入、按下读到低 | 同上 |
//! | USART1 | PA9 (TX) / PA10 (RX)，AF7 | H4/H6 实机验证（`m7.gpio_alt_and_nvic`、`m7.uart_config`） |
//! | SPI1 | PA5 (SCK) / PA6 (MISO) / PA7 (MOSI)，AF5；软件片选 **PA4** | H4/H7/`m7.hal_stm32f4` 实机验证 |
//! | I2C1 | PB6 (SCL) / PB7 (SDA)，AF4 开漏 + 上拉 | H4/H8 实机验证 |
//! | 控制台 | SEGGER RTT（SWD） | 平台事实（F4 平台） |
//!
//! **没有的东西不会写在这里**：本板未验证任何传感器/I2C 从器件/SPI 从器件（I2C 扫描
//! 实测 `NoAck`），因此 Board **不虚构** MPU/气压计等资源（见 `docs/architecture/board-design.md`）。
//!
//! # 用法
//!
//! ```ignore
//! let board = kestrel::board::Board::take();   // 板级资源（纯描述，无寄存器访问）
//! let led1 = kestrel::hal::stm32f4::GpioPin::output(board.leds.led1, false); // 交给 HAL 适配器
//! ```
//!
//! 用户换板只需新增一个同样形状的 Board 模块，并在 `Cargo.toml` 里选对应 `board-*` feature。

#[cfg(not(all(
    feature = "hal",
    feature = "arch-armv7m",
    any(feature = "platform-stm32f405", feature = "platform-stm32f407")
)))]
compile_error!("board-kestrel-f405 需要 hal + arch-armv7m + platform-stm32f405/platform-stm32f407");

pub mod config;
pub mod peripherals;
pub mod pins;

pub use config::BoardConfig;
pub use peripherals::{BoardPeripherals, I2cPins, SpiPins, UartPins};
pub use pins::BoardPins;

use crate::platform::Pin;

/// LED 资源（引脚 + 有效电平）。
#[derive(Clone, Copy)]
pub struct Led {
    /// 引脚标号（由 Platform 翻译成寄存器地址）。
    pub pin: Pin,
    /// 低电平点亮（板上确认）。
    pub active_low: bool,
}

/// 按键资源（引脚 + 内部上拉/按下电平）。
#[derive(Clone, Copy)]
pub struct Button {
    /// 引脚标号。
    pub pin: Pin,
    /// 使用内部上拉（按键另一端接地）。
    pub pull_up: bool,
}

/// 板级 LED 集合。
#[derive(Clone, Copy)]
pub struct Leds {
    /// LED1。
    pub led1: Led,
    /// LED2。
    pub led2: Led,
}

/// 一块板子的全部资源描述（纯数据，无寄存器访问、无状态）。
///
/// `Board::take()` 只是把板级常量打包返回；真正的外设初始化在
/// `runtime` 的 `platform::init`（芯片级）与各 HAL/Driver 的 `init`（设备级）里发生。
#[derive(Clone, Copy)]
pub struct Board {
    /// 板名（启动横幅/日志用）。
    pub name: &'static str,
    /// LED。
    pub leds: Leds,
    /// 按键。
    pub button: Button,
    /// 板级外设实例与引脚。
    pub peripherals: BoardPeripherals,
    /// 板级配置（节拍/时钟/能力声明）。
    pub config: BoardConfig,
}

impl Board {
    /// 取本板资源（纯数据）。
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
            peripherals: peripherals::BOARD_PERIPHERALS,
            config: config::BOARD_CONFIG,
        }
    }
}

/// 板级错误（当前只需表达"板上没有这项资源"）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardError {
    /// 板上没有该资源（未焊接/未验证）。
    NotPresent,
    /// 该资源需要的外设在这个芯片/平台不可用。
    Unsupported,
}

// ---------------------------------------------------------------------------
// Board → HAL 资源句柄（板级把它"提供"给 Application / Driver）
// ---------------------------------------------------------------------------

/// 本板通过 HAL 适配器提供的 GPIO 句柄类型（STM32F4 真实引脚）。
pub type HalPin = crate::hal::stm32f4::GpioPin;

impl Board {
    /// 把板载 LED 配置成推挽输出并返回 HAL 句柄（初始为**熄灭**：低电平点亮 → 初始高）。
    ///
    /// 只调用 `GpioPin::output`（HAL 适配器），不直接写寄存器。
    pub fn led_output(&self, led: Led) -> Option<HalPin> {
        HalPin::output(led.pin, led.active_low)
    }

    /// 把板载按键配置成输入（内部上拉）并返回 HAL 句柄。
    pub fn button_input(&self, button: Button) -> Option<HalPin> {
        HalPin::input(button.pin, crate::platform::gpio::Pull::Up)
    }
}
