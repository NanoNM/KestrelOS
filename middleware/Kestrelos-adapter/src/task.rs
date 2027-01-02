//! OSAL `TaskOps` 的 KestrelOS 映射。
//!
//! | OSAL | Kernel |
//! | --- | --- |
//! | `task_create` | [`kestrel::tasks::task_create`]（栈字节 → 字，向上取整到内核档位） |
//! | `task_delete` | [`kestrel::kernel::sched::terminate`] |
//! | `task_exit` | [`kestrel::tasks::task_delete_self`] |
//! | `task_self` | [`kestrel::kernel::sched::current_index`] + 槽位表反查 |
//! | `task_yield` | [`kestrel::tasks::task_yield`] |
//! | `task_priority` | [`kestrel::kernel::task::Task::priority`] |
//! | `task_set_priority` | [`kestrel::kernel::sched::set_priority`] |
//!
//! # 任务入口跳板
//!
//! OSAL 的入口是 `fn(usize)` 且"返回即结束"；内核的入口是
//! `extern "C" fn(*mut u8) -> !`。Adapter 用固定跳板 [`task_trampoline`]，把
//! "入口地址 + 参数" 记在静态槽位里，把**唯一的 `app_param`** 用作槽位标记
//! （每次创建唯一、不复用）；跳板按标记取回入口与参数、调用之，返回后释放槽位并
//! 走 `task_delete_self()`。
//!
//! 内核任务下标通过 `Task::app_entry()/app_param()`（公开只读 API）反查：
//! 创建后立即扫描一次（任务可能已经先运行并退出，此时槽位已被跳板释放，写入是
//! 安全的空操作）；跳板自己首次运行时也会写入一次，保证 `task_self` 在
//! "创建者尚未完成扫描"的窗口里也能工作。

use kestrel_osal::{OsalError, Priority, TaskEntry, TaskHandle, TaskOps};

use kestrel::kernel::{sched, task::Task};
use kestrel::tasks as ktasks;

use super::adapter::KestrelAdapter;
use super::resources::{TASKS, in_isr};

/// 跳板地址（用于扫描内核任务时确认"这是本 Adapter 创建的任务"）。
fn trampoline_addr() -> usize {
    // 与内核 `tasks::task_create` 里 `entry as *const () as usize` 的存法保持一致。
    let f: extern "C" fn(*mut u8) -> ! = task_trampoline;
    f as *const () as usize
}

/// 内核任务入口跳板：读出 OSAL 入口/参数并调用；返回即任务结束。
extern "C" fn task_trampoline(param: *mut u8) -> ! {
    let marker = param as usize;
    let Some((entry, arg)) = TASKS.lookup_by_marker(marker) else {
        // 未知标记：不是本 Adapter 创建的任务（不应发生）→ 直接退出，避免带病运行。
        ktasks::task_delete_self()
    };
    // 先记录自身内核下标，保证入口里调用 task_self() 能拿到句柄。
    TASKS.set_kernel_index_by_marker(marker, sched::current_index());
    if entry != 0 {
        // SAFETY: `entry` 只由 `task_create` 从 `TaskEntry` 写入。
        let f: TaskEntry = unsafe { core::mem::transmute::<usize, TaskEntry>(entry) };
        f(arg);
    }
    // OSAL 契约：入口返回 == 任务自行退出。先还 OSAL 槽位，再让内核退役任务。
    TASKS.release_by_marker(marker);
    ktasks::task_delete_self()
}

/// 按入口标记反查内核任务下标。
fn find_kernel_index(marker: usize) -> Option<usize> {
    for index in 0..sched::capacity() {
        if let Some(t) = sched::task_at(index)
            && !t.is_retired()
            && t.app_param() == marker
            && t.app_entry() == trampoline_addr()
        {
            return Some(index);
        }
    }
    None
}

/// 句柄 → 内核下标（必要时用标记补查一次）。
fn resolve_index(handle: TaskHandle) -> Result<usize, OsalError> {
    if let Some(index) = TASKS.kernel_index(handle) {
        return Ok(index);
    }
    let Some(marker) = TASKS.marker(handle) else {
        return Err(OsalError::InvalidHandle);
    };
    match find_kernel_index(marker) {
        Some(index) => {
            TASKS.set_kernel_index(handle, index);
            Ok(index)
        }
        None => Err(OsalError::InvalidHandle),
    }
}

/// 句柄 → 仍在役的内核任务。
pub(super) fn resolve_task(handle: TaskHandle) -> Result<(usize, &'static Task), OsalError> {
    let index = resolve_index(handle)?;
    match sched::task_at(index) {
        Some(t) if !t.is_retired() => Ok((index, t)),
        _ => Err(OsalError::InvalidHandle),
    }
}

impl TaskOps for KestrelAdapter {
    fn task_create(
        &self,
        name: &'static str,
        entry: TaskEntry,
        arg: usize,
        priority: Priority,
        stack_bytes: usize,
    ) -> Result<TaskHandle, OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        if stack_bytes == 0 {
            return Err(OsalError::InvalidParameter);
        }
        // 字节 → 字（向上取整）；超过内核单栈上限直接拒绝（不悄悄给小栈）。
        let stack_words = stack_bytes.div_ceil(4);
        if stack_words == 0 || stack_words > ktasks::LARGE_STACK_WORDS {
            return Err(OsalError::InvalidParameter);
        }
        let entry_addr = entry as usize;
        let Some((handle, marker)) = TASKS.acquire(entry_addr, arg) else {
            return Err(OsalError::ResourceExhausted);
        };
        let created = ktasks::task_create(
            task_trampoline,
            name,
            stack_words,
            marker as *mut u8,
            priority.value(),
        );
        if !created {
            // 内核失败只有"无槽位/无栈块"两类（参数已在上面校验）。
            TASKS.release(handle);
            return Err(OsalError::ResourceExhausted);
        }
        if let Some(index) = find_kernel_index(marker) {
            TASKS.set_kernel_index(handle, index);
        }
        Ok(handle)
    }

    fn task_delete(&self, task: TaskHandle) -> Result<(), OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        let index = resolve_index(task)?;
        if index == sched::current_index() {
            // 删除自己属于必然自锁：契约要求改用 task_exit。
            return Err(OsalError::Deadlock);
        }
        if !sched::terminate(index) {
            // 内核侧已不存在（退役/非法）→ 句柄作废。
            TASKS.release(task);
            return Err(OsalError::InvalidHandle);
        }
        TASKS.release(task);
        // 立即回收退役任务占用的栈块，让后续 task_create 能拿到资源。
        let _ = ktasks::reclaim_stack_blocks();
        Ok(())
    }

    fn task_exit(&self) -> ! {
        if in_isr() {
            // 契约要求永不返回；ISR 里没有"当前任务"可退出。只能停住（不可达的正确用法）。
            loop {
                core::hint::spin_loop();
            }
        }
        // 释放自身 OSAL 槽位（外部删除走 task_delete；此处覆盖自退出）。
        if let Some(handle) = TASKS.find_by_kernel(sched::current_index()) {
            TASKS.release(handle);
        }
        ktasks::task_delete_self()
    }

    fn task_self(&self) -> Option<TaskHandle> {
        if in_isr() || !sched::is_started() {
            return None;
        }
        TASKS.find_by_kernel(sched::current_index())
    }

    fn task_yield(&self) -> Result<(), OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        ktasks::task_yield();
        Ok(())
    }

    fn task_priority(&self, task: TaskHandle) -> Result<Priority, OsalError> {
        let (_, t) = resolve_task(task)?;
        Ok(Priority::new(t.priority()))
    }

    fn task_set_priority(&self, task: TaskHandle, priority: Priority) -> Result<(), OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        let (index, _) = resolve_task(task)?;
        if sched::set_priority(index, priority.value()) {
            Ok(())
        } else {
            Err(OsalError::InvalidHandle)
        }
    }
}
