//! 事件组（M3-2）：多个任务等待"若干位同时/任一置位"，FreeRTOS `EventGroup` 语义的最小实现。
//!
//! # 语义
//!
//! | 能力 | 行为 |
//! | --- | --- |
//! | [`Event::set`] | 原子置位；返回置位前的值。任务/ISR 都可调用（ISR 走 [`Event::set_from_isr`]） |
//! | [`Event::clear`] | 原子清位；返回清位前的值 |
//! | [`Event::get`] | 读当前位图 |
//! | [`Event::wait`] | 阻塞直到 `flags & mask == mask`（全部）或 `!= 0`（任一），或超时 |
//! | [`Event::try_wait`] | 非阻塞版本；不满足返回 `None` |
//!
//! 置位时若有等待者被唤醒并满足条件，按"有效优先级最高"顺序唤醒（见
//! [`crate::kernel::wait`]）；唤醒后任务**重试条件**，因此虚假唤醒不会破坏语义。
//!
//! # 与任务通知（`notify_bits`）的区别
//!
//! 任务通知是**点对点**（某个任务的计数/位掩码）；事件组是**共享对象**，可以有多任务等待、
//! 也可以由任意任务/ISR 置位。二者共存：`notify_*` 用于"任务被唤起"，`Event` 用于"状态达成"。
//!
//! # 静态分配
//!
//! `Event` 是 `static` 对象（`const fn new()`），没有堆、没有登记表；等待位图是 `AtomicU32`
//! （任务下标位，最多 32 个任务 —— 与 `sched::MAX_TASKS` 一致）。

use core::sync::atomic::{AtomicU32, Ordering};

use crate::kernel::ipc::{Timeout, WaitError};
use crate::kernel::port;
use crate::kernel::task::WaitKind;
use crate::kernel::wait;

/// 事件组。
#[derive(Debug)]
pub struct Event {
    flags: AtomicU32,
    waiters: AtomicU32,
    /// 诊断：累计唤醒次数。
    wakes: AtomicU32,
}

// SAFETY: 所有字段都是原子量；`flags`/`waiters` 的复合修改都在 `port::critical` 内完成。
unsafe impl Sync for Event {}

impl Event {
    /// 创建一个全 0 的事件组（可直接作为 `static`）。
    pub const fn new() -> Self {
        Self {
            flags: AtomicU32::new(0),
            waiters: AtomicU32::new(0),
            wakes: AtomicU32::new(0),
        }
    }

    /// 当前位图。
    #[inline]
    pub fn get(&self) -> u32 {
        self.flags.load(Ordering::Acquire)
    }

    /// 置位；返回置位前的位图。
    ///
    /// 任务上下文可用本函数（内部进临界区）；ISR 里请用 [`Event::set_from_isr`]。
    pub fn set(&self, bits: u32) -> u32 {
        port::critical(|| self.set_inner(bits))
    }

    /// ISR 版本：**不做临界区**（中断里已经是原子上下文），允许有界地唤醒等待者。
    ///
    /// 前提：该 IRQ 的优先级高于所有会操作同一事件组的临界区所在上下文（本内核的外设 IRQ
    /// 优先级策略 `>= 0x80` 保证了这一点）。返回置位前的位图。
    pub fn set_from_isr(&self, bits: u32) -> u32 {
        self.set_inner(bits)
    }

    fn set_inner(&self, bits: u32) -> u32 {
        let prev = self.flags.fetch_or(bits, Ordering::AcqRel);
        let mask = self.waiters.load(Ordering::Acquire);
        if bits != 0 && mask != 0 {
            // 唤醒全部等待者：条件不同的等待者可能同时被满足；未满足者会自行重新阻塞
            // （事件组语义下这是可接受的，且避免了"只在满足时才唤醒"需要在锁内求值的复杂度）。
            self.wakes
                .fetch_add(mask.count_ones(), Ordering::Relaxed);
            crate::kernel::sched::wake_all(mask);
        }
        prev
    }

    /// 清位；返回清位前的位图。
    pub fn clear(&self, bits: u32) -> u32 {
        port::critical(|| self.flags.fetch_and(!bits, Ordering::AcqRel))
    }

    /// 读当前位图并清掉 `clear_mask` 位（"读并清"，FreeRTOS 的 clear-on-exit 简化形式）。
    pub fn get_and_clear(&self, clear_mask: u32) -> u32 {
        port::critical(|| {
            let prev = self.flags.load(Ordering::Acquire);
            if clear_mask != 0 {
                self.flags.fetch_and(!clear_mask, Ordering::AcqRel);
            }
            prev
        })
    }

    /// 条件是否满足：`wait_all == true` 时要求 `mask` 全部置位，否则任一置位即可。
    #[inline]
    pub fn satisfied(&self, mask: u32, wait_all: bool) -> bool {
        let f = self.flags.load(Ordering::Acquire);
        if mask == 0 {
            return true;
        }
        if wait_all {
            f & mask == mask
        } else {
            f & mask != 0
        }
    }

    /// 非阻塞等待：条件已满足返回当前位图；**不阻塞**、不清位。
    pub fn try_wait(&self, mask: u32, wait_all: bool) -> Option<u32> {
        if self.satisfied(mask, wait_all) {
            Some(self.flags.load(Ordering::Acquire))
        } else {
            None
        }
    }

    /// 阻塞等待。
    ///
    /// - `mask`：关心的位；`wait_all`：true = 全部置位，false = 任一置位；
    /// - `clear_on_exit`：满足条件后清掉 `mask` 中已置位的位（FreeRTOS 语义）；
    /// - `timeout`：`Immediate` 立即返回、`Ticks(n)` 最多 n 拍、`Forever` 无限等待。
    ///
    /// 成功返回满足时刻的位图（`clear_on_exit` 时清除前）。
    pub fn wait(
        &self,
        mask: u32,
        wait_all: bool,
        clear_on_exit: bool,
        timeout: Timeout,
    ) -> Result<u32, WaitError> {
        let deadline = wait::deadline_of(timeout);
        loop {
            let mut blocked = false;
            let fast = port::critical(|| {
                if self.satisfied(mask, wait_all) {
                    let prev = self.flags.load(Ordering::Acquire);
                    if clear_on_exit && mask != 0 {
                        self.flags.fetch_and(!mask, Ordering::AcqRel);
                    }
                    return Some(Ok(prev));
                }
                if matches!(timeout, Timeout::Immediate) {
                    return Some(Err(WaitError::Timeout));
                }
                let remaining = match wait::remaining_ticks(deadline) {
                    Some(n) => n,
                    None => return Some(Err(WaitError::Timeout)),
                };
                wait::arm_wait(
                    &self.waiters,
                    self as *const Self as usize,
                    Self::clear_waiter_bits,
                    WaitKind::Event,
                    remaining,
                );
                blocked = true;
                None
            });
            if let Some(result) = fast {
                return result;
            }
            debug_assert!(blocked);
            wait::disarm_wait(&self.waiters);
        }
    }

    /// 等待者数量（诊断）。
    pub fn waiter_count(&self) -> u32 {
        self.waiters.load(Ordering::Acquire).count_ones()
    }

    /// 累计被唤醒次数（诊断）。
    pub fn wakes(&self) -> u32 {
        self.wakes.load(Ordering::Relaxed)
    }

    /// `waitreg` 回调：任务被终止时从等待位图摘掉它（在临界区内由调度器调用）。
    fn clear_waiter_bits(obj: usize, index: usize) {
        // SAFETY: `obj` 是已登记的 `Event` 地址（`Event` 都是 `static`）。
        let ev = unsafe { &*(obj as *const Self) };
        ev.waiters.fetch_and(!(1u32 << index), Ordering::AcqRel);
    }
}

impl Default for Event {
    fn default() -> Self {
        Self::new()
    }
}
