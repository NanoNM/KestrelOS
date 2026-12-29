# VFS 使用文档（KestrelOS 1.0）

> 位置：`src/storage/vfs.rs`（feature `storage`）。架构与介质层见
> `docs/architecture/storage-design.md` §4/§5。本文只讲**怎么用**与**限制**。
> 状态：**IMPLEMENTED · COMPILE PASS · QEMU 行为自测通过**（`docs/evidence/qemu-arm-selftest-storage-20261226.log`）；
> 真实 TF 卡/NOR/NAND 上 **NOT VERIFIED**。

## 1. 概念

- **挂载点**：`Vfs` 有 4 个槽（`MAX_MOUNTS = 4`）；每个槽是「名字 + 一个独占的 `FsEngine` 引擎」。
- **路径形式**：`<挂载点>:<卷内绝对路径>`，例如 `nor:/logs/2026.txt`、`sd:/data.bin`。
  - 挂载点名字 1..=32 字节（`MAX_NAME`），不含 `/`。
  - 卷内路径必须以 `/` 开头；**拒绝 `//`、`.`、`..`**（不解析上一层，避免卷外访问）。
  - 整条路径 ≤ 96 字节（`MAX_PATH`），每段名 ≤ 32 字节。
- **文件句柄**：`FileHandle { index, generation }`，`MAX_OPEN_FILES = 8`。句柄带**代号**（generation）：
  槽位复用后旧句柄失效（`is_valid()` 为假、操作返回 `BadHandle`）。
- **引擎**：实现 `FsEngine` trait（`name/capacity/open/create/read_at/write_at/truncate/size/remove/
  mkdir/rmdir/rename/stat/read_dir/sync/unmount`）。`LittleFs<D>` 与 `FatFs<D>` 都实现了它。

## 2. 最小示例（与 `src/selftest_storage.rs::vfs_ok` 同构，**可编译**）

```rust
use kestrel::storage::ram::RamNor;
use kestrel::storage::littlefs::LittleFs;
use kestrel::storage::vfs::{OpenFlags, SeekFrom, Vfs};
use kestrel::storage::StaticCell;

// VFS 与引擎都必须有 'static 寿命（VFS 只存 &'static mut dyn FsEngine）。
static RAM: StaticCell<RamNor<{ 8 * 4096 }>> = StaticCell::new();
static VFS_ENGINE: StaticCell<LittleFs<&'static mut RamNor<{ 8 * 4096 }>>> = StaticCell::new();
static VFS: StaticCell<Vfs> = StaticCell::new();

let ram: &'static mut RamNor<{ 8 * 4096 }> = RAM.init(RamNor::new()).unwrap();
// 首次使用：format（8 块 × 4096）得到已格式化卷；已格式化时用 LittleFs::mount(ram, 8)
let engine = LittleFs::format(ram, 8).unwrap();
let engine = VFS_ENGINE.init(engine).unwrap();      // -> &'static mut LittleFs<..>
let vfs = VFS.init(Vfs::new()).unwrap();            // Vfs::new() 是 const fn
vfs.mount("nor", engine).unwrap();                  // 名字不带 ':'，路径写成 "nor:/..."

// 整文件便捷接口
vfs.write_file("nor:/hello.txt", b"hello world").unwrap();
let mut buf = [0u8; 32];
let n = vfs.read_file("nor:/hello.txt", &mut buf).unwrap();   // n == 11

// 句柄式接口
let h = vfs.open("nor:/hello.txt", OpenFlags::READ).unwrap();
let end = vfs.seek(h, SeekFrom::End(0)).unwrap();   // end == 11
let eof = vfs.read(h, &mut buf).unwrap();           // eof == 0（已到末尾）
let size = vfs.file_size(h).unwrap();               // size == 11
vfs.close(h).unwrap();                              // 关闭后 is_valid(h) == false

// 目录
vfs.mkdir("nor:/cfg").unwrap();
vfs.write_file("nor:/cfg/x.txt", b"xyz").unwrap();
let entry = vfs.read_dir("nor:/cfg", 0).unwrap();   // Some(DirEntry{ name:"x.txt", size:3, .. })
let st = vfs.stat("nor:/cfg/x.txt").unwrap();       // Metadata{ size:3, .. }
vfs.unmount("nor").unwrap();
```

> 目录项名是 `heapless::String<MAX_NAME>`（`entry.name.as_str()`）；
> 写只读句柄返回 `VfsError::ReadOnlyHandle`；路径规范化（`normalize`）拒绝 `..`/`.`/空段。
> 出错类型是 `VfsError`（见 §3），引擎内部错误包在 `VfsError::Storage(StorageError)`。
>
> 说明：`RamNor` 在 `static mut` 上取 `&'static mut` 的写法见 `src/selftest_storage.rs`（那里用
> `&mut *(&raw mut VFS_RAM)`，因为 `StaticCell::init(RamNor::new())` 会把 32 KiB 结构按值搬上栈）。
> 真正部署时用 `heap-less` 的静态介质块，别在大数组上按值初始化。

## 3. API 速查

| 方法 | 说明 |
| --- | --- |
| `Vfs::new()` | 空的挂载表（**`const fn`**，可放进 `StaticCell`） |
| `mount(name, engine: &'static mut dyn FsEngine)` | 挂载；重名 → `AlreadyMounted`；满 → `TableFull`；锁被占 → `Busy` |
| `unmount(name)` | 关掉该卷上所有句柄 → 引擎 `unmount()` |
| `mount_count()` / `mount_names(&mut [&str])` | 诊断/枚举挂载点 |
| `open(full, OpenFlags)` | 返回 `FileHandle`；`OpenFlags::{READ, READ_WRITE, CREATE, APPEND}` |
| `read(handle, out)` / `write(handle, data)` | 按当前偏移读写，偏移自动前移 |
| `seek(handle, SeekFrom)` | `SeekFrom::{Start(0), Current(i32), End(i32)}`；返回新偏移 |
| `close(handle)` | 关闭并释放槽位 |
| `file_size(handle)` | 当前文件大小 |
| `read_file(full, out)` / `write_file(full, data)` | 便捷的整文件读写（内部 open/read 或 write/close） |
| `remove(full)` / `mkdir(full)` / `rmdir(full)` | 删除文件 / 建目录 / 删目录 |
| `rename(from, to)` | 引擎不支持时返回 `Unsupported`（`FatFs` 就是这种） |
| `stat(full)` → `Metadata { size, kind, readonly }` | 文件信息（`kind: EntryKind::{File,Directory}`） |
| `read_dir(full, index)` → `Option<DirEntry>` | 按下标枚举（0 起）；`None` = 结束 |
| `sync(mount_name)` | 刷新该挂载点（掉电安全点） |
| `open_file_count()` / `is_valid(handle)` | 诊断 |

错误类型 `VfsError`（`src/storage/vfs.rs`）只有这几项：`Storage(StorageError)`、`BadPath`、
`NameTooLong`、`PathTooLong`、`TableFull`、`BadHandle`、`NotMounted`、`AlreadyMounted`、`Busy`、
`ReadOnlyHandle`。文件系统层面的错误（`NotFound`/`AlreadyExists`/`NoSpace`/`Unsupported`/…）在
`StorageError` 里，经 `VfsError::Storage(..)` 传出。

## 4. 并发、锁与生命周期

- `Vfs` 内部是一把**非阻塞自旋锁**（`spin::StorageLock`）：拿不到就**立即**返回 `VfsError::Busy`，
  不在自旋里烧 CPU。**不做优先级继承**（不是在临界区上长时间等待的锁设计）。
- **多任务用法**：把 `Vfs` 放在一个 `StaticCell` 里、由**单一所有者任务**持有并串行化所有调用
  （推荐）；或包一层你自己的互斥。不要在 ISR 里调用 VFS。
- **句柄寿命**：`FileHandle` 是 `Copy` 的值（含 index + generation）；关闭/卸载/失败都会使旧句柄
  失效（`is_valid()`）。**别跨任务共享句柄**而不做同步。
- **`&'static mut dyn FsEngine`**：VFS 要求引擎活得比挂载久；`unmount` 后引擎所有权归还给引擎
  自身（`mount` 拿走的是静态引用，不会释放内存）。

## 5. 与引擎能力对齐（重要）

| 引擎 | `read_dir` | `rename` | `truncate` | `capacity` | 备注 |
| --- | --- | --- | --- | --- | --- |
| `LittleFs<D>`（`storage-nor`） | ✅（含名字） | ✅ | ✅ | 返回 `(总块×块大小, 已用块×块大小)` | 需要 NOR 语义（1→0、擦除块 4096） |
| `FatFs<D>`（`storage-sdcard`） | ✅（LFN，静态 256 B 缓冲） | ❌ → `Unsupported` | 非 0 截断 → `Unsupported` | 返回 `(sector_count×512, 0)`（可用空间未知） | 需要 512 B 扇区设备 |
| 自定义引擎 | 自定 | 自定 | 自定 | 自定 | 实现 `FsEngine` 即可挂载 |

## 6. 限制（如实）

1. **没有**权限/owner/时间戳字段（`Metadata` 只有 `size/kind/readonly`）；FAT32 的时间戳由
   `embedded-sdmmc` 内部处理，VFS 层不暴露。
2. **没有** `rename` 的跨挂载点移动（会 `BadPath`/`NotMounted`）。
3. **没有**目录项缓存与预读；每次 `read_dir(full, index)` 是"从引擎重新枚举到第 index 项"，
   大目录遍历是 O(n²) 级别（`FatFs`/`LittleFs` 的引擎实现各自有静态缓冲）。
4. **没有**符号链接/硬链接、**没有**文件锁（并发由调用方串行化）。
5. **没有** `fsync` 的批量语义（`sync(mount)` 每次调用一个引擎 `sync`）。
6. 所有路径/名字长度受限（`MAX_PATH=96`、`MAX_NAME=32`、`MAX_MOUNTS=4`、`MAX_OPEN_FILES=8`
   可在 `src/storage/vfs.rs` 顶部改，但改大就多占静态内存）。
7. 真实 TF 卡/NOR/NAND 上的 VFS 行为 **NOT VERIFIED**（只在 QEMU 的 `RamNor`/`RamSectorDevice`/
   `SparseSectorDevice`/`RamNand` 上做过行为断言）。
