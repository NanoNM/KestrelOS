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
//! | LED1 | **PB12**，推挽输出、低电平点亮 | 原用户代码 `user/my_led.rs`（迁移前）声明，2026-12-21/22 实机运行；该示例已于 2026-12-24 删除 |
//! | LED2 | **PB13**，推挽输出、低电平点亮 | 同上 |
//! | 按键 BUTTON | **PD8**，上拉输入、按下读到低 | 同上 |
//! | USART1 | PA9 (TX) / PA10 (RX)，AF7 | H4/H6 实机验证（`m7.gpio_alt_and_nvic`、`m7.uart_config`） |
//! | SPI1 | PA5 (SCK) / PA6 (MISO) / PA7 (MOSI)，AF5；软件片选 **PA4** | H4/H7/`m7.hal_stm32f4` 实机验证 |
//! | I2C1 | **PB8** (SCL) / PB7 (SDA)，AF4 开漏 + 上拉 | 用户确认的板级接线（M3-4-D；原记录 PB6 已修正） |
//! | 气压计 | DPS310XTSA1，I2C1 地址 **0x76**，SDO 10 kΩ 下拉，无 IRQ 引脚 | 用户确认（M3-4-D；见 `devices.rs`） |
//! | 控制台 | SEGGER RTT（SWD） | 平台事实（F4 平台） |
//!
//! **没有的东西不会写在这里**：本板未确认的器件（SPI 从设备、第二个 I2C 器件等）不写进 Board，
//! 也不虚构（见 `docs/architecture/board-design.md`）。
//!
//! 已确认的器件列在 `devices.rs::DEVICES`（只描述连接事实，不含协议；Board 不依赖 Driver）。
//!
//! # 用法（M1.2 资源所有权）
//!
//! ```ignore
//! // 只由 runtime::boot 调用；第二次返回 Err(BoardError::AlreadyClaimed)。
//! let board = kestrel::board::Board::claim()?;
//! // Application 拆分成 move-only 资源（不写寄存器、不占用引脚），再逐个消费：
//! let res = board.split();
//! let led1: HalLedOutput = res.led1.into_output()?;      // 占用 PB12（PinClaim）并配成输出
//! let spi1 = res.spi1.into_device(cfg)?;                 // 占用 SPI1 实例 + PA5/6/7 + PA4(CS)
//! ```
//!
//! `Board` 本身 `!Copy`/`!Clone`、字段私有；`Led/SpiPins/...` 描述类型不再对外公开，应用只能
//! 经 `split()` 得到资源包装并消费之。所有占用规则见 `docs/architecture/m1-2-ownership-design.md`。
//!
//! 用户换板只需新增一个同样形状的 Board 模块，并在 `Cargo.toml` 里选对应 `board-*` feature。

#[cfg(not(all(
    feature = "hal",
    feature = "arch-armv7m",
    feature = "platform-stm32f4"
)))]
compile_error!("board-kestrel-f405 需要 hal + arch-armv7m + platform-stm32f4 家族（platform-stm32f405 或 platform-stm32f407）");

mod config;
mod devices;
mod peripherals;
mod pins;

pub use config::{BoardConfig, CLOCK};
pub use devices::{DEVICES, DeviceLink, DeviceSpec};

use core::sync::atomic::{AtomicBool, Ordering};

use crate::hal::HalError;
use crate::hal::stm32f4::{
    CaptureChannel, DwtDelay, EncoderChannel, GpioInput, GpioOutput, I2c, OnePulseChannel,
    PwmChannel, Serial, Spi, SpiDeviceCs, spi_device,
};
use crate::platform::Pin;
use crate::platform::config::{I2cConfig, SpiConfig, UartConfig};
use crate::platform::gpio::Pull;

use peripherals::{BoardPeripherals, I2cPins, SpiPins, UartPins};

// ---------------------------------------------------------------------------
// 板级描述（私有：不对外暴露可复制的"资源描述"，只能经 Board::split 得到资源包装）
// ---------------------------------------------------------------------------

/// LED 资源描述（引脚 + 有效电平）。
#[derive(Clone, Copy)]
struct Led {
    /// 引脚标号（由 Platform 翻译成寄存器地址）。
    pin: Pin,
    /// 低电平点亮（板上确认）。
    active_low: bool,
}

/// 按键资源描述（引脚 + 内部上拉/按下电平）。
#[derive(Clone, Copy)]
struct Button {
    /// 引脚标号。
    pin: Pin,
    /// 使用内部上拉（按键另一端接地）。
    pull_up: bool,
}

/// 板级 LED 集合。
#[derive(Clone, Copy)]
struct Leds {
    led1: Led,
    led2: Led,
}

// ---------------------------------------------------------------------------
// Board：全局唯一获取（!Copy/!Clone）
// ---------------------------------------------------------------------------

/// 本板通过 HAL 适配器提供的 LED 输出句柄类型（STM32F4 真实引脚，`!Copy`）。
pub type HalLedOutput = GpioOutput;
/// 本板通过 HAL 适配器提供的按键输入句柄类型（STM32F4 真实引脚，`!Copy`）。
pub type HalButtonInput = GpioInput;
/// 本板 I2C1 的总线句柄类型（HAL 适配器，`!Copy`）。
///
/// 应用/驱动只需要这个类型名（以及它的 `embedded_hal::i2c::I2c` 能力）；具体是哪个 MCU 的
/// 适配器由 Board 选型决定——应用代码不写平台路径（见 `run.sh --check` 的 `applications/` 纯度检查）。
pub type HalI2cBus = I2c;
/// 本板 HAL 的阻塞延时类型（DWT 周期计数器忙等，`Copy`；实现 `embedded_hal::delay::DelayNs`）。
pub type HalDelay = DwtDelay;
/// 本板 HAL 延时类型的一个值（`DwtDelay` 是单元结构体；类型别名不能当值用，所以这里给常量）。
pub const HAL_DELAY: HalDelay = DwtDelay;

/// 本人才可获取一次的板级资源令牌。
///
/// **不再 `Copy`/`Clone`，字段私有**：`Board::claim()` 全局只成功一次；之后只能 `split()` 成
/// move-only 的资源包装并逐个消费。无法再通过 `Board::take().led_output(..)` 反复取同一引脚。
pub struct Board {
    name: &'static str,
    config: BoardConfig,
    leds: Leds,
    button: Button,
    peripherals: BoardPeripherals,
}

/// 板级错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardError {
    /// 板上没有该资源（未焊接/未验证）。
    NotPresent,
    /// 该资源需要的外设在这个芯片/平台不可用。
    Unsupported,
    /// `Board::claim()` 已经成功调用过一次（Board 是全局唯一资源）。
    AlreadyClaimed,
}

/// `Board::claim()` 的全局唯一标志（单核原子即可；不依赖内核，保持 Board→HAL 的分层方向）。
static BOARD_CLAIMED: AtomicBool = AtomicBool::new(false);

impl Board {
    /// 获取本板资源：**全局只成功一次**；第二次返回 `Err(BoardError::AlreadyClaimed)`。
    ///
    /// 只由 `runtime::boot` 在平台初始化之后调用，并立即按值传给 `application::main(board)`。
    /// 应用/任务不得调用本函数（`run.sh --check` 的纯度检查会拒绝 applications/ 里出现它）。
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
                peripherals: peripherals::BOARD_PERIPHERALS,
            }),
            Err(_) => Err(BoardError::AlreadyClaimed),
        }
    }

    /// 板名（启动横幅/日志用）。
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// 板级配置快照（纯值，无资源）。
    pub fn config(&self) -> BoardConfig {
        self.config
    }

    /// 本板**已确认存在**的器件连接表（M3-4-D 起 1 条：DPS310 气压计 @0x76）。
    ///
    /// 只读；不构造任何驱动句柄（Board 不依赖 Driver 模块，见
    /// `docs/architecture/m3-4-driver-design.md` §6.3）。应用按 `driver` 名/`name` 找到条目，
    /// 用 `link` 里的地址取设备句柄，再显式初始化驱动（Q9）。
    pub fn devices(&self) -> &'static [DeviceSpec] {
        DEVICES
    }

    /// 拆分成 move-only 的板级资源（**纯描述 → 资源包装；不写寄存器、不占用引脚**）。
    ///
    /// 每个资源只能被消费一次（`into_output`/`into_input`/`into_bus`/`into_device`/`into_serial`/
    /// `into_i2c`）；未消费的资源直接 `Drop` 即可，不产生任何硬件动作。
    pub fn split(self) -> BoardResources {
        let Board {
            leds,
            button,
            peripherals,
            ..
        } = self;
        BoardResources {
            led1: LedResource { led: leds.led1 },
            led2: LedResource { led: leds.led2 },
            button: ButtonResource { button },
            spi1: Spi1Resource {
                pins: peripherals.spi1,
            },
            usart1: Usart1Resource {
                pins: peripherals.usart1,
            },
            i2c1: I2c1Resource {
                pins: peripherals.i2c1,
            },
            pwm_pc6: PwmResource {
                pins: peripherals.pwm_pc6,
            },
            pwm_pc7: PwmResource {
                pins: peripherals.pwm_pc7,
            },
            pwm_pc8: PwmResource {
                pins: peripherals.pwm_pc8,
            },
            pwm_pc9: PwmResource {
                pins: peripherals.pwm_pc9,
            },
            pwm_adv_tim1: PwmAdvResource {
                main: peripherals.pwm_adv_tim1.main,
                comp_pin: peripherals.pwm_adv_tim1.comp_pin,
                comp_af: peripherals.pwm_adv_tim1.comp_af,
            },
            timer_ic: TimerIcResource {
                pins: peripherals.timer_ic,
            },
            timer_encoder: TimerEncoderResource {
                pins: peripherals.timer_encoder,
            },
            timer_onepulse: TimerOnePulseResource {
                pins: peripherals.timer_onepulse,
            },
        }
    }
}

/// `Board::split()` 的产物：每项都是 `!Copy` 的资源包装，只能被一个任务/驱动消费一次。
pub struct BoardResources {
    /// LED1（PB12，低有效）。
    pub led1: LedResource,
    /// LED2（PB13，低有效）。
    pub led2: LedResource,
    /// 按键（PD8，上拉输入）。
    pub button: ButtonResource,
    /// SPI1（PA5/6/7 + 软件片选 PA4）。
    pub spi1: Spi1Resource,
    /// USART1（PA9/PA10）。
    pub usart1: Usart1Resource,
    /// I2C1（PB8/PB7，DPS310 @0x76）。
    pub i2c1: I2c1Resource,
    /// PWM 输出：PC6 = TIM3_CH1（AF2）。
    pub pwm_pc6: PwmResource,
    /// PWM 输出：PC7 = TIM3_CH2（AF2）。
    pub pwm_pc7: PwmResource,
    /// PWM 输出：PC8 = TIM3_CH3（AF2）。
    pub pwm_pc8: PwmResource,
    /// PWM 输出：PC9 = TIM3_CH4（AF2）。
    pub pwm_pc9: PwmResource,
    /// 高级定时器互补对：TIM1_CH1 = PA8 / CH1N = PA7（均 AF1）。
    pub pwm_adv_tim1: PwmAdvResource,
    /// 输入捕获：TIM5_CH1 = PA0（AF2）。
    pub timer_ic: TimerIcResource,
    /// 编码器：TIM5_CH1/CH2 = PA0/PA1（均 AF2）。
    pub timer_encoder: TimerEncoderResource,
    /// 单脉冲：TIM1_CH1 = PA8（AF1）。
    pub timer_onepulse: TimerOnePulseResource,
}

// ---------------------------------------------------------------------------
// Timer/PWM 资源包装（TIMER-PWM-FINAL-001 P5）
//
// 全部依据 DS8626 Rev 12 Table 9 的 AF 表（`pinmux::af_for_tim*`），并在消费时**再核对一次**
// AF，确保板级描述与 pinmux 表不会失步；引脚占用走 `hal::pin::PinClaim`，实例/通道占用由
// HAL 句柄（`PwmChannel`/`CaptureChannel`/…）负责。
//
// **证据状态**：F405 板没有 Timer 实机日志（无第二块开发板/探针），这些资源只做了数据手册
// 核对 + 编译验证；能力矩阵一律标 NOT VERIFIED。
// ---------------------------------------------------------------------------

/// PWM 输出资源（`!Copy`）。
pub struct PwmResource {
    pins: peripherals::PwmPins,
}

impl PwmResource {
    /// 引脚（只读诊断）。
    pub fn pin(&self) -> Pin {
        self.pins.pin
    }

    /// 该引脚上该通道的 AF（只读诊断）。
    pub fn af(&self) -> u8 {
        self.pins.af
    }

    /// 占用引脚（AF 复用推挽）并创建 PWM 通道。
    pub fn into_channel(self, freq_hz: u32, duty_permille: u16) -> Result<PwmChannel, HalError> {
        if crate::platform::stm32f4::pinmux::af_for_tim_instance(
            self.pins.instance,
            self.pins.channel,
            self.pins.pin,
        ) != Some(self.pins.af)
        {
            return Err(HalError::Config);
        }
        if !crate::platform::gpio::init_alt(
            self.pins.pin,
            self.pins.af,
            crate::platform::gpio::AltDrive::PushPull,
            crate::platform::gpio::Pull::None,
        ) {
            return Err(HalError::Config);
        }
        let claim = crate::hal::pin::PinClaim::claim(port_of(self.pins.pin)?, self.pins.pin.number)?;
        PwmChannel::new(
            self.pins.instance,
            self.pins.channel,
            freq_hz,
            duty_permille,
        )
        .map(|ch| ch.with_pin_claim(claim))
    }
}

/// 高级定时器互补输出资源（`!Copy`）。
///
/// 返回 `(PwmChannel, PinClaim)`：第二个值是**互补引脚**的占用（`PwmChannel` 只能挂一个
/// 引脚占用），调用方必须保持它活着。
pub struct PwmAdvResource {
    main: peripherals::PwmPins,
    comp_pin: Pin,
    comp_af: u8,
}

impl PwmAdvResource {
    /// 主输出引脚（诊断）。
    pub fn pin(&self) -> Pin {
        self.main.pin
    }

    /// 互补输出引脚（诊断）。
    pub fn complementary_pin(&self) -> Pin {
        self.comp_pin
    }

    /// 占用两个引脚并创建一个高级定时器 PWM 通道。
    pub fn into_channel(
        self,
        freq_hz: u32,
        duty_permille: u16,
    ) -> Result<(PwmChannel, crate::hal::pin::PinClaim), HalError> {
        use crate::platform::stm32f4::pinmux;
        if pinmux::af_for_tim_instance(self.main.instance, self.main.channel, self.main.pin)
            != Some(self.main.af)
        {
            return Err(HalError::Config);
        }
        if pinmux::af_for_tim_complementary(self.main.instance, self.main.channel, self.comp_pin)
            != Some(self.comp_af)
        {
            return Err(HalError::Config);
        }
        for (pin, af) in [(self.main.pin, self.main.af), (self.comp_pin, self.comp_af)] {
            if !crate::platform::gpio::init_alt(
                pin,
                af,
                crate::platform::gpio::AltDrive::PushPull,
                crate::platform::gpio::Pull::None,
            ) {
                return Err(HalError::Config);
            }
        }
        let main_claim =
            crate::hal::pin::PinClaim::claim(port_of(self.main.pin)?, self.main.pin.number)?;
        let comp_claim =
            crate::hal::pin::PinClaim::claim(port_of(self.comp_pin)?, self.comp_pin.number)?;
        let ch = PwmChannel::new(
            self.main.instance,
            self.main.channel,
            freq_hz,
            duty_permille,
        )
        .map(|ch| ch.with_pin_claim(main_claim))?;
        Ok((ch, comp_claim))
    }
}

/// 输入捕获资源（`!Copy`）。
pub struct TimerIcResource {
    pins: peripherals::TimerInputPins,
}

impl TimerIcResource {
    /// 输入引脚（诊断）。
    pub fn pin(&self) -> Pin {
        self.pins.pin
    }

    /// 占用输入引脚并创建输入捕获句柄。
    pub fn into_capture(
        self,
        edge: crate::hal::timer::Edge,
    ) -> Result<(CaptureChannel, crate::hal::pin::PinClaim), HalError> {
        if crate::platform::stm32f4::pinmux::af_for_tim_instance(
            self.pins.instance,
            self.pins.channel,
            self.pins.pin,
        ) != Some(self.pins.af)
        {
            return Err(HalError::Config);
        }
        if !crate::platform::gpio::init_alt(
            self.pins.pin,
            self.pins.af,
            crate::platform::gpio::AltDrive::PushPull,
            crate::platform::gpio::Pull::None,
        ) {
            return Err(HalError::Config);
        }
        let claim = crate::hal::pin::PinClaim::claim(port_of(self.pins.pin)?, self.pins.pin.number)?;
        let ch = CaptureChannel::new(self.pins.instance, self.pins.channel, edge)?;
        Ok((ch, claim))
    }
}

/// 编码器资源（`!Copy`，两路输入）。
pub struct TimerEncoderResource {
    pins: peripherals::TimerInputPins,
}

impl TimerEncoderResource {
    /// 第一路输入引脚。
    pub fn pin(&self) -> Pin {
        self.pins.pin
    }

    /// 第二路输入引脚（`None` = 板级未提供）。
    pub fn pin2(&self) -> Option<Pin> {
        self.pins.pin2
    }

    /// 占用两路输入引脚并创建编码器句柄。
    pub fn into_encoder(
        self,
        invert: bool,
    ) -> Result<
        (
            EncoderChannel,
            crate::hal::pin::PinClaim,
            crate::hal::pin::PinClaim,
        ),
        HalError,
    > {
        use crate::platform::stm32f4::pinmux;
        let second = self.pins.pin2.ok_or(HalError::Config)?;
        let tim = tim_of(self.pins.instance)?;
        if pinmux::af_for_tim(tim, pinmux::TimChannel::Ch1, self.pins.pin) != Some(self.pins.af) {
            return Err(HalError::Config);
        }
        if pinmux::af_for_tim(tim, pinmux::TimChannel::Ch2, second) != Some(self.pins.af2) {
            return Err(HalError::Config);
        }
        for (pin, af) in [(self.pins.pin, self.pins.af), (second, self.pins.af2)] {
            if !crate::platform::gpio::init_alt(
                pin,
                af,
                crate::platform::gpio::AltDrive::PushPull,
                crate::platform::gpio::Pull::None,
            ) {
                return Err(HalError::Config);
            }
        }
        let c1 = crate::hal::pin::PinClaim::claim(port_of(self.pins.pin)?, self.pins.pin.number)?;
        let c2 = crate::hal::pin::PinClaim::claim(port_of(second)?, second.number)?;
        let ch = EncoderChannel::new(self.pins.instance, invert)?;
        Ok((ch, c1, c2))
    }
}

/// 单脉冲资源（`!Copy`）。
///
/// 与 H743 板一致：`OnePulseChannel` 只停计数并置 `UIF`，**不驱动引脚**；
/// 要引脚波形需把通道配成 PWM + `OPM`（本仓库尚未提供该组合，NOT VERIFIED）。
pub struct TimerOnePulseResource {
    pins: peripherals::PwmPins,
}

impl TimerOnePulseResource {
    /// 该资源指向的引脚（诊断；本句柄不驱动它）。
    pub fn pin(&self) -> Pin {
        self.pins.pin
    }

    /// 创建单脉冲句柄（占用整个实例）。
    pub fn into_one_pulse(self) -> Result<OnePulseChannel, HalError> {
        OnePulseChannel::new(self.pins.instance)
    }
}

fn port_of(pin: Pin) -> Result<u8, HalError> {
    match pin.port {
        crate::platform::Port::A => Ok(0),
        crate::platform::Port::B => Ok(1),
        crate::platform::Port::C => Ok(2),
        crate::platform::Port::D => Ok(3),
        _ => Err(HalError::Config),
    }
}

/// `timer::Instance` → pinmux 的 [`crate::platform::stm32f4::pinmux::Tim`]。
fn tim_of(
    inst: crate::platform::stm32f4::timer::Instance,
) -> Result<crate::platform::stm32f4::pinmux::Tim, HalError> {
    use crate::platform::stm32f4::pinmux::Tim;
    use crate::platform::stm32f4::timer::Instance;
    Ok(match inst {
        Instance::Tim1 => Tim::Tim1,
        Instance::Tim2 => Tim::Tim2,
        Instance::Tim3 => Tim::Tim3,
        Instance::Tim4 => Tim::Tim4,
        Instance::Tim5 => Tim::Tim5,
        Instance::Tim8 => Tim::Tim8,
    })
}

// ---------------------------------------------------------------------------
// 资源包装（!Copy/!Clone；消费式初始化）
// ---------------------------------------------------------------------------

/// LED 资源包装（`!Copy`）。`into_output()` 消费它：占用引脚、配置推挽输出、初始为熄灭电平。
pub struct LedResource {
    led: Led,
}

impl LedResource {
    /// 引脚标号（只读诊断）。
    pub fn pin(&self) -> Pin {
        self.led.pin
    }
    /// 是否低电平点亮（只读诊断）。
    pub fn is_active_low(&self) -> bool {
        self.led.active_low
    }
    /// 占用引脚并配置为推挽输出（初始电平 = 熄灭：低有效 → 输出高）。
    pub fn into_output(self) -> Result<HalLedOutput, HalError> {
        HalLedOutput::new(self.led.pin, self.led.active_low)
    }
}

/// 按键资源包装（`!Copy`）。`into_input()` 消费它：占用引脚并配置输入（上拉）。
pub struct ButtonResource {
    button: Button,
}

impl ButtonResource {
    /// 引脚标号（只读诊断）。
    pub fn pin(&self) -> Pin {
        self.button.pin
    }
    /// 占用引脚并配置为输入（板上按键另一端接地 → 内部上拉）。
    pub fn into_input(self) -> Result<HalButtonInput, HalError> {
        let pull = if self.button.pull_up {
            Pull::Up
        } else {
            Pull::None
        };
        HalButtonInput::new(self.button.pin, pull)
    }
}

/// SPI1 资源包装（`!Copy`）。
///
/// 硬件占用发生在消费时：`into_bus` 占用 SPI1 实例 + PA5/6/7；`into_parts` 额外占用 PA4（CS 输出）；
/// `into_device` = 二者合一，得到**独占**总线 + 片选的 `SpiDevice`（单设备场景）。
/// 多设备共享同一总线需要额外的片选引脚（本板只描述了一路已验证的 CS = PA4），由应用自行
/// 通过 `GpioOutput::new` 占用空闲引脚后用 `hal::spi::SharedSpiBus` 组合（HAL 能力演示，不属于
/// Board 已验证资源）。
pub struct Spi1Resource {
    pins: SpiPins,
}

impl Spi1Resource {
    /// 只初始化并占用 SPI1 总线（PA5/6/7）；PA4 留给调用方自行处理。
    pub fn into_bus(self, cfg: SpiConfig) -> Result<Spi, HalError> {
        Spi::init(
            self.pins.instance,
            self.pins.sck,
            self.pins.miso,
            self.pins.mosi,
            cfg,
        )
    }
    /// 板级默认配置启动总线（M3-1：默认值来自 `BOARD_PERIPHERALS`，不散落在应用里）。
    pub fn into_bus_default(self) -> Result<Spi, HalError> {
        let cfg = self.pins.default_cfg;
        self.into_bus(cfg)
    }
    /// 占用 SPI1 总线 + PA4 片选输出（初始高 = 未选中），返回 `(总线, 片选)`。
    pub fn into_parts(self, cfg: SpiConfig) -> Result<(Spi, GpioOutput), HalError> {
        let cs_pin = self.pins.cs;
        let bus = self.into_bus(cfg)?;
        let cs = GpioOutput::new(cs_pin, true)?;
        Ok((bus, cs))
    }
    /// 独占式设备：总线 + PA4 片选（`CsSpiDevice`，`!Copy`，总线被 move 进设备）。
    pub fn into_device(self, cfg: SpiConfig) -> Result<SpiDeviceCs, HalError> {
        let (bus, cs) = self.into_parts(cfg)?;
        Ok(spi_device(bus, cs))
    }
    /// 独占式设备（板级默认配置）。
    pub fn into_device_default(self) -> Result<SpiDeviceCs, HalError> {
        let cfg = self.pins.default_cfg;
        self.into_device(cfg)
    }
}

/// USART1 资源包装（`!Copy`）。`into_serial(cfg)` 占用 USART1 实例 + PA9/PA10。
pub struct Usart1Resource {
    pins: UartPins,
}

impl Usart1Resource {
    /// 占用引脚并初始化 USART1（当前 8N1；轮询/有界等待）。
    pub fn into_serial(self, cfg: UartConfig) -> Result<Serial, HalError> {
        Serial::init_with(self.pins.instance, self.pins.tx, self.pins.rx, cfg)
    }
    /// 板级默认配置（115200 8N1，来自 `BOARD_PERIPHERALS`）。
    pub fn into_serial_default(self) -> Result<Serial, HalError> {
        let cfg = self.pins.default_cfg;
        self.into_serial(cfg)
    }
}

/// I2C1 资源包装（`!Copy`）。`into_i2c(cfg)` 占用 I2C1 实例 + PB8/PB7。
pub struct I2c1Resource {
    pins: I2cPins,
}

impl I2c1Resource {
    /// 占用引脚并初始化 I2C1（7 位地址，有界等待）。
    pub fn into_i2c(self, cfg: I2cConfig) -> Result<HalI2cBus, HalError> {
        I2c::init_with(self.pins.instance, self.pins.scl, self.pins.sda, cfg)
    }
    /// 板级默认配置（100 kHz，来自 `BOARD_PERIPHERALS`）。
    pub fn into_i2c_default(self) -> Result<HalI2cBus, HalError> {
        let cfg = self.pins.default_cfg;
        self.into_i2c(cfg)
    }
}
