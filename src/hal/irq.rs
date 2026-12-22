//! 中断控制器门面 trait（HAL 自研；`embedded-hal` 1.0 没有 IRQ trait）、**IRQ 线占用登记**
//! 与（M2-05）handler 安装模型。
//!
//! # 现状（必须如实理解）
//!
//! - [`Claim`] 是**占用登记**：一条 IRQ 线同一时刻只能被一个 `Claim` 持有（位图 + `Drop` 释放）。
//!   它表达"这条中断线由我负责配置与处理"，防止同一 IRQ 被两处无保护地重复登记。
//! - **handler 注册表在架构层**：[`crate::arch::armv7m::irq`] 提供自建外部中断向量区与固定槽位表
//!   （`register/unregister/registered/in_isr`）。HAL 适配器 [`super::stm32f4::IrqLine`] 把
//!   `Claim` 与 handler 绑定：`install_handler(fn())` → `enable()`（要求已安装 handler 且优先级
//!   在策略分区内）→ `Drop` 时自动 `disable` + 清 pending + 卸 handler + 释放占用。
//! - [`Controller`] 是最小寄存器操作集，只有 mock 测试桩 [`super::mock::MockIrq`] 实现它；
//!   STM32F4 上经 [`super::stm32f4::IrqLine`] 使用。
//!
//! # 任务 / ISR 边界
//!
//! - 登记/释放、安装/卸载 handler、`enable`/`disable`/`set_priority` 只在任务上下文（或初始化阶段）。
//! - ISR 内不得获取 [`super::lock::BusLock`]（会 `fail_fast`）、不得调用阻塞 HAL 操作、不得打印。
//!   上下文判别见 [`crate::arch::armv7m::irq::in_isr`] / `kernel::port::in_isr`。

use core::sync::atomic::{AtomicU32, Ordering};

use super::HalError;

/// NVIC IRQ 线数量上限（0..=255；STM32F4 实际使用 0..=81，这里统一按 256 条登记）。
const IRQ_LINES: usize = 256;
const WORDS: usize = IRQ_LINES / 32;

static CLAIMED: [AtomicU32; WORDS] = [const { AtomicU32::new(0) }; WORDS];

/// 一条 IRQ 线的占用令牌（`!Copy`/`!Clone`；`Drop` 释放登记）。
///
/// 只表示"占用"；使能/禁用等寄存器操作在 STM32F4 适配器里由持有该令牌的
/// [`crate::hal::stm32f4::IrqLine`] 提供（平台无关的 `hal::irq` 不引用 NVIC 寄存器）。
#[derive(Debug)]
pub struct Claim {
    irq: u16,
}

impl Claim {
    /// 占用 IRQ 线 `irq`：已被占用或越界（>= 256）→ `Err(HalError::Config)`。
    pub fn claim(irq: u16) -> Result<Claim, HalError> {
        let idx = irq as usize;
        if idx >= IRQ_LINES {
            return Err(HalError::Config);
        }
        let word = &CLAIMED[idx / 32];
        let mask = 1u32 << (idx % 32);
        let mut cur = word.load(Ordering::Acquire);
        loop {
            if cur & mask != 0 {
                return Err(HalError::Config);
            }
            match word.compare_exchange(cur, cur | mask, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return Ok(Claim { irq }),
                Err(observed) => cur = observed,
            }
        }
    }

    /// 被占用的 IRQ 号。
    pub fn irq(&self) -> u16 {
        self.irq
    }
}

impl Claim {
    /// M2-09 回收路径专用：清掉 IRQ 线占用位。`pub(crate)`，仅由回收释放函数调用。
    pub(crate) fn raw_release(irq: u16) {
        let idx = irq as usize;
        if idx < IRQ_LINES {
            CLAIMED[idx / 32].fetch_and(!(1u32 << (idx % 32)), Ordering::AcqRel);
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let idx = self.irq as usize;
        if idx < IRQ_LINES {
            CLAIMED[idx / 32].fetch_and(!(1u32 << (idx % 32)), Ordering::AcqRel);
        }
    }
}

/// 该 IRQ 线当前是否被登记占用（诊断/自测断言用）。
pub fn is_claimed(irq: u16) -> bool {
    let idx = irq as usize;
    if idx >= IRQ_LINES {
        return false;
    }
    CLAIMED[idx / 32].load(Ordering::Acquire) & (1u32 << (idx % 32)) != 0
}

/// 当前被登记占用的 IRQ 线数量（诊断用）。
pub fn claimed_count() -> u32 {
    let mut n = 0u32;
    for w in CLAIMED.iter() {
        n += w.load(Ordering::Acquire).count_ones();
    }
    n
}

/// 中断控制器的最小寄存器操作集（mock 测试桩实现；实机走 `hal::stm32f4::IrqLine`）。
pub trait Controller {
    /// 错误类型。
    type Error;
    /// 使能中断号 `irq`。
    fn enable(&mut self, irq: u16) -> Result<(), Self::Error>;
    /// 禁用中断号 `irq`。
    fn disable(&mut self, irq: u16) -> Result<(), Self::Error>;
    /// 查询 `irq` 是否使能。
    fn is_enabled(&self, irq: u16) -> Result<bool, Self::Error>;
    /// 软件挂起 `irq`。
    fn set_pending(&mut self, irq: u16) -> Result<(), Self::Error>;
    /// 清除 `irq` 的挂起位。
    fn clear_pending(&mut self, irq: u16) -> Result<(), Self::Error>;
    /// 查询 `irq` 是否挂起。
    fn is_pending(&self, irq: u16) -> Result<bool, Self::Error>;
}

/// 强制释放一条 IRQ 线的占用登记（M2-09 回收路径；`pub(crate)`，仅由 `hal::stm32f4` 的释放函数调用）。
pub(crate) fn raw_release_claim(irq: u16) {
    Claim::raw_release(irq);
}
