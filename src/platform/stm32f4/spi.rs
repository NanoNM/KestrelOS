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
use super::pinmux;
use super::rcc::{self, Peripheral};
use crate::platform::gpio::{self, AltDrive, OutputSpeed, Pull};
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
const CR1_LSBFIRST: u32 = 1 << 7;
const CR1_SSI: u32 = 1 << 8;
const CR1_SSM: u32 = 1 << 9;
const CR1_DFF: u32 = 1 << 11;
const CR1_BIDIOE: u32 = 1 << 14;
const CR1_BIDIMODE: u32 = 1 << 15;
const CR2_RXDMAEN: u32 = 1 << 0;
const CR2_TXDMAEN: u32 = 1 << 1;
const CR2_DS_MASK: u32 = 0xF << 8;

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
    fn peripheral(self) -> Peripheral {
        match self {
            Instance::Spi1 => Peripheral::Spi1,
            Instance::Spi2 => Peripheral::Spi2,
            Instance::Spi3 => Peripheral::Spi3,
        }
    }
    fn pinmux(self) -> pinmux::Spi {
        match self {
            Instance::Spi1 => pinmux::Spi::Spi1,
            Instance::Spi2 => pinmux::Spi::Spi2,
            Instance::Spi3 => pinmux::Spi::Spi3,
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

/// 位序（L1：`CR1.LSBFIRST`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BitOrder {
    /// 高位先出（复位默认）。
    MsbFirst,
    /// 低位先出。
    LsbFirst,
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
    /// 位序（MSB/LSB first）。
    pub bit_order: BitOrder,
    /// 帧位宽：**只支持 8 或 16**（DFF/DS）；4..=15 位与 >16 位未实现，`init` 返回 `Err(Config)`。
    pub data_bits: u8,
}

impl Config {
    /// 常用：模式 0（CPOL=0, CPHA=0）、全双工、MSB first、8 位帧。
    pub const fn mode0(div_log2: u8) -> Self {
        Self {
            div_log2,
            cpol: false,
            cpha: false,
            loopback: false,
            bit_order: BitOrder::MsbFirst,
            data_bits: 8,
        }
    }
    /// 模式 0 + 内部自环。
    pub const fn mode0_loopback(div_log2: u8) -> Self {
        Self {
            div_log2,
            cpol: false,
            cpha: false,
            loopback: true,
            bit_order: BitOrder::MsbFirst,
            data_bits: 8,
        }
    }
    /// 设为低位先出。
    pub const fn with_lsb_first(mut self) -> Self {
        self.bit_order = BitOrder::LsbFirst;
        self
    }
    /// 设置帧位宽（仅 8 或 16 合法；其它值由 `init` 拒绝）。
    pub const fn with_data_bits(mut self, bits: u8) -> Self {
        self.data_bits = bits;
        self
    }
    /// 设置时钟模式（CPOL, CPHA）。
    pub const fn with_mode(mut self, cpol: bool, cpha: bool) -> Self {
        self.cpol = cpol;
        self.cpha = cpha;
        self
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
///
/// **所有校验先于任何寄存器写**：分频/位宽/引脚复用表（`pinmux`）不合法时不触碰 GPIO/RCC/SPI。
pub fn init(inst: Instance, sck: Pin, miso: Pin, mosi: Pin, cfg: Config) -> Result<Spi, SpiError> {
    prescaler(cfg.div_log2).ok_or(SpiError::Config)?;
    if cfg.data_bits != 8 && cfg.data_bits != 16 {
        // 4..=15 位（DS 字段其它编码）与 >16 位未实现：明确拒绝，而不是静默按 8 位跑。
        return Err(SpiError::Config);
    }
    if !pinmux::spi_pins(inst.pinmux(), sck, miso, mosi) {
        return Err(SpiError::Pin);
    }
    let af = pinmux::af_for_spi(inst.pinmux());
    if !gpio::init_alt(sck, af, AltDrive::PushPull, Pull::None)
        || !gpio::init_alt(miso, af, AltDrive::PushPull, Pull::None)
        || !gpio::init_alt(mosi, af, AltDrive::PushPull, Pull::None)
    {
        return Err(SpiError::Pin);
    }
    // SPI 高速引脚：输出速度设为 VeryHigh（OSPEEDR=11），避免默认低速边沿拖慢 SCK/MOSI。
    gpio::set_speed(sck, OutputSpeed::VeryHigh);
    gpio::set_speed(miso, OutputSpeed::VeryHigh);
    gpio::set_speed(mosi, OutputSpeed::VeryHigh);
    inst.peripheral().enable();
    let base = inst.base();
    wr(base, 0); // CR1 先清
    // CR2：DS[3:0] = 帧位宽 - 1；无 DMA/中断。
    let ds = ((cfg.data_bits as u32) - 1) & 0xF;
    wr(base + 0x04, ds << 8);
    let br = ((cfg.div_log2 - 1) as u32) & 0b111;
    let mut cr1 = br << 3 | CR1_MSTR | CR1_SSM | CR1_SSI;
    if cfg.cpha {
        cr1 |= CR1_CPHA;
    }
    if cfg.cpol {
        cr1 |= CR1_CPOL;
    }
    if cfg.bit_order == BitOrder::LsbFirst {
        cr1 |= CR1_LSBFIRST;
    }
    if cfg.data_bits == 16 {
        cr1 |= CR1_DFF;
    }
    if cfg.loopback {
        cr1 |= CR1_BIDIMODE | CR1_BIDIOE;
    }
    // 清掉上一次使用遗留的 RXNE/OVR/MODF/FRE 等状态（读 SR 再读 DR），再使能 SPE；
    // 否则旧 RXNE 会让第一次收发得到陈旧字节或触发 OVR。
    let _ = rd(base + 0x08);
    let _ = rd(base + 0x0C);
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
    /// 当前帧位宽是否为 16 位（`CR1.DFF` 读回）。
    pub fn is_16bit(&self) -> bool {
        rd(self.base) & CR1_DFF != 0
    }
    /// 数据寄存器地址（DMA 外设端口地址）。
    pub fn dr_addr(&self) -> u32 {
        self.base + 0x0C
    }

    /// 出错后的收尾：读 SR+DR 清错误标志（DR 读/写序列清 OVR），再有界等 BSY=0。
    fn recover_error(&self) {
        let base = self.base;
        let _ = rd(base + 0x08);
        let _ = rd(base + 0x0C);
        let mut n = 0u32;
        while rd(base + 0x08) & SR_BSY != 0 {
            n = n.wrapping_add(1);
            if n >= 5_000_000 {
                break;
            }
            core::hint::spin_loop();
        }
    }

    /// 16 位帧交换：等 TXE → 16 位写 DR → 等 RXNE → 16 位读 DR。
    ///
    /// 只允许在 `data_bits == 16` 的配置下使用；8 位配置返回 `Err(Config)`。
    pub fn transfer_word(&self, tx: u16) -> Result<u16, SpiError> {
        if !self.is_16bit() {
            return Err(SpiError::Config);
        }
        let base = self.base;
        let mut n = 0u32;
        while rd(base + 0x08) & SR_TXE == 0 {
            n = n.wrapping_add(1);
            if n >= 5_000_000 {
                return Err(SpiError::Timeout);
            }
            core::hint::spin_loop();
        }
        // SAFETY: 16 位帧必须用半字访问 DR（RM0090 §28.5.9：数据右对齐，16 位帧按半字访问）。
        unsafe { core::ptr::write_volatile((base + 0x0C) as *mut u16, tx) };
        let mut n = 0u32;
        loop {
            let sr = rd(base + 0x08);
            if sr & SR_ERRORS != 0 {
                self.recover_error();
                return Err(SpiError::Hardware);
            }
            if sr & SR_RXNE != 0 {
                // SAFETY: 同上，半字读 DR。
                let v = unsafe { core::ptr::read_volatile((base + 0x0C) as *const u16) };
                return Ok(v);
            }
            n = n.wrapping_add(1);
            if n >= 5_000_000 {
                return Err(SpiError::Timeout);
            }
            core::hint::spin_loop();
        }
    }

    /// 全双工交换一个字节（8 位帧）：等 TXE → 写 DR → 等 RXNE → 读 DR。返回收到的字节。
    ///
    /// 16 位帧配置下返回 `Err(Config)`（请用 [`Spi::transfer_word`]）。错误标志（OVR/MODF/FRE/
    /// CRCERR）出现时：读 SR+DR 清标志、有界等 BSY=0，再返回 `Err(Hardware)`。
    pub fn transfer_byte(&self, tx: u8) -> Result<u8, SpiError> {
        if self.is_16bit() {
            return Err(SpiError::Config);
        }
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
                self.recover_error();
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

    /// 使能/关闭 SPI 的 DMA 请求（`CR2.RXDMAEN`/`TXDMAEN`）；
    pub fn set_dma(&self, tx: bool, rx: bool) {
        let base = self.base;
        let mut cr2 = rd(base + 0x04) & !(CR2_RXDMAEN | CR2_TXDMAEN);
        if tx {
            cr2 |= CR2_TXDMAEN;
        }
        if rx {
            cr2 |= CR2_RXDMAEN;
        }
        wr(base + 0x04, cr2);
    }

    /// 关闭外设：`SPE=0`、清 CR1/CR2 配置与错误标志、关外设时钟。幂等。
    pub fn deinit(&self) {
        let base = self.base;
        wr(base, 0);
        wr(base + 0x04, 0);
        let _ = rd(base + 0x08);
        let _ = rd(base + 0x0C);
        self.inst.peripheral().disable();
        let _ = rcc::ahb1enr();
    }

    /// 回收路径：按实例做寄存器级收尾（不要求持有对象；不碰 GPIO 占用，由 HAL 释放函数负责）。
    pub fn force_deinit(inst: Instance) {
        let base = inst.base();
        wr(base, 0);
        wr(base + 0x04, 0);
        let _ = rd(base + 0x08);
        let _ = rd(base + 0x0C);
        inst.peripheral().disable();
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

/// 回收/强制关闭路径的模块级入口（按实例做寄存器级收尾）。
pub fn force_deinit(inst: Instance) {
    Spi::force_deinit(inst);
}
/// 诊断：读回实例 `CR1`（不要求持有句柄；自测/回收校验用）。
pub fn cr1_of(inst: Instance) -> u32 {
    rd(inst.base())
}

/// 诊断：读回实例 `CR2`（不要求持有句柄）。
pub fn cr2_of(inst: Instance) -> u32 {
    rd(inst.base() + 0x04)
}

/// 诊断：读回实例 `SR`（不要求持有句柄）。
pub fn sr_of(inst: Instance) -> u32 {
    rd(inst.base() + 0x08)
}

/// 诊断：写入 `CR2.DS` 并读回 `(写入值, 读回值)`（用于确认半字/字帧配置是否真的落地）。
pub fn probe_ds(inst: Instance, bits: u8) -> (u32, u32) {
    let ds = ((bits as u32).saturating_sub(1)) & 0xF;
    let v = ds << 8;
    wr(inst.base() + 0x04, v);
    (v, rd(inst.base() + 0x04))
}

/// 诊断：在 SPE=0 状态下写 `CR2.DS` 并读回，随后恢复 SPE（验证 CR2 是否只在 SPE=0 时可写）。
pub fn probe_ds_spe_off(inst: Instance, bits: u8) -> (u32, u32) {
    let base = inst.base();
    let cr1 = rd(base);
    wr(base, cr1 & !CR1_SPE);
    let ds = ((bits as u32).saturating_sub(1)) & 0xF;
    let v = ds << 8;
    wr(base + 0x04, v);
    let got = rd(base + 0x04);
    wr(base, cr1);
    (v, got)
}

/// 诊断：SPE=0 时写任意 CR2 值并读回，再恢复（返回写入值与读回值）。
pub fn probe_cr2_spe_off(inst: Instance, value: u32) -> (u32, u32) {
    let base = inst.base();
    let cr1 = rd(base);
    wr(base, cr1 & !CR1_SPE);
    wr(base + 0x04, value);
    let got = rd(base + 0x04);
    wr(base, cr1);
    (value, got)
}
