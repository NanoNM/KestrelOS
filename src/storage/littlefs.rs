//! LittleFS 文件系统引擎（任务书 §五.3）。基于 `littlefs-rust-core`。
//!
//! # 选型记录（为什么不是官方 C 版 `littlefs2` crate）
//!
//! | 候选 | 结论 | 原因 |
//! | --- | --- | --- |
//! | `littlefs2` 0.5（官方 C 源码绑定） | ✗ 不采用 | `littlefs2-sys` 用 `cc` 调 `arm-none-eabi-gcc` 编译 C；本机与 CI 都没有交叉 C 编译器 |
//! | `littlefs2-rust` 0.1.1 | ✗ | 依赖 `std` + `alloc`，`#![no_std]` 不成立 |
//! | `littlecore-littlefs-core` 0.1 | ✗ | 无 `format`，读写接口用作用域品牌生命周期（`RwFile<'id>`），无法放进静态 VFS 表 |
//! | `littlefs-rust`（安全封装） | ✗ | 必需 `alloc`（`Box`/`Vec`/`String`），KestrelOS 无堆 |
//! | **`littlefs-rust-core` 0.1** | ✓ | 纯 Rust、`no_std`、零依赖、BSD-3-Clause、按 C 源码逐函数移植（含 `lfs_format`）、磁盘格式兼容 LittleFS v2；C 风格 API 反而适合无堆静态缓冲 |
//!
//! 代价（如实）：`littlefs-rust-core` 版本 0.1.0、维护者单一，成熟度低于官方 C 实现；
//! 本引擎的验证范围只到"QEMU 内存 NOR 上的功能自测"，见 `docs/architecture/storage-design.md` §6。
//!
//! # 无堆约束下的资源
//!
//! LittleFS 在 C 里靠 `malloc` 分配 read/prog 缓存与 lookahead 位图。这里改为**调用方
//! 持有的静态缓冲**：
//!
//! - `read_buf` / `prog_buf`：各 `CACHE` 字节（默认 256）；
//! - `lookahead_buf`：`LOOKAHEAD` 字节（默认 32，覆盖 256 个块）；
//! - 每次文件操作复用同一个栈上 `LfsFile`（`MaybeUninit`，不分配）。
//!
//! # 指针刷新（重要）
//!
//! `LfsConfig` 里存的是裸指针（设备上下文、三个缓冲、`Lfs.cfg`）。如果本结构被移动，
//! 这些指针会失效。因此**每次进入核心库之前**都调用 [`LittleFs::prepare`] 重新装载一遍
//! 指针；只要结构在调用期间不被移动（`&mut self` 保证），指针就是有效的。
//! 这条规则也意味着：挂载后不要再把本结构 move 到别处（塞进 `StaticCell` 之后就固定了）。

use super::vfs::{DirEntry, EntryKind, FsEngine, Metadata, MAX_NAME, MAX_PATH};
use super::StorageError;
use core::ffi::c_void;
use core::mem::MaybeUninit;
use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};
use littlefs_rust_core::{
    LFS_ERR_CORRUPT, LFS_ERR_EXIST, LFS_ERR_INVAL, LFS_ERR_IO, LFS_ERR_ISDIR, LFS_ERR_NAMETOOLONG,
    LFS_ERR_NOATTR, LFS_ERR_NOENT, LFS_ERR_NOMEM, LFS_ERR_NOSPC, LFS_ERR_NOTDIR, LFS_ERR_NOTEMPTY,
    Lfs, LfsConfig, LfsFileConfig, LfsInfo,
};

/// LittleFS 的块大小（与 `embedded-storage` 的擦除块一致）。
pub const BLOCK_SIZE: u32 = 4096;
/// 最小读取粒度。
pub const READ_SIZE: u32 = 16;
/// 最小编程粒度。
pub const PROG_SIZE: u32 = 16;
/// 读/写缓存大小（静态，占本结构内存）。
pub const CACHE: usize = 256;
/// 分配位图大小（字节；每字节 8 个块）。
pub const LOOKAHEAD: usize = 32;
/// 目录项名字上限（LittleFS 的 `name_max`，经 VFS 时受 [`MAX_NAME`] 限制）。
pub const LFS_NAME_MAX: u32 = 64;
/// 文件大小上限（1 MiB；嵌入式卷足够，且便于 `u32` 运算不溢出）。
pub const LFS_FILE_MAX: u32 = 1 << 20;

// lfs.h 的 open 标志（C 常量，`littlefs-rust-core` 未导出）。
const LFS_O_RDONLY: i32 = 1;
const LFS_O_WRONLY: i32 = 2;
const LFS_O_CREAT: i32 = 0x0100;
const LFS_O_EXCL: i32 = 0x0200;
const LFS_O_TRUNC: i32 = 0x0400;
const LFS_SEEK_SET: i32 = 0;

/// NOR 介质接口（LittleFS 需要的最小语义：按块读、按页编程、按块擦除）。
///
/// 与 `littlefs-rust` 的 `Storage` trait 同形，但错误类型换成 [`StorageError`]，
/// 便于与 VFS 的错误体系统一。
pub trait NorStorage {
    /// 读 `block` 内 `offset` 处的 `buf.len()` 字节。
    fn read(&mut self, block: u32, offset: u32, buf: &mut [u8]) -> Result<(), StorageError>;
    /// 编程 `block` 内 `offset` 处的 `data`（目标区域必须已擦除）。
    fn program(&mut self, block: u32, offset: u32,
    data: &[u8]) -> Result<(), StorageError>;
    /// 擦除 `block`。
    fn erase(&mut self, block: u32) -> Result<(), StorageError>;
    /// 写回/屏障。默认无操作。
    fn sync(&mut self) -> Result<(), StorageError> {
        Ok(())
    }
    /// 块数量（卷容量 / [`BLOCK_SIZE`]）。
    fn block_count(&self) -> u32;
}

/// 任何满足 `embedded-storage` NOR 合同的设备都可直接作为 LittleFS 介质。
impl<D: ReadNorFlash + NorFlash> NorStorage for D {
    fn read(&mut self, block: u32, offset: u32, buf: &mut [u8]) -> Result<(), StorageError> {
        let base = block
            .checked_mul(BLOCK_SIZE)
            .ok_or(StorageError::OutOfRange)?;
        let abs = base.checked_add(offset).ok_or(StorageError::OutOfRange)?;
        ReadNorFlash::read(self, abs, buf).map_err(|_| StorageError::Io(1))
    }

    fn program(&mut self, block: u32, offset: u32, data: &[u8]) -> Result<(), StorageError> {
        let base = block
            .checked_mul(BLOCK_SIZE)
            .ok_or(StorageError::OutOfRange)?;
        let abs = base.checked_add(offset).ok_or(StorageError::OutOfRange)?;
        NorFlash::write(self, abs, data).map_err(|_| StorageError::Io(2))
    }

    fn erase(&mut self, block: u32) -> Result<(), StorageError> {
        let base = block
            .checked_mul(BLOCK_SIZE)
            .ok_or(StorageError::OutOfRange)?;
        let end = base.checked_add(BLOCK_SIZE).ok_or(StorageError::OutOfRange)?;
        NorFlash::erase(self, base, end).map_err(|_| StorageError::Io(3))
    }

    fn block_count(&self) -> u32 {
        (self.capacity() as u32) / BLOCK_SIZE
    }
}

/// C 回调里的设备上下文。
struct LfsContext<D: NorStorage> {
    dev: D,
}

/// 打开文件所需调用方缓存的容器（`lfs_file_opencfg`）。
///
/// littlefs 的 `lfs_file_open` 走 `lfs_malloc(cache_size)`；本仓库没有堆，所以改用
/// `lfs_file_opencfg` + 这块**静态**缓存。`LfsFileConfig` 必须比打开的文件活得久
/// （核心库保存它的裸指针），因此它同时是静态的。
///
/// 边界（如实）：这是一块**全卷共享**的缓存，同一时刻只允许一个文件处于打开状态——
/// 这正是 `vfs::Vfs` 锁内的语义（所有文件 I/O 串行）。若将来要多挂载点并行，需要按卷
/// 各自持有缓存。
struct FileIo {
    buf: [u8; CACHE],
    cfg: LfsFileConfig,
}

/// 全局文件缓存容器（一次性初始化）。
static FILE_IO: super::StaticCell<FileIo> = super::StaticCell::new();

/// 取（必要时初始化）静态文件缓存配置指针。
fn file_cfg() -> Result<&'static LfsFileConfig, StorageError> {
    let io = FILE_IO
        .init(FileIo {
            buf: [0; CACHE],
            cfg: LfsFileConfig {
                buffer: core::ptr::null_mut(),
                attrs: core::ptr::null_mut(),
                attr_count: 0,
            },
        })
        .or_else(|| FILE_IO.get_mut())
        .ok_or(StorageError::Io(0x30))?;
    if io.cfg.buffer.is_null() {
        // 用静态位置的地址填指针（不能用临时变量的地址，结构会移动）。
        io.cfg.buffer = io.buf.as_mut_ptr() as *mut c_void;
    }
    Ok(&io.cfg)
}

/// littlefs 读回调。
unsafe extern "C" fn read_cb<D: NorStorage>(
    cfg: *const LfsConfig,
    block: u32,
    off: u32,
    buf: *mut u8,
    size: u32,
) -> i32 {
    // SAFETY: `cfg` 来自本模块的 `LfsConfig`；`context` 指向存活的 `LfsContext<D>`。
    let ctx = unsafe { &mut *((*cfg).context as *mut LfsContext<D>) };
    let slice = unsafe { core::slice::from_raw_parts_mut(buf, size as usize) };
    match ctx.dev.read(block, off, slice) {
        Ok(()) => 0,
        Err(_) => LFS_ERR_IO,
    }
}

/// littlefs 编程回调。
unsafe extern "C" fn prog_cb<D: NorStorage>(
    cfg: *const LfsConfig,
    block: u32,
    off: u32,
    buf: *const u8,
    size: u32,
) -> i32 {
    // SAFETY: 同 `read_cb`。
    let ctx = unsafe { &mut *((*cfg).context as *mut LfsContext<D>) };
    let slice = unsafe { core::slice::from_raw_parts(buf, size as usize) };
    match ctx.dev.program(block, off, slice) {
        Ok(()) => 0,
        Err(_) => LFS_ERR_IO,
    }
}

/// littlefs 擦除回调。
unsafe extern "C" fn erase_cb<D: NorStorage>(cfg: *const LfsConfig, block: u32) -> i32 {
    // SAFETY: 同 `read_cb`。
    let ctx = unsafe { &mut *((*cfg).context as *mut LfsContext<D>) };
    match ctx.dev.erase(block) {
        Ok(()) => 0,
        Err(_) => LFS_ERR_IO,
    }
}

/// littlefs sync 回调。
unsafe extern "C" fn sync_cb<D: NorStorage>(cfg: *const LfsConfig) -> i32 {
    // SAFETY: 同 `read_cb`。
    let ctx = unsafe { &mut *((*cfg).context as *mut LfsContext<D>) };
    match ctx.dev.sync() {
        Ok(()) => 0,
        Err(_) => LFS_ERR_IO,
    }
}

/// littlefs 错误码 → [`StorageError`]。
fn map_lfs_error(code: i32) -> StorageError {
    match code {
        LFS_ERR_CORRUPT => StorageError::Corrupt,
        LFS_ERR_NOENT => StorageError::NotFound,
        LFS_ERR_EXIST => StorageError::AlreadyExists,
        LFS_ERR_NOTDIR => StorageError::NotDirectory,
        LFS_ERR_ISDIR => StorageError::IsDirectory,
        LFS_ERR_NOTEMPTY => StorageError::NotEmpty,
        LFS_ERR_INVAL => StorageError::InvalidArgument,
        LFS_ERR_NOSPC => StorageError::NoSpace,
        LFS_ERR_NOMEM => StorageError::Io(12),
        LFS_ERR_NAMETOOLONG => StorageError::NameTooLong,
        LFS_ERR_NOATTR => StorageError::Io(61),
        LFS_ERR_IO => StorageError::Io(5),
        _ => StorageError::Io(code.unsigned_abs()),
    }
}

/// 把 VFS 路径转成 littlefs 需要的 NUL 结尾缓冲。
fn path_c(cpath: &str) -> Result<([u8; MAX_PATH + 1], usize), StorageError> {
    let bytes = cpath.as_bytes();
    if bytes.len() > MAX_PATH {
        return Err(StorageError::NameTooLong);
    }
    let mut buf = [0u8; MAX_PATH + 1];
    buf[..bytes.len()].copy_from_slice(bytes);
    Ok((buf, bytes.len()))
}

/// LittleFS 卷（挂载后供 [`FsEngine`] 使用）。
///
/// 生命周期约定：挂载后**不要移动**（放在 `StaticCell`/静态里）。
pub struct LittleFs<D: NorStorage> {
    fs: MaybeUninit<Lfs>,
    cfg: LfsConfig,
    ctx: LfsContext<D>,
    read_buf: [u8; CACHE],
    prog_buf: [u8; CACHE],
    lookahead_buf: [u8; LOOKAHEAD],
    block_count: u32,
    mounted: bool,
    format_calls: u32,
    block_cycles: i32,
}

impl<D: NorStorage> LittleFs<D> {
    /// 构造配置（不触碰介质）。
    fn build(dev: D, block_count: u32) -> Result<Self, StorageError> {
        if block_count < 8 {
            // littlefs 至少需要 2 个 superblock 块 + 2 个根目录块 + 数据块。
            return Err(StorageError::InvalidArgument);
        }
        let cfg = LfsConfig {
            context: core::ptr::null_mut(),
            read: Some(read_cb::<D>),
            prog: Some(prog_cb::<D>),
            erase: Some(erase_cb::<D>),
            sync: Some(sync_cb::<D>),
            read_size: READ_SIZE,
            prog_size: PROG_SIZE,
            block_size: BLOCK_SIZE,
            block_count,
            // 见 KI-039：`block_cycles > 0` 会在 debug 构建里触发上游移植的
            // `lfs_alignup` u32 溢出（新擦除块的 `rev = 0xFFFFFFFF`）。默认 `-1`（关闭磨损
            // 均衡），与上游测试 harness（`tests/common/mod.rs`）一致；该 crate 断言
            // `block_cycles != 0`。release 构建可用 [`LittleFs::with_block_cycles`] 打开。
            block_cycles: -1,
            cache_size: CACHE as u32,
            lookahead_size: LOOKAHEAD as u32,
            compact_thresh: u32::MAX,
            read_buffer: core::ptr::null_mut(),
            prog_buffer: core::ptr::null_mut(),
            lookahead_buffer: core::ptr::null_mut(),
            name_max: LFS_NAME_MAX,
            file_max: LFS_FILE_MAX,
            attr_max: 1022,
            metadata_max: 0,
            inline_max: 0,
        };
        Ok(Self {
            fs: MaybeUninit::zeroed(),
            cfg,
            ctx: LfsContext { dev },
            read_buf: [0; CACHE],
            prog_buf: [0; CACHE],
            lookahead_buf: [0; LOOKAHEAD],
            block_count,
            mounted: false,
            format_calls: 0,
            block_cycles: -1,
        })
    }

    /// 设置磨损均衡周期（`block_cycles`，`<= 0` = 关闭）。
    ///
    /// **debug 构建不要开**：`littlefs-rust-core 0.1` 的 `lfs_alignup(dir->rev, ...)` 在
    /// 新擦除块（`rev = 0xFFFFFFFF`）上会 u32 溢出 panic（KI-039）。release 构建下与上游 C
    /// 行为一致（无符号回绕）。
    pub fn with_block_cycles(mut self, block_cycles: i32) -> Self {
        self.block_cycles = block_cycles;
        self.cfg.block_cycles = block_cycles;
        self
    }

    /// 当前 `block_cycles`（`<= 0` = 关闭磨损均衡；该 crate 不接受 0，关闭用 `-1`）。
    pub fn block_cycles(&self) -> i32 {
        self.block_cycles
    }

    /// 格式化并挂载（卷上原有数据全部丢弃）。
    pub fn format(mut dev: D, block_count: u32) -> Result<Self, StorageError> {
        let mut this = Self::build(dev, block_count)?;
        this.prepare();
        // SAFETY: `fs` 指向本结构的 MaybeUninit 槽；`cfg` 已由 `prepare` 装好指针。
        let rc = unsafe {
            littlefs_rust_core::lfs_format(this.fs.as_mut_ptr(), &this.cfg)
        };
        if rc < 0 {
            return Err(map_lfs_error(rc));
        }
        this.format_calls = 1;
        this.mount_inner().map(|()| this)
    }

    /// 挂载已有卷（未格式化 / 损坏会返回错误，不自动格式化）。
    pub fn mount(mut dev: D, block_count: u32) -> Result<Self, StorageError> {
        let mut this = Self::build(dev, block_count)?;
        this.prepare();
        this.mount_inner().map(|()| this)
    }

    fn mount_inner(&mut self) -> Result<(), StorageError> {
        self.prepare();
        // SAFETY: 同上。
        let rc = unsafe { littlefs_rust_core::lfs_mount(self.fs.as_mut_ptr(), &self.cfg) };
        if rc < 0 {
            return Err(map_lfs_error(rc));
        }
        self.mounted = true;
        Ok(())
    }

    /// 每次进入核心库前刷新裸指针（见模块文档"指针刷新"）。
    fn prepare(&mut self) {
        self.cfg.context = &mut self.ctx as *mut LfsContext<D> as *mut c_void;
        self.cfg.read_buffer = self.read_buf.as_mut_ptr() as *mut c_void;
        self.cfg.prog_buffer = self.prog_buf.as_mut_ptr() as *mut c_void;
        self.cfg.lookahead_buffer = self.lookahead_buf.as_mut_ptr() as *mut c_void;
        // 核心库在挂载时会把配置里的三个缓冲地址**复制进 `Lfs` 自身**：
        // `rcache.buffer` / `pcache.buffer` / `lookahead.buffer`。结构一旦被移动，
        // 这三个指针就指向旧的栈地址（症状：BusFault，BFAR 是垃圾值，KI-039）。
        // 所以每次进核心库前把它们一并刷新到本结构的静态缓冲上。
        unsafe {
            let fs = self.fs.as_mut_ptr();
            (*fs).cfg = &self.cfg as *const LfsConfig;
            (*fs).rcache.buffer = self.read_buf.as_mut_ptr();
            (*fs).pcache.buffer = self.prog_buf.as_mut_ptr();
            (*fs).lookahead.buffer = self.lookahead_buf.as_mut_ptr();
        }
    }

    /// 取 `Lfs` 裸指针（只在 `prepare` 之后使用）。
    fn lfs(&mut self) -> *mut Lfs {
        self.fs.as_mut_ptr()
    }

    /// 块数量。
    pub fn block_count(&self) -> u32 {
        self.block_count
    }

    /// 是否已挂载。
    pub fn is_mounted(&self) -> bool {
        self.mounted
    }

    /// 已使用的块数（`lfs_fs_size`）。
    pub fn used_blocks(&mut self) -> Result<u32, StorageError> {
        self.ensure_mounted()?;
        self.prepare();
        let n = unsafe { littlefs_rust_core::lfs_fs_size(self.lfs()) };
        if n < 0 {
            Err(map_lfs_error(n))
        } else {
            Ok(n as u32)
        }
    }

    fn ensure_mounted(&self) -> Result<(), StorageError> {
        if self.mounted { Ok(()) } else { Err(StorageError::NoDevice) }
    }

    /// 打开文件 → 执行 `f` → 关闭文件（`LfsFile` 全程留在本函数栈帧，**不会被移动**）。
    ///
    /// 为什么不能用"返回 `OpenedFile` 再在外部操作"：核心库在 `lfs_file_opencfg` 里把
    /// `LfsFile*` 挂进 `lfs->mlist`，随后若把 `LfsFile` 按值返回（move）到调用者栈帧，
    /// `mlist` 就指向旧地址（症状：BusFault，BFAR 为垃圾值——KI-039 的第四处缺陷）。
    fn with_file<R>(
        &mut self,
        path: &str,
        flags: i32,
        f: impl FnOnce(&mut Self, *mut littlefs_rust_core::LfsFile) -> Result<R, StorageError>,
    ) -> Result<R, StorageError> {
        self.ensure_mounted()?;
        self.prepare();
        let (cpath, _) = path_c(path)?;
        let cfg = file_cfg()? as *const LfsFileConfig;
        let mut file = MaybeUninit::<littlefs_rust_core::LfsFile>::zeroed();
        let rc = unsafe {
            littlefs_rust_core::lfs_file_opencfg(
                self.lfs(),
                file.as_mut_ptr(),
                cpath.as_ptr(),
                flags,
                cfg,
            )
        };
        if rc < 0 {
            return Err(map_lfs_error(rc));
        }
        let ptr = file.as_mut_ptr();
        let out = f(self, ptr);
        self.prepare();
        let close_rc = unsafe { littlefs_rust_core::lfs_file_close(self.lfs(), ptr) };
        match out {
            Ok(value) => {
                if close_rc < 0 {
                    Err(map_lfs_error(close_rc))
                } else {
                    Ok(value)
                }
            }
            Err(e) => Err(e),
        }
    }

    fn stat_raw(&mut self, path: &str) -> Result<(u8, u32), StorageError> {
        self.ensure_mounted()?;
        self.prepare();
        let (cpath, _) = path_c(path)?;
        let mut info = MaybeUninit::<LfsInfo>::zeroed();
        let rc = unsafe { littlefs_rust_core::lfs_stat(self.lfs(), cpath.as_ptr(), info.as_mut_ptr()) };
        if rc < 0 {
            return Err(map_lfs_error(rc));
        }
        let info = unsafe { info.assume_init() };
        Ok((info.type_, info.size))
    }
}

impl<D: NorStorage> FsEngine for LittleFs<D> {
    fn name(&self) -> &str {
        "littlefs"
    }

    fn capacity(&mut self) -> Result<(u64, u64), StorageError> {
        self.ensure_mounted()?;
        let total = u64::from(self.block_count) * u64::from(BLOCK_SIZE);
        let used = u64::from(self.used_blocks()?) * u64::from(BLOCK_SIZE);
        Ok((total, total.saturating_sub(used)))
    }

    fn open(&mut self, path: &str) -> Result<(), StorageError> {
        self.with_file(path, LFS_O_RDONLY, |_, _| Ok(()))
    }

    fn create(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        self.with_file(
            path,
            LFS_O_WRONLY | LFS_O_CREAT | LFS_O_EXCL,
            |fs, file| {
                if data.is_empty() {
                    return Ok(());
                }
                fs.prepare();
                let n = unsafe {
                    littlefs_rust_core::lfs_file_write(
                        fs.lfs(),
                        file,
                        data.as_ptr() as *const core::ffi::c_void,
                        data.len() as u32,
                    )
                };
                if n < 0 {
                    return Err(map_lfs_error(n));
                }
                Ok(())
            },
        )
    }

    fn read_at(&mut self, path: &str, offset: u32, out: &mut [u8]) -> Result<usize, StorageError> {
        if out.is_empty() {
            return Ok(0);
        }
        self.with_file(path, LFS_O_RDONLY, |fs, file| {
            fs.prepare();
            let seek = unsafe {
                littlefs_rust_core::lfs_file_seek(fs.lfs(), file, offset as i32, LFS_SEEK_SET)
            };
            if seek < 0 {
                return Err(map_lfs_error(seek));
            }
            let n = unsafe {
                littlefs_rust_core::lfs_file_read(
                    fs.lfs(),
                    file,
                    out.as_mut_ptr() as *mut core::ffi::c_void,
                    out.len() as u32,
                )
            };
            if n < 0 {
                Err(map_lfs_error(n))
            } else {
                Ok(n as usize)
            }
        })
    }

    fn write_at(&mut self, path: &str, offset: u32, data: &[u8]) -> Result<usize, StorageError> {
        self.with_file(path, LFS_O_WRONLY | LFS_O_CREAT, |fs, file| {
            if offset > 0 {
                fs.prepare();
                let seek = unsafe {
                    littlefs_rust_core::lfs_file_seek(fs.lfs(), file, offset as i32, LFS_SEEK_SET)
                };
                if seek < 0 {
                    return Err(map_lfs_error(seek));
                }
            }
            if data.is_empty() {
                return Ok(0);
            }
            fs.prepare();
            let n = unsafe {
                littlefs_rust_core::lfs_file_write(
                    fs.lfs(),
                    file,
                    data.as_ptr() as *const core::ffi::c_void,
                    data.len() as u32,
                )
            };
            if n < 0 {
                Err(map_lfs_error(n))
            } else {
                Ok(n as usize)
            }
        })
    }

    fn truncate(&mut self, path: &str, size: u32) -> Result<(), StorageError> {
        self.with_file(path, LFS_O_WRONLY, |fs, file| {
            fs.prepare();
            let rc = unsafe {
                littlefs_rust_core::lfs_file_truncate(fs.lfs(), file, size)
            };
            if rc < 0 { Err(map_lfs_error(rc)) } else { Ok(()) }
        })
    }

    fn size(&mut self, path: &str) -> Result<u32, StorageError> {
        let (type_, size) = self.stat_raw(path)?;
        if type_ == littlefs_rust_core::lfs_type::lfs_type::LFS_TYPE_DIR as u8 {
            Err(StorageError::IsDirectory)
        } else {
            Ok(size)
        }
    }

    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        self.ensure_mounted()?;
        self.prepare();
        let (cpath, _) = path_c(path)?;
        let rc = unsafe { littlefs_rust_core::lfs_remove(self.lfs(), cpath.as_ptr()) };
        if rc < 0 { Err(map_lfs_error(rc)) } else { Ok(()) }
    }

    fn mkdir(&mut self, path: &str) -> Result<(), StorageError> {
        self.ensure_mounted()?;
        self.prepare();
        let (cpath, _) = path_c(path)?;
        let rc = unsafe { littlefs_rust_core::lfs_mkdir(self.lfs(), cpath.as_ptr()) };
        if rc < 0 { Err(map_lfs_error(rc)) } else { Ok(()) }
    }

    fn rmdir(&mut self, path: &str) -> Result<(), StorageError> {
        // littlefs 用同一个 `remove` 删除目录；非空目录返回 LFS_ERR_NOTEMPTY。
        let (type_, _) = self.stat_raw(path)?;
        if type_ != littlefs_rust_core::lfs_type::lfs_type::LFS_TYPE_DIR as u8 {
            return Err(StorageError::NotDirectory);
        }
        self.remove(path)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), StorageError> {
        self.ensure_mounted()?;
        self.prepare();
        let (old, _) = path_c(from)?;
        let (new, _) = path_c(to)?;
        let rc = unsafe { littlefs_rust_core::lfs_rename(self.lfs(), old.as_ptr(), new.as_ptr()) };
        if rc < 0 { Err(map_lfs_error(rc)) } else { Ok(()) }
    }

    fn stat(&mut self, path: &str) -> Result<Metadata, StorageError> {
        let (type_, size) = self.stat_raw(path)?;
        let kind = if type_ == littlefs_rust_core::lfs_type::lfs_type::LFS_TYPE_DIR as u8 {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        Ok(Metadata {
            size,
            kind,
            readonly: false,
        })
    }

    fn read_dir(
        &mut self,
        path: &str,
        index: usize,
    ) -> Result<Option<DirEntry>, StorageError> {
        self.ensure_mounted()?;
        self.prepare();
        let (cpath, _) = path_c(path)?;
        let mut dir = MaybeUninit::<littlefs_rust_core::LfsDir>::zeroed();
        let rc = unsafe {
            littlefs_rust_core::lfs_dir_open(self.lfs(), dir.as_mut_ptr(), cpath.as_ptr())
        };
        if rc < 0 {
            return Err(map_lfs_error(rc));
        }
        let mut seen = 0usize;
        let mut result: Option<DirEntry> = None;
        let mut error: Option<StorageError> = None;
        loop {
            let mut info = MaybeUninit::<LfsInfo>::zeroed();
            self.prepare();
            let n = unsafe {
                littlefs_rust_core::lfs_dir_read(self.lfs(), dir.as_mut_ptr(), info.as_mut_ptr())
            };
            if n < 0 {
                error = Some(map_lfs_error(n));
                break;
            }
            if n == 0 {
                break;
            }
            let info = unsafe { info.assume_init() };
            let end = info
                .name
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(info.name.len());
            let name = &info.name[..end];
            if name == b"." || name == b".." {
                // 跳过 . 与 ..（ReadDir 约定）
                continue;
            }
            if seen == index {
                let mut entry_name = heapless::String::<MAX_NAME>::new();
                let text = core::str::from_utf8(name).unwrap_or("");
                if entry_name.push_str(text).is_err() {
                    error = Some(StorageError::NameTooLong);
                } else {
                    let kind = if info.type_
                        == littlefs_rust_core::lfs_type::lfs_type::LFS_TYPE_DIR as u8
                    {
                        EntryKind::Directory
                    } else {
                        EntryKind::File
                    };
                    result = Some(DirEntry {
                        name: entry_name,
                        kind,
                        size: info.size,
                    });
                }
                break;
            }
            seen += 1;
        }
        self.prepare();
        let _ = unsafe {
            littlefs_rust_core::lfs_dir_close(self.lfs(), dir.as_mut_ptr())
        };
        if let Some(e) = error {
            return Err(e);
        }
        Ok(result)
    }

    fn sync(&mut self) -> Result<(), StorageError> {
        self.ensure_mounted()?;
        self.prepare();
        let rc = unsafe { littlefs_rust_core::lfs_fs_mkconsistent(self.lfs()) };
        if rc < 0 { Err(map_lfs_error(rc)) } else { Ok(()) }
    }

    fn unmount(&mut self) -> Result<(), StorageError> {
        if !self.mounted {
            return Ok(());
        }
        self.prepare();
        let rc = unsafe { littlefs_rust_core::lfs_unmount(self.lfs()) };
        self.mounted = false;
        if rc < 0 { Err(map_lfs_error(rc)) } else { Ok(()) }
    }
}

impl<D: NorStorage> Drop for LittleFs<D> {
    fn drop(&mut self) {
        if self.mounted {
            let _ = self.unmount();
        }
    }
}
