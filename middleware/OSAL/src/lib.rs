// 生产构建是 `no_std`（只有 `core`）；`cargo test` 在宿主机上运行时才启用标准库，
// 因为测试框架（libtest）本身需要 `std`。
#![cfg_attr(not(test), no_std)]
#![deny(unsafe_op_in_unsafe_fn)]

//! # OSAL — Operating System Abstraction Layer
//!
//! OSAL 是 **Middleware 与具体 OS 之间的唯一接口契约**（指南 `middleware/OSAL/guide.md` §4）。
//! 本 crate 只定义契约与 OS 无关的数据类型，**不含任何 OS 具体实现**；每种 OS 提供自己的
//! Adapter 把这里的接口映射到该 OS。
//!
//! ```text
//! Application
//!      ↓
//! Middleware API / Core        （依赖 Osal 契约，不认识具体 OS）
//!      ↓
//! OSAL（本 crate）             ← 契约边界，零依赖、no_std、无动态内存
//!      ↓
//! OS Adapter                   （KestrelOS / FreeRTOS / Zephyr …）
//!      ↓
//! OS + Hardware
//! ```
//!
//! 详细规范（不变量、上下文规则、逐项映射表、验收与测试计划、未决问题）见
//! `middleware/OSAL/design.md`；本页只是契约摘要。
//!
//! ## 1. 五条不变量
//!
//! 1. **零依赖**：本 crate 的 `[dependencies]` 恒为空；契约层不得绑定任何 OS、生态或芯片。
//! 2. **无泄露**：句柄、错误、时间点、统计结构都是 OSAL 自有类型，内核对象指针/私有
//!    错误码/架构概念不得出现在公共接口里。
//! 3. **无堆可选**：所有能力都能在没有动态内存的前提下工作；需要内存的接口是可选能力
//!    （[`Capabilities::MEMORY`]），且**默认不支持**。
//! 4. **能力诚实**：声明支持就必须可用，声明不支持就必须返回 [`OsalError::NotSupported`]；
//!    由 [`conformance::audit`] 机械对账，不允许"不支持却假装可用"。
//! 5. **语义统一**：超时用 [`Timeout`]、错误用 [`OsalError`]、时间用 [`Instant`]（微秒），
//!    不使用任何 OS 专有的 tick/错误码/句柄类型。
//!
//! ## 2. 上下文规则（总表）
//!
//! | 接口 | 任务上下文 | ISR | 说明 |
//! | --- | --- | --- | --- |
//! | [`TimeOps::now`] / `resolution` | ✓ | ✓ | 必须无阻塞、常数时间 |
//! | [`TimeOps::delay`] / `delay_until` | ✓ | ✗ `WrongContext` | ISR 里不能睡眠 |
//! | [`CriticalOps::critical`] | ✓ | ✓ | 必须可嵌套；必须短且有界 |
//! | [`CriticalOps::in_isr`] | ✓ | ✓ | 本身不得阻塞 |
//! | [`TaskOps::task_create`] / `task_delete` / `task_set_priority` | ✓ | ✗ | ISR 里创建任务属未定义 |
//! | [`TaskOps::task_exit`] | ✓ | ✗ | 永不返回 |
//! | [`TaskOps::task_yield`] | ✓ | ✗ | |
//! | [`TaskOps::task_self`] / `task_priority` | ✓ | ✓（返回 `None`） | |
//! | [`SyncOps::mutex_lock`] / `semaphore_take` / `event_wait` | ✓ | ✗ | 阻塞类一律禁止进 ISR |
//! | [`SyncOps::mutex_try_lock`] / `semaphore_try_take` / `event_try_wait` | ✓ | ✗ | 无等待，但仍要求非阻塞；ISR 中请用 `set/give` 一侧 |
//! | [`SyncOps::mutex_unlock`] | ✓ | ✗ `WrongContext` | 互斥锁所有权属于任务，不允许 ISR 解锁 |
//! | [`SyncOps::semaphore_give`] / `event_set` / `event_clear` | ✓ | ✓ | ISR → 任务的唤醒方向 |
//! | [`IpcOps::queue_send`]/`queue_receive`（阻塞） | ✓ | ✗ | |
//! | [`IpcOps::queue_try_send`] / `queue_try_receive` | ✓ | 仅当 [`Capabilities::IPC_FROM_ISR`] | |
//! | [`IpcOps::queue_create`] / `delete` / `close` | ✓ | ✗ | 生命周期操作只在任务里做 |
//! | [`IpcOps::queue_len`] / `queue_stats` | ✓ | ✓（近似值） | |
//! | [`MemoryOps::alloc`] / `free` | ✓ | ✗ | ISR 里分配会拉高最坏中断延迟 |
//! | [`DiagnosticsOps::log`] | ✓ | ✓（可被裁剪） | 不得阻塞、不得进临界区 |
//! | [`DiagnosticsOps::tasks`] / `task_info` | ✓ | ✓（近似值） | O(任务数)，勿放高频路径 |
//!
//! "✗ `WrongContext`" 是**契约要求**：适配器必须返回 [`OsalError::WrongContext`]，而不是
//! 默默阻塞住中断。
//!
//! ## 3. 模块地图
//!
//! | 模块 | 内容 | 对应指南 §4.1 |
//! | --- | --- | --- |
//! | [`types`] | 句柄、句柄表、[`Instant`]、[`TaskState`] | 句柄约定 |
//! | [`error`] | [`OsalError`] 与语义 | 统一错误类型 |
//! | [`timeout`] | [`Timeout`] 与节拍换算 | 统一超时语义 |
//! | [`priority`] | [`Priority`] | 任务优先级 |
//! | [`capabilities`] | [`Capabilities`] / [`CapabilityOps`] | 可选能力必须声明 |
//! | [`task`] | [`TaskOps`] | Task |
//! | [`sync`] | [`SyncOps`]（互斥锁/信号量/事件组） | Sync |
//! | [`time`] | [`TimeOps`] | Time |
//! | [`ipc`] | [`IpcOps`]（定长槽队列） | IPC |
//! | [`critical`] | [`CriticalOps`] | Critical |
//! | [`memory`] | [`MemoryOps`]（可选，默认不支持） | Memory |
//! | [`diagnostics`] | [`DiagnosticsOps`] | Diagnostics |
//! | [`conformance`] | [`conformance::audit`] | 能力诚实性的机械检查 |
//!
//! 指南 §4.1 提到的 Atomic 能力以**目标属性**形式声明（[`Capabilities::ATOMIC_U64`]），
//! 不单独成模块：原子性由 `core::sync::atomic` 提供，OSAL 不需要再抽象一层
//! （指南 §8.10："不为追求抽象而增加不必要的复杂度"）。
//!
//! ## 4. 分发方式
//!
//! - 优先**静态分发**：`fn f<O: Osal>(osal: &O)`，零虚表、零额外 RAM；
//! - [`TimeOps`]/[`SyncOps`]/[`IpcOps`]/[`MemoryOps`]/[`DiagnosticsOps`]/
//!   [`CapabilityOps`] 均可 `&dyn` 使用（对象安全）；
//! - [`TaskOps`] 含 `-> !` 方法、[`CriticalOps`] 含闭包方法，因此**只能**静态分发；
//!   因此 [`Osal`] 整体不承诺对象安全。理由见 `design.md` §3.3。
//!
//! ## 5. 契约版本
//!
//! 适配器在编译期与契约版本绑定：`major` 变化 = 破坏性变更（方法签名/语义），
//! `minor` 变化 = 只新增可选能力/方法。
//!
//! ## 6. 与 Kernel 的关系
//!
//! 本 crate **不**被 Kernel 依赖，Kernel 也不需要知道它（指南 §3.2：Kernel 不得依赖
//! Middleware；OSAL 契约同样不进入 Kernel）。依赖方向只有：
//!
//! ```text
//! Middleware Core ──▶ OSAL ◀── OS Adapter ──▶ Kernel 公共接口
//! ```
//!
//! Adapter 落在 OS 一侧（KestrelOS Adapter 位于本仓库 `src/osal/`，见 `design.md` §7）。

/// 契约主版本：破坏性变更时自增。
pub const CONTRACT_MAJOR: u16 = 1;

/// 契约次版本：只做兼容性新增（新可选能力、新默认方法）时自增。
///
/// 1 = 新增可选能力 [`Capabilities::IPC_DELETE`] 与能力依赖闭合规则
/// （[`Capabilities::DEPENDENCIES`] / `dependency_violations`，由 `conformance::audit` 检查）。
pub const CONTRACT_MINOR: u16 = 1;

pub mod capabilities;
pub mod conformance;
pub mod critical;
pub mod diagnostics;
pub mod error;
pub mod ipc;
pub mod memory;
pub mod priority;
pub mod sync;
pub mod task;
pub mod time;
pub mod timeout;
pub mod types;

pub use capabilities::{Capabilities, CapabilityOps};
pub use critical::CriticalOps;
pub use diagnostics::{DiagnosticsOps, LogLevel, SystemStats, TaskInfo};
pub use error::OsalError;
pub use ipc::{IpcOps, QueueStats};
pub use memory::{MemBlock, MemoryOps, MemoryStats};
pub use priority::Priority;
pub use sync::{SyncOps, WaitMode};
pub use task::{TaskEntry, TaskOps};
pub use time::TimeOps;
pub use timeout::Timeout;
pub use types::{
    EventHandle, HandleTable, Instant, MutexHandle, ObjectHandle, QueueHandle, SemaphoreHandle,
    TaskHandle, TaskState,
};

/// 一个适配器必须提供的**全部**能力接口。
///
/// 这是 Middleware 唯一需要认识的 OSAL 名字：`fn new<O: Osal>(osal: O)`。
/// 单个能力的可选性由 [`Capabilities`] 声明决定，而不是由类型系统决定——
/// 同一份 Middleware 代码可以在"支持事件组"和"不支持事件组"的 OS 上都编译通过，
/// 只在运行期按声明决定走哪条路径（这才是"双向可替换"的实际含义）。
///
/// 实现方式：任何同时实现全部子 trait 的类型自动成为 [`Osal`]（blanket impl），
/// 适配器不需要写 `impl Osal for KestrelAdapter {}`。
pub trait Osal:
    CapabilityOps
    + TaskOps
    + TimeOps
    + SyncOps
    + IpcOps
    + CriticalOps
    + MemoryOps
    + DiagnosticsOps
{
}

impl<T> Osal for T where
    T: CapabilityOps
        + TaskOps
        + TimeOps
        + SyncOps
        + IpcOps
        + CriticalOps
        + MemoryOps
        + DiagnosticsOps
{
}
