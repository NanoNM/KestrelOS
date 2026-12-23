//! 平台无关的**总线互斥锁**（M1.2 资源所有权）：把"一条总线同一时刻只能被一个执行上下文使用"变成
//! 一个可组合的 RAII 原语，供 [`super::spi::SharedSpiBus`] / [`super::i2c::SharedI2c`] 这类共享总线使用。
//!
//! # 为什么复用内核互斥锁（而不是自旋锁）
//!
//! KestrelOS 是抢占式优先级调度：若用裸自旋锁，低优先级任务持锁时被高优先级任务抢占，后者自旋等待
//! 永远等不到前者运行（单核死锁）。因此 [`BusLock`] 包装内核的 [`crate::kernel::sync::Mutex`]：
//!
//! - 等待者**阻塞让出 CPU**，不空转；
//! - 带**优先级继承**（持有者被提升到等待者优先级），缩短反转；
//! - 解锁定向移交给最高优先级的等待者；
//! - 非递归：同一任务重复加锁会 `fail_fast`（协议错误立即暴露，而不是静默自旋）。
//!
//! HAL 门面依赖内核的同步服务是单向的（内核/架构不得依赖 HAL，纯度检查保证），不形成循环。
//!
//! # 边界（必须如实理解）
//!
//! - **只在任务上下文使用**：`kernel::sync::Mutex` 要求有当前任务（`sched::current_index`），
//!   中断上下文不得 `acquire`。M2-05 起 `acquire`/`try_acquire` 在 ISR 中直接 `fail_fast`
//!   （经 `kernel::port::in_isr`，由各 ARM 平台注册），把"ISR 不得取总线锁"从纪律变成运行时拒绝。
//! - 单核假设；SMP 需要跨核互斥语义（M1.2 不实现）。
//! - 持锁期间执行 `Operation::DelayNs` / 阻塞轮询会把持有者保持在运行态并继承等待者优先级，
//!   这是"整段事务互斥"的代价；事务应保持短小。
//! - [`BusLock::acquire`] 是永久等待；**M3-4-C 起**另有 [`BusLock::acquire_timeout`]（等锁有界，
//!   到期 `Err(WaitError::Timeout)` 且不持锁，计数见 [`BusLock::timeouts`]）。仍不提供优先级
//!   天花板/死锁检测。
//!
//! # 诊断
//!
//! [`BusLock::contention`] 记录"尝试获取时发现已被占用"的次数，供自测证明**确实发生过竞争**
//! （而不是"碰巧没并发"）。

use core::sync::atomic::{AtomicU32, Ordering};

use crate::kernel::ipc::{Timeout, WaitError};
use crate::kernel::sync::Mutex;

/// 总线互斥锁：`const fn new()` 可在 `static` 里初始化。
pub struct BusLock {
    inner: Mutex,
    contention: AtomicU32,
    timeouts: AtomicU32,
}

impl BusLock {
    /// 新建未持有的锁（`const`，可直接用于 `static`）。
    pub const fn new() -> Self {
        Self {
            inner: Mutex::new(),
            contention: AtomicU32::new(0),
            timeouts: AtomicU32::new(0),
        }
    }

    /// 尝试获取（不阻塞）：成功返回 RAII 守卫；已被占用返回 `None`。
    ///
    /// **中断上下文调用会 `fail_fast`**（M2-05 上下文边界）：ISR 不得使用共享总线，也不得
    /// 持有内核互斥锁做可能阻塞的手续。
    pub fn try_acquire(&self) -> Option<LockGuard<'_>> {
        if crate::kernel::port::in_isr() {
            crate::fail_fast("bus-lock-in-isr");
        }
        if self.inner.try_lock() {
            Some(LockGuard { lock: self })
        } else {
            self.contention.fetch_add(1, Ordering::Relaxed);
            None
        }
    }

    /// 获取锁，必要时阻塞等待（带优先级继承）；**只在任务上下文使用**。
    ///
    /// 中断上下文调用会 `fail_fast`（不会进入可能阻塞的内核互斥锁路径）。
    pub fn acquire(&self) -> LockGuard<'_> {
        if crate::kernel::port::in_isr() {
            crate::fail_fast("bus-lock-in-isr");
        }
        if !self.inner.try_lock() {
            self.contention.fetch_add(1, Ordering::Relaxed);
            self.inner.lock();
        }
        LockGuard { lock: self }
    }

    /// 当前是否被持有（诊断用；`false` 不代表下一条指令时仍空闲）。
    pub fn is_held(&self) -> bool {
        self.inner.owner().is_some()
    }

    /// M3-4-C（C1）：**限时取锁**——等锁最多 `timeout`；到期返回 `Err(WaitError::Timeout)`，
    /// **返回时不持锁**，并把「等锁超时」计数 +1（[`BusLock::timeouts`]）。
    ///
    /// 语义与 [`BusLock::acquire`] 相同（阻塞让出 CPU + 优先级继承 + ISR 拒绝 + 非递归），
    /// 只是把"永久等待"换成"有界等待"：内核 `Mutex::lock_timeout` 的既有语义。
    /// `Timeout::Immediate` 等价于"立刻试一次"（失败即 `Err(Timeout)`，不阻塞）。
    ///
    /// **中断上下文调用会 `fail_fast`**（与 `acquire` 同一条边界）。
    pub fn acquire_timeout(&self, timeout: Timeout) -> Result<LockGuard<'_>, WaitError> {
        if crate::kernel::port::in_isr() {
            crate::fail_fast("bus-lock-in-isr");
        }
        if self.inner.try_lock() {
            return Ok(LockGuard { lock: self });
        }
        self.contention.fetch_add(1, Ordering::Relaxed);
        match self.inner.lock_timeout(timeout) {
            Ok(()) => Ok(LockGuard { lock: self }),
            Err(e) => {
                self.timeouts.fetch_add(1, Ordering::Relaxed);
                Err(e)
            }
        }
    }

    /// 记录到的竞争次数（诊断/自测断言用）。
    pub fn contention(&self) -> u32 {
        self.contention.load(Ordering::Relaxed)
    }

    /// 记录到的「等锁超时」次数（诊断/自测断言用；M3-4-C）。
    pub fn timeouts(&self) -> u32 {
        self.timeouts.load(Ordering::Relaxed)
    }
}

impl Default for BusLock {
    fn default() -> Self {
        Self::new()
    }
}

/// 锁守卫：`Drop` 一定解锁（含提前返回与错误路径）。
pub struct LockGuard<'a> {
    lock: &'a BusLock,
}

impl LockGuard<'_> {
    /// 守卫对应的锁（诊断/断言用）。
    pub fn lock(&self) -> &BusLock {
        self.lock
    }
}

impl Drop for LockGuard<'_> {
    fn drop(&mut self) {
        self.lock.inner.unlock();
    }
}
