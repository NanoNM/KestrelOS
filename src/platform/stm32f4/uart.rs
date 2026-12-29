//! H6：STM32F4 USART 轮询驱动（USART1/USART2/USART3，8N1，波特率由外设时钟计算）。
//!
//! # 寄存器事实（RM0090 §30）
//!
//! - 基址：USART1 `0x4001_1000`（APB2，本文用 PCLK2 = 84 MHz）；USART2 `0x4000_4400`、
//!   USART3 `0x4000_4800`（APB1，PCLK1 = 42 MHz——以 [`super::clock::info`] 读回值为准）；
//! - 偏移：`SR +0x00`、`DR +0x04`、`BRR +0x08`、`CR1 +0x0C`、`CR2 +0x10`、`CR3 +0x14`；
//! - `BRR` = `round(f_CK / baud)`（OVER8=0 时等于 16×USARTDIV：高 12 位整数、低 4 位小数），
//!   所以 `brr = (pclk + baud/2) / baud`，直接写寄存器即可；
//! - `CR1`：UE bit13、M bit12(0=8 位)、OVER8 bit15(0=16 倍过采样)、PCE bit10(0=无校验)、
//!   TE bit3、RE bit2、RXNEIE bit5、TXEIE bit7、TCIE bit6；
//! - `SR`：PE bit0、FE bit1、NE bit2、ORE bit3、IDLE bit4、RXNE bit5、TC bit6、TXE bit7。
//!
//! # 本切片的边界
//!
//! 只做**轮询**收发 + 状态读回 + 可选的 RXNE 中断使能（NVIC 经 [`crate::arch::armv7m::nvic`]）；
//! 中断驱动的收发缓冲、DMA 收发留给 H9；`embedded-hal` trait 适配留给 HAL 阶段。
//! 引脚复用由调用方用 [`crate::platform::gpio::init_alt`] 配置（USART1 TX/RX = PA9/PA10 AF7，
//! USART2 = PA2/PA3 AF7，USART3 = PB10/PB11 AF7）。

use core::ptr::{read_volatile, write_volatile};

use super::clock;
use super::pinmux;
use super::rcc::{self, Peripheral};
use crate::platform::gpio::{self, AltDrive, OutputSpeed, Pull};
use crate::platform::{Pin, PinMap};

const RCC_BASE: u32 = 0x4002_3800;
const RCC_APB1ENR: u32 = RCC_BASE + 0x40;
const RCC_APB2ENR: u32 = RCC_BASE + 0x44;

const USART1_BASE: u32 = 0x4001_1000;
const USART2_BASE: u32 = 0x4000_4400;
const USART3_BASE: u32 = 0x4000_4800;

const SR_RXNE: u32 = 1 << 5;
const SR_TC: u32 = 1 << 6;
const SR_TXE: u32 = 1 << 7;
const SR_ERRORS: u32 = (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3); // PE|FE|NE|ORE

const CR1_RE: u32 = 1 << 2;
const CR1_TE: u32 = 1 << 3;
const CR1_RXNEIE: u32 = 1 << 5;
const CR1_TCIE: u32 = 1 << 6;
const CR1_TXEIE: u32 = 1 << 7;
const CR1_PS: u32 = 1 << 9;
const CR1_PCE: u32 = 1 << 10;
const CR1_M: u32 = 1 << 12;
const CR1_UE: u32 = 1 << 13;
const CR2_STOP_2: u32 = 0b10 << 12;
const CR3_DMAR: u32 = 1 << 6;
const CR3_DMAT: u32 = 1 << 7;
const CR3_HDSEL: u32 = 1 << 3;
const SR_IDLE: u32 = 1 << 4;

/// 外设实例。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Instance {
    Usart1,
    Usart2,
    Usart3,
}

impl Instance {
    fn base(self) -> u32 {
        match self {
            Instance::Usart1 => USART1_BASE,
            Instance::Usart2 => USART2_BASE,
            Instance::Usart3 => USART3_BASE,
        }
    }
    fn peripheral(self) -> Peripheral {
        match self {
            Instance::Usart1 => Peripheral::Usart1,
            Instance::Usart2 => Peripheral::Usart2,
            Instance::Usart3 => Peripheral::Usart3,
        }
    }
    fn pinmux(self) -> pinmux::Usart {
        match self {
            Instance::Usart1 => pinmux::Usart::Usart1,
            Instance::Usart2 => pinmux::Usart::Usart2,
            Instance::Usart3 => pinmux::Usart::Usart3,
        }
    }
    /// 实例下标 0..2（中断适配器的静态数组索引）。
    pub const fn index(self) -> usize {
        match self {
            Instance::Usart1 => 0,
            Instance::Usart2 => 1,
            Instance::Usart3 => 2,
        }
    }
    /// 外设所在总线时钟（USART1 在 APB2，USART2/3 在 APB1）——**运行期读回**，随 H2 回退自适应。
    fn pclk_hz(self) -> u32 {
        let info = clock::info();
        match self {
            Instance::Usart1 => info.pclk2_hz,
            Instance::Usart2 | Instance::Usart3 => info.pclk1_hz,
        }
    }
    /// NVIC 中断号（STM32F4：USART1=37、USART2=38、USART3=39）。
    pub fn irq(&self) -> u16 {
        match self {
            Instance::Usart1 => 37,
            Instance::Usart2 => 38,
            Instance::Usart3 => 39,
        }
    }
}

/// 初始化错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UartError {
    /// 平台不认识 TX/RX 引脚（例如在 QEMU 上）。
    Pin,
    /// 波特率超出外设能表示的范围（BRR 溢出或为 0）。
    Baud,
    /// 帧格式组合不被该平台支持（M3-3：目前 8/9 数据位 × 无/偶/奇校验 × 1/2 停止位全部支持）。
    Config,
}

/// 一个已初始化的 USART（零成本句柄：仅保存实例与基址）。
// M1.2：句柄 `!Copy`/`!Clone`（唯一所有者）；平台驱动只保存寄存器视图。
#[derive(Debug)]
pub struct Uart {
    inst: Instance,
    base: u32,
    brr: u32,
}

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: USART 外设寄存器固定地址，读写由调用方保证已使能时钟。
    unsafe { read_volatile(addr as *const u32) }
}
#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

/// 把 `pclk` 与 `baud` 换算成 `BRR` 寄存器值（= round(pclk / baud)）；超出表示范围返回 `None`。
pub fn compute_brr(pclk: u32, baud: u32) -> Option<u32> {
    if baud == 0 || pclk == 0 {
        return None;
    }
    let brr = (pclk + baud / 2) / baud;
    // OVER8=0：USARTDIV = BRR / 16，整数部分至少为 1（BRR ≥ 16），且整体不超过 16 位字段。
    if brr < 16 || brr > 0xFFFF {
        return None;
    }
    Some(brr)
}

/// H6：初始化 `inst` 为 8N1、`baud` 波特，并把 `tx`/`rx` 配成 AF7 复用推挽。
///
/// 等价于 [`init_cfg`] 传入 `UartConfig::new(baud)`（保持 M3-3 之前的调用方不变）。
pub fn init(inst: Instance, tx: Pin, rx: Pin, baud: u32) -> Result<Uart, UartError> {
    init_cfg(inst, tx, rx, crate::platform::config::UartConfig::new(baud))
}

/// M3-3：按完整帧配置初始化 USART（数据位宽/校验/停止位 + 波特率，`OVER8` 固定为 0）。
///
/// 寄存器映射（RM0090 §30.6.4/§30.6.5）：
/// - `CR1.M` = 数据位宽（0 = 8 位，1 = 9 位；启用校验时最高位由硬件替换为校验位）；
/// - `CR1.PCE` = 校验使能，`CR1.PS` = 0 偶校验 / 1 奇校验；
/// - `CR2.STOP` = `00` 1 个停止位 / `10` 2 个停止位。
///
/// 顺序：先校验（引脚复用表 + BRR + 帧格式）再动寄存器；`UE/TE/RE` 最后一起打开。
pub fn init_cfg(
    inst: Instance,
    tx: Pin,
    rx: Pin,
    cfg: crate::platform::config::UartConfig,
) -> Result<Uart, UartError> {
    use crate::platform::config::{Parity, StopBits, WordBits};
    // 校验先于寄存器写：实例-引脚复用表（pinmux）与波特率换算都不合法时不触碰 GPIO/RCC/USART。
    if !pinmux::usart_pins(inst.pinmux(), tx, rx) {
        return Err(UartError::Pin);
    }
    let pclk = inst.pclk_hz();
    let brr = compute_brr(pclk, cfg.baud).ok_or(UartError::Baud)?;
    let mut cr1_frame = 0u32;
    if matches!(cfg.word_bits, WordBits::Bits9) {
        cr1_frame |= CR1_M;
    }
    match cfg.parity {
        Parity::None => {}
        Parity::Even => cr1_frame |= CR1_PCE,
        Parity::Odd => cr1_frame |= CR1_PCE | CR1_PS,
    }
    let cr2_frame = match cfg.stop_bits {
        StopBits::One => 0u32,
        StopBits::Two => CR2_STOP_2,
    };
    let af = pinmux::af_for_usart(inst.pinmux());
    if !gpio::init_alt(tx, af, AltDrive::PushPull, Pull::None)
        || !gpio::init_alt(rx, af, AltDrive::PushPull, Pull::Up)
    {
        return Err(UartError::Pin);
    }
    gpio::set_speed(tx, OutputSpeed::Medium);
    gpio::set_speed(rx, OutputSpeed::Medium);
    inst.peripheral().enable();
    let base = inst.base();
    wr(base + 0x0C, 0); // CR1：先关，避免配置过程中误发
    wr(base + 0x10, cr2_frame); // CR2：停止位、无时钟输出
    wr(base + 0x14, 0); // CR3：无流控、无 DMA
    wr(base + 0x08, brr); // BRR
    wr(base + 0x0C, CR1_UE | CR1_TE | CR1_RE | cr1_frame);
    Ok(Uart { inst, base, brr })
}

/// 一次 RX 轮询/中断服务的结果。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct RxEvent {
    /// 取到的字节（RXNE 置位并读了 DR）。
    pub byte: Option<u8>,
    /// 读 DR 前观察到的错误位图（PE bit0 | FE bit1 | NE bit2 | ORE bit3）。
    pub errors: u32,
}

/// 中断服务用：读 SR；RXNE 就取 DR；有错误位也读 DR 以清标志并返回错误位图。
///
/// 只做两次寄存器读（有界）；可在 ISR 中调用。`errors` 是 `SR & (PE|FE|NE|ORE)` 的原始位图。
pub fn irq_rx_event(inst: Instance) -> RxEvent {
    let base = inst.base();
    let sr = rd(base);
    let errors = sr & SR_ERRORS;
    if sr & SR_RXNE != 0 {
        let b = (rd(base + 0x04) & 0xFF) as u8;
        RxEvent {
            byte: Some(b),
            errors,
        }
    } else if errors != 0 {
        // 只有错误没有 RXNE：读 DR 清错误标志（丢弃无效数据）。
        let _ = rd(base + 0x04);
        RxEvent {
            byte: None,
            errors,
        }
    } else {
        RxEvent {
            byte: None,
            errors: 0,
        }
    }
}

/// 中断服务用：发送保持寄存器是否空（TXE）。
pub fn irq_tx_ready(inst: Instance) -> bool {
    rd(inst.base()) & SR_TXE != 0
}

/// 中断服务用：写一个字节到 DR（调用方已确认 TXE）。
pub fn irq_write_tx(inst: Instance, byte: u8) {
    wr(inst.base() + 0x04, (byte as u32) & 0xFF);
}

/// 使能/关闭 RXNE（bit5）与 TXE（bit7）中断源（只改 CR1 的这两位）。
pub fn irq_set_enables(inst: Instance, rx: bool, tx: bool) {
    let base = inst.base();
    let mut cr1 = rd(base + 0x0C) & !(CR1_RXNEIE | CR1_TXEIE);
    if rx {
        cr1 |= CR1_RXNEIE;
    }
    if tx {
        cr1 |= CR1_TXEIE;
    }
    wr(base + 0x0C, cr1);
}

/// 清除指定错误标志位（写 0 清 PE/FE/NE/ORE；RXNE 不受影响）。
pub fn clear_error_flags(inst: Instance, errors: u32) {
    let base = inst.base();
    let sr = rd(base);
    wr(base, sr & !(errors & SR_ERRORS));
}

impl Uart {
    /// 外设实例。
    #[inline]
    pub fn instance(&self) -> Instance {
        self.inst
    }
    /// 写入的 BRR 值（读回硬件寄存器）。
    #[inline]
    pub fn brr(&self) -> u32 {
        rd(self.base + 0x08)
    }
    /// 由 BRR 反推的实际波特率（`pclk / BRR`，四舍五入到整数）。
    pub fn effective_baud(&self) -> u32 {
        let pclk = self.inst.pclk_hz();
        let brr = self.brr().max(1);
        (pclk + brr / 2) / brr
    }
    /// 读回 `SR` 状态寄存器（TXE/TC/RXNE/ORE/FE/NE/PE）。
    pub fn status(&self) -> u32 {
        rd(self.base)
    }
    /// 接收寄存器是否就绪（SR.RXNE）——`embedded_io::ReadReady` 适配用。
    pub fn rx_ready(&self) -> bool {
        self.status() & SR_RXNE != 0
    }
    /// 发送寄存器是否可写（SR.TXE）——`embedded_io::WriteReady` 适配用。
    pub fn tx_ready(&self) -> bool {
        self.status() & SR_TXE != 0
    }
    /// 读回 `CR1`。
    pub fn cr1(&self) -> u32 {
        rd(self.base + 0x0C)
    }
    /// 读回 `CR2`（M3-3：停止位配置核对用）。
    pub fn cr2(&self) -> u32 {
        rd(self.base + 0x10)
    }
    /// 发送一个字节（等 TXE，再写 DR），带回自旋上限。返回 `false` 表示 TXE 超时。
    pub fn write_byte(&self, b: u8) -> bool {
        let mut n = 0u32;
        while rd(self.base) & SR_TXE == 0 {
            n = n.wrapping_add(1);
            if n >= 20_000_000 {
                return false;
            }
            core::hint::spin_loop();
        }
        wr(self.base + 0x04, (b as u32) & 0xFF);
        true
    }
    /// 等到发送完成（`TC` 置位）。返回是否在自旋上限内置位。
    pub fn flush(&self) -> bool {
        let mut n = 0u32;
        while rd(self.base) & SR_TC == 0 {
            n = n.wrapping_add(1);
            if n >= 20_000_000 {
                return false;
            }
            core::hint::spin_loop();
        }
        true
    }
    /// 非阻塞读：有数据（RXNE）就取出一个字节，否则 `None`。
    pub fn try_read_byte(&self) -> Option<u8> {
        if rd(self.base) & SR_RXNE != 0 {
            Some((rd(self.base + 0x04) & 0xFF) as u8)
        } else {
            None
        }
    }
    /// 阻塞读（带自旋上限）：等到 RXNE 取一个字节；超时或出现帧/噪声/溢出错误返回 `None`。
    pub fn read_byte_timeout(&self, spin_limit: u32) -> Option<u8> {
        let mut n = 0u32;
        loop {
            let sr = rd(self.base);
            if sr & SR_ERRORS != 0 {
                // 清除错误标志（读 SR + 读 DR 的序列会清 RXNE/FE 等；此处直接读 DR 丢弃）
                let _ = rd(self.base + 0x04);
                return None;
            }
            if sr & SR_RXNE != 0 {
                return Some((rd(self.base + 0x04) & 0xFF) as u8);
            }
            n = n.wrapping_add(1);
            if n >= spin_limit {
                return None;
            }
            core::hint::spin_loop();
        }
    }
    /// 发送一段字节；返回实际写入 DR 的字节数（TXE 超时会提前停止）。
    pub fn write(&self, data: &[u8]) -> usize {
        let mut sent = 0;
        for &b in data {
            if !self.write_byte(b) {
                break;
            }
            sent += 1;
        }
        sent
    }
    /// 数据寄存器地址（DMA 外设端口地址）。
    pub fn dr_addr(&self) -> u32 {
        self.base + 0x04
    }
    /// 读回 `SR`（原始）。
    #[inline]
    pub fn sr(&self) -> u32 {
        rd(self.base)
    }
    /// 读回 `CR3`（DMA/半双工/流控位）。
    #[inline]
    pub fn cr3(&self) -> u32 {
        rd(self.base + 0x14)
    }
    /// 使能/关闭**单线半双工**模式（`CR3.HDSEL`）：TX 引脚在 idle 时高阻，且 RX 在芯片内部
    /// 连到 TX（RM0090 §30.3.5）。这是真实工作模式，也可用于无外部短接的自收验证。
    ///
    /// 注意：真正的单线半双工总线通常要求 TX 引脚配置为**开漏+上拉**（多从共享）；本驱动
    /// 初始化的是推挽（点对点/自收验证足够）。切换模式不影响已使能的 UE/TE/RE。
    pub fn set_half_duplex(&self, enable: bool) {
        let cr3 = rd(self.base + 0x14);
        wr(self.base + 0x14, if enable { cr3 | CR3_HDSEL } else { cr3 & !CR3_HDSEL });
    }
    /// 使能/关闭 DMA 发送（`CR3.DMAT`）与 DMA 接收（`CR3.DMAR`）请求。
    pub fn set_dma(&self, tx: bool, rx: bool) {
        let base = self.base;
        let mut cr3 = rd(base + 0x14) & !(CR3_DMAT | CR3_DMAR);
        if tx {
            cr3 |= CR3_DMAT;
        }
        if rx {
            cr3 |= CR3_DMAR;
        }
        wr(base + 0x14, cr3);
    }
    /// 空闲线检测标志（`SR.IDLE`）是否置位。清它需要读 SR 再读 DR。
    pub fn idle_pending(&self) -> bool {
        rd(self.base) & SR_IDLE != 0
    }
    /// 清 IDLE 标志：读 SR 再读 DR（会丢弃 RDR 中可能残留的一个字节；DMA 接收时 RDR 已由 DMA 取走）。
    pub fn clear_idle(&self) {
        let _ = rd(self.base);
        let _ = rd(self.base + 0x04);
    }
    /// 关闭外设：清 CR1（UE/TE/RE 与全部中断使能）、CR3（DMA/半双工）、关时钟。幂等。
    pub fn deinit(&self) {
        let base = self.base;
        wr(base + 0x0C, 0);
        wr(base + 0x14, 0);
        wr(base + 0x08, 0);
        self.inst.peripheral().disable();
        let _ = rcc::apb1enr();
    }
    /// 回收路径：只清 DMA 请求位（DMAT/DMAR），不动其它配置。
    pub fn force_dma_off(inst: Instance) {
        let base = inst.base();
        wr(base + 0x14, rd(base + 0x14) & !(CR3_DMAT | CR3_DMAR));
    }
    /// 回收路径：按实例做寄存器级收尾（不要求持有对象）。
    pub fn force_deinit(inst: Instance) {
        let base = inst.base();
        wr(base + 0x0C, 0);
        wr(base + 0x14, 0);
        inst.peripheral().disable();
    }
    /// 诊断：引脚映射是否可用（QEMU 没有 USART 外设 → 调用 init 会返回 `UartError::Pin`）。
    pub fn pins_available() -> bool {
        let a = crate::platform::resolve(Pin::new(crate::platform::Port::A, 9));
        matches!(a, Some(PinMap { .. }))
    }
}

/// 回收/强制关闭路径的模块级入口：只清 DMA 请求位（DMAT/DMAR）。
pub fn force_dma_off(inst: Instance) {
    Uart::force_dma_off(inst);
}

/// 回收/强制关闭路径的模块级入口：关 USART 并关时钟。
pub fn force_deinit(inst: Instance) {
    Uart::force_deinit(inst);
}
/// 诊断：读回实例 `CR1`（不要求持有句柄）。
pub fn cr1_of(inst: Instance) -> u32 {
    rd(inst.base() + 0x0C)
}

/// 诊断：读回实例 `CR3`。
pub fn cr3_of(inst: Instance) -> u32 {
    rd(inst.base() + 0x14)
}
