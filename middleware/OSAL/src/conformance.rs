//! OSAL 一致性审计：把"能力声明必须与行为一致"变成可机械执行的检查。
//!
//! 指南 §4.2 要求"可选能力必须明确声明；不支持的能力不得伪装成已支持"。声明本身
//! 只是一句话；本模块提供 [`audit`]，用**不改变对象数量、不阻塞**的探针把这句声明
//! 逐项对账。
//!
//! # 检查项（全部满足才算通过）
//!
//! 1. **[`Capabilities::MANDATORY`] 全部声明**——缺失属于适配器缺陷；
//! 2. **能力依赖闭合**：每个已声明能力的前置能力（[`Capabilities::DEPENDENCIES`]）
//!    也必须已声明（例：`IPC_CLOSE`/`IPC_FROM_ISR`/`IPC_DELETE` 需要 `IPC`，
//!    `MUTEX_PRIORITY_INHERITANCE` 需要 `MUTEX`，`DIAG_INTERNAL_TASKS` 需要 `DIAG_TASKS`，
//!    `TASK_*` 需要 `TASK`）；
//! 3. **上下文前提**：`in_isr()` 为 `false`（审计必须在任务上下文调用）；
//! 4. **时钟单调**：连续两次 `now()` 不倒退；`resolution()` 非零；
//! 5. **能力诚实性**（声明与行为一致）：
//!    - `MEMORY`：声明 ⇒ `alloc` 不得返回 `NotSupported`；未声明 ⇒ 必须返回 `NotSupported`；
//!    - `IPC` / `MUTEX` / `SEMAPHORE` / `EVENT` / `TASK`：未声明 ⇒ 对应 `*_create` 必须返回
//!      `NotSupported`；已声明时**不探测**（避免消耗适配器的对象池容量）；
//!    - `TASK_EXTERNAL_DELETE`：未声明 ⇒ `task_delete` 必须拒绝（`NotSupported` 或
//!      `InvalidHandle`——两者都说明它没有删除任何任务）；
//!    - `DIAG_TASKS`：未声明 ⇒ `tasks()` 必须返回 0 且不写条目；
//! 6. **声明恒定**：`capabilities()` 两次调用结果一致（不允许随上下文变化）。
//!
//! # 审计允许的副作用
//!
//! "无副作用"的说法过于宽泛，本审计的准确承诺是：**不改变对象数量、不阻塞、不改任务
//! 状态**。唯一的资源动作是 `MEMORY` 对账时的一次**成对** `alloc`+`free`（净占用为
//! 零）；该动作可能推进适配器的内存统计计数器（`used_bytes`/`peak_bytes`/
//! `alloc_failures`），因此不要把这些计数器当作"只有业务代码才会改动"的量。
//!
//! # 使用方式
//!
//! ```ignore
//! // 自测/启动自检中，任务上下文调用：
//! let report = kestrel_osal::conformance::audit(&adapter);
//! if let Some(name) = report.failures().next() {
//!     diag.log(LogLevel::Error, name);
//! }
//! ```
//!
//! # 不检查什么
//!
//! - 不验证已声明能力的**功能正确性**（阻塞/超时/唤醒/优先级继承等需要跑真实任务，
//!   属于适配器自己的集成测试与实机自测，不是一次快照审计能覆盖的）；结构性不可审计的
//!   能力清单见 `design.md` §6.3；
//! - 不创建/删除对象（因此可以在系统运行中反复调用）；
//! - 不检查日志内容。

use crate::capabilities::Capabilities;
use crate::diagnostics::TaskInfo;
use crate::error::OsalError;
use crate::priority::Priority;
use crate::task::TaskEntry;
use crate::types::{ObjectHandle, TaskHandle};
use crate::Osal;
use core::time::Duration;

/// 审计报告（固定大小，无动态内存）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    checked: u16,
    failed: u16,
    first_failures: [Option<&'static str>; Self::MAX_FAILURES],
}

impl Report {
    /// 最多记住多少条失败项（超出只计数，不记名）。
    pub const MAX_FAILURES: usize = 8;

    /// 空报告。
    pub const fn new() -> Self {
        Self {
            checked: 0,
            failed: 0,
            first_failures: [None; Self::MAX_FAILURES],
        }
    }

    /// 实际执行了多少项检查。
    pub const fn checked(&self) -> u16 {
        self.checked
    }

    /// 失败项数（可能大于记录的条数上限）。
    pub const fn failed(&self) -> u16 {
        self.failed
    }

    /// 是否全部通过。
    pub const fn is_ok(&self) -> bool {
        self.failed == 0
    }

    /// 逐条列出记住的失败原因（最多 [`Report::MAX_FAILURES`] 条）。
    pub fn failures(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.first_failures.iter().flatten().copied()
    }

    fn record(&mut self, ok: bool, name: &'static str) {
        self.checked = self.checked.saturating_add(1);
        if !ok {
            self.failed = self.failed.saturating_add(1);
            let slot = self.failed as usize - 1;
            if slot < Self::MAX_FAILURES {
                self.first_failures[slot] = Some(name);
            }
        }
    }
}

impl Default for Report {
    fn default() -> Self {
        Self::new()
    }
}

/// 审计用探针任务入口（永不应当被真正调度：只在能力缺失时被调用，必须直接失败）。
fn audit_probe_entry(_: usize) {}

/// 对一个适配器执行一致性审计。
///
/// 前提：在**任务上下文**调用（报告里也会检查这一点）。本函数不分配、不删除任何对象，
/// 不阻塞，可在系统运行期间调用。
pub fn audit<O: Osal>(osal: &O) -> Report {
    let mut report = Report::new();
    let caps = osal.capabilities();

    // 1. 必须能力齐全。
    report.record(
        caps.missing(Capabilities::MANDATORY).is_empty(),
        "capabilities: mandatory set incomplete",
    );

    // 1b. 能力依赖闭合：声明某能力必须同时声明它的前置能力（见 `Capabilities::DEPENDENCIES`）。
    report.record(
        caps.dependency_violations().is_empty(),
        "capabilities: dependency not satisfied (declared capability lacks its prerequisite)",
    );

    // 2. 上下文前提（审计本身要求任务上下文）。
    report.record(!osal.in_isr(), "context: audit must run in a task context");

    // 3. 时钟单调性与分辨率。
    let first = osal.now();
    let second = osal.now();
    report.record(
        second.micros() >= first.micros(),
        "time: now() went backwards",
    );
    report.record(
        osal.resolution() > Duration::ZERO,
        "time: resolution() is zero",
    );

    // 4a. MEMORY 诚实性（可逆：声明了支持就真的分配一次并立刻归还）。
    if caps.contains(Capabilities::MEMORY) {
        match osal.alloc(16, 4) {
            Ok(block) => {
                let len = block.len();
                osal.free(block);
                report.record(len >= 16, "memory: alloc() returned a short block");
            }
            Err(OsalError::NotSupported) => report.record(
                false,
                "memory: MEMORY declared but alloc() returns NotSupported",
            ),
            // 资源类失败是允许的（池满/碎片），不构成"声明与行为不一致"。
            Err(_) => report.record(true, "memory: alloc() failed for a resource reason"),
        }
    } else {
        match osal.alloc(16, 4) {
            Ok(block) => {
                osal.free(block);
                report.record(
                    false,
                    "memory: MEMORY not declared but alloc() succeeded",
                );
            }
            Err(OsalError::NotSupported) => report.record(
                true,
                "memory: undeclared MEMORY correctly reports NotSupported",
            ),
            Err(_) => report.record(
                false,
                "memory: MEMORY not declared but alloc() returned another error",
            ),
        }
    }

    // 4b. 创建类能力：只在"未声明"时探测，避免消耗适配器对象池。
    if !caps.contains(Capabilities::IPC) {
        report.record(
            matches!(osal.queue_create(1, 4), Err(OsalError::NotSupported)),
            "ipc: IPC not declared but queue_create() did not return NotSupported",
        );
    }
    if !caps.contains(Capabilities::MUTEX) {
        report.record(
            matches!(osal.mutex_create(), Err(OsalError::NotSupported)),
            "sync: MUTEX not declared but mutex_create() did not return NotSupported",
        );
    }
    if !caps.contains(Capabilities::SEMAPHORE) {
        report.record(
            matches!(osal.semaphore_create(0, 1), Err(OsalError::NotSupported)),
            "sync: SEMAPHORE not declared but semaphore_create() did not return NotSupported",
        );
    }
    if !caps.contains(Capabilities::EVENT) {
        report.record(
            matches!(osal.event_create(), Err(OsalError::NotSupported)),
            "sync: EVENT not declared but event_create() did not return NotSupported",
        );
    }
    if !caps.contains(Capabilities::TASK) {
        let entry: TaskEntry = audit_probe_entry;
        report.record(
            matches!(
                osal.task_create("osal-audit", entry, 0, Priority::LOWEST, 256),
                Err(OsalError::NotSupported)
            ),
            "task: TASK not declared but task_create() did not return NotSupported",
        );
    }

    // 4c. 删除能力：未声明时不得删掉任何东西。
    if !caps.contains(Capabilities::TASK_EXTERNAL_DELETE) {
        let bogus = TaskHandle::from_raw(ObjectHandle::INVALID);
        report.record(
            matches!(
                osal.task_delete(bogus),
                Err(OsalError::NotSupported) | Err(OsalError::InvalidHandle)
            ),
            "task: TASK_EXTERNAL_DELETE not declared but task_delete() returned success/other",
        );
    }

    // 4d. 诊断任务枚举：未声明必须返回 0。
    if !caps.contains(Capabilities::DIAG_TASKS) {
        let mut buf = [TaskInfo::empty()];
        report.record(
            osal.tasks(&mut buf) == 0,
            "diag: DIAG_TASKS not declared but tasks() reported entries",
        );
    }

    // 5. 声明恒定。
    report.record(
        osal.capabilities() == caps,
        "capabilities: capabilities() changed between calls",
    );

    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_counts_and_truncates() {
        let mut report = Report::new();
        for i in 0..12 {
            report.record(false, "fail");
            let _ = i;
        }
        assert_eq!(report.checked(), 12);
        assert_eq!(report.failed(), 12);
        assert!(!report.is_ok());
        assert_eq!(report.failures().count(), Report::MAX_FAILURES);
    }

    #[test]
    fn empty_report_is_ok() {
        let report = Report::new();
        assert!(report.is_ok());
        assert_eq!(report.checked(), 0);
        assert_eq!(report.failures().count(), 0);
    }
}
