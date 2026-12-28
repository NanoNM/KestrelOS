//! 有界异步 IPC：固定容量环形队列 + 阻塞/超时 + ISR 安全。
//!
//! # 语义（第一版）
//!
//! | 能力 | 行为 |
//! | --- | --- |
//! | [`Queue::try_send`] | 队列满立即返回 [`SendError::Full`]；**不覆盖旧消息** |
//! | [`Queue::try_receive`] | 队列空立即返回 [`RecvError::Empty`] |
//! | [`Queue::send`] / [`Queue::receive`] | 阻塞直到成功、超时或队列关闭 |
//! | [`Queue::close`] | 唤醒所有等待者，之后所有操作返回 `Closed` |
//! | ISR 中使用 | **只允许** `try_send` / `try_receive` / `close`：有界、非阻塞 |
//!
//! # 为什么"异步"不等于 `async fn`
//!
//! 这里的异步指**发送者提交后可以继续执行**：消息被复制进固定容量环形缓冲，
//! 接收者稍后取走。不需要 Future/执行器，也不需要堆。Rust 的 `async fn` 若将来
//! 需要，可以在这层之上实现，而不是代替它。
//!
//! # 为什么固定容量、不覆盖
//!
//! - 容量固定 ⇒ 内存上限在链接期确定，最坏执行时间有界（`memcpy` + 几条原子操作）；
//! - 满时返回 `Full` ⇒ 发送者**知道**自己丢了消息；静默覆盖会让"看起来没丢"的
//!   假象渗透进系统，是实时系统里最难查的一类错误；
//! - 丢弃策略若需要（例如节拍事件），必须由调用方显式选择并统计丢弃次数
//!   （见 [`TICK_EVENTS`] 与 [`tick_dropped`]）。
//!
//! # 并发模型
//!
//! - 单核；生产者和消费者可以是任务或 ISR（节拍事件就是 ISR 生产、任务消费）；
//! - 队列元数据（头/尾/计数/等待位图/关闭标志）在**临界区**内更新，队列操作
//!   因此对中断安全；
//! - 消息体保存在 `UnsafeCell` 的定长数组里，访问只发生在上述临界区内。
//!
//! 临界区长度是常数：一次拷贝（`WORDS` 个字）+ 几次原子操作 + 最多一个
//! 等待位图扫描（≤ 8 位）。**不允许**在临界区内调用用户代码或打印。
//!
//! # 优先级唤醒
//!
//! 入队/出队成功后唤醒**等待者里优先级最高的那个**（[`crate::kernel::sched::wake_highest_waiter`]），
//! 而不是"第一个等待者"。若被唤醒者的优先级高于当前任务，调度器会在临界区外
//! 立刻请求抢占 —— 这是"消息到达即唤醒、唤醒即抢占"的落点（交接文档 §13.3）。
//!
//! # 已知边界
//!
//! - 没有权限检查/句柄/对象生命周期（§13.6 明确推迟）；
//! - 没有"通知计数"语义（类似信号量）：用容量 1 的队列表达即可，但会多一次拷贝；
//! - 消息大小以 `u32` 字计；跨 ISA 的字节序/对齐需调用方自己保证（当前两个
//!   目标都是小端、32 位字）。

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::kernel::port;
use crate::kernel::sched;
use crate::kernel::task::WaitKind;
use crate::kernel::time;

/// 最多 32 个任务能被记录在等待位图里（与 `u32` 同宽）；超出的任务无法阻塞等待。
const WAITER_LIMIT: usize = 32;

/// `try_send` 的失败原因。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SendError {
    /// 队列已满。消息**未被写入**，调用方仍持有原值。
    Full,
    /// 队列已关闭。
    Closed,
}

/// `try_receive` 的失败原因。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecvError {
    /// 队列已空。
    Empty,
    /// 队列已关闭。
    Closed,
}

/// 阻塞操作的失败原因。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaitError {
    /// 等待超时（含 `Immediate` 策略下的"立即失败"）。
    Timeout,
    /// 队列已关闭。
    Closed,
}

/// 等待策略。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Timeout {
    /// 不阻塞：等价于 `try_*`，失败立即返回 [`WaitError::Timeout`]。
    Immediate,
    /// 最多等待这么多系统节拍。
    Ticks(u32),
    /// 一直等到事件发生或队列关闭。
    Forever,
}

/// 计算绝对截止 tick；`None` 表示无限等待。
#[inline]
fn deadline_of(timeout: Timeout) -> Option<u32> {
    crate::kernel::wait::deadline_of(timeout)
}

/// 固定容量环形消息队列。
///
/// # 类型参数
///
/// - `CAP`：容量（消息条数），编译期确定；
/// - `WORDS`：每条消息的 `u32` 字数，编译期确定。
///
/// ```text
/// // 4 条消息、每条 2 个字
/// static Q: Queue<4, 2> = Queue::new();
/// ```
///
/// `const fn new()` 让它能直接写成 `static`，无需运行期构造。
pub struct Queue<const CAP: usize, const WORDS: usize> {
    /// 消息区。`head` 是最旧消息的位置，`count` 是当前条数。
    buf: UnsafeCell<[[u32; WORDS]; CAP]>,
    head: AtomicU32,
    count: AtomicU32,
    /// 等待"空位"的任务位图（阻塞发送者）。
    send_waiters: AtomicU32,
    /// 等待"消息"的任务位图（阻塞接收者）。
    recv_waiters: AtomicU32,
    closed: AtomicBool,
    /// 因容量不足被丢弃的尝试次数（仅诊断）。`try_send` 失败也计数，
    /// 因此它度量的是"有人想发但没发出去"，不是"系统丢了数据"。
    full_events: AtomicU32,
    /// 累计入队/出队条数（诊断/自测用，无锁递增，可能被读取者看到滞后值）。
    sent: AtomicU32,
    received: AtomicU32,
    /// 是否**出现过接收方**（`try_receive` 被调用过一次即为 true）。
    ///
    /// RT-02：`publish_tick` 用它在"没有任何消费者"时跳过整个发送路径。以前每拍都把 tick
    /// 塞进 8 条容量的队列、塞满后每拍走一次"满 → 丢弃计数"分支，实测占节拍中断的 ~10.7%
    /// （1034/9692 周期）而**没有**任何任务会读它。语义影响：消费者**从未**碰过这个队列时
    /// 不再积压 8 条陈旧 tick 事件（消费者一碰，`try_receive` 就会把标志置起，从下一拍起恢复
    /// "每拍一条"的既有语义）。测试 `ipc.isr_tick_events` 先 `try_receive` 清空再计数，因此不受影响。
    consumer_seen: AtomicBool,
}

// SAFETY: 见模块文档"并发模型"：所有元数据与消息体访问都在临界区内；`Queue`
// 本身只被 `static` 持有，跨执行流共享。
unsafe impl<const CAP: usize, const WORDS: usize> Sync for Queue<CAP, WORDS> {}

impl<const CAP: usize, const WORDS: usize> Queue<CAP, WORDS> {
    /// 创建一个空队列。`const fn`：可直接写成 `static`。
    pub const fn new() -> Self {
        Self {
            buf: UnsafeCell::new([[0u32; WORDS]; CAP]),
            head: AtomicU32::new(0),
            count: AtomicU32::new(0),
            send_waiters: AtomicU32::new(0),
            recv_waiters: AtomicU32::new(0),
            closed: AtomicBool::new(false),
            full_events: AtomicU32::new(0),
            sent: AtomicU32::new(0),
            received: AtomicU32::new(0),
            consumer_seen: AtomicBool::new(false),
        }
    }

    /// 是否已有接收方使用过本队列（RT-02：节拍事件通道的"有无消费者"判据）。
    #[inline]
    pub fn has_consumer(&self) -> bool {
        self.consumer_seen.load(Ordering::Relaxed)
    }

    /// RT-02 快速判据：现在还有没有**可能**收下一条消息。
    ///
    /// `false` = 队列已满**且**没有任何任务在等接收 —— 这时发送必然失败、也唤不醒任何人，
    /// 中断里不必走完整发送路径（临界区 + 写消息 + 唤醒检查）。
    /// 用 `Relaxed` 读：它只是"值得一试吗"的提示，判定为真时仍会走完整的 `try_send`，
    /// 判定为假时最坏只是把一条本来就发不出去的消息按丢弃处理（与队列满的语义一致）。
    #[inline]
    pub fn can_accept_fast(&self) -> bool {
        self.count.load(Ordering::Relaxed) < CAP as u32
            || self.recv_waiters.load(Ordering::Relaxed) != 0
    }

    /// 容量（条数）。
    #[inline]
    pub const fn capacity(&self) -> usize {
        CAP
    }

    /// 当前条数。读取不在临界区内，因此是一个**近似值**（用于诊断/自测判据时
    /// 应把这一条计入容忍范围，或改用以返回值判断的 API）。
    #[inline]
    pub fn len(&self) -> usize {
        self.count.load(Ordering::Acquire) as usize
    }

    /// 是否为空（近似值，语义同上）。
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 是否已满（近似值）。
    #[inline]
    pub fn is_full(&self) -> bool {
        self.len() >= CAP
    }

    /// 是否已关闭。
    #[inline]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// 累计"想发但队列满"的次数。
    #[inline]
    pub fn full_events(&self) -> u32 {
        self.full_events.load(Ordering::Relaxed)
    }

    /// 累计成功入队条数。
    #[inline]
    pub fn sent_count(&self) -> u32 {
        self.sent.load(Ordering::Relaxed)
    }

    /// 累计成功出队条数。
    #[inline]
    pub fn received_count(&self) -> u32 {
        self.received.load(Ordering::Relaxed)
    }

    /// 非阻塞发送。满时返回 `Full`，**不覆盖**已有消息。
    pub fn try_send(&self, msg: &[u32; WORDS]) -> Result<(), SendError> {
        let mut woke = None;
        let result = port::critical(|| {
            if self.closed.load(Ordering::Relaxed) {
                return Err(SendError::Closed);
            }
            let count = self.count.load(Ordering::Relaxed);
            if count as usize >= CAP {
                self.full_events.fetch_add(1, Ordering::Relaxed);
                return Err(SendError::Full);
            }
            // 写入位置 = (head + count) % CAP。
            let head = self.head.load(Ordering::Relaxed);
            let slot = ((head + count) % CAP as u32) as usize;
            // SAFETY: 位置计算保证 slot < CAP；临界区内无并发写者。
            unsafe { (*self.buf.get())[slot] = *msg };
            self.count.store(count + 1, Ordering::Release);
            self.sent.fetch_add(1, Ordering::Relaxed);
            // 唤醒一个等待接收者（最高优先级者）。
            let mask = self.recv_waiters.load(Ordering::Relaxed);
            if mask != 0
                && let Some(index) = sched::wake_highest_waiter(mask)
            {
                self.recv_waiters.fetch_and(!(1u32 << index), Ordering::AcqRel);
                woke = Some(index);
            }
            Ok(())
        });
        let _ = woke;
        result
    }

    /// 非阻塞接收。空时返回 `Empty`。
    pub fn try_receive(&self, out: &mut [u32; WORDS]) -> Result<(), RecvError> {
        // RT-02：只要有接收方碰过这个队列，就视为"有消费者"（节拍事件发布据此放行）。
        self.consumer_seen.store(true, Ordering::Relaxed);
        let mut woke = None;
        let result = port::critical(|| {
            if self.count.load(Ordering::Relaxed) == 0 {
                if self.closed.load(Ordering::Relaxed) {
                    return Err(RecvError::Closed);
                }
                return Err(RecvError::Empty);
            }
            let head = self.head.load(Ordering::Relaxed) as usize;
            // SAFETY: head < CAP（取模维护），临界区内无并发写者。
            unsafe { *out = (*self.buf.get())[head] };
            self.head
                .store(((head + 1) % CAP) as u32, Ordering::Relaxed);
            let count = self.count.load(Ordering::Relaxed);
            self.count.store(count - 1, Ordering::Release);
            self.received.fetch_add(1, Ordering::Relaxed);
            // 唤醒一个等待发送者（有空位了）。
            let mask = self.send_waiters.load(Ordering::Relaxed);
            if mask != 0
                && let Some(index) = sched::wake_highest_waiter(mask)
            {
                self.send_waiters.fetch_and(!(1u32 << index), Ordering::AcqRel);
                woke = Some(index);
            }
            Ok(())
        });
        let _ = woke;
        result
    }

    /// 阻塞发送，直到成功、超时或队列关闭。
    ///
    /// # 伪唤醒处理
    ///
    /// 返回值语义严格：`Ok(())` 表示**本消息已入队**；`Err(Timeout)` 表示消息
    /// **未被写入**（调用方仍持有原值，可重试或丢弃）；`Err(Closed)` 同理。
    ///
    /// # 为什么整个循环包在**同一个临界区**里
    ///
    /// "检查是否满 → 登记为等待者 → 进入阻塞"三步必须不可分割：若登记与阻塞之间
    /// 有中断窗口，中断里的 `try_receive` 恰好腾出空位并尝试唤醒我们时，我们还没
    /// 进入 Blocked，唤醒会被跳过 —— 若随后才阻塞且超时为 Forever，就会永久丢失
    /// 这次唤醒。把它们放进一次 [`port::critical`] 后这个窗口不存在；请求切换由
    /// 临界区最外层退出时统一提交（见 `kernel::port` 的延迟切换说明）。
    pub fn send(&self, msg: &[u32; WORDS], timeout: Timeout) -> Result<(), WaitError> {
        let deadline = deadline_of(timeout);
        loop {
            let mut blocked = false;
            let fast = port::critical(|| {
                // `try_send` 内部有自己的（嵌套）临界区，外层已屏蔽中断，因此与下面的
                // 登记/阻塞构成同一个原子步骤。
                match self.try_send(msg) {
                    Ok(()) => return Some(Ok(())),
                    Err(SendError::Closed) => return Some(Err(WaitError::Closed)),
                    Err(SendError::Full) => {}
                }
                if matches!(timeout, Timeout::Immediate) {
                    return Some(Err(WaitError::Timeout));
                }
                let remaining = match deadline {
                    Some(d) => {
                        let now = time::ticks();
                        if sched::deadline_reached(now, d) {
                            return Some(Err(WaitError::Timeout));
                        }
                        d.wrapping_sub(now).max(1)
                    }
                    None => 0,
                };
                let me = sched::current_index();
                debug_assert!(me < WAITER_LIMIT, "{}", crate::text::ASSERT_WAITER_INDEX);
                self.send_waiters.fetch_or(1u32 << me, Ordering::AcqRel);
                crate::kernel::waitreg::register(self as *const Self as usize, Queue::<CAP, WORDS>::clear_waiter_bits);
                sched::block_current(WaitKind::Send, remaining, self as *const Self as usize);
                blocked = true;
                None
            });
            if let Some(result) = fast {
                return result;
            }
            debug_assert!(blocked);
            // 被唤醒后（无论事件还是超时）先把自己从等待位图里摘掉，再重试。
            self.unregister_waiter(&self.send_waiters);
        }
    }

    /// 阻塞接收，直到取到消息、超时或队列关闭。
    ///
    /// 成功时 `out` 被写入一条消息；失败时保证 `out` 未被修改。
    /// 与 [`Queue::send`] 对称，"检查 → 登记 → 阻塞"在同一个临界区内完成；任务被
    /// 重新调度回来之后才清自己的等待位并重试。
    pub fn receive(&self, out: &mut [u32; WORDS], timeout: Timeout) -> Result<(), WaitError> {
        let deadline = deadline_of(timeout);
        loop {
            let mut blocked = false;
            let fast = port::critical(|| {
                match self.try_receive(out) {
                    Ok(()) => return Some(Ok(())),
                    Err(RecvError::Closed) => return Some(Err(WaitError::Closed)),
                    Err(RecvError::Empty) => {}
                }
                if matches!(timeout, Timeout::Immediate) {
                    return Some(Err(WaitError::Timeout));
                }
                let remaining = match deadline {
                    Some(d) => {
                        let now = time::ticks();
                        if sched::deadline_reached(now, d) {
                            return Some(Err(WaitError::Timeout));
                        }
                        d.wrapping_sub(now).max(1)
                    }
                    None => 0,
                };
                let me = sched::current_index();
                debug_assert!(me < WAITER_LIMIT, "{}", crate::text::ASSERT_WAITER_INDEX);
                self.recv_waiters.fetch_or(1u32 << me, Ordering::AcqRel);
                crate::kernel::waitreg::register(self as *const Self as usize, Queue::<CAP, WORDS>::clear_waiter_bits);
                sched::block_current(WaitKind::Receive, remaining, self as *const Self as usize);
                blocked = true;
                None
            });
            if let Some(result) = fast {
                return result;
            }
            debug_assert!(blocked);
            self.unregister_waiter(&self.recv_waiters);
            // 事件唤醒时数据已经在队列里；超时唤醒时下一轮 try_receive 返回 Empty
            // 并由上面的 deadline 判断返回 Timeout。
        }
    }

    /// 供**系统调用门**使用的发送：`try_send` 成功返回 `Ok(false)`；队列满则登记为
    /// 发送等待者并阻塞当前任务**一次**后返回 `Ok(true)`。
    ///
    /// 与 `Mutex::lock` / `Semaphore::take` 在系统调用路径上的处理同源（KI-028）：
    /// 阻塞后**不在内核里循环重试**，因为系统调用处理器在 Handler 模式，挂起的重调度
    /// 不能抢占它。唤醒后由用户态包装重新发起 `SYS_Q_SEND`；即使空位被更高优先级
    /// 任务抢走，也只是一次普通的重试。
    pub fn send_once_or_block(&self, msg: &[u32; WORDS]) -> Result<bool, SendError> {
        let mut blocked = false;
        let r = port::critical(|| match self.try_send(msg) {
            Ok(()) => Ok(false),
            Err(SendError::Closed) => Err(SendError::Closed),
            Err(SendError::Full) => {
                let me = sched::current_index();
                self.send_waiters.fetch_or(1u32 << me, Ordering::AcqRel);
                sched::block_current(WaitKind::Send, 0, self as *const Self as usize);
                blocked = true;
                Ok(true)
            }
        });
        debug_assert!(!blocked || matches!(r, Ok(true)));
        r
    }

    /// 供**系统调用门**使用的接收：`try_receive` 成功返回 `Ok(false)` 并写入 `out`；
    /// 队列空则登记为接收等待者并阻塞当前任务**一次**后返回 `Ok(true)`（唤醒者已在
    /// `try_send` 里清除了本任务的等待位）。语义同 [`Queue::send_once_or_block`]。
    pub fn receive_once_or_block(&self, out: &mut [u32; WORDS]) -> Result<bool, RecvError> {
        let mut blocked = false;
        let r = port::critical(|| match self.try_receive(out) {
            Ok(()) => Ok(false),
            Err(RecvError::Closed) => Err(RecvError::Closed),
            Err(RecvError::Empty) => {
                let me = sched::current_index();
                self.recv_waiters.fetch_or(1u32 << me, Ordering::AcqRel);
                sched::block_current(WaitKind::Receive, 0, self as *const Self as usize);
                blocked = true;
                Ok(true)
            }
        });
        debug_assert!(!blocked || matches!(r, Ok(true)));
        r
    }

    /// 关闭队列：唤醒全部等待者（它们会在下一轮看到 `Closed`），之后所有操作失败。
    ///
    /// 幂等。关闭后队列里残留的消息**仍然可以被取走**（`try_receive` 只在为空时
    /// 返回 `Closed`）—— 这是刻意的：关闭不应丢弃已经承诺的数据。
    pub fn close(&self) {
        let (sender_mask, recv_mask) = port::critical(|| {
            self.closed.store(true, Ordering::Release);
            (
                self.send_waiters.load(Ordering::Relaxed),
                self.recv_waiters.load(Ordering::Relaxed),
            )
        });
        // 唤醒在临界区外做：`wake_all` 自己会做临界区与抢占请求。
        sched::wake_all(sender_mask);
        sched::wake_all(recv_mask);
    }

    /// 把当前任务从等待位图里摘掉（幂等）。
    /// KI-032：把任务 `index` 从本队列的发送/接收等待位图里摘掉（`sched::terminate` 经 `waitreg` 调用）。
    fn clear_waiter_bits(obj: usize, index: usize) {
        // SAFETY: `obj` 是已在 `waitreg` 登记的队列地址（都是 `static` 队列）。
        let q = unsafe { &*(obj as *const Self) };
        let bit = !(1u32 << index);
        q.send_waiters.fetch_and(bit, Ordering::AcqRel);
        q.recv_waiters.fetch_and(bit, Ordering::AcqRel);
    }

    fn unregister_waiter(&self, field: &AtomicU32) {
        let index = sched::current_index();
        port::critical(|| {
            field.fetch_and(!(1u32 << index), Ordering::AcqRel);
        });
    }
}

impl<const CAP: usize, const WORDS: usize> Default for Queue<CAP, WORDS> {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// 内核自带的节拍事件通道
// ---------------------------------------------------------------------------

/// 节拍事件队列：**由时钟中断生产，由任务消费**。
///
/// 它是"ISR 里的非阻塞 IPC"的最小真实例子：
///
/// - 生产者是中断上下文，只调用 `try_send`（有界、不阻塞、不分配）；
/// - 队列满时**丢弃并计数**（[`tick_dropped`]），不覆盖、不等待 —— 中断里绝不
///   允许阻塞；
/// - 消费者可用阻塞 `receive`，从而把"等下一个 tick"变成一次 IPC 等待。
///
/// 容量取 8（约 40 ms @200 Hz）足以吸收调度抖动；若消费端长期跟不上，丢弃计数
/// 会持续增长 —— 这是可观测的过载信号，而不是静默丢失。
pub static TICK_EVENTS: Queue<8, 1> = Queue::new();

/// 节拍事件因队列满被丢弃的次数。
///
/// RT-02.4：只有节拍中断写它（`publish_tick` / `publish_skipped` 都在中断里），
/// 所以用普通读-算-写即可（原来是 `fetch_add`，每次一条 `ldrex/strex`）。
static TICK_DROPS: AtomicU32 = AtomicU32::new(0);

/// 读取节拍事件丢弃次数。
#[inline]
pub fn tick_dropped() -> u32 {
    TICK_DROPS.load(Ordering::Relaxed)
}

/// 由时钟中断调用：把当前 tick 值作为一条消息发布。
///
/// 返回是否成功入队。失败只会计入 [`tick_dropped`]，不阻塞、不 panic ——
/// 中断路径不允许有不受控行为。
///
/// **RT-02 快速路径**（两条，都只读标志、不关中断、不写队列）：
///
/// 1. 没有任何接收方用过本通道（[`Queue::has_consumer`] == false）→ 直接返回 `false`，
///    不计丢弃（本来就没有消费者）；
/// 2. 队列已满且没有等待接收的任务（[`Queue::can_accept_fast`] == false）→ 计一次丢弃后返回
///    `false`，不走完整发送路径（也已满，`try_send` 同样只会丢弃）。
///
/// 实测（64 MHz 无 Cache，`rt-profile`）：完整发送 1034 周期/拍 → 快速路径 ~30 周期/拍。
/// 语义不变：队列有空位时照常入队，队列满时照常计入 [`tick_dropped`]。
#[inline]
pub fn publish_tick(tick: u32) -> bool {
    if !TICK_EVENTS.has_consumer() {
        return false;
    }
    if !TICK_EVENTS.can_accept_fast() {
        TICK_DROPS.store(
            TICK_DROPS.load(Ordering::Relaxed).wrapping_add(1),
            Ordering::Relaxed,
        );
        return false;
    }
    match TICK_EVENTS.try_send(&[tick]) {
        Ok(()) => true,
        Err(_) => {
            TICK_DROPS.store(
                TICK_DROPS.load(Ordering::Relaxed).wrapping_add(1),
                Ordering::Relaxed,
            );
            false
        }
    }
}

/// 冻结诊断引用：让"未被使用"的计数器在编译期也保持可达（调试接口）。
#[inline]
pub fn tick_queue_len() -> usize {
    TICK_EVENTS.len()
}

/// 静态度量（供自测断言用）。
#[inline]
pub fn isr_queue_stats() -> (u32, u32, usize) {
    (TICK_EVENTS.sent_count(), tick_dropped(), TICK_EVENTS.len())
}
