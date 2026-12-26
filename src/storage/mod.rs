//! 存储子系统（Task 4）：独立于 Kernel 的统一存储/文件系统层。
//!
//! ```text
//! applications / drivers
//!        ↓
//! VFS（src/storage/vfs.rs）—— 挂载表 + 打开文件表 + POSIX 风格路径接口
//!        ↓  FsEngine trait（对象安全：不泛型、不带生命周期参数）
//! 文件系统引擎：LittleFS（src/storage/littlefs.rs） | FAT32（src/storage/sd.rs）
//!        ↓  介质接口
//! 存储设备：SPI NOR（src/storage/nor.rs） | TF/SD 卡（src/storage/sd.rs） | 内存 NOR（src/storage/ram.rs）
//!        ↓
//! embedded-storage trait（NOR / NAND 介质）· embedded-sdmmc BlockDevice（扇区介质）
//! ```
//!
//! # 分层原则（任务书 §五）
//!
//! - **文件系统不进 Kernel**：本模块只使用内核已公开的任务同步能力（[`crate::kernel::sync`]）
//!   与系统节拍；反过来 `src/kernel/`、`src/arch/` 完全不依赖本模块
//!   （`./run.sh --check` 的纯度检查仍成立）。
//! - **不引入 C 工具链**：官方 `littlefs2` crate 通过 `littlefs2-sys` 用
//!   `arm-none-eabi-gcc` 编译 C 源码，本仓库的构建环境（以及 CI）没有交叉 C 编译器，
//!   因此改用 `littlecore-littlefs-core`（纯 Rust、`no_std`、零依赖、BSD-3-Clause 的
//!   LittleFS v2 实现）。选型记录见 `docs/dependency-selection.md`。
//! - **不掩盖硬件差异**：NOR 的"编程只能 1→0、擦除按块"与 NAND 的"页读写、块擦除、带 ECC
//!   与坏块"是两种介质，分别用 [`block`] 与 [`nand`] 两套接口表达，不强行统一。
//!
//! # 未完成 / 未验证（如实）
//!
//! - 本模块**没有在实体 TF 卡 / NOR / NAND 上运行过**（任务书修订版不要求实机）。验证级别见
//!   `docs/architecture/storage-design.md` §6 的验证矩阵：编译通过 + QEMU 内存介质功能自测。
//! - 并发：VFS 用自旋锁保护挂载表/打开文件表，文件系统引擎内部再加一把总线锁；
//!   不是"多线程文件系统"，不提供跨挂载点的原子操作。
//! - 掉电一致性：LittleFS 自身有掉电恢复能力（见上游设计）；NAND 管理层的恢复靠
//!   双副本超级块 + 日志段，见 [`nand`] 模块文档。

pub mod block;
pub mod ram;
pub mod vfs;

#[cfg(feature = "storage-nor")]
pub mod littlefs;
#[cfg(feature = "storage-nor")]
pub mod nor;
#[cfg(feature = "storage-sdcard")]
pub mod sd;
#[cfg(feature = "storage-nand")]
pub mod nand;
#[cfg(feature = "storage-nand")]
pub mod spi_nand;
#[cfg(feature = "storage-params")]
pub mod params;

use core::cell::UnsafeCell;

// 让下游只需 `use crate::storage::*`。
pub use block::{BlockGeometry, SectorDevice, SECTOR_SIZE};
pub use vfs::{
    DirEntry, EntryKind, FileHandle, FsEngine, Metadata, OpenFlags, SeekFrom, Vfs, VfsError,
};

/// 存储层统一错误类型。
///
/// 各引擎/驱动的错误都映射到这里；`Io` 保留底层错误码，便于诊断。
/// 不保留底层错误**文本**：嵌入式环境没有堆来拼接错误字符串，
/// 诊断信息靠 `Io(u32)` 的代号 + `docs/architecture/storage-design.md` 的错误码表。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StorageError {
    /// 底层总线/介质 I/O 失败（代号由驱动定义：见各驱动的 `io_code` 注释）。
    Io(u32),
    /// 设备或文件系统不支持该操作（例如在只读介质上写）。
    Unsupported,
    /// 参数非法：路径为空、名字含非法字符、对齐不满足等。
    InvalidArgument,
    /// 地址/长度越界（超出设备容量）。
    OutOfRange,
    /// 介质写满（空间不足）。
    NoSpace,
    /// 目标不存在。
    NotFound,
    /// 目标已存在。
    AlreadyExists,
    /// 目录非空，不能删除。
    NotEmpty,
    /// 路径指向目录，但操作要求文件。
    IsDirectory,
    /// 路径指向文件，但操作要求目录。
    NotDirectory,
    /// 文件系统或管理工作区已损坏（元数据校验失败、ECC 不可纠正等）。
    Corrupt,
    /// 介质处于只读状态（写保护 / 只读挂载）。
    ReadOnly,
    /// 资源忙：设备正在被另一个任务使用（锁竞争或状态机不允许）。
    Busy,
    /// 未找到设备 / 未挂载。
    NoDevice,
    /// 打开文件或挂载点数量超出静态表容量。
    TableFull,
    /// 名字超过上限（[`vfs::MAX_NAME`]）。
    NameTooLong,
    /// 关闭时发现未写回的数据（引擎要求显式 `sync`）。
    Dirty,
}

impl core::error::Error for StorageError {}

impl core::fmt::Display for StorageError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            StorageError::Io(code) => write!(f, "I/O 错误（代号 {code}）"),
            StorageError::Unsupported => f.write_str("不支持的操作"),
            StorageError::InvalidArgument => f.write_str("参数非法"),
            StorageError::OutOfRange => f.write_str("越界"),
            StorageError::NoSpace => f.write_str("空间不足"),
            StorageError::NotFound => f.write_str("不存在"),
            StorageError::AlreadyExists => f.write_str("已存在"),
            StorageError::NotEmpty => f.write_str("目录非空"),
            StorageError::IsDirectory => f.write_str("是目录"),
            StorageError::NotDirectory => f.write_str("不是目录"),
            StorageError::Corrupt => f.write_str("数据损坏"),
            StorageError::ReadOnly => f.write_str("只读"),
            StorageError::Busy => f.write_str("忙"),
            StorageError::NoDevice => f.write_str("无设备"),
            StorageError::TableFull => f.write_str("表已满"),
            StorageError::NameTooLong => f.write_str("名字过长"),
            StorageError::Dirty => f.write_str("有未写回的数据"),
        }
    }
}

impl embedded_storage::nor_flash::NorFlashError for StorageError {
    fn kind(&self) -> embedded_storage::nor_flash::NorFlashErrorKind {
        use embedded_storage::nor_flash::NorFlashErrorKind as K;
        match self {
            StorageError::Io(_) => K::Other,
            StorageError::OutOfRange => K::OutOfBounds,
            StorageError::InvalidArgument => K::NotAligned,
            StorageError::Unsupported
            | StorageError::Corrupt
            | StorageError::ReadOnly
            | StorageError::Busy
            | StorageError::NoSpace
            | StorageError::NotFound
            | StorageError::AlreadyExists
            | StorageError::NotEmpty
            | StorageError::IsDirectory
            | StorageError::NotDirectory
            | StorageError::NoDevice
            | StorageError::TableFull
            | StorageError::NameTooLong
            | StorageError::Dirty => K::Other,
        }
    }
}

/// 静态单次初始化单元（`no_std`、无堆、无锁）。
///
/// 用途：把"驱动对象 / 文件系统引擎 / 工作区"放进静态存储，再以 `&'static mut` 交给
/// [`vfs::Vfs`] 的挂载表。语义与 `static_cell` 一类 crate 相同，只有 20 行，故不引依赖。
///
/// # 安全契约
///
/// - [`StaticCell::init`] 只能成功一次；第二次返回 `None`（不覆盖已有值）。
/// - 取出 `&'static mut T` 后，调用方必须保证任一时刻只有一处可变访问（本仓库的做法：
///   由 [`vfs::Vfs`] 的挂载表独占持有，所有访问都在 VFS 的锁内）。
pub struct StaticCell<T> {
    inner: UnsafeCell<Option<T>>,
}

// SAFETY: 访问只发生在 [`StaticCell::init`] 与调用方保证的单线程临界区内；
// 本仓库所有 `StaticCell` 都在任务上下文初始化、之后由 VFS 锁串行化访问。
unsafe impl<T> Sync for StaticCell<T> {}

impl<T> StaticCell<T> {
    /// 创建空单元。
    pub const fn new() -> Self {
        Self {
            inner: UnsafeCell::new(None),
        }
    }

    /// 初始化并返回 `&'static mut T`。重复初始化返回 `None`。
    pub fn init(&'static self, value: T) -> Option<&'static mut T> {
        // SAFETY: 见 `Sync` 的说明；`init` 只在单线程（任务上下文）调用，
        // 且下面的 `is_some` 检查与写入之间不会再被重入（本仓库调用点都在启动阶段）。
        unsafe {
            let slot = &mut *self.inner.get();
            if slot.is_some() {
                return None;
            }
            *slot = Some(value);
            slot.as_mut()
        }
    }

    /// 取已有值的共享引用。
    pub fn get(&'static self) -> Option<&'static T> {
        // SAFETY: 值只在本单元内，生命周期按 `'static` 延长；共享引用不与 `&mut` 同时存在
        // 由调用方保证（本仓库只在 VFS 锁内通过 `FsEngine` 访问）。
        unsafe { (*self.inner.get()).as_ref() }
    }

    /// 取已有值的独占引用。
    ///
    /// 只在调用方保证没有其它活动引用时使用。
    pub fn get_mut(&'static self) -> Option<&'static mut T> {
        // SAFETY: 同 `get`；独占性由调用方（VFS 锁 / 启动阶段）保证。
        unsafe { (*self.inner.get()).as_mut() }
    }

    /// 是否已初始化。
    pub fn is_init(&self) -> bool {
        // SAFETY: 只读检查；初始化只发生在单线程。
        unsafe { (*self.inner.get()).is_some() }
    }
}

impl<T> Default for StaticCell<T> {
    fn default() -> Self {
        Self::new()
    }
}
