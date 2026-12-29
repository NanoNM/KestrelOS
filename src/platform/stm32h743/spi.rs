//! STM32H743 SPI（SPI v2：`CR1/CR2/CFG1/CFG2/IER/SR/IFCR/TXDR/RXDR`）—— 主机轮询实现。
//!
//! 2026-12-26 新增（H7 全层级完善阶段）。**未实机验证**（板上没有接 SPI 器件）。
//!
//! # 硬件事实（RM0433 §50；偏移/位域核对自 ST CMSIS `stm32h743xx.h`）
//!
//! | 实例 | 基址 | 内核时钟选择 | RCC 使能 |
//! | --- | --- | --- | --- |
//! | SPI1 | 0x4001_3000 | `D2CCIP1R.SPI123SEL`（bit14:12；0=PLL1Q、1=PLL2P、2=PLL3P、3=外部、4=CLKP/per_ck） | APB2ENR bit12 |
//! | SPI2 | 0x4000_3800 | 同上 | APB1LENR bit14 |
//! | SPI3 | 0x4000_3C00 | 同上 | APB1LENR bit15 |
//! | SPI4 | 0x4001_3400 | `D2CCIP1R.SPI45SEL`（bit18:16；0=PCLK2、1=PLL2Q、2=PLL3Q、3=HSI、4=CSI、5=HSE） | APB2ENR bit13 |
//! | SPI5 | 0x4001_5000 | 同上 | APB2ENR bit20 |
//! | SPI6 | 0x5802_1400 | `D3CCIPR.SPI6SEL`（**未建模**） | APB4ENR bit5 |
//!
//! 寄存器：CR1 +0x00、CR2 +0x04、CFG1 +0x08、CFG2 +0x0C、IER +0x10、SR +0x14、
//! IFCR +0x18、TXDR +0x20、RXDR +0x30（注意 TXDR/RXDR **不是** +0x0C/+0x10，那是 F4 的 DR）。
//!
//! # 内核时钟策略（不猜频率）
//!
//! - **SPI1/2/3**：显式把 `SPI123SEL` 写为 `4`（**per_ck**），per_ck 由 `D1CCIPR.CKPERSEL`
//!   （bit29:28）决定，运行时读回换算（0=HSI 64 MHz、1=CSI 4 MHz、2=HSE 8 MHz、3=关闭）。
//!   选这条路径是因为 SPI123 的选项里**没有 PCLK**（复位默认是 PLL1Q，本仓库时钟树不建模
//!   PLL1Q，因此不假装知道它的频率）。
//! - **SPI4/5**：显式写 `SPI45SEL = 0`（**PCLK2**），由 `clock::info().pclk2_hz` 给出。
//! - **SPI6**：`D3CCIPR.SPI6SEL` 未建模 → `init()` 返回 [`SpiError::KernelClock`]（明确拒绝，
//!   不猜）。
//!
//! # 范围（如实）
//!
//! - 只做**主机、全双工、轮询**：`init` 写 CFG1/CFG2 后置 `SPE`，传输用
//!   `CR2.TSIZE=n` + `CR1.CSTART=1` + 逐帧 `SR.TXP`/`SR.RXP` 轮询 + `SR.EOT` 收尾并清
//!   `IFCR.EOTC`。
//! - **没有**中断（`IER=0`）、**没有** DMA（`CFG1.RXDMAEN/TXDMAEN=0`）、**没有** CRC、
//!   **没有** TI/I2S 模式、**没有**内部回环（v2 无 loopback 位）、**没有**硬件 NSS 输出
//!   （`SSM=1`、`SSOE=0`：片选由软件用普通 GPIO 控制，见 `hal::spi::CsSpiDevice`）。
//! - 数据位宽支持 8 位与 16 位；`div_log2` 是内核时钟的 2 的幂分频（最小 /2）。

use core::ptr::{read_volatile, write_volatile};

use crate::platform::Pin;

use super::{clock, gpio, pinmux, rcc};

// ---- 实例 ------------------------------------------------------------------

const SPI1_BASE: u32 = 0x4001_3000;
const SPI2_BASE: u32 = 0x4000_3800;
const SPI3_BASE: u32 = 0x4000_3C00;
const SPI4_BASE: u32 = 0x4001_3400;
const SPI5_BASE: u32 = 0x4001_5000;
const SPI6_BASE: u32 = 0x5802_1400;

/// SPI 实例（SPI1..SPI6）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Instance {
    Spi1,
    Spi2,
    Spi3,
    Spi4,
    Spi5,
    Spi6,
}

impl Instance {
    /// 寄存器基址。
    pub fn base(self) -> u32 {
        match self {
            Instance::Spi1 => SPI1_BASE,
            Instance::Spi2 => SPI2_BASE,
            Instance::Spi3 => SPI3_BASE,
            Instance::Spi4 => SPI4_BASE,
            Instance::Spi5 => SPI5_BASE,
            Instance::Spi6 => SPI6_BASE,
        }
    }

    /// 序号 1..=6。
    pub fn index(self) -> u8 {
        match self {
            Instance::Spi1 => 1,
            Instance::Spi2 => 2,
            Instance::Spi3 => 3,
            Instance::Spi4 => 4,
            Instance::Spi5 => 5,
            Instance::Spi6 => 6,
        }
    }

    fn peripheral(self) -> rcc::Peripheral {
        match self {
            Instance::Spi1 => rcc::Peripheral::Spi1,
            Instance::Spi2 => rcc::Peripheral::Spi2,
            Instance::Spi3 => rcc::Peripheral::Spi3,
            Instance::Spi4 => rcc::Peripheral::Spi4,
            Instance::Spi5 => rcc::Peripheral::Spi5,
            Instance::Spi6 => rcc::Peripheral::Spi6,
        }
    }

    fn pinmux(self) -> pinmux::Spi {
        match self {
            Instance::Spi1 => pinmux::Spi::Spi1,
            Instance::Spi2 => pinmux::Spi::Spi2,
            Instance::Spi3 => pinmux::Spi::Spi3,
            Instance::Spi4 => pinmux::Spi::Spi4,
            Instance::Spi5 => pinmux::Spi::Spi5,
            Instance::Spi6 => pinmux::Spi::Spi6,
        }
    }
}

// ---- 寄存器偏移与位域（SPI v2） ---------------------------------------------

const CR1: u32 = 0x00;
const CR2: u32 = 0x04;
const CFG1: u32 = 0x08;
const CFG2: u32 = 0x0C;
const SR: u32 = 0x14;
const IFCR: u32 = 0x18;
const TXDR: u32 = 0x20;
const RXDR: u32 = 0x30;

/// `CR1.SPE`（bit0）：SPI 使能。
const CR1_SPE: u32 = 1 << 0;
/// `CR1.SSI`：软件 NSS 模式下作为「内部 NSS 输入电平」。**必须为 1**（主模式）。
/// 实机证据：2026-12-26 首次接 W25N01GV 时读回 `CR1=0`、`CFG2` 里的 `MASTER` 位丢失 ——
/// 因为 `SSM=1` 且 `SSI=0` 等效于 NSS 被拉低，主模式被硬件自动清掉（MODF 行为），
/// 于是随后的每个字节都等 `TXP/RXP` 超时。加上 `SSI=1` 后 SPI3 正常收发。
const CR1_SSI: u32 = 1 << 12;
/// `CR1.CSTART`（bit9）：主机传输开始。
const CR1_CSTART: u32 = 1 << 9;

/// `CR2.TSIZE`（bits 15:0）：本次传输的数据帧数。
const CR2_TSIZE_MASK: u32 = 0xFFFF;

/// `CFG1.DSIZE`（bits 4:0）：帧长 = DSIZE + 1 位。
const CFG1_DSIZE_MASK: u32 = 0x1F;
/// `CFG1.FTHLV`（bits 8:5）：FIFO 阈值（0 = 1 帧）。
const CFG1_FTHLV_SHIFT: u32 = 5;
/// `CFG1.MBR`（bits 30:28）：主模式波特率分频（`n` → 内核时钟 / 2^(n+1)）。
const CFG1_MBR_SHIFT: u32 = 28;

/// `CFG2.MASTER`（bit22）、`CPOL`（25）、`CPHA`（24）、`LSBFRST`（23）、`SSM`（26）。
const CFG2_MASTER: u32 = 1 << 22;
const CFG2_LSBFRST: u32 = 1 << 23;
const CFG2_CPHA: u32 = 1 << 24;
const CFG2_CPOL: u32 = 1 << 25;
const CFG2_SSM: u32 = 1 << 26;

/// `SR`：`RXP`(0)、`TXP`(1)、`EOT`(3)、`TXTF`(4)、`UDR`(5)、`OVR`(6)、`CRCE`(7)。
const SR_RXP: u32 = 1 << 0;
const SR_TXP: u32 = 1 << 1;
const SR_EOT: u32 = 1 << 3;
/// `CFG1.RXDMAEN`（bit14）/`CFG1.TXDMAEN`（bit15）—— CMSIS `stm32h743xx.h`。
const CFG1_RXDMAEN: u32 = 1 << 14;
const CFG1_TXDMAEN: u32 = 1 << 15;
/// DMA 流状态位（`LISR/HISR` 每流 6 位，与 `platform::stm32h743::dma` 同编码）。
const STREAM_FLAG_TCIF: u32 = 1 << 5;
const STREAM_FLAG_ERRORS: u32 = (1 << 3) | (1 << 2) | (1 << 0);
const SR_ERR_MASK: u32 = (1 << 5) | (1 << 6) | (1 << 7);

/// `IFCR` 清除位：`EOTC`(3)、`TXTFC`(4)、`UDRC`(5)、`OVRC`(6)、`CRCEC`(7)、`TIFREC`(8)、`SUSPC`(11)。
///
/// `SUSPC`(11)/`TIFREC`(8) 是 2026-12-28 实机调试补上的：清不完全时 `SR` 会残留
/// 上一次传输的 `SUSP/RXWNE/RXPLVL` 状态，下一次 DMA 传输可能读到错位数据。
const IFCR_ALL: u32 = (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 8) | (1 << 11);

/// 等待 `TXP`/`RXP` 的自旋上限。
const SPIN_LIMIT: u32 = 20_000_000;

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: SPI 寄存器固定地址；调用方保证外设时钟已使能。
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn rd8(addr: u32) -> u8 {
    // SAFETY: 同 `rd`；SPI v2 的 TXDR/RXDR 访问宽度必须等于帧长（8 位帧用字节访问）。
    unsafe { read_volatile(addr as *const u8) }
}

#[inline]
fn rd16(addr: u32) -> u16 {
    // SAFETY: 同上；16 位帧用半字访问。
    unsafe { read_volatile(addr as *const u16) }
}

#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

#[inline]
fn wr8(addr: u32, value: u8) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u8, value) }
}

#[inline]
fn wr16(addr: u32, value: u16) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u16, value) }
}

// ---- 内核时钟 ---------------------------------------------------------------

const RCC_D1CCIPR: u32 = 0x5802_4400 + 0x04C;
const RCC_D2CCIP1R: u32 = 0x5802_4400 + 0x050;
const SPI123SEL_SHIFT: u32 = 12;
const SPI45SEL_SHIFT: u32 = 16;
const SPI_SEL_MASK: u32 = 0x7;
const SPI123SEL_CLKP: u32 = 4;
const SPI45SEL_PCLK2: u32 = 0;
const CKPERSEL_SHIFT: u32 = 28;

/// per_ck（`D1CCIPR.CKPERSEL`）：0 HSI 64 MHz / 1 CSI 4 MHz / 2 HSE 8 MHz（HSE 未开则 0）/ 3 关。
fn per_ck_hz() -> u32 {
    match (rd(RCC_D1CCIPR) >> CKPERSEL_SHIFT) & 0x3 {
        0 => clock::HSI_HZ,
        1 => 4_000_000,
        2 => {
            // HSE 未起振时不能假定 8 MHz（`clock::HSE_HZ` 是晶振名义值）。
            if hse_on() {
                clock::HSE_HZ
            } else {
                0
            }
        }
        _ => 0,
    }
}

/// `RCC_CR.HSEON`（bit16）。
fn hse_on() -> bool {
    const RCC_CR: u32 = 0x5802_4400;
    rd(RCC_CR) & (1 << 16) != 0
}

fn set_sel(shift: u32, value: u32) {
    let v = rd(RCC_D2CCIP1R);
    wr(
        RCC_D2CCIP1R,
        (v & !(SPI_SEL_MASK << shift)) | ((value & SPI_SEL_MASK) << shift),
    );
}

/// 该实例在当前选择器下的内核时钟（Hz）；`0` = 未知（调用方据此拒绝）。
pub fn kernel_clock_hz(inst: Instance) -> u32 {
    match inst {
        Instance::Spi1 | Instance::Spi2 | Instance::Spi3 => {
            match (rd(RCC_D2CCIP1R) >> SPI123SEL_SHIFT) & SPI_SEL_MASK {
                // 0 = PLL1Q / 1 = PLL2P / 2 = PLL3P：本仓库时钟树不建模 → 未知。
                0 | 1 | 2 => 0,
                // 3 = 外部时钟（I2SCKIN）：板上未接 → 未知。
                3 => 0,
                // 4 = per_ck（CLKP）。
                4 => per_ck_hz(),
                _ => 0,
            }
        }
        Instance::Spi4 | Instance::Spi5 => {
            match (rd(RCC_D2CCIP1R) >> SPI45SEL_SHIFT) & SPI_SEL_MASK {
                0 => clock::info().pclk2_hz,
                1 | 2 => 0, // PLL2Q / PLL3Q：未建模
                3 => clock::HSI_HZ,
                4 => 4_000_000, // CSI
                5 => {
                    if hse_on() {
                        clock::HSE_HZ
                    } else {
                        0
                    }
                }
                _ => 0,
            }
        }
        // D3CCIPR.SPI6SEL 未建模。
        Instance::Spi6 => 0,
    }
}

// ---- 配置与错误 -------------------------------------------------------------

/// 位序。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BitOrder {
    MsbFirst,
    LsbFirst,
}

/// SPI 主机配置。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Config {
    /// 内核时钟的 2 的幂分频指数（`div_log2 = 1` → /2，`7` → /128；<1 按 1 处理）。
    pub div_log2: u8,
    /// 时钟极性（空闲电平；0 = 低）。
    pub cpol: bool,
    /// 时钟相位（0 = 第一个边沿采样）。
    pub cpha: bool,
    /// 位序。
    pub bit_order: BitOrder,
    /// 帧长（8 或 16）。
    pub data_bits: u8,
}

impl Config {
    /// 模式 0（CPOL=0/CPHA=0、MSB first、8 位）的常用配置。
    pub const fn mode0(div_log2: u8) -> Self {
        Self {
            div_log2,
            cpol: false,
            cpha: false,
            bit_order: BitOrder::MsbFirst,
            data_bits: 8,
        }
    }

    /// 覆盖 CPOL/CPHA。
    pub const fn with_mode(mut self, cpol: bool, cpha: bool) -> Self {
        self.cpol = cpol;
        self.cpha = cpha;
        self
    }

    /// 覆盖位序为 LSB first。
    pub const fn with_lsb_first(mut self) -> Self {
        self.bit_order = BitOrder::LsbFirst;
        self
    }

    /// 覆盖帧长（8 或 16）。
    pub const fn with_data_bits(mut self, bits: u8) -> Self {
        self.data_bits = bits;
        self
    }
}

/// SPI 平台错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SpiError {
    /// `(sck, miso, mosi)` 不是该实例的合法复用引脚。
    Pin,
    /// 帧长不是 8/16 位。
    Frame,
    /// 内核时钟未知（SPI6 的 `D3CCIPR.SPI6SEL` 未建模，或 per_ck 被关）。
    KernelClock,
    /// 本调用不支持的组合（DMA 与非 8 位帧、SPI4/5/6 无已核对的 DMA 请求号、
    /// 缓冲区在 DMA 不可达的 TCM）。
    Unsupported,
    /// 轮询超时（`TXP`/`RXP`/`EOT` 未在自旋上限内就位）。
    Timeout,
    /// 硬件错误标志（`OVR`/`UDR`/`CRCE`）在传输中置位。
    Hardware,
    /// 收/发长度不匹配（`transfer` 要求等长）。
    Length,
}

/// 已初始化的 SPI 主机（`!Copy`）。
#[derive(Debug)]
pub struct Spi {
    inst: Instance,
    base: u32,
    kernel_hz: u32,
    mbr: u32,
    data_bits: u8,
}

/// 初始化 SPI 主机（全双工、软件 NSS、推挽）。
pub fn init(
    inst: Instance,
    sck: Pin,
    miso: Pin,
    mosi: Pin,
    cfg: Config,
) -> Result<Spi, SpiError> {
    if cfg.data_bits != 8 && cfg.data_bits != 16 {
        return Err(SpiError::Frame);
    }
    let (sck_af, miso_af, mosi_af) =
        pinmux::af_for_spi(inst.pinmux(), sck, miso, mosi).ok_or(SpiError::Pin)?;
    // 内核时钟：先写选择器，再读回换算（见模块文档）。
    match inst {
        Instance::Spi1 | Instance::Spi2 | Instance::Spi3 => set_sel(SPI123SEL_SHIFT, SPI123SEL_CLKP),
        Instance::Spi4 | Instance::Spi5 => set_sel(SPI45SEL_SHIFT, SPI45SEL_PCLK2),
        // SPI6：D3CCIPR.SPI6SEL 未建模 → 明确拒绝，不猜频率。
        Instance::Spi6 => return Err(SpiError::KernelClock),
    }
    let kernel_hz = kernel_clock_hz(inst);
    if kernel_hz == 0 {
        return Err(SpiError::KernelClock);
    }
    if !gpio::init_alt(
        sck,
        sck_af,
        gpio::AltDrive::PushPull,
        gpio::Pull::None,
        gpio::OutputSpeed::VeryHigh,
    ) || !gpio::init_alt(
        miso,
        miso_af,
        gpio::AltDrive::PushPull,
        gpio::Pull::Up,
        gpio::OutputSpeed::VeryHigh,
    ) || !gpio::init_alt(
        mosi,
        mosi_af,
        gpio::AltDrive::PushPull,
        gpio::Pull::None,
        gpio::OutputSpeed::VeryHigh,
    ) {
        return Err(SpiError::Pin);
    }
    inst.peripheral().enable();
    let base = inst.base();
    let div = if cfg.div_log2 < 1 { 1 } else { cfg.div_log2 };
    let mbr = ((div - 1).min(7)) as u32;
    let mut cfg1 = ((cfg.data_bits as u32 - 1) & CFG1_DSIZE_MASK) | (mbr << CFG1_MBR_SHIFT);
    cfg1 &= !(0xF << CFG1_FTHLV_SHIFT); // FTHLV = 0（阈值 1 帧）
    let mut cfg2 = CFG2_MASTER | CFG2_SSM;
    if cfg.cpol {
        cfg2 |= CFG2_CPOL;
    }
    if cfg.cpha {
        cfg2 |= CFG2_CPHA;
    }
    if cfg.bit_order == BitOrder::LsbFirst {
        cfg2 |= CFG2_LSBFRST;
    }
    wr(base + CR1, CR1_SSI); // 配置前先关外设，同时把内部 NSS 输入置高（主模式必需）
    wr(base + CFG1, cfg1);
    wr(base + CFG2, cfg2);
    wr(base + CR2, 0); // TSIZE = 0（传输时才写）
    wr(base + IFCR, IFCR_ALL);
    wr(base + CR1, CR1_SPE | CR1_SSI);
    Ok(Spi {
        inst,
        base,
        kernel_hz,
        mbr,
        data_bits: cfg.data_bits,
    })
}

/// 轮询等某个 `SR` 位（`mask` 非零）。`false` = 自旋超限。
fn wait_sr(base: u32, mask: u32) -> bool {
    let mut n = 0u32;
    while rd(base + SR) & mask == 0 {
        n = n.wrapping_add(1);
        if n >= SPIN_LIMIT {
            return false;
        }
        core::hint::spin_loop();
    }
    true
}

/// 把 SPI 的 RX FIFO 读空（8 位帧）：`SR.RXP` 置位的每个字节用 `RXDR` 读出来丢掉。
/// 返回丢弃的字节数（诊断）。有界（最多 64 字节，防止硬件异常时死循环）。
fn drain_rx_fifo(base: u32) -> u32 {
    let mut n = 0u32;
    while rd(base + SR) & SR_RXP != 0 && n < 64 {
        let _ = rd8(base + RXDR);
        n += 1;
    }
    n
}

impl Spi {
    /// 实例。
    pub fn instance(&self) -> Instance {
        self.inst
    }

    /// 选定的内核时钟（Hz）。
    pub fn kernel_hz(&self) -> u32 {
        self.kernel_hz
    }

    /// 实际 SPI 时钟（Hz）= 内核时钟 / 2^(MBR+1)。
    pub fn clock_hz(&self) -> u32 {
        self.kernel_hz >> (self.mbr + 1)
    }

    /// 帧长（8 或 16 位）。
    pub fn data_bits(&self) -> u8 {
        self.data_bits
    }

    /// `CR1` 读回（诊断）。
    pub fn cr1(&self) -> u32 {
        rd(self.base + CR1)
    }

    /// `CFG1` 读回（诊断）。
    pub fn cfg1(&self) -> u32 {
        rd(self.base + CFG1)
    }

    /// `CFG2` 读回（诊断）。
    pub fn cfg2(&self) -> u32 {
        rd(self.base + CFG2)
    }

    /// `SR` 读回（诊断）。
    pub fn sr(&self) -> u32 {
        rd(self.base + SR)
    }

    /// `CR2` 读回（诊断）。
    pub fn cr2(&self) -> u32 {
        rd(self.base + CR2)
    }

    /// `IFCR` 读回（诊断：清标志位写入后回读为 0）。
    pub fn ifcr(&self) -> u32 {
        rd(self.base + IFCR)
    }

    /// 一次性全双工传输 `tx`/`rx`（等长、按当前帧长逐帧）。
    ///
    /// 步骤：`CR2.TSIZE = n` → `CR1.CSTART = 1` → 每帧等 `TXP` 写 `TXDR`、等 `RXP` 读 `RXDR`
    /// → 等 `EOT` → 清 `IFCR.EOTC` → 检查 `OVR/UDR/CRCE`。
    pub fn transfer(&self, tx: &[u8], rx: &mut [u8]) -> Result<(), SpiError> {
        if tx.len() != rx.len() {
            return Err(SpiError::Length);
        }
        let width = (self.data_bits / 8) as usize;
        if tx.len() % width != 0 {
            return Err(SpiError::Length);
        }
        let frames = (tx.len() / width) as u32;
        if frames == 0 {
            return Ok(());
        }
        if frames > CR2_TSIZE_MASK {
            return Err(SpiError::Length);
        }
        wr(self.base + IFCR, IFCR_ALL);
        wr(self.base + CR2, frames);
        let cr1 = rd(self.base + CR1);
        wr(self.base + CR1, cr1 | CR1_CSTART);
        let mut i = 0usize;
        while i < tx.len() {
            // 1) 等发送 FIFO 有空间（`SR.TXP`）再按帧长宽度访问 `TXDR`。
            if !wait_sr(self.base, SR_TXP) {
                wr(self.base + CR1, rd(self.base + CR1) & !CR1_CSTART);
                return Err(SpiError::Timeout);
            }
            let word: u16 = if width == 2 {
                u16::from_le_bytes([tx[i], tx[i + 1]])
            } else {
                tx[i] as u16
            };
            if width == 2 {
                wr16(self.base + TXDR, word);
            } else {
                wr8(self.base + TXDR, word as u8);
            }
            // 2) 等接收 FIFO 有数据（`SR.RXP`）再按同样宽度读 `RXDR`。
            if !wait_sr(self.base, SR_RXP) {
                wr(self.base + CR1, rd(self.base + CR1) & !CR1_CSTART);
                return Err(SpiError::Timeout);
            }
            let got: u16 = if width == 2 {
                rd16(self.base + RXDR)
            } else {
                rd8(self.base + RXDR) as u16
            };
            if width == 2 {
                let bytes = got.to_le_bytes();
                rx[i] = bytes[0];
                rx[i + 1] = bytes[1];
            } else {
                rx[i] = got as u8;
            }
            i += width;
        }
        if !wait_sr(self.base, SR_EOT) {
            wr(self.base + CR1, rd(self.base + CR1) & !CR1_CSTART);
            return Err(SpiError::Timeout);
        }
        let sr = rd(self.base + SR);
        wr(self.base + IFCR, IFCR_ALL);
        if sr & SR_ERR_MASK != 0 {
            return Err(SpiError::Hardware);
        }
        Ok(())
    }

    /// 只写：丢弃接收字节（全双工传输，`rx` 用栈上 1 字节缓冲逐帧吃掉）。
    pub fn write_bytes(&self, tx: &[u8]) -> Result<(), SpiError> {
        let mut sink = [0u8; 1];
        for &b in tx {
            self.transfer(&[b], &mut sink)?;
        }
        Ok(())
    }

    /// 只读：发 `0xFF` 时钟并取回同样长度的字节。
    pub fn read_bytes(&self, rx: &mut [u8]) -> Result<(), SpiError> {
        for b in rx.iter_mut() {
            let mut got = [0u8; 1];
            self.transfer(&[0xFF], &mut got)?;
            *b = got[0];
        }
        Ok(())
    }

    /// 字节交换（一次 `transfer`）。
    pub fn transfer_byte(&self, tx: u8) -> Result<u8, SpiError> {
        let mut got = [0u8; 1];
        self.transfer(&[tx], &mut got)?;
        Ok(got[0])
    }

    /// 关闭：清 `SPE` + 关时钟门控（引脚恢复由 HAL 层 `close()` 负责）。
    pub fn deinit(&self) {
        wr(self.base + CR1, 0);
        wr(self.base + IFCR, IFCR_ALL);
        self.inst.peripheral().disable();
    }

    /// 本实例的 DMA 发送请求号（DMAMUX1，ST 官方 `stm32h7xx_hal_dma.h`）。
    ///
    /// SPI4/5/6 的请求号本仓库**未核对**（不在已取证表里）→ `None`（不猜）。
    pub fn dma_tx_request(&self) -> Option<crate::platform::stm32h743::dma::Request> {
        use crate::platform::stm32h743::dma::Request;
        match self.inst {
            Instance::Spi1 => Some(Request::Spi1Tx),
            Instance::Spi2 => Some(Request::Spi2Tx),
            Instance::Spi3 => Some(Request::Spi3Tx),
            _ => None,
        }
    }

    /// 本实例的 DMA 接收请求号（同上）。
    pub fn dma_rx_request(&self) -> Option<crate::platform::stm32h743::dma::Request> {
        use crate::platform::stm32h743::dma::Request;
        match self.inst {
            Instance::Spi1 => Some(Request::Spi1Rx),
            Instance::Spi2 => Some(Request::Spi2Rx),
            Instance::Spi3 => Some(Request::Spi3Rx),
            _ => None,
        }
    }

    /// **全双工 DMA 传输**（M1-1）：`tx` 经 DMA 写入 `TXDR`、`rx` 由 DMA 从 `RXDR` 读出。
    ///
    /// 只支持 8 位帧（`data_bits == 8`）与等长 `tx`/`rx`；长度上限 `CR2.TSIZE`（65535 帧）。
    ///
    /// 顺序照 ST HAL `HAL_SPI_TransmitReceive_DMA` + `SPI_CloseTransfer`（2026-12-28 逐行核对
    /// `stm32h7xx_hal_spi.c` 后按实机改写）：
    /// 1. `SPE=0`（**保留 `SSI=1`**，见下）+ 清 `IFCR`；
    /// 2. 启动 RX 流（`PeriphToMem`，`PAR=RXDR`）→ `CFG1.RXDMAEN=1`；
    /// 3. 启动 TX 流（`MemToPeriph`，`PAR=TXDR`）→ 写 `CR2.TSIZE = frames` → `CFG1.TXDMAEN=1`；
    /// 4. `SPE=1`，然后 `CR1.CSTART=1`；
    /// 5. 等 RX 流 `TCIF`（带自旋上限）→ 等 `SR.EOT` → 读 `SR` 判错；
    /// 6. **无论成功失败**都收尾：清 `IFCR` → `SPE=0`（保留 `SSI`）→ 清 `CFG1` 的 DMA 使能位
    ///    → 关两条流 → `CR2=0` → 清 `IFCR` → `SPE=1`（轮询路径依赖它）→ 读空 RX FIFO。
    ///
    /// **实机教训（2026-12-28，两处必须这么写）**：
    /// - 若先在 `SPE=1` 时就置 `CFG1.RXDMAEN/TXDMAEN` 再启动流，第二笔传输的 RX 流会在
    ///   `CSTART` 之前被残留请求跑完（`rxndtr=0`、缓冲全 0），真数据留在 RX FIFO
    ///   （`SR.RXWNE/RXPLVL`）→ 连续 64 次里出现全零读回。
    /// - 收尾若写 `CR1=0`（`SSI` 一起清），`SSM=1` 下等效 NSS 被拉低 → 硬件清掉主模式位并
    ///   置 `SR.MODF`（实机读回 `cfg2=0x04000000`、`MASTER` 丢失）→ 之后所有传输超时。
    ///
    /// 超时/错误路径：清 `CSTART`、关流、清 `IFCR`（含 `OVR/UDR`），调用方随后可用轮询
    /// `transfer()` 继续使用该 SPI（自测 `m1.spi_dma_recovery` 就验证这一点）。
    ///
    /// **Cache**：传输前后对 `tx`/`rx` 做 `dma_sync_for_device` / `dma_sync_after_device`
    /// （D-Cache 关闭时是空操作）。
    pub fn transfer_dma(
        &self,
        tx: &[u8],
        rx: &mut [u8],
        tx_stream: &crate::platform::stm32h743::dma::Stream,
        rx_stream: &crate::platform::stm32h743::dma::Stream,
    ) -> Result<(), SpiError> {
        let tx_req = self.dma_tx_request().ok_or(SpiError::Unsupported)?;
        let rx_req = self.dma_rx_request().ok_or(SpiError::Unsupported)?;
        self.transfer_dma_impl(tx, rx, tx_stream, rx_stream, tx_req, rx_req, false)
    }

    /// M1-1 故障注入（仅 m1-selftest 构建）：用**指定的 DMAMUX 请求号**发起 DMA 传输。
    ///
    /// 用于验证「请求号错→超时→收尾→恢复」路径：传 Request::Tim2Up 之类与 SPI 无关的
    /// 请求号，SPI 永远不会发出 DMA 请求 → 必然走 Timeout 分支。不会暴露给默认构建。
    #[cfg(feature = "m1-selftest")]
    pub fn transfer_dma_with_requests(
        &self,
        tx: &[u8],
        rx: &mut [u8],
        tx_stream: &crate::platform::stm32h743::dma::Stream,
        rx_stream: &crate::platform::stm32h743::dma::Stream,
        tx_req: crate::platform::stm32h743::dma::Request,
        rx_req: crate::platform::stm32h743::dma::Request,
    ) -> Result<(), SpiError> {
        self.transfer_dma_impl(tx, rx, tx_stream, rx_stream, tx_req, rx_req, false)
    }

    /// **中断模式的全双工 DMA 传输**（M1-1）：与 [`Spi::transfer_dma`] 序列相同，但完成等待
    /// 改为 `RX` 流的 **TC 中断**（`arm_complete_irq` → ISR 置 `IRQ_DONE` → `wait_complete_irq`）；
    /// 收尾时 `disarm_complete_irq` 关中断、清挂起、取消向量注册。中断优先级 `PERIPHERAL_PRIO_MIN`。
    pub fn transfer_dma_irq(
        &self,
        tx: &[u8],
        rx: &mut [u8],
        tx_stream: &crate::platform::stm32h743::dma::Stream,
        rx_stream: &crate::platform::stm32h743::dma::Stream,
    ) -> Result<(), SpiError> {
        let tx_req = self.dma_tx_request().ok_or(SpiError::Unsupported)?;
        let rx_req = self.dma_rx_request().ok_or(SpiError::Unsupported)?;
        self.transfer_dma_impl(tx, rx, tx_stream, rx_stream, tx_req, rx_req, true)
    }

    fn transfer_dma_impl(
        &self,
        tx: &[u8],
        rx: &mut [u8],
        tx_stream: &crate::platform::stm32h743::dma::Stream,
        rx_stream: &crate::platform::stm32h743::dma::Stream,
        tx_req: crate::platform::stm32h743::dma::Request,
        rx_req: crate::platform::stm32h743::dma::Request,
        use_irq: bool,
    ) -> Result<(), SpiError> {
        use crate::platform::stm32h743::cache;
        use crate::platform::stm32h743::dma::{Size, Stream};

        if self.data_bits != 8 {
            return Err(SpiError::Unsupported);
        }
        if tx.len() != rx.len() || tx.is_empty() {
            return Err(SpiError::Length);
        }
        if tx.len() > CR2_TSIZE_MASK as usize {
            return Err(SpiError::Length);
        }
        if tx_stream.is_enabled() || rx_stream.is_enabled() {
            // 上一次传输未收尾（不应发生）：先关干净再继续。
            let _ = tx_stream.disable();
            let _ = rx_stream.disable();
        }
        // DMA 缓冲区必须在 DMA 可达区域（DTCM 不可达）。
        if !cache::dma_accessible(tx.as_ptr() as usize, tx.len())
            || !cache::dma_accessible(rx.as_ptr() as usize, rx.len())
        {
            return Err(SpiError::Unsupported);
        }
        // CPU 写入的内容必须对 DMA 可见（D-Cache 关闭时为空操作）。
        cache::dma_sync_for_device(tx.as_ptr() as usize, tx.len());

        let frames = tx.len() as u16;
        let base = self.base;
        // 0) 按 ST HAL `HAL_SPI_TransmitReceive_DMA` / `SPI_CloseTransfer` 的顺序（2026-12-28
        //    实机对比后修正）：**配置 DMA 请求位与 `TSIZE` 时 `SPE=0`**，并且顺序是
        //    「启动 RX 流 → 置 `RXDMAEN` → 启动 TX 流 → 写 `TSIZE` → 置 `TXDMAEN` → 使能
        //    SPI → 置 `CSTART`」。
        //
        //    实机教训：先置 `RXDMAEN/TXDMAEN` 再启动流、且 `SPE` 保持 1 时，第二次传输
        //    的 RX 流会在 `CSTART` 之前就被 5 个残留请求跑完（`rxndtr=0`、缓冲全 0），
        //    真正收到的 5 帧反而留在 RX FIFO 里（`SR.RXWNE/RXPLVL`）。
        let cfg1 = rd(base + CFG1) & !(CFG1_RXDMAEN | CFG1_TXDMAEN);
        // 1) 关闭 SPI（SPE=0，保留 SSI=1）+ 清状态标志。
        wr(base + CR1, CR1_SSI);
        wr(base + IFCR, IFCR_ALL);

        // 2) 三条命令序列：RX 流 → RXDMAEN → TX 流 → TSIZE → TXDMAEN。
        let start = || -> Result<(), SpiError> {
            rx_stream
                .start_periph_rx(
                    rx_req,
                    base + RXDR,
                    rx.as_ptr() as u32,
                    frames,
                    Size::Byte,
                    Size::Byte,
                    true,
                )
                .map_err(|_| SpiError::Hardware)?;
            wr(base + CFG1, cfg1 | CFG1_RXDMAEN);
            tx_stream
                .start_periph(
                    tx_req,
                    base + TXDR,
                    tx.as_ptr() as u32,
                    frames,
                    Size::Byte,
                    Size::Byte,
                    true,
                )
                .map_err(|_| SpiError::Hardware)?;
            wr(base + CR2, u32::from(frames));
            wr(base + CFG1, cfg1 | CFG1_RXDMAEN | CFG1_TXDMAEN);
            Ok(())
        };
        if let Err(e) = start() {
            let _ = tx_stream.disable();
            let _ = rx_stream.disable();
            wr(base + CFG1, cfg1);
            wr(base + CR2, 0);
            wr(base + IFCR, IFCR_ALL);
            wr(base + CR1, CR1_SPE | CR1_SSI);
            return Err(e);
        }

        // 3) 使能 SPI，再置 `CSTART` 启动传输（HAL 也是先 `__HAL_SPI_ENABLE` 再 CSTART）。
        wr(base + CR1, CR1_SPE | CR1_SSI);
        if use_irq {
            // 中断模式：必须在流启动（EN=1）之后、`CSTART` 之前装 TC 中断——
            // `start_periph*` 会重写 `SxCR`，把先写的 `TCIE` 抹掉。
            if rx_stream
                .arm_complete_irq(crate::arch::armv7m::PERIPHERAL_PRIO_MIN)
                .is_err()
            {
                // 装中断失败（例如向量已被占用）：按失败路径收尾，不留半启动状态。
                let _ = tx_stream.disable();
                let _ = rx_stream.disable();
                wr(base + CFG1, cfg1);
                wr(base + CR2, 0);
                wr(base + IFCR, IFCR_ALL);
                wr(base + CR1, CR1_SPE | CR1_SSI);
                return Err(SpiError::Hardware);
            }
        }
        wr(base + CR1, CR1_SPE | CR1_SSI | CR1_CSTART);

        // 5) 等 RX 完成（自旋上限）与 EOT。
        let mut timed_out = false;
        let mut err = false;
        if use_irq {
            match rx_stream.wait_complete_irq() {
                Ok(()) => {}
                Err(crate::platform::stm32h743::dma::DmaError::Timeout) => timed_out = true,
                Err(_) => err = true,
            }
        } else {
            let mut n = 0u32;
            loop {
                let f = rx_stream.flags();
                if f & STREAM_FLAG_TCIF != 0 {
                    break;
                }
                if f & STREAM_FLAG_ERRORS != 0 {
                    err = true;
                    break;
                }
                n = n.wrapping_add(1);
                if n >= DMA_SPIN_LIMIT {
                    timed_out = true;
                    break;
                }
                core::hint::spin_loop();
            }
        }
        if !timed_out && !err && !wait_sr(base, SR_EOT) {
            timed_out = true;
        }
        let sr = rd(base + SR);
        // 6) 收尾（成功/失败都做），照 HAL `SPI_CloseTransfer` 的顺序：
        //    清 EOT/TXTF/SUSP → 关 SPI（SPE=0，同时冲刷 FIFO）→ 关 DMA 请求 → 关流 →
        //    清 TSIZE → 清状态 → 重新使能 SPI（轮询路径依赖 SPE=1）。
        wr(base + IFCR, IFCR_ALL);
        // **不要写 CR1=0**：`SSM=1` 时 `SSI=0` 等效于外部 NSS 被拉低，主模式会被硬件
        // 清掉并置 `SR.MODF`（2026-12-28 实机：第二笔传输前读回 `cfg2=0x4000000`、
        // MASTER 位丢失）。只清 `SPE`，保留 `SSI=1`。
        wr(base + CR1, rd(base + CR1) & !CR1_SPE);
        wr(base + CFG1, cfg1);
        if use_irq {
            rx_stream.disarm_complete_irq();
        }
        let _ = tx_stream.disable();
        let _ = rx_stream.disable();
        wr(base + CR2, 0);
        wr(base + IFCR, IFCR_ALL);
        wr(base + CR1, CR1_SPE | CR1_SSI);
        // RX FIFO 里如果还有残留字节（`RXWNE/RXPLVL`），读掉再清标志；否则它们会在
        // 下一次传输被 DMA 先读走，造成整笔数据错位/全零。
        let _ = drain_rx_fifo(base);
        wr(base + IFCR, IFCR_ALL);

        // 传输后让 CPU 看到 DMA 写入的内容。
        cache::dma_sync_after_device(rx.as_ptr() as usize, rx.len());

        if timed_out {
            return Err(SpiError::Timeout);
        }
        if err || sr & SR_ERR_MASK != 0 {
            return Err(SpiError::Hardware);
        }
        Ok(())
    }
}

/// DMA 完成等待的自旋上限（与 `platform::stm32h743::dma` 的 `SPIN_LIMIT` 同量级）。
const DMA_SPIN_LIMIT: u32 = 20_000_000;
