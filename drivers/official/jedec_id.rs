//! 示例 Driver：读取 JEDEC ID（SPI NOR Flash 通用 `0x9F` 指令）。
//!
//! 这是 Drivers 层的**分层示例**：只依赖 `embedded-hal` 1.0 的 `spi::SpiDevice<u8>` trait，
//! 不引用 `platform::*`、不出现引脚/实例/寄存器。
//!
//! ```
//! // 用法（伪代码）：dev 是任意 SpiDevice<u8>（实机 = hal::stm32f4::SpiDeviceCs，mock = 测试桩）
//! let id = kestrel::drivers::official::jedec_id::read(&mut dev)?;
//! ```
//!
//! 协议：主机发 `0x9F`，随后移出 3 字节：制造商 ID、存储器类型、容量码
//! （例：W25Q128JV → `0xEF, 0x40, 0x18`）。整个"发指令 + 读 3 字节"必须在**同一个片选事务**
//! 内完成（`SpiDevice::transaction`），否则从设备会在片选撤销后复位指令状态机。

use crate::hal::{SpiDevice, SpiOperation as Operation};

/// JEDEC ID（3 字节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JedecId {
    /// 制造商 ID（JEP106）。
    pub manufacturer: u8,
    /// 存储器类型。
    pub memory_type: u8,
    /// 容量码（2^capacity 字节，如 0x18 = 16 MiB）。
    pub capacity: u8,
}

impl JedecId {
    /// 是否像合法的 JEDEC ID（非全 0 且非全 0xFF）。
    pub fn is_plausible(&self) -> bool {
        !((self.manufacturer == 0 && self.memory_type == 0 && self.capacity == 0)
            || (self.manufacturer == 0xFF && self.memory_type == 0xFF && self.capacity == 0xFF))
    }
}

/// 读取 JEDEC ID：一次事务内 `TransferInPlace([0x9F, 0, 0, 0])`。
///
/// 返回错误即总线错误（透传 HAL 的错误类型 `D::Error`）。
pub fn read<D: SpiDevice<u8>>(dev: &mut D) -> Result<JedecId, D::Error> {
    let mut buf = [0x9Fu8, 0x00, 0x00, 0x00];
    dev.transaction(&mut [Operation::TransferInPlace(&mut buf)])?;
    Ok(JedecId {
        manufacturer: buf[1],
        memory_type: buf[2],
        capacity: buf[3],
    })
}
