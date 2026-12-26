//! 参数存储（任务书 §三；M13 参数存储的落地方式）。
//!
//! # 设计
//!
//! - 用 `postcard` + `serde` 做 `no_std`、无堆的序列化（任务书点名的两个组件）；
//! - 双槽（slot 0 / slot 1）轮流写，每槽一个 4 KiB 擦除块：**掉电时至少有一槽完整**；
//! - 每槽 32 字节头（魔数 16 + 版本 4 + 长度 4 + CRC32 4 + 保留 4），所有写入按 16 字节
//!   对齐（与 SPI NOR 的 `WRITE_SIZE = 16` 兼容，不依赖"字节写"能力）；
//! - 写入顺序：body → 描述符 → 魔数。**魔数最后写**，所以"魔数可见"意味着 body 与 CRC
//!   已落盘；任意时刻掉电，另一槽仍是上一份完整参数；
//! - 挂载时选"魔数/CRC 均通过且版本号最大"的槽。
//!
//! # 适用与限制
//!
//! - 参数序列化后上限 [`PARAM_MAX`]（512 字节），超出返回 [`StorageError::OutOfRange`]；
//! - 依赖设备的擦除块 ≥ [`SLOT_SIZE`]（4 KiB）；
//! - **未在实体 NOR 上验证**（任务书修订版不要求上电验证）；用 [`super::ram::RamNor`] 测试。

use super::StorageError;
use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};
use serde::de::DeserializeOwned;
use serde::Serialize;

/// 单个槽的大小（= 一个擦除块）。
pub const SLOT_SIZE: u32 = 4096;
/// 头部长度（16 字节对齐）。
const HEADER: usize = 32;
/// 魔数（16 字节，前 8 字节有效）。
const MAGIC: [u8; 16] = *b"KPARAM01\0\0\0\0\0\0\0\0";
/// 参数负载上限。
pub const PARAM_MAX: usize = 512;
/// 写入对齐粒度（与 SPI NOR 的 WRITE_SIZE 一致）。
const ALIGN: usize = 16;

/// 槽头。
#[derive(Clone, Copy, PartialEq, Eq)]
struct SlotHeader {
    version: u32,
    length: u32,
    crc: u32,
}

fn align_up(value: usize, align: usize) -> usize {
    value.div_ceil(align) * align
}

/// 校验一个槽的字节内容，返回头信息。
fn valid_slot(bytes: &[u8]) -> Option<SlotHeader> {
    if bytes.len() < HEADER + PARAM_MAX || bytes[..16] != MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(bytes[16..20].try_into().ok()?);
    let length = u32::from_le_bytes(bytes[20..24].try_into().ok()?);
    let crc = u32::from_le_bytes(bytes[24..28].try_into().ok()?);
    if length as usize > PARAM_MAX {
        return None;
    }
    if super::nand::crc32(&bytes[HEADER..HEADER + length as usize]) != crc {
        return None;
    }
    Some(SlotHeader {
        version,
        length,
        crc,
    })
}

/// 参数存储：在 NOR 设备的两个 4 KiB 槽上保存一个 `T`。
pub struct ParamStore<D: ReadNorFlash + NorFlash> {
    dev: D,
    /// 当前活跃槽（0 或 1）；无有效槽时为 `None`。
    active: Option<u8>,
    version: u32,
}

impl<D: ReadNorFlash + NorFlash> ParamStore<D> {
    /// 挂载：扫描两个槽，选出最新有效的一份。
    pub fn new(mut dev: D) -> Self {
        let mut active = None;
        let mut version = 0u32;
        for slot in 0u8..2 {
            let offset = u32::from(slot) * SLOT_SIZE;
            let mut bytes = [0u8; HEADER + PARAM_MAX];
            if ReadNorFlash::read(&mut dev, offset, &mut bytes).is_err() {
                continue;
            }
            if let Some(header) = valid_slot(&bytes) {
                if active.is_none() || header.version > version {
                    active = Some(slot);
                    version = header.version;
                }
            }
        }
        Self {
            dev,
            active,
            version,
        }
    }

    /// 读回参数；没有有效槽返回 [`StorageError::NotFound`]。
    pub fn load<T: DeserializeOwned>(&mut self) -> Result<T, StorageError> {
        let Some(slot) = self.active else {
            return Err(StorageError::NotFound);
        };
        let offset = u32::from(slot) * SLOT_SIZE;
        let mut bytes = [0u8; HEADER + PARAM_MAX];
        ReadNorFlash::read(&mut self.dev, offset, &mut bytes).map_err(|_| StorageError::Io(1))?;
        let header = valid_slot(&bytes).ok_or(StorageError::Corrupt)?;
        postcard::from_bytes(&bytes[HEADER..HEADER + header.length as usize])
            .map_err(|_| StorageError::Corrupt)
    }

    /// 保存参数：写到**另一槽**（旧槽保持有效，直到新槽写完），再切换活跃槽。
    pub fn save<T: Serialize>(&mut self, value: &T) -> Result<(), StorageError> {
        // 先序列化到栈上缓冲（不分配）。
        let mut body = [0u8; PARAM_MAX];
        let used = {
            let bytes = postcard::to_slice(value, &mut body).map_err(|_| StorageError::OutOfRange)?;
            bytes.len()
        };
        let crc = super::nand::crc32(&body[..used]);
        let next_version = self.version.wrapping_add(1).max(1);
        let target = match self.active {
            Some(0) => 1u8,
            _ => 0u8,
        };
        let offset = u32::from(target) * SLOT_SIZE;
        NorFlash::erase(
            &mut self.dev,
            offset,
            offset + SLOT_SIZE,
        )
        .map_err(|_| StorageError::Io(2))?;

        // 1) body（按 16 字节对齐写入，尾部补 0xFF）。
        let padded = align_up(used, ALIGN);
        let mut write_buf = [0xFFu8; PARAM_MAX + ALIGN];
        write_buf[..used].copy_from_slice(&body[..used]);
        for i in 0..padded {
            if i >= used {
                write_buf[i] = 0xFF;
            }
        }
        // 一次写入整个对齐后的 body（NOR 允许一次写多字节）。
        NorFlash::write(
            &mut self.dev,
            offset + HEADER as u32,
            &write_buf[..padded],
        )
        .map_err(|_| StorageError::Io(3))?;

        // 2) 描述符：版本/长度/CRC（16 字节，位于 HEADER-16..HEADER）。
        let mut desc = [0xFFu8; 16];
        desc[..4].copy_from_slice(&next_version.to_le_bytes());
        desc[4..8].copy_from_slice(&(used as u32).to_le_bytes());
        desc[8..12].copy_from_slice(&crc.to_le_bytes());
        NorFlash::write(&mut self.dev, offset + 16, &desc).map_err(|_| StorageError::Io(4))?;

        // 3) 魔数（提交点，最后写）。
        NorFlash::write(&mut self.dev, offset, &MAGIC).map_err(|_| StorageError::Io(5))?;

        self.active = Some(target);
        self.version = next_version;
        Ok(())
    }

    /// 当前活跃槽版本号（0 = 无有效槽）。
    pub fn version(&self) -> u32 {
        self.version
    }

    /// 当前活跃槽编号（0/1）。
    pub fn active_slot(&self) -> Option<u8> {
        self.active
    }

    /// 取回底层设备（诊断/重挂载用）。
    pub fn device(&mut self) -> &mut D {
        &mut self.dev
    }
}
