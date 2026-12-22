//! 邮箱（M3-2）：单槽消息邮箱，FreeRTOS "单元素 Queue / Mailbox" 语义。
//!
//! # 语义
//!
//! | 能力 | 行为 |
//! | --- | --- |
//! | [`Mailbox::try_post`] | 空 → 写入并返回 `Ok`；已满 → `Err(SendError::Full)`（**不覆盖**） |
//! | [`Mailbox::try_take`] | 有消息 → 取走并返回 `Ok`；空 → `Err(RecvError::Empty)` |
//! | [`Mailbox::post`] / [`Mailbox::take`] | 阻塞直到成功或超时（`WaitError::Timeout`） |
//! | ISR | 只允许 `try_post` / `try_take`（有界、非阻塞） |
//!
//! 与 [`crate::kernel::ipc::Queue`] 的区别：容量固定为 1 条，没有 `close` 语义；
//! 多任务写同一个邮箱时由调用方决定业务规则（本模块不提供优先级覆盖）。
//!
//! # 并发模型
//!
//! 数据槽用 `UnsafeCell`，**所有访问都在 `port::critical` 内**；"检查空/满 → 拷贝 →
//! 唤醒等待者"是一步原子操作。等待/唤醒/超时统一走 [`crate::kernel::wait`]。

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::kernel::ipc::{RecvError, SendError, Timeout, WaitError};
use crate::kernel::port;
use crate::kernel::task::WaitKind;
use crate::kernel::wait;

/// 单槽邮箱（消息 `[u32; WORDS]`）。
#[derive(Debug)]
pub struct Mailbox<const WORDS: usize> {
    slot: UnsafeCell<[u32; WORDS]>,
    full: AtomicBool,
    send_waiters: AtomicU32,
    recv_waiters: AtomicU32,
    posted: AtomicU32,
    taken: AtomicU32,
}

// SAFETY: 消息槽只在 `port::critical` 内访问；其余字段是原子量。与 `Queue` 同一并发模型。
unsafe impl<const WORDS: usize> Sync for Mailbox<WORDS> {}

impl<const WORDS: usize> Mailbox<WORDS> {
    /// 创建一个空邮箱（可作 `static`）。
    pub const fn new() -> Self {
        Self {
            slot: UnsafeCell::new([0u32; WORDS]),
            full: AtomicBool::new(false),
            send_waiters: AtomicU32::new(0),
            recv_waiters: AtomicU32::new(0),
            posted: AtomicU32::new(0),
            taken: AtomicU32::new(0),
        }
    }

    /// 是否有消息。
    #[inline]
    pub fn is_full(&self) -> bool {
        self.full.load(Ordering::Acquire)
    }

    /// 非阻塞投递（ISR 可用）。已满返回 `Err(SendError::Full)`，不覆盖旧消息。
    pub fn try_post(&self, msg: &[u32; WORDS]) -> Result<(), SendError> {
        port::critical(|| {
            if self.full.load(Ordering::Relaxed) {
                return Err(SendError::Full);
            }
            // SAFETY: 临界区内独占，且当前为空。
            unsafe { *self.slot.get() = *msg };
            self.full.store(true, Ordering::Release);
            self.posted.fetch_add(1, Ordering::Relaxed);
            // 唤醒一个等待者（有效优先级最高者）。
            if let Some(index) = wait::wake_one(&self.recv_waiters) {
                self.recv_waiters.fetch_and(!(1u32 << index), Ordering::AcqRel);
            }
            Ok(())
        })
    }

    /// 非阻塞取消息（ISR 可用）。空返回 `Err(RecvError::Empty)`。
    pub fn try_take(&self, out: &mut [u32; WORDS]) -> Result<(), RecvError> {
        port::critical(|| {
            if !self.full.load(Ordering::Relaxed) {
                return Err(RecvError::Empty);
            }
            // SAFETY: 临界区内独占，且当前非空。
            unsafe { *out = *self.slot.get() };
            self.full.store(false, Ordering::Release);
            self.taken.fetch_add(1, Ordering::Relaxed);
            if let Some(index) = wait::wake_one(&self.send_waiters) {
                self.send_waiters.fetch_and(!(1u32 << index), Ordering::AcqRel);
            }
            Ok(())
        })
    }

    /// 阻塞投递，直到空位或超时。
    pub fn post(&self, msg: &[u32; WORDS], timeout: Timeout) -> Result<(), WaitError> {
        let deadline = wait::deadline_of(timeout);
        loop {
            let mut blocked = false;
            let fast = port::critical(|| {
                match self.try_post(msg) {
                    Ok(()) => return Some(Ok(())),
                    Err(_) => {}
                }
                if matches!(timeout, Timeout::Immediate) {
                    return Some(Err(WaitError::Timeout));
                }
                let remaining = match wait::remaining_ticks(deadline) {
                    Some(n) => n,
                    None => return Some(Err(WaitError::Timeout)),
                };
                wait::arm_wait(
                    &self.send_waiters,
                    self as *const Self as usize,
                    Self::clear_waiter_bits,
                    WaitKind::Send,
                    remaining,
                );
                blocked = true;
                None
            });
            if let Some(result) = fast {
                return result;
            }
            debug_assert!(blocked);
            wait::disarm_wait(&self.send_waiters);
        }
    }

    /// 阻塞取消息，直到有消息或超时。失败时不修改 `out`。
    pub fn take(&self, out: &mut [u32; WORDS], timeout: Timeout) -> Result<(), WaitError> {
        let deadline = wait::deadline_of(timeout);
        loop {
            let mut blocked = false;
            let fast = port::critical(|| {
                match self.try_take(out) {
                    Ok(()) => return Some(Ok(())),
                    Err(_) => {}
                }
                if matches!(timeout, Timeout::Immediate) {
                    return Some(Err(WaitError::Timeout));
                }
                let remaining = match wait::remaining_ticks(deadline) {
                    Some(n) => n,
                    None => return Some(Err(WaitError::Timeout)),
                };
                wait::arm_wait(
                    &self.recv_waiters,
                    self as *const Self as usize,
                    Self::clear_waiter_bits,
                    WaitKind::Receive,
                    remaining,
                );
                blocked = true;
                None
            });
            if let Some(result) = fast {
                return result;
            }
            debug_assert!(blocked);
            wait::disarm_wait(&self.recv_waiters);
        }
    }

    /// 累计投递/取走次数（诊断）。
    pub fn counters(&self) -> (u32, u32) {
        (
            self.posted.load(Ordering::Relaxed),
            self.taken.load(Ordering::Relaxed),
        )
    }

    /// `waitreg` 回调：对象被终结/任务被终止时清除等待位。
    fn clear_waiter_bits(obj: usize, index: usize) {
        // SAFETY: `obj` 是已登记的 `Mailbox` 地址（邮箱都应是 `static`）。
        let mb = unsafe { &*(obj as *const Self) };
        let bit = !(1u32 << index);
        mb.send_waiters.fetch_and(bit, Ordering::AcqRel);
        mb.recv_waiters.fetch_and(bit, Ordering::AcqRel);
    }
}

impl<const WORDS: usize> Default for Mailbox<WORDS> {
    fn default() -> Self {
        Self::new()
    }
}
