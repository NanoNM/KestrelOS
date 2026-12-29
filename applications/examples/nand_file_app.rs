//! W25N01GV（SPI NAND）实机读写演示：复位 → 读 ID → 开片上 ECC → 擦块 → 写「文件记录」→ 读回校验。
//!
//! 接线（用户 2026-12-26 确认的板级资源）：
//! `FLASH_CS = PA15`、`SPI_SDO (MOSI) = PB2`、`SPI_SDI (MISO) = PC11`、`SPI_SCK = PC10`（SPI3）。
//! 四个引脚在 H743 数据手册复用表里：SCK=AF6、MISO=AF6、**PB2(MOSI)=AF7**、PA15 作普通 GPIO 片选
//! （`platform/stm32h743/pinmux.rs::af_for_spi` 已按引脚区分）。
//!
//! 驱动：`crate::storage::spi_nand`（`storage-nand` feature）。
//!
//! # 这里的「文件」是什么
//!
//! **不是通用文件系统**，是一条自描述的单文件记录：页 0 = 头部（magic + 文件名 + 长度 + CRC32）
//! 紧跟正文，整页 2048 B 编程；读回时校验 magic/长度/CRC32 并打印正文。真正的文件系统
//! （VFS + LittleFS/FAT32）需要先把 `storage::nand` 的 FTL 做成几何可参数化（现在写死
//! 512 B 页 / 32 页每块，而 W25N01GV 是 2048+64 B 页 / 64 页每块），这不在本次演示范围内。
//!
//! 判定口径：RTT 日志里出现 `[nand] RESULT: PASS` 才算通过；失败会打印具体哪一步错。

use super::DeviceSlot;
use crate::board::Spi3Resource;
use crate::hal::stm32h743::DwtDelay;
use crate::storage::nand::crc32;
use crate::storage::spi_nand::{
    EccStatus, NandError, W25n01gv, CFG_ECC_ENABLE, PAGE_SIZE, REG_CONFIG, REG_STATUS, SPARE_SIZE,
};
use crate::tasks::*;

/// SPI3 资源的一次性交接槽。
static SPI_SLOT: DeviceSlot<Spi3Resource> = DeviceSlot::new();

/// 优先尝试的块（从块 0 起找第一个「坏块提示通过」的块）。
const PREFERRED_BLOCK: u32 = 0;
const MAX_BLOCK_SCAN: u32 = 16;
/// 文件记录头部长度。
const HEADER_LEN: usize = 8 + 16 + 4 + 4;
/// 本次只用页的前 512 字节（任务栈 4 KiB 放不下整页缓冲；`read_page`/`program_page`
/// 支持只操作页的前 N 字节——编程时芯片先把 cache 清成 0xFF，不会留脏数据）。
const USED: usize = 512;
/// 演示正文。
const PAYLOAD: &[u8] = b"KestrelOS on W25N01GV: hello from SPI3 (PC10/PC11/PB2, CS=PA15)";

/// 启动任务（由 `applications/mod.rs` 在 `app-nand` feature 下调用）。
pub fn start(spi3: Spi3Resource) -> bool {
    if !SPI_SLOT.put(spi3) {
        crate::kprintln!("[nand] SPI3 资源槽重复分配");
        return false;
    }
    task_create(nand_task, "nand", 1024, core::ptr::null_mut(), 2)
}

#[unsafe(no_mangle)]
extern "C" fn nand_task(_param: *mut u8) -> ! {
    let Some(spi3) = SPI_SLOT.take() else {
        crate::kprintln!("[nand] SPI3 资源未分配");
        idle()
    };
    let dev = match spi3.into_device_default() {
        Ok(d) => d,
        Err(e) => {
            crate::kprintln!("[nand] SPI3 初始化失败: {:?}", e);
            idle()
        }
    };
    let mut nand = W25n01gv::new(dev, DwtDelay);
    if let Err(e) = run_demo(&mut nand) {
        crate::kprintln!("[nand] RESULT: FAIL（{:?}）", e);
    }
    idle()
}

fn idle() -> ! {
    loop {
        delay_ms(1_000);
    }
}

/// 实际流程：ID → 配置/状态 → 找块 → 擦 → 写文件记录 → 读回校验。
fn run_demo<D, L>(nand: &mut W25n01gv<D, L>) -> Result<(), NandError>
where
    D: embedded_hal::spi::SpiDevice<u8>,
    L: embedded_hal::delay::DelayNs,
{
    // 1) 复位 + ID + 打开片上 ECC。
    match nand.reset() {
        Ok(()) => crate::kprintln!("[nand] 软复位 OK"),
        Err(e) => {
            crate::kprintln!("[nand] 软复位失败: {:?}", e);
            return Err(e);
        }
    }
    let id = nand.read_id()?;
    crate::kprintln!(
        "[nand] JEDEC ID = {:02X} {:02X} {:02X}（期望 EF AA 21 = Winbond W25N01GV）",
        id[0],
        id[1],
        id[2]
    );
    if id[0] != 0xEF || id[1] != 0xAA {
        crate::kprintln!("[nand] ID 不符：SPI3 接线/片选/模式有问题");
        return Err(NandError::Bus);
    }
    let cfg = nand.read_register(REG_CONFIG)?;
    let st = nand.status()?;
    crate::kprintln!(
        "[nand] 配置寄存器 0xB0 = {:02X}（bit4 ECC 使能={}）, 状态 0xC0 = {:02X}",
        cfg,
        (cfg >> 4) & 1,
        st
    );
    if (cfg & CFG_ECC_ENABLE) == 0 {
        nand.write_register(REG_CONFIG, cfg | CFG_ECC_ENABLE)?;
        let cfg2 = nand.read_register(REG_CONFIG)?;
        crate::kprintln!("[nand] 打开片上 ECC 后 0xB0 = {:02X}", cfg2);
    }

    // 2) 找一个可用块（坏块标记按「页 0 spare[0] != FF」提示，只作提示）。
    let mut block = PREFERRED_BLOCK;
    while block < MAX_BLOCK_SCAN && nand.is_bad_block(block) {
        block += 1;
    }
    if block >= MAX_BLOCK_SCAN {
        crate::kprintln!("[nand] 前 {} 个块全部提示坏块，放弃", MAX_BLOCK_SCAN);
        return Err(NandError::Bus);
    }
    crate::kprintln!("[nand] 使用块 {}（页 {})", block, block * 64);

    // 3) 擦块。
    nand.erase_block(block)?;
    crate::kprintln!(
        "[nand] 擦除块 {} 完成，擦后状态 0xC0 = {:02X}",
        block,
        nand.last_status()
    );

    // 4) 编程「文件记录」到该块页 0。
    let mut page = [0xFFu8; USED];
    let name = b"hello.txt";
    page[0..8].copy_from_slice(b"KFILE1\0\0");
    page[8..8 + name.len()].copy_from_slice(name);
    page[24..28].copy_from_slice(&(PAYLOAD.len() as u32).to_le_bytes());
    let want_crc = crc32(PAYLOAD);
    page[28..32].copy_from_slice(&want_crc.to_le_bytes());
    page[HEADER_LEN..HEADER_LEN + PAYLOAD.len()].copy_from_slice(PAYLOAD);
    let mut spare = [0xFFu8; SPARE_SIZE];
    // 写一个「已用」标记到 spare 的**可用区**：片上 ECC 打开后，spare 每 16 字节组的
    // 第 0..2 字节是芯片写的 ECC 状态、第 8..16 字节是芯片写的 ECC 校验码
    // （Linux `w25m02gv_ooblayout`：free = 每组 offset 2 长度 6）。
    // 所以标记放在第 0 组第 2..6 字节（实测放在最后 4 字节会被 ECC 区吃掉，读回 00）。
    spare[2..6].copy_from_slice(b"KF10");
    nand.program_page(block * 64, &page, &spare)?;
    crate::kprintln!(
        "[nand] 写入文件记录完成（页 {}），编程后状态 0xC0 = {:02X}",
        block * 64,
        nand.last_status()
    );

    // 5) 读回并校验。
    let mut back = [0u8; USED];
    let mut back_spare = [0u8; SPARE_SIZE];
    let ecc = nand.read_page(block * 64, &mut back, &mut back_spare)?;
    crate::kprintln!("[nand] 读回页 {}，ECC 状态 = {:?}", block * 64, ecc);
    if &back[0..8] != b"KFILE1\0\0" {
        crate::kprintln!("[nand] 文件头 magic 不符: {:02X?}", &back[0..8]);
        return Err(NandError::Bus);
    }
    let len = u32::from_le_bytes([back[24], back[25], back[26], back[27]]) as usize;
    let got_crc = u32::from_le_bytes([back[28], back[29], back[30], back[31]]);
    if len != PAYLOAD.len() {
        crate::kprintln!("[nand] 长度不符: 期望 {} 读到 {}", PAYLOAD.len(), len);
        return Err(NandError::Bus);
    }
    let body = &back[HEADER_LEN..HEADER_LEN + len];
    let crc_ok = got_crc == want_crc && crc32(body) == want_crc;
    // 名字是定长 16 字节区，尾部用 0xFF 填充，这里截到第一个 0xFF/0x00。
    let name_raw = &back[8..24];
    let name_end = name_raw
        .iter()
        .position(|&b| b == 0xFF || b == 0x00)
        .unwrap_or(name_raw.len());
    let name_str = core::str::from_utf8(&name_raw[..name_end]).unwrap_or("?");
    let body_str = core::str::from_utf8(body).unwrap_or("<非 UTF-8>");
    crate::kprintln!(
        "[nand] 读到文件: 名字={:?} 长度={} CRC32={:08X}（期望 {:08X}）",
        name_str,
        len,
        got_crc,
        want_crc
    );
    crate::kprintln!("[nand] 文件内容: {}", body_str);
    crate::kprintln!(
        "[nand] spare 标记区 [2..6] = {:02X?}（期望 \"KF10\"），ECC 判定 = {:?}",
        &back_spare[2..6],
        ecc
    );
    if !crc_ok || body != PAYLOAD {
        crate::kprintln!("[nand] 数据校验失败");
        return Err(NandError::Bus);
    }
    if ecc != EccStatus::Clean && ecc != EccStatus::Corrected {
        return Err(NandError::EccUncorrectable);
    }
    crate::kprintln!("[nand] RESULT: PASS");
    Ok(())
}
