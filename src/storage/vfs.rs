//! 统一虚拟文件系统接口（任务书 §五.5）。
//!
//! # 结构
//!
//! ```text
//! Vfs                          ← 挂载表 + 打开文件表（静态容量、无堆）
//!  ├─ Mount { name, engine }   ← 一个挂载点持有一个 FsEngine（独占 &mut）
//!  └─ OpenFile { mount, path, pos, flags }  ← 打开句柄只是一条记录，不缓存数据
//! FsEngine trait               ← 文件系统引擎（LittleFS / FAT32 各实现一份）
//! ```
//!
//! # 为什么句柄不缓存文件对象
//!
//! `littlecore-littlefs-core` 的文件句柄带作用域生命周期（`RwFile<'id>`），无法存进
//! 静态表。因此 VFS 的句柄只保存**路径 + 读写位置 + 打开标志**，每次 I/O 由引擎按路径
//! 重新打开（`open → seek → read/write`）。代价是每次操作都要走一遍目录查找；
//! 收益是引擎与 VFS 之间**没有生命周期纠缠**、句柄表可以静态分配。这一取舍记录在
//! `docs/architecture/storage-design.md` §4.3（含"何时该改成持久挂载"的判据）。
//!
//! # 并发设计
//!
//! - 挂载表与打开文件表的访问全部在 [`spin::StorageLock`] 内完成（[`Vfs::mount`]、
//!   [`Vfs::open`] 等），锁是可重试自旋锁：拿不到返回 [`VfsError::Busy`]，
//!   **不阻塞调度器**、不在 ISR 里等待。
//! - 真正的介质 I/O 在锁内完成（文件系统引擎不是可重入的），因此同一时刻只有一个任务
//!   在做文件 I/O；跨任务并行访问靠"重试 + 返回 Busy"表达，不假装并发安全。
//! - 不提供跨挂载点的原子操作。

use super::StorageError;
use core::cell::Cell;
use core::fmt;
use heapless::String;

/// 路径/名字上限（字节，含结尾 0 由调用方负责不写超）。
pub const MAX_NAME: usize = 32;
/// 完整路径上限（含 `/`）。
pub const MAX_PATH: usize = 96;
/// 同时挂载的卷上限。
pub const MAX_MOUNTS: usize = 4;
/// 同时打开的文件上限。
pub const MAX_OPEN_FILES: usize = 8;

/// 路径或名字超出静态上限。
pub type PathBuf = String<MAX_PATH>;

/// VFS 层错误：把 [`StorageError`] 与路径解析错误、表满等合并。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VfsError {
    /// 存储/引擎错误。
    Storage(StorageError),
    /// 路径为空、缺前导 `/`、含 `..`/`.` 或空段。
    BadPath,
    /// 路径段超过 [`MAX_NAME`]。
    NameTooLong,
    /// 路径总长超过 [`MAX_PATH`]。
    PathTooLong,
    /// 挂载点/打开文件表已满。
    TableFull,
    /// 句柄无效（已关闭或不属于本表）。
    BadHandle,
    /// 该挂载点未挂载。
    NotMounted,
    /// 同名挂载点已存在。
    AlreadyMounted,
    /// 卷/设备正忙。
    Busy,
    /// 操作与打开模式冲突（例如只读句柄写）。
    ReadOnlyHandle,
}

impl From<StorageError> for VfsError {
    fn from(e: StorageError) -> Self {
        VfsError::Storage(e)
    }
}

impl fmt::Display for VfsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VfsError::Storage(e) => write!(f, "{e}"),
            VfsError::BadPath => f.write_str("路径非法"),
            VfsError::NameTooLong => f.write_str("名字过长"),
            VfsError::PathTooLong => f.write_str("路径过长"),
            VfsError::TableFull => f.write_str("表已满"),
            VfsError::BadHandle => f.write_str("句柄无效"),
            VfsError::NotMounted => f.write_str("未挂载"),
            VfsError::AlreadyMounted => f.write_str("已挂载"),
            VfsError::Busy => f.write_str("忙"),
            VfsError::ReadOnlyHandle => f.write_str("句柄只读"),
        }
    }
}

/// 打开模式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OpenFlags {
    /// 允许读。
    pub read: bool,
    /// 允许写。
    pub write: bool,
    /// 打开时创建（不存在则新建）。
    pub create: bool,
    /// 打开时截断为 0 长度（隐含写）。
    pub truncate: bool,
    /// 追加：每次写都移动到末尾。
    pub append: bool,
}

impl OpenFlags {
    /// 只读打开（要求文件已存在）。
    pub const READ: Self = Self {
        read: true,
        write: false,
        create: false,
        truncate: false,
        append: false,
    };
    /// 读写打开（要求文件已存在）。
    pub const READ_WRITE: Self = Self {
        read: true,
        write: true,
        create: false,
        truncate: false,
        append: false,
    };
    /// 写打开并创建/截断（`O_CREAT|O_TRUNC|O_WRONLY`）。
    pub const CREATE: Self = Self {
        read: false,
        write: true,
        create: true,
        truncate: true,
        append: false,
    };
    /// 追加打开并创建（`O_CREAT|O_APPEND`）。
    pub const APPEND: Self = Self {
        read: false,
        write: true,
        create: true,
        truncate: false,
        append: true,
    };
}

/// 相对定位。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SeekFrom {
    /// 从文件开头。
    Start(u32),
    /// 从当前位置（可为负偏移）。
    Current(i32),
    /// 从文件末尾（可为负偏移）。
    End(i32),
}

/// 目录项 / 文件信息。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Metadata {
    /// 字节长度（目录为 0）。
    pub size: u32,
    /// 条目类型。
    pub kind: EntryKind,
    /// 只读标记（FAT32 属性位；LittleFS 无此位时恒为 `false`）。
    pub readonly: bool,
}

/// 条目类型。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EntryKind {
    /// 普通文件。
    File,
    /// 目录。
    Directory,
}

/// 目录遍历项。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DirEntry {
    /// 条目名（不含路径）。
    pub name: String<MAX_NAME>,
    /// 条目类型。
    pub kind: EntryKind,
    /// 字节长度（目录为 0）。
    pub size: u32,
}

/// 打开的文件句柄（只是表索引 + 代次，防止旧句柄误用新表项）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FileHandle {
    index: u8,
    generation: u32,
}

impl FileHandle {
    /// 本句柄是否有意义（仅内部使用；`None` 表示无效）。
    pub(crate) fn new(index: u8, generation: u32) -> Self {
        Self { index, generation }
    }
    /// 表索引（诊断用）。
    pub fn index(self) -> u8 {
        self.index
    }
    /// 代次（诊断用）。
    pub fn generation(self) -> u32 {
        self.generation
    }
}

/// 文件系统引擎接口（对象安全：无泛型、无生命周期参数、无关联类型）。
///
/// 每个方法都接收**卷内绝对路径**（以 `/` 开头，`/` 为根）。
///
/// # 实现契约（每个引擎都必须遵守）
///
/// - 路径必须先经 [`split_path`]/[`normalize`] 校验，`..` 一律拒绝；
/// - `FileHandle` 之外的引擎内部状态必须可重入：同一时刻只有一个调用在飞行（VFS 锁保证）；
/// - 所有错误映射到 [`StorageError`]，不泄漏引擎私有错误类型；
/// - `read` 遇到文件尾返回 `Ok(0)`（不返回错误）；
/// - `write` 返回实际写入字节数，可直接返回 `Unsupported`（只读卷）。
pub trait FsEngine {
    /// 引擎名（诊断/`kprintln` 用）。
    fn name(&self) -> &str;
    /// 卷总容量（字节）与可用空间（字节）。
    fn capacity(&mut self) -> Result<(u64, u64), StorageError>;
    /// 打开已有文件（不创建）。
    fn open(&mut self, path: &str) -> Result<(), StorageError>;
    /// 创建文件（父目录必须存在）。已存在返回 [`StorageError::AlreadyExists`]。
    fn create(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError>;
    /// 顺序读（从 `offset` 起）。
    fn read_at(&mut self, path: &str, offset: u32, out: &mut [u8]) -> Result<usize, StorageError>;
    /// 顺序写（从 `offset` 起；`offset + out.len()` 超出当前长度则扩展）。
    fn write_at(&mut self, path: &str, offset: u32, data: &[u8]) -> Result<usize, StorageError>;
    /// 截断到 `size`。
    fn truncate(&mut self, path: &str, size: u32) -> Result<(), StorageError>;
    /// 文件长度。
    fn size(&mut self, path: &str) -> Result<u32, StorageError>;
    /// 删除文件。
    fn remove(&mut self, path: &str) -> Result<(), StorageError>;
    /// 创建目录。
    fn mkdir(&mut self, path: &str) -> Result<(), StorageError>;
    /// 删除空目录。
    fn rmdir(&mut self, path: &str) -> Result<(), StorageError>;
    /// 重命名/移动。
    fn rename(&mut self, from: &str, to: &str) -> Result<(), StorageError>;
    /// 查询条目。
    fn stat(&mut self, path: &str) -> Result<Metadata, StorageError>;
    /// 枚举目录：`index` 从 0 递增，`None` 表示结束。
    fn read_dir(&mut self, path: &str, index: usize)
    -> Result<Option<DirEntry>, StorageError>;
    /// 把缓存与元数据写回介质（掉电安全点）。
    fn sync(&mut self) -> Result<(), StorageError> {
        Ok(())
    }
    /// 卸载前回调（引擎可在此刷写并检查未决数据）。
    fn unmount(&mut self) -> Result<(), StorageError> {
        self.sync()
    }
}

/// 绝对路径解析：要求以 `/` 开头；返回去掉前导 `/` 的规范化结果。
///
/// 拒绝 `//`、`.`、`..`（不解析上一层：嵌入式卷不做符号链接，
/// 允许 `..` 只会让"卷外访问"变成可能）。根路径规范化为空串。
pub fn normalize(path: &str) -> Result<&str, VfsError> {
    let Some(rest) = path.strip_prefix('/') else {
        return Err(VfsError::BadPath);
    };
    if path.len() > MAX_PATH {
        return Err(VfsError::PathTooLong);
    }
    if rest.is_empty() {
        return Ok(rest);
    }
    for segment in rest.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(VfsError::BadPath);
        }
        if segment.len() > MAX_NAME {
            return Err(VfsError::NameTooLong);
        }
    }
    Ok(rest)
}

/// 取最后一段名字（`/a/b/c` → `c`；根路径 → `""`）。
pub fn base_name(path: &str) -> &str {
    match path.rfind('/') {
        Some(i) => &path[i + 1..],
        None => path,
    }
}

/// 取父路径（`/a/b/c` → `/a/b`；`/a` → `/`）。
pub fn parent_path(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(i) => &path[..i],
        None => "",
    }
}

/// 极简自旋锁（`no_std`、无依赖、不阻塞调度）。
///
/// 用 [`core::cell::Cell`] + `compare_exchange` 原子量实现；**不在 ISR 里用它保护
/// 会被任务长时间持有的段**（ISR 侧只读诊断计数）。锁不参与优先级继承，
/// 拿不到时立即返回 [`VfsError::Busy`] —— 这是刻意的：文件系统调用不该在自旋里烧 CPU。
pub mod spin {
    use core::cell::Cell;
    use core::sync::atomic::{AtomicBool, Ordering};

    /// 自旋锁。
    pub struct StorageLock {
        held: AtomicBool,
        owner_note: Cell<u32>,
    }

    // SAFETY: `held` 提供互斥；`owner_note` 只在持锁时写，读用于诊断。
    unsafe impl Sync for StorageLock {}

    impl StorageLock {
        /// 新建未加锁的锁。
        pub const fn new() -> Self {
            Self {
                held: AtomicBool::new(false),
                owner_note: Cell::new(0),
            }
        }

        /// 尝试加锁（失败立即返回 `false`，不自旋等待）。
        pub fn try_lock(&self) -> bool {
            self.held
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        }

        /// 记录持有者标识（诊断用，可选）。
        pub fn note_owner(&self, id: u32) {
            self.owner_note.set(id);
        }

        /// 持有者标识。
        pub fn owner(&self) -> u32 {
            self.owner_note.get()
        }

        /// 解锁。
        pub fn unlock(&self) {
            self.owner_note.set(0);
            self.held.store(false, Ordering::Release);
        }

        /// 是否被持有。
        pub fn is_locked(&self) -> bool {
            self.held.load(Ordering::Relaxed)
        }
    }

    impl Default for StorageLock {
        fn default() -> Self {
            Self::new()
        }
    }
}

/// 一个挂载点。
pub struct Mount {
    name: String<MAX_NAME>,
    engine: &'static mut dyn FsEngine,
    generation: u32,
}

impl Mount {
    /// 挂载点名字（`Vfs::mount` 时给出，例如 `nor`、`sd`）。
    pub fn name(&self) -> &str {
        &self.name
    }
    /// 底层引擎名。
    pub fn engine_name(&mut self) -> &str {
        self.engine.name()
    }
}

/// 一个打开的文件记录。
struct OpenFile {
    mount: usize,
    mount_generation: u32,
    generation: u32,
    path: PathBuf,
    flags: OpenFlags,
    pos: u32,
    valid: bool,
}

/// 统一文件系统门面。
///
/// 静态容量：[`MAX_MOUNTS`] 个挂载点、[`MAX_OPEN_FILES`] 个打开文件。无堆分配。
pub struct Vfs {
    mounts: [Option<Mount>; MAX_MOUNTS],
    files: [OpenFile; MAX_OPEN_FILES],
    lock: spin::StorageLock,
    next_generation: Cell<u32>,
    mount_count: Cell<u8>,
}

impl Vfs {
    /// 新建空 VFS（无挂载点）。
    pub const fn new() -> Self {
        Self {
            mounts: [const { None }; MAX_MOUNTS],
            files: [const {
                OpenFile {
                    mount: 0,
                    mount_generation: 0,
                    generation: 0,
                    path: String::new(),
                    flags: OpenFlags::READ,
                    pos: 0,
                    valid: false,
                }
            }; MAX_OPEN_FILES],
            lock: spin::StorageLock::new(),
            next_generation: Cell::new(1),
            mount_count: Cell::new(0),
        }
    }

    /// 挂载：`name` 是挂载点名（1..=[`MAX_NAME`] 字节，不含 `/`），`engine` 是独占的引擎。
    pub fn mount(
        &mut self,
        name: &str,
        engine: &'static mut dyn FsEngine,
    ) -> Result<(), VfsError> {
        if name.is_empty() || name.len() > MAX_NAME || name.contains('/') {
            return Err(VfsError::BadPath);
        }
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result = self.mount_locked(name, engine);
        self.lock.unlock();
        result
    }

    fn mount_locked(
        &mut self,
        name: &str,
        engine: &'static mut dyn FsEngine,
    ) -> Result<(), VfsError> {
        for slot in self.mounts.iter() {
            if let Some(m) = slot {
                if m.name.as_str() == name {
                    return Err(VfsError::AlreadyMounted);
                }
            }
        }
        let Some(free) = self.mounts.iter().position(|s| s.is_none()) else {
            return Err(VfsError::TableFull);
        };
        let generation = self.bump_generation();
        let mut mount_name = String::<MAX_NAME>::new();
        mount_name
            .push_str(name)
            .map_err(|_| VfsError::NameTooLong)?;
        self.mounts[free] = Some(Mount {
            name: mount_name,
            engine,
            generation,
        });
        self.mount_count.set(self.mount_count.get() + 1);
        Ok(())
    }

    /// 卸载：关闭所有挂在该卷上的句柄，再回调引擎的 `unmount`。
    pub fn unmount(&mut self, name: &str) -> Result<(), VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let index = self.mounts.iter().position(|slot| match slot {
            Some(m) => m.name.as_str() == name,
            None => false,
        });
        let Some(index) = index else {
            self.lock.unlock();
            return Err(VfsError::NotMounted);
        };
        let Some(mount) = self.mounts[index].take() else {
            self.lock.unlock();
            return Err(VfsError::NotMounted);
        };
        // 关闭挂在该卷上的全部句柄（不跨锁调用引擎 I/O）。
        for file in self.files.iter_mut() {
            if file.valid && file.mount == index && file.mount_generation == mount.generation {
                file.valid = false;
            }
        }
        let result = mount.engine.unmount().map_err(VfsError::from);
        self.mount_count.set(self.mount_count.get() - 1);
        self.lock.unlock();
        result
    }

    /// 已挂载数量。
    pub fn mount_count(&self) -> u8 {
        self.mount_count.get()
    }

    /// 挂载点名列表写入 `out`（最多 `MAX_MOUNTS` 项），返回写入数量。
    pub fn mount_names<'a>(&'a self, out: &mut [&'a str]) -> usize {
        let mut n = 0;
        for slot in self.mounts.iter() {
            if n >= out.len() {
                break;
            }
            if let Some(m) = slot {
                out[n] = m.name.as_str();
                n += 1;
            }
        }
        n
    }

    fn bump_generation(&self) -> u32 {
        let g = self.next_generation.get();
        self.next_generation.set(g.wrapping_add(1).max(1));
        g
    }

    fn mount_index(&self, mount_name: &str) -> Result<(usize, u32), VfsError> {
        for (i, slot) in self.mounts.iter().enumerate() {
            if let Some(m) = slot {
                if m.name.as_str() == mount_name {
                    return Ok((i, m.generation));
                }
            }
        }
        Err(VfsError::NotMounted)
    }

    /// 拆分 `mount:/path` 形式的完整路径。
    fn split(&self, full: &str) -> Result<(usize, u32, PathBuf), VfsError> {
        let Some(colon) = full.find(':') else {
            return Err(VfsError::BadPath);
        };
        let (mount_name, rest) = full.split_at(colon);
        let rest = &rest[1..];
        let (index, generation) = self.mount_index(mount_name)?;
        let normalized = normalize(rest)?;
        let mut path = PathBuf::new();
        path.push('/').map_err(|_| VfsError::PathTooLong)?;
        path.push_str(normalized)
            .map_err(|_| VfsError::PathTooLong)?;
        Ok((index, generation, path))
    }

    /// 打开文件，返回句柄。
    pub fn open(&mut self, full: &str, flags: OpenFlags) -> Result<FileHandle, VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result = self.open_locked(full, flags);
        self.lock.unlock();
        result
    }

    fn open_locked(
        &mut self,
        full: &str,
        flags: OpenFlags,
    ) -> Result<FileHandle, VfsError> {
        let (mount_index, mount_generation, path) = match self.split(full) {
            Ok(v) => v,
            Err(e) => return Err(e),
        };
        let Some(slot) = self.files.iter().position(|f| !f.valid) else {
            return Err(VfsError::TableFull);
        };
        let engine = self.engine_mut(mount_index)?;
        // 先按需创建/截断，再定位长度。
        if flags.create {
            match engine.stat(path.as_str()) {
                Ok(_) => {}
                Err(StorageError::NotFound) => {
                    engine.create(path.as_str(), &[])?;
                }
                Err(e) => return Err(e.into()),
            }
        }
        if flags.truncate {
            engine.truncate(path.as_str(), 0)?;
        }
        if !flags.create && !flags.truncate {
            engine.open(path.as_str())?;
        }
        let pos = if flags.append {
            engine.size(path.as_str())?
        } else {
            0
        };
        let generation = self.bump_generation();
        self.files[slot] = OpenFile {
            mount: mount_index,
            mount_generation,
            generation,
            path,
            flags,
            pos,
            valid: true,
        };
        Ok(FileHandle::new(slot as u8, generation))
    }

    fn engine_mut(&mut self, mount_index: usize) -> Result<&mut dyn FsEngine, VfsError> {
        match self.mounts.get_mut(mount_index).and_then(|s| s.as_mut()) {
            Some(m) => Ok(m.engine),
            None => Err(VfsError::NotMounted),
        }
    }

    fn file_index(&self, handle: FileHandle) -> Result<usize, VfsError> {
        let idx = handle.index as usize;
        let Some(file) = self.files.get(idx) else {
            return Err(VfsError::BadHandle);
        };
        if !file.valid || file.generation != handle.generation {
            return Err(VfsError::BadHandle);
        }
        Ok(idx)
    }

    /// 读：从当前位置读，推进位置，返回读到的字节数（0 = 文件尾）。
    pub fn read(&mut self, handle: FileHandle, out: &mut [u8]) -> Result<usize, VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result = self.read_locked(handle, out);
        self.lock.unlock();
        result
    }

    fn read_locked(&mut self, handle: FileHandle, out: &mut [u8]) -> Result<usize, VfsError> {
        let idx = self.file_index(handle)?;
        let (mount, path, pos, readable) = {
            let f = &self.files[idx];
            (f.mount, f.path.clone(), f.pos, f.flags.read)
        };
        if !readable {
            return Err(VfsError::ReadOnlyHandle);
        }
        let engine = self.engine_mut(mount)?;
        let n = engine.read_at(path.as_str(), pos, out)?;
        self.files[idx].pos = pos.saturating_add(n as u32);
        Ok(n)
    }

    /// 写：从当前位置写，推进位置，返回写入字节数。
    pub fn write(&mut self, handle: FileHandle, data: &[u8]) -> Result<usize, VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result = self.write_locked(handle, data);
        self.lock.unlock();
        result
    }

    fn write_locked(&mut self, handle: FileHandle, data: &[u8]) -> Result<usize, VfsError> {
        let idx = self.file_index(handle)?;
        let (mount, path, pos, append, writable) = {
            let f = &self.files[idx];
            (f.mount, f.path.clone(), f.pos, f.flags.append, f.flags.write)
        };
        if !writable {
            return Err(VfsError::ReadOnlyHandle);
        }
        let engine = self.engine_mut(mount)?;
        let at = if append { engine.size(path.as_str())? } else { pos };
        let n = engine.write_at(path.as_str(), at, data)?;
        self.files[idx].pos = at.saturating_add(n as u32);
        Ok(n)
    }

    /// 定位。
    pub fn seek(&mut self, handle: FileHandle, from: SeekFrom) -> Result<u32, VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result = self.seek_locked(handle, from);
        self.lock.unlock();
        result
    }

    fn seek_locked(&mut self, handle: FileHandle, from: SeekFrom) -> Result<u32, VfsError> {
        let idx = self.file_index(handle)?;
        let (mount, path, pos) = {
            let f = &self.files[idx];
            (f.mount, f.path.clone(), f.pos)
        };
        let size = {
            let engine = self.engine_mut(mount)?;
            engine.size(path.as_str())?
        };
        let new_pos = match from {
            SeekFrom::Start(v) => add_signed(i64::from(v), 0),
            SeekFrom::Current(delta) => add_signed(i64::from(pos), i64::from(delta)),
            SeekFrom::End(delta) => add_signed(i64::from(size), i64::from(delta)),
        };
        let Ok(new_pos) = new_pos else {
            return Err(VfsError::Storage(StorageError::OutOfRange));
        };
        // 允许定位到文件尾之后（后续写会扩展），但不允许超过 u32。
        self.files[idx].pos = new_pos as u32;
        Ok(new_pos as u32)
    }

    /// 关闭句柄。
    pub fn close(&mut self, handle: FileHandle) -> Result<(), VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result = self.file_index(handle).map(|idx| {
            self.files[idx].valid = false;
        });
        self.lock.unlock();
        result
    }

    /// 文件当前长度（按句柄路径查）。
    pub fn file_size(&mut self, handle: FileHandle) -> Result<u32, VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result = (|| {
            let idx = self.file_index(handle)?;
            let (mount, path) = {
                let f = &self.files[idx];
                (f.mount, f.path.clone())
            };
            let engine = self.engine_mut(mount)?;
            Ok(engine.size(path.as_str())?)
        })();
        self.lock.unlock();
        result
    }

    /// 按完整路径读整个文件到缓冲区（便利接口，不占句柄）。
    pub fn read_file(&mut self, full: &str, out: &mut [u8]) -> Result<usize, VfsError> {
        let handle = self.open(full, OpenFlags::READ)?;
        let mut total = 0;
        loop {
            let n = match self.read(handle, &mut out[total..]) {
                Ok(n) => n,
                Err(e) => {
                    let _ = self.close(handle);
                    return Err(e);
                }
            };
            if n == 0 || total + n >= out.len() {
                total += n;
                break;
            }
            total += n;
        }
        let _ = self.close(handle);
        Ok(total)
    }

    /// 创建/覆盖整个文件。
    pub fn write_file(&mut self, full: &str, data: &[u8]) -> Result<(), VfsError> {
        let handle = self.open(full, OpenFlags::CREATE)?;
        let n = match self.write(handle, data) {
            Ok(n) => n,
            Err(e) => {
                let _ = self.close(handle);
                return Err(e);
            }
        };
        let _ = self.close(handle);
        if n != data.len() {
            return Err(VfsError::Storage(StorageError::Io(3)));
        }
        Ok(())
    }

    /// 删除文件。
    pub fn remove(&mut self, full: &str) -> Result<(), VfsError> {
        self.with_engine(full, |engine, path| engine.remove(path))?;
        Ok(())
    }

    /// 创建目录。
    pub fn mkdir(&mut self, full: &str) -> Result<(), VfsError> {
        self.with_engine(full, |engine, path| engine.mkdir(path))?;
        Ok(())
    }

    /// 删除空目录。
    pub fn rmdir(&mut self, full: &str) -> Result<(), VfsError> {
        self.with_engine(full, |engine, path| engine.rmdir(path))?;
        Ok(())
    }

    /// 重命名/移动（可跨挂载点？不支持：返回 [`VfsError::BadPath`]）。
    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result = (|| {
            let (from_mount, _, from_path) = self.split(from)?;
            let (to_mount, _, to_path) = self.split(to)?;
            if from_mount != to_mount {
                return Err(VfsError::BadPath);
            }
            let engine = self.engine_mut(from_mount)?;
            engine.rename(from_path.as_str(), to_path.as_str())?;
            Ok(())
        })();
        self.lock.unlock();
        result
    }

    /// 查询条目信息。
    pub fn stat(&mut self, full: &str) -> Result<Metadata, VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result =
            (|| {
                let (mount, _, path) = self.split(full)?;
                let engine = self.engine_mut(mount)?;
                Ok(engine.stat(path.as_str())?)
            })();
        self.lock.unlock();
        result
    }

    /// 枚举目录：`index` 从 0 递增，`Ok(None)` 表示结束。
    pub fn read_dir(
        &mut self,
        full: &str,
        index: usize,
    ) -> Result<Option<DirEntry>, VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result = (|| {
            let (mount, _, path) = self.split(full)?;
            let engine = self.engine_mut(mount)?;
            match engine.read_dir(path.as_str(), index)? {
                Some(e) => Ok(Some(e)),
                None => Ok(None),
            }
        })();
        self.lock.unlock();
        result
    }

    /// 刷新挂载点（掉电安全点）。
    pub fn sync(&mut self, mount_name: &str) -> Result<(), VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result = (|| {
            let (index, _) = self.mount_index(mount_name)?;
            let engine = self.engine_mut(index)?;
            Ok(engine.sync()?)
        })();
        self.lock.unlock();
        result
    }

    fn with_engine<R>(
        &mut self,
        full: &str,
        f: impl FnOnce(&mut dyn FsEngine, &str) -> Result<R, StorageError>,
    ) -> Result<R, VfsError> {
        if !self.lock.try_lock() {
            return Err(VfsError::Busy);
        }
        let result = (|| {
            let (mount, _, path) = self.split(full)?;
            let engine = self.engine_mut(mount)?;
            Ok(f(engine, path.as_str())?)
        })();
        self.lock.unlock();
        result
    }
}

impl Default for Vfs {
    fn default() -> Self {
        Self::new()
    }
}

/// 有符号偏移加到无符号位置（拒绝负结果）。
fn add_signed(base: i64, delta: i64) -> Result<i64, ()> {
    let value = base.checked_add(delta).ok_or(())?;
    if value < 0 {
        return Err(());
    }
    if value > i64::from(u32::MAX) {
        return Err(());
    }
    Ok(value)
}

// `Mount` 里持有 `&'static mut dyn FsEngine`；`Vfs` 不要求 `Sync`（由调用方用
// `StaticCell` + 单任务所有权保证）。这里显式说明：不同任务共享同一个 `Vfs` 时，
// 必须自己再做一层内核互斥（见 docs/architecture/storage-design.md §4.4）。
impl fmt::Debug for Vfs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vfs")
            .field("mounts", &self.mount_count.get())
            .field("locked", &self.lock.is_locked())
            .finish()
    }
}

/// 未使用但保留：句柄表可用性查询（诊断/自测用）。
impl Vfs {
    /// 当前打开文件数。
    pub fn open_file_count(&self) -> usize {
        self.files.iter().filter(|f| f.valid).count()
    }
    /// 句柄是否仍然有效。
    pub fn is_valid(&self, handle: FileHandle) -> bool {
        self.file_index(handle).is_ok()
    }
}
