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

use peripherals::{BoardPeripherals, I2cPins, SpiPins};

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
            spi3: Spi3Resource {
                pins: peripherals.spi3,
            },
        }
    }
}

/// `Board::split()` 的产物：每项都是 `!Copy` 的资源包装，只能被一个任务/驱动消费一次。
pub struct BoardResources {
    /// I2C1（PB6/PB7，BMP388 @0x76）。
    pub i2c1: I2c1Resource,
    /// SPI3（PC10 SCK / PC11 MISO / PB2 MOSI + PA15 片选；W25N01GV SPI NAND）。
    pub spi3: Spi3Resource,
}

/// SPI3 资源包装（`!Copy`）。
///
/// 消费时占用 SPI3 实例 + PC10/PC11/PB2 三个复用引脚 + PA15 片选输出。
/// 板上挂的是 **W25N01GV**（Winbond 1 Gbit SPI NAND，128 MiB / 页 2048+64 / 64 页每块）；
/// 驱动在 `crate::storage::spi_nand`（`storage-nand` feature）。**注意**：接线由用户声明，
/// 片选极性（低有效）与时钟频率（8 MHz）没有示波器证据，属 `NOT VERIFIED` 的物理假设。
pub struct Spi3Resource {
    pins: SpiPins,
}

impl Spi3Resource {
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

// ---------------------------------------------------------------------------
// 资源包装（!Copy/!Clone；消费式初始化）
// ---------------------------------------------------------------------------

/// I2C1 资源包装（`!Copy`）。`into_i2c(cfg)` 占用 I2C1 实例 + PB6/PB7。
pub struct I2c1Resource {
    pins: I2cPins,
}

impl I2c1Resource {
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
