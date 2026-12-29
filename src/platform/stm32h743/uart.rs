//! STM32H743 USART/UART（USART v2 + FIFO 扩展寄存器）—— 轮询收发最小实现。
//!
//! 2026-12-26 新增（H7 全层级完善阶段）。**未实机验证**（板子没有接任何串口设备，
//! 见 `docs/architecture/f4-h7-support-matrix.md`）。
//!
//! # 硬件事实（RM0433 §47；偏移核对自 libopencm3 `usart_common_v2.h` / `usart_common_fifos.h`）
//!
//! | 实例 | 基址 | 总线 | 内核时钟选择（RCC_D2CCIP2R） | RCC 使能位 |
//! | --- | --- | --- | --- | --- |
//! | USART1 | 0x4001_1000 | APB2 | `USART16910SEL`（bit5:3） | APB2ENR bit4 |
//! | USART6 | 0x4001_1400 | APB2 | `USART16910SEL`（bit5:3） | APB2ENR bit5 |
//! | USART2 | 0x4000_4400 | APB1 | `USART234578SEL`（bit2:0） | APB1LENR bit17 |
//! | USART3 | 0x4000_4800 | APB1 | 同上 | APB1LENR bit18 |
//! | UART4  | 0x4000_4C00 | APB1 | 同上 | APB1LENR bit19 |
//! | UART5  | 0x4000_5000 | APB1 | 同上 | APB1LENR bit20 |
//! | UART7  | 0x4000_7800 | APB1 | 同上 | APB1LENR bit30 |
//! | UART8  | 0x4000_7C00 | APB1 | 同上 | APB1LENR bit31 |
//!
//! 内核时钟选择值：`0` = PCLK1（USART234578）/ PCLK2（USART16910）、`1` = pll2_q、
//! `2` = pll3_q、`3` = HSI（64 MHz）、`4` = CSI、`5` = LSE。本驱动初始化时**显式写 0**
//! （PCLK 路径），因此 BRR 由 `clock::info()` 运行时读回的 PCLK 算出，不查常量表。
//!
//! 寄存器偏移：CR1 +0x00、CR2 +0x04、CR3 +0x08、BRR +0x0C、ISR +0x1C、ICR +0x20、
//! RDR +0x24、TDR +0x28、PRESC +0x2C。寄存器位见下方常量。
//!
//! # 范围（如实）
//!
//! - 只做 **8N1 轮询**：`init()` 固定 `OVER8=0`、`M0=0`（8 位）、无校验、1 停止位、
//!   `FIFOEN=0`（legacy 模式，`RXNE`/`TXE` 语义与 F4 一致）。帧格式/校验/2 停止位留给
//!   `init_cfg()`（`platform::config::UartConfig`）。
//! - **没有**中断驱动（无 RXNEIE/TXEIE、无 IRQ handler）与 **没有** DMA（`CR3.DMAR/DMAT` 恒 0）。
//! - 没有任何实机收发证据；`BRR` 只做了数学换算与寄存器读回，真实波特率误差未测。

use core::ptr::{read_volatile, write_volatile};

use crate::platform::Pin;

use super::{clock, gpio, pinmux, rcc};

// ---- 实例 ------------------------------------------------------------------

const USART1_BASE: u32 = 0x4001_1000;
const USART6_BASE: u32 = 0x4001_1400;
const USART2_BASE: u32 = 0x4000_4400;
const USART3_BASE: u32 = 0x4000_4800;
const UART4_BASE: u32 = 0x4000_4C00;
const UART5_BASE: u32 = 0x4000_5000;
const UART7_BASE: u32 = 0x4000_7800;
const UART8_BASE: u32 = 0x4000_7C00;

/// USART/UART 实例（USART1..USART3、UART4/5、USART6、UART7/8）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Instance {
    Usart1,
    Usart2,
    Usart3,
    Uart4,
    Uart5,
    Usart6,
    Uart7,
    Uart8,
}

impl Instance {
    /// 寄存器基址。
    pub fn base(self) -> u32 {
        match self {
            Instance::Usart1 => USART1_BASE,
            Instance::Usart2 => USART2_BASE,
            Instance::Usart3 => USART3_BASE,
            Instance::Uart4 => UART4_BASE,
            Instance::Uart5 => UART5_BASE,
            Instance::Usart6 => USART6_BASE,
            Instance::Uart7 => UART7_BASE,
            Instance::Uart8 => UART8_BASE,
        }
    }

    /// 序号 1..=8（与 `rcc` / HAL 注册表一致）。
    pub fn index(self) -> u8 {
        match self {
            Instance::Usart1 => 1,
            Instance::Usart2 => 2,
            Instance::Usart3 => 3,
            Instance::Uart4 => 4,
            Instance::Uart5 => 5,
            Instance::Usart6 => 6,
            Instance::Uart7 => 7,
            Instance::Uart8 => 8,
        }
    }

    /// 该实例挂在哪条 APB 上（`true` = APB2 → 内核时钟归属 `USART16910SEL`）。
    fn on_apb2(self) -> bool {
        matches!(self, Instance::Usart1 | Instance::Usart6)
    }

    fn peripheral(self) -> rcc::Peripheral {
        match self {
            Instance::Usart1 => rcc::Peripheral::Usart1,
            Instance::Usart2 => rcc::Peripheral::Usart2,
            Instance::Usart3 => rcc::Peripheral::Usart3,
            Instance::Uart4 => rcc::Peripheral::Uart4,
            Instance::Uart5 => rcc::Peripheral::Uart5,
            Instance::Usart6 => rcc::Peripheral::Usart6,
            Instance::Uart7 => rcc::Peripheral::Uart7,
            Instance::Uart8 => rcc::Peripheral::Uart8,
        }
    }

    fn pinmux(self) -> pinmux::Usart {
        match self {
            Instance::Usart1 => pinmux::Usart::Usart1,
            Instance::Usart2 => pinmux::Usart::Usart2,
            Instance::Usart3 => pinmux::Usart::Usart3,
            Instance::Uart4 => pinmux::Usart::Uart4,
            Instance::Uart5 => pinmux::Usart::Uart5,
            Instance::Usart6 => pinmux::Usart::Usart6,
            Instance::Uart7 => pinmux::Usart::Uart7,
            Instance::Uart8 => pinmux::Usart::Uart8,
        }
    }
}

// ---- 寄存器偏移与位域（USART v2） -------------------------------------------

const CR1: u32 = 0x00;
const CR2: u32 = 0x04;
const CR3: u32 = 0x08;
const BRR: u32 = 0x0C;
const ISR: u32 = 0x1C;
const ICR: u32 = 0x20;
const RDR: u32 = 0x24;
const TDR: u32 = 0x28;
const PRESC: u32 = 0x2C;

/// `CR1.UE`（bit0）：外设使能。
const CR1_UE: u32 = 1 << 0;
/// `CR1.RE`（bit2）：接收使能。
const CR1_RE: u32 = 1 << 2;
/// `CR1.TE`（bit3）：发送使能。
const CR1_TE: u32 = 1 << 3;
/// `CR1.PCE`（bit10）：校验使能；`CR1.PS`（bit9）：0 偶 / 1 奇。
const CR1_PCE: u32 = 1 << 10;
pub const CR1_PS: u32 = 1 << 9;
/// `CR1.M0`（bit12）：0 = 8 位（+ M1 位见下）。
const CR1_M0: u32 = 1 << 12;
/// `CR1.M1`（bit28）：与 `M0` 合成字长。
pub const CR1_M1: u32 = 1 << 28;
/// `CR2.STOP`（bits 13:12）：`00` 1 停止位 / `10` 2 停止位。
const CR2_STOP_SHIFT: u32 = 12;
const CR2_STOP_2: u32 = 0b10 << CR2_STOP_SHIFT;

/// `ISR`：`PE`(0)、`FE`(1)、`NF`(2)、`ORE`(3)、`IDLE`(4)、`RXNE`(5)、`TC`(6)、`TXE`(7)、
/// `TEACK`(21)、`REACK`(22)。
const ISR_RXNE: u32 = 1 << 5;
const ISR_TC: u32 = 1 << 6;
const ISR_TXE: u32 = 1 << 7;
const ISR_TEACK: u32 = 1 << 21;
const ISR_REACK: u32 = 1 << 22;
/// 错误标志集合：`PE|FE|NF|ORE`。
const ISR_ERR_MASK: u32 = 0x0F;

/// `ICR` 清除位：`PECF`(0)、`FECF`(1)、`NCF`(2)、`ORECF`(3)、`IDLECF`(4)、`TCCF`(6)。
const ICR_ALL: u32 = (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 6);

/// 每字节等待 `TXE` 的自旋上限（F4 同口径 2×10⁷；64 MHz 下约 0.3 s）。
const TX_SPINS: u32 = 20_000_000;
/// 等 `TEACK/REACK` 的自旋上限。
const ACK_SPINS: u32 = 1_000_000;

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: USART 寄存器固定地址；调用方保证外设时钟已使能。
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

// ---- 内核时钟 ---------------------------------------------------------------

const RCC_D2CCIP2R: u32 = 0x5802_4400 + 0x054;
const USART234578SEL_SHIFT: u32 = 0;
const USART16910SEL_SHIFT: u32 = 3;
const USART_SEL_MASK: u32 = 0x7;

/// 把该实例的内核时钟选择器写成 `sel`（`0` = PCLK，`3` = HSI）。
fn set_kernel_select(inst: Instance, sel: u32) {
    let shift = if inst.on_apb2() {
        USART16910SEL_SHIFT
    } else {
        USART234578SEL_SHIFT
    };
    let v = rd(RCC_D2CCIP2R);
    wr(
        RCC_D2CCIP2R,
        (v & !(USART_SEL_MASK << shift)) | ((sel & USART_SEL_MASK) << shift),
    );
}

/// 该实例当前的内核时钟（Hz）：读 `RCC_D2CCIP2R` 的选择器再换算。
///
/// `0` = PCLK1/PCLK2（`clock::info()` 运行时读回）；`3` = HSI 64 MHz；`4` = CSI 4 MHz；
/// `5` = LSE 32768 Hz；`1`/`2`（pll2_q/pll3_q）**未建模** → 返回 `0`（调用方据此拒绝，
/// 不猜频率）。
pub fn kernel_clock_hz(inst: Instance) -> u32 {
    let shift = if inst.on_apb2() {
        USART16910SEL_SHIFT
    } else {
        USART234578SEL_SHIFT
    };
    let sel = (rd(RCC_D2CCIP2R) >> shift) & USART_SEL_MASK;
    match sel {
        0 => {
            let info = clock::info();
            if inst.on_apb2() {
                info.pclk2_hz
            } else {
                info.pclk1_hz
            }
        }
        3 => clock::HSI_HZ,
        4 => 4_000_000,
        5 => 32_768,
        _ => 0,
    }
}

// ---- 错误与配置 -------------------------------------------------------------

/// UART 平台错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UartError {
    /// `(tx, rx)` 不是该实例的合法复用引脚（`pinmux` 表拒绝）。
    Pin,
    /// 波特率不可达（`BRR` 为 0 或超过 16 位，或内核时钟未知）。
    Baud,
    /// 使能后 `TEACK/REACK` 未在自旋上限内回执（时钟门控/使能未生效）。
    Ack,
    /// 帧格式本驱动不支持（非 8/9 位、无校验、1 停止位的组合以外的配置）。
    Frame,
}

/// `compute_brr(pclk, baud)`：`OVER8=0`（16× 过采样）下 `BRR = round(pclk/baud)`，
/// 即 USARTDIV 的 12.4 定点表示（RM0433 §47.7.4）。
pub fn compute_brr(kernel_hz: u32, baud: u32) -> Option<u32> {
    if baud == 0 || kernel_hz == 0 {
        return None;
    }
    let brr = (kernel_hz as u64 + (baud as u64) / 2) / baud as u64;
    if brr == 0 || brr > 0xFFFF {
        return None;
    }
    Some(brr as u32)
}

/// 已初始化的串口（`!Copy`）。
#[derive(Debug)]
pub struct Uart {
    inst: Instance,
    base: u32,
    brr: u32,
    kernel_hz: u32,
    baud: u32,
}

/// 以 8N1 初始化 `inst` 的 `tx`/`rx` 引脚上的串口（等价于 `init_cfg(.., UartConfig::new(baud))`）。
pub fn init(inst: Instance, tx: Pin, rx: Pin, baud: u32) -> Result<Uart, UartError> {
    init_cfg(inst, tx, rx, crate::platform::config::UartConfig::new(baud))
}

/// 按完整帧配置初始化串口（`OVER8` 固定 0、`FIFOEN` 固定 0）。
pub fn init_cfg(
    inst: Instance,
    tx: Pin,
    rx: Pin,
    cfg: crate::platform::config::UartConfig,
) -> Result<Uart, UartError> {
    use crate::platform::config::{Parity, StopBits, WordBits};
    // 先把所有可能失败的条件判断完，再动引脚/外设寄存器（避免半初始化状态）。
    let af = pinmux::af_for_usart(inst.pinmux(), tx, rx).ok_or(UartError::Pin)?;
    // 内核时钟选 PCLK（寄存器复位默认值；显式写以消除其它驱动残留的选择）。
    set_kernel_select(inst, 0);
    let kernel_hz = kernel_clock_hz(inst);
    let brr = compute_brr(kernel_hz, cfg.baud).ok_or(UartError::Baud)?;
    let mut cr1_frame = 0u32;
    let mut cr2_frame = 0u32;
    match (cfg.word_bits, cfg.parity, cfg.stop_bits) {
        (WordBits::Bits8, Parity::None, StopBits::One) => {}
        (WordBits::Bits8, Parity::None, StopBits::Two) => cr2_frame = CR2_STOP_2,
        (WordBits::Bits9, Parity::None, StopBits::One) => cr1_frame = CR1_M0,
        (WordBits::Bits9, Parity::None, StopBits::Two) => {
            cr1_frame = CR1_M0;
            cr2_frame = CR2_STOP_2;
        }
        (WordBits::Bits8, Parity::Even, StopBits::One) => cr1_frame = CR1_PCE,
        (WordBits::Bits8, Parity::Odd, StopBits::One) => cr1_frame = CR1_PCE | CR1_PS,
        // 表里没列的组合（9 位 + 校验、带校验 + 2 停止位）本驱动不声称支持。
        _ => return Err(UartError::Frame),
    }
    if !gpio::init_alt(
        tx,
        af,
        gpio::AltDrive::PushPull,
        gpio::Pull::None,
        gpio::OutputSpeed::Medium,
    ) || !gpio::init_alt(
        rx,
        af,
        gpio::AltDrive::PushPull,
        gpio::Pull::Up,
        gpio::OutputSpeed::Medium,
    ) {
        return Err(UartError::Pin);
    }
    inst.peripheral().enable();
    let base = inst.base();
    wr(base + CR1, 0); // 先关外设
    wr(base + CR2, cr2_frame); // 停止位，无时钟输出
    wr(base + CR3, 0); // 无流控 / 无 DMA / 无半双工
    wr(base + PRESC, 0); // 预分频 1（`PRESCALER=0`）
    wr(base + BRR, brr);
    wr(base + ICR, ICR_ALL); // 清挂起标志（含 ORE）
    wr(base + CR1, CR1_UE | CR1_TE | CR1_RE | cr1_frame);
    // TEACK/REACK 回执：没有它说明外设时钟或使能没生效（有界等待，不无限自旋）。
    let mut n = 0u32;
    while rd(base + ISR) & (ISR_TEACK | ISR_REACK) != (ISR_TEACK | ISR_REACK) {
        n = n.wrapping_add(1);
        if n >= ACK_SPINS {
            wr(base + CR1, 0);
            inst.peripheral().disable();
            return Err(UartError::Ack);
        }
        core::hint::spin_loop();
    }
    Ok(Uart {
        inst,
        base,
        brr,
        kernel_hz,
        baud: cfg.baud,
    })
}

impl Uart {
    /// 实例。
    pub fn instance(&self) -> Instance {
        self.inst
    }

    /// 写入的 `BRR` 值。
    pub fn brr(&self) -> u32 {
        self.brr
    }

    /// 计算 `BRR` 用的内核时钟（Hz）。
    pub fn kernel_hz(&self) -> u32 {
        self.kernel_hz
    }

    /// 按 `BRR` 反算的实际波特率（`kernel_hz / brr`）。
    pub fn effective_baud(&self) -> u32 {
        if self.brr == 0 {
            0
        } else {
            self.kernel_hz / self.brr
        }
    }

    /// 请求的波特率。
    pub fn baud(&self) -> u32 {
        self.baud
    }

    /// `ISR` 原值（诊断）。
    pub fn status(&self) -> u32 {
        rd(self.base + ISR)
    }

    /// `CR1` 原值（读回校验）。
    pub fn cr1(&self) -> u32 {
        rd(self.base + CR1)
    }

    /// `CR2` 原值。
    pub fn cr2(&self) -> u32 {
        rd(self.base + CR2)
    }

    /// 接收数据就绪（`ISR.RXNE`）。
    pub fn rx_ready(&self) -> bool {
        rd(self.base + ISR) & ISR_RXNE != 0
    }

    /// 发送数据寄存器空（`ISR.TXE`）。
    pub fn tx_ready(&self) -> bool {
        rd(self.base + ISR) & ISR_TXE != 0
    }

    /// 溢出（`ISR.ORE`）——上一次读之前有新字节到来未被取走。
    pub fn overrun(&self) -> bool {
        rd(self.base + ISR) & (1 << 3) != 0
    }

    /// 错误标志集合（`PE|FE|NF|ORE`）。
    pub fn errors(&self) -> u32 {
        rd(self.base + ISR) & ISR_ERR_MASK
    }

    /// 清除全部错误/空闲/发送完成标志。
    pub fn clear_errors(&self) {
        wr(self.base + ICR, ICR_ALL);
    }

    /// 写一个字节：等 `TXE`（有界）后写 `TDR`。`false` = 自旋超限。
    pub fn write_byte(&self, b: u8) -> bool {
        let mut n = 0u32;
        while rd(self.base + ISR) & ISR_TXE == 0 {
            n = n.wrapping_add(1);
            if n >= TX_SPINS {
                return false;
            }
            core::hint::spin_loop();
        }
        wr(self.base + TDR, (b as u32) & 0xFF);
        true
    }

    /// 写一段字节；返回实际写入的字节数（遇到超限即停止）。
    pub fn write(&self, data: &[u8]) -> usize {
        let mut n = 0;
        for &b in data {
            if !self.write_byte(b) {
                break;
            }
            n += 1;
        }
        n
    }

    /// 等发送完成（`ISR.TC`）。`false` = 自旋超限。
    pub fn flush(&self) -> bool {
        let mut n = 0u32;
        while rd(self.base + ISR) & ISR_TC == 0 {
            n = n.wrapping_add(1);
            if n >= TX_SPINS {
                return false;
            }
            core::hint::spin_loop();
        }
        true
    }

    /// 非阻塞读：`RXNE` 为 0 → `None`（不清 ORE；`ORE` 由 [`Uart::clear_errors`] 清）。
    pub fn try_read_byte(&self) -> Option<u8> {
        if rd(self.base + ISR) & ISR_RXNE == 0 {
            return None;
        }
        Some((rd(self.base + RDR) & 0xFF) as u8)
    }

    /// 有界自旋读一个字节（`spins` 是自旋次数上限；`0` 等价于 `try_read_byte`）。
    pub fn read_byte_timeout(&self, spins: u32) -> Option<u8> {
        let mut n = 0u32;
        loop {
            if let Some(b) = self.try_read_byte() {
                return Some(b);
            }
            n = n.wrapping_add(1);
            if n >= spins {
                return None;
            }
            core::hint::spin_loop();
        }
    }

    /// 关闭外设：`CR1=0`（清 UE/TE/RE）+ 关时钟门控。引脚恢复由 HAL 层 `close()` 负责。
    pub fn deinit(&self) {
        wr(self.base + CR1, 0);
        wr(self.base + CR3, 0);
        wr(self.base + ICR, ICR_ALL);
        self.inst.peripheral().disable();
    }
}
