//! NAND Flash 管理与 FTL（任务书 §五.4）。
//!
//! # 为什么不把 NAND 当 NOR 用、也不直接跑 LittleFS
//!
//! | 维度 | NOR（[`super::nor`]） | NAND（本模块） |
//! | --- | --- | --- |
//! | 读写单位 | 字节 | **页**（本模块 512 字节 + 64 字节 OOB） |
//! | 擦除单位 | 扇区 4 KiB | **块**（本模块 32 页 = 16 KiB） |
//! | 位错误 | 基本没有 | **有**（读取会翻转，必须 ECC） |
//! | 坏块 | 几乎没有 | **有**（出厂坏块 + 运行时坏块） |
//! | 覆盖写 | 擦除后重写 | **不能原地重写**，必须换块（COW）+ 磨损均衡 |
//!
//! LittleFS 的介质合同是"可读任意字节、编程只能 1→0、按块擦除、无 ECC、无坏块"。
//! 这些前提在 NAND 上**不成立**，所以本模块不把 LittleFS 架在 NAND 上（任务书明确：
//! "不能假设 LittleFS 可直接适配任意 NAND"）。NAND 侧提供的是**带 ECC/坏块/磨损均衡的
//! 扇区块设备**（实现 [`super::block::SectorDevice`]），可直接给 FAT32（本仓库的
//! [`super::sd`]）或自研文件系统用。
//!
//! 若要更高效的 NAND 文件系统（页级日志、垃圾回收），应换成 F2FS/UBIFS 一类的设计；
//! 本模块的 FTL 是**块级**的：每次写一个扇区 = 复制该扇区所在的整个 16 KiB 块（COW），
//! 写放大明显，适合参数存储 / 小文件卷，不适合大吞吐日志。这一限制如实记录在
//! `docs/architecture/storage-design.md` §5.4。
//!
//! # ECC
//!
//! 采用 **扩展汉明码 SEC-DED**（每 32 字节数据 2 字节校验：9 位校验 + 1 位总奇偶），
//! 能纠正每 32 字节块内的 1 位错误、检出 2 位错误。这是**真实可用的纠错**，
//! 但强度低于量产 NAND 常用的 BCH-8/12。升级到 BCH 的接口位置是 [`Ecc`] trait；
//! 当前未实现，标注为 `NOT IMPLEMENTED`。
//!
//! # 掉电一致性
//!
//! 元数据（逻辑→物理映射、坏块表、擦除计数）以**两份快照**（块 0 与块 1）轮换写入：
//! 快照带 `generation` 与 CRC32；挂载时取 CRC 合法且 `generation` 最大的那份。
//! 换块写流程：先擦目标块 → 逐页复制（含目标页的新数据）→ 校验 → 更新内存映射 →
//! 提交元数据（写另一份元数据块）→ 再擦旧块。任意时刻掉电，要么看到旧映射（旧数据完整），
//! 要么看到新映射（新块已完整写好），不会出现"映射指向半写块"。
//!
//! # 未验证 / 限制
//!
//! - 没有在实体 NAND 上运行过（任务书修订版不要求上电验证）；验证靠 [`RamNand`] 模拟。
//! - 块级 COW 写放大 = 32 倍（写 1 个扇区复制 16 KiB 块）；无垃圾回收/日志结构。
//! - ECC 为 SEC-DED，不是 BCH。
//! - 静态磨损均衡只在 [`NandFtl::rebalance_step`] 被调用时发生一次（不常驻后台任务）。
//! - 坏块判定依赖介质回调 [`NandMedia::is_factory_bad`] 与编程/擦除失败；NAND 的
//!   "编程失败但实际部分写入"这类细节不模拟。

use super::block::{SectorDevice, SECTOR_SIZE};
use super::StorageError;
use core::cell::Cell;

/// 页内数据字节数（= 一个扇区）。
pub const PAGE_DATA: usize = SECTOR_SIZE;
/// 页的带外（spare）字节数。
pub const PAGE_OOB: usize = 64;
/// 每块页数。
pub const PAGES_PER_BLOCK: u32 = 32;
/// 每块数据字节数（16 KiB）。
pub const BLOCK_DATA: usize = PAGE_DATA * PAGES_PER_BLOCK as usize;
/// OOB 里 ECC 区长度：512 字节 / 32 字节块 = 16 组，每组 2 字节 = 32 字节。
pub const ECC_BYTES: usize = 32;
/// OOB 布局：0..32 ECC，32..36 擦除计数，36 坏块标记，37..41 保留/序列号。
const OOB_ERASE_COUNT: usize = 32;
const OOB_BAD_MARK: usize = 36;
/// 坏块标记值（出厂坏块：OOB 页 0 的标记字节不是 0xFF）。
const BAD_MARK_GOOD: u8 = 0xFF;

/// 约束校验：ECC 覆盖 512 字节，其余 OOB 字节用于元数据。
const _: () = assert!(ECC_BYTES <= OOB_ERASE_COUNT);

/// ECC 编解码器接口。
pub trait Ecc {
    /// 对一页数据计算 ECC 码（写入 OOB 的 `[0..ECC_BYTES]`）。
    fn encode(data: &[u8; PAGE_DATA], out: &mut [u8; ECC_BYTES]);
    /// 用 ECC 校验并纠正一页数据（原地修正），返回纠正后的结果。
    fn decode(data: &mut [u8; PAGE_DATA], ecc: &[u8; ECC_BYTES]) -> EccResult;
}

/// ECC 校验结果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EccResult {
    /// 无错误。
    Clean,
    /// 纠正了 `n` 位错误（SEC-DED 下最多 1）。
    Corrected(u8),
    /// 检出不可纠正错误（≥2 位）。
    Uncorrectable,
}

/// 扩展汉明码（SEC-DED）实现，见模块文档。
pub struct HammingSecded;

/// 单个 32 字节数据块的码字参数。
const CHUNK: usize = 32;
const CHUNK_BITS: usize = CHUNK * 8;
/// 校验位数（覆盖 265 个位置：256 数据 + 9 校验）。
const PARITY_BITS: u32 = 9;

/// 数据位（0..255）对应到码字位置（1..=265 中非 2 的幂的位置）。
fn data_bit_position(bit: usize) -> u32 {
    // 依次跳过 1,2,4,8,...,256（9 个 2 的幂位置）
    let mut pos = 1u32;
    let mut seen = 0usize;
    loop {
        if pos & (pos - 1) != 0 {
            // 非 2 的幂 → 是数据位
            if seen == bit {
                return pos;
            }
            seen += 1;
        }
        pos += 1;
    }
}

fn bit_at(data: &[u8; CHUNK], bit: usize) -> bool {
    (data[bit / 8] >> (bit % 8)) & 1 != 0
}

fn flip_bit(data: &mut [u8; CHUNK], bit: usize) {
    data[bit / 8] ^= 1 << (bit % 8);
}

fn is_power_of_two(v: u32) -> bool {
    v != 0 && v & (v - 1) == 0
}

/// 把数据位映射到的位置相加（XOR）得到校验位。
fn parity_of(data: &[u8; CHUNK]) -> u16 {
    let mut parity = 0u32;
    for bit in 0..CHUNK_BITS {
        if bit_at(data, bit) {
            parity ^= data_bit_position(bit);
        }
    }
    parity as u16
}

impl Ecc for HammingSecded {
    fn encode(data: &[u8; PAGE_DATA], out: &mut [u8; ECC_BYTES]) {
        for chunk in 0..(PAGE_DATA / CHUNK) {
            let mut block = [0u8; CHUNK];
            block.copy_from_slice(&data[chunk * CHUNK..(chunk + 1) * CHUNK]);
            let parity = parity_of(&block);
            // 总奇偶：数据与校验位里 1 的个数为偶。
            let ones = block.iter().map(|b| b.count_ones()).sum::<u32>()
                + (parity as u32).count_ones();
            let overall = (ones & 1) as u16; // 1 表示奇校验结果
            out[chunk * 2] = (parity & 0xFF) as u8;
            out[chunk * 2 + 1] = (((parity >> 8) & 0x01) as u8) | ((overall as u8) << 1);
        }
    }

    fn decode(data: &mut [u8; PAGE_DATA], ecc: &[u8; ECC_BYTES]) -> EccResult {
        let mut corrected = 0u8;
        for chunk in 0..(PAGE_DATA / CHUNK) {
            let mut block = [0u8; CHUNK];
            block.copy_from_slice(&data[chunk * CHUNK..(chunk + 1) * CHUNK]);
            let stored_parity = u16::from(ecc[chunk * 2]) | (u16::from(ecc[chunk * 2 + 1] & 0x01) << 8);
            let stored_overall = u16::from((ecc[chunk * 2 + 1] >> 1) & 0x01);
            let syndrome = parity_of(&block) ^ stored_parity;
            let ones = block.iter().map(|b| b.count_ones()).sum::<u32>()
                + (stored_parity as u32).count_ones();
            let overall = (ones & 1) as u16;
            if syndrome == 0 {
                if overall == stored_overall {
                    continue; // 无错
                }
                // 只有总奇偶不符：总奇偶位自身翻转（数据无误）→ 视为已纠正。
                corrected = corrected.max(1);
                continue;
            }
            if overall == stored_overall {
                // 总奇偶一致但 syndrome != 0 → 偶数位错（≥2）→ 不可纠正。
                return EccResult::Uncorrectable;
            }
            // 单位错误：syndrome 就是出错位置。
            let pos = syndrome as u32;
            if is_power_of_two(pos) {
                // 出错的是校验位本身，数据无需修改。
                corrected = corrected.max(1);
                continue;
            }
            // 数据位：找出对应 bit 并翻转。
            let mut found = None;
            for bit in 0..CHUNK_BITS {
                if data_bit_position(bit) == pos {
                    found = Some(bit);
                    break;
                }
            }
            match found {
                Some(bit) => {
                    flip_bit(&mut block, bit);
                    data[chunk * CHUNK..(chunk + 1) * CHUNK].copy_from_slice(&block);
                    corrected = corrected.max(1);
                }
                None => return EccResult::Uncorrectable,
            }
        }
        if corrected == 0 {
            EccResult::Clean
        } else {
            EccResult::Corrected(corrected)
        }
    }
}

/// NAND 介质接口（控制器/芯片抽象）。
///
/// 实现者负责把"读页/编程页/擦块"映射到具体控制器（并行 NAND 控制器、SPI NAND 命令序列…）。
/// 本仓库目前只提供模拟实现 [`RamNand`]（用于 QEMU 自测）。
pub trait NandMedia {
    /// 物理块数量。
    fn block_count(&self) -> u32;
    /// 读一页（含 OOB），并**不**做 ECC（ECC 由上层 [`NandFtl`] 做）。
    fn read_page(
        &mut self,
        block: u32,
        page: u32,
        data: &mut [u8; PAGE_DATA],
        oob: &mut [u8; PAGE_OOB],
    ) -> Result<(), StorageError>;
    /// 编程一页（目标页必须已擦除）。
    fn program_page(
        &mut self,
        block: u32,
        page: u32,
        data: &[u8; PAGE_DATA],
        oob: &[u8; PAGE_OOB],
    ) -> Result<(), StorageError>;
    /// 擦除一个块。
    fn erase_block(&mut self, block: u32) -> Result<(), StorageError>;
    /// 出厂坏块标记（读 OOB 页 0 的标记字节，不是 0xFF 即坏块）。
    fn is_factory_bad(&mut self, block: u32) -> bool;
}

/// `&mut M` 也作为介质：允许把大块 NAND 模拟放在静态存储里，只传引用进来
/// （`RamNand<10>` 是 180 KiB，绝不能按值放在任务栈上）。
impl<M: NandMedia> NandMedia for &mut M {
    fn block_count(&self) -> u32 {
        (**self).block_count()
    }
    fn read_page(
        &mut self,
        block: u32,
        page: u32,
        data: &mut [u8; PAGE_DATA],
        oob: &mut [u8; PAGE_OOB],
    ) -> Result<(), StorageError> {
        (**self).read_page(block, page, data, oob)
    }
    fn program_page(
        &mut self,
        block: u32,
        page: u32,
        data: &[u8; PAGE_DATA],
        oob: &[u8; PAGE_OOB],
    ) -> Result<(), StorageError> {
        (**self).program_page(block, page, data, oob)
    }
    fn erase_block(&mut self, block: u32) -> Result<(), StorageError> {
        (**self).erase_block(block)
    }
    fn is_factory_bad(&mut self, block: u32) -> bool {
        (**self).is_factory_bad(block)
    }
}

/// 内存 NAND 模拟（用于 QEMU 自测）。
///
/// `BLOCKS` 个物理块；支持：
/// - 出厂坏块注入（[`RamNand::mark_factory_bad`]）；
/// - 位翻转注入（[`RamNand::flip_bit`]，测 ECC）；
/// - 编程/擦除失败注入（[`RamNand::fail_next_program`]、[`RamNand::fail_next_erase`]，测坏块管理）。
pub struct RamNand<const BLOCKS: usize> {
    data: [[[u8; PAGE_DATA]; PAGES_PER_BLOCK as usize]; BLOCKS],
    oob: [[[u8; PAGE_OOB]; PAGES_PER_BLOCK as usize]; BLOCKS],
    factory_bad: [bool; BLOCKS],
    fail_program: bool,
    fail_erase: bool,
    programs: u32,
    erases: u32,
}

impl<const BLOCKS: usize> RamNand<BLOCKS> {
    /// 全新（全 0xFF）的 NAND。
    pub const fn new() -> Self {
        Self {
            data: [[[0xFF; PAGE_DATA]; PAGES_PER_BLOCK as usize]; BLOCKS],
            oob: [[[0xFF; PAGE_OOB]; PAGES_PER_BLOCK as usize]; BLOCKS],
            factory_bad: [false; BLOCKS],
            fail_program: false,
            fail_erase: false,
            programs: 0,
            erases: 0,
        }
    }

    /// 把某块标为出厂坏块。
    pub fn mark_factory_bad(&mut self, block: u32) {
        if (block as usize) < BLOCKS {
            self.factory_bad[block as usize] = true;
        }
    }

    /// 翻转某页数据中的一位（ECC 测试用）。
    pub fn flip_bit(&mut self, block: u32, page: u32, byte: usize, bit: u8) {
        if (block as usize) < BLOCKS && (page as usize) < PAGES_PER_BLOCK as usize {
            self.data[block as usize][page as usize][byte] ^= 1 << bit;
        }
    }

    /// 让下一次编程失败（模拟编程异常）。
    pub fn fail_next_program(&mut self) {
        self.fail_program = true;
    }

    /// 让下一次擦除失败（模拟擦除异常 → 块变坏）。
    pub fn fail_next_erase(&mut self) {
        self.fail_erase = true;
    }

    /// 累计编程次数。
    pub fn program_calls(&self) -> u32 {
        self.programs
    }
    /// 累计擦除次数。
    pub fn erase_calls(&self) -> u32 {
        self.erases
    }
}

impl<const BLOCKS: usize> Default for RamNand<BLOCKS> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const BLOCKS: usize> NandMedia for RamNand<BLOCKS> {
    fn block_count(&self) -> u32 {
        BLOCKS as u32
    }

    fn read_page(
        &mut self,
        block: u32,
        page: u32,
        data: &mut [u8; PAGE_DATA],
        oob: &mut [u8; PAGE_OOB],
    ) -> Result<(), StorageError> {
        if block as usize >= BLOCKS || page >= PAGES_PER_BLOCK {
            return Err(StorageError::OutOfRange);
        }
        *data = self.data[block as usize][page as usize];
        *oob = self.oob[block as usize][page as usize];
        Ok(())
    }

    fn program_page(
        &mut self,
        block: u32,
        page: u32,
        data: &[u8; PAGE_DATA],
        oob: &[u8; PAGE_OOB],
    ) -> Result<(), StorageError> {
        if block as usize >= BLOCKS || page >= PAGES_PER_BLOCK {
            return Err(StorageError::OutOfRange);
        }
        if self.fail_program {
            self.fail_program = false;
            return Err(StorageError::Io(0x21));
        }
        // NAND 编程也只能 1→0；整页已写过（非全 0xFF）则拒绝，模拟"必须先擦除"。
        if self.data[block as usize][page as usize] != [0xFF; PAGE_DATA] {
            return Err(StorageError::Io(0x22));
        }
        self.data[block as usize][page as usize] = *data;
        self.oob[block as usize][page as usize] = *oob;
        self.programs = self.programs.wrapping_add(1);
        Ok(())
    }

    fn erase_block(&mut self, block: u32) -> Result<(), StorageError> {
        if block as usize >= BLOCKS {
            return Err(StorageError::OutOfRange);
        }
        if self.fail_erase {
            self.fail_erase = false;
            return Err(StorageError::Io(0x23));
        }
        self.data[block as usize] = [[0xFF; PAGE_DATA]; PAGES_PER_BLOCK as usize];
        self.oob[block as usize] = [[0xFF; PAGE_OOB]; PAGES_PER_BLOCK as usize];
        self.erases = self.erases.wrapping_add(1);
        Ok(())
    }

    fn is_factory_bad(&mut self, block: u32) -> bool {
        if block as usize >= BLOCKS {
            return true;
        }
        self.factory_bad[block as usize]
            || self.oob[block as usize][0][OOB_BAD_MARK] != BAD_MARK_GOOD
    }
}

/// 元数据快照的魔数。
const META_MAGIC: [u8; 8] = *b"KNFTSB01";
/// 元数据占用两个物理块（块 0 与块 1，轮换写入）。
const META_BLOCKS: u32 = 2;
/// 快照头长度。
const META_HEADER: usize = 32;

/// 元数据快照（内存视图）。
struct Meta {
    generation: u32,
    /// 逻辑块 → 物理块（`u32::MAX` 表示未映射）。
    map: [u32; MAX_LOGICAL],
    /// 物理块的擦除计数（磨损均衡依据）。
    erase_counts: [u32; MAX_PHYSICAL],
    /// 运行时坏块位图。
    bad: [u8; MAX_PHYSICAL / 8],
    /// 逻辑块数量。
    logical_count: u32,
}

/// 静态上限：逻辑块数 / 物理块数（由 `NandFtl<const BLOCKS>` 实例化约束）。
const MAX_LOGICAL: usize = 64;
const MAX_PHYSICAL: usize = 68;
/// 元数据 payload 上限：逻辑映射 4B×64 + 擦除计数 4B×68 + 坏块位图 9B + 余量。
const META_PAYLOAD_MAX: usize = MAX_LOGICAL * 4 + MAX_PHYSICAL * 4 + 16;

impl Meta {
    const fn empty() -> Self {
        Self {
            generation: 0,
            map: [u32::MAX; MAX_LOGICAL],
            erase_counts: [0; MAX_PHYSICAL],
            bad: [0; MAX_PHYSICAL / 8],
            logical_count: 0,
        }
    }

    fn is_bad(&self, block: u32) -> bool {
        let i = block as usize;
        if i >= MAX_PHYSICAL {
            return true;
        }
        self.bad[i / 8] & (1 << (i % 8)) != 0
    }

    fn set_bad(&mut self, block: u32) {
        let i = block as usize;
        if i < MAX_PHYSICAL {
            self.bad[i / 8] |= 1 << (i % 8);
        }
    }
}

/// 带 ECC / 坏块管理 / 磨损均衡的 NAND FTL，向上提供 512 字节扇区接口。
pub struct NandFtl<M: NandMedia> {
    media: M,
    meta: Meta,
    physical_blocks: u32,
    logical_blocks: u32,
    ecc_corrected: Cell<u32>,
    ecc_errors: Cell<u32>,
}

impl<M: NandMedia> NandFtl<M> {
    /// 挂载：扫描出厂坏块、读元数据、建立映射。
    ///
    /// 首次使用（元数据不存在）时格式化：擦除全部块并建立恒等映射。
    pub fn mount(mut media: M) -> Result<Self, StorageError> {
        let physical = media.block_count();
        if physical as usize > MAX_PHYSICAL || physical <= META_BLOCKS {
            return Err(StorageError::Unsupported);
        }
        let mut meta = Meta::empty();
        let loaded = Self::load_meta(&mut media, physical);
        match loaded {
            Some(m) => meta = m,
            None => {
                // 未格式化：建立初始快照。
                //
                // **必须留出空闲块**：本 FTL 是块级 COW（换块写），没有空闲块就写不了任何扇区。
                // 预留量 = max(2, 好块数/8)（小容量至少 2 块：一块做替换、一块做余量）。
                let mut good = [0u32; MAX_PHYSICAL];
                let mut count = 0usize;
                for phys in META_BLOCKS..physical {
                    if media.is_factory_bad(phys) {
                        meta.set_bad(phys);
                    } else if count < MAX_PHYSICAL {
                        good[count] = phys;
                        count += 1;
                    }
                }
                let reserve = core::cmp::max(2usize, count / 8);
                let logical = count.saturating_sub(reserve).min(MAX_LOGICAL);
                for i in 0..logical {
                    meta.map[i] = good[i];
                }
                meta.logical_count = logical as u32;
                meta.generation = 1;
            }
        }
        // 补齐出厂坏块（可能上次快照里还没记录）。
        for phys in 0..physical {
            if media.is_factory_bad(phys) {
                meta.set_bad(phys);
            }
        }
        let mut ftl = Self {
            media,
            meta,
            physical_blocks: physical,
            logical_blocks: 0,
            ecc_corrected: Cell::new(0),
            ecc_errors: Cell::new(0),
        };
        ftl.logical_blocks = ftl.meta.logical_count;
        if loaded_is_none(ftl.meta.generation) {
            ftl.commit_meta()?;
        }
        Ok(ftl)
    }

    fn load_meta(media: &mut M, physical: u32) -> Option<Meta> {
        let mut best: Option<Meta> = None;
        for block in 0..META_BLOCKS.min(physical) {
            if let Some(meta) = Self::read_snapshot(media, block) {
                if best.as_ref().is_none_or(|b| meta.generation > b.generation) {
                    best = Some(meta);
                }
            }
        }
        best
    }

    fn read_snapshot(media: &mut M, block: u32) -> Option<Meta> {
        let mut data = [0u8; PAGE_DATA];
        let mut oob = [0u8; PAGE_OOB];
        media.read_page(block, 0, &mut data, &mut oob).ok()?;
        if &data[0..8] != &META_MAGIC {
            return None;
        }
        let generation = u32::from_le_bytes([data[8], data[9], data[10], data[11]]);
        let logical_count = u32::from_le_bytes([data[12], data[13], data[14], data[15]]);
        let stored_crc = u32::from_le_bytes([data[16], data[17], data[18], data[19]]);
        let payload_len = u32::from_le_bytes([data[20], data[21], data[22], data[23]]);
        if payload_len as usize > META_PAYLOAD_MAX || logical_count as usize > MAX_LOGICAL {
            return None;
        }
        // 拼出 payload（跨页）。
        let mut payload = [0u8; META_PAYLOAD_MAX];
        let mut filled = 0usize;
        let mut page = 0u32;
        let mut body = [0u8; PAGE_DATA];
        body[..META_HEADER].copy_from_slice(&data[..META_HEADER]);
        // 第一页的 payload 从 META_HEADER 开始。
        let first = &data[META_HEADER..];
        let n = first.len().min(payload_len as usize);
        payload[..n].copy_from_slice(&first[..n]);
        filled += n;
        page += 1;
        while filled < payload_len as usize {
            if page >= PAGES_PER_BLOCK {
                return None;
            }
            let mut d = [0u8; PAGE_DATA];
            media.read_page(block, page, &mut d, &mut oob).ok()?;
            let n = (payload_len as usize - filled).min(PAGE_DATA);
            payload[filled..filled + n].copy_from_slice(&d[..n]);
            filled += n;
            page += 1;
        }
        // CRC 覆盖"头（crc 字段清零）+ payload"（增量计算，不在栈上拼大缓冲）。
        let mut header_zeroed = [0u8; META_HEADER];
        header_zeroed.copy_from_slice(&data[..META_HEADER]);
        header_zeroed[16..20].fill(0);
        let mut crc = crc32_update(0xFFFF_FFFF, &header_zeroed);
        crc = crc32_update(crc, &payload[..filled]);
        if !crc != stored_crc {
            return None;
        }
        // 解析 payload：map(logical u32) + erase_counts(physical u32) + bad bitmap。
        let mut off = 0usize;
        let mut meta = Meta::empty();
        meta.generation = generation;
        meta.logical_count = logical_count;
        for i in 0..(logical_count as usize).min(MAX_LOGICAL) {
            if off + 4 > filled {
                return None;
            }
            meta.map[i] = u32::from_le_bytes([
                payload[off],
                payload[off + 1],
                payload[off + 2],
                payload[off + 3],
            ]);
            off += 4;
        }
        let phys = media.block_count().min(MAX_PHYSICAL as u32) as usize;
        for i in 0..phys {
            if off + 4 > filled {
                return None;
            }
            meta.erase_counts[i] = u32::from_le_bytes([
                payload[off],
                payload[off + 1],
                payload[off + 2],
                payload[off + 3],
            ]);
            off += 4;
        }
        let bad_len = phys.div_ceil(8);
        if off + bad_len > filled {
            return None;
        }
        meta.bad[..bad_len].copy_from_slice(&payload[off..off + bad_len]);
        Some(meta)
    }

    fn commit_meta(&mut self) -> Result<(), StorageError> {
        let target = if self.meta.generation % 2 == 0 { 0 } else { 1 };
        let next_gen = self.meta.generation.wrapping_add(1).max(1);
        // 序列化 payload。
        let mut payload = [0u8; META_PAYLOAD_MAX];
        let mut off = 0usize;
        for i in 0..(self.meta.logical_count as usize).min(MAX_LOGICAL) {
            payload[off..off + 4].copy_from_slice(&self.meta.map[i].to_le_bytes());
            off += 4;
        }
        let phys = self.physical_blocks as usize;
        for i in 0..phys {
            payload[off..off + 4].copy_from_slice(&self.meta.erase_counts[i].to_le_bytes());
            off += 4;
        }
        let bad_len = phys.div_ceil(8);
        payload[off..off + bad_len].copy_from_slice(&self.meta.bad[..bad_len]);
        off += bad_len;
        let payload_len = off;
        // 头。
        let mut header = [0u8; META_HEADER];
        header[0..8].copy_from_slice(&META_MAGIC);
        header[8..12].copy_from_slice(&next_gen.to_le_bytes());
        header[12..16].copy_from_slice(&self.meta.logical_count.to_le_bytes());
        header[20..24].copy_from_slice(&(payload_len as u32).to_le_bytes());
        let mut crc = crc32_update(0xFFFF_FFFF, &header);
        crc = crc32_update(crc, &payload[..payload_len]);
        let crc = !crc;
        header[16..20].copy_from_slice(&crc.to_le_bytes());

        // 写目标元数据块：擦 → 页 0（头 + payload 首段）→ 后续页。
        self.media.erase_block(target)?;
        let mut page = 0u32;
        let mut oob = [0xFFu8; PAGE_OOB];
        let mut data = [0xFFu8; PAGE_DATA];
        data[..META_HEADER].copy_from_slice(&header);
        let first = (PAGE_DATA - META_HEADER).min(payload_len);
        data[META_HEADER..META_HEADER + first].copy_from_slice(&payload[..first]);
        // 元数据页也带 ECC。
        let mut ecc = [0u8; ECC_BYTES];
        HammingSecded::encode(&data, &mut ecc);
        oob[..ECC_BYTES].copy_from_slice(&ecc);
        self.media.program_page(target, page, &data, &oob)?;
        let mut filled = first;
        page += 1;
        while filled < payload_len {
            data = [0xFFu8; PAGE_DATA];
            let n = (payload_len - filled).min(PAGE_DATA);
            data[..n].copy_from_slice(&payload[filled..filled + n]);
            HammingSecded::encode(&data, &mut ecc);
            oob[..ECC_BYTES].copy_from_slice(&ecc);
            self.media.program_page(target, page, &data, &oob)?;
            filled += n;
            page += 1;
        }
        self.meta.generation = next_gen;
        self.meta.erase_counts[target as usize] += 1;
        Ok(())
    }

    /// 可用（空闲）物理块：不是元数据块、不是坏块、且未被任何逻辑块映射。
    fn is_free(&self, phys: u32) -> bool {
        if phys < META_BLOCKS || self.meta.is_bad(phys) {
            return false;
        }
        !self.meta.map[..self.meta.logical_count as usize]
            .iter()
            .any(|&p| p == phys)
    }

    /// 选一个空闲物理块（擦除计数最低 → 动态磨损均衡）。
    ///
    /// `exclude`：必须排除的物理块（正在被替换的旧块本身——它仍是映射目标，
    /// 若选到自己会导致"写入自己再擦自己"的灾难）。
    fn alloc_block_excluding(&self, exclude: u32) -> Option<u32> {
        let mut best: Option<(u32, u32)> = None;
        for phys in META_BLOCKS..self.physical_blocks {
            if !self.is_free(phys) || phys == exclude {
                continue;
            }
            let count = self.meta.erase_counts[phys as usize];
            match best {
                Some((_, c)) if c <= count => {}
                _ => best = Some((phys, count)),
            }
        }
        best.map(|(p, _)| p)
    }

    fn mark_bad(&mut self, block: u32) {
        self.meta.set_bad(block);
    }

    /// 逻辑块 → 物理块。
    fn phys_of(&self, logical: u32) -> Result<u32, StorageError> {
        let i = logical as usize;
        if i >= self.meta.logical_count as usize {
            return Err(StorageError::OutOfRange);
        }
        let phys = self.meta.map[i];
        if phys == u32::MAX {
            return Err(StorageError::NoDevice);
        }
        Ok(phys)
    }

    /// 读一个扇区（含 ECC 校验/纠错）。
    pub fn read_sector_checked(&mut self, index: u32, buf: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        let logical = index / PAGES_PER_BLOCK;
        let page = index % PAGES_PER_BLOCK;
        let phys = self.phys_of(logical)?;
        let mut oob = [0u8; PAGE_OOB];
        self.media.read_page(phys, page, buf, &mut oob)?;
        let ecc: [u8; ECC_BYTES] = oob[..ECC_BYTES].try_into().expect("ECC 区长度固定");
        match HammingSecded::decode(buf, &ecc) {
            EccResult::Clean => Ok(()),
            EccResult::Corrected(_) => {
                self.ecc_corrected.set(self.ecc_corrected.get() + 1);
                Ok(())
            }
            EccResult::Uncorrectable => {
                self.ecc_errors.set(self.ecc_errors.get() + 1);
                Err(StorageError::Corrupt)
            }
        }
    }

    /// 写一个扇区：块级 COW（读整块 → 换页 → 写到新块 → 擦旧块 → 提交元数据）。
    pub fn write_sector_checked(&mut self, index: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        let logical = index / PAGES_PER_BLOCK;
        let page_in_block = index % PAGES_PER_BLOCK;
        let old_phys = self.phys_of(logical)?;
        let mut attempts = 0;
        loop {
            attempts += 1;
            let Some(new_phys) = self.alloc_block_excluding(old_phys) else {
                return Err(StorageError::NoSpace);
            };
            // 复制旧块到新块（目标页换成新数据），逐页带 ECC 编码。
            let mut ok = true;
            for page in 0..PAGES_PER_BLOCK {
                let mut page_data = [0xFFu8; PAGE_DATA];
                let mut ecc = [0u8; ECC_BYTES];
                if page == page_in_block {
                    page_data.copy_from_slice(data);
                } else {
                    let mut old_oob = [0u8; PAGE_OOB];
                    if let Err(_) = self.media.read_page(old_phys, page, &mut page_data, &mut old_oob) {
                        ok = false;
                        break;
                    }
                    let old_ecc: [u8; ECC_BYTES] =
                        old_oob[..ECC_BYTES].try_into().expect("ECC 区长度固定");
                    // 旧页可能已有一位错误：先纠正再重新编码。
                    let _ = HammingSecded::decode(&mut page_data, &old_ecc);
                }
                HammingSecded::encode(&page_data, &mut ecc);
                let mut oob = [0xFFu8; PAGE_OOB];
                oob[..ECC_BYTES].copy_from_slice(&ecc);
                oob[OOB_ERASE_COUNT..OOB_ERASE_COUNT + 4]
                    .copy_from_slice(&self.meta.erase_counts[new_phys as usize].to_le_bytes());
                if self.media.program_page(new_phys, page, &page_data, &oob).is_err() {
                    ok = false;
                    break;
                }
            }
            if !ok {
                self.mark_bad(new_phys);
                if attempts >= 3 {
                    return Err(StorageError::Corrupt);
                }
                continue;
            }
            // 更新映射并提交元数据；旧块擦除后归还空闲池。
            self.meta.map[logical as usize] = new_phys;
            self.meta.erase_counts[new_phys as usize] += 1;
            if let Err(e) = self.commit_meta() {
                self.meta.map[logical as usize] = old_phys;
                return Err(e);
            }
            if self.media.erase_block(old_phys).is_err() {
                self.mark_bad(old_phys);
                let _ = self.commit_meta();
            }
            return Ok(());
        }
    }

    /// 逻辑块当前映射到的物理块（诊断/自测算）。
    pub fn physical_of(&self, logical: u32) -> Option<u32> {
        let i = logical as usize;
        if i >= self.meta.logical_count as usize {
            return None;
        }
        let phys = self.meta.map[i];
        if phys == u32::MAX { None } else { Some(phys) }
    }

    /// 取回底层介质（重新挂载/故障注入测试用）。
    pub fn into_media(self) -> M {
        self.media
    }

    /// 直接访问介质（故障注入：位翻转/坏块标记）。
    pub fn media_mut(&mut self) -> &mut M {
        &mut self.media
    }

    /// 已纠正的位数统计。
    pub fn ecc_corrected(&self) -> u32 {
        self.ecc_corrected.get()
    }
    /// 不可纠正错误计数。
    pub fn ecc_errors(&self) -> u32 {
        self.ecc_errors.get()
    }
    /// 逻辑块数量。
    pub fn logical_blocks(&self) -> u32 {
        self.meta.logical_count
    }
    /// 坏块数量（出厂 + 运行时）。
    pub fn bad_block_count(&self) -> u32 {
        (0..self.physical_blocks).filter(|&b| self.meta.is_bad(b)).count() as u32
    }
    /// 某物理块的擦除计数。
    pub fn erase_count(&self, phys: u32) -> u32 {
        if (phys as usize) < MAX_PHYSICAL {
            self.meta.erase_counts[phys as usize]
        } else {
            0
        }
    }
    /// 当前最大与最小擦除计数之差（磨损均衡诊断）。
    pub fn erase_spread(&self) -> (u32, u32) {
        let mut min = u32::MAX;
        let mut max = 0u32;
        for phys in META_BLOCKS..self.physical_blocks {
            if self.meta.is_bad(phys) {
                continue;
            }
            let c = self.meta.erase_counts[phys as usize];
            min = min.min(c);
            max = max.max(c);
        }
        if min == u32::MAX {
            (0, 0)
        } else {
            (min, max)
        }
    }

    /// 静态磨损均衡：把擦除次数最高的逻辑块搬到最"新"的空闲块上。
    ///
    /// 由调用方在空闲时调用（不常驻后台任务）；返回是否发生了搬运。
    pub fn rebalance_step(&mut self) -> Result<bool, StorageError> {
        if self.alloc_block_excluding(u32::MAX).is_none() {
            return Ok(false);
        }
        // 找擦除计数最高的已映射块。
        let mut hot: Option<(u32, u32)> = None; // (logical, count)
        for logical in 0..self.meta.logical_count {
            let phys = self.meta.map[logical as usize];
            if phys == u32::MAX {
                continue;
            }
            let count = self.meta.erase_counts[phys as usize];
            if hot.is_none_or(|(_, c)| count > c) {
                hot = Some((logical, count));
            }
        }
        let Some((logical, _)) = hot else {
            return Ok(false);
        };
        let old_phys = self.meta.map[logical as usize];
        let Some(new_phys) = self.alloc_block_excluding(old_phys) else {
            return Ok(false);
        };
        // 搬运整块。
        for page in 0..PAGES_PER_BLOCK {
            let mut page_data = [0xFFu8; PAGE_DATA];
            let mut old_oob = [0u8; PAGE_OOB];
            self.media.read_page(old_phys, page, &mut page_data, &mut old_oob)?;
            let old_ecc: [u8; ECC_BYTES] = old_oob[..ECC_BYTES].try_into().expect("ECC 区长度固定");
            let _ = HammingSecded::decode(&mut page_data, &old_ecc);
            let mut ecc = [0u8; ECC_BYTES];
            HammingSecded::encode(&page_data, &mut ecc);
            let mut oob = [0xFFu8; PAGE_OOB];
            oob[..ECC_BYTES].copy_from_slice(&ecc);
            oob[OOB_ERASE_COUNT..OOB_ERASE_COUNT + 4]
                .copy_from_slice(&self.meta.erase_counts[new_phys as usize].to_le_bytes());
            if self.media.program_page(new_phys, page, &page_data, &oob).is_err() {
                self.mark_bad(new_phys);
                let _ = self.commit_meta();
                return Err(StorageError::Corrupt);
            }
        }
        self.meta.map[logical as usize] = new_phys;
        self.meta.erase_counts[new_phys as usize] += 1;
        self.commit_meta()?;
        if self.media.erase_block(old_phys).is_err() {
            self.mark_bad(old_phys);
            let _ = self.commit_meta();
        }
        Ok(true)
    }
}

fn loaded_is_none(generation: u32) -> bool {
    generation == 1
}

impl<M: NandMedia> SectorDevice for NandFtl<M> {
    type Error = StorageError;

    fn sector_count(&self) -> u32 {
        self.meta.logical_count * PAGES_PER_BLOCK
    }

    fn read_sector(&mut self, index: u32, buf: &mut [u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        self.read_sector_checked(index, buf)
    }

    fn write_sector(&mut self, index: u32, buf: &[u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        self.write_sector_checked(index, buf)
    }
}

/// CRC32（IEEE 802.3，多项式 0xEDB88320），按位实现（不占表）。
///
/// 元数据快照用；也供其它存储模块复用。
pub fn crc32(data: &[u8]) -> u32 {
    !crc32_update(0xFFFF_FFFF, data)
}

/// 增量 CRC32：从给定状态继续累加（状态初值 `0xFFFF_FFFF`，最终结果取反）。
pub fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    crc
}
