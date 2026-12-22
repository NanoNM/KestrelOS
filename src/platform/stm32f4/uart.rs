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
use crate::platform::gpio::{self, AltDrive, Pull};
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
const CR1_UE: u32 = 1 << 13;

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
    fn rcc_en(self) -> (u32, u32) {
        match self {
            Instance::Usart1 => (RCC_APB2ENR, 1 << 4),
            Instance::Usart2 => (RCC_APB1ENR, 1 << 17),
            Instance::Usart3 => (RCC_APB1ENR, 1 << 18),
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

fn enable_peripheral_clock(inst: Instance) {
    let (reg, mask) = inst.rcc_en();
    let v = rd(reg);
    if v & mask == 0 {
        wr(reg, v | mask);
        for _ in 0..64 {
            core::hint::spin_loop();
        }
    }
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
/// 顺序：GPIO 复用（AF7）→ 开外设时钟 → 按总线频率算 BRR → 写 CR1（UE|TE|RE，先不开中断）。
pub fn init(inst: Instance, tx: Pin, rx: Pin, baud: u32) -> Result<Uart, UartError> {
    if !gpio::init_alt(tx, 7, AltDrive::PushPull, Pull::None)
        || !gpio::init_alt(rx, 7, AltDrive::PushPull, Pull::Up)
    {
        return Err(UartError::Pin);
    }
    enable_peripheral_clock(inst);
    let pclk = inst.pclk_hz();
    let brr = compute_brr(pclk, baud).ok_or(UartError::Baud)?;
    let base = inst.base();
    wr(base + 0x0C, 0); // CR1：先关，避免配置过程中误发
    wr(base + 0x10, 0); // CR2：1 个停止位、无时钟输出
    wr(base + 0x14, 0); // CR3：无流控、无 DMA
    wr(base + 0x08, brr); // BRR
    wr(base + 0x0C, CR1_UE | CR1_TE | CR1_RE);
    Ok(Uart {
        inst,
        base,
        brr,
    })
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
    /// 读回 `CR1`。
    pub fn cr1(&self) -> u32 {
        rd(self.base + 0x0C)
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
    /// 使能 RXNE 中断（CR1.RXNEIE + NVIC 对应 IRQ）。中断服务函数由外设用户自行提供
    /// （当前平台还没有外设 ISR 注册表；H9/DMA 阶段再统一）。
    pub fn enable_rx_irq(&self) {
        let base = self.base;
        wr(base + 0x0C, rd(base + 0x0C) | CR1_RXNEIE);
        self.inst.irq();
        let irq = self.inst.irq();
        crate::arch::armv7m::nvic::set_priority(irq, 0x80);
        crate::arch::armv7m::nvic::enable(irq);
    }
    /// 关闭 RXNE 中断（CR1.RXNEIE + NVIC）。
    pub fn disable_rx_irq(&self) {
        let base = self.base;
        wr(base + 0x0C, rd(base + 0x0C) & !CR1_RXNEIE);
        crate::arch::armv7m::nvic::disable(self.inst.irq());
    }
    /// 诊断：引脚映射是否可用（QEMU 没有 USART 外设 → 调用 init 会返回 `UartError::Pin`）。
    pub fn pins_available() -> bool {
        let a = crate::platform::resolve(Pin::new(crate::platform::Port::A, 9));
        matches!(a, Some(PinMap { .. }))
    }
}
