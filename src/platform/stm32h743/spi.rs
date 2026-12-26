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
const SR_ERR_MASK: u32 = (1 << 5) | (1 << 6) | (1 << 7);

/// `IFCR` 清除位：`EOTC`(3)、`TXTFC`(4)、`UDRC`(5)、`OVRC`(6)、`CRCEC`(7)。
const IFCR_ALL: u32 = (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7);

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
}
