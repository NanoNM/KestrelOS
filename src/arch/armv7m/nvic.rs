//! H5：ARMv7-M NVIC（嵌套向量中断控制器）管理，最小完整切片。
//!
//! 寄存器（ARMv7-M 架构参考手册 B3.4；Cortex-M4 实现 240 个外部中断、16 级优先级）：
//!
//! | 寄存器 | 地址 | 语义 |
//! | --- | --- | --- |
//! | `NVIC_ISER[n]` | `0xE000_E100 + 4n` | 写 1 使能；读回使能位 |
//! | `NVIC_ICER[n]` | `0xE000_E180 + 4n` | 写 1 禁用；读回使能位 |
//! | `NVIC_ISPR[n]` | `0xE000_E200 + 4n` | 写 1 挂起；读回挂起位 |
//! | `NVIC_ICPR[n]` | `0xE000_E280 + 4n` | 写 1 清除挂起；读回挂起位 |
//! | `NVIC_IABR[n]` | `0xE000_E300 + 4n` | 读回活动位 |
//! | `NVIC_IPR[i]`  | `0xE000_E400 + i`  | 每个外部中断 1 字节优先级（高 4 位有效） |
//!
//! 这里只做"寄存器操作 + 读回"，不改变调度/异常优先级策略；系统节拍与 PendSV 的优先级
//! 仍由 [`super::init_interrupt_priorities`] 统一设置。真实外设中断（UART RX、DMA 完成、
//! EXTI 等）在 H6–H9 接入时用本模块使能并设置优先级。

const NVIC_ISER: usize = 0xE000_E100;
const NVIC_ICER: usize = 0xE000_E180;
const NVIC_ISPR: usize = 0xE000_E200;
const NVIC_ICPR: usize = 0xE000_E280;
const NVIC_IABR: usize = 0xE000_E300;
const NVIC_IPR: usize = 0xE000_E400;

/// 外部中断总数上限（Cortex-M4 的 NVIC 支持 240 个：IRQ 0..=239）。
pub const MAX_IRQ: u16 = 240;

#[inline]
fn rd(addr: usize) -> u32 {
    // SAFETY: NVIC 是系统 PPB 寄存器，读写无副作用（挂起/清除除外，语义见调用处）。
    unsafe { core::ptr::read_volatile(addr as *const u32) }
}

#[inline]
fn wr(addr: usize, value: u32) {
    // SAFETY: 同上；只写本模块负责的 NVIC 寄存器。
    unsafe { core::ptr::write_volatile(addr as *mut u32, value) }
}

#[inline]
fn bit(irq: u16) -> (usize, u32) {
    ((irq / 32) as usize * 4, 1u32 << (irq % 32))
}

/// 使能外部中断 `irq`（ISER 写 1）。
pub fn enable(irq: u16) {
    if irq >= MAX_IRQ {
        return;
    }
    let (off, m) = bit(irq);
    wr(NVIC_ISER + off, m);
}

/// 禁用外部中断 `irq`（ICER 写 1）。
pub fn disable(irq: u16) {
    if irq >= MAX_IRQ {
        return;
    }
    let (off, m) = bit(irq);
    wr(NVIC_ICER + off, m);
}

/// 挂起（软件触发）外部中断 `irq`（ISPR 写 1）。若该中断已使能，CPU 会在当前优先级允许时进入其 handler。
pub fn set_pending(irq: u16) {
    if irq >= MAX_IRQ {
        return;
    }
    let (off, m) = bit(irq);
    wr(NVIC_ISPR + off, m);
}

/// 清除外部中断 `irq` 的挂起位（ICPR 写 1）。
pub fn clear_pending(irq: u16) {
    if irq >= MAX_IRQ {
        return;
    }
    let (off, m) = bit(irq);
    wr(NVIC_ICPR + off, m);
}

/// 读回：`irq` 是否已使能（ISER 读值）。
pub fn is_enabled(irq: u16) -> bool {
    if irq >= MAX_IRQ {
        return false;
    }
    let (off, m) = bit(irq);
    rd(NVIC_ISER + off) & m != 0
}

/// 读回：`irq` 是否处于挂起（ISPR 读值）。
pub fn is_pending(irq: u16) -> bool {
    if irq >= MAX_IRQ {
        return false;
    }
    let (off, m) = bit(irq);
    rd(NVIC_ISPR + off) & m != 0
}

/// 读回：`irq` 是否正在活动（IABR 读值）。
pub fn is_active(irq: u16) -> bool {
    if irq >= MAX_IRQ {
        return false;
    }
    let (off, m) = bit(irq);
    rd(NVIC_IABR + off) & m != 0
}

/// 读回外部中断 `irq` 的优先级字节（未实现高位的位读回 0）。
pub fn priority(irq: u16) -> u8 {
    if irq >= MAX_IRQ {
        return 0;
    }
    // SAFETY: NVIC_IPR 每字节一个中断的优先级。
    unsafe { core::ptr::read_volatile((NVIC_IPR + irq as usize) as *const u8) }
}

/// 设置外部中断 `irq` 的优先级（只写高 4 位有效位：`prio & 0xF0`）。
pub fn set_priority(irq: u16, prio: u8) {
    if irq >= MAX_IRQ {
        return;
    }
    // SAFETY: 同上。
    unsafe { core::ptr::write_volatile((NVIC_IPR + irq as usize) as *mut u8, prio & 0xF0) }
}
