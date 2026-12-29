//! SPI NOR Flash 驱动（任务书 §五.3）。
//!
//! 覆盖通用 JEDEC SPI NOR（Winbond W25Q / GigaDevice GD25 / Spansion S25 一类）的
//! 最小完整命令集：
//!
//! | 命令 | 码 | 说明 |
//! | --- | --- | --- |
//! | WREN / WRDI | 0x06 / 0x04 | 写使能 / 写失能 |
//! | RDSR1 / RDSR2 | 0x05 / 0x35 | 状态寄存器（WIP = SR1 bit0） |
//! | RDID | 0x9F | JEDEC ID（厂商、类型、容量码） |
//! | READ | 0x03 | 24 位地址顺序读 |
//! | PAGE PROGRAM | 0x02 | 页编程（**不能跨 256 字节页边界**） |
//! | SECTOR ERASE | 0x20 | 4 KiB 扇区擦除 |
//! | BLOCK ERASE 64K | 0xD8 | 64 KiB 块擦除 |
//! | CHIP ERASE | 0xC7 | 整片擦除 |
//!
//! # 对齐与语义（与 `embedded-storage` 的合同）
//!
//! - `READ_SIZE = 1`（可按字节读，由命令+地址+连续读实现）；
//! - `WRITE_SIZE = 16`（页编程在页内任意偏移都可，但**不得跨页**；驱动内部按页切分，
//!   上层按 16 字节对齐写即可，这也是 LittleFS 的 `prog_size`）；
//! - `ERASE_SIZE = 4096`（与 `erase()` 的 `from..to` 必须扇区对齐）。
//!
//! # 未验证（如实）
//!
//! 本驱动**没有在实体 NOR 芯片上运行过**（任务书修订版不要求上电验证）。QEMU 自测用的是
//! [`super::ram::RamNor`]。因此下面这些硬件相关行为标记为 `NOT VERIFIED`：
//! 实际页编程时序、WIP 等待时间、擦除耗时、写保护引脚行为、SFDP 参数读取、
//! 4 字节地址模式（>16 MiB 器件）与 QSPI/双线模式。

use super::StorageError;
use embedded_hal::delay::DelayNs;
use embedded_hal::spi::{Operation, SpiDevice};
use embedded_storage::nor_flash::{ErrorType, NorFlash, ReadNorFlash};

/// 命令码。
pub mod cmd {
    /// 写使能。
    pub const WREN: u8 = 0x06;
    /// 写失能。
    pub const WRDI: u8 = 0x04;
    /// 读状态寄存器 1。
    pub const RDSR1: u8 = 0x05;
    /// 读状态寄存器 2。
    pub const RDSR2: u8 = 0x35;
    /// 读 JEDEC ID。
    pub const RDID: u8 = 0x9F;
    /// 普通读。
    pub const READ: u8 = 0x03;
    /// 页编程。
    pub const PAGE_PROGRAM: u8 = 0x02;
    /// 4 KiB 扇区擦除。
    pub const SECTOR_ERASE: u8 = 0x20;
    /// 32 KiB 块擦除。
    pub const BLOCK_ERASE_32K: u8 = 0x52;
    /// 64 KiB 块擦除。
    pub const BLOCK_ERASE: u8 = 0xD8;
    /// 整片擦除。
    pub const CHIP_ERASE: u8 = 0xC7;
}

/// 页大小（页编程边界）。
pub const PAGE_SIZE: u32 = 256;
/// 扇区（擦除块）大小。
pub const SECTOR_SIZE: u32 = 4096;

/// 状态寄存器 1 的忙位。
const SR1_WIP: u8 = 0x01;

/// 等待 WIP 的最大轮询次数；每次都间隔 [`WIP_POLL_US`] 微秒。
const WIP_POLL_LIMIT: u32 = 10_000;
const WIP_POLL_US: u32 = 100;

/// JEDEC ID。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct JedecId {
    /// 厂商 ID（0xEF = Winbond，0xC8 = GigaDevice，0x01 = Spansion/Infineon，0x20 = Micron…）。
    pub manufacturer: u8,
    /// 存储器类型。
    pub memory_type: u8,
    /// 容量码（容量 = 1 << code 字节，适用于 0x10..=0x1C 的常见器件）。
    pub capacity_code: u8,
}

impl JedecId {
    /// 从容量码推导容量（字节）。未知容量码返回 `None`（不猜）。
    pub fn capacity_from_code(&self) -> Option<u32> {
        if (0x10..=0x1C).contains(&self.capacity_code) {
            Some(1u32 << self.capacity_code)
        } else {
            None
        }
    }
}

/// SPI NOR 驱动。
///
/// `D` 是 `embedded-hal` 1.0 的 `SpiDevice<u8>`（即已经封装好片选与总线锁的设备，
/// 例如 `hal::spi::CsSpiDevice` 或 `hal::spi::SharedSpiDevice`）。
pub struct SpiNor<D: SpiDevice<u8>, DL: DelayNs> {
    dev: D,
    delay: DL,
    id: JedecId,
    capacity: u32,
    wip_polls: u32,
}

impl<D: SpiDevice<u8>, DL: DelayNs> SpiNor<D, DL> {
    /// 上电初始化：读 JEDEC ID，确定容量。
    ///
    /// `capacity_override`：当 JEDEC 容量码不在已知表里（或器件返回全 0/全 1）时使用的
    /// 显式容量（字节）。**不传就报错**，绝不按"最后一个已知容量"猜测。
    pub fn new(
        mut dev: D,
        delay: DL,
        capacity_override: Option<u32>,
    ) -> Result<Self, StorageError> {
        let id = Self::read_id(&mut dev)?;
        let capacity = match (id.capacity_from_code(), capacity_override) {
            (Some(c), Some(o)) if c != o => {
                // 两者都给了但不一致：以显式配置为准并记录（器件可能非标准容量码）。
                o
            }
            (Some(c), _) => c,
            (None, Some(o)) => o,
            (None, None) => return Err(StorageError::Unsupported),
        };
        if capacity == 0 || capacity % SECTOR_SIZE != 0 {
            return Err(StorageError::InvalidArgument);
        }
        Ok(Self {
            dev,
            delay,
            id,
            capacity,
            wip_polls: 0,
        })
    }

    fn read_id(dev: &mut D) -> Result<JedecId, StorageError> {
        let mut buf = [0u8; 3];
        dev.transaction(&mut [Operation::Write(&[cmd::RDID]), Operation::Read(&mut buf)])
            .map_err(|_| StorageError::Io(0x0A))?;
        Ok(JedecId {
            manufacturer: buf[0],
            memory_type: buf[1],
            capacity_code: buf[2],
        })
    }

    /// 读到的 JEDEC ID。
    pub fn jedec_id(&self) -> JedecId {
        self.id
    }

    /// 容量（字节）。
    pub fn capacity_bytes(&self) -> u32 {
        self.capacity
    }

    /// 累计 WIP 轮询次数（诊断/时序评估用）。
    pub fn wip_polls(&self) -> u32 {
        self.wip_polls
    }

    /// 读状态寄存器 1。
    pub fn status1(&mut self) -> Result<u8, StorageError> {
        let mut buf = [0u8; 1];
        self.dev
            .transaction(&mut [
                Operation::Write(&[cmd::RDSR1]),
                Operation::Read(&mut buf),
            ])
            .map_err(|_| StorageError::Io(0x0B))?;
        Ok(buf[0])
    }

    fn command(&mut self, cmd: u8) -> Result<(), StorageError> {
        self.dev
            .write(&[cmd])
            .map_err(|_| StorageError::Io(0x0C))
    }

    fn address_command(&mut self, cmd: u8, addr: u32) -> Result<(), StorageError> {
        let bytes = [
            cmd,
            ((addr >> 16) & 0xFF) as u8,
            ((addr >> 8) & 0xFF) as u8,
            (addr & 0xFF) as u8,
        ];
        self.dev
            .write(&bytes)
            .map_err(|_| StorageError::Io(0x0D))
    }

    /// 等器件空闲（WIP 清零）。超时返回 [`StorageError::Io`]（代号 0x0E）。
    pub fn wait_ready(&mut self) -> Result<(), StorageError> {
        for _ in 0..WIP_POLL_LIMIT {
            if self.status1()? & SR1_WIP == 0 {
                return Ok(());
            }
            self.wip_polls = self.wip_polls.saturating_add(1);
            self.delay.delay_us(WIP_POLL_US);
        }
        Err(StorageError::Io(0x0E))
    }

    fn write_enable(&mut self) -> Result<(), StorageError> {
        self.command(cmd::WREN)?;
        // 器件要求 WREN 后轮询 SR1.WEL(bit1) 确认；无 WEL 就直接超时。
        for _ in 0..32 {
            let status = self.status1()?;
            if status & 0x02 != 0 {
                return Ok(());
            }
            self.delay.delay_us(WIP_POLL_US);
        }
        Err(StorageError::Io(0x0F))
    }

    /// 擦除一个 4 KiB 扇区（`addr` 必须扇区对齐）。
    pub fn erase_sector(&mut self, addr: u32) -> Result<(), StorageError> {
        let bytes = [
            cmd::SECTOR_ERASE,
            ((addr >> 16) & 0xFF) as u8,
            ((addr >> 8) & 0xFF) as u8,
            (addr & 0xFF) as u8,
        ];
        self.dev
            .transaction(&mut [Operation::Write(&bytes)])
            .map_err(|_| StorageError::Io(0x10))?;
        self.wait_ready()
    }

    /// 擦除一个 64 KiB 块（`addr` 必须 64 KiB 对齐）。
    pub fn erase_block64k(&mut self, addr: u32) -> Result<(), StorageError> {
        let bytes = [
            cmd::BLOCK_ERASE,
            ((addr >> 16) & 0xFF) as u8,
            ((addr >> 8) & 0xFF) as u8,
            (addr & 0xFF) as u8,
        ];
        self.dev
            .transaction(&mut [Operation::Write(&bytes)])
            .map_err(|_| StorageError::Io(0x11))?;
        self.wait_ready()
    }

    /// 整片擦除（耗时可达数十秒）。
    pub fn erase_chip(&mut self) -> Result<(), StorageError> {
        self.command(cmd::CHIP_ERASE)?;
        self.wait_ready()
    }

    /// 页编程：`offset` 需页内任意，驱动自动按页边界切分。
    ///
    /// 目标区域必须已擦除（NOR 编程只能 1→0）。
    pub fn program(&mut self, mut offset: u32, data: &[u8]) -> Result<(), StorageError> {
        let end = offset as u64 + data.len() as u64;
        if end > u64::from(self.capacity) {
            return Err(StorageError::OutOfRange);
        }
        let mut remaining = data;
        while !remaining.is_empty() {
            let page_off = offset % PAGE_SIZE;
            let room = (PAGE_SIZE - page_off) as usize;
            let chunk = room.min(remaining.len());
            self.write_enable()?;
            let mut transaction = [
                Operation::Write(&[
                    cmd::PAGE_PROGRAM,
                    ((offset >> 16) & 0xFF) as u8,
                    ((offset >> 8) & 0xFF) as u8,
                    (offset & 0xFF) as u8,
                ]),
                Operation::Write(&remaining[..chunk]),
            ];
            // `Operation::Write` 借的是 `&[u8]`；这里用临时数组避免把 `remaining` 切片
            // 的生命周期带进 `transaction` 之后再续用。
            self.dev
                .transaction(&mut transaction)
                .map_err(|_| StorageError::Io(0x12))?;
            self.wait_ready()?;
            offset += chunk as u32;
            remaining = &remaining[chunk..];
        }
        Ok(())
    }

    /// 顺序读。
    pub fn read(&mut self, offset: u32, buf: &mut [u8]) -> Result<(), StorageError> {
        let end = offset as u64 + buf.len() as u64;
        if end > u64::from(self.capacity) {
            return Err(StorageError::OutOfRange);
        }
        let mut cmd = [
            cmd::READ,
            ((offset >> 16) & 0xFF) as u8,
            ((offset >> 8) & 0xFF) as u8,
            (offset & 0xFF) as u8,
        ];
        self.dev
            .transaction(&mut [
                Operation::Write(&mut cmd[..]),
                Operation::Read(buf),
            ])
            .map_err(|_| StorageError::Io(0x13))
    }
}

impl<D: SpiDevice<u8>, DL: DelayNs> ErrorType for SpiNor<D, DL> {
    type Error = StorageError;
}

impl<D: SpiDevice<u8>, DL: DelayNs> ReadNorFlash for SpiNor<D, DL> {
    const READ_SIZE: usize = 1;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
        SpiNor::read(self, offset, bytes)
    }

    fn capacity(&self) -> usize {
        self.capacity as usize
    }
}

impl<D: SpiDevice<u8>, DL: DelayNs> NorFlash for SpiNor<D, DL> {
    const WRITE_SIZE: usize = 16;
    const ERASE_SIZE: usize = SECTOR_SIZE as usize;

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        if offset % Self::WRITE_SIZE as u32 != 0 || bytes.len() % Self::WRITE_SIZE != 0 {
            return Err(StorageError::InvalidArgument);
        }
        SpiNor::program(self, offset, bytes)
    }

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        if to < from
            || from % SECTOR_SIZE != 0
            || to % SECTOR_SIZE != 0
            || to as u64 > u64::from(self.capacity)
        {
            return Err(StorageError::InvalidArgument);
        }
        let mut addr = from;
        while addr < to {
            self.erase_sector(addr)?;
            addr += SECTOR_SIZE;
        }
        Ok(())
    }
}
