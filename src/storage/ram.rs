//! 内存介质（自测与集成验证用）。
//!
//! 两种介质都**严格模拟硬件语义**，因此可以在 QEMU 里验证上层（LittleFS 引擎、FAT32 引擎、
//! VFS、NAND 管理层）而不需要实体芯片：
//!
//! - [`RamNor`]：NOR 语义 —— 编程只能把 1 清成 0（尝试 0→1 直接报错，不偷偷读-改-写）、
//!   擦除按 4096 字节块回到 0xFF、可统计编程/擦除次数（磨损测试用）。
//! - [`RamSectorDevice`]：扇区语义 —— 512 字节可覆盖写，可预先塞入卷镜像。
//!
//! 用途边界（如实）：它们是**测试介质**，不是驱动；不模拟时序、忙标志、擦除/编程延迟，
//! 也不模拟 NAND 的位翻转（那部分在 [`super::nand`] 里用独立注入模型表达）。

use super::block::{BlockGeometry, SectorDevice, SECTOR_SIZE};
use super::StorageError;
use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};

/// 内存 NOR 闪存：`SIZE` 字节，擦除块 4096 字节，编程粒度 1 字节。
///
/// 初始化后全为 0xFF（擦除态）。
pub struct RamNor<const SIZE: usize> {
    mem: [u8; SIZE],
    program_calls: u32,
    erase_calls: u32,
    /// 触发"编程失败"的注入开关：非 0 时下一次编程返回 [`StorageError::Io`]。
    fail_next_program: bool,
}

impl<const SIZE: usize> RamNor<SIZE> {
    /// 全新（全 0xFF）的内存 NOR。
    pub const fn new() -> Self {
        Self {
            mem: [0xFF; SIZE],
            program_calls: 0,
            erase_calls: 0,
            fail_next_program: false,
        }
    }

    /// 直接用镜像预置内容（模拟"出厂已有文件系统"）。
    pub const fn from_image(image: [u8; SIZE]) -> Self {
        Self {
            mem: image,
            program_calls: 0,
            erase_calls: 0,
            fail_next_program: false,
        }
    }

    /// 当前介质内容（诊断/断言用）。
    pub fn bytes(&self) -> &[u8; SIZE] {
        &self.mem
    }

    /// 可变的介质内容（只用于测试注入位翻转等故障）。
    pub fn bytes_mut(&mut self) -> &mut [u8; SIZE] {
        &mut self.mem
    }

    /// 已成功执行的编程调用次数（写放大诊断）。
    pub fn program_calls(&self) -> u32 {
        self.program_calls
    }

    /// 已成功执行的擦除调用次数（磨损诊断）。
    pub fn erase_calls(&self) -> u32 {
        self.erase_calls
    }

    /// 让下一次编程失败（掉电/总线错误注入）。
    pub fn inject_program_failure(&mut self) {
        self.fail_next_program = true;
    }

    /// 几何信息。
    pub const fn geometry(&self) -> BlockGeometry {
        BlockGeometry {
            capacity: SIZE as u64,
            read_size: 1,
            program_size: 1,
            erase_size: 4096,
        }
    }
}

impl<const SIZE: usize> Default for RamNor<SIZE> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const SIZE: usize> embedded_storage::nor_flash::ErrorType for RamNor<SIZE> {
    type Error = StorageError;
}

impl<const SIZE: usize> ReadNorFlash for RamNor<SIZE> {
    const READ_SIZE: usize = 1;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
        super::block::check_nor_range(SIZE, offset, bytes.len(), 1)?;
        let start = offset as usize;
        bytes.copy_from_slice(&self.mem[start..start + bytes.len()]);
        Ok(())
    }

    fn capacity(&self) -> usize {
        SIZE
    }
}

impl<const SIZE: usize> NorFlash for RamNor<SIZE> {
    const WRITE_SIZE: usize = 1;
    const ERASE_SIZE: usize = 4096;

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        super::block::check_nor_range(SIZE, offset, bytes.len(), 1)?;
        if self.fail_next_program {
            self.fail_next_program = false;
            return Err(StorageError::Io(1));
        }
        let start = offset as usize;
        for (i, &byte) in bytes.iter().enumerate() {
            let old = self.mem[start + i];
            // NOR 编程只能把 1 变成 0。要求 0→1 的部分是非法的：不偷偷读-改-写。
            if (byte & !old) != 0 {
                return Err(StorageError::Io(2));
            }
        }
        for (i, &byte) in bytes.iter().enumerate() {
            self.mem[start + i] &= byte;
        }
        self.program_calls = self.program_calls.wrapping_add(1);
        Ok(())
    }

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        if to < from {
            return Err(StorageError::InvalidArgument);
        }
        for block_start in (from as usize..to as usize).step_by(4096) {
            if block_start % 4096 != 0 || block_start + 4096 > SIZE {
                return Err(StorageError::InvalidArgument);
            }
            self.mem[block_start..block_start + 4096].fill(0xFF);
            self.erase_calls = self.erase_calls.wrapping_add(1);
        }
        Ok(())
    }
}

/// 内存扇区设备（512 字节扇区可覆盖写）。
///
/// 用来验证 FAT32 引擎（`embedded-sdmmc`）与 VFS 的完整链路，不需要 TF 卡。
pub struct RamSectorDevice<const SECTORS: usize> {
    mem: [[u8; SECTOR_SIZE]; SECTORS],
    writes: u32,
}

impl<const SECTORS: usize> RamSectorDevice<SECTORS> {
    /// 全零的扇区设备（尚未格式化）。
    pub const fn new() -> Self {
        Self {
            mem: [[0u8; SECTOR_SIZE]; SECTORS],
            writes: 0,
        }
    }

    /// 用镜像初始化（模拟已有 FAT32 卷的卡）。
    pub const fn from_image(mem: [[u8; SECTOR_SIZE]; SECTORS]) -> Self {
        Self { mem, writes: 0 }
    }

    /// 扇区内容视图（诊断/断言）。
    pub fn sectors(&self) -> &[[u8; SECTOR_SIZE]; SECTORS] {
        &self.mem
    }

    /// 可变的扇区视图（测试里用来手工构造文件系统镜像）。
    pub fn sectors_mut(&mut self) -> &mut [[u8; SECTOR_SIZE]; SECTORS] {
        &mut self.mem
    }

    /// 已写入次数（写放大诊断）。
    pub fn write_calls(&self) -> u32 {
        self.writes
    }
}

impl<const SECTORS: usize> Default for RamSectorDevice<SECTORS> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const SECTORS: usize> SectorDevice for RamSectorDevice<SECTORS> {
    type Error = StorageError;

    fn sector_count(&self) -> u32 {
        SECTORS as u32
    }

    fn read_sector(&mut self, index: u32, buf: &mut [u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        if index as usize >= SECTORS {
            return Err(StorageError::OutOfRange);
        }
        buf.copy_from_slice(&self.mem[index as usize]);
        Ok(())
    }

    fn write_sector(&mut self, index: u32, buf: &[u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        if index as usize >= SECTORS {
            return Err(StorageError::OutOfRange);
        }
        self.mem[index as usize] = *buf;
        self.writes = self.writes.wrapping_add(1);
        Ok(())
    }
}

/// 稀疏扇区设备：**只保存被写过的扇区**，其余读出来是 0。
///
/// # 为什么需要它
///
/// `embedded-sdmmc` 按簇数判 FAT 类型：`< 4085` 簇直接报 `FAT12 is unsupported`，
/// `< 65525` 判成 FAT16。要验证 FAT32 路径，虚拟卷至少要有 65525 簇（512 字节簇 ≈ 32 MiB）。
/// 在 QEMU 自测固件里铺 32 MiB 静态 RAM 不现实，所以用稀疏设备：卷"看起来"有 32 MiB，
/// 实际只占 `SLOTS × 512` 字节。
///
/// `SLOTS` 用满后写入返回 [`StorageError::Io`]（代号 0xE2）——**不静默丢数据**。
pub struct SparseSectorDevice<const SLOTS: usize> {
    sectors: u32,
    used: usize,
    index: [u32; SLOTS],
    data: [[u8; SECTOR_SIZE]; SLOTS],
    writes: u32,
}

impl<const SLOTS: usize> SparseSectorDevice<SLOTS> {
    /// 新建一个全零的稀疏卷。
    pub const fn new(sectors: u32) -> Self {
        Self {
            sectors,
            used: 0,
            index: [0; SLOTS],
            data: [[0; SECTOR_SIZE]; SLOTS],
            writes: 0,
        }
    }

    /// 已占用的槽数（诊断）。
    pub fn used_slots(&self) -> usize {
        self.used
    }

    /// 已写入次数（诊断）。
    pub fn write_calls(&self) -> u32 {
        self.writes
    }
}

impl<const SLOTS: usize> SectorDevice for SparseSectorDevice<SLOTS> {
    type Error = StorageError;

    fn sector_count(&self) -> u32 {
        self.sectors
    }

    fn read_sector(&mut self, index: u32, buf: &mut [u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        if index >= self.sectors {
            return Err(StorageError::OutOfRange);
        }
        for slot in 0..self.used {
            if self.index[slot] == index {
                buf.copy_from_slice(&self.data[slot]);
                return Ok(());
            }
        }
        buf.fill(0);
        Ok(())
    }

    fn write_sector(&mut self, index: u32, buf: &[u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        if index >= self.sectors {
            return Err(StorageError::OutOfRange);
        }
        for slot in 0..self.used {
            if self.index[slot] == index {
                self.data[slot] = *buf;
                self.writes = self.writes.wrapping_add(1);
                return Ok(());
            }
        }
        if self.used >= SLOTS {
            return Err(StorageError::Io(0xE2));
        }
        self.index[self.used] = index;
        self.data[self.used] = *buf;
        self.used += 1;
        self.writes = self.writes.wrapping_add(1);
        Ok(())
    }
}
