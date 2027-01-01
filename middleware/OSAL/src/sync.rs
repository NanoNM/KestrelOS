//! OSAL 同步原语：互斥锁、计数信号量、事件组。
//!
//! # 为什么三类原语放在同一个 trait
//!
//! Middleware 需要同时持有若干同步对象（例如消息总线同时用互斥锁保护 Topic 表、
//! 用信号量做"有新消息"计数、用事件组做状态达成通知）。若拆成三个 trait，所有
//! Middleware 签名都要写三个 bound，而移植时没有任何收益：三个能力都在同一个
//! Adapter 里，可选性由 [`crate::Capabilities`] 声明即可（指南 §4.2 要求的是
//! "可选能力必须明确声明"，不要求"每项能力单独一个 trait"）。
//!
//! 可选性通过能力标志表达：
//!
//! | 能力 | 对应方法 |
//! | --- | --- |
//! | [`crate::Capabilities::MUTEX`] | `mutex_*` |
//! | [`crate::Capabilities::SEMAPHORE`] | `semaphore_*` |
//! | [`crate::Capabilities::EVENT`] | `event_*` |
//!
//! 未声明的能力，相应方法必须返回 [`OsalError::NotSupported`]。
//!
//! # 语义要求（跨 OS 的共同底线）
//!
//! - 互斥锁：**有所有权**，只有持有者能解锁；锁定与解锁都只允许任务上下文，ISR
//!   调用必须返回 `WrongContext`；非递归（重复加锁返回 `Deadlock` 或阻塞到超时，
//!   不得静默成功）；可选提供优先级继承
//!   （[`crate::Capabilities::MUTEX_PRIORITY_INHERITANCE`]），Middleware **不得**
//!   依赖继承来保证时序；
//! - 信号量：计数 `0..=max`，`give` 到上限返回 `WouldBlock`；**任务与 ISR 都可 give**；
//! - 事件组：32 位位图，可"全置位/任一置位"等待，可选 `clear_on_exit` 语义；
//!   `set`/`clear` 可在 ISR 中调用；
//! - 所有阻塞等待都被 [`Timeout`] 约束，超时返回 [`OsalError::Timeout`] 且
//!   **没有获得**对象（不会留下"拿到锁又超时"的中间态）。

use crate::error::OsalError;
use crate::timeout::Timeout;
use crate::types::{EventHandle, MutexHandle, SemaphoreHandle};

/// 事件组的等待模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WaitMode {
    /// 关心的位**全部**置位才算满足。
    All,
    /// 关心的位**任一**置位即算满足。
    Any,
}

/// 同步原语接口。
///
/// 上下文约束（逐方法标注）；总原则：**阻塞类方法只能在任务上下文调用**，
/// 在 ISR 中调用必须返回 [`OsalError::WrongContext`]，而不是默默阻塞住中断。
pub trait SyncOps {
    /// 创建一个互斥锁（初始未持有）。
    ///
    /// 失败：`ResourceExhausted`（对象池满）、`NotSupported`（未声明 `MUTEX`）、
    /// `WrongContext`（在 ISR 中创建）。
    fn mutex_create(&self) -> Result<MutexHandle, OsalError>;

    /// 加锁，最多等待 `timeout`。
    ///
    /// 任务上下文；在 ISR 中调用返回 `WrongContext`。
    ///
    /// 成功返回后调用者持锁，必须配对 [`SyncOps::mutex_unlock`]。
    /// `Deadlock`：同一任务重复加锁非递归锁（若 OS 能检测）。
    fn mutex_lock(&self, mutex: MutexHandle, timeout: Timeout) -> Result<(), OsalError>;

    /// 非阻塞加锁：已被占用时返回 `WouldBlock`（保留 `mutex_lock`+`NoWait` 也能表达，
    /// 这里单独提供是为了让调用点意图明确）。
    fn mutex_try_lock(&self, mutex: MutexHandle) -> Result<(), OsalError>;

    /// 解锁。仅允许任务上下文调用；ISR 中调用必须返回 `WrongContext`。
    ///
    /// 非持有者解锁返回 `PermissionDenied`。
    fn mutex_unlock(&self, mutex: MutexHandle) -> Result<(), OsalError>;

    /// 创建计数信号量。
    ///
    /// - `initial`：初始计数，`<= max`；
    /// - `max`：上限，`>= 1`；`initial == 0` 表示创建即"无令牌"。
    ///
    /// 失败：`InvalidParameter`（`max == 0` 或 `initial > max`）、`ResourceExhausted`、
    /// `NotSupported`（未声明 `SEMAPHORE`）、`WrongContext`。
    fn semaphore_create(&self, initial: u32, max: u32) -> Result<SemaphoreHandle, OsalError>;

    /// 取一个令牌，最多等待 `timeout`。任务上下文。
    fn semaphore_take(&self, semaphore: SemaphoreHandle, timeout: Timeout)
    -> Result<(), OsalError>;

    /// 非阻塞取令牌：无令牌返回 `WouldBlock`。
    fn semaphore_try_take(&self, semaphore: SemaphoreHandle) -> Result<(), OsalError>;

    /// 归还一个令牌。**任务与 ISR 都可调用**；到上限返回 `WouldBlock`（不静默丢弃）。
    fn semaphore_give(&self, semaphore: SemaphoreHandle) -> Result<(), OsalError>;

    /// 当前令牌数。
    fn semaphore_count(&self, semaphore: SemaphoreHandle) -> Result<u32, OsalError>;

    /// 创建一个全 0 位图的事件组。
    fn event_create(&self) -> Result<EventHandle, OsalError>;

    /// 置位，返回置位前的位图。**任务与 ISR 都可调用。**
    fn event_set(&self, event: EventHandle, bits: u32) -> Result<u32, OsalError>;

    /// 清位，返回清位前的位图。
    fn event_clear(&self, event: EventHandle, bits: u32) -> Result<u32, OsalError>;

    /// 读当前位图（不清位、不阻塞）。
    fn event_get(&self, event: EventHandle) -> Result<u32, OsalError>;

    /// 阻塞等待位图条件满足，最多等 `timeout`。任务上下文。
    ///
    /// - `mode`：全部/任一；
    /// - `clear_on_exit`：满足后清掉 `bits` 中已置位的位（FreeRTOS "clear on exit" 语义）；
    /// - 成功返回**清除前**的位图（与 KestrelOS `kernel::event::Event::wait` 一致）。
    ///
    /// "被虚假唤醒后重试条件"是适配器的责任：OSAL 只承诺"返回时条件或满足、或超时"。
    fn event_wait(
        &self,
        event: EventHandle,
        bits: u32,
        mode: WaitMode,
        clear_on_exit: bool,
        timeout: Timeout,
    ) -> Result<u32, OsalError>;

    /// 非阻塞等待：条件未满足返回 `WouldBlock`，不清位。
    fn event_try_wait(
        &self,
        event: EventHandle,
        bits: u32,
        mode: WaitMode,
    ) -> Result<u32, OsalError>;
}
