//! # 板载器件**连接事实**（M3-4-C 建立 / M3-4-D 起有 1 条记录）
//!
//! 本文件只描述"这块板上某个**已确认存在**的器件接到哪里"：走哪条总线、7 位地址或软件片选、
//! 可选的数据就绪/中断引脚、板级逻辑名。它**不**描述器件协议、寄存器序列、量程/ODR 之类的
//! 协议参数（那些属于 `drivers/official/<name>/` 的 `Config`，见
//! `docs/architecture/m3-4-driver-design.md` §4/§6）。
//!
//! # 当前记录（M3-4-D，用户确认的硬件事实）
//!
//! | 逻辑名 | 驱动名 | 总线/地址 | IRQ | 依据 |
//! | --- | --- | --- | --- | --- |
//! | `baro0` | `dps310` | I2C1，7 位地址 **0x76** | 无（DRDY 未接线） | 用户确认：DPS310XTSA1 接 I2C1（SCL=PB8、SDA=PB7），SDO 经 10 kΩ 下拉到 GND → 地址低 7 位为 `0x76` |
//!
//! 地址来源说明：DPS310 的 7 位地址高 6 位固定为 `111011`，最低位由 SDO 引脚电平决定；
//! SDO 下拉到 GND → 最低位 0 → `0b1110110 = 0x76`。板级接线见 `boards/kestrel_f405/pins.rs`
//! （`I2C1_SCL = PB8`、`I2C1_SDA = PB7`）。
//!
//! **其余器件仍未确认**：SPI1/SPI2 无已知从设备，I2C 上也没有第二个已确认器件；仓库内无原理图/BOM。
//! 加入新条目的前提是：型号 + 地址/片选 + 接线都有实机证据或用户确认——**猜测不算**，
//! 也不得为了"看起来有内容"而按常见飞控配置填写。
//!
//! # 加了器件之后怎么用（不改 HAL/Platform）
//!
//! 1. 在这个表里加一行（`link` 指向 `BOARD_PERIPHERALS` 已有的总线，或先补该总线）；
//! 2. 在 `drivers/official/<name>/` 写驱动（只依赖 `hal` trait）；
//! 3. 在应用里把 `Board` 的外设资源变成总线句柄（独占或 `SharedI2c` + `hal::slot::SharedSlot`），
//!    按表里的 `addr7`/`cs` 取设备句柄，再 `Dps310::new(dev, delay, cfg)` 装配、由启动任务显式
//!    `identify()`/`init()`（M3-4-B Q9 裁决：Board/Runtime 不自动初始化设备）。
//!
//! 应用示例见 `applications/examples/baro_logger.rs`（`hw.sh --chip f405 --app` 可在实机跑）。

use crate::platform::Pin;
use crate::platform::stm32f4::{i2c, spi};

/// 器件与总线的**连接事实**（Board 层；不含任何器件协议）。
///
/// 只允许表达"已经确认存在的连接"：地址/片选/中断脚必须有实机证据或用户确认。
#[derive(Clone, Copy)]
pub enum DeviceLink {
    /// 挂在某条 I2C 上的 7 位地址器件。
    I2c {
        /// 使用的 I2C 实例（必须已在 `BOARD_PERIPHERALS` 中描述引脚）。
        instance: i2c::Instance,
        /// 从设备 7 位地址（不含读写位）。
        addr7: u8,
    },
    /// 挂在某条 SPI 上、由**软件片选**选中的器件。
    Spi {
        /// 使用的 SPI 实例（必须已在 `BOARD_PERIPHERALS` 中描述引脚）。
        instance: spi::Instance,
        /// 片选引脚（每器件独立）。
        cs: Pin,
        /// 片选是否低有效（多数从设备为 `true`）。
        active_low: bool,
    },
}

/// 一个**已确认存在**的板载器件描述。
#[derive(Clone, Copy)]
pub struct DeviceSpec {
    /// 板级逻辑名（日志/诊断用，板上唯一）。
    pub name: &'static str,
    /// 驱动模块名（诊断用字符串，**不是类型**；Board 不依赖 Driver 模块，见 `run.sh --check` 的纯度检查）。
    pub driver: &'static str,
    /// 连接事实。
    pub link: DeviceLink,
    /// 数据就绪/中断引脚（已确认接线才填；未确认填 `None`）。
    pub irq: Option<Pin>,
}

/// 本板**已确认存在**的器件表（M3-4-D 起 1 条：DPS310 气压计）。
///
/// 见模块文档的接线依据。**不得**加入未确认的器件。
pub const DEVICES: &[DeviceSpec] = &[DeviceSpec {
    name: "baro0",
    driver: "dps310",
    link: DeviceLink::I2c {
        instance: i2c::Instance::I2c1,
        addr7: 0x76,
    },
    irq: None,
}];
