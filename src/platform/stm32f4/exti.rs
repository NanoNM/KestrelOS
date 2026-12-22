//! M2-05：STM32F4 EXTI（外部中断/事件控制器）驱动 —— GPIO 边沿中断的寄存器层。
//!
//! # 寄存器事实（RM0090 §12 / §9.2.6）
//!
//! - `EXTI` 基址 `0x4001_3C00`：`IMR +0x00`（中断屏蔽）、`EMR +0x04`（事件屏蔽）、
//!   `RTSR +0x08`（上升沿触发）、`FTSR +0x0C`（下降沿触发）、`SWIER +0x10`（软件触发，写 1
//!   置对应挂起位）、`PR +0x14`（挂起位，写 1 清除）。
//! - `SYSCFG` 基址 `0x4001_3800`：`EXTICR1..4` 在 `+0x08..+0x14`，每根 EXTI 线 4 位，
//!   值 0=A、1=B … 8=I（F405/F407 只有 GPIOA..I）。
//! - 时钟：`RCC_APB2ENR.SYSCFGEN` bit14（EXTI 本身无门控位）。
//! - 线 ↔ 引脚：`EXTIx` 只能接 `P?x`（同一引脚号）；IRQ 号：线 0..4 → 6..10；线 5..9 → 23；
//!   线 10..15 → 40。
//!
//! # 所有权与生命周期
//!
//! [`Exti`] 是 `!Copy` 的线句柄：`init` 配置该线的端口选择与触发沿，`Drop` 屏蔽该线并清挂起位
//! （不触碰 SYSCFG 中属于其它线的字段）。NVIC 侧（占用/使能/优先级/handler）由 HAL
//! `IrqLine`/`ExtiInput` 负责；本模块只做 EXTI/SYSCFG 寄存器。
//!
//! 单核、任务/初始化上下文使用；`clear_pending`/`is_pending` 可在 ISR 中调用（单次寄存器访问）。

use core::ptr::{read_volatile, write_volatile};

use super::rcc::{self, Peripheral};
use crate::platform::Port;

const EXTI_BASE: u32 = 0x4001_3C00;
const EXTI_IMR: u32 = EXTI_BASE;
const EXTI_RTSR: u32 = EXTI_BASE + 0x08;
const EXTI_FTSR: u32 = EXTI_BASE + 0x0C;
const EXTI_SWIER: u32 = EXTI_BASE + 0x10;
const EXTI_PR: u32 = EXTI_BASE + 0x14;

const SYSCFG_BASE: u32 = 0x4001_3800;
const SYSCFG_EXTICR1: u32 = SYSCFG_BASE + 0x08;

/// 触发边沿。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    /// 上升沿。
    Rising,
    /// 下降沿。
    Falling,
    /// 双边沿。
    Both,
}

/// EXTI 初始化错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExtiError {
    /// 线号超出 0..=15。
    Line,
    /// 端口不是 GPIOA..GPIOI。
    Port,
}

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: EXTI/SYSCFG 固定寄存器地址。
    unsafe { read_volatile(addr as *const u32) }
}
#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

/// EXTI 线号 `line` 对应的 NVIC IRQ 号（0..15）。越界返回 `None`。
pub fn irq_for_line(line: u8) -> Option<u16> {
    match line {
        0..=4 => Some(6 + line as u16),
        5..=9 => Some(23),
        10..=15 => Some(40),
        _ => None,
    }
}

/// 一条已配置的 EXTI 线（`!Copy`）。
#[derive(Debug)]
pub struct Exti {
    line: u8,
}

impl Exti {
    /// 配置 `line` 接到 `port` 的同号引脚，设置触发沿；初始**屏蔽**（IMR=0），需 [`Exti::enable`]。
    ///
    /// 只改写 `SYSCFG_EXTICR` 中本线的 4 位字段与 EXTI 的本线位/该字段，不动其它线。
    pub fn init(port: Port, line: u8, edge: Edge) -> Result<Exti, ExtiError> {
        if line > 15 {
            return Err(ExtiError::Line);
        }
        let port_code = port.index() as u32;
        if port_code > 8 {
            return Err(ExtiError::Port);
        }
        // 打开 SYSCFG 时钟（EXTI 无独立门控）。
        Peripheral::SysCfg.enable();
        let bit = 1u32 << line;
        // 先屏蔽并清挂起，再配置边沿与端口，避免配置中的毛刺触发中断。
        wr(EXTI_IMR, rd(EXTI_IMR) & !bit);
        wr(EXTI_PR, bit);
        Self::write_edge(line, edge);
        // SYSCFG_EXTICR: 每 4 线一个寄存器，每线 4 位。
        let reg = SYSCFG_EXTICR1 + ((line / 4) as u32) * 4;
        let shift = ((line % 4) as u32) * 4;
        wr(reg, (rd(reg) & !(0xF << shift)) | (port_code << shift));
        wr(EXTI_PR, bit);
        Ok(Exti { line })
    }

    fn write_edge(line: u8, edge: Edge) {
        let bit = 1u32 << line;
        let rtsr = rd(EXTI_RTSR);
        let ftsr = rd(EXTI_FTSR);
        let (r, f) = match edge {
            Edge::Rising => (rtsr | bit, ftsr & !bit),
            Edge::Falling => (rtsr & !bit, ftsr | bit),
            Edge::Both => (rtsr | bit, ftsr | bit),
        };
        wr(EXTI_RTSR, r);
        wr(EXTI_FTSR, f);
    }

    /// 本句柄管理的线号（0..=15）。
    pub fn line(&self) -> u8 {
        self.line
    }
    /// 本线对应的 NVIC IRQ 号。
    pub fn irq(&self) -> u16 {
        irq_for_line(self.line).unwrap_or(0)
    }
    /// 改变触发沿。
    pub fn set_edge(&self, edge: Edge) {
        Self::write_edge(self.line, edge);
    }
    /// 解除屏蔽（允许本线产生中断请求）。
    pub fn enable(&self) {
        wr(EXTI_IMR, rd(EXTI_IMR) | (1u32 << self.line));
    }
    /// 屏蔽（不再产生新的中断请求；已挂起的位保留，可用 `clear_pending` 清）。
    pub fn disable(&self) {
        wr(EXTI_IMR, rd(EXTI_IMR) & !(1u32 << self.line));
    }
    /// 本线是否解除屏蔽（读回 IMR）。
    pub fn is_enabled(&self) -> bool {
        rd(EXTI_IMR) & (1u32 << self.line) != 0
    }
    /// 清本线挂起位（PR 写 1）。
    pub fn clear_pending(&self) {
        wr(EXTI_PR, 1u32 << self.line);
    }
    /// 本线是否挂起（读回 PR）。
    pub fn is_pending(&self) -> bool {
        rd(EXTI_PR) & (1u32 << self.line) != 0
    }
    /// 软件触发本线（写 SWIER；使能后立即产生中断请求，真实硬件路径，不依赖引脚电平）。
    pub fn software_trigger(&self) {
        wr(EXTI_SWIER, 1u32 << self.line);
    }
    /// 读回本线的 SYSCFG 端口选择码（0=A…8=I；诊断用）。
    pub fn port_code(&self) -> u32 {
        let reg = SYSCFG_EXTICR1 + ((self.line / 4) as u32) * 4;
        let shift = ((self.line % 4) as u32) * 4;
        (rd(reg) >> shift) & 0xF
    }
    /// 读回本线的 IMR 位（诊断）。
    pub fn imr_bit(&self) -> bool {
        rd(EXTI_IMR) & (1u32 << self.line) != 0
    }
    /// 读回本线的 RTSR 位（诊断）。
    pub fn rtsr_bit(&self) -> bool {
        rd(EXTI_RTSR) & (1u32 << self.line) != 0
    }
    /// 读回本线的 FTSR 位（诊断）。
    pub fn ftsr_bit(&self) -> bool {
        rd(EXTI_FTSR) & (1u32 << self.line) != 0
    }
    /// 直接读回 EXTI IMR / RTSR / FTSR（诊断）。
    pub fn registers() -> (u32, u32, u32) {
        (rd(EXTI_IMR), rd(EXTI_RTSR), rd(EXTI_FTSR))
    }
}

/// 只清 `line` 的挂起位（`PR` 写 1）。可在 ISR 中调用；`line > 15` 时无操作。
pub fn clear_pending_raw(line: u8) {
    if line <= 15 {
        wr(EXTI_PR, 1u32 << line);
    }
}

/// 回收路径：按线号屏蔽并清挂起（不要求持有 `Exti` 对象；幂等）。
pub fn force_deinit(line: u8) {
    if line <= 15 {
        let bit = 1u32 << line;
        wr(EXTI_IMR, rd(EXTI_IMR) & !bit);
        wr(EXTI_PR, bit);
    }
}

impl Drop for Exti {
    /// 屏蔽本线并清挂起位（不关闭 SYSCFG 时钟：可能有其它线在用）。
    fn drop(&mut self) {
        self.disable();
        self.clear_pending();
    }
}
