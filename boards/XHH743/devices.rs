//! XH-H743 板载器件连接事实（不依赖 Driver 模块：驱动名只用字符串表达）。

use crate::platform::Pin;
use crate::platform::stm32h743::i2c;

/// 器件的连接方式。
#[derive(Clone, Copy)]
pub enum DeviceLink {
    /// 挂在某条 I2C 上的 7 位地址器件。
    I2c {
        /// 使用的 I2C 实例（必须已在 `BOARD_PERIPHERALS` 中描述引脚）。
        instance: i2c::Instance,
        /// 从设备 7 位地址（不含读写位）。
        addr7: u8,
    },
}

/// 一个**已确认存在**的板载器件描述。
#[derive(Clone, Copy)]
pub struct DeviceSpec {
    /// 板级逻辑名（日志/诊断用，板上唯一）。
    pub name: &'static str,
    /// 驱动模块名（诊断用字符串，**不是类型**；Board 不依赖 Driver 模块）。
    pub driver: &'static str,
    /// 连接事实。
    pub link: DeviceLink,
    /// 数据就绪/中断引脚（已确认接线才填；未确认填 `None`）。
    pub irq: Option<Pin>,
}

/// 本板**已确认存在**的器件表（1 条：BMP388 气压计 @0x76）。
///
/// 依据：2026-12-26 实机自测 `m7h.i2c_transfer` 在 0x76 上读到 CHIP_ID `0x50`（BMP388），
/// 并由用户确认"0x76 是我的气压计"。**不得**加入未确认的器件。
pub const DEVICES: &[DeviceSpec] = &[DeviceSpec {
    name: "baro0",
    driver: "bmp388",
    link: DeviceLink::I2c {
        instance: i2c::Instance::I2c1,
        addr7: 0x76,
    },
    irq: None,
}];
