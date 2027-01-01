//! OSAL 诊断能力：日志、系统级计数、任务枚举与每任务快照。
//!
//! # 为什么诊断属于 OSAL 而不是 Middleware
//!
//! "系统里还有多少任务、它们什么状态、时间戳还可信吗"只有 OS 知道。Middleware
//! （尤其是 M5 Time Service & Health Monitor）需要这些**事实**，但不允许直接读内核
//! 内部表。OSAL 因此把"事实"抽象出来，把"判断"（阈值、告警、降级）留给 Middleware。
//!
//! # 成本约束
//!
//! - [`DiagnosticsOps::log`] 必须**无分配、可裁剪**：OS 可以把级别/输出裁成空操作；
//! - [`DiagnosticsOps::tasks`] 是 O(任务数) 甚至 O(栈字数) 的扫描，**不得**放在高频循环；
//! - 所有统计读取都不得阻塞、不得进入长时间临界区；
//! - 诊断本身不得影响关键实时任务（指南 §5 M5 约束）——这是适配器的责任：
//!   统计计数用 `Relaxed` 原子递增即可，不追求精确一致性。

use crate::priority::Priority;
use crate::types::{TaskHandle, TaskState};
use core::time::Duration;

/// 日志级别（顺序即严重程度）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    /// 缺陷/致命错误。
    Error,
    /// 需要关注但不致命。
    Warn,
    /// 正常信息。
    Info,
    /// 调试细节（发布构建通常裁剪）。
    Debug,
}

/// 每任务快照（Health Monitor 的输入）。
///
/// 字段都是"OS 已知的事实"，不含推测值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskInfo {    /// OSAL 句柄；OS 内部任务（空闲任务、守护任务）为 `None`。
    pub handle: Option<TaskHandle>,
    /// 任务名（OS 可能只提供静态短名）。
    pub name: &'static str,
    /// 归一化状态。
    pub state: TaskState,
    /// 基础优先级。
    pub priority: Priority,
    /// 有效优先级（含优先级继承导致的临时提升；不支持继承时等于 `priority`）。
    pub effective_priority: Priority,
    /// 栈已用字节数（历史峰值；OS 若只能提供"当前用量"则必须标注为近似）。
    pub stack_used_bytes: usize,
    /// 栈容量字节数（0 表示 OS 不暴露）。
    pub stack_capacity_bytes: usize,
    /// 累计 CPU 时间（分辨率由 OS 决定；0 表示不统计）。
    pub cpu_time: Duration,
    /// 是否已退役（已退出/已删除，槽位待复用）。
    pub retired: bool,
}

impl TaskInfo {
    /// 空快照（全零/空名），供调用方预置输出缓冲区使用。
    pub const fn empty() -> Self {
        Self {
            handle: None,
            name: "",
            state: TaskState::Dormant,
            priority: Priority::LOWEST,
            effective_priority: Priority::LOWEST,
            stack_used_bytes: 0,
            stack_capacity_bytes: 0,
            cpu_time: Duration::ZERO,
            retired: false,
        }
    }
}

/// 系统级统计（固定大小结构，放在栈上或静态区都可以）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SystemStats {
    /// 存活任务数。
    pub tasks_alive: u32,
    /// 任务容量上限（0 = OS 不暴露）。
    pub task_limit: u32,
    /// 活动互斥锁对象数。
    pub mutex_objects: u32,
    /// 活动信号量对象数。
    pub semaphore_objects: u32,
    /// 活动事件组对象数。
    pub event_objects: u32,
    /// 活动队列对象数。
    pub queue_objects: u32,
    /// 同步/IPC 对象容量上限（0 = OS 不暴露）。
    pub object_limit: u32,
    /// 累计"时间戳非单调"次数（适配器观测到违反单调性的次数；0 = 从未发生）。
    pub time_monotonic_violations: u32,
    /// 累计"与高分辨率时钟失去同步"次数（KestrelOS `kernel::hires::lost_sync()`）。
    pub time_lost_sync: u32,
}

/// 诊断接口。
///
/// 上下文约束：`log` 任意上下文（**实现可裁剪为在 ISR 中丢弃**，见
/// [`crate::Capabilities::DIAG_LOG`] 的说明）；`tasks`/`task_info`/`system_stats`
/// 任务上下文优先（ISR 中调用必须不阻塞，允许返回近似值）。
pub trait DiagnosticsOps {
    /// 输出一条诊断信息（无分配；不含格式化，调用方自行准备文本）。
    ///
    /// 契约：
    ///
    /// - 不得阻塞、不得等待锁；可被裁剪为立即返回；
    /// - 内容与格式不属于契约（不同 OS 输出不同），只有"存在通道"这层语义；
    /// - 不得在临界区内调用（见 [`crate::CriticalOps`]）。
    fn log(&self, level: LogLevel, message: &str);

    /// 系统级统计快照。
    fn system_stats(&self) -> SystemStats;

    /// 枚举任务，把快照写入 `out`，返回**写入条数**（`<= out.len()`）。
    ///
    /// 需要能力 [`crate::Capabilities::DIAG_TASKS`]。**未声明时必须不写任何条目并返回 0**
    /// （不是"写满 0 个"再返回错误——本方法没有 `Result`，能力缺失只能通过返回 0 表达）。
    /// 截断是允许的：无法容纳的任务被丢弃，调用方可用
    /// [`DiagnosticsOps::system_stats`] 的 `tasks_alive` 判断是否截断。
    ///
    /// 成本：O(存活任务数)，若 OS 需要扫描栈算水位则更高；不要放进高频循环。
    fn tasks(&self, out: &mut [TaskInfo]) -> usize;

    /// 单个任务的快照；句柄无效返回 [`crate::OsalError::InvalidHandle`]。
    fn task_info(&self, task: TaskHandle) -> Result<TaskInfo, crate::OsalError>;

    /// 清零累计计数（`time_monotonic_violations`、`time_lost_sync`、队列丢包计数等）。
    ///
    /// 语义：只清"累计型诊断量"，不清对象状态、不动任务；允许被裁剪为空操作。
    fn reset_stats(&self);

    /// 长字符串可用性探测：OS 若对日志长度有限制，返回其上限（字节）。
    ///
    /// 默认实现返回 `None`（不限制）；适配器应如实上报，避免 Middleware 送去一段
    /// 会被内核截断的文本还以为完整。
    fn log_max_bytes(&self) -> Option<usize> {
        None
    }
}
