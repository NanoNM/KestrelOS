//! # XH-H743 Board（`boards/XHH743/`）—— 板级硬件描述与资源组织（**最小路径：只做 I2C**）
//!
//! 本模块只描述**这块板子上真实存在的硬件**并提供给 Application 使用的资源句柄；
//! 它**不做任何 GPIO/寄存器操作**（那是 Platform 的职责），也不实现器件协议（Driver 的职责）。
//!
//! # 板级事实来源
//!
//! | 事实 | 值 | 依据 |
//! | --- | --- | --- |
//! | 芯片 | STM32H743IIT6（Cortex-M7，DBGMCU DEV_ID 0x450） | 实机 SWD：`DBGMCU_IDCODE=0x20036450` |
//! | 时钟 | HSE **8 MHz** → PLL1 → **64 MHz**，tick 1 kHz | 实机 `m7h.clock_hse_pll`（`docs/hardware-validation.md` §3） |
//! | I2C1 | **PB6 (SCL) / PB7 (SDA)**，AF4，开漏 + 上拉 | 实机 `m7h.i2c_config` / `m7h.i2c_transfer`（2026-12-26） |
//! | 气压计 | **BMP388**，I2C1 地址 **0x76**（SDO 拉低） | 实机读 CHIP_ID `0x50` + 用户确认（2026-12-26） |
//! | 控制台 | SEGGER RTT（SWD） | 平台事实 |
//! | LED | PC13 低电平点亮 | 用户声明（2026-12-19 实机）；**本 Board 不提供 LED 资源**（H743 尚无 HAL GPIO 适配器） |
//!
//! **没有的东西不会写在这里**：本板的 SPI/USART 没有任何 H743 驱动（平台只有 `i2c`），因此不描述、
//! 也不虚构（见 `docs/architecture/board-design.md`）。LED PC13 是已确认硬件，但最小路径下不暴露
//! 句柄——等 H743 HAL 适配器（`hal::stm32h743`）落地后再补 `into_output()`。
//!
//! # 用法（M1.2 资源所有权）
//!
//! ```ignore
//! // 只由 runtime::boot 调用；第二次返回 Err(BoardError::AlreadyClaimed)。
//! let board = kestrel::board::Board::claim()?;
//! let res = board.split();
//! let bus = res.i2c1.into_i2c_default()?;   // 初始化 I2C1（PB6/PB7，100 kHz）
//! bus.probe(0x76)?;                          // 探测气压计
//! ```
//!
//! `Board` 本身 `!Copy`/`!Clone`、字段私有；`split()` 产物是 move-only 的资源包装，只能消费一次。

#[cfg(not(all(
    feature = "hal",
    feature = "arch-armv7m",
    feature = "platform-stm32h743"
)))]
compile_error!("board-xh-h743 需要 hal + arch-armv7m + platform-stm32h743");

mod config;
mod devices;
mod peripherals;
mod pins;

pub use config::{BoardConfig, CLOCK};
pub use devices::{DEVICES, DeviceLink, DeviceSpec};

use core::sync::atomic::{AtomicBool, Ordering};

use crate::hal::stm32h743::{spi_device, DwtDelay, GpioOutput, I2c as HalI2c, Spi, SpiDeviceCs};
use crate::hal::HalError;
use crate::platform::config::I2cConfig;
use crate::platform::stm32h743::i2c;

use peripherals::{BoardPeripherals, I2cPins, PwmPins, SpiPins, TimerInputPins};

// ---------------------------------------------------------------------------
// Board：全局唯一获取（!Copy/!Clone）
// ---------------------------------------------------------------------------

/// 本板 I2C1 的总线句柄类型：HAL 适配器 `hal::stm32h743::I2c`（实现
/// `embedded_hal::i2c::I2c<SevenBitAddress>`，并保留 H743 的 `probe/write_read/recover`）。
pub type HalI2cBus = HalI2c;

/// 本板 I2C 的错误类型：HAL 统一错误 [`HalError`].
pub type HalI2cError = crate::hal::HalError;

/// 本板 HAL 的阻塞延时类型（DWT 周期计数器忙等，`Copy`；实现 `embedded_hal::delay::DelayNs`）。
///
/// 与 F405 板同名同语义（`boards/kestrel_f405` 的 `HalDelay`）：频率取
/// `platform::core_clock_hz()`（H743 上就是 `clock::sysclk_hz()`），所以 64 MHz / 以后的
/// 更高频方案都不用改这里。驱动只需要 `DelayNs` 的对象，例如
/// `Bmp388::new(dev, HAL_DELAY, cfg)`。
pub type HalDelay = DwtDelay;

/// 本板 HAL 延时类型的一个值（`DwtDelay` 是单元结构体；类型别名不能当值用，所以这里给常量）。
pub const HAL_DELAY: HalDelay = DwtDelay;

/// 本人才可获取一次的板级资源令牌。
///
/// **不 `Copy`/`Clone`，字段私有**：`Board::claim()` 全局只成功一次；之后只能 `split()` 成
/// move-only 的资源包装并逐个消费。
pub struct Board {
    name: &'static str,
    config: BoardConfig,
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

/// `Board::claim()` 的全局唯一标志（单核原子即可；不依赖内核，保持 Board→Platform 的分层方向）。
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

    /// 本板**已确认存在**的器件连接表（1 条：BMP388 气压计 @0x76）。
    ///
    /// 只读；不构造任何驱动句柄（Board 不依赖 Driver 模块）。应用按 `driver` 名/`name` 找到条目，
    /// 用 `link` 里的地址取设备句柄，再显式初始化驱动。
    pub fn devices(&self) -> &'static [DeviceSpec] {
        DEVICES
    }

    /// 拆分成 move-only 的板级资源（**纯描述 → 资源包装；不写寄存器、不占用引脚**）。
    pub fn split(self) -> BoardResources {
        let Board {
            peripherals,
            ..
        } = self;
        BoardResources {
            i2c1: I2c1Resource {
                pins: peripherals.i2c1,
            },
            spi1: Spi1Resource {
                pins: peripherals.spi1,
            },
            spi3: Spi3Resource {
                pins: peripherals.spi3,
            },
            spi4: Spi4Resource {
                pins: peripherals.spi4,
            },
            pwm_pa3: PwmResource {
                pins: peripherals.pwm_pa3,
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
            pwm_adv_tim1: PwmAdvResource {
                main: PwmPins {
                    instance: peripherals.pwm_adv_tim1.instance,
                    channel: peripherals.pwm_adv_tim1.channel,
                    pin: peripherals.pwm_adv_tim1.pin,
                    af: peripherals.pwm_adv_tim1.af,
                },
                comp_pin: peripherals.pwm_adv_tim1.comp_pin,
                comp_af: peripherals.pwm_adv_tim1.comp_af,
            },
            pwm_pa0: PwmResource {
                pins: peripherals.pwm_pa0,
            },
            pwm_pa1: PwmResource {
                pins: peripherals.pwm_pa1,
            },
            pwm_pa2: PwmResource {
                pins: peripherals.pwm_pa2,
            },
        }
    }
}

/// `Board::split()` 的产物：每项都是 `!Copy` 的资源包装，只能被一个任务/驱动消费一次。
pub struct BoardResources {
    /// I2C1（PB6/PB7，BMP388 @0x76）。
    pub i2c1: I2c1Resource,
    /// SPI1（PA5 SCK / PA6 MISO / PA7 MOSI + PA4 片选；ICM42688 SPI IMU）。
    pub spi1: Spi1Resource,
    /// SPI3（PC10 SCK / PC11 MISO / PB2 MOSI + PA15 片选；W25N01GV SPI NAND）。
    pub spi3: Spi3Resource,
    /// SPI4（PE12 SCK / PE13 MISO / PE14 MOSI + PE11 片选；ICM42688 SPI IMU）。
    pub spi4: Spi4Resource,
    /// PWM 输出：PA3 = TIM2_CH4（AF1）。
    pub pwm_pa3: PwmPa3Resource,
    /// 高级定时器互补对：TIM1_CH1 = PA8 / CH1N = PA7（均 AF1）。
    pub pwm_adv_tim1: PwmAdvResource,
    /// 输入捕获：TIM5_CH1 = PA0（AF2）。
    pub timer_ic: TimerIcResource,
    /// 编码器：TIM5_CH1/CH2 = PA0/PA1（均 AF2）。
    pub timer_encoder: TimerEncoderResource,
    /// 单脉冲：TIM1_CH1 = PA8（AF1）。
    pub timer_onepulse: TimerOnePulseResource,
    /// PWM 输出：PA0 = TIM2_CH1（AF1）。
    pub pwm_pa0: PwmResource,
    /// PWM 输出：PA1 = TIM2_CH2（AF1）。
    pub pwm_pa1: PwmResource,
    /// PWM 输出：PA2 = TIM2_CH3（AF1）。
    pub pwm_pa2: PwmResource,
}

/// PWM 输出资源（**首个实机测试引脚 PA3**，设计书 §八）。
///
/// 消费时把 PA3 配成该通道的复用功能（AF1，来自 `pinmux::af_for_tim`），再创建
/// `hal::stm32h743::PwmChannel`（它负责占用实例/通道并配置时基与占空比）。
pub struct PwmResource {
    pins: PwmPins,
}

/// 兼容别名：原本只有 PA3 一个资源，现在一个通用类型 `PwmResource` 同时表示
/// PA0/PA1/PA2/PA3 四个通道（同属 TIM2，共享周期）。向后兼容保留。
pub type PwmPa3Resource = PwmResource;

impl PwmResource {
    /// 引脚（只读诊断）。
    pub fn pin(&self) -> crate::platform::Pin {
        self.pins.pin
    }

    /// 该引脚上该通道的 AF（只读诊断）。
    pub fn af(&self) -> u8 {
        self.pins.af
    }

    /// 占用引脚（AF 复用推挽）并创建 PWM 通道。
    pub fn into_channel(
        self,
        freq_hz: u32,
        duty_permille: u16,
    ) -> Result<crate::hal::stm32h743::PwmChannel, HalError> {
        // 再核对一次 AF：pinmux 是唯一事实来源，若不一致说明板级描述与 pinmux 不同步。
        match crate::platform::stm32h743::pinmux::af_for_tim_instance(
            self.pins.instance,
            self.pins.channel,
            self.pins.pin,
        ) {
            Some(af) if af == self.pins.af => {}
            _ => return Err(HalError::Config),
        }
        if !crate::platform::stm32h743::gpio::init_alt(
            self.pins.pin,
            self.pins.af,
            crate::platform::stm32h743::gpio::AltDrive::PushPull,
            crate::platform::stm32h743::gpio::Pull::None,
            crate::platform::stm32h743::gpio::OutputSpeed::VeryHigh,
        ) {
            return Err(HalError::Config);
        }
        // 登记输出引脚的 HAL 占用（避免别处再配同一引脚；已知缺口在此补上）。
        let port_index = match self.pins.pin.port {
            crate::platform::Port::A => 0u8,
            crate::platform::Port::B => 1,
            crate::platform::Port::C => 2,
            crate::platform::Port::D => 3,
            _ => return Err(HalError::Config),
        };
        let pin_claim = crate::hal::pin::PinClaim::claim(port_index, self.pins.pin.number)?;
        crate::hal::stm32h743::PwmChannel::new(
            self.pins.instance,
            self.pins.channel,
            freq_hz,
            duty_permille,
        )
        .map(|ch| ch.with_pin_claim(pin_claim))
    }
}

/// 高级定时器互补输出资源（`!Copy`）。
///
/// 消费时：主输出引脚（PA8）按 pinmux 复核 AF 后配成复用，互补引脚（PA7）
/// 同样按 `af_for_tim_complementary` 复核后配成复用。两个引脚都申请 `PinClaim`；
/// 因 `PwmChannel` 只能挂一个引脚占用，互补引脚的占用由调用方保持。
pub struct PwmAdvResource {
    main: PwmPins,
    comp_pin: crate::platform::Pin,
    comp_af: u8,
}

impl PwmAdvResource {
    /// 主输出引脚（诊断）。
    pub fn pin(&self) -> crate::platform::Pin {
        self.main.pin
    }

    /// 互补输出引脚（诊断）。
    pub fn complementary_pin(&self) -> crate::platform::Pin {
        self.comp_pin
    }

    /// 占用两个引脚并创建一个高级定时器 PWM 通道。
    ///
    /// 返回 `(PwmChannel, PinClaim)`：第二个值是**互补引脚**的占用，调用方必须保持它活着。
    pub fn into_channel(
        self,
        freq_hz: u32,
        duty_permille: u16,
    ) -> Result<(crate::hal::stm32h743::PwmChannel, crate::hal::pin::PinClaim), HalError> {
        use crate::platform::stm32h743::{gpio, pinmux};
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
            if !gpio::init_alt(
                pin,
                af,
                gpio::AltDrive::PushPull,
                gpio::Pull::None,
                gpio::OutputSpeed::VeryHigh,
            ) {
                return Err(HalError::Config);
            }
        }
        let port_of = |p: crate::platform::Pin| -> Result<u8, HalError> {
            match p.port {
                crate::platform::Port::A => Ok(0),
                crate::platform::Port::B => Ok(1),
                crate::platform::Port::C => Ok(2),
                crate::platform::Port::D => Ok(3),
                _ => Err(HalError::Config),
            }
        };
        let main_claim =
            crate::hal::pin::PinClaim::claim(port_of(self.main.pin)?, self.main.pin.number)?;
        let comp_claim = crate::hal::pin::PinClaim::claim(port_of(self.comp_pin)?, self.comp_pin.number)?;
        let ch = crate::hal::stm32h743::PwmChannel::new(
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
    pins: TimerInputPins,
}

impl TimerIcResource {
    /// 输入引脚（诊断）。
    pub fn pin(&self) -> crate::platform::Pin {
        self.pins.pin
    }

    /// 占用输入引脚并创建输入捕获句柄。
    pub fn into_capture(
        self,
        edge: crate::hal::timer::Edge,
    ) -> Result<
        (
            crate::hal::stm32h743::CaptureChannel,
            crate::hal::pin::PinClaim,
        ),
        HalError,
    > {
        use crate::platform::stm32h743::{gpio, pinmux};
        if pinmux::af_for_tim_instance(self.pins.instance, self.pins.channel, self.pins.pin)
            != Some(self.pins.af)
        {
            return Err(HalError::Config);
        }
        if !gpio::init_alt(
            self.pins.pin,
            self.pins.af,
            gpio::AltDrive::PushPull,
            gpio::Pull::None,
            gpio::OutputSpeed::VeryHigh,
        ) {
            return Err(HalError::Config);
        }
        let port = port_of(self.pins.pin)?;
        let claim = crate::hal::pin::PinClaim::claim(port, self.pins.pin.number)?;
        let ch = crate::hal::stm32h743::CaptureChannel::new(
            self.pins.instance,
            self.pins.channel,
            edge,
        )?;
        Ok((ch, claim))
    }
}

/// 编码器资源（`!Copy`，两路输入）。
pub struct TimerEncoderResource {
    pins: TimerInputPins,
}

impl TimerEncoderResource {
    /// 第一路输入引脚。
    pub fn pin(&self) -> crate::platform::Pin {
        self.pins.pin
    }

    /// 第二路输入引脚（`None` = 板级未提供）。
    pub fn pin2(&self) -> Option<crate::platform::Pin> {
        self.pins.pin2
    }

    /// 占用两路输入引脚并创建编码器句柄。
    pub fn into_encoder(
        self,
        invert: bool,
    ) -> Result<
        (
            crate::hal::stm32h743::EncoderChannel,
            crate::hal::pin::PinClaim,
            crate::hal::pin::PinClaim,
        ),
        HalError,
    > {
        use crate::platform::stm32h743::{gpio, pinmux};
        let second = self.pins.pin2.ok_or(HalError::Config)?;
        if pinmux::af_for_tim_instance(self.pins.instance, self.pins.channel, self.pins.pin)
            != Some(self.pins.af)
        {
            return Err(HalError::Config);
        }
        if pinmux::af_for_tim(
            pinmux::Tim::Tim5,
            pinmux::TimChannel::Ch2,
            second,
        ) != Some(self.pins.af2)
        {
            return Err(HalError::Config);
        }
        for (pin, af) in [(self.pins.pin, self.pins.af), (second, self.pins.af2)] {
            if !gpio::init_alt(
                pin,
                af,
                gpio::AltDrive::PushPull,
                gpio::Pull::None,
                gpio::OutputSpeed::VeryHigh,
            ) {
                return Err(HalError::Config);
            }
        }
        let c1 = crate::hal::pin::PinClaim::claim(port_of(self.pins.pin)?, self.pins.pin.number)?;
        let c2 = crate::hal::pin::PinClaim::claim(port_of(second)?, second.number)?;
        let ch = crate::hal::stm32h743::EncoderChannel::new(self.pins.instance, invert)?;
        Ok((ch, c1, c2))
    }
}

/// 单脉冲资源（`!Copy`）。
///
/// 注意：`OnePulseChannel` 只停计数并置 `UIF`，**不驱动引脚**；
/// 要引脚波形需把通道配成 PWM + `OPM`（本仓库尚未提供该组合，NOT VERIFIED）。
pub struct TimerOnePulseResource {
    pins: PwmPins,
}

impl TimerOnePulseResource {
    /// 该资源指向的引脚（诊断；本句柄不驱动它）。
    pub fn pin(&self) -> crate::platform::Pin {
        self.pins.pin
    }

    /// 创建单脉冲句柄（占用整个实例）。
    pub fn into_one_pulse(self) -> Result<crate::hal::stm32h743::OnePulseChannel, HalError> {
        crate::hal::stm32h743::OnePulseChannel::new(self.pins.instance)
    }
}

fn port_of(pin: crate::platform::Pin) -> Result<u8, HalError> {
    match pin.port {
        crate::platform::Port::A => Ok(0),
        crate::platform::Port::B => Ok(1),
        crate::platform::Port::C => Ok(2),
        crate::platform::Port::D => Ok(3),
        _ => Err(HalError::Config),
    }
}

/// SPI3 资源包装（`!Copy`）。
///
/// 消费时占用 SPI3 实例 + PC10/PC11/PB2 三个复用引脚 + PA15 片选输出。
/// 板上挂的是 **W25N01GV**（Winbond 1 Gbit SPI NAND，128 MiB / 页 2048+64 / 64 页每块）；
/// 驱动在 `crate::storage::spi_nand`（`storage-nand` feature）。**注意**：接线由用户声明，
/// 片选极性（低有效）与时钟频率（8 MHz）没有示波器证据，属 `NOT VERIFIED` 的物理假设。
pub struct SpiResource {
    pins: SpiPins,
}

impl SpiResource {
    /// 占用的实例（只读诊断）。
    pub fn instance(&self) -> crate::platform::stm32h743::spi::Instance {
        self.pins.instance
    }

    /// 片选引脚（只读诊断）。
    pub fn cs_pin(&self) -> crate::platform::Pin {
        self.pins.cs
    }

    /// SCK 引脚（只读诊断）。
    pub fn sck_pin(&self) -> crate::platform::Pin {
        self.pins.sck
    }

    /// MISO 引脚（只读诊断）。
    pub fn miso_pin(&self) -> crate::platform::Pin {
        self.pins.miso
    }

    /// MOSI 引脚（只读诊断）。
    pub fn mosi_pin(&self) -> crate::platform::Pin {
        self.pins.mosi
    }

    /// 板级默认配置（8 MHz、模式 0）。
    pub fn default_cfg(&self) -> crate::platform::stm32h743::spi::Config {
        self.pins.default_cfg
    }

    /// 只初始化并占用 SPI3 总线（PC10/PC11/PB2）；片选留给调用方。
    pub fn into_bus(self, cfg: crate::platform::stm32h743::spi::Config) -> Result<Spi, HalError> {
        Spi::init(self.pins.instance, self.pins.sck, self.pins.miso, self.pins.mosi, cfg)
    }

    /// 占用 SPI3 总线 + PA15 片选输出（初始高 = 未选中），返回 `(总线, 片选)`。
    pub fn into_parts(
        self,
        cfg: crate::platform::stm32h743::spi::Config,
    ) -> Result<(Spi, GpioOutput), HalError> {
        let cs_pin = self.pins.cs;
        let bus = self.into_bus(cfg)?;
        let cs = GpioOutput::new(cs_pin, true)?;
        Ok((bus, cs))
    }

    /// 独占式设备：总线 + PA15 片选（`CsSpiDevice`，`!Copy`，总线被 move 进设备）。
    pub fn into_device(
        self,
        cfg: crate::platform::stm32h743::spi::Config,
    ) -> Result<SpiDeviceCs, HalError> {
        let (bus, cs) = self.into_parts(cfg)?;
        Ok(spi_device(bus, cs))
    }

    /// 用板级默认配置（模式 0，8 MHz）取独占设备。
    pub fn into_device_default(self) -> Result<SpiDeviceCs, HalError> {
        let cfg = self.pins.default_cfg;
        self.into_device(cfg)
    }
}
pub type Spi1Resource = SpiResource;
pub type Spi3Resource = SpiResource;
pub type Spi4Resource = SpiResource;

// ---------------------------------------------------------------------------
// 资源包装（!Copy/!Clone；消费式初始化）
// ---------------------------------------------------------------------------

/// I2C1 资源包装（`!Copy`）。`into_i2c(cfg)` 占用 I2C1 实例 + PB6/PB7。
pub struct I2cResource {
    pins: I2cPins,
}

impl I2cResource {
    /// 占用的实例（只读诊断）。
    pub fn instance(&self) -> i2c::Instance {
        self.pins.instance
    }

    /// SCL 引脚（只读诊断）。
    pub fn scl(&self) -> crate::platform::Pin {
        self.pins.scl
    }

    /// SDA 引脚（只读诊断）。
    pub fn sda(&self) -> crate::platform::Pin {
        self.pins.sda
    }

    /// 板级默认速率（Hz，来自 `BOARD_PERIPHERALS` 的 `I2cConfig`）。
    pub fn default_speed_hz(&self) -> u32 {
        self.pins.default_cfg.clock_hz
    }

    /// 占用引脚并初始化 I2C1（7 位地址主机，`cfg.clock_hz` = 100 kHz / 400 kHz）。
    ///
    /// 时序参数用平台默认电气参数（`BusParams::default()`：上升 300 ns / 下降 100 ns / 滤波 50 ns）。
    pub fn into_i2c(self, cfg: I2cConfig) -> Result<HalI2cBus, HalI2cError> {
        HalI2c::init_with(self.pins.instance, self.pins.scl, self.pins.sda, cfg)
    }

    /// 板级默认配置（100 kHz）启动 I2C1。
    pub fn into_i2c_default(self) -> Result<HalI2cBus, HalI2cError> {
        let cfg = self.pins.default_cfg;
        self.into_i2c(cfg)
    }
}
pub type I2c1Resource = I2cResource;
