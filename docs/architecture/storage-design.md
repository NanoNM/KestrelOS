# 存储子系统与 VFS 架构（Task 4）

> 状态：**代码完成、编译通过**；功能验证级别见 §6（QEMU 内存介质；**无实体卡/芯片验证**，
> 任务书修订版不要求上电验证）。实现位于 `src/storage/`，由 feature 控制：
>
> | feature | 内容 |
> | --- | --- |
> | `storage` | 统一块设备抽象、内存介质（`RamNor`/`RamSectorDevice`）、VFS、`StaticCell`、CRC32 |
> | `storage-nor` | SPI NOR 驱动（`nor.rs`）+ LittleFS 引擎（`littlefs.rs`） |
> | `storage-sdcard` | TF/SD 卡 SPI 驱动 + FAT32 引擎（`sd.rs`，经 `embedded-sdmmc`） |
> | `storage-nand` | NAND 介质抽象 + ECC + 坏块管理 + 磨损均衡 + FTL（`nand.rs`） |
> | `storage-params` | postcard/serde 双槽参数存储（`params.rs`） |
> | `storage-all` | 上面四个全开 |

## 1. 分层

```text
applications / drivers
        │  open/read/write/seek/mkdir/remove/stat/read_dir（VFS 接口）
        ▼
src/storage/vfs.rs ── Vfs（挂载表 MAX_MOUNTS=4、打开文件表 MAX_OPEN_FILES=8）
        │                FsEngine trait（对象安全：name/capacity/open/create/read_at/
        │                write_at/truncate/size/remove/mkdir/rmdir/rename/stat/read_dir/sync/unmount）
        ├── littlefs.rs  LittleFs<D: NorStorage>   ← littlefs-rust-core（LittleFS v2）
        └── sd.rs        FatFs<D: BlockDevice>     ← embedded-sdmmc（FAT32）
        │
        ▼ 介质接口
nor.rs (SpiNor<D: SpiDevice<u8>, DelayNs>)   embedded-storage NorFlash（WRITE_SIZE=16, ERASE_SIZE=4096）
ram.rs (RamNor<N> / RamSectorDevice<N>)      内存介质（自测/集成验证）
nand.rs (NandFtl<M: NandMedia>)              NAND：ECC(SEC-DED) + 坏块 + 磨损均衡 + 双份元数据快照
sd.rs  (SdCardDevice<SPI, DELAY>)            SD SPI 协议（embedded-sdmmc::SdCard）
        │
        ▼
embedded-storage trait · embedded-sdmmc BlockDevice trait · 底层 SPI/UART/延时（hal 驱动）
```

**Kernel 不依赖存储子系统**：`src/kernel/` 与 `src/arch/` 没有引用 `storage::*`；
`./run.sh --check` 的纯度检查仍然成立。存储层只用到了内核公开的 `kernel::time::millis()`
（FAT32 时间戳）。

## 2. 统一错误类型（`storage::StorageError`）

| 变体 | 含义 | 典型来源 |
| --- | --- | --- |
| `Io(u32)` | 底层总线/介质错误，`u32` 为驱动定义的代号 | SPI 错误、NAND 编程失败（0x21）、擦除失败（0x23）、LittleFS `LFS_ERR_IO` |
| `Unsupported` | 设备/文件系统不支持该操作 | FAT32 `rename`、非 0 截断；JEDEC 容量码未知且未给 override |
| `InvalidArgument` | 路径/名字/对齐非法 | 未按 16 字节对齐写 NOR、路径含 `..` |
| `OutOfRange` | 越界 | 扇区号 ≥ 容量、参数序列化超 `PARAM_MAX` |
| `NoSpace` | 介质满 | LittleFS `LFS_ERR_NOSPC`、NAND 无空闲块、FAT32 `DiskFull` |
| `NotFound` / `AlreadyExists` | 不存在 / 已存在 | `lfs_stat`、`open(O_CREAT|O_EXCL)` |
| `NotEmpty` / `IsDirectory` / `NotDirectory` | 类型不匹配 | `rmdir` 非空目录、对目录 `size()` |
| `Corrupt` | 元数据/校验失败 | ECC 不可纠正、LittleFS `LFS_ERR_CORRUPT`、快照 CRC 不符 |
| `ReadOnly` | 只读介质 | FAT32 只读属性 |
| `Busy` / `NoDevice` / `TableFull` / `NameTooLong` / `Dirty` | 资源/状态类 | 并发冲突、未挂载、VFS 表满、名字超 `MAX_NAME` |

`StorageError` 实现 `core::error::Error`、`Display` 与 `embedded_storage::nor_flash::NorFlashError`
（映射：`OutOfRange→OutOfBounds`、`InvalidArgument→NotAligned`、其它 `→Other`），
因此可直接作为 `embedded-storage` 实现与 `embedded-sdmmc::BlockDevice` 的错误类型。

## 3. 介质接口（两套语义，不强行统一）

1. **NOR/原始闪存**：`embedded-storage` 的 `ReadNorFlash`/`NorFlash`（读任意对齐；编程只能 1→0；
   擦除按块）。`RamNor` 严格模拟：尝试 0→1 直接返回 `Io(2)`，不偷偷读-改-写。
   `SpiNor`：`READ_SIZE=1`，`WRITE_SIZE=16`（页内任意偏移，内部按 256 字节页边界切分），
   `ERASE_SIZE=4096`；命令集 RDID/WREN/RDSR1/WIP 轮询/READ/PAGE PROGRAM/SECTOR ERASE(4K)/BLOCK ERASE(64K)/CHIP ERASE。
   容量由 JEDEC 容量码（0x10..=0x1C → `1 << code`）推导；未知容量码必须由调用方显式给
   `capacity_override`，**不猜**。
2. **扇区设备**：`storage::block::SectorDevice`（512 字节可覆盖写）→ 经
   `SdmmcBlockAdapter` 适配成 `embedded_sdmmc::BlockDevice`（`&self` API，内部带忙标志，
   重入时返回 `StorageError::Busy`）。

`BlockGeometry { capacity, read_size, program_size, erase_size }` 提供给上层做容量/对齐检查
（`is_valid()`、`check(offset,len,align)`、`erase_block_count()`）。

## 4. VFS 设计

### 4.1 接口

- 挂载：`vfs.mount("nor", &mut LITTLEFS_ENGINE)`、`vfs.unmount("nor")`、`vfs.mount_names(&mut [..])`
- 文件：`open(full, OpenFlags)` → `FileHandle`；`read`/`write`/`seek(SeekFrom)`/`close`/`file_size`
- 目录：`mkdir`/`rmdir`/`read_dir(full, index)`（索引式，避免迭代器生命周期）
- 条目：`stat(full) -> Metadata { size, kind, readonly }`、`remove`、`rename`（同卷内）
- 便利：`read_file`/`write_file`、`sync(mount_name)`
- 路径：`mount:/path`（`mount` 为挂载点名，内部路径必须以 `/` 开头）；
  `vfs::normalize` 拒绝空段、`.`、`..`（不做符号链接、不允许逃出卷）
- 句柄：`FileHandle { index, generation }`，代次防误用（关闭后重用表项不会误命中旧句柄）

### 4.2 打开标志

`OpenFlags { read, write, create, truncate, append }`，预置常量 `READ`、`READ_WRITE`、
`CREATE`（写+创建+截断）、`APPEND`（写+创建+追加）。

### 4.3 为什么句柄不缓存文件对象

`littlefs-rust-core` 的 C 风格 API 每次 `lfs_file_open/close` 自带缓冲；`embedded_sdmmc` 的
`RawFile` 需要长期持有（并有 `MAX_FILES=4` 上限）且 `VolumeManager` 是 `&self` 内部可变。
若 VFS 句柄缓存 `RawFile`，句柄表（8）> `MAX_FILES`（4）时会失败。
**取舍**：VFS 句柄只保存 `(挂载点, 路径, 偏移, 标志)`，每次 I/O 由引擎按路径重新打开：
- 优点：引擎接口与 VFS 表都不带生命周期/泛型；句柄表可静态分配（8 项）；
- 代价：每次操作多做一次目录查找；FAT32 每次操作 open/close（`embedded_sdmmc` 自己做扇区缓存
  在 `VolumeManager` 内，仍受 `MAX_FILES` 限制的是"同时打开"，不是"打开次数"）。

### 4.4 并发

- `vfs::spin::StorageLock`（`AtomicBool` + 记录持有者）保护挂载表与文件表；
  **拿不到锁立即返回 `VfsError::Busy`**（不自旋等待，不阻塞调度器）。
- 真正的介质 I/O 在锁内完成（文件系统引擎不可重入）；跨任务访问靠"重试 + Busy"表达。
- 不提供跨挂载点的原子操作，也不提供多任务并发的"事务"语义。
- 若要把 `Vfs` 放进静态并由多个任务调用：调用方需按 `StaticCell` 约定保证独占引用
  （见 `storage::StaticCell` 文档）。

### 4.5 与 Kernel 的边界

VFS 只需要内核的**同步能力**（自旋锁即可，不用 Mutex）与 `time::millis()`。
没有把文件系统塞进 kernel：`src/kernel/**` 不出现 `storage` / `vfs`。

## 5. 各存储引擎

### 5.1 LittleFS（NOR）

- 引擎：`storage::littlefs::LittleFs<D: NorStorage>`；`NorStorage` 对
  `ReadNorFlash + NorFlash` 有 blanket impl，`RamNor<N>` 与 `SpiNor<D,DL>` 直接可用。
- 资源（无堆）：`read_buf`/`prog_buf` 各 256 字节、`lookahead_buf` 32 字节、每次文件操作栈上
  `LfsFile`；几何固定 `block_size=4096, read_size=16, prog_size=16, block_cycles=500`。
- `format(dev, block_count)` / `mount(dev, block_count)`；容量 ≥ 8 块（32 KiB）。
- 指针刷新：每次进入核心库前重置 `cfg.context/read_buffer/prog_buffer/lookahead_buffer`、
  `Lfs.cfg` 与核心库在挂载时复制进 `Lfs` 的三个缓冲指针（`rcache.buffer`/`pcache.buffer`/
  `lookahead.buffer`）——结构被 move 后这些裸指针会失效（KI-039 的第三处缺陷）。
- 文件缓存：`lfs_file_open` 会 `lfs_malloc`，本仓库无堆 → 用 `lfs_file_opencfg` + 静态
  `LfsFileConfig`/缓存（`FileIo`，全卷共享，同一时刻只允许一个打开的文件 = VFS 锁语义）。
- 文件句柄**不能移动**：核心库把 `LfsFile*` 挂进 `lfs->mlist`，所以打开/操作/关闭必须在同一个
  栈帧完成（`with_file()` 闭包接口）；返回 `OpenedFile` 会 BusFault（KI-039 第四处）。
- `block_cycles` 默认 `-1`（关闭磨损均衡）：`> 0` 会在 debug 构建触发移植版 `lfs_alignup`
  的 u32 溢出（KI-039）；release 可用 `LittleFs::with_block_cycles` 打开。
- 掉电：LittleFS 自带写时复制与一致性恢复（内核库不是 C 原版，见 `docs/dependency-selection.md` 的成熟度说明）。
- 未实现：`lfs_getattr/setattr`（自定义属性）、`lfs_fs_grow`（扩容）、目录遍历批量化。

### 5.2 TF 卡 / FAT32

- 卡协议与 FAT32 由 `embedded-sdmmc 0.10` 完成；本仓库提供：
  - `SdCardDevice<SPI, DELAY>`（包装 `SdCard`，提供 `num_bytes()`）；
  - `KestrelTime`（`TimeSource`，用 `kernel::time::millis()`；**无 RTC**，时间戳为相对时间）；
  - `FatFs<D: BlockDevice>` 实现 `FsEngine`：路径解析（逐级 `open_dir`）、LFN 目录遍历
    （`iterate_dir_lfn` + 静态 256 字节 LFN 缓冲）、`open_file_in_dir`（短名）/`open_long_name_file_in_dir`（长名）；
  - `map_sdmmc_error` / `map_sd_card_error` 全枚举映射。
- 能力边界（如实）：`rename` 与"截断到非 0 长度"两项 `embedded_sdmmc` 0.10 未提供 →
  返回 `StorageError::Unsupported`；`capacity()` 的"可用空间"返回 0（**未知，不是已满**）；
  每次 `capacity()` 的扇区数来自块设备而非 BPB。
- 掉电：FAT32 无日志，掉电可能丢簇（固有属性，不伪装掉电安全）。
- 卡拔出：下一次块 I/O 返回 `DeviceError` → `StorageError::NoDevice`；需重新 `FatFs::open`。
  无卡检测引脚（CD）支持。

### 5.3 NAND（FTL）

- `NandMedia` 接口：`read_page`/`program_page`/`erase_block`/`is_factory_bad`/`block_count`；
  几何固定 `PAGE_DATA=512`、`PAGE_OOB=64`、`PAGES_PER_BLOCK=32`（块 16 KiB）。
- `RamNand<BLOCKS>` 模拟：出厂坏块、位翻转注入、编程/擦除失败注入、编程/擦除计数。
- **ECC**：`Ecc` trait + `HammingSecded`（每 32 字节数据 2 字节校验：9 位校验 + 1 位总奇偶，
  SEC-DED，纠 1 位/检 2 位；`decode` 返回 `Clean/Corrected(u8)/Uncorrectable`）。
  BCH 未实现（`NOT IMPLEMENTED`）——强度低于量产 NAND 常用 BCH-8/12，如实标注。
- **坏块管理**：`is_factory_bad` 判定出厂坏块 + 编程/擦除失败后标记运行时坏块 → 记入
  元数据快照的坏块位图；`bad_block_count()` 可读。
- **磨损均衡**：分配空闲块时选擦除计数最低者（动态）；`rebalance_step()` 把擦除计数最高的
  逻辑块搬到最空闲块（静态，需调用方触发）。`erase_spread()` 给出 (min,max)。
- **掉电一致性**：元数据两份（物理块 0/1）轮换写；快照 = 头部(magic/version/generation/
  payload_len/CRC32) + payload（逻辑→物理映射、各块擦除计数、坏块位图），跨页写入；
  挂载取 CRC 合法且 generation 最大的一份。换块流程：复制到新块 → 校验 → 更新映射 →
  提交元数据 → 再擦旧块。
- **上层接口**：`SectorDevice`（`sector_count = logical_blocks * 32`，扇区 512 字节）→
  可直接作为 FAT32 的扇区设备（`NandFtl<RamNand<N>>` → `SdmmcBlockAdapter` → `FatFs`）。
- 限制（如实）：块级 COW，写放大 32×；无页级日志结构/垃圾回收；不是"LittleFS on NAND"（也不该是）；
  真正的 NAND 文件系统应换用 F2FS/UBIFS 类设计。

### 5.4 参数存储

- `ParamStore<D: ReadNorFlash + NorFlash>`：双槽（每槽 4 KiB 擦除块），
  头部 32 字节（魔数 16 + 版本 4 + 长度 4 + CRC32 4 + 保留 4），所有写入 16 字节对齐；
  写入顺序 body → 描述符 → 魔数（提交点）；`load()` 反序列化（`postcard::from_bytes`）。
- 负载上限 `PARAM_MAX=512`；超出返回 `OutOfRange`。

## 6. 验证矩阵（如实，2026-12-26 更新）

| 项 | 编译 | 行为验证（QEMU ARM，内存介质） | 实机 |
| --- | --- | --- | --- |
| 内存 NOR 语义（`RamNor`：1→0 编程、0→1 拒绝、擦除回 0xFF、越界） | ✅ | ✅ `storage.ram_nor_semantics` | — |
| NAND ECC（SEC-DED 单比特纠正 / 双比特检出） | ✅ | ✅ `storage.nand_ecc` | — |
| NAND FTL（扇区读写、位翻转纠错、坏块跳过、掉电快照重挂、擦除计数） | ✅ | ✅ `storage.nand_ftl` | NOT VERIFIED |
| 参数存储（postcard 序列化、双槽切换、重挂取最新） | ✅ | ✅ `storage.params` | NOT VERIFIED |
| LittleFS 引擎（format/create/read/write/mkdir/read_dir/rename/remove/重挂） | ✅ | ✅ `storage.littlefs_roundtrip`（KI-039 四缺陷修复后） | NOT VERIFIED |
| VFS（挂载/打开/读写/seek/stat/read_dir/卸载/句柄代次/自旋锁） | ✅ | ✅ `storage.vfs_roundtrip` | NOT VERIFIED |
| SPI NOR 驱动（`nor.rs`） | ✅ | ✅ `storage.spi_nor`（模拟 JEDEC 芯片：RDID/擦除/对齐写/跨页编程切分/未对齐拒绝/越界拒绝） | NOT VERIFIED（无实体芯片） |
| FAT32 引擎（`sd.rs`，`embedded-sdmmc`） | ✅ | ✅ `storage.fat32_roundtrip`（稀疏 32 MiB 卷：create/read/size/read_dir/remove/stat） | NOT VERIFIED（无实体 TF 卡） |
| TF 卡 SPI 卡协议（`SdCardDevice`） | ✅ | NOT VERIFIED（无卡、无 SPI/SD 模型） | NOT VERIFIED |

证据（QEMU ARM，debug，`selftest,storage-all`，退出码 0、`自测结论：全部通过`）：
8 项存储断言 = `storage.probe_done`、`ram_nor_semantics`、`littlefs_roundtrip`、`vfs_roundtrip`、
`nand_ecc`、`nand_ftl`、`params`、`fat32_roundtrip`、`spi_nor`；

- 编译：`docs/evidence/compile-logs/`（组合 10/11/15 等 `rc=0`）；
- QEMU 自测：`docs/evidence/qemu-arm-selftest-storage-20261226.log`（`退出码 0`，`自测结论：全部通过`，
  存储断言 `storage.probe_done`、`storage.ram_nor_semantics`、`storage.nand_ecc`、
  `storage.nand_ftl`、`storage.params` 均通过）；
- KI-039（LittleFS 适配四缺陷）已修复并登记为 🟩 FIXED：`block_cycles` 溢出、`lfs_file_open`
  无堆 NOMEM、`Lfs` 内缓冲指针悬垂、`LfsFile` 被 move 使 `mlist` 指向旧栈槽。取证见
  `docs/evidence/qemu-arm-selftest-storage-lfs-20261226.log`。

**§6.1 FAT32 内存卷的解法（已落地）**：`embedded-sdmmc 0.10` 按簇数判 FAT 类型——
`cluster_count < 4085` 报 `FormatError("FAT12 is unsupported")`、`< 65525` 判成 FAT16；
所以 FAT32 卷至少 65525 簇（512 字节簇 ≈ 32 MiB）。静态铺 32 MiB 不现实，改用
[`super::ram::SparseSectorDevice`]（`ram.rs`）：卷"看起来"有 67088 扇区，只保存被写过的扇区
（128 槽 = 64 KiB）。测试侧 `build_fat32_volume()` 铺 MBR/BPB/FSInfo/备份引导/FAT 头/根目录簇。

**§6.2 仍待补**：实体器件层面的验证（真实 SPI NOR 时序/写保护/4 字节地址模式、真实 TF 卡、
真实 NAND）——这些需要硬件；模拟芯片（`NorChip`）只证明**命令编码与页边界/对齐规则**正确，
不等于芯片时序正确。

## 7. 使用示例（应用层）

```rust
// 1) 静态存放引擎（一次性初始化）
static NOR: kestrel::storage::StaticCell<kestrel::storage::ram::RamNor<{ 64 * 1024 }>> =
    kestrel::storage::StaticCell::new();
static LFS: kestrel::storage::StaticCell<
    kestrel::storage::littlefs::LittleFs<kestrel::storage::ram::RamNor<{ 64 * 1024 }>>,
> = kestrel::storage::StaticCell::new();

// 2) 格式化 + 挂载到 VFS（实际应用中 NOR 换成 SpiNor<CsSpiDevice<..>, DwtDelay>）
let dev = NOR.init(kestrel::storage::ram::RamNor::new()).unwrap();
let engine = LFS
    .init(kestrel::storage::littlefs::LittleFs::format(dev, 16).unwrap())
    .unwrap();
let mut vfs = kestrel::storage::Vfs::new();
vfs.mount("nor", engine).unwrap();

// 3) 文件操作（VFS 路径前缀是挂载点名）
vfs.mkdir("nor:/cfg").unwrap();
vfs.write_file("nor:/cfg/hello.txt", b"kestrel").unwrap();
let mut buf = [0u8; 32];
let n = vfs.read_file("nor:/cfg/hello.txt", &mut buf).unwrap();
```

（注意 `LittleFs::format` 接受 `dev` 的所有权；本段是调用形状示意，非可运行测试。）
