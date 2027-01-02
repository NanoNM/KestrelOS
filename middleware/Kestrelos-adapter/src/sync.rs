//! OSAL `SyncOps` 的 KestrelOS 映射。
//!
//! | OSAL | Kernel |
//! | --- | --- |
//! | `mutex_create` / `mutex_lock` / `mutex_try_lock` / `mutex_unlock` | [`Mutex`]（非递归、带优先级继承） |
//! | `semaphore_*` | [`Semaphore`]（上限由 Adapter 强制，内核信号量无上限） |
//! | `event_*` | [`Event`]（32 位位图，`set_from_isr` 供 ISR 使用） |
//!
//! # 内核会 `fail_fast` 的路径必须先由 Adapter 拒绝
//!
//! 内核 `Mutex` 的"同一任务重复加锁"和"非持有者解锁"是**协议错误**（`fail_fast`）。
//! OSAL 要求它们分别返回 `Deadlock` / `PermissionDenied`，所以 Adapter 在调用内核前
//! 用 `Mutex::owner()` 判定：
//!
//! - 加锁前：`owner() == Some(当前任务)` → `Deadlock`；
//! - 解锁前：`owner() != Some(当前任务)` → `PermissionDenied`。
//!
//! 判定与调用之间不会插入抢占导致语义翻转：单核下只有当前任务能释放自己持有的锁，
//! 而别的任务解锁会被同一判定拒绝（不会调用内核 `unlock`）。
//!
//! # 生命周期
//!
//! OSAL 的同步能力没有"删除"接口，内核对象也没有；池里的互斥锁/信号量/事件组
//! **终生存在**，槽位分配后不回收。因此 `&'static` 内核对象引用可以安全地跨阻塞调用
//! 持有（见 `resources.rs`）。

use kestrel_osal::{
    EventHandle, MutexHandle, OsalError, SemaphoreHandle, SyncOps, Timeout, WaitMode,
};

use kestrel::kernel::event::Event;
use kestrel::kernel::ipc::WaitError;
use kestrel::kernel::port;
use kestrel::kernel::sync::{Mutex, Semaphore};

use super::adapter::KestrelAdapter;
use super::resources::{
    EVENTS, EVENT_POOL, MUTEXES, MUTEX_POOL, SEMAPHORES, SEMAPHORE_MAX, SEMAPHORE_POOL,
    current_task_index, in_isr,
};
use super::time::kernel_timeout;

/// 句柄 → 互斥锁内核对象。
fn resolve_mutex(handle: MutexHandle) -> Result<(usize, &'static Mutex), OsalError> {
    match MUTEXES.slot_of(handle.raw()) {
        Some(slot) => Ok((slot, &MUTEX_POOL[slot])),
        None => Err(OsalError::InvalidHandle),
    }
}

/// 句柄 → 信号量内核对象（连同 OSAL 上限）。
fn resolve_semaphore(handle: SemaphoreHandle) -> Result<(usize, &'static Semaphore), OsalError> {
    match SEMAPHORES.slot_of(handle.raw()) {
        Some(slot) => Ok((slot, SEMAPHORE_POOL[slot].reference())),
        None => Err(OsalError::InvalidHandle),
    }
}

/// 句柄 → 事件组内核对象。
fn resolve_event(handle: EventHandle) -> Result<&'static Event, OsalError> {
    match EVENTS.slot_of(handle.raw()) {
        Some(slot) => Ok(&EVENT_POOL[slot]),
        None => Err(OsalError::InvalidHandle),
    }
}

/// 内核等待错误 → OSAL 错误（`NoWait` 的失败报 `WouldBlock`）。
fn map_wait(err: WaitError, timeout: Timeout) -> OsalError {
    match err {
        WaitError::Timeout => {
            if timeout.is_no_wait() {
                OsalError::WouldBlock
            } else {
                OsalError::Timeout
            }
        }
        WaitError::Closed => OsalError::Closed,
    }
}

impl SyncOps for KestrelAdapter {
    fn mutex_create(&self) -> Result<MutexHandle, OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        MUTEXES
            .acquire()
            .map(MutexHandle::from_raw)
            .ok_or(OsalError::ResourceExhausted)
    }

    fn mutex_lock(&self, mutex: MutexHandle, timeout: Timeout) -> Result<(), OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        let (_, m) = resolve_mutex(mutex)?;
        if m.owner() == Some(current_task_index()) {
            return Err(OsalError::Deadlock);
        }
        let timeout = timeout.normalized();
        if timeout.is_no_wait() {
            return if m.try_lock() {
                Ok(())
            } else {
                Err(OsalError::WouldBlock)
            };
        }
        let kt = kernel_timeout(timeout)?;
        m.lock_timeout(kt).map_err(|e| map_wait(e, timeout))
    }

    fn mutex_try_lock(&self, mutex: MutexHandle) -> Result<(), OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        let (_, m) = resolve_mutex(mutex)?;
        if m.owner() == Some(current_task_index()) {
            return Err(OsalError::Deadlock);
        }
        if m.try_lock() {
            Ok(())
        } else {
            Err(OsalError::WouldBlock)
        }
    }

    fn mutex_unlock(&self, mutex: MutexHandle) -> Result<(), OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        let (_, m) = resolve_mutex(mutex)?;
        if m.owner() != Some(current_task_index()) {
            return Err(OsalError::PermissionDenied);
        }
        m.unlock();
        Ok(())
    }

    fn semaphore_create(&self, initial: u32, max: u32) -> Result<SemaphoreHandle, OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        if max == 0 || initial > max {
            return Err(OsalError::InvalidParameter);
        }
        let Some(handle) = SEMAPHORES.acquire() else {
            return Err(OsalError::ResourceExhausted);
        };
        let slot = handle.index() as usize;
        // 槽位尚未对外可见：一次性写入带初值的信号量，并记录 OSAL 上限。
        SEMAPHORE_POOL[slot].init(Semaphore::new(initial));
        SEMAPHORE_MAX.with(|m| m[slot] = max);
        Ok(SemaphoreHandle::from_raw(handle))
    }

    fn semaphore_take(
        &self,
        semaphore: SemaphoreHandle,
        timeout: Timeout,
    ) -> Result<(), OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        let (_, sem) = resolve_semaphore(semaphore)?;
        let timeout = timeout.normalized();
        if timeout.is_no_wait() {
            return if sem.try_take() {
                Ok(())
            } else {
                Err(OsalError::WouldBlock)
            };
        }
        let kt = kernel_timeout(timeout)?;
        sem.take(kt).map_err(|e| map_wait(e, timeout))
    }

    fn semaphore_try_take(&self, semaphore: SemaphoreHandle) -> Result<(), OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        let (_, sem) = resolve_semaphore(semaphore)?;
        if sem.try_take() {
            Ok(())
        } else {
            Err(OsalError::WouldBlock)
        }
    }

    fn semaphore_give(&self, semaphore: SemaphoreHandle) -> Result<(), OsalError> {
        let (slot, sem) = resolve_semaphore(semaphore)?;
        let max = SEMAPHORE_MAX.with(|m| m[slot]);
        // "检查上限 + 加一"在同一临界区：内核 `give` 不阻塞，嵌套临界区安全。
        let at_limit = port::critical(|| {
            if sem.count() >= max {
                true
            } else {
                let _ = sem.give();
                false
            }
        });
        if at_limit {
            Err(OsalError::WouldBlock)
        } else {
            Ok(())
        }
    }

    fn semaphore_count(&self, semaphore: SemaphoreHandle) -> Result<u32, OsalError> {
        let (_, sem) = resolve_semaphore(semaphore)?;
        Ok(sem.count())
    }

    fn event_create(&self) -> Result<EventHandle, OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        EVENTS
            .acquire()
            .map(EventHandle::from_raw)
            .ok_or(OsalError::ResourceExhausted)
    }

    fn event_set(&self, event: EventHandle, bits: u32) -> Result<u32, OsalError> {
        let ev = resolve_event(event)?;
        let prev = if in_isr() {
            ev.set_from_isr(bits)
        } else {
            ev.set(bits)
        };
        Ok(prev)
    }

    fn event_clear(&self, event: EventHandle, bits: u32) -> Result<u32, OsalError> {
        let ev = resolve_event(event)?;
        Ok(ev.clear(bits))
    }

    fn event_get(&self, event: EventHandle) -> Result<u32, OsalError> {
        let ev = resolve_event(event)?;
        Ok(ev.get())
    }

    fn event_wait(
        &self,
        event: EventHandle,
        bits: u32,
        mode: WaitMode,
        clear_on_exit: bool,
        timeout: Timeout,
    ) -> Result<u32, OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        let ev = resolve_event(event)?;
        let wait_all = matches!(mode, WaitMode::All);
        let timeout = timeout.normalized();
        // 统一走内核 `wait`（含 `Immediate`）："条件检查 + clear_on_exit 清位"在同一临界区
        // 内完成，避免非阻塞路径上"先查后清"的竞态。
        let kt = kernel_timeout(timeout)?;
        ev.wait(bits, wait_all, clear_on_exit, kt)
            .map_err(|e| map_wait(e, timeout))
    }

    fn event_try_wait(
        &self,
        event: EventHandle,
        bits: u32,
        mode: WaitMode,
    ) -> Result<u32, OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        let ev = resolve_event(event)?;
        let wait_all = matches!(mode, WaitMode::All);
        match ev.try_wait(bits, wait_all) {
            Some(prev) => Ok(prev),
            None => Err(OsalError::WouldBlock),
        }
    }
}
