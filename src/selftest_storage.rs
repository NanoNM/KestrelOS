//! 存储子系统自测（Task 4）：**纯内存介质**，不需要实体卡/芯片，可在 QEMU 上运行。
//!
//! 这些断言补上 `docs/architecture/storage-design.md` §6 的"仅编译"缺口：
//!
//! - `storage.ram_nor_semantics`：内存 NOR 的 1→0 编程、0→1 拒绝、擦除回 0xFF；
//! - `storage.littlefs_roundtrip`：LittleFS format→create/read/write/mkdir/read_dir/rename/
//!   remove→**卸载后重挂数据仍在**；
//! - `storage.vfs_roundtrip`：VFS 挂载/打开/读写/seek/stat/read_dir/卸载/句柄代次失效；
//! - `storage.nand_ecc`：SEC-DED 单比特纠正、双比特检出；
//! - `storage.nand_ftl`：FTL 扇区写→读→位翻转纠错→坏块跳过→掉电后重挂数据仍在；
//! - `storage.params`：postcard 参数存/取 + 双槽（第二次保存切换槽后读回新值）；
//!
//! 只在 `selftest` + `storage` feature 同时打开时编译（QEMU ARM 组合 04 需 `storage`，
//! 实机 app 组合不含 selftest，因此不会增加硬件构建的 RAM 压力）。
//! 内存介质占静态 RAM：`RAM_NOR` 32 KiB + `VFS_RAM` 32 KiB + `PARAM_RAM` 32 KiB（仅自测固件）。

use super::Tally;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use crate::storage::block::SectorDevice;
use crate::storage::ram::RamNor;
use crate::storage::vfs::{normalize, OpenFlags, SeekFrom, Vfs};
use crate::storage::{StorageError, StaticCell};
use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};

/// LittleFS 测试用 NOR：8 块 × 4 KiB（LittleFS 最小卷）。
///
/// 注意：用 `static mut` 而不是 `StaticCell::init(RamNor::new())` —— 后者要把 32 KiB
/// 数组按值经栈搬一次，16 KiB 的探测任务栈会当场溢出（KI-039 的第一次表现）。
static mut RAM_NOR: RamNor<{ 8 * 4096 }> = RamNor::new();
/// VFS 测试用 NOR。
static mut VFS_RAM: RamNor<{ 8 * 4096 }> = RamNor::new();
/// 参数存储测试用 NOR（两个 4 KiB 槽）。
static mut PARAM_RAM: RamNor<{ 8 * 4096 }> = RamNor::new();
/// VFS 自身占 ~1.2 KiB，放静态里避免压栈。
static VFS: StaticCell<Vfs> = StaticCell::new();
/// VFS 挂载的文件系统引擎（`&'static mut dyn FsEngine` 需要 `'static` 生命周期）。
#[cfg(feature = "storage-nor")]
static VFS_ENGINE: StaticCell<
    crate::storage::littlefs::LittleFs<&'static mut RamNor<{ 8 * 4096 }>>,
> = StaticCell::new();

// ---------------- 独立探测任务（大栈）----------------
//
// 存储自测需要更大的栈（LittleFS 核心 + 引擎结构 + 页缓冲），而编排者任务栈只有 6 KiB
// （且在 `storage` feature 未开时这个数字被 `api.task_stats_snapshot` 断言绑死）。
// 因此存储自测在**自己的任务**里跑：`PROBE_STACK` 16 KiB 静态栈，结果用位图回报。

/// 探测任务栈（仅自测固件；32 KiB——LittleFS 核心的目录提交递归较深，16 KiB 实测会溢出）。
static PROBE_STACK: crate::arch::TaskStack<8192> = crate::arch::TaskStack::new();
/// 结果位图：bit i = 第 i 个存储断言通过。
static RESULT_BITS: AtomicU32 = AtomicU32::new(0);
/// 探测任务是否已跑完。
static PROBE_DONE: AtomicBool = AtomicBool::new(false);
/// 探测任务索引：现有任务占用 0..=17（`MAX_TASKS = 19`），追加在末尾。
const IDX_PROBE: usize = 18;

/// 探测任务入口：顺序执行各存储测试，把结果写进位图后自删除。
extern "C" fn probe_entry() -> ! {
    let mut bits = 0u32;
    // 逐项打点：这条日志能把"哪一项把探测任务打死"直接指出来（栈溢出/故障时尤其有用）。
    crate::kprintln!("  [probe] 1 ram_nor");
    if ram_nor_ok() {
        bits |= 1 << 0;
    }
    #[cfg(feature = "storage-nor")]
    {
        crate::kprintln!("  [probe] 2 littlefs");
        if littlefs_ok() {
            bits |= 1 << 1;
        }
        crate::kprintln!("  [probe] 3 vfs");
        if vfs_ok() {
            bits |= 1 << 2;
        }
    }
    #[cfg(feature = "storage-nand")]
    {
        crate::kprintln!("  [probe] 4 nand_ecc");
        if nand_ecc_ok() {
            bits |= 1 << 3;
        }
        crate::kprintln!("  [probe] 5 nand_ftl");
        if nand_ftl_ok() {
            bits |= 1 << 4;
        }
    }
    #[cfg(feature = "storage-params")]
    {
        crate::kprintln!("  [probe] 6 params");
        if params_ok() {
            bits |= 1 << 5;
        }
    }
    #[cfg(feature = "storage-sdcard")]
    {
        crate::kprintln!("  [probe] 7 fat32");
        if fat32_ok() {
            bits |= 1 << 6;
        }
    }
    #[cfg(feature = "storage-nor")]
    {
        crate::kprintln!("  [probe] 8 spi_nor");
        if spi_nor_ok() {
            bits |= 1 << 7;
        }
    }
    RESULT_BITS.store(bits, Ordering::Release);
    PROBE_DONE.store(true, Ordering::Release);
    crate::tasks::task_delete_self();
    // `task_delete_self` 不返回；这里给个兜底循环以防实现变化。
    loop {
        crate::kernel::sched::delay(1_000_000);
    }
}

/// 全部存储断言的入口（由编排者在自测中途调用）。
pub fn run(tally: &mut Tally) {
    PROBE_DONE.store(false, Ordering::Release);
    RESULT_BITS.store(0, Ordering::Release);
    // 优先级 7（与编排者相同）= 时间片轮转里立刻有机会运行；不抢占内存序也不改内核优先级。
    let spawned = crate::runtime::spawn(
        IDX_PROBE,
        "store_probe",
        7,
        &PROBE_STACK,
        probe_entry,
    );
    if !spawned {
        tally.check("storage.probe_spawn", false);
        return;
    }
    // 等探测任务跑完（最多 300 tick；正常 < 5 tick）。
    for _ in 0..300 {
        if PROBE_DONE.load(Ordering::Acquire) {
            break;
        }
        crate::kernel::sched::delay(1);
    }
    let bits = RESULT_BITS.load(Ordering::Acquire);
    tally.check("storage.probe_done", PROBE_DONE.load(Ordering::Acquire));
    tally.check("storage.ram_nor_semantics", bits & (1 << 0) != 0);
    #[cfg(feature = "storage-nor")]
    {
        tally.check("storage.littlefs_roundtrip", bits & (1 << 1) != 0);
        tally.check("storage.vfs_roundtrip", bits & (1 << 2) != 0);
    }
    #[cfg(feature = "storage-nand")]
    {
        tally.check("storage.nand_ecc", bits & (1 << 3) != 0);
        tally.check("storage.nand_ftl", bits & (1 << 4) != 0);
    }
    #[cfg(feature = "storage-params")]
    tally.check("storage.params", bits & (1 << 5) != 0);
    #[cfg(feature = "storage-sdcard")]
    tally.check("storage.fat32_roundtrip", bits & (1 << 6) != 0);
    #[cfg(feature = "storage-nor")]
    tally.check("storage.spi_nor", bits & (1 << 7) != 0);
}

/// 内存 NOR（8 KiB 静态，避免 8 KiB 数组压栈）。
static mut RAM_NOR_SMALL: RamNor<8192> = RamNor::new();
/// 内存 NAND（10 块 = 180 KiB 静态；按值放栈会直接爆栈）。
#[cfg(feature = "storage-nand")]
static mut RAM_NAND: crate::storage::nand::RamNand<10> = crate::storage::nand::RamNand::new();

/// 内存 NOR 语义。
fn ram_nor_ok() -> bool {
    // SAFETY: 自测固件单线程、一次性调用；这里只取可变引用。
    // SAFETY: 自测固件单线程、一次性调用；静态介质避免把数组放在栈上。
    let mut nor: &mut RamNor<8192> = unsafe { &mut *(&raw mut RAM_NOR_SMALL) };
    let mut buf = [0u8; 4];
    let erased = ReadNorFlash::read(&mut nor, 0, &mut buf).is_ok() && buf == [0xFF; 4];
    let prog = NorFlash::write(&mut nor, 0, &[0x0F, 0xF0]).is_ok();
    let cleared = ReadNorFlash::read(&mut nor, 0, &mut buf).is_ok()
        && buf[0] == 0x0F
        && buf[1] == 0xF0;
    // NOR 编程只能 1→0：写 0xFF 到已清零的位置必须被拒绝，不能偷偷读-改-写。
    let reject = NorFlash::write(&mut nor, 0, &[0xFF]).is_err();
    let erase = NorFlash::erase(&mut nor, 0, 4096).is_ok();
    let restored = ReadNorFlash::read(&mut nor, 0, &mut buf).is_ok() && buf == [0xFF; 4];
    // 越界
    let oob = ReadNorFlash::read(&mut nor, 8192, &mut buf).is_err();
    erased && prog && cleared && reject && erase && restored && oob
}

/// LittleFS：格式化 → 写/读/目录/重命名/删除 → 重挂验证持久化。
#[cfg(feature = "storage-nor")]
fn littlefs_ok() -> bool {
    use crate::storage::littlefs::LittleFs;
    use crate::storage::vfs::FsEngine;
    use embedded_io::{Read as _, Write as _};

    let ok = (|| -> Result<bool, StorageError> {
        // SAFETY: 自测单线程；静态介质从不按值搬运。
        let ram: &'static mut RamNor<{ 8 * 4096 }> = unsafe { &mut *(&raw mut RAM_NOR) };
        let mut fs = LittleFs::format(ram, 8)?;
        // 创建 + 读取
        fs.create("/hello.txt", b"kestrel")?;
        let mut buf = [0u8; 16];
        let n = fs.read_at("/hello.txt", 0, &mut buf)?;
        let read_ok = &buf[..n] == b"kestrel";
        // 目录 + 子文件
        fs.mkdir("/cfg")?;
        fs.create("/cfg/a.bin", b"abc")?;
        let rename_ok = fs.rename("/cfg/a.bin", "/cfg/b.bin").is_ok();
        let entry = fs.read_dir("/cfg", 0)?;
        let dir_ok = entry
            .as_ref()
            .map(|e| e.name.as_str() == "b.bin" && e.size == 3)
            .unwrap_or(false);
        // 追加写（offset 到末尾）+ 大小
        let n2 = fs.write_at("/hello.txt", 7, b"!")?;
        let size_ok = fs.size("/hello.txt")? == 8;
        // 删除 + 不存在
        let removed = fs.remove("/hello.txt").is_ok();
        let gone = matches!(fs.stat("/hello.txt"), Err(StorageError::NotFound));
        // 标准 trait 可用性：`&mut [u8]` / `&[u8]` 在 embedded-io 0.7 里直接实现 Write/Read
        let mut w = [0u8; 4];
        let mut sink: &mut [u8] = &mut w[..];
        sink.write_all(b"ab").map_err(|_| StorageError::Io(1))?;
        let mut rd = [0u8; 2];
        let mut src: &[u8] = &w[..2];
        src.read_exact(&mut rd).map_err(|_| StorageError::Io(1))?;
        let io_ok = rd == *b"ab";
        // 卸载 → 重挂 → 数据仍在
        drop(fs);
        // SAFETY: 引擎已 drop，借用已释放；单线程。
        let ram3: &'static mut RamNor<{ 8 * 4096 }> = unsafe { &mut *(&raw mut RAM_NOR) };
        let mut fs2 = LittleFs::mount(ram3, 8)?;
        let cfg_size = fs2.size("/cfg/b.bin")?;
        let remount_ok = cfg_size == 3 && matches!(fs2.stat("/hello.txt"), Err(StorageError::NotFound));
        drop(fs2);
        let ok = read_ok
            && rename_ok
            && dir_ok
            && n2 == 1
            && size_ok
            && removed
            && gone
            && io_ok
            && remount_ok;
        crate::kprintln!(
            "  [diag] lfs read={} rename={} dir={} append={} size={} removed={} gone={} io={} remount={}",
            read_ok, rename_ok, dir_ok, n2 == 1, size_ok, removed, gone, io_ok, remount_ok
        );
        Ok(ok)
    })();

    if let Err(e) = &ok {
        crate::kprintln!("  [diag] lfs err={:?}", e);
    }
    matches!(ok, Ok(true))
}

/// VFS：挂载 → 打开/读写/定位/stat/read_dir → 关闭后句柄失效 → 卸载。
#[cfg(feature = "storage-nor")]
fn vfs_ok() -> bool {
    use crate::storage::littlefs::LittleFs;

    let ok = (|| -> Result<bool, StorageError> {
        // SAFETY: 自测单线程；静态介质从不按值搬运。
        let ram: &'static mut RamNor<{ 8 * 4096 }> = unsafe { &mut *(&raw mut VFS_RAM) };
        let engine = LittleFs::format(ram, 8)?;
        let engine = VFS_ENGINE.init(engine).ok_or(StorageError::NoDevice)?;
        let vfs = VFS.init(Vfs::new()).ok_or(StorageError::NoDevice)?;
        vfs.mount("nor", engine).map_err(vfs_err)?;
        // 路径规范化：拒绝 ..，接受正常路径
        let path_rules = normalize("/a/b").is_ok()
            && normalize("/a/../b").is_err()
            && normalize("a").is_err()
            && normalize("/").is_ok();
        // 写文件 → 读文件
        vfs.write_file("nor:/hello.txt", b"hello world").map_err(vfs_err)?;
        let mut buf = [0u8; 32];
        let n = vfs.read_file("nor:/hello.txt", &mut buf).map_err(vfs_err)?;
        let read_ok = &buf[..n] == b"hello world";
        // 打开句柄：seek 到末尾 + 读 0（EOF）
        let h = vfs.open("nor:/hello.txt", OpenFlags::READ).map_err(vfs_err)?;
        let pos = vfs.seek(h, SeekFrom::End(0)).map_err(vfs_err)?;
        let eof = vfs.read(h, &mut buf).map_err(vfs_err)?;
        let size = vfs.file_size(h).map_err(vfs_err)?;
        let seek_ok = pos == 11 && eof == 0 && size == 11;
        // 关闭后句柄失效
        vfs.close(h).map_err(vfs_err)?;
        let handle_dead = vfs.is_valid(h) == false;
        // 目录：mkdir + write + read_dir + stat
        vfs.mkdir("nor:/cfg").map_err(vfs_err)?;
        vfs.write_file("nor:/cfg/x.txt", b"xyz").map_err(vfs_err)?;
        let entry = vfs.read_dir("nor:/cfg", 0).map_err(vfs_err)?;
        let dir_ok = entry
            .as_ref()
            .map(|e| e.name.as_str() == "x.txt" && e.size == 3)
            .unwrap_or(false);
        let st = vfs.stat("nor:/cfg/x.txt").map_err(vfs_err)?;
        let stat_ok = st.size == 3;
        // 只读句柄写 → 拒绝
        let h2 = vfs.open("nor:/cfg/x.txt", OpenFlags::READ).map_err(vfs_err)?;
        let ro_reject = matches!(vfs.write(h2, b"!"), Err(crate::storage::VfsError::ReadOnlyHandle));
        let _ = vfs.close(h2);
        // 卸载
        vfs.unmount("nor").map_err(vfs_err)?;
        let unmounted_ok = vfs.mount_count() == 0 && matches!(vfs.stat("nor:/cfg"), Err(crate::storage::VfsError::NotMounted));
        let ok = path_rules
            && read_ok
            && seek_ok
            && handle_dead
            && dir_ok
            && stat_ok
            && ro_reject
            && unmounted_ok;
        crate::kprintln!(
            "  [diag] vfs path={} read={} seek={} dead={} dir={} stat={} ro={} unmount={}",
            path_rules, read_ok, seek_ok, handle_dead, dir_ok, stat_ok, ro_reject, unmounted_ok
        );
        Ok(ok)
    })();

    matches!(ok, Ok(true))
}

#[cfg(feature = "storage-nor")]
fn vfs_err(e: crate::storage::vfs::VfsError) -> StorageError {
    match e {
        crate::storage::vfs::VfsError::Storage(s) => s,
        _ => StorageError::Io(0xE1),
    }
}

/// NAND ECC：单比特纠正 / 双比特检出。
#[cfg(feature = "storage-nand")]
fn nand_ecc_ok() -> bool {
    use crate::storage::nand::{Ecc, EccResult, HammingSecded, ECC_BYTES, PAGE_DATA};

    let mut page = [0u8; PAGE_DATA];
    for (i, b) in page.iter_mut().enumerate() {
        *b = ((i * 7 + 3) & 0xFF) as u8;
    }
    let mut ecc = [0u8; ECC_BYTES];
    HammingSecded::encode(&page, &mut ecc);
    let clean = HammingSecded::decode(&mut page.clone(), &ecc) == EccResult::Clean;
    // 每 32 字节块内翻 1 位 → 纠正回原值
    let mut one = page;
    one[10] ^= 0x01;
    let r1 = HammingSecded::decode(&mut one, &ecc);
    let corrected_ok = r1 == EccResult::Corrected(1) && one == page;
    // 同一块内翻 2 位 → 检出不可纠正
    let mut two = page;
    two[10] ^= 0x01;
    two[20] ^= 0x02;
    let r2 = HammingSecded::decode(&mut two, &ecc);
    let detect_ok = r2 == EccResult::Uncorrectable;
    clean && corrected_ok && detect_ok
}

/// NAND FTL：写读、位翻转纠错、出厂坏块跳过、掉电后重挂。
///
/// 注意：本函数只保留 2 个 512 字节缓冲（自测任务栈 6 KiB，别把大数组压在栈上）。
#[cfg(feature = "storage-nand")]
fn nand_ftl_ok() -> bool {
    use crate::storage::nand::{NandFtl, NandMedia, RamNand};

    fn pattern(buf: &mut [u8; 512]) {
        for (i, b) in buf.iter_mut().enumerate() {
            *b = ((i * 11 + 5) & 0xFF) as u8;
        }
    }

    // 10 个物理块：2 个元数据块 + 8 个数据块（介质在静态里，见 RAM_NAND）。
    // SAFETY: 自测固件单线程、一次性调用。
    let media: &'static mut RamNand<10> = unsafe { &mut *(&raw mut RAM_NAND) };
    let mut ftl = match NandFtl::mount(media) {
        Ok(f) => f,
        Err(_) => return false,
    };
    // 逻辑块数 = 好块数 - 预留（至少 2 块做 COW 替换，见 nand.rs `mount`）。
    let logical = ftl.logical_blocks();
    let sector_count_ok = logical >= 2 && ftl.sector_count() == logical * 32;
    let mut w = [0u8; 512];
    pattern(&mut w);
    let write_ok = ftl.write_sector(0, &w).is_ok();
    let mut r = [0u8; 512];
    let read_ok = ftl.read_sector(0, &mut r).is_ok() && r == w;
    // 位翻转注入 → ECC 纠正后数据仍正确
    let flip_ok = match ftl.physical_of(0) {
        Some(block) => {
            // 翻转"已写入数据的第 0 页"的一位 → 读回应被 ECC 纠正。
            ftl.media_mut().flip_bit(block, 0, 40, 2);
            let mut r2 = [0u8; 512];
            ftl.read_sector(0, &mut r2).is_ok() && r2 == w
        }
        None => false,
    };
    let corrected = ftl.ecc_corrected() > 0;
    // 坏块：把一个空闲物理块标出厂坏块后重挂，坏块数增加
    let mut media3 = ftl.into_media();
    media3.mark_factory_bad(9);
    let mut ftl2 = match NandFtl::mount(&mut *media3) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let bad_ok = ftl2.bad_block_count() == 1;
    // 掉电后重挂：映射与数据仍在
    let mut r3 = [0u8; 512];
    let remount_ok = ftl2.read_sector(0, &mut r3).is_ok() && r3 == w;
    // 磨损均衡：擦除计数被记录（至少有一个物理块计数 > 0）
    let wear_ok = ftl2.erase_count(0) > 0 || (2..10).any(|b| ftl2.erase_count(b) > 0);
    let ok = sector_count_ok
        && write_ok
        && read_ok
        && flip_ok
        && corrected
        && bad_ok
        && remount_ok
        && wear_ok;
    if !ok {
        crate::kprintln!(
            "  [diag] nand_ftl sectors={} write={} read={} flip={} ecc={} bad={} remount={} wear={}",
            sector_count_ok, write_ok, read_ok, flip_ok, corrected, bad_ok, remount_ok, wear_ok
        );
    }
    ok
}

/// 参数存储：postcard/serde 序列化 + 双槽切换。
#[cfg(feature = "storage-params")]
fn params_ok() -> bool {
    use crate::storage::params::ParamStore;
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct PidParams {
        kp: i16,
        ki: i16,
        kd: i16,
        rate_hz: u16,
    }

    let first = PidParams {
        kp: 120,
        ki: 8,
        kd: 45,
        rate_hz: 500,
    };
    let second = PidParams {
        kp: 200,
        ki: 10,
        kd: 60,
        rate_hz: 400,
    };
    let ok = (|| -> Result<bool, StorageError> {
        // SAFETY: 自测单线程；静态介质从不按值搬运。
        let ram: &'static mut RamNor<{ 8 * 4096 }> = unsafe { &mut *(&raw mut PARAM_RAM) };
        let mut store = ParamStore::new(ram);
        // 空存储：无有效槽
        let empty = matches!(
            store.load::<PidParams>(),
            Err(StorageError::NotFound)
        );
        let save1 = store.save(&first).is_ok();
        let slot1 = store.active_slot();
        let loaded1: PidParams = store.load()?;
        let save2 = store.save(&second).is_ok();
        let slot2 = store.active_slot();
        let loaded2: PidParams = store.load()?;
        let version_ok = store.version() == 2;
        // 双槽：两次保存落在不同槽
        let slots_ok = slot1.is_some() && slot2.is_some() && slot1 != slot2;
        // 重挂：取最新有效槽
        // SAFETY: 前面的 store 已被消费（ParamStore::new 拿走引用）；单线程。
        let ram2: &'static mut RamNor<{ 8 * 4096 }> = unsafe { &mut *(&raw mut PARAM_RAM) };
        let mut store2 = ParamStore::new(ram2);
        let loaded3: PidParams = store2.load()?;
        Ok(empty
            && save1
            && save2
            && slot1.is_some()
            && slots_ok
            && version_ok
            && loaded1 == first
            && loaded2 == second
            && loaded3 == second)
    })();

    matches!(ok, Ok(true))
}

// ---------------- FAT32（稀疏卷）----------------
//
// `embedded-sdmmc` 按簇数判 FAT 类型：< 4085 簇报 FAT12 不支持，< 65525 簇判 FAT16。
// 所以这里的虚拟卷是 FAT32 规格（65525+ 簇，1 扇区/簇），但底层是**稀疏**设备：
// 只有被写过的扇区占 RAM（`SparseSectorDevice<128>` = 64 KiB）。

/// 稀疏 FAT32 卷（128 个扇区槽）。
#[cfg(feature = "storage-sdcard")]
static mut FAT_SPARSE: crate::storage::ram::SparseSectorDevice<128> =
    crate::storage::ram::SparseSectorDevice::new(FAT32_TOTAL_SECTORS);

/// 卷总扇区数（含 MBR）：1088 个元数据扇区 + 66000 个簇 = 67088。
#[cfg(feature = "storage-sdcard")]
const FAT32_TOTAL_SECTORS: u32 = 67088;
/// 分区起始 LBA（MBR 占扇区 0）。
#[cfg(feature = "storage-sdcard")]
const FAT32_PARTITION_LBA: u32 = 1;
/// 保留扇区数（BPB 里）。
#[cfg(feature = "storage-sdcard")]
const FAT32_RESERVED: u32 = 32;
/// 每份 FAT 的扇区数（66002 个表项 × 4 字节 / 512 ≈ 516 → 取 528）。
#[cfg(feature = "storage-sdcard")]
const FAT32_FAT_SECTORS: u32 = 528;
/// 数据区起始相对扇区 = 32 + 2×528 = 1088。
#[cfg(feature = "storage-sdcard")]
const FAT32_FIRST_DATA: u32 = FAT32_RESERVED + 2 * FAT32_FAT_SECTORS;

/// 在稀疏设备上铺一个最小 FAT32 卷（MBR + BPB + FSInfo + 备份引导 + FAT 头 + 根目录簇）。
#[cfg(feature = "storage-sdcard")]
fn build_fat32_volume(dev: &mut crate::storage::ram::SparseSectorDevice<128>) -> Result<(), StorageError> {
    use crate::storage::block::SectorDevice;
    let mut sector = [0u8; 512];
    let le16 = |buf: &mut [u8; 512], off: usize, v: u16| buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
    let le32 = |buf: &mut [u8; 512], off: usize, v: u32| buf[off..off + 4].copy_from_slice(&v.to_le_bytes());

    // MBR
    sector.fill(0);
    sector[446] = 0x00;
    sector[446 + 4] = 0x0C; // FAT32 LBA
    le32(&mut sector, 446 + 8, FAT32_PARTITION_LBA);
    le32(&mut sector, 446 + 12, FAT32_TOTAL_SECTORS - FAT32_PARTITION_LBA);
    sector[510] = 0x55;
    sector[511] = 0xAA;
    dev.write_sector(0, &sector)?;

    // BPB（分区首扇区）
    let mut bpb = [0u8; 512];
    bpb[0] = 0xEB;
    bpb[1] = 0x58;
    bpb[2] = 0x90;
    bpb[3..11].copy_from_slice(b"KESTREL ");
    le16(&mut bpb, 11, 512); // 每扇区字节
    bpb[13] = 1; // 每簇扇区（1 扇区/簇 → 簇数 = 数据区扇区数）
    le16(&mut bpb, 14, FAT32_RESERVED as u16);
    bpb[16] = 2; // FAT 份数
    le16(&mut bpb, 17, 0); // 根目录项（FAT32 = 0）
    le16(&mut bpb, 19, 0); // 总扇区 16 位
    bpb[21] = 0xF8;
    le16(&mut bpb, 22, 0); // FAT 大小 16 位（FAT32 = 0）
    le16(&mut bpb, 24, 63);
    le16(&mut bpb, 26, 255);
    le32(&mut bpb, 28, 0);
    le32(&mut bpb, 32, FAT32_TOTAL_SECTORS - FAT32_PARTITION_LBA);
    le32(&mut bpb, 36, FAT32_FAT_SECTORS);
    le16(&mut bpb, 40, 0);
    le16(&mut bpb, 42, 0); // fs_ver = 0
    le32(&mut bpb, 44, 2); // 根目录簇
    le16(&mut bpb, 48, 1); // FSInfo 扇区（相对分区）
    le16(&mut bpb, 50, 6); // 备份引导扇区
    bpb[64] = 0x80;
    bpb[66] = 0x29;
    le32(&mut bpb, 67, 0x4B45_5354);
    bpb[71..82].copy_from_slice(b"KESTREL    ");
    bpb[82..90].copy_from_slice(b"FAT32   ");
    bpb[510] = 0x55;
    bpb[511] = 0xAA;
    dev.write_sector(FAT32_PARTITION_LBA, &bpb)?;
    // 备份引导扇区（分区相对扇区 6）
    dev.write_sector(FAT32_PARTITION_LBA + 6, &bpb)?;

    // FSInfo（分区相对扇区 1）
    let mut fsinfo = [0u8; 512];
    le32(&mut fsinfo, 0, 0x4161_5252); // lead "RRaA"
    le32(&mut fsinfo, 484, 0x6141_7272); // struc "rrAa"
    le32(&mut fsinfo, 488, 65_997); // 空闲簇数
    le32(&mut fsinfo, 492, 3); // 下一个空闲簇
    fsinfo[510] = 0x55;
    fsinfo[511] = 0xAA;
    dev.write_sector(FAT32_PARTITION_LBA + 1, &fsinfo)?;

    // FAT 头部（两份）：簇 0/1 保留，簇 2 = 根目录链尾
    let mut fat0 = [0u8; 512];
    le32(&mut fat0, 0, 0x0FFF_FFF8);
    le32(&mut fat0, 4, 0x0FFF_FFFF);
    le32(&mut fat0, 8, 0x0FFF_FFFF);
    dev.write_sector(FAT32_PARTITION_LBA + FAT32_RESERVED, &fat0)?;
    dev.write_sector(
        FAT32_PARTITION_LBA + FAT32_RESERVED + FAT32_FAT_SECTORS,
        &fat0,
    )?;

    // 根目录簇（簇 2 → 数据区首扇区）
    let zero = [0u8; 512];
    dev.write_sector(FAT32_PARTITION_LBA + FAT32_FIRST_DATA, &zero)?;
    Ok(())
}

/// FAT32（`embedded-sdmmc`）在稀疏卷上：创建/读/大小/目录/删除。
#[cfg(feature = "storage-sdcard")]
fn fat32_ok() -> bool {
    use crate::storage::block::SdmmcBlockAdapter;
    use crate::storage::sd::FatFs;
    use crate::storage::vfs::FsEngine;

    // SAFETY: 自测单线程；静态介质不按值搬运。
    let dev: &'static mut crate::storage::ram::SparseSectorDevice<128> =
        unsafe { &mut *(&raw mut FAT_SPARSE) };
    if let Err(e) = build_fat32_volume(dev) {
        crate::kprintln!("  [diag] fat32 build err={:?}", e);
        return false;
    }
    let mut fs = match FatFs::open(SdmmcBlockAdapter::new(dev), 0) {
        Ok(f) => f,
        Err(e) => {
            crate::kprintln!("  [diag] fat32 open err={:?}", e);
            return false;
        }
    };
    let create = fs.create("/HELLO.TXT", b"kestrel");
    let mut buf = [0u8; 16];
    let n = fs.read_at("/HELLO.TXT", 0, &mut buf).unwrap_or(0);
    let read_ok = &buf[..n] == b"kestrel";
    let size_ok = fs.size("/HELLO.TXT").unwrap_or(0) == 7;
    let dir = fs.read_dir("/", 0).ok().flatten();
    let dir_ok = dir
        .as_ref()
        .map(|e| e.name.as_str().starts_with("HELLO") && e.size == 7)
        .unwrap_or(false);
    let removed = fs.remove("/HELLO.TXT").is_ok();
    let gone = matches!(fs.stat("/HELLO.TXT"), Err(StorageError::NotFound));
    let ok = create.is_ok() && read_ok && size_ok && dir_ok && removed && gone;
    if !ok {
        crate::kprintln!(
            "  [diag] fat32 create={} read={} size={} dir={} removed={} gone={} err={:?}",
            create.is_ok(),
            read_ok,
            size_ok,
            dir_ok,
            removed,
            gone,
            create.as_ref().err()
        );
    }
    ok
}

// ---------------- SPI NOR 驱动（模拟芯片）----------------
//
// 用一个 `SpiDevice` 模拟 JEDEC NOR 芯片（RDID/RDSR/WREN/READ/PAGE PROGRAM/SECTOR ERASE），
// 验证 `storage::nor::SpiNor` 的命令编码、页边界切分、擦除对齐，而不是只证明它编译通过。

/// 模拟 NOR 芯片（64 KiB 存储 + 命令状态机）。
#[cfg(feature = "storage-nor")]
struct NorChip {
    mem: [u8; 64 * 1024],
    wel: bool,
    mode: u8, // 0 = idle, 1 = read, 2 = program, 3 = status
    addr: u32,
    handled: u32,
}

#[cfg(feature = "storage-nor")]
static mut NOR_CHIP: NorChip = NorChip {
    mem: [0xFF; 64 * 1024],
    wel: false,
    mode: 0,
    addr: 0,
    handled: 0,
};

#[cfg(feature = "storage-nor")]
impl embedded_hal::spi::ErrorType for NorChip {
    type Error = crate::hal::HalError;
}

#[cfg(feature = "storage-nor")]
impl NorChip {
    /// 处理一段主机写入的字节。
    fn write_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if self.mode == 2 {
            // 继续写页数据
            for &b in bytes {
                if (self.addr as usize) < self.mem.len() {
                    self.mem[self.addr as usize] &= b;
                    self.addr = self.addr.wrapping_add(1);
                }
            }
            return;
        }
        let opcode = bytes[0];
        let addr = if bytes.len() >= 4 {
            (u32::from(bytes[1]) << 16) | (u32::from(bytes[2]) << 8) | u32::from(bytes[3])
        } else {
            0
        };
        match opcode {
            crate::storage::nor::cmd::WREN => {
                self.wel = true;
                self.mode = 0;
            }
            crate::storage::nor::cmd::WRDI => {
                self.wel = false;
                self.mode = 0;
            }
            crate::storage::nor::cmd::RDSR1 => {
                self.mode = 3;
            }
            crate::storage::nor::cmd::RDID => {
                self.mode = 4;
            }
            crate::storage::nor::cmd::READ => {
                self.addr = addr;
                self.mode = 1;
            }
            crate::storage::nor::cmd::PAGE_PROGRAM => {
                if !self.wel {
                    return;
                }
                self.addr = addr;
                self.mode = 2;
                for &b in &bytes[4..] {
                    if (self.addr as usize) < self.mem.len() {
                        self.mem[self.addr as usize] &= b;
                        self.addr = self.addr.wrapping_add(1);
                    }
                }
            }
            crate::storage::nor::cmd::SECTOR_ERASE => {
                if !self.wel {
                    return;
                }
                let start = addr as usize;
                if start + 4096 <= self.mem.len() {
                    self.mem[start..start + 4096].fill(0xFF);
                }
                self.wel = false;
                self.mode = 0;
            }
            _ => {
                self.mode = 0;
            }
        }
        self.handled = self.handled.wrapping_add(1);
    }

    /// 处理一段主机读取的字节。
    fn read_bytes(&mut self, buf: &mut [u8]) {
        for b in buf.iter_mut() {
            *b = match self.mode {
                1 => {
                    let v = self
                        .mem
                        .get(self.addr as usize)
                        .copied()
                        .unwrap_or(0xFF);
                    self.addr = self.addr.wrapping_add(1);
                    v
                }
                3 => {
                    // SR1：WIP=0，WEL=bit1
                    self.mode = 0;
                    if self.wel { 0x02 } else { 0x00 }
                }
                4 => {
                    // RDID：Winbond 0xEF 0x40 0x15（2 MiB 容量码）
                    let id = [0xEFu8, 0x40, 0x15];
                    let byte = id[(self.addr as usize).min(2)];
                    self.addr = self.addr.wrapping_add(1);
                    byte
                }
                _ => 0xFF,
            };
        }
    }
}

#[cfg(feature = "storage-nor")]
impl embedded_hal::spi::SpiDevice<u8> for NorChip {
    fn transaction(
        &mut self,
        operations: &mut [embedded_hal::spi::Operation<'_, u8>],
    ) -> Result<(), Self::Error> {
        use embedded_hal::spi::Operation as Op;
        // 片选在事务边界撤销：芯片命令状态机随之复位（同一事务内的多个 Write 仍是同一条命令）。
        self.mode = 0;
        self.addr = 0;
        for op in operations.iter_mut() {
            match op {
                Op::Write(bytes) => self.write_bytes(bytes),
                Op::Read(buf) => self.read_bytes(buf),
                Op::TransferInPlace(buf) => {
                    // 少见路径：先按写处理，再把读结果写回（本驱动的命令集不用它）
                    self.write_bytes(buf);
                    self.read_bytes(buf);
                }
                Op::Transfer(read, write) => {
                    self.write_bytes(write);
                    self.read_bytes(read);
                }
                Op::DelayNs(_) => {}
            }
        }
        Ok(())
    }
}

/// SPI NOR 驱动：JEDEC ID、擦除、页编程（含跨页切分）、回读。
#[cfg(feature = "storage-nor")]
fn spi_nor_ok() -> bool {
    use crate::storage::nor::{SpiNor, SECTOR_SIZE};
    use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};

    // SAFETY: 自测单线程；模拟芯片放静态避免 64 KiB 压栈。
    let chip: &'static mut NorChip = unsafe { &mut *(&raw mut NOR_CHIP) };
    let delay = crate::hal::mock::MockDelay::default();
    let mut nor = match SpiNor::new(chip, delay, Some(64 * 1024)) {
        Ok(n) => n,
        Err(e) => {
            crate::kprintln!("  [diag] spi_nor new err={:?}", e);
            return false;
        }
    };
    let id_ok = nor.jedec_id().manufacturer == 0xEF
        && nor.jedec_id().memory_type == 0x40
        && nor.jedec_id().capacity_code == 0x15
        && nor.capacity_bytes() == 64 * 1024;
    // 擦除一个扇区 → 全 0xFF
    let mut buf = [0u8; 16];
    let erase_ok = NorFlash::erase(&mut nor, 0, SECTOR_SIZE).is_ok();
    let erased_ok = ReadNorFlash::read(&mut nor, 0, &mut buf).is_ok() && buf == [0xFF; 16];
    // 对齐写 + 回读
    let write_ok = NorFlash::write(&mut nor, 0, &[0xAA; 16]).is_ok();
    let read_ok = ReadNorFlash::read(&mut nor, 0, &mut buf).is_ok() && buf == [0xAA; 16];
    // 跨页编程：从 250 写 32 字节（页边界 256）必须被驱动切成两段
    let mut data = [0u8; 32];
    for (i, b) in data.iter_mut().enumerate() {
        *b = (i as u8) | 0x01;
    }
    let prog_ok = nor.program(250, &data).is_ok();
    let mut got = [0u8; 32];
    let cross_ok = ReadNorFlash::read(&mut nor, 250, &mut got).is_ok() && got == data;
    // 未对齐的 NorFlash::write 必须被拒绝（WRITE_SIZE = 16）
    let unaligned_reject = NorFlash::write(&mut nor, 1, &[0u8; 16]).is_err();
    // 越界读被拒绝
    let oob_reject = ReadNorFlash::read(&mut nor, 64 * 1024, &mut buf).is_err();

    let ok = id_ok
        && erase_ok
        && erased_ok
        && write_ok
        && read_ok
        && prog_ok
        && cross_ok
        && unaligned_reject
        && oob_reject;
    if !ok {
        crate::kprintln!(
            "  [diag] spi_nor id={} erase={} erased={} write={} read={} prog={} cross={} unaligned={} oob={}",
            id_ok, erase_ok, erased_ok, write_ok, read_ok, prog_ok, cross_ok, unaligned_reject, oob_reject
        );
    }
    ok
}
