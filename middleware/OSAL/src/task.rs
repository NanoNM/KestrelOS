//! OSAL 任务管理接口。
//!
//! 覆盖：创建任务、结束当前任务、删除其它任务、让出 CPU、查询/修改优先级。
//! 不覆盖：延时（在 [`crate::TimeOps`]，因为"延时"是时间语义而不是任务语义）、
//! 任务通知（内核实现细节，跨 OS 语义不统一，Middleware 用信号量/事件组表达）。

use crate::error::OsalError;
use crate::priority::Priority;
use crate::types::TaskHandle;

/// OSAL 任务入口函数。
///
/// 参数就是 `task_create` 传入的 `arg`。
///
/// **返回即结束**：从入口函数返回等价于任务自行退出。适配器负责让这条语义成立
/// （KestrelOS Adapter 用跳板调用用户函数，返回后走 `tasks::task_delete_self()`），
/// 因此 Middleware 写普通函数即可，不必写 `-> !` 的入口。
pub type TaskEntry = fn(usize);

/// 任务管理接口。
///
/// 上下文约束：
///
/// - `task_create` / `task_delete` / `task_set_priority`：任务上下文（在 ISR 里必须
///   返回 [`OsalError::WrongContext`]）；
/// - `task_exit`：任务上下文，**永不返回**；
/// - `task_yield`：任务上下文（ISR 里调用返回 `WrongContext`）；
/// - `task_self` / `task_priority`：任意上下文。
///
/// 注意：本 trait 含 `-> !` 方法，因此**不是** trait object 安全的，只能静态分发
/// （`O: TaskOps`）。这是 OSAL 允许的唯一一处对象安全性让步，见 `design.md` §3.3。
pub trait TaskOps {
    /// 创建一个任务并让它进入就绪态。
    ///
    /// - `name`：静态可读名字（诊断用，OS 可以只看前若干字符）；
    /// - `entry`：任务函数，`arg` 原样传给它；
    /// - `priority`：[`Priority`]，数值越大越高；
    /// - `stack_bytes`：栈的最小字节数；适配器按 OS 的栈粒度向上取整，取整后的实际
    ///   容量通过 [`crate::DiagnosticsOps::task_info`] 可查；
    /// - 成功返回任务句柄；失败返回 `ResourceExhausted`（无槽位/无栈块）、
    ///   `InvalidParameter`（`stack_bytes` 为 0 或超出上限）、`NotSupported`
    ///   （能力 `TASK` 未声明）、`WrongContext`（在 ISR 中调用）。
    ///
    /// 新任务从"就绪"开始；是否立即抢占调用者由 OS 的调度策略决定（不是 OSAL 契约）。
    fn task_create(
        &self,
        name: &'static str,
        entry: TaskEntry,
        arg: usize,
        priority: Priority,
        stack_bytes: usize,
    ) -> Result<TaskHandle, OsalError>;

    /// 删除（终止）指定任务，包括它正在等待的对象上的等待。
    ///
    /// 需要能力 [`crate::Capabilities::TASK_EXTERNAL_DELETE`]；未声明时返回 `NotSupported`。
    ///
    /// 契约要求：被删除任务的栈与 TCB 由适配器回收；若它持有互斥锁，适配器必须按 OS
    /// 的所有权规则释放或转移（KestrelOS Kernel 会释放它持有的互斥锁并唤醒等待者）。
    ///
    /// 删除**自己**应改用 [`TaskOps::task_exit`]（前者在部分 OS 上是未定义行为）。
    fn task_delete(&self, task: TaskHandle) -> Result<(), OsalError>;

    /// 结束当前任务，**永不返回**。
    ///
    /// 契约：实现必须在任何路径上都不返回；不能结束自身属于适配器缺陷（KestrelOS 对应
    /// `tasks::task_delete_self()`）。返回类型写成 `!` 就是为了让"不返回"成为编译期事实，
    /// 而不是一句口头约定。
    ///
    /// 在本调用之后不得再执行任何代码——包括 `Drop`。调用方应在调用前释放自己的 OSAL
    /// 资源（队列、信号量等），因为部分 OS 不会代它回收。
    fn task_exit(&self) -> !;

    /// 当前任务的句柄。
    ///
    /// 只有**由本适配器创建的**任务才有 OSAL 句柄；系统任务（空闲任务、定时器守护任务）
    /// 或 OS 启动时创建的静态任务可能没有句柄，此时返回 `None`。
    ///
    /// 任意上下文可调用；ISR 中调用返回 `None`（ISR 不是任务）。
    fn task_self(&self) -> Option<TaskHandle>;

    /// 让出 CPU：把 CPU 让给同优先级/更高优先级的就绪任务。
    ///
    /// 任务上下文；在 ISR 中调用返回 [`OsalError::WrongContext`]。
    fn task_yield(&self) -> Result<(), OsalError>;

    /// 读取任务的**基础**优先级（不是被优先级继承临时抬高后的有效优先级）。
    fn task_priority(&self, task: TaskHandle) -> Result<Priority, OsalError>;

    /// 修改任务的基础优先级。
    ///
    /// 需要能力 [`crate::Capabilities::TASK_PRIORITY_SET`]；未声明时返回 `NotSupported`。
    fn task_set_priority(&self, task: TaskHandle, priority: Priority) -> Result<(), OsalError>;
}
