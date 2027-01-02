//! OSAL `DiagnosticsOps` 的 KestrelOS 映射。
//!
//! | OSAL | Kernel |
//! | --- | --- |
//! | `log` | `kestrel::kprintln!`（固定缓冲打印；ISR 中裁剪为空操作） |
//! | `system_stats` | `sched::live_task_count/capacity`、各槽位表 `used()`、`hires::lost_sync` |
//! | `tasks` / `task_info` | `sched::task_at` + `kernel::task::Task` 只读访问器 |
//!
//! - `DIAG_TASKS` 与 `DIAG_INTERNAL_TASKS` 都已声明：枚举覆盖内核里全部在役任务
//!   （含 idle/定时器守护等系统任务），系统任务的 `handle` 为 `None`，Adapter 创建的
//!   任务带 OSAL 句柄。
//! - `reset_stats` 清 Adapter 自己累计的"时间戳倒退次数"；队列丢包/收发计数与
//!   `hires::lost_sync` 属于内核计数器，内核不提供清零接口 ⇒ 保持累计（如实标注）。
//! - 所有读取都不阻塞、不进长临界区（槽位表读取只是一次关中断的表扫描）。
//! - 已退役任务不写入 `TaskInfo`（`tasks_alive` 同样只计在役任务，便于调用方判断截断）。

use core::time::Duration;

use kestrel_osal::{
    DiagnosticsOps, LogLevel, OsalError, Priority, SystemStats, TaskHandle, TaskInfo, TaskState,
};

use kestrel::kernel::task::Task as KernelTask;
use kestrel::kernel::task::TaskState as KernelTaskState;
use kestrel::kernel::{hires, port, sched, time};

use super::adapter::KestrelAdapter;
use super::ipc::QUEUES;
use super::resources::{
    EVENTS, EVENT_SLOTS, MUTEXES, MUTEX_SLOTS, SEMAPHORES, SEM_SLOTS, TASKS,
};
use super::task::resolve_task;
use super::time::{monotonic_violations, reset_monotonic_violations};

fn map_state(state: Option<KernelTaskState>) -> TaskState {
    match state {
        Some(KernelTaskState::Running) => TaskState::Running,
        Some(KernelTaskState::Ready) => TaskState::Ready,
        Some(KernelTaskState::Blocked) => TaskState::Blocked,
        _ => TaskState::Dormant,
    }
}

/// 内核任务 → OSAL 任务快照。
fn snapshot(index: usize, t: &'static KernelTask) -> TaskInfo {
    let hz = time::ticks_per_second().max(1) as u64;
    let cpu_us = ((t.cpu_ticks() as u64) * 1_000_000) / hz;
    TaskInfo {
        handle: TASKS.find_by_kernel(index),
        name: t.name(),
        state: map_state(t.state()),
        priority: Priority::new(t.priority()),
        effective_priority: Priority::new(t.effective_priority()),
        stack_used_bytes: t.stack_high_water_words() * 4,
        stack_capacity_bytes: t.stack_capacity_words() * 4,
        cpu_time: Duration::from_micros(cpu_us),
        retired: t.is_retired(),
    }
}

impl DiagnosticsOps for KestrelAdapter {
    fn log(&self, level: LogLevel, message: &str) {
        // ISR 中裁剪：控制台打印不保证有界/非阻塞（契约允许裁剪为立即返回）。
        if port::in_isr() {
            return;
        }
        let tag = match level {
            LogLevel::Error => "ERROR",
            LogLevel::Warn => "WARN",
            LogLevel::Info => "INFO",
            LogLevel::Debug => "DEBUG",
        };
        kestrel::kprintln!("[osal:{}] {}", tag, message);
    }

    fn system_stats(&self) -> SystemStats {
        SystemStats {
            tasks_alive: sched::live_task_count() as u32,
            task_limit: sched::capacity() as u32,
            mutex_objects: MUTEXES.used() as u32,
            semaphore_objects: SEMAPHORES.used() as u32,
            event_objects: EVENTS.used() as u32,
            queue_objects: QUEUES.used() as u32,
            object_limit: (MUTEX_SLOTS + SEM_SLOTS + EVENT_SLOTS + super::ipc::QUEUE_SLOTS) as u32,
            time_monotonic_violations: monotonic_violations(),
            time_lost_sync: hires::lost_sync(),
        }
    }

    fn tasks(&self, out: &mut [TaskInfo]) -> usize {
        let mut written = 0;
        for index in 0..sched::capacity() {
            if written >= out.len() {
                break;
            }
            let Some(t) = sched::task_at(index) else {
                continue;
            };
            if t.is_retired() {
                continue;
            }
            out[written] = snapshot(index, t);
            written += 1;
        }
        written
    }

    fn task_info(&self, task: TaskHandle) -> Result<TaskInfo, OsalError> {
        let (index, t) = resolve_task(task)?;
        Ok(snapshot(index, t))
    }

    fn reset_stats(&self) {
        // 只清 Adapter 自己的累计量；内核计数器没有清零接口，保持累计（见模块文档）。
        reset_monotonic_violations();
    }

    fn log_max_bytes(&self) -> Option<usize> {
        // 控制台使用固定格式缓冲，超长文本会被分块打印；不设上限。
        None
    }
}
