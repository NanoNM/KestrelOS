//! 中断控制器门面 trait（HAL 自研；`embedded-hal` 1.0 没有 IRQ trait）与 **IRQ 线占用登记**（M1.2）。
//!
//! # 现状（必须如实理解）
//!
//! - [`Controller`] 是最小寄存器操作集（使能/禁用、挂起/清除挂起、读回），只有 mock 测试桩
//!   [`super::mock::MockIrq`] 实现它；STM32F4 上经 [`super::stm32f4::IrqLine`] 使用（见下）。
//! - [`Claim`] 是**占用登记**：一条 IRQ 线同一时刻只能被一个 `Claim` 持有（位图 + `Drop` 释放）。
//!   它表达"这条中断线由我负责配置与处理"，防止同一 IRQ 被两处无保护地重复登记。
//! - **没有动态 handler 注册框架**：handler 是链接期确定的静态向量表项（`extern "C" fn`）。
//!   `Claim` 不能安装/替换 handler；持有 `Claim` 的代码必须自己保证对应向量已绑定有效 handler，
//!   否则使能后会进 `DefaultHandler`（未改动中断框架）。
//!
//! # 任务 / ISR 边界
//!
//! - `Claim` 的登记/释放与 [`Controller`] 操作只在任务上下文（或初始化阶段）使用。
//! - ISR 内不得获取 [`super::lock::BusLock`]、不得调用阻塞 HAL 操作（见 `m1-2-ownership-design.md` §9）。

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
