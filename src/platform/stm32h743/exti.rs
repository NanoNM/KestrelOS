//! STM32H743 EXTI（外部中断线 0..15）—— 边沿配置、屏蔽、挂起与软件触发。
//!
//! 2026-12-26 新增（H7 全层级完善阶段）。**未实机验证**。
//!
//! # 硬件事实（RM0433 §21；偏移核对自 ST CMSIS `stm32h743xx.h`）
//!
//! H7 的 EXTI 寄存器块与 F4 **完全不同**（不能照抄 F4 的 `IMR+0x00/RTSR+0x08/…`）：
//!
//! | 寄存器 | 偏移 | 说明 |
//! | --- | --- | --- |
//! | `RTSR1` | +0x00 | 上升沿触发选择（线 0..31 的组 1） |
//! | `FTSR1` | +0x04 | 下降沿触发选择 |
//! | `SWIER1` | +0x08 | 软件触发（写 1 产生中断） |
//! | `D3PMR1` / `D3PCR1L` / `D3PCR1H` | +0x0C / +0x10 / +0x14 | D3 域挂起屏蔽/清除选择（**本文件不写**） |
//! | `IMR1` | +0x80 | 中断屏蔽（CPU1） |
//! | `EMR1` | +0x84 | 事件屏蔽 |
//! | `PR1` | +0x88 | 挂起位（写 1 清） |
//!
//! - EXTI 基址 **0x5800_0000**（D3/APB4 域，F4 是 0x4001_3C00）；
//! - 引脚选择在 **SYSCFG**（基址 **0x5800_0400**；`EXTICR[0..3]` 在 +0x08..+0x14，每线 4 位，
//!   0=A … 10=K）；
//! - NVIC 向量号与 F4 相同：线 0..4 → 6..10，线 5..9 → 23，线 10..15 → 40。
//!
//! # 范围（如实）
//!
//! - 只做 GPIO 映射的 **线 0..=15**（`EXTICR` 只覆盖这 16 线）；线 16.. 的外设事件
//!   （PVD/RTC/…）不提供 API。
//! - **不碰** `D3PMR1/D3PCR1L/H`（D3 域低功耗唤醒路径未实现，相关能力不在本驱动声称范围）。
//! - **不使能** NVIC（那是 HAL 层 `ExtiInput::enable_interrupt` 的事）。

use core::ptr::{read_volatile, write_volatile};

use crate::platform::Port;

const EXTI_BASE: u32 = 0x5800_0000;
const EXTI_RTSR1: u32 = EXTI_BASE + 0x00;
const EXTI_FTSR1: u32 = EXTI_BASE + 0x04;
const EXTI_SWIER1: u32 = EXTI_BASE + 0x08;
const EXTI_IMR1: u32 = EXTI_BASE + 0x80;
const EXTI_PR1: u32 = EXTI_BASE + 0x88;

const SYSCFG_BASE: u32 = 0x5800_0400;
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
    /// 端口不在 GPIOA..GPIOK 范围内。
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
    /// 配置 `line` 接到 `port` 的同号引脚并设置触发沿；初始**屏蔽**，需 [`Exti::enable`]。
    ///
    /// 只改写 `SYSCFG_EXTICR` 中本线的 4 位字段与 EXTI 的本线位，不动其它线。
    pub fn init(port: Port, line: u8, edge: Edge) -> Result<Exti, ExtiError> {
        if line > 15 {
            return Err(ExtiError::Line);
        }
        let port_code = port.index() as u32;
        // H7 SYSCFG 的 EXTICR 编码：0=A … 10=K（11 个端口）。
        if port_code > 10 {
            return Err(ExtiError::Port);
        }
        let bit = 1u32 << line;
        // 先屏蔽并清挂起，再配置边沿与端口，避免配置中的毛刺触发中断。
        wr(EXTI_IMR1, rd(EXTI_IMR1) & !bit);
        wr(EXTI_PR1, bit);
        Self::write_edge(line, edge);
        let reg = SYSCFG_EXTICR1 + ((line / 4) as u32) * 4;
        let shift = ((line % 4) as u32) * 4;
        wr(reg, (rd(reg) & !(0xF << shift)) | (port_code << shift));
        wr(EXTI_PR1, bit);
        Ok(Exti { line })
    }

    fn write_edge(line: u8, edge: Edge) {
        let bit = 1u32 << line;
        let rtsr = rd(EXTI_RTSR1);
        let ftsr = rd(EXTI_FTSR1);
        let (r, f) = match edge {
            Edge::Rising => (rtsr | bit, ftsr & !bit),
            Edge::Falling => (rtsr & !bit, ftsr | bit),
            Edge::Both => (rtsr | bit, ftsr | bit),
        };
        wr(EXTI_RTSR1, r);
        wr(EXTI_FTSR1, f);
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
        wr(EXTI_IMR1, rd(EXTI_IMR1) | (1u32 << self.line));
    }

    /// 屏蔽（已挂起的位保留，可用 [`Exti::clear_pending`] 清）。
    pub fn disable(&self) {
        wr(EXTI_IMR1, rd(EXTI_IMR1) & !(1u32 << self.line));
    }

    /// 本线是否解除屏蔽（读回 `IMR1`）。
    pub fn is_enabled(&self) -> bool {
        rd(EXTI_IMR1) & (1u32 << self.line) != 0
    }

    /// 清本线挂起位（`PR1` 写 1）。
    pub fn clear_pending(&self) {
        wr(EXTI_PR1, 1u32 << self.line);
    }

    /// 本线是否挂起（读回 `PR1`）。
    pub fn is_pending(&self) -> bool {
        rd(EXTI_PR1) & (1u32 << self.line) != 0
    }

    /// 软件触发本线（写 `SWIER1`）。
    pub fn software_trigger(&self) {
        wr(EXTI_SWIER1, 1u32 << self.line);
    }

    /// 读回本线的 SYSCFG 端口选择码（0=A…10=K；诊断用）。
    pub fn port_code(&self) -> u32 {
        let reg = SYSCFG_EXTICR1 + ((self.line / 4) as u32) * 4;
        let shift = ((self.line % 4) as u32) * 4;
        (rd(reg) >> shift) & 0xF
    }

    /// 读回本线的 `IMR1` 位（诊断）。
    pub fn imr_bit(&self) -> bool {
        rd(EXTI_IMR1) & (1u32 << self.line) != 0
    }

    /// 读回本线的 `RTSR1` 位（诊断）。
    pub fn rtsr_bit(&self) -> bool {
        rd(EXTI_RTSR1) & (1u32 << self.line) != 0
    }

    /// 读回本线的 `FTSR1` 位（诊断）。
    pub fn ftsr_bit(&self) -> bool {
        rd(EXTI_FTSR1) & (1u32 << self.line) != 0
    }

    /// 直接读回 `IMR1 / RTSR1 / FTSR1`（诊断）。
    pub fn registers() -> (u32, u32, u32) {
        (rd(EXTI_IMR1), rd(EXTI_RTSR1), rd(EXTI_FTSR1))
    }
}

/// 只清 `line` 的挂起位（`PR1` 写 1）。可在 ISR 中调用；`line > 15` 时无操作。
pub fn clear_pending_raw(line: u8) {
    if line <= 15 {
        wr(EXTI_PR1, 1u32 << line);
    }
}

/// 回收路径：按线号屏蔽并清挂起（不要求持有 `Exti` 对象；幂等）。
pub fn force_deinit(line: u8) {
    if line <= 15 {
        let bit = 1u32 << line;
        wr(EXTI_IMR1, rd(EXTI_IMR1) & !bit);
        wr(EXTI_PR1, bit);
    }
}

impl Drop for Exti {
    /// 屏蔽本线并清挂起位。
    fn drop(&mut self) {
        self.disable();
        self.clear_pending();
    }
}
