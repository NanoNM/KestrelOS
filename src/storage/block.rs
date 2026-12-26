//! 统一存储设备抽象（任务书 §五.1）。
//!
//! 两个层次，分别对应两类介质的**真实**硬件语义：
//!
//! | 层 | 接口 | 适用 | 语义 |
//! | --- | --- | --- | --- |
//! | NOR / 原始闪存 | `embedded-storage` 的 [`ReadNorFlash`]/[`NorFlash`] | SPI NOR、内存 NOR 模拟 | 读任意对齐；**编程只能 1→0**；擦除按块（整块回 0xFF） |
//! | 扇区块设备 | 本模块 [`SectorDevice`] + [`SdmmcBlockAdapter`] | TF/SD 卡、FAT32 卷 | 512 字节扇区随机读写，覆盖写 |
//!
//! 为什么不把两者合成一个 trait：NOR 的"写前必须擦除、写只能清位"与块设备的
//! "覆盖写"是相反合同。强行统一会让 NOR 实现伪造读-改-写（磨损 + 丢数据风险），
//! 也会让块设备实现暴露不存在的擦除语义。任务书 §三.4"不为追求 API 统一而掩盖硬件能力差异"
//! 在这里的落点就是：**两套接口，共用错误类型与几何描述**。

use super::StorageError;

/// 扇区大小（FAT32 / SD 卡固定 512 字节）。
pub const SECTOR_SIZE: usize = 512;

/// 介质几何信息（容量与粒度/对齐）。
///
/// 所有字段都是字节数；`erase_size` 为 0 表示介质没有擦除语义（扇区设备）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BlockGeometry {
    /// 总容量（字节）。
    pub capacity: u64,
    /// 最小读取粒度（字节，1 表示可按字节读）。
    pub read_size: u32,
    /// 最小编程/写入粒度（字节）。
    pub program_size: u32,
    /// 擦除块大小（字节，0 = 无擦除语义）。
    pub erase_size: u32,
}

impl BlockGeometry {
    /// 检查几何参数自身是否自洽。
    pub fn is_valid(&self) -> bool {
        self.capacity > 0
            && self.read_size > 0
            && self.program_size > 0
            && (self.erase_size == 0 || self.erase_size % self.program_size == 0)
            && self.program_size % self.read_size == 0
    }

    /// `offset` / `len` 是否在容量内且满足 `align` 对齐。
    pub fn check(&self, offset: u64, len: u64, align: u32) -> Result<(), StorageError> {
        if align == 0 {
            return Err(StorageError::InvalidArgument);
        }
        let Some(end) = offset.checked_add(len) else {
            return Err(StorageError::OutOfRange);
        };
        if end > self.capacity {
            return Err(StorageError::OutOfRange);
        }
        if offset % u64::from(align) != 0 || len % u64::from(align) != 0 {
            return Err(StorageError::InvalidArgument);
        }
        Ok(())
    }

    /// 擦除块数量（无擦除语义时为 0）。
    pub fn erase_block_count(&self) -> u32 {
        if self.erase_size == 0 {
            0
        } else {
            (self.capacity / u64::from(self.erase_size)) as u32
        }
    }
}

/// 扇区式块设备（512 字节随机读写）。
///
/// 实现者：TF/SD 卡（[`super::sd::SdSectorDevice`]）、内存扇区设备
/// （[`super::ram::RamSectorDevice`]，用于自测与卷格式化验证）。
///
/// 语义：
/// - 扇区可覆盖写（不是 NOR 语义）；
/// - 返回 [`StorageError::OutOfRange`] 表示 `idx >= sector_count()`；
/// - 并发：`&mut self` 已表达"同一时刻只有一个访问者"，跨任务的互斥由调用方
///   （VFS / 文件系统引擎的锁）负责。
pub trait SectorDevice {
    /// 底层错误类型（`BlockDevice` 适配器要求 `core::error::Error`，故它须实现
    /// `core::fmt::Debug + core::fmt::Display`；[`StorageError`] 已满足）。
    type Error: core::fmt::Debug + core::fmt::Display + 'static;

    /// 扇区总数。
    fn sector_count(&self) -> u32;

    /// 读一个扇区。
    fn read_sector(&mut self, index: u32, buf: &mut [u8; SECTOR_SIZE]) -> Result<(), Self::Error>;

    /// 写一个扇区（覆盖写，调用方保证 `buf` 是完整扇区）。
    fn write_sector(&mut self, index: u32, buf: &[u8; SECTOR_SIZE]) -> Result<(), Self::Error>;

    /// 写回缓存（若设备有缓存）。默认无操作。
    fn sync(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// `&mut T` 也作为扇区设备：允许把大块 RAM 设备放在静态存储里只传引用。
impl<T: SectorDevice> SectorDevice for &mut T {
    type Error = T::Error;

    fn sector_count(&self) -> u32 {
        (**self).sector_count()
    }

    fn read_sector(&mut self, index: u32, buf: &mut [u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        (**self).read_sector(index, buf)
    }

    fn write_sector(&mut self, index: u32, buf: &[u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        (**self).write_sector(index, buf)
    }

    fn sync(&mut self) -> Result<(), Self::Error> {
        (**self).sync()
    }
}

/// 把 [`SectorDevice`] 适配成 `embedded-sdmmc` 的 `BlockDevice`（FAT32 引擎用）。
///
/// `embedded-sdmmc` 的 `BlockDevice` 用 `&self`（内部可变），因为它的 `VolumeManager`
/// 自己持有锁的语义。本适配器内部用 `critical_section` 之外的最小自旋锁
/// （[`super::ram`] 之外的热路径只有文件系统调用）把 `&self` 转成 `&mut T`。
///
/// 这里**不**假装并发安全：若两个任务同时对同一个卷做 I/O，`try_lock` 失败时
/// 返回 `StorageError::Busy`，由上层（VFS 锁）保证不会发生。
#[cfg(feature = "storage-sdcard")]
pub struct SdmmcBlockAdapter<T: SectorDevice> {
    dev: core::cell::UnsafeCell<T>,
    locked: core::cell::Cell<bool>,
}

#[cfg(feature = "storage-sdcard")]
impl<T: SectorDevice> SdmmcBlockAdapter<T> {
    /// 包装一个扇区设备。
    pub const fn new(dev: T) -> Self {
        Self {
            dev: core::cell::UnsafeCell::new(dev),
            locked: core::cell::Cell::new(false),
        }
    }

    /// 取回内部设备（`embedded_sdmmc` 的 `VolumeManager::device()` 用不到；
    /// 预留给"卸载后重新初始化卡"的路径）。
    pub fn into_inner(self) -> T {
        self.dev.into_inner()
    }

    fn borrow(&self) -> Result<&mut T, StorageError> {
        if self.locked.get() {
            return Err(StorageError::Busy);
        }
        // SAFETY: `locked` 标志保证同一时刻只有一个 `&mut T` 存在；本类型不实现 Sync，
        // 且 `VolumeManager` 只在一个任务里以 `&self` 调用本设备。
        unsafe {
            self.locked.set(true);
            Ok(&mut *self.dev.get())
        }
    }

    fn release(&self) {
        self.locked.set(false);
    }
}

#[cfg(feature = "storage-sdcard")]
impl<T: SectorDevice> embedded_sdmmc::BlockDevice for SdmmcBlockAdapter<T> {
    type Error = StorageError;

    fn read(
        &self,
        blocks: &mut [embedded_sdmmc::Block],
        start_block_idx: embedded_sdmmc::BlockIdx,
    ) -> Result<(), Self::Error> {
        let dev = match self.borrow() {
            Ok(d) => d,
            Err(e) => return Err(e),
        };
        let mut result = Ok(());
        for (i, block) in blocks.iter_mut().enumerate() {
            let idx = start_block_idx.0.checked_add(i as u32).ok_or(StorageError::OutOfRange);
            let idx = match idx {
                Ok(v) => v,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            };
            if let Err(e) = dev
                .read_sector(idx, &mut block.contents)
                .map_err(|e| map_sector_error(&e))
            {
                result = Err(e);
                break;
            }
        }
        self.release();
        result
    }

    fn write(
        &self,
        blocks: &[embedded_sdmmc::Block],
        start_block_idx: embedded_sdmmc::BlockIdx,
    ) -> Result<(), Self::Error> {
        let dev = match self.borrow() {
            Ok(d) => d,
            Err(e) => return Err(e),
        };
        let mut result = Ok(());
        for (i, block) in blocks.iter().enumerate() {
            let idx = start_block_idx.0.checked_add(i as u32).ok_or(StorageError::OutOfRange);
            let idx = match idx {
                Ok(v) => v,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            };
            if let Err(e) = dev
                .write_sector(idx, &block.contents)
                .map_err(|e| map_sector_error(&e))
            {
                result = Err(e);
                break;
            }
        }
        if result.is_ok() {
            if let Err(e) = dev.sync().map_err(|e| map_sector_error(&e)) {
                result = Err(e);
            }
        }
        self.release();
        result
    }

    fn num_blocks(&self) -> Result<embedded_sdmmc::BlockCount, Self::Error> {
        let dev = match self.borrow() {
            Ok(d) => d,
            Err(e) => return Err(e),
        };
        let n = dev.sector_count();
        self.release();
        Ok(embedded_sdmmc::BlockCount(n))
    }
}

/// 把扇区设备的错误映射成 [`StorageError`]。
///
/// [`SectorDevice::Error`] 要求 `Display`，但本仓库所有实现都用 [`StorageError`] 本身；
/// 为支持其它错误类型，这里用 `Debug` 的代号（`io_code` 未约定时的兜底）。
/// 提供 [`SectorDevice::Error = StorageError`] 的实现可直接返回原错误（本函数识别不了
/// 类型，因此驱动实现应在 `StorageError` 上直接使用本函数的 [`sector_error_code`]
/// 约定：0 = 未知、1 = 超时、2 = CRC/校验失败、3 = 设备拒绝命令、4 = 未初始化）。
#[cfg(feature = "storage-sdcard")]
fn map_sector_error<E: core::fmt::Debug>(e: &E) -> StorageError {
    // 只保留一个稳定的诊断代号；不把底层错误文本带进错误类型（无堆）。
    let _ = e;
    StorageError::Io(sector_error_code())
}

/// 底层扇区设备错误的统一代号（见 [`map_sector_error`]）。
#[cfg(feature = "storage-sdcard")]
fn sector_error_code() -> u32 {
    // 具体驱动可在自己的错误类型里区分；StorageError 的 Io 代号表见
    // docs/architecture/storage-design.md §5。
    0
}

/// 检查一段范围是否落在 NOR 介质内且满足对齐。
///
/// `align`：读=1（或 `READ_SIZE`）、写=`WRITE_SIZE`、擦除=`ERASE_SIZE`。
pub fn check_nor_range(
    capacity: usize,
    offset: u32,
    len: usize,
    align: usize,
) -> Result<(), StorageError> {
    if align == 0 {
        return Err(StorageError::InvalidArgument);
    }
    let start = offset as usize;
    let end = start.checked_add(len).ok_or(StorageError::OutOfRange)?;
    if end > capacity {
        return Err(StorageError::OutOfRange);
    }
    if start % align != 0 || len % align != 0 {
        return Err(StorageError::InvalidArgument);
    }
    Ok(())
}
