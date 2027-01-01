//! OSAL 基础 IPC：定长槽消息队列。
//!
//! # 为什么是"队列"而不是"消息总线"
//!
//! 指南 §5 把发布/订阅交给 Middleware（M1 Message Bus），OSAL 只提供**最小**的
//! 异步消息通道。跨 OS 能统一的东西很少：一个固定容量、固定最大消息长度、
//! 支持阻塞/超时/关闭的队列，是所有 RTOS 都有的。
//!
//! # 契约要点
//!
//! - **定长槽 + 变长载荷**：创建时声明 `slot_bytes`（单条消息的载荷上限），
//!   发送时 `msg.len() <= slot_bytes`，接收返回实际长度。
//!   这样既让容量可静态规划（每槽固定占用），又允许调用方发比较短的消息；
//! - 适配器负责长度记账（KestrelOS Adapter 的实现方案见 `design.md` §7.5）；
//! - **不覆盖**：队列满时 `send` 不会丢掉旧消息——要么阻塞、要么 `WouldBlock`。
//!   "覆盖策略"属于 Middleware（Message Bus 的覆盖/丢弃策略）；
//! - **关闭语义**（可选能力 [`crate::Capabilities::IPC_CLOSE`]）：`close` 之后
//!   全部等待者被唤醒并得到 `Closed`，后续收发也返回 `Closed`；
//! - **删除语义**（可选能力 [`crate::Capabilities::IPC_DELETE`]）：`queue_delete` 回收
//!   对象与资源、句柄随之失效。`IPC_CLOSE` 与 `IPC_DELETE` **互不蕴含**：静态分配队列的
//!   OS 可以只支持关闭（KestrelOS 即如此）；
//! - 超时返回 `Timeout` 且**消息未被写入/未取出**（调用方仍持有自己的数据）。
//!
//! # 上下文约束
//!
//! | 方法 | 任务上下文 | ISR |
//! | --- | --- | --- |
//! | `queue_try_send` / `queue_receive_nb`（`NoWait`） | 可 | 仅当声明 `IPC_FROM_ISR` |
//! | `queue_send` / `queue_receive`（阻塞） | 可 | ✗ `WrongContext` |
//! | `queue_create` / `queue_delete` / `queue_close` | 可 | ✗ `WrongContext` |
//! | `queue_len` / `queue_capacity` / `queue_stats` | 可 | 可（尽力而为的近似快照） |

use crate::error::OsalError;
use crate::timeout::Timeout;
use crate::types::QueueHandle;

/// 队列的诊断快照（用于丢包统计与容量检查）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct QueueStats {
    /// 设计容量（条数）。
    pub capacity: usize,
    /// 当前条数（近似快照；并发下可能正在变化）。
    pub len: usize,
    /// 累计成功入队条数（16 位以上计数器的低 32 位即可，适配器自行决定是否饱和）。
    pub sent_total: u32,
    /// 累计成功出队条数。
    pub received_total: u32,
    /// 累计"因队列满而失败的发送尝试"次数（`send` 超时与 `try_send` 的 `WouldBlock`
    /// 都计入）。它是"有人想发但没发出去"的度量，不是"系统丢了数据"。
    pub full_events: u32,
    /// 队列是否已关闭。
    pub closed: bool,
}

/// 基础 IPC 接口（消息队列）。
///
/// 消息内容按字节传递，不解释其编码；`slot_bytes` 为单条消息的载荷上限。
///
/// 本 trait 所有方法都按"显式超时"设计（不用 OS 专有的 tick 数），
/// 因此同一个 Middleware 可以在不同节拍频率的 OS 上保持相同语义。
pub trait IpcOps {
    /// 创建队列。
    ///
    /// - `capacity`：最多容纳多少条消息（`>= 1`）；
    /// - `slot_bytes`：单条消息的最大载荷字节数（`>= 1`）；
    ///
    /// 失败：`InvalidParameter`（0 容量/0 槽长/超出 OS 上限）、`ResourceExhausted`
    /// （适配器对象池或静态内存不足）、`NotSupported`（未声明 `IPC`）、`WrongContext`。
    ///
    /// 容量上限属于适配器的**静态资源规划**（KestrelOS 的队列是编译期定长对象）：
    /// 适配器可能把 `capacity`/`slot_bytes` 向上取整到它支持的类型集合，取整后的
    /// 实际值通过 [`IpcOps::queue_stats`] 的 `capacity` 与 `queue_slot_bytes` 可查。
    fn queue_create(&self, capacity: usize, slot_bytes: usize) -> Result<QueueHandle, OsalError>;

    /// 删除队列，释放适配器对象。
    ///
    /// 由能力 [`crate::Capabilities::IPC_DELETE`] 控制：**未声明时必须返回
    /// `NotSupported`**（例如 KestrelOS 的队列是编译期静态对象，只能关闭、不能删除）。
    ///
    /// 与 [`IpcOps::queue_close`] 的关系：`IPC_CLOSE` 与 `IPC_DELETE` **互不蕴含**——
    /// - `IPC_CLOSE`：关闭队列、唤醒全部等待者，句柄仍然有效（可继续查状态）；
    /// - `IPC_DELETE`：回收对象与资源，句柄随之失效（后续调用返回 `InvalidHandle`）。
    ///
    /// 若有任务正在等待本队列，删除前必须先关闭（或由实现就地唤醒）让等待者得到
    /// `Closed`，不得让等待者悬空。
    fn queue_delete(&self, queue: QueueHandle) -> Result<(), OsalError>;

    /// 阻塞发送：`msg.len() <= slot_bytes` 时必须整条写入；满了最多等 `timeout`。
    ///
    /// 任务上下文（`Timeout::NoWait` 时若能力声明 `IPC_FROM_ISR` 则可在 ISR 调用）。
    ///
    /// 失败语义：`Timeout`/`WouldBlock` ⇒ 消息**未**入队；`Closed` ⇒ 队列已关闭；
    /// `InvalidParameter` ⇒ `msg.len() > slot_bytes`。
    fn queue_send(
        &self,
        queue: QueueHandle,
        msg: &[u8],
        timeout: Timeout,
    ) -> Result<(), OsalError>;

    /// 非阻塞发送：等价于 `queue_send(queue, msg, Timeout::NoWait)`。
    fn queue_try_send(&self, queue: QueueHandle, msg: &[u8]) -> Result<(), OsalError>;

    /// 阻塞接收：把一条消息拷进 `out`，返回**实际字节数**。
    ///
    /// `out.len() < slot_bytes` 时返回 `InvalidParameter`（不能悄悄截断消息）；
    /// 调用方应准备至少 `slot_bytes` 字节的缓冲区。
    ///
    /// 任务上下文。失败语义：`Timeout`/`WouldBlock` ⇒ 没有取到消息，`out` 内容未定义
    /// 但不应被依赖；`Closed` ⇒ 队列已关闭。
    fn queue_receive(
        &self,
        queue: QueueHandle,
        out: &mut [u8],
        timeout: Timeout,
    ) -> Result<usize, OsalError>;

    /// 非阻塞接收：等价于 `queue_receive(queue, out, Timeout::NoWait)`。
    fn queue_try_receive(&self, queue: QueueHandle, out: &mut [u8]) -> Result<usize, OsalError>;

    /// 关闭队列：唤醒全部等待者为 `Closed`，此后收/发都返回 `Closed`。
    ///
    /// 需要能力 [`crate::Capabilities::IPC_CLOSE`]。关闭不等于删除：
    /// 句柄仍然有效（可查 `queue_stats`），只是不再传递消息。
    fn queue_close(&self, queue: QueueHandle) -> Result<(), OsalError>;

    /// 当前条数（近似值）。
    fn queue_len(&self, queue: QueueHandle) -> Result<usize, OsalError>;

    /// 设计容量（条数）。
    fn queue_capacity(&self, queue: QueueHandle) -> Result<usize, OsalError>;

    /// 单条消息的载荷上限（字节）——即创建时 `slot_bytes` 取整后的实际值。
    fn queue_slot_bytes(&self, queue: QueueHandle) -> Result<usize, OsalError>;

    /// 队列诊断快照。
    fn queue_stats(&self, queue: QueueHandle) -> Result<QueueStats, OsalError>;
}
