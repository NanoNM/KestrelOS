//! 统一等待语义（M3-3）：把**有界自旋**与**任务阻塞**分开，不允许用自旋冒充阻塞等待。
//!
//! # 为什么要有这一层
//!
//! M3-0 审计（`docs/architecture/m3-hal-audit.md` §1）发现：HAL 里的等待全都是
//! "自旋到某个上限"（`spin_limit`），但文档与注释写着"阻塞读/阻塞写"。二者语义不同：
//!
//! | 模式 | 是否让出 CPU | 是否可用在 ISR | 典型用途 |
//! | --- | --- | --- | --- |
//! | [`WaitMode::Spin`] | **否**（持续占 CPU，只是有上限） | 可以 | 寄存器标志轮询（TXE/RXNE/BSY/TC）、无中断源的短等待 |
//! | [`WaitMode::Block`] | **是**（任务进入阻塞/延时，调度器可运行其它任务） | **不可**（会返回 `Err(Config)`） | 任务上下文里等待"会稍后发生"的事件 |
//!
//! # 用法
//!
//! ```ignore
//! use hal::block::{wait_until, WaitMode};
//! use kernel::ipc::Timeout;
//! // 轮询一个硬件标志：有界自旋（不是阻塞）。
//! wait_until(|| flag_set(), WaitMode::Spin { limit: 100_000 })?;
//! // 任务里等一个慢事件：真正阻塞（任务睡眠，超时按系统节拍计）。
//! wait_until(|| ready(), WaitMode::block(Timeout::Ticks(50)))?;
//! ```
//!
//! # 边界（如实）
//!
//! - `Block` 模式是"**按节拍轮询的阻塞等待**"（每个 tick 醒来重试谓词），不是事件驱动唤醒；
//!   事件驱动的等待用内核的 [`crate::kernel::event::Event`]/信号量（外设 ISR 负责置位）。
//! - 只有任务上下文能进入 `Block`：中断里没有可让出的任务，返回 `Err(HalError::Config)`。
//! - 本模块不改变任何既有外设的默认行为：旧 API 的 `spin_limit` 仍是有界自旋（默认
//!   [`SPIN_LIMIT_DEFAULT`]），只是文档不再称其为"阻塞"。

use super::HalError;
use crate::kernel::ipc::Timeout;

/// 有界自旋的默认上限（与原 `Serial::spin_limit` 的默认值一致：2_000_000 次）。
pub const SPIN_LIMIT_DEFAULT: u32 = 2_000_000;

/// 等待方式（见模块文档的对比表）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WaitMode {
    /// 有界自旋：**不**让出 CPU；超过 `limit` 次轮询仍未满足 → `Err(Timeout)`。
    Spin {
        /// 最多轮询多少次。
        limit: u32,
    },
    /// 任务阻塞：让出 CPU 直到谓词满足或超时；只能在任务上下文使用。
    Block {
        /// 超时（内核节拍）：`Immediate` 只检查一次；`Ticks(n)` 最多 n 拍；`Forever` 一直等。
        timeout: Timeout,
    },
}

impl WaitMode {
    /// 指定上限的有界自旋。
    pub const fn spin(limit: u32) -> Self {
        WaitMode::Spin { limit }
    }
    /// 默认上限的有界自旋（[`SPIN_LIMIT_DEFAULT`]）。
    pub const fn spin_default() -> Self {
        WaitMode::Spin { limit: SPIN_LIMIT_DEFAULT }
    }
    /// 任务阻塞等待，带超时。
    pub const fn block(timeout: Timeout) -> Self {
        WaitMode::Block { timeout }
    }
    /// 本等待方式是否会让出 CPU（`Block`）。
    pub const fn is_blocking(self) -> bool {
        matches!(self, WaitMode::Block { .. })
    }
}

/// 等到 `pred()` 返回 `true`，或按 `mode` 判定超时/不可用。
///
/// - [`WaitMode::Spin`]：最多轮询 `limit` 次（`limit == 0` 表示只检查一次）。
/// - [`WaitMode::Block`]：每拍检查一次；`Timeout::Immediate` 等价于只检查一次；
///   到期返回 `Err(HalError::Timeout)`；在 ISR 中调用返回 `Err(HalError::Config)`。
pub fn wait_until<F: FnMut() -> bool>(mut pred: F, mode: WaitMode) -> Result<(), HalError> {
    match mode {
        WaitMode::Spin { limit } => {
            let mut n = 0u32;
            loop {
                if pred() {
                    return Ok(());
                }
                if n >= limit {
                    return Err(HalError::Timeout);
                }
                n = n.wrapping_add(1);
                core::hint::spin_loop();
            }
        }
        WaitMode::Block { timeout } => {
            if crate::kernel::port::in_isr() {
                // 中断上下文没有"当前任务"可让出：拒绝，而不是退化成自旋冒充阻塞。
                return Err(HalError::Config);
            }
            let deadline = crate::kernel::wait::deadline_of(timeout);
            loop {
                if pred() {
                    return Ok(());
                }
                if matches!(timeout, Timeout::Immediate) {
                    return Err(HalError::Timeout);
                }
                match crate::kernel::wait::remaining_ticks(deadline) {
                    None => return Err(HalError::Timeout),
                    Some(_) => crate::kernel::sched::delay(1),
                }
            }
        }
    }
}

/// 诊断：一次阻塞等待实际花了多少系统节拍（供自测/日志用）。
///
/// 返回 `(是否成功, 用时节拍)`；`Spin` 模式的用时按"节拍差"同样可测（只是它不让出 CPU）。
pub fn wait_until_timed<F: FnMut() -> bool>(
    pred: F,
    mode: WaitMode,
) -> (Result<(), HalError>, u32) {
    let t0 = crate::kernel::time::ticks();
    let r = wait_until(pred, mode);
    let dt = crate::kernel::time::ticks().wrapping_sub(t0);
    (r, dt)
}
