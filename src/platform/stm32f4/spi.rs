//! H7：STM32F4 SPI 主机驱动（SPI1/SPI2/SPI3，8 位，轮询收发，可选内部自环）。
//!
//! # 寄存器事实（RM0090 §28）
//!
//! - 基址：SPI1 `0x4001_3000`（APB2，84 MHz）；SPI2 `0x4000_3800`、SPI3 `0x4000_3C00`（APB1，42 MHz）；
//! - 偏移：`CR1 +0x00`、`CR2 +0x04`、`SR +0x08`、`DR +0x0C`；
//! - `CR1`：CPHA bit0、CPOL bit1、MSTR bit2、BR[2:0] bits3..5（000=/2 … 111=/256）、SPE bit6、
//!   LSBFIRST bit7、SSI bit8、SSM bit9、RXONLY bit10、DFF bit11（0=8 位）、BIDIOE bit14、BIDIMODE bit15；
//! - `SR`：RXNE bit0、TXE bit1、UDR bit3、CRCERR bit4、MODF bit5、OVR bit6、BSY bit7、FRE bit8；
//! - 主机用**软件从选**：`SSM=1, SSI=1`（NSS 内部拉高，避免 MODF）。
//!
//! # 自环（`loopback = true`）
//!
//! 置 `BIDIMODE=1, BIDIOE=1`（单线双向、主机输出）：STM32 在该配置下把发送移位寄存器的输出
//! **内部**接到接收移位寄存器的输入，不需要任何外部接线即可验证波特率分频、移位与收发数据通路；
//! 引脚通路（SCK/MISO/MOSI 外部短接）仍需外部环回测试，见 `docs/hardware-validation.md`。

use core::ptr::{read_volatile, write_volatile};

use super::clock;
use crate::platform::gpio::{self, AltDrive, Pull};
use crate::platform::{Pin, PinMap};

const RCC_BASE: u32 = 0x4002_3800;
const RCC_APB1ENR: u32 = RCC_BASE + 0x40;
const RCC_APB2ENR: u32 = RCC_BASE + 0x44;

const SPI1_BASE: u32 = 0x4001_3000;
const SPI2_BASE: u32 = 0x4000_3800;
const SPI3_BASE: u32 = 0x4000_3C00;

const CR1_CPHA: u32 = 1 << 0;
const CR1_CPOL: u32 = 1 << 1;
const CR1_MSTR: u32 = 1 << 2;
const CR1_SPE: u32 = 1 << 6;
const CR1_SSI: u32 = 1 << 8;
const CR1_SSM: u32 = 1 << 9;
const CR1_BIDIOE: u32 = 1 << 14;
const CR1_BIDIMODE: u32 = 1 << 15;

const SR_RXNE: u32 = 1 << 0;
const SR_TXE: u32 = 1 << 1;
const SR_MODF: u32 = 1 << 5;
const SR_OVR: u32 = 1 << 6;
const SR_BSY: u32 = 1 << 7;
const SR_FRE: u32 = 1 << 8;
const SR_ERRORS: u32 = (1 << 4) | SR_MODF | SR_OVR | SR_FRE;

/// SPI 外设实例。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Instance {
    Spi1,
    Spi2,
    Spi3,
}

impl Instance {
    fn base(self) -> u32 {
        match self {
            Instance::Spi1 => SPI1_BASE,
            Instance::Spi2 => SPI2_BASE,
            Instance::Spi3 => SPI3_BASE,
        }
    }
    fn rcc_en(self) -> (u32, u32) {
        match self {
            Instance::Spi1 => (RCC_APB2ENR, 1 << 12),
            Instance::Spi2 => (RCC_APB1ENR, 1 << 14),
            Instance::Spi3 => (RCC_APB1ENR, 1 << 15),
        }
    }
    /// 外设总线时钟（运行期读回）：SPI1 在 APB2，SPI2/3 在 APB1。
    fn pclk_hz(self) -> u32 {
        let info = clock::info();
        match self {
            Instance::Spi1 => info.pclk2_hz,
            Instance::Spi2 | Instance::Spi3 => info.pclk1_hz,
        }
    }
}

/// SPI 初始化错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SpiError {
    /// 平台没有这些引脚（例如 QEMU）。
    Pin,
    /// 分频参数非法（BR 只允许 1..=7）。
    Config,
    /// 等 TXE/RXNE/BSY 超时。
    Timeout,
    /// 硬件错误标志：OVR/MODF/FRE/CRCERR。
    Hardware,
}

/// 主机配置。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// 分频指数：1=/2, 2=/4, 3=/8, 4=/16, 5=/32, 6=/64, 7=/128, 8=/256（对应 BR 字段 0..=7）。
    pub div_log2: u8,
    /// 时钟极性（CPOL）。
    pub cpol: bool,
    /// 时钟相位（CPHA）。
    pub cpha: bool,
    /// `true` = 内部自环（BIDIMODE/BIDIOE），不需要外部接线。
    pub loopback: bool,
}

impl Config {
    /// 常用：模式 0（CPOL=0, CPHA=0）、全双工。
    pub const fn mode0(div_log2: u8) -> Self {
        Self {
            div_log2,
            cpol: false,
            cpha: false,
            loopback: false,
        }
    }
    /// 模式 0 + 内部自环。
    pub const fn mode0_loopback(div_log2: u8) -> Self {
        Self {
            div_log2,
            cpol: false,
            cpha: false,
            loopback: true,
        }
    }
}

/// 已初始化的 SPI 主机。
// M1.2：句柄 `!Copy`/`!Clone`（唯一所有者）；平台驱动只保存寄存器视图。
#[derive(Debug)]
pub struct Spi {
    inst: Instance,
    base: u32,
    div_log2: u8,
}

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: SPI 外设寄存器固定地址，读写由调用方保证已使能时钟。
    unsafe { read_volatile(addr as *const u32) }
}
#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

/// 分频指数 → 分频比（1→/2 … 8→/256）。
pub fn prescaler(div_log2: u8) -> Option<u32> {
    if (1..=8).contains(&div_log2) {
        Some(1u32 << div_log2)
    } else {
        None
    }
}

/// 初始化 `inst` 为主机：`sck`/`miso`/`mosi` 配成 AF5 复用推挽，开外设时钟，写 CR1/CR2。
pub fn init(inst: Instance, sck: Pin, miso: Pin, mosi: Pin, cfg: Config) -> Result<Spi, SpiError> {
    let div = prescaler(cfg.div_log2).ok_or(SpiError::Config)?;
    let _ = div;
    if !gpio::init_alt(sck, 5, AltDrive::PushPull, Pull::None)
        || !gpio::init_alt(miso, 5, AltDrive::PushPull, Pull::None)
        || !gpio::init_alt(mosi, 5, AltDrive::PushPull, Pull::None)
    {
        return Err(SpiError::Pin);
    }
    let (reg, mask) = inst.rcc_en();
    let v = rd(reg);
    if v & mask == 0 {
        wr(reg, v | mask);
        for _ in 0..64 {
            core::hint::spin_loop();
        }
    }
    let base = inst.base();
    wr(base, 0); // CR1 先清
    wr(base + 0x04, 0); // CR2：不用 DMA/中断
    let br = ((cfg.div_log2 - 1) as u32) & 0b111;
    let mut cr1 = br << 3 | CR1_MSTR | CR1_SSM | CR1_SSI;
    if cfg.cpha {
        cr1 |= CR1_CPHA;
    }
    if cfg.cpol {
        cr1 |= CR1_CPOL;
    }
    if cfg.loopback {
        cr1 |= CR1_BIDIMODE | CR1_BIDIOE;
    }
    wr(base, cr1 | CR1_SPE);
    Ok(Spi {
        inst,
        base,
        div_log2: cfg.div_log2,
    })
}

impl Spi {
    #[inline]
    pub fn instance(&self) -> Instance {
        self.inst
    }
    /// 读回 `CR1`。
    pub fn cr1(&self) -> u32 {
        rd(self.base)
    }
    /// 读回 `CR2`。
    pub fn cr2(&self) -> u32 {
        rd(self.base + 0x04)
    }
    /// 读回 `SR`。
    pub fn sr(&self) -> u32 {
        rd(self.base + 0x08)
    }
    /// 实际 SCK 频率（Hz）：`pclk / prescaler`（运行期从硬件读回的分频重算）。
    pub fn clock_hz(&self) -> u32 {
        let pclk = self.inst.pclk_hz();
        let br = (self.cr1() >> 3) & 0b111;
        let div = 1u32 << (br + 1);
        pclk / div.max(1)
    }
    /// 全双工交换一个字节：等 TXE → 写 DR → 等 RXNE → 读 DR。返回收到的字节。
    pub fn transfer_byte(&self, tx: u8) -> Result<u8, SpiError> {
        let base = self.base;
        let mut n = 0u32;
        while rd(base + 0x08) & SR_TXE == 0 {
            n = n.wrapping_add(1);
            if n >= 5_000_000 {
                return Err(SpiError::Timeout);
            }
            core::hint::spin_loop();
        }
        wr(base + 0x0C, (tx as u32) & 0xFF);
        let mut n = 0u32;
        loop {
            let sr = rd(base + 0x08);
            if sr & SR_ERRORS != 0 {
                // 读 SR 再读 DR 以清除错误标志
                let _ = rd(base + 0x0C);
                return Err(SpiError::Hardware);
            }
            if sr & SR_RXNE != 0 {
                return Ok((rd(base + 0x0C) & 0xFF) as u8);
            }
            n = n.wrapping_add(1);
            if n >= 5_000_000 {
                return Err(SpiError::Timeout);
            }
            core::hint::spin_loop();
        }
    }
    /// 等传输结束（`BSY=0`）。返回是否在自旋上限内结束。
    pub fn wait_idle(&self) -> bool {
        let mut n = 0u32;
        while rd(self.base + 0x08) & SR_BSY != 0 {
            n = n.wrapping_add(1);
            if n >= 5_000_000 {
                return false;
            }
            core::hint::spin_loop();
        }
        true
    }
}

/// 诊断：SPI1 默认引脚是否在平台上可用（QEMU 无 GPIO → false）。
pub fn pins_available() -> bool {
    matches!(
        crate::platform::resolve(Pin::new(crate::platform::Port::A, 5)),
        Some(PinMap { .. })
    )
}
