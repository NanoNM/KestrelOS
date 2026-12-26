//! W25N01GV（Winbond 1 Gbit 串行 NAND）驱动 —— 真实器件版（2026-12-26）。
//!
//! # 器件事实（来自可核对的外部资料，不是猜的）
//!
//! | 项 | 值 | 依据 |
//! | --- | --- | --- |
//! | 容量 | 1 Gbit = 128 MiB | Linux `drivers/mtd/nand/spi/winbond.c` `W25N01GV` |
//! | 几何 | 页 2048 B + spare 64 B，64 页/块，1024 块，单 plane | 同上 `NAND_MEMORG(1, 2048, 64, 64, 1024, 20, 1, 1, 1)` |
//! | 片上 ECC | 每 512 B 需 1 bit，由芯片自己做（状态位报告结果） | 同上 `NAND_ECCREQ(1, 512)`；`SPINAND_ECCINFO(..., NULL)` |
//! | JEDEC ID | `0x9F` + 1 个 dummy 字节，随后 3 字节（Winbond `0xEF`，器件 `0xAA 0x21`） | 同上 `SPINAND_ID(READID_METHOD_OPCODE_DUMMY, 0xaa, 0x21)` |
//! | 命令字/地址宽度 | 见下方常量 | Linux `include/linux/mtd/spinand.h` 的 `SPI_MEM_OP(...)` 模板 |
//! | 寄存器 | 0xA0 块保护 / 0xB0 配置（bit4 ECC 使能、bit6 OTP）/ 0xC0 状态 | 同上 `REG_*` / `CFG_*` / `STATUS_*` |
//!
//! 命令序列（标准 SPI 模式 0、单线，与 Linux `spi-nand` 一致）：
//!
//! | 操作 | 命令字 | 地址 | 数据 |
//! | --- | --- | --- | --- |
//! | 复位 | `0xFF` | — | — |
//! | 写使能 / 写禁止 | `0x06` / `0x04` | — | — |
//! | 读 ID | `0x9F` | —（1 字节 dummy） | 读 3 字节 |
//! | 读寄存器（Get Features） | `0x0F` | 1 字节寄存器号 | 读 1 字节 |
//! | 写寄存器（Set Features） | `0x1F` | 1 字节寄存器号 | 写 1 字节 |
//! | 页读入 cache（Page Read） | `0x13` | 3 字节 row | — |
//! | 从 cache 读 | `0x03` | 2 字节列 | 之后 1 字节 dummy，再读数据 |
//! | 编程装载（Program Load） | `0x02` | 2 字节列（cache 先清成 0xFF） | 写数据 |
//! | 随机编程装载 | `0x84` | 2 字节列（不清 cache） | 写数据 |
//! | 编程执行（Program Execute） | `0x10` | 3 字节 row | — |
//! | 块擦除（Block Erase） | `0xD8` | 3 字节 row | — |
//!
//! `row = block * 64 + page`（单 plane 时就是整颗芯片的页号，16 位，装进 24 位地址的低 16 位）。
//!
//! # 如实限制
//!
//! - **只做标准单线 SPI**：没有 Quad/Dual 装载/读取、没有连续读（0x0B 4 dummy）、没有 OTP、
//!   没有块保护锁（0xA0 只读不写）。
//! - **坏块标记偏移未逐字节核对原始 PDF**：这里按常见约定用「块首页 spare 的第 0 字节 ≠ 0xFF」判断
//!   （Linux 的 `w25m02gv_ooblayout` 把 spare 每 16 字节组的第 0..2 字节标为 ECC 状态保留区、
//!   第 2..8 字节为可用区），因此 [`W25n01gv::is_bad_block`] 只应作为**提示**，不要据此直接丢弃块。
//! - 时序参数（tRST/tPROG/tBERS）没有从 PDF 抄：轮询用 `DelayNs` 1 ms 粒度，超时上限写死
//!   （页读 50 ms / 编程 100 ms / 擦除 1 s），够用但不精确。
//! - 只支持「一次整页编程」：`program_page` 的 `data` 必须是整页或由调用方补齐；不做读-改-写。
//! - **spare 免费区只有每组 6 字节**：片上 ECC 打开后，spare 每 16 字节组的第 0..2 字节由芯片写
//!   ECC 状态、第 8..16 字节由芯片写校验码（Linux `w25m02gv_ooblayout`：free = 每组 offset 2、
//!   长度 6）。调用方只能写这 4 组 × 6 字节；**不要**把元数据写在 spare 末尾
//!   （2026-12-26 实测：写在末尾 4 字节，读回是 00 00 00 00，被 ECC 区覆盖）。
//! - 器件 ECC 的 4 个扇区状态位（spare 每 16 字节组第 0 字节）没有解码，只用页级状态位
//!   （0xC0 的 bit5:4）判定 Clean/Corrected/Uncorrectable。

use embedded_hal::delay::DelayNs;
use embedded_hal::spi::{Operation, SpiDevice};

/// 页内数据字节数。
pub const PAGE_SIZE: usize = 2048;
/// 页的 spare（OOB）字节数。
pub const SPARE_SIZE: usize = 64;
/// 每块页数。
pub const PAGES_PER_BLOCK: u32 = 64;
/// 块数量。
pub const BLOCK_COUNT: u32 = 1024;
/// 单块数据字节数（128 KiB）。
pub const BLOCK_SIZE: usize = PAGE_SIZE * PAGES_PER_BLOCK as usize;
/// 整片数据字节数（128 MiB）。
pub const CAPACITY: usize = BLOCK_SIZE * BLOCK_COUNT as usize;

const CMD_RESET: u8 = 0xFF;
const CMD_WRITE_ENABLE: u8 = 0x06;
const CMD_READ_ID: u8 = 0x9F;
const CMD_GET_FEATURE: u8 = 0x0F;
const CMD_SET_FEATURE: u8 = 0x1F;
const CMD_BLOCK_ERASE: u8 = 0xD8;
const CMD_PAGE_READ: u8 = 0x13;
const CMD_READ_FROM_CACHE: u8 = 0x03;
const CMD_PROGRAM_LOAD: u8 = 0x02;
const CMD_PROGRAM_LOAD_RANDOM: u8 = 0x84;
const CMD_PROGRAM_EXECUTE: u8 = 0x10;

/// 配置寄存器（feature address 0xB0）。
pub const REG_CONFIG: u8 = 0xB0;
/// 状态寄存器（feature address 0xC0）。
pub const REG_STATUS: u8 = 0xC0;
/// 配置寄存器 bit4：片上 ECC 使能。
pub const CFG_ECC_ENABLE: u8 = 1 << 4;
/// 配置寄存器 bit6：OTP 区使能（正常用不到，初始化时清掉）。
pub const CFG_OTP_ENABLE: u8 = 1 << 6;

const STATUS_BUSY: u8 = 1 << 0;
const STATUS_WEL: u8 = 1 << 1;
const STATUS_ERASE_FAIL: u8 = 1 << 2;
const STATUS_PROGRAM_FAIL: u8 = 1 << 3;
const STATUS_ECC_MASK: u8 = 0b11 << 4;

/// 驱动错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NandError {
    /// SPI 总线/片选/延时出错。
    Bus,
    /// 等 BUSY 清零超时。
    Timeout,
    /// row（块/页号）越界。
    OutOfRange,
    /// 寄存器/数据长度非法。
    InvalidArgument,
    /// 编程后状态寄存器报 P_FAIL。
    ProgramFail,
    /// 擦除后状态寄存器报 E_FAIL。
    EraseFail,
    /// 页读后状态寄存器报 ECC 不可纠正。
    EccUncorrectable,
}

/// 一次页读的 ECC 结果（芯片片上 ECC 状态位，页级）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EccStatus {
    /// 0 位翻转。
    Clean,
    /// 有翻转但已被片上 ECC 纠正。
    Corrected,
    /// 翻转过多，数据不可信。
    Uncorrectable,
}

/// W25N01GV 驱动。`D` 是 SPI 设备（带软件片选的 `SpiDevice<u8>`），`L` 是阻塞延时。
pub struct W25n01gv<D, L> {
    dev: D,
    delay: L,
    last_status: u8,
}

impl<D, L> W25n01gv<D, L>
where
    D: SpiDevice<u8>,
    L: DelayNs,
{
    /// 绑定一块 SPI 设备与一个延时器（不做任何 I/O；先调 [`Self::init`]）。
    pub fn new(dev: D, delay: L) -> Self {
        Self {
            dev,
            delay,
            last_status: 0,
        }
    }

    /// 取回底层 SPI 设备（诊断/复用）。
    pub fn into_device(self) -> (D, L) {
        (self.dev, self.delay)
    }

    /// 最近一次读到的状态寄存器值。
    pub fn last_status(&self) -> u8 {
        self.last_status
    }

    /// 初始化：复位 → 读 ID → 打开片上 ECC → 回读配置。返回 JEDEC ID 3 字节。
    pub fn init(&mut self) -> Result<[u8; 3], NandError> {
        self.reset()?;
        let id = self.read_id()?;
        // 片上 ECC 打开（Linux 也是这么做的：把 CFG 的 bit4 置上、bit6 清掉）。
        let cfg = self.read_register(REG_CONFIG)?;
        let want = (cfg | CFG_ECC_ENABLE) & !CFG_OTP_ENABLE;
        if want != cfg {
            self.write_register(REG_CONFIG, want)?;
        }
        let _ = self.read_register(REG_CONFIG)?;
        Ok(id)
    }

    /// 软复位。
    pub fn reset(&mut self) -> Result<(), NandError> {
        self.tx(&[CMD_RESET])?;
        // tRST 上限 100 µs（Winbond 手册级别），给 300 µs 余量。
        self.delay.delay_us(300);
        let _ = self.wait_ready(10)?;
        Ok(())
    }

    /// 读 JEDEC ID（`0x9F` + 1 字节 dummy → 3 字节）。
    pub fn read_id(&mut self) -> Result<[u8; 3], NandError> {
        let cmd = [CMD_READ_ID, 0x00];
        let mut id = [0u8; 3];
        self.dev
            .transaction(&mut [Operation::Write(&cmd), Operation::Read(&mut id)])
            .map_err(|_| NandError::Bus)?;
        Ok(id)
    }

    /// 读功能寄存器（Get Features）。
    pub fn read_register(&mut self, reg: u8) -> Result<u8, NandError> {
        let cmd = [CMD_GET_FEATURE, reg];
        let mut val = [0u8; 1];
        self.dev
            .transaction(&mut [Operation::Write(&cmd), Operation::Read(&mut val)])
            .map_err(|_| NandError::Bus)?;
        Ok(val[0])
    }

    /// 写功能寄存器（Set Features）。
    pub fn write_register(&mut self, reg: u8, value: u8) -> Result<(), NandError> {
        self.tx(&[CMD_SET_FEATURE, reg, value])
    }

    /// 读状态寄存器（0xC0）并记进 `last_status`。
    pub fn status(&mut self) -> Result<u8, NandError> {
        let s = self.read_register(REG_STATUS)?;
        self.last_status = s;
        Ok(s)
    }

    /// 等 BUSY 清零；超时返回 [`NandError::Timeout`]。返回最后一次状态值。
    pub fn wait_ready(&mut self, timeout_ms: u32) -> Result<u8, NandError> {
        let mut waited = 0u32;
        loop {
            let s = self.status()?;
            if s & STATUS_BUSY == 0 {
                return Ok(s);
            }
            if waited >= timeout_ms {
                return Err(NandError::Timeout);
            }
            self.delay.delay_ms(1);
            waited += 1;
        }
    }

    /// 发送一串字节（一次片选内）。
    fn tx(&mut self, bytes: &[u8]) -> Result<(), NandError> {
        self.dev.write(bytes).map_err(|_| NandError::Bus)
    }

    /// 发出写使能并确认状态里的 WEL 置位。
    fn write_enable(&mut self) -> Result<(), NandError> {
        self.tx(&[CMD_WRITE_ENABLE])?;
        let s = self.status()?;
        if s & STATUS_WEL == 0 {
            return Err(NandError::Bus);
        }
        Ok(())
    }

    /// 擦除一个块（0xD8，3 字节 row）。
    pub fn erase_block(&mut self, block: u32) -> Result<(), NandError> {
        if block >= BLOCK_COUNT {
            return Err(NandError::OutOfRange);
        }
        let row = block * PAGES_PER_BLOCK;
        self.write_enable()?;
        self.tx(&[
            CMD_BLOCK_ERASE,
            (row >> 16) as u8,
            (row >> 8) as u8,
            row as u8,
        ])?;
        let s = self.wait_ready(1000)?;
        if s & STATUS_ERASE_FAIL != 0 {
            return Err(NandError::EraseFail);
        }
        Ok(())
    }

    /// 整页读：`0x13` 把页读进 cache，再 `0x03` 从 cache 读出数据与 spare。
    ///
    /// `data` 长度 ≤ [`PAGE_SIZE`]、`spare` 长度 ≤ [`SPARE_SIZE`]（超出会被截断到列长）。
    pub fn read_page(
        &mut self,
        row: u32,
        data: &mut [u8],
        spare: &mut [u8],
    ) -> Result<EccStatus, NandError> {
        if row >= BLOCK_COUNT * PAGES_PER_BLOCK {
            return Err(NandError::OutOfRange);
        }
        let cmd = [
            CMD_PAGE_READ,
            (row >> 16) as u8,
            (row >> 8) as u8,
            row as u8,
        ];
        self.tx(&cmd)?;
        let s = self.wait_ready(50)?;
        let ecc = match (s & STATUS_ECC_MASK) >> 4 {
            0 => EccStatus::Clean,
            1 => EccStatus::Corrected,
            _ => EccStatus::Uncorrectable,
        };
        if !data.is_empty() {
            self.read_cache(0, data)?;
        }
        if !spare.is_empty() {
            self.read_cache(PAGE_SIZE as u16, spare)?;
        }
        if ecc == EccStatus::Uncorrectable {
            return Err(NandError::EccUncorrectable);
        }
        Ok(ecc)
    }

    /// 从 cache 的 `column` 起读出数据（`0x03` + 2 字节列 + 1 字节 dummy）。
    fn read_cache(&mut self, column: u16, buf: &mut [u8]) -> Result<(), NandError> {
        let cmd = [
            CMD_READ_FROM_CACHE,
            (column >> 8) as u8,
            column as u8,
            0x00,
        ];
        self.dev
            .transaction(&mut [Operation::Write(&cmd), Operation::Read(buf)])
            .map_err(|_| NandError::Bus)
    }

    /// 整页编程：`0x02` 装载数据（cache 先清 0xFF）→ `0x84` 装载 spare → `0x10` 执行。
    ///
    /// 目标页必须是已擦除的（芯片不会自动擦）。
    pub fn program_page(
        &mut self,
        row: u32,
        data: &[u8],
        spare: &[u8],
    ) -> Result<(), NandError> {
        if row >= BLOCK_COUNT * PAGES_PER_BLOCK {
            return Err(NandError::OutOfRange);
        }
        if data.len() > PAGE_SIZE || spare.len() > SPARE_SIZE {
            return Err(NandError::InvalidArgument);
        }
        self.write_enable()?;
        if !data.is_empty() {
            let cmd = [CMD_PROGRAM_LOAD, 0x00, 0x00];
            self.dev
                .transaction(&mut [
                    Operation::Write(&cmd),
                    Operation::Write(data),
                ])
                .map_err(|_| NandError::Bus)?;
        }
        if !spare.is_empty() {
            let cmd = [
                CMD_PROGRAM_LOAD_RANDOM,
                (PAGE_SIZE >> 8) as u8,
                PAGE_SIZE as u8,
            ];
            self.dev
                .transaction(&mut [
                    Operation::Write(&cmd),
                    Operation::Write(spare),
                ])
                .map_err(|_| NandError::Bus)?;
        }
        self.tx(&[
            CMD_PROGRAM_EXECUTE,
            (row >> 16) as u8,
            (row >> 8) as u8,
            row as u8,
        ])?;
        let s = self.wait_ready(100)?;
        if s & STATUS_PROGRAM_FAIL != 0 {
            return Err(NandError::ProgramFail);
        }
        Ok(())
    }

    /// 读块首页的 spare，按「第 0 字节 ≠ 0xFF 即坏块」给出坏块提示。
    ///
    /// **注意**：标记偏移没有对照原始手册逐字节核对（见模块文档的「如实限制」），
    /// 返回值只作提示，不要据此直接判死一个块。
    pub fn is_bad_block(&mut self, block: u32) -> bool {
        if block >= BLOCK_COUNT {
            return false;
        }
        let row = block * PAGES_PER_BLOCK;
        let mut data = [0u8; 1];
        let mut spare = [0u8; SPARE_SIZE];
        match self.read_page(row, &mut data, &mut spare) {
            Ok(_) => spare[0] != 0xFF,
            Err(_) => true,
        }
    }
}
