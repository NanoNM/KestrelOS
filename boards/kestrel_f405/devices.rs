//! # 板载器件**连接事实**（M3-4-C，C8；**当前为空表**）
//!
//! 本文件只描述"这块板上某个**已确认存在**的器件接到哪里"：走哪条总线、7 位地址或软件片选、
//! 可选的数据就绪/中断引脚、板级逻辑名。它**不**描述器件协议、寄存器序列、量程/ODR 之类的
//! 协议参数（那些属于 `drivers/official/<name>.rs` 的 `Config`，见
//! `docs/architecture/m3-4-driver-design.md` §4/§6）。
//!
//! # 为什么现在是空表（**不得凭常见飞控配置填入**）
//!
//! A 阶段的真实硬件盘点结论（`docs/architecture/m3-4-driver-audit.md` §5.2）：
//!
//! - 板上**没有任何器件被确认存在**：I2C1 只探测过 `0x3C`（`NoAck`），其余地址从未探测；
//!   SPI1 无已知从设备（MISO 未被驱动）；仓库内无原理图/BOM/丝印记录；
//! - Flash 已被整片擦除，无厂商固件/配置残留可反推板型。
//!
//! 因此 M3-4-D（首个真实驱动）处于**硬件事实阻塞**状态。加入一条 `DeviceSpec` 的前提是：
//! 型号 + 地址/片选 + 接线都有实机证据或用户确认——**猜测不算**。
//!
//! # 加了器件之后怎么用（不改 HAL/Platform）
//!
//! 1. 在这里加一行（`link` 指向 `BOARD_PERIPHERALS` 已有的总线，或先补该总线）；
//! 2. 在 `drivers/official/<name>.rs` 写驱动（只依赖 `hal` trait）；
//! 3. 在应用里把 `Board` 的外设资源变成总线句柄（独占或 `SharedSpiBus`/`SharedI2c` +
//!    `hal::slot::SharedSlot` 发布），再 `Device::new(dev, cfg)` 装配、由启动任务显式
//!    `identify()`/`init()`（M3-4-B Q9 裁决：Board/Runtime 不自动初始化设备）。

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

/// 本板**已确认存在**的器件表。
///
/// # 当前为**空**
///
/// 见模块文档：真实硬件盘点未确认任何器件（`docs/architecture/m3-4-driver-audit.md` §5.2）。
/// **不得**为了"看起来有内容"而填入 MPU/BMI/ICM/BMP 之类的常见飞控配置——那会虚构硬件。
pub const DEVICES: &[DeviceSpec] = &[];
