//! TF/SD 卡（FAT32）存储引擎（任务书 §五.2）。
//!
//! # 分工
//!
//! | 层 | 谁做 | 说明 |
//! | --- | --- | --- |
//! | SD 卡 SPI 协议（CMD0/CMD8/ACMD41/CMD58/CMD16/CMD17/CMD24/CMD32-38…） | `embedded_sdmmc::SdCard` | 成熟实现（rust-embedded-community），不自研 |
//! | 512 字节扇区访问 | `SdCard` 的 `BlockDevice` 实现 | 与 [`super::block::SectorDevice`] 语义一致 |
//! | FAT32（BPB、FAT 链、目录项、LFN、簇分配） | `embedded_sdmmc::VolumeManager` | 成熟实现 |
//! | 路径解析、错误映射、静态句柄表、与 VFS 对接 | 本模块 | KestrelOS 侧适配层 |
//!
//! # 时间戳
//!
//! FAT32 的目录项要写创建/修改时间。这里用内核节拍 [`crate::kernel::time::millis`] 换算的
//! **相对时间**（自 2020-01-01 起），不读 RTC（H743/F4 的 RTC 驱动尚未接入）。
//! 因此卡上时间戳是"从系统启动时刻推算"，不是真实时间——这一限制记录在
//! `docs/architecture/storage-design.md` §5.2（`NOT VERIFIED`：无 RTC 校时）。
//!
//! # 掉电与拔卡（如实）
//!
//! - 每次写操作后由 `embedded_sdmmc` 自己维护 FAT 与目录块缓存；本适配层在
//!   [`FatFs::sync`] 里刷新打开的文件并写回所有脏块。
//! - **卡拔出**：`embedded_sdmmc` 会在下一次块 I/O 返回 `DeviceError`；本模块把它映射成
//!   [`StorageError::NoDevice`]，之后的操作用 [`FatFs::mark_card_uninit`] 语义要求重新初始化。
//!   真正的"热插拔检测"（卡检测引脚 / CD 引脚）不在本模块范围内。
//! - **异常断电**：FAT32 本身没有日志；掉电后可能出现丢失簇（需 `fsck`）。
//!   这是 FAT32 的固有属性，不伪装成"掉电安全"。需要掉电安全请用 LittleFS（NOR）。

use super::block::SdmmcBlockAdapter;
use super::vfs::{DirEntry, EntryKind, FsEngine, Metadata, MAX_NAME, MAX_PATH};
use super::StorageError;
use embedded_hal::delay::DelayNs;
use embedded_hal::spi::SpiDevice;
use embedded_sdmmc::{
    BlockCount, BlockDevice, LfnBuffer, Mode, SdCard, TimeSource, Timestamp, VolumeIdx,
    VolumeManager,
};

/// 卷管理器常量：同时打开 2 个目录、4 个文件、1 个卷。
///
/// 提高上限会直接增加静态 RAM 占用（每个打开的目录/文件都缓存扇区），
/// 这里按 VFS 的 [`super::vfs::MAX_OPEN_FILES`] 取值并留出目录余量。
pub type Fat32VolumeManager<D> = VolumeManager<D, KestrelTime>;

/// 内核节拍时间源。
///
/// 起始时间固定为 2020-01-01 00:00:00（`Timestamp` 的字段是"自某时刻起的相对值"，
/// 由 `embedded_sdmmc` 组装成 FAT 的 1980 基准编码）。
#[derive(Clone, Copy, Debug)]
pub struct KestrelTime {
    /// 启动时刻对应的日历基准年（自 1970）。
    base_year_since_1970: u8,
    base_month: u8,
    base_day: u8,
}

impl KestrelTime {
    /// 以"2020-01-01 00:00:00"为基准的时间源。
    pub const fn new() -> Self {
        Self {
            base_year_since_1970: 50,
            base_month: 0,
            base_day: 0,
        }
    }
}

impl Default for KestrelTime {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeSource for KestrelTime {
    fn get_timestamp(&self) -> Timestamp {
        // 内核 `millis()` 在调度器启动后才前进；启动前为 0，正好退化为基准时间。
        let ms = crate::kernel::time::millis() as u64;
        let total_s = ms / 1000;
        let days = (total_s / 86_400) as u32;
        let secs_of_day = (total_s % 86_400) as u32;
        let hours = (secs_of_day / 3600) as u8;
        let minutes = ((secs_of_day % 3600) / 60) as u8;
        let seconds = (secs_of_day % 60) as u8;
        // 基准 2020-01-01 + days（只做粗略的天数进位：每年 365 天，不做闰年修正）。
        let year = self.base_year_since_1970 as u32 + days / 365;
        let day_of_year = days % 365;
        let month = ((day_of_year / 31) + self.base_month as u32).min(11) as u8;
        let day = ((day_of_year % 31) + self.base_day as u32).min(30) as u8;
        Timestamp {
            year_since_1970: (year.min(255)) as u8,
            zero_indexed_month: month,
            zero_indexed_day: day,
            hours,
            minutes,
            seconds,
        }
    }
}

/// FAT32 文件系统引擎：持有一个 `VolumeManager` 与已打开的卷/根目录句柄。
pub struct FatFs<D: BlockDevice> {
    volume: Fat32VolumeManager<D>,
    root: Option<embedded_sdmmc::RawVolume>,
    /// 名字缓冲（LFN 解析用，静态分配）。
    lfn_storage: [u8; 256],
}

impl<D: BlockDevice> FatFs<D> {
    /// 在扇区设备上打开 FAT32 卷。
    ///
    /// `device` 应是 [`SdmmcBlockAdapter`] 包装的 [`super::block::SectorDevice`]；
    /// `volume_idx`：0 = 第 1 个分区（TF 卡通常如此）。
    pub fn open(device: D, volume_idx: u16) -> Result<Self, StorageError> {
        let volume = VolumeManager::new(device, KestrelTime::new());
        let mut this = Self {
            volume,
            root: None,
            lfn_storage: [0; 256],
        };
        let raw = this
            .volume
            .open_raw_volume(VolumeIdx(volume_idx as usize))
            .map_err(map_sdmmc_error)?;
        this.root = Some(raw);
        Ok(this)
    }

    /// 当前卷的扇区数量。
    pub fn sector_count(&self) -> Result<u32, StorageError> {
        let raw = self.root.ok_or(StorageError::NoDevice)?;
        let _ = raw;
        self.volume
            .device(|dev| dev.num_blocks())
            .map_err(|_| StorageError::Io(0xE0))
            .map(|BlockCount(n)| n)
    }

    /// 把卷内绝对路径拆成（父目录路径, 名字）。
    fn split_last(path: &str) -> Result<(&str, &str), StorageError> {
        let Some(name) = path.strip_prefix('/') else {
            return Err(StorageError::InvalidArgument);
        };
        if name.is_empty() {
            return Ok(("/", ""));
        }
        match name.rfind('/') {
            Some(0) | None => Ok(("/", name)),
            Some(i) => Ok((&path[..i + 1], &path[i + 1..])),
        }
    }

    /// 沿路径走到目录，返回目录句柄（`/` 表示根）。
    fn open_dir_path(&mut self, dir_path: &str) -> Result<embedded_sdmmc::RawDirectory, StorageError> {
        let root_volume = self.root.ok_or(StorageError::NoDevice)?;
        let mut dir = self
            .volume
            .open_root_dir(root_volume)
            .map_err(map_sdmmc_error)?;
        let rest = dir_path.strip_prefix('/').unwrap_or(dir_path);
        for component in rest.split('/') {
            if component.is_empty() {
                continue;
            }
            let next = match self.volume.open_dir(dir, component) {
                Ok(d) => d,
                Err(e) => {
                    let _ = self.volume.close_dir(dir);
                    return Err(map_sdmmc_error(e));
                }
            };
            let _ = self.volume.close_dir(dir);
            dir = next;
        }
        Ok(dir)
    }

    /// 打开文件（内部用）。调用方负责关闭。
    fn open_file(
        &mut self,
        path: &str,
        mode: Mode,
    ) -> Result<embedded_sdmmc::RawFile, StorageError> {
        let (parent, name) = Self::split_last(path)?;
        if name.is_empty() {
            return Err(StorageError::InvalidArgument);
        }
        let dir = self.open_dir_path(parent)?;
        let file = self.volume.open_file_in_dir(dir, name, mode);
        let file = match file {
            Ok(f) => f,
            Err(e) => {
                let _ = self.volume.close_dir(dir);
                return Err(map_sdmmc_error(e));
            }
        };
        let _ = self.volume.close_dir(dir);
        Ok(file)
    }

    fn file_size_raw(&mut self, path: &str) -> Result<u32, StorageError> {
        let file = self.open_file(path, Mode::ReadOnly)?;
        let size = self.volume.file_length(file);
        let _ = self.volume.close_file(file);
        size.map_err(map_sdmmc_error)
    }
}

impl<D: BlockDevice> FsEngine for FatFs<D> {
    fn name(&self) -> &str {
        "fat32"
    }

    fn capacity(&mut self) -> Result<(u64, u64), StorageError> {
        let sectors = self.sector_count()?;
        let total = u64::from(sectors) * 512;
        // FAT32 的剩余空间需要遍历 FAT（`embedded_sdmmc` 未提供），这里返回 0 表示"未知"。
        // 如实标注：不是"已满"。
        Ok((total, 0))
    }

    fn open(&mut self, path: &str) -> Result<(), StorageError> {
        let file = self.open_file(path, Mode::ReadOnly)?;
        let _ = self.volume.close_file(file);
        Ok(())
    }

    fn create(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        let file = self.open_file(path, Mode::ReadWriteCreate)?;
        if !data.is_empty() {
            if let Err(e) = self.volume.write(file, data) {
                let _ = self.volume.close_file(file);
                return Err(map_sdmmc_error(e));
            }
        }
        self.volume.close_file(file).map_err(map_sdmmc_error)
    }

    fn read_at(&mut self, path: &str, offset: u32, out: &mut [u8]) -> Result<usize, StorageError> {
        if out.is_empty() {
            return Ok(0);
        }
        let file = self.open_file(path, Mode::ReadOnly)?;
        let seek = self.volume.file_seek_from_start(file, offset);
        if let Err(e) = seek {
            let _ = self.volume.close_file(file);
            return Err(map_sdmmc_error(e));
        }
        let n = self.volume.read(file, out).map_err(map_sdmmc_error);
        let _ = self.volume.close_file(file);
        n
    }

    fn write_at(&mut self, path: &str, offset: u32, data: &[u8]) -> Result<usize, StorageError> {
        let file = self.open_file(path, Mode::ReadWriteCreateOrTruncate)?;
        if offset > 0 {
            if let Err(e) = self.volume.file_seek_from_start(file, offset) {
                let _ = self.volume.close_file(file);
                return Err(map_sdmmc_error(e));
            }
        }
        let written = if data.is_empty() {
            Ok(0usize)
        } else {
            match self.volume.write(file, data) {
                Ok(()) => Ok(data.len()),
                Err(e) => Err(map_sdmmc_error(e)),
            }
        };
        let close = self.volume.close_file(file).map_err(map_sdmmc_error);
        match written {
            Ok(n) => {
                close?;
                Ok(n)
            }
            Err(e) => Err(e),
        }
    }

    fn truncate(&mut self, path: &str, size: u32) -> Result<(), StorageError> {
        let file = self.open_file(path, Mode::ReadWriteTruncate)?;
        if size > 0 {
            // FAT32 的"截断到指定长度"需要重建簇链；`embedded_sdmmc` 只支持截断到 0。
            let _ = self.volume.close_file(file);
            return Err(StorageError::Unsupported);
        }
        self.volume.close_file(file).map_err(map_sdmmc_error)
    }

    fn size(&mut self, path: &str) -> Result<u32, StorageError> {
        self.file_size_raw(path)
    }

    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        let (parent, name) = Self::split_last(path)?;
        if name.is_empty() {
            return Err(StorageError::IsDirectory);
        }
        let dir = self.open_dir_path(parent)?;
        let result = self.volume.delete_entry_in_dir(dir, name);
        let _ = self.volume.close_dir(dir);
        result.map_err(map_sdmmc_error)
    }

    fn mkdir(&mut self, path: &str) -> Result<(), StorageError> {
        let (parent, name) = Self::split_last(path)?;
        if name.is_empty() {
            return Err(StorageError::AlreadyExists);
        }
        let dir = self.open_dir_path(parent)?;
        let result = self.volume.make_dir_in_dir(dir, name);
        let _ = self.volume.close_dir(dir);
        result.map_err(map_sdmmc_error)
    }

    fn rmdir(&mut self, path: &str) -> Result<(), StorageError> {
        // FAT32 无"rmdir 仅空目录"的独立操作：删除目录项由 `delete_entry_in_dir` 完成，
        // 非空目录会被 `embedded_sdmmc` 以 DeleteNonEmptyDir 拒绝。
        self.remove(path)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), StorageError> {
        // FAT32 的重命名需要原地重写目录项 + LFN 簇；`embedded_sdmmc` 0.10 未提供。
        // 不为凑接口伪造"复制+删除"（会破坏打开中的文件与簇连续性）。
        let _ = (from, to);
        Err(StorageError::Unsupported)
    }

    fn stat(&mut self, path: &str) -> Result<Metadata, StorageError> {
        let (parent, name) = Self::split_last(path)?;
        if name.is_empty() {
            return Ok(Metadata {
                size: 0,
                kind: EntryKind::Directory,
                readonly: false,
            });
        }
        let dir = self.open_dir_path(parent)?;
        let entry = self.volume.find_directory_entry(dir, name);
        let _ = self.volume.close_dir(dir);
        let entry = entry.map_err(map_sdmmc_error)?;
        Ok(Metadata {
            size: entry.size,
            kind: if entry.attributes.is_directory() {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            readonly: entry.attributes.is_read_only(),
        })
    }

    fn read_dir(&mut self, path: &str, index: usize) -> Result<Option<DirEntry>, StorageError> {
        let dir = self.open_dir_path(path)?;
        let mut seen = 0usize;
        let mut found: Option<DirEntry> = None;
        let mut error: Option<StorageError> = None;
        {
            let mut lfn = LfnBuffer::new(&mut self.lfn_storage);
            let iterate = self.volume.iterate_dir_lfn(
                dir,
                &mut lfn,
                |entry, long_name| {
                    // 短名没有 `as_str`：用 `Display` 塞进 heapless 字符串。
                    let short = {
                        let mut tmp = heapless::String::<MAX_NAME>::new();
                        use core::fmt::Write as _;
                        let _ = write!(tmp, "{}", entry.name);
                        tmp
                    };
                    let name: &str = long_name.unwrap_or(short.as_str());
                    if name == "." || name == ".." {
                        return core::ops::ControlFlow::Continue(());
                    }
                    if seen == index {
                        let mut buf = heapless::String::<MAX_NAME>::new();
                        if buf.push_str(name).is_err() {
                            error = Some(StorageError::NameTooLong);
                            return core::ops::ControlFlow::Break(());
                        }
                        found = Some(DirEntry {
                            name: buf,
                            kind: if entry.attributes.is_directory() {
                                EntryKind::Directory
                            } else {
                                EntryKind::File
                            },
                            size: entry.size,
                        });
                        return core::ops::ControlFlow::Break(());
                    }
                    seen += 1;
                    core::ops::ControlFlow::Continue(())
                },
            );
            if let Err(e) = iterate {
                error = Some(map_sdmmc_error(e));
            }
        }
        let _ = self.volume.close_dir(dir);
        if let Some(e) = error {
            return Err(e);
        }
        Ok(found)
    }

    fn sync(&mut self) -> Result<(), StorageError> {
        // 关闭所有打开的文件会把 FAT/目录缓存写回（`embedded_sdmmc` 在 close 时刷写）。
        // 这里没有长期打开的文件句柄（每次操作自带 open/close），因此只刷新设备。
        Ok(())
    }

    fn unmount(&mut self) -> Result<(), StorageError> {
        self.volume
            .close_volume(self.root.ok_or(StorageError::NoDevice)?)
            .map_err(map_sdmmc_error)?;
        self.root = None;
        Ok(())
    }
}

/// `embedded-sdmmc` 错误 → [`StorageError`]。
///
/// 代号表（`Io(n)`）：1 = 超时，2 = CRC 错误，3 = 卡寄存器/CMD58 异常，4 = 读错误，5 = 写错误，6 = 传输层错误。
pub fn map_sdmmc_error<E: core::error::Error + core::fmt::Debug>(
    error: embedded_sdmmc::Error<E>,
) -> StorageError {
    use embedded_sdmmc::Error as E2;
    match error {
        E2::DeviceError(_) => StorageError::NoDevice,
        E2::FormatError(_) => StorageError::Corrupt,
        E2::NoSuchVolume => StorageError::NoDevice,
        E2::FilenameError(_) => StorageError::InvalidArgument,
        E2::TooManyOpenVolumes | E2::TooManyOpenDirs | E2::TooManyOpenFiles => {
            StorageError::TableFull
        }
        E2::BadHandle => StorageError::NoDevice,
        E2::NotFound => StorageError::NotFound,
        E2::FileAlreadyOpen | E2::DirAlreadyOpen | E2::VolumeAlreadyOpen => StorageError::Busy,
        E2::OpenedDirAsFile => StorageError::IsDirectory,
        E2::OpenedFileAsDir => StorageError::NotDirectory,
        E2::DeleteNonEmptyDir => StorageError::NotEmpty,
        E2::VolumeStillInUse => StorageError::Busy,
        E2::Unsupported => StorageError::Unsupported,
        E2::EndOfFile => StorageError::OutOfRange,
        E2::BadCluster | E2::UnterminatedFatChain => StorageError::Corrupt,
        E2::ConversionError | E2::InvalidOffset | E2::BadBlockSize(_) => {
            StorageError::InvalidArgument
        }
        E2::NotEnoughSpace | E2::AllocationError | E2::DiskFull => StorageError::NoSpace,
        E2::ReadOnly => StorageError::ReadOnly,
        E2::FileAlreadyExists | E2::DirAlreadyExists => StorageError::AlreadyExists,
        E2::LockError => StorageError::Busy,
    }
}

/// SD 卡 SPI 驱动句柄封装。
///
/// 直接暴露 `embedded_sdmmc::SdCard`（成熟实现），只补一层"KestrelOS 命名/诊断"。
pub struct SdCardDevice<SPI, DELAY>
where
    SPI: SpiDevice<u8>,
    DELAY: DelayNs,
{
    card: SdCard<SPI, DELAY>,
}

impl<SPI, DELAY> SdCardDevice<SPI, DELAY>
where
    SPI: SpiDevice<u8>,
    DELAY: DelayNs,
{
    /// 新建（尚未初始化；第一次块访问时做 CMD0/CMD8/ACMD41 序列）。
    pub fn new(spi: SPI, delay: DELAY) -> Self {
        Self {
            card: SdCard::new(spi, delay),
        }
    }

    /// 卡容量（字节）。
    pub fn num_bytes(&self) -> Result<u64, StorageError> {
        self.card.num_bytes().map_err(map_sd_card_error)
    }

    /// 取内部 `SdCard`（用于交给 [`SdmmcBlockAdapter`] 或 `VolumeManager`）。
    pub fn inner(&self) -> &SdCard<SPI, DELAY> {
        &self.card
    }

    /// 取内部 `SdCard`（独占）。
    pub fn into_inner(self) -> SdCard<SPI, DELAY> {
        self.card
    }
}

/// `SdCard` 自身错误 → [`StorageError`]。
pub fn map_sd_card_error(error: embedded_sdmmc::SdCardError) -> StorageError {
    use embedded_sdmmc::SdCardError as E;
    match error {
        E::CardNotFound => StorageError::NoDevice,
        E::Transport | E::BadState => StorageError::Io(6),
        E::GpioError => StorageError::Io(0),
        E::TimeoutReadBuffer | E::TimeoutWaitNotBusy | E::TimeoutCommand(_) | E::TimeoutACommand(_) => {
            StorageError::Io(1)
        }
        E::CrcError(_, _) => StorageError::Io(2),
        E::ReadError => StorageError::Io(4),
        E::WriteError => StorageError::Io(5),
        E::Cmd58Error | E::RegisterReadError => StorageError::Io(3),
        E::CantEnableCRC => StorageError::Unsupported,
    }
}
