//! XH-H743 板级外设实例与引脚组织（**单一外设事实来源**，纯描述）。
//!
//! 最小路径：本板只描述 **I2C1**（H743 平台目前只有 i2c 的外设驱动；spi/uart 尚未实现，
//! 因此不写进 Board，避免虚构）。实例枚举来自 `platform::stm32h743::i2c`，引脚来自本板
//! `pins` 模块，默认配置来自 `platform::config`。
//!
//! I2C 的 AF 号由 `platform::stm32h743::pinmux` 唯一给出（I2C1 在 PB6/PB7 上是 **AF4**）。

use super::pins;
use crate::platform::Pin;
use crate::platform::config::{I2cConfig, DEFAULT_I2C_HZ};
use crate::platform::stm32h743::i2c;
use crate::platform::stm32h743::spi;

/// 一组 I2C 引脚 + 默认配置。
#[derive(Clone, Copy)]
pub struct I2cPins {
    /// 使用的 I2C 实例。
    pub instance: i2c::Instance,
    /// SCL。
    pub scl: Pin,
    /// SDA。
    pub sda: Pin,
    /// 板级默认配置（应用可覆盖）。
    pub default_cfg: I2cConfig,
}

/// 一组 SPI 引脚 + 片选 + 默认配置。
#[derive(Clone, Copy)]
pub struct SpiPins {
    /// 使用的 SPI 实例。
    pub instance: spi::Instance,
    /// SCK。
    pub sck: Pin,
    /// MISO。
    pub miso: Pin,
    /// MOSI。
    pub mosi: Pin,
    /// 软件片选（GPIO 输出，低有效）。
    pub cs: Pin,
    /// 板级默认配置（应用可覆盖）。
    pub default_cfg: spi::Config,
}

/// 一组 PWM 通道引脚 + AF + 默认参数（实例/通道/引脚/复用功能号）。
#[derive(Clone, Copy)]
pub struct PwmPins {
    /// 定时器实例（`platform::stm32h743::timer::Instance`）。
    pub instance: crate::platform::stm32h743::timer::Instance,
    /// 通道。
    pub channel: crate::platform::stm32h743::timer::Channel,
    /// 输出引脚。
    pub pin: Pin,
    /// 该引脚上该通道的 AF（按引脚核对，来自 pinmux）。
    pub af: u8,
}

/// 本板可用外设集合。
#[derive(Clone, Copy)]
pub struct BoardPeripherals {
    /// I2C1（PB6/PB7；BMP388 气压计 @0x76 挂在这条总线上，见 `devices.rs`）。
    pub i2c1: I2cPins,
    /// SPI1（PA5/PA6/PA7 + 片选 PA4；ICM42688 六轴传感器挂在这条总线上，见 `devices.rs`）。
    pub spi1: SpiPins,
    /// SPI3（PC10/PC11/PB2 + 片选 PA15；W25N01GV 1 Gbit SPI NAND 挂在这条总线上）。
    pub spi3: SpiPins,
    /// SPI4（PE12/PE13/PE14 + 片选 PE11；ICM42688 六轴传感器挂在这条总线上，见 `devices.rs`）。
    pub spi4: SpiPins,
    /// PWM 输出（首个实机测试引脚 PA3 = TIM2_CH4 / AF1）。
    pub pwm_pa3: PwmPins,
    /// PWM 输出：PA0 = TIM2_CH1（AF1，与 PA3 同实例共享周期）。
    /// 高级定时器互补对：TIM1_CH1 = PA8（AF1），CH1N = PA7（AF1）。
    pub pwm_adv_tim1: AdvPwmPins,
    /// 输入捕获：TIM5_CH1 = PA0（AF2）。
    pub timer_ic: TimerInputPins,
    /// 编码器：TIM5_CH1 = PA0（AF2） + TIM5_CH2 = PA1（AF2）。
    pub timer_encoder: TimerInputPins,
    /// 单脉冲：TIM1_CH1 = PA8（AF1）。
    pub timer_onepulse: PwmPins,
    pub pwm_pa0: PwmPins,
    /// PWM 输出：PA1 = TIM2_CH2（AF1）。
    pub pwm_pa1: PwmPins,
    /// PWM 输出：PA2 = TIM2_CH3（AF1）。
    pub pwm_pa2: PwmPins,
}

/// 高级定时器互补输出的板级描述（主输出 + 互补输出两个引脚）。
#[derive(Clone, Copy)]
pub struct AdvPwmPins {
    /// 实例（必须是高级定时器）。
    pub instance: crate::platform::stm32h743::timer::Instance,
    /// 通道。
    pub channel: crate::platform::stm32h743::timer::Channel,
    /// 主输出引脚（CHx）。
    pub pin: Pin,
    /// 主输出引脚的 AF。
    pub af: u8,
    /// 互补输出引脚（CHxN）。
    pub comp_pin: Pin,
    /// 互补输出引脚的 AF。
    pub comp_af: u8,
}

/// 定时器**输入**引脚描述（输入捕获 / 编码器用）。
#[derive(Clone, Copy)]
pub struct TimerInputPins {
    /// 实例。
    pub instance: crate::platform::stm32h743::timer::Instance,
    /// 通道（输入捕获用；编码器时为 CH1）。
    pub channel: crate::platform::stm32h743::timer::Channel,
    /// 输入引脚。
    pub pin: Pin,
    /// 该引脚上该通道的 AF。
    pub af: u8,
    /// 第二路输入（编码器的 CH2）；单路输入时为 `None`。
    pub pin2: Option<Pin>,
    /// 第二路输入的 AF。
    pub af2: u8,
}

/// 板级外设表（实例 + 引脚 + 默认配置的唯一事实来源）。
pub const BOARD_PERIPHERALS: BoardPeripherals = BoardPeripherals {
    i2c1: I2cPins {
        instance: i2c::Instance::I2c1,
        scl: pins::I2C1_SCL,
        sda: pins::I2C1_SDA,
        default_cfg: I2cConfig::new(DEFAULT_I2C_HZ),
    },
    spi1: SpiPins {
        instance: spi::Instance::Spi1,
        sck: pins::SPI1_SCK,
        miso: pins::SPI1_MISO,
        mosi: pins::SPI1_MOSI,
        cs: pins::SPI1_CS,
        // SPI1 的内核时钟是 per_ck（64 MHz），div_log2=3 → /8 → 8 MHz。
        default_cfg: spi::Config::mode0(3),
    },
    spi3: SpiPins {
        instance: spi::Instance::Spi3,
        sck: pins::SPI3_SCK,
        miso: pins::SPI3_MISO,
        mosi: pins::SPI3_MOSI,
        cs: pins::SPI3_CS,
        // SPI3 的内核时钟是 per_ck（64 MHz），div_log2=3 → /8 → 8 MHz。
        // 2026-12-26 实机：W25N01GV 在 8 MHz 下复位/读 ID/擦写/读回全部通过（见
        // docs/evidence/h743-nand-w25n01gv-*.log）。手册允许更高，但没有波形证据前不加速。
        default_cfg: spi::Config::mode0(3),
    },
    spi4: SpiPins {
        instance: spi::Instance::Spi4,
        sck: pins::SPI4_SCK,
        miso: pins::SPI4_MISO,
        mosi: pins::SPI4_MOSI,
        cs: pins::SPI4_CS,
        // SPI4 的内核时钟是 per_ck（64 MHz），div_log2=3 → /8 → 8 MHz。
        default_cfg: spi::Config::mode0(3),
    },
    pwm_pa3: PwmPins {
        instance: crate::platform::stm32h743::timer::Instance::Tim2,
        channel: crate::platform::stm32h743::timer::Channel::Ch4,
        pin: pins::PWM_PA3,
        af: pins::PWM_PA3_AF,
    },
    pwm_adv_tim1: AdvPwmPins {
        instance: crate::platform::stm32h743::timer::Instance::Tim1,
        channel: crate::platform::stm32h743::timer::Channel::Ch1,
        pin: pins::PWM_PA8,
        af: pins::PWM_PA8_AF,
        comp_pin: pins::PWM_PA7,
        comp_af: pins::PWM_PA7_AF,
    },
    timer_ic: TimerInputPins {
        instance: crate::platform::stm32h743::timer::Instance::Tim5,
        channel: crate::platform::stm32h743::timer::Channel::Ch1,
        pin: pins::PWM_PA0,
        af: 2,
        pin2: None,
        af2: 0,
    },
    timer_encoder: TimerInputPins {
        instance: crate::platform::stm32h743::timer::Instance::Tim5,
        channel: crate::platform::stm32h743::timer::Channel::Ch1,
        pin: pins::PWM_PA0,
        af: 2,
        pin2: Some(pins::PWM_PA1),
        af2: 2,
    },
    timer_onepulse: PwmPins {
        instance: crate::platform::stm32h743::timer::Instance::Tim1,
        channel: crate::platform::stm32h743::timer::Channel::Ch1,
        pin: pins::PWM_PA8,
        af: pins::PWM_PA8_AF,
    },
    pwm_pa0: PwmPins {
        instance: crate::platform::stm32h743::timer::Instance::Tim2,
        channel: crate::platform::stm32h743::timer::Channel::Ch1,
        pin: pins::PWM_PA0,
        af: pins::PWM_PA0_AF,
    },
    pwm_pa1: PwmPins {
        instance: crate::platform::stm32h743::timer::Instance::Tim2,
        channel: crate::platform::stm32h743::timer::Channel::Ch2,
        pin: pins::PWM_PA1,
        af: pins::PWM_PA1_AF,
    },
    pwm_pa2: PwmPins {
        instance: crate::platform::stm32h743::timer::Instance::Tim2,
        channel: crate::platform::stm32h743::timer::Channel::Ch3,
        pin: pins::PWM_PA2,
        af: pins::PWM_PA2_AF,
    },
};
