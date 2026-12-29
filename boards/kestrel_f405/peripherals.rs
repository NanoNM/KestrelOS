//! kestrel-f405 板级外设实例与引脚组织（**单一外设事实来源**，纯描述）。
//!
//! M3-1 规整化后，本文件是"这块板有哪些外设、各用什么实例/引脚、默认配置是什么"的**唯一位置**：
//! 能力不再由 `config.rs` 的 `has_*` 布尔重复表达；AF 号由
//! [`crate::platform::stm32f4::pinmux`] 唯一给出；驱动不得再写死引脚或 AF。
//!
//! 只列出**已有实机证据**的外设；实例枚举来自 `platform::stm32f4`（MCU 侧类型），
//! 引脚来自本板 `pins` 模块，默认配置来自 `platform::config`。Driver/Application 把这里的
//! 描述交给 HAL 适配器完成初始化。

use super::pins;
use crate::platform::Pin;
use crate::platform::config::{I2cConfig, SpiConfig, UartConfig, DEFAULT_I2C_HZ, DEFAULT_UART_BAUD};
use crate::platform::stm32f4::{i2c, spi, timer, uart};

/// 一组 UART 引脚 + 默认配置。
#[derive(Clone, Copy)]
pub struct UartPins {
    /// 使用的 USART 实例。
    pub instance: uart::Instance,
    /// TX。
    pub tx: Pin,
    /// RX。
    pub rx: Pin,
    /// 板级默认配置（应用可覆盖）。
    pub default_cfg: UartConfig,
}

/// 一组 SPI 引脚（含软件片选）+ 默认配置。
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
    /// 软件片选引脚（低有效）。
    pub cs: Pin,
    /// 板级默认配置（应用可覆盖）。
    pub default_cfg: SpiConfig,
}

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

/// 一组 PWM 输出引脚（单通道）。
///
/// 实例/通道/引脚/AF 四者的合法性由 [`crate::platform::stm32f4::pinmux::af_for_tim_instance`]
/// 复核，板级这里只做登记（**不猜 AF**；AF 号来自 DS8626 Rev 12 Table 9）。
#[derive(Clone, Copy)]
pub struct PwmPins {
    /// 使用的 TIM 实例。
    pub instance: timer::Instance,
    /// 通道。
    pub channel: timer::Channel,
    /// 输出引脚。
    pub pin: Pin,
    /// 该引脚上该通道的复用功能号（数据手册核对值）。
    pub af: u8,
}

/// 高级定时器互补对（主输出 + 互补输出）。
#[derive(Clone, Copy)]
pub struct AdvPwmPins {
    /// 主输出通道描述。
    pub main: PwmPins,
    /// 互补输出引脚（`CHxN`）。
    pub comp_pin: Pin,
    /// 互补输出引脚的 AF（数据手册核对值）。
    pub comp_af: u8,
}

/// 定时器输入类引脚（输入捕获 / 编码器）。
#[derive(Clone, Copy)]
pub struct TimerInputPins {
    /// 使用的 TIM 实例。
    pub instance: timer::Instance,
    /// 第一路输入通道。
    pub channel: timer::Channel,
    /// 第一路输入引脚。
    pub pin: Pin,
    /// 第一路输入引脚的 AF。
    pub af: u8,
    /// 第二路输入引脚（编码器 A/B；输入捕获时为 `None`）。
    pub pin2: Option<Pin>,
    /// 第二路输入引脚的 AF。
    pub af2: u8,
}

/// 本板可用外设集合。
#[derive(Clone, Copy)]
pub struct BoardPeripherals {
    /// USART1（PA9/PA10）。
    pub usart1: UartPins,
    /// SPI1（PA5/PA6/PA7 + 片选 PA4）。
    pub spi1: SpiPins,
    /// I2C1（PB8/PB7；DPS310 气压计 @0x76 挂在这条总线上，见 `devices.rs`）。
    pub i2c1: I2cPins,
    /// PWM：TIM3_CH1 = PC6（AF2）。
    pub pwm_pc6: PwmPins,
    /// PWM：TIM3_CH2 = PC7（AF2）。
    pub pwm_pc7: PwmPins,
    /// PWM：TIM3_CH3 = PC8（AF2）。
    pub pwm_pc8: PwmPins,
    /// PWM：TIM3_CH4 = PC9（AF2）。
    pub pwm_pc9: PwmPins,
    /// 高级 PWM 互补对：TIM1_CH1 = PA8（AF1）/ CH1N = PA7（AF1）。
    pub pwm_adv_tim1: AdvPwmPins,
    /// 输入捕获：TIM5_CH1 = PA0（AF2）。
    pub timer_ic: TimerInputPins,
    /// 编码器：TIM5_CH1/CH2 = PA0/PA1（均 AF2）。
    pub timer_encoder: TimerInputPins,
    /// 单脉冲：TIM1_CH1 = PA8（AF1）。
    pub timer_onepulse: PwmPins,
}

/// 板级外设表（实例 + 引脚 + 默认配置的唯一事实来源）。
pub const BOARD_PERIPHERALS: BoardPeripherals = BoardPeripherals {
    usart1: UartPins {
        instance: uart::Instance::Usart1,
        tx: pins::USART1_TX,
        rx: pins::USART1_RX,
        default_cfg: UartConfig::new(DEFAULT_UART_BAUD),
    },
    spi1: SpiPins {
        instance: spi::Instance::Spi1,
        sck: pins::SPI1_SCK,
        miso: pins::SPI1_MISO,
        mosi: pins::SPI1_MOSI,
        cs: pins::SPI1_CS,
        default_cfg: SpiConfig::mode0(4),
    },
    i2c1: I2cPins {
        instance: i2c::Instance::I2c1,
        scl: pins::I2C1_SCL,
        sda: pins::I2C1_SDA,
        default_cfg: I2cConfig::new(DEFAULT_I2C_HZ),
    },
    pwm_pc6: PwmPins {
        instance: timer::Instance::Tim3,
        channel: timer::Channel::Ch1,
        pin: pins::PWM_TIM3_CH1,
        af: 2,
    },
    pwm_pc7: PwmPins {
        instance: timer::Instance::Tim3,
        channel: timer::Channel::Ch2,
        pin: pins::PWM_TIM3_CH2,
        af: 2,
    },
    pwm_pc8: PwmPins {
        instance: timer::Instance::Tim3,
        channel: timer::Channel::Ch3,
        pin: pins::PWM_TIM3_CH3,
        af: 2,
    },
    pwm_pc9: PwmPins {
        instance: timer::Instance::Tim3,
        channel: timer::Channel::Ch4,
        pin: pins::PWM_TIM3_CH4,
        af: 2,
    },
    pwm_adv_tim1: AdvPwmPins {
        main: PwmPins {
            instance: timer::Instance::Tim1,
            channel: timer::Channel::Ch1,
            pin: pins::PWM_ADV_TIM1_CH1,
            af: 1,
        },
        comp_pin: pins::PWM_ADV_TIM1_CH1N,
        comp_af: 1,
    },
    timer_ic: TimerInputPins {
        instance: timer::Instance::Tim5,
        channel: timer::Channel::Ch1,
        pin: pins::TIMER_IC_CH1,
        af: 2,
        pin2: None,
        af2: 0,
    },
    timer_encoder: TimerInputPins {
        instance: timer::Instance::Tim5,
        channel: timer::Channel::Ch1,
        pin: pins::TIMER_ENC_A,
        af: 2,
        pin2: Some(pins::TIMER_ENC_B),
        af2: 2,
    },
    timer_onepulse: PwmPins {
        instance: timer::Instance::Tim1,
        channel: timer::Channel::Ch1,
        pin: pins::PWM_ADV_TIM1_CH1,
        af: 1,
    },
};