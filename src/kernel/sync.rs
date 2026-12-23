//! 同步原语：计数信号量 + **带优先级继承**的互斥锁。
//!
//! # 为什么这两个原语必须一起设计
//!
//! 交接文档 §13.4 明确要求："优先级反转处理（例如优先级继承）需在互斥锁引入后
//! 单独设计和测试。" 所以本模块不是"顺手加两个工具"，而是把**锁协议**与**优先级
//! 语义**一起实现、一起验证**：
//!
//! - [`Semaphore`]：计数式通知。`take` 阻塞/超时，`give` 唤醒有效优先级最高的等待者。
//!   没有所有权概念，也没有优先级继承（它不保护共享数据，不产生反转路径）。
//! - [`Mutex`]：**非递归**所有权锁。等待期间，调度器把持有者的有效优先级提升到
//!   等待者的水平（[`crate::kernel::sched::recompute_effective_priorities`]），解锁时
//!   把锁**定向移交**给有效优先级最高的等待者。这正是"缩短优先级反转"的最小实现。
//!
//! # 实现无丢失唤醒的统一模式
//!
//! 三个原语（队列、信号量、互斥锁）都遵循同一条纪律：**"检查条件 + 登记等待者 +
//! 进入阻塞"必须发生在同一个临界区内**。本模块把这三步整体放进一次
//! [`port::critical`]，因而：
//!
//! - 在条件检查与登记之间不会插入任何中断/切换，不存在"刚检查完就被唤醒、但还没
//!   登记"的丢唤醒窗口；
//! - 阻塞后请求切换由 `port::critical` 在最外层恢复中断之后统一提交给端口钩子，
//!   不会在屏蔽中断的状态下切换；
//! - 任务被重新调度回来后，从"清自己等待位 → 重试"继续执行，超时按绝对截止 tick
//!   计算剩余时间，不累积漂移。
//!
//! # 为什么互斥锁没有超时参数
//!
//! 带超时的锁等待会让"超时返回失败但锁可能刚好被移交"这类边界难以同时保证正确与
//! 可测。第一版把锁等待定义为**永久等待**（协议错误应当暴露为设计问题，而不是靠超时
//! 掩盖）；需要超时的场景请用信号量/队列。等测试矩阵扩展后再评审是否加入超时。
//!
//! # 已知边界
//!
//! - `Mutex` 非递归：同一任务重复 `lock` 会 `fail_fast`（要递归请用 `RecursiveMutex`，K8）；
//! - 没有优先级天花板、没有死锁检测、没有多锁原子获取；
//! - 优先级继承是"等待者 → 持有者"的直接传播，链式（A 等 B 的锁、B 等 C 的锁）由
//!   重算的不动点迭代覆盖，但没有传递到"持有者又在等队列"的情形（那不是锁依赖）。

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering};

use crate::kernel::ipc::{Timeout, WaitError};
use crate::kernel::port;
use crate::kernel::sched;
use crate::kernel::task::WaitKind;
use crate::kernel::time;

/// 表示"没有持有者/没有等待者"的哨兵下标。
const NO_TASK: usize = usize::MAX;

// ---------------------------------------------------------------------------
// 计数信号量
// ---------------------------------------------------------------------------

/// 固定上限的计数信号量。
///
/// # 语义
///
/// - `new(n)`：初始计数 `n`；
/// - `try_take()`：计数 > 0 则减一并返回 `true`，否则 `false`（不阻塞）；
/// - `take(timeout)`：计数 > 0 立即成功；否则阻塞直到被 `give` 唤醒、超时或对象关闭
///   （本类型当前不提供关闭语义，返回 `Err(WaitError::Timeout)` 表示超时）；
/// - `give()`：计数加一（饱和到 `u32::MAX` 以下），并唤醒有效优先级最高的等待者；
///   返回被唤醒的任务下标（诊断用）；
/// - 计数是单调记账，不做溢出回绕：`u32::MAX` 之后 `give` 直接忽略（避免伪装成"凭空多一条"）。
///
/// # 为什么需要它（与队列的区别）
///
/// 队列传数据，信号量传"事情发生了"这一事实。用容量 1 的队列也能表达，但会多一次
/// 拷贝与一条消息缓冲；信号量只有两个原子计数，适合高频事件（例如 DMA 完成计数）。
pub struct Semaphore {
    count: AtomicU32,
    waiters: AtomicU32,
}

// SAFETY: 见模块文档"统一模式"：字段只在临界区内读写；对象以 `static` 共享。
unsafe impl Sync for Semaphore {}

impl Semaphore {
    /// KI-032：把任务 `index` 从本信号量的等待位图里摘掉（`sched::terminate` 经 `waitreg` 调用）。
    fn clear_waiter_bit(obj: usize, index: usize) {
        // SAFETY: `obj` 是已在 `waitreg` 登记的 `Semaphore` 地址（都是 `static` 信号量）。
        let sem = unsafe { &*(obj as *const Semaphore) };
        sem.waiters.fetch_and(!(1u32 << index), Ordering::AcqRel);
    }
    /// 创建初始计数为 `initial` 的信号量（`const fn`，可直接写进 `static`）。
    pub const fn new(initial: u32) -> Self {
        Self {
            count: AtomicU32::new(initial),
            waiters: AtomicU32::new(0),
        }
    }

    /// 当前计数（近似值，无临界区读；诊断用）。
    #[inline]
    pub fn count(&self) -> u32 {
        self.count.load(Ordering::Acquire)
    }

    /// 非阻塞取用。成功返回 `true`。
    pub fn try_take(&self) -> bool {
        port::critical(|| {
            let c = self.count.load(Ordering::Relaxed);
            if c == 0 {
                return false;
            }
            self.count.store(c - 1, Ordering::Release);
            true
        })
    }

    /// 阻塞取用，最多等待 `timeout`。
    ///
    /// 返回 `Ok(())` 表示**已经拿到一个计数**；`Err(WaitError::Timeout)` 表示没拿到。
    pub fn take(&self, timeout: Timeout) -> Result<(), WaitError> {
        let deadline = match timeout {
            Timeout::Immediate => Some(time::ticks()),
            Timeout::Ticks(n) => Some(time::ticks().wrapping_add(n).max(1)),
            Timeout::Forever => None,
        };
        loop {
            let mut blocked = false;
            let fast = port::critical(|| {
                // 1. 先试一次（在同一个临界区内，保证"检查"与"登记"不可分割）。
                let c = self.count.load(Ordering::Relaxed);
                if c > 0 {
                    self.count.store(c - 1, Ordering::Release);
                    return Some(Ok(()));
                }
                // 2. 立即失败模式。
                if matches!(timeout, Timeout::Immediate) {
                    return Some(Err(WaitError::Timeout));
                }
                // 3. 超时判断（绝对截止 tick）。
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
                // 4. 登记 + 阻塞（同临界区）。
                let me = sched::current_index();
                self.waiters.fetch_or(1u32 << me, Ordering::AcqRel);
                crate::kernel::waitreg::register(
                    self as *const Self as usize,
                    Semaphore::clear_waiter_bit,
                );
                sched::block_current(
                    WaitKind::Notification,
                    remaining,
                    self as *const Self as usize,
                );
                blocked = true;
                None
            });
            if let Some(result) = fast {
                return result;
            }
            debug_assert!(blocked);
            // 被唤醒/超时后回到这里：清掉自己的等待位再重试。
            let me = sched::current_index();
            port::critical(|| {
                self.waiters.fetch_and(!(1u32 << me), Ordering::AcqRel);
            });
        }
    }

    /// 供**系统调用门**使用的非阻塞式一步取用：在同一个临界区里"有计数就减一"，
    /// 否则登记等待位并阻塞当前任务**一次**。返回 `true` 表示已进入阻塞（调用者必须立刻
    /// 返回，让异常返回时的尾链切换完成挂起）；返回 `false` 表示已成功取到一个计数。
    ///
    /// # 为什么系统调用路径不能直接用 [`Semaphore::take`]
    ///
    /// 与 `Mutex::lock` 同理（KI-028）：`take()` 在阻塞返回后循环重试，依赖"调用者马上被
    /// 切走"。系统调用处理器在 Handler 模式里，挂起的重调度不能抢占它 → 会无限循环。
    /// 另外信号量被唤醒后计数可能已被更高优先级任务抢先取走，因此本方法**不承诺**
    /// 唤醒即成功：调用者（用户态包装）在系统调用返回"重试"码时重新发起 `SYS_SEM_TAKE`。
    pub fn take_once_or_block(&self) -> bool {
        let mut blocked = false;
        port::critical(|| {
            let c = self.count.load(Ordering::Relaxed);
            if c > 0 {
                self.count.store(c - 1, Ordering::Release);
                return;
            }
            let me = sched::current_index();
            self.waiters.fetch_or(1u32 << me, Ordering::AcqRel);
            crate::kernel::waitreg::register(self as *const Self as usize, Semaphore::clear_waiter_bit);
            sched::block_current(
                WaitKind::Notification,
                0,
                self as *const Self as usize,
            );
            blocked = true;
        });
        blocked
    }

    /// 释放一个计数：计数加一（饱和），并唤醒有效优先级最高的等待者。
    ///
    /// 返回被唤醒的等待者下标（`None` 表示没有等待者，或计数已饱和）。
    pub fn give(&self) -> Option<usize> {
        let mut woke = None;
        port::critical(|| {
            let c = self.count.load(Ordering::Relaxed);
            if c < u32::MAX {
                self.count.store(c + 1, Ordering::Release);
            }
            let mask = self.waiters.load(Ordering::Relaxed);
            if mask != 0
                && let Some(index) = sched::wake_highest_waiter(mask)
            {
                self.waiters.fetch_and(!(1u32 << index), Ordering::AcqRel);
                woke = Some(index);
            }
        });
        woke
    }
}

impl Default for Semaphore {
    fn default() -> Self {
        Self::new(0)
    }
}

// ---------------------------------------------------------------------------
// 带优先级继承的互斥锁
// ---------------------------------------------------------------------------

/// 递归互斥锁的嵌套层数上限（K8）。超过时 `fail_fast`，而不是静默截断。
///
/// 8 层足够表达"外层 API 持锁 → 内层回调再取同一把锁"这类真实用法；每个 TCB 只多一个
/// `[AtomicUsize; 8]` 的所有者栈。
pub const MAX_MUTEX_NESTING: usize = 8;

/// 互斥锁的共享内核（`Mutex` 与 [`RecursiveMutex`] 都是它的**唯一字段**）。
///
/// # 为什么两种锁共用同一个内核
///
/// 锁协议、定向移交、优先级继承与"任务被删除时代释放"都只应有一份实现。两种类型只在
/// **递归策略**上不同：`Mutex` 规定重复加锁是调用方违约（`fail_fast`），`RecursiveMutex`
/// 允许同一任务按嵌套层数重复加锁、按层数解锁。内核里用一个 `recursive` 标志 + 一个
/// 所有者栈表达差异，避免两份几乎相同的协议代码各自演化。
///
/// # 所有者栈（K8）
///
/// `levels[0..depth]` 依次记录每一层的持有者。典型情形所有层都是同一任务（递归加锁）；
/// 但**被删除的持有者**可以把尚未解锁的层次整体转交给等待者（见 [`MutexCore::handoff`]），
/// 所以这里的"层"不等于"任务"，必须逐层记录——只记一个"当前持有者 + 计数"在移交时会把
/// 移交前的深度错误地绑到新持有者身上。
///
/// # 原子性
///
/// 所有字段只在临界区内读写；对外只暴露原子读（诊断）。多字段一致更新（owner / levels /
/// depth / 等待位图 / 就绪位图）由**一次** `port::critical` 保证。
#[repr(C)]
struct MutexCore {
    /// 当前（最外层）持有者；`NO_TASK` 表示未持有。与 `levels[0]` 保持一致。
    owner: AtomicUsize,
    /// 等待者位图（bit i = 任务 i 正在等这把锁）。
    waiters: AtomicU32,
    /// 所有者栈：`levels[i]` 是第 i 层的持有者。
    levels: [AtomicUsize; MAX_MUTEX_NESTING],
    /// 当前嵌套层数（0 = 未持有）。
    depth: AtomicU8,
    /// 这把锁历史上达到过的最大层数（诊断用：证明递归真的发生过）。
    depth_seen: AtomicU8,
    /// 是否允许递归加锁（`Mutex` = false，[`RecursiveMutex`] = true）。
    recursive: AtomicBool,
}

// SAFETY: 同 `Semaphore`：字段只在临界区内访问。
unsafe impl Sync for MutexCore {}

impl MutexCore {
    /// 构造一个未持有的锁内核（`const fn`）。
    const fn new(recursive: bool) -> Self {
        Self {
            owner: AtomicUsize::new(NO_TASK),
            waiters: AtomicU32::new(0),
            levels: [const { AtomicUsize::new(NO_TASK) }; MAX_MUTEX_NESTING],
            depth: AtomicU8::new(0),
            depth_seen: AtomicU8::new(0),
            recursive: AtomicBool::new(recursive),
        }
    }

    /// 当前最外层持有者下标（无临界区读；仅诊断/自测断言用）。
    #[inline]
    fn owner(&self) -> Option<usize> {
        let o = self.owner.load(Ordering::Acquire);
        if o == NO_TASK { None } else { Some(o) }
    }

    /// 当前嵌套层数（诊断用）。
    #[inline]
    fn depth(&self) -> u32 {
        self.depth.load(Ordering::Acquire) as u32
    }

    /// 历史最大嵌套层数（诊断用）。
    #[inline]
    fn depth_seen(&self) -> u32 {
        self.depth_seen.load(Ordering::Acquire) as u32
    }

    /// 是否有等待者（近似值；诊断用）。
    #[inline]
    fn has_waiters(&self) -> bool {
        self.waiters.load(Ordering::Acquire) != 0
    }

    /// 记录"曾经达到的深度"（只在获取路径上调用）。
    #[inline]
    fn note_depth(&self, d: u32) {
        let d = d as u8;
        if self.depth_seen.load(Ordering::Relaxed) < d {
            self.depth_seen.store(d, Ordering::Relaxed);
        }
    }

    /// 尝试在临界区内获取一层（不阻塞）。返回 `true` = 已获取。
    ///
    /// 三种情况：
    ///
    /// | 现场 | 动作 |
    /// | --- | --- |
    /// | 未被持有 | 置 `owner`/`levels[0]`/`depth = 1`，登记进全局锁表 |
    /// | 已被**自己**持有 | 递归锁 → 压一层（`depth+1`）；非递归锁 → `fail_fast` |
    /// | 被他人持有 | 返回 `false`（调用者决定阻塞或失败） |
    fn try_acquire_layer(&self, me: usize) -> bool {
        let depth = self.depth.load(Ordering::Relaxed);
        if depth == 0 {
            self.owner.store(me, Ordering::Release);
            self.levels[0].store(me, Ordering::Release);
            self.depth.store(1, Ordering::Release);
            self.note_depth(1);
            self.register_self();
            return true;
        }
        if self.owner.load(Ordering::Relaxed) == me {
            // 递归加锁是调用方违约（非递归锁）→ 快速失败，绝不"静默成功"（KI-003 / 负向 `recursive`）。
            if !self.recursive.load(Ordering::Relaxed) {
                crate::fail_fast(crate::text::ASSERT_MUTEX_NOT_RECURSIVE);
            }
            let d = depth as usize;
            if d >= MAX_MUTEX_NESTING {
                crate::fail_fast(crate::text::ASSERT_MUTEX_NESTING_DEPTH);
            }
            self.levels[d].store(me, Ordering::Release);
            self.depth.store((d + 1) as u8, Ordering::Release);
            self.note_depth((d + 1) as u32);
            return true;
        }
        false
    }

    /// 登记为等待者并阻塞**一次**（调用者必须已在临界区内，且确认锁被他人持有）。
    ///
    /// `remaining == 0` 表示无限等待。登记等待位、记 `wait_owner`、进入阻塞三件事在同一个
    /// 临界区内完成，因此不存在"刚检查完就被唤醒、却还没登记"的丢唤醒窗口。
    fn register_waiter_and_block(&self, me: usize, owner: usize, remaining: u32) {
        self.waiters.fetch_or(1u32 << me, Ordering::AcqRel);
        crate::kernel::waitreg::register(self as *const Self as usize, MutexCore::clear_waiter_bit);
        if let Some(t) = sched::current_task() {
            t.set_wait_owner(owner);
        }
        sched::block_current(WaitKind::Mutex, remaining, self as *const Self as usize);
    }

    /// 清掉自己的等待位（幂等；移交路径可能已经清过）。
    fn clear_own_waiter(&self, me: usize) {
        port::critical(|| {
            self.waiters.fetch_and(!(1u32 << me), Ordering::AcqRel);
        });
    }

    /// 阻塞获取一层；`timeout` 决定是否限时（K8）。
    ///
    /// 返回 `Ok(())` = 已持有（可能是被**定向移交**的，因此不能再走"owner == 自己算递归"
    /// 的检查）；`Err(WaitError::Timeout)` = 限时等待到期且未拿到。
    fn acquire(&self, timeout: Timeout) -> Result<(), WaitError> {
        let deadline = match timeout {
            Timeout::Immediate => Some(time::ticks()),
            Timeout::Ticks(n) => Some(time::ticks().wrapping_add(n).max(1)),
            Timeout::Forever => None,
        };
        loop {
            let mut blocked = false;
            let fast = port::critical(|| {
                let me = sched::current_index();
                if self.try_acquire_layer(me) {
                    return Some(Ok(()));
                }
                if matches!(timeout, Timeout::Immediate) {
                    return Some(Err(WaitError::Timeout));
                }
                let owner = self.owner.load(Ordering::Relaxed);
                let remaining = match deadline {
                    None => 0,
                    Some(d) => {
                        let now = time::ticks();
                        let rem = d.wrapping_sub(now);
                        if rem == 0 || rem > 0x8000_0000 {
                            return Some(Err(WaitError::Timeout));
                        }
                        rem.max(1)
                    }
                };
                self.register_waiter_and_block(me, owner, remaining);
                blocked = true;
                None
            });
            if let Some(result) = fast {
                return result;
            }
            debug_assert!(blocked);
            // 被唤醒（或被超时唤醒）：清自己的等待位，再看是否已成为持有者。
            self.clear_own_waiter(sched::current_index());
            let me = sched::current_index();
            if self.owner.load(Ordering::Acquire) == me {
                return Ok(());
            }
            // 定向移交把剩余层数整体给了自己时，owner 已经是自己，上面已返回；
            // 走到这里说明只是超时/伪唤醒，继续循环（下一轮会重新判断是否到期）。
            // 超时/伪唤醒且未拿到锁：撤回自己作为等待者曾给持有者带来的优先级提升
            // （否则低优先级的持有者会一直背着"已经离开的等待者"留下的提升）。
            sched::recompute_effective_priorities();
            // 限时等待则回到循环顶部判断是否到期；永久等待则继续等。
        }
    }

    /// 供**系统调用门**使用的阻塞入口：尝试取得一层；若被占用则登记为等待者并阻塞当前
    /// 任务**一次**，随即返回 `true` 表示"本次调用已经登记并阻塞"。
    ///
    /// # 为什么不能直接用 [`MutexCore::acquire`]
    ///
    /// `acquire` 在 `port::critical` 返回后会循环重试：它依赖"阻塞后调用者马上被切走"。
    /// 在**任务（线程模式）**里这成立（挂起的重调度会立刻抢占线程）；但系统调用处理器运行在
    /// **Handler 模式**，挂起的重调度不能抢占该处理器 —— 循环重试会让处理器永远不返回、
    /// 重调度永远等不到 → 实测整机挂死。因此系统调用路径只做"登记+阻塞一次"就返回。
    fn acquire_once_or_block(&self) -> bool {
        let me = sched::current_index();
        let mut blocked = false;
        port::critical(|| {
            if self.try_acquire_layer(me) {
                return;
            }
            let owner = self.owner.load(Ordering::Relaxed);
            self.register_waiter_and_block(me, owner, 0);
            blocked = true;
        });
        blocked
    }

    /// 解锁最外层一层（仅持有者可调用）。
    ///
    /// `depth` 减一；减到 0 时把锁交出去（[`MutexCore::handoff`]），否则什么都不做
    /// （递归锁：还有更深的层次由持有者继续持有）。
    fn release(&self) {
        let me = sched::current_index();
        port::critical(|| {
            if self.owner.load(Ordering::Relaxed) != me {
                // 非持有者解锁若被忽略，锁会永远保持被占用（静默死锁）。快速失败。
                crate::fail_fast(crate::text::ASSERT_MUTEX_UNLOCK_NOT_OWNER);
            }
            let depth = self.depth.load(Ordering::Relaxed);
            debug_assert!(depth > 0);
            if depth > 1 {
                let d = depth as usize - 1;
                self.levels[d].store(NO_TASK, Ordering::Release);
                self.depth.store(d as u8, Ordering::Release);
                return;
            }
            self.handoff();
        });
    }

    /// 把锁从当前记录的所有者手里交出去（调用者必须在临界区内）。
    ///
    /// - 有等待者 → **定向移交**：先写 `owner` 与 `levels[0..depth]`，再清等待位，再唤醒。
    ///   顺序保证被唤醒者一定看到"自己已经是 owner"，不会重新阻塞。移交的是**剩余的整个
    ///   层次栈**（典型 1 层；被删除的持有者可能留下 2 层以上，整体转交 —— 接手者要按同样的
    ///   层数解锁）。
    /// - 无等待者 → 清空层次栈与 `owner`。
    ///
    /// 最后重算继承优先级：撤回原持有者因等待者获得的提升（链式等待靠不动点迭代）。
    fn handoff(&self) {
        let depth = self.depth.load(Ordering::Relaxed);
        let mask = self.waiters.load(Ordering::Relaxed);
        if depth > 0
            && mask != 0
            && let Some(index) = sched::select_highest_waiter(mask)
        {
            self.owner.store(index, Ordering::Release);
            let mut i = 0;
            while i < depth as usize {
                self.levels[i].store(index, Ordering::Release);
                i += 1;
            }
            self.depth.store(depth, Ordering::Release);
            self.note_depth(depth as u32);
            self.waiters.fetch_and(!(1u32 << index), Ordering::AcqRel);
            let _ = sched::wake(index);
        } else {
            let mut i = 0;
            while i < MAX_MUTEX_NESTING {
                self.levels[i].store(NO_TASK, Ordering::Release);
                i += 1;
            }
            self.owner.store(NO_TASK, Ordering::Release);
            self.depth.store(0, Ordering::Release);
        }
        sched::recompute_effective_priorities();
    }

    /// 把本锁登记进全局表（K5：任务被删除时内核据此代释放它持有的锁）。
    ///
    /// 只在锁**成功获取**的那条路径上调用；幂等（表中已有本地址则直接返回）。表满时不登记；
    /// 是否登记的可观测性见 [`tracked_mutex_count`]。
    /// KI-032：把任务 `index` 从本锁的等待位图里摘掉（`sched::terminate` 经 `waitreg` 调用）。
    fn clear_waiter_bit(obj: usize, index: usize) {
        // SAFETY: `obj` 是已在 `waitreg` 登记的 `MutexCore` 地址（都是 `static` 锁）。
        let m = unsafe { &*(obj as *const MutexCore) };
        m.waiters.fetch_and(!(1u32 << index), Ordering::AcqRel);
    }

    fn register_self(&self) {
        let me = self as *const Self as usize;
        let mut i = 0;
        while i < TRACKED_MUTEXES {
            let cur = TRACKED[i].load(Ordering::Acquire);
            if cur == me {
                return;
            }
            if cur == 0 {
                let _ = TRACKED[i].compare_exchange(0, me, Ordering::AcqRel, Ordering::Acquire);
                return;
            }
            i += 1;
        }
    }

    /// 内核代任务 `owner` 释放本锁（K5）：仅当 `owner` 确实持有最外层时移交/置空并返回 `true`。
    fn release_owned_by(&self, owner: usize) -> bool {
        port::critical(|| {
            if self.owner.load(Ordering::Relaxed) != owner {
                return false;
            }
            self.handoff();
            true
        })
    }
}

/// **非递归**互斥锁，等待期间对持有者做**优先级继承**。
///
/// # 协议（全部在一个临界区内完成）
///
/// `lock` / `lock_timeout` / `try_lock`：
///
/// ```text
/// 未被持有             → owner = 当前任务；depth = 1；成功
/// 被自己持有           → 非递归锁：调用方违约 → fail_fast（KI-003 / 负向 `recursive`）
/// 被他人持有           → 登记等待位图；set_wait_owner(owner)；
///                        block(Mutex, 剩余 tick)   ← 调度器把 owner 的有效优先级提升到 ≥ 本任务
/// 限时等待到期         → 返回 Err(Timeout)，并清掉自己的等待位
/// ```
///
/// `unlock`（仅持有者可以调用；非持有者调用是协议错误 → `fail_fast`）：
///
/// ```text
/// 有等待者 → 选出有效优先级最高者 w；owner = w；清 w 的等待位；
///            唤醒 w（定向移交），并重算继承优先级（撤回自己的提升）
/// 无等待者 → owner = NONE；重算继承优先级
/// ```
///
/// # 为什么用"定向移交"而不是"解锁后让等待者抢"
///
/// 若解锁只是置空 owner 再唤醒，可能在"置空"与"等待者真正重新检查"之间被第三个
/// 任务抢先 `try_lock`，导致本应拿到锁的高优先级任务再次阻塞 —— 这是优先级反转的
/// 另一种表现，而且会随调度抖动随机发生。把 owner 直接写成选中者，配合"被唤醒者
/// 发现自己已是 owner 就直接返回"，就消除了这个窗口。
///
/// # 超时（K8）
///
/// [`Mutex::lock_timeout`] 给等待加上限。**仲裁规则**：被唤醒时先看
/// "owner 是否已经是我"——是则**成功返回**（移交可能恰好与超时同时发生），否则再判断是否
/// 到期；到期返回 `Err(Timeout)` 且不持有锁、不残留等待位。因此"超时返回 Err"永远是
/// 真话：返回时这把锁不在我手里。
///
/// # 已知限制
///
/// 无优先级天花板、无死锁检测；非递归锁重复加锁是违约（要用递归请用 [`RecursiveMutex`]）；
/// 等待者只按有效优先级排序（同优先级取槽位下标小者），不是 FIFO。
pub struct Mutex {
    core: MutexCore,
}

// SAFETY: 见 `MutexCore`：字段只在临界区内访问。
unsafe impl Sync for Mutex {}

impl Mutex {
    /// 创建未持有的互斥锁（`const fn`）。
    pub const fn new() -> Self {
        Self { core: MutexCore::new(false) }
    }

    /// 当前持有者下标（无临界区读；仅诊断/自测断言用）。
    #[inline]
    pub fn owner(&self) -> Option<usize> {
        self.core.owner()
    }

    /// 当前嵌套层数（非递归锁恒为 0 或 1）。
    #[inline]
    pub fn depth(&self) -> u32 {
        self.core.depth()
    }

    /// 是否有等待者（近似值；诊断用）。
    #[inline]
    pub fn has_waiters(&self) -> bool {
        self.core.has_waiters()
    }

    /// 非阻塞获取。成功返回 `true`；已被他人持有返回 `false`。
    pub fn try_lock(&self) -> bool {
        port::critical(|| self.core.try_acquire_layer(sched::current_index()))
    }

    /// 阻塞获取锁，直到成功（永久等待）。
    pub fn lock(&self) {
        loop {
            if self.core.acquire(Timeout::Forever).is_ok() {
                return;
            }
        }
    }

    /// 限时阻塞获取锁（K8）。到期返回 `Err(WaitError::Timeout)`，返回时**不**持有锁。
    ///
    /// `Timeout::Immediate` 等价于 [`Mutex::try_lock`]，失败返回 `Err(Timeout)`。
    pub fn lock_timeout(&self, timeout: Timeout) -> Result<(), WaitError> {
        self.core.acquire(timeout)
    }

    /// 供**系统调用门**使用的阻塞入口（语义见 `MutexCore::acquire_once_or_block`）。
    pub fn lock_once_or_block(&self) -> bool {
        self.core.acquire_once_or_block()
    }

    /// 释放锁。只有持有者应当调用；非持有者调用会 `fail_fast`。
    pub fn unlock(&self) {
        self.core.release();
    }
}

impl Default for Mutex {
    fn default() -> Self {
        Self::new()
    }
}

/// **递归**互斥锁（K8，`xSemaphoreCreateRecursiveMutex` 的对应物）：同一任务可以多次加锁，
/// 必须按同样的层数解锁；最后一次解锁才把锁移交/释放。
///
/// 除递归策略外与 [`Mutex`] 完全同构：同样的优先级继承、定向移交、超时语义，以及
/// "任务被删除时由内核代释放"（剩余层次整体转交给等待者）。
///
/// 嵌套上限 [`MAX_MUTEX_NESTING`]（8 层），超过即 `fail_fast`（而不是静默丢弃加锁）。
///
/// ```ignore
/// static REC: RecursiveMutex = RecursiveMutex::new();
///
/// REC.lock();        // 第 1 层
/// REC.lock();        // 第 2 层（同一任务）
/// REC.unlock();      // 还持有 1 层
/// REC.unlock();      // 真正释放（有等待者则定向移交给它）
/// ```
pub struct RecursiveMutex {
    core: MutexCore,
}

// SAFETY: 同 `Mutex`。
unsafe impl Sync for RecursiveMutex {}

impl RecursiveMutex {
    /// 创建未持有的递归互斥锁（`const fn`）。
    pub const fn new() -> Self {
        Self { core: MutexCore::new(true) }
    }

    /// 当前最外层持有者下标（诊断用）。
    #[inline]
    pub fn owner(&self) -> Option<usize> {
        self.core.owner()
    }

    /// 当前嵌套层数（0 = 未持有）。
    #[inline]
    pub fn depth(&self) -> u32 {
        self.core.depth()
    }

    /// 历史最大嵌套层数（诊断用：证明递归真的发生过）。
    #[inline]
    pub fn depth_seen(&self) -> u32 {
        self.core.depth_seen()
    }

    /// 是否有等待者（诊断用）。
    #[inline]
    pub fn has_waiters(&self) -> bool {
        self.core.has_waiters()
    }

    /// 非阻塞获取一层。成功返回 `true`（含"已由自己持有、再压一层"）。
    pub fn try_lock(&self) -> bool {
        port::critical(|| self.core.try_acquire_layer(sched::current_index()))
    }

    /// 阻塞获取一层（永久等待）。
    pub fn lock(&self) {
        loop {
            if self.core.acquire(Timeout::Forever).is_ok() {
                return;
            }
        }
    }

    /// 限时阻塞获取一层（K8）。
    pub fn lock_timeout(&self, timeout: Timeout) -> Result<(), WaitError> {
        self.core.acquire(timeout)
    }

    /// 解锁一层；最后一层真正释放。
    pub fn unlock(&self) {
        self.core.release();
    }
}

impl Default for RecursiveMutex {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// K5：互斥锁登记表 —— 任务被删除时内核代它释放仍持有的锁
// ---------------------------------------------------------------------------

/// 能参与"任务删除时自动释放"的内核互斥锁上限（静态表、无堆）。
///
/// M3-4-C 起 16 → 24：共享总线互斥锁（上层总线锁，每条总线各占一个登记项）在自测里是
/// `static`、永久占用（登记表只能追加、不回收）。16 项时 M3-4-C 新增的两条总线锁把表占满，
/// 导致**后获取**的锁无法登记 → `task_terminate` 不再能代任务释放它
/// （QEMU ARM 首次实测：`api.task_terminate_other` 的 `lock_released=false`）。
/// 表项是 `AtomicUsize`，24 项 = 192 B 静态 RAM（F405 `.bss` 有余量）。
pub const TRACKED_MUTEXES: usize = 24;

/// 已登记锁内核的地址表（0 = 空位）。只有 [`MutexCore::register_self`] 写入。
static TRACKED: [AtomicUsize; TRACKED_MUTEXES] = [const { AtomicUsize::new(0) }; TRACKED_MUTEXES];

/// 已登记进全局表的互斥锁个数（诊断/自测用）。
pub fn tracked_mutex_count() -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < TRACKED_MUTEXES {
        if TRACKED[i].load(Ordering::Acquire) != 0 {
            n += 1;
        }
        i += 1;
    }
    n
}

/// 内核代替任务 `owner` 释放它持有的全部**已登记**内核互斥锁（K5 任务删除/退出路径）。
///
/// 对每把登记过的锁：若其 `owner` 字段等于 `owner`，按与正常解锁相同的协议处理——
/// 有等待者则定向移交给有效优先级最高者并唤醒（等待者不会因为持有者被删除而永久阻塞），
/// 无等待者则置为空闲；随后重算继承优先级，把已死任务曾携带的优先级提升撤回。
///
/// 返回实际释放的锁数。未登记过的锁（[`Mutex::register_self`] 表满或从未被获取过）
/// 不在此列。调用方必须正处于该任务的上下文（或该任务已不会再运行），因为移交唤醒
/// 依赖 `sched` 的当前状态一致。
pub fn release_mutexes_owned_by(owner: usize) -> u32 {
    let mut released = 0u32;
    let mut i = 0;
    while i < TRACKED_MUTEXES {
        let ptr = TRACKED[i].load(Ordering::Acquire);
        if ptr != 0 {
            // SAFETY: 表中地址只由 `MutexCore::register_self` 从 `&self` 取得，而参与登记的
            // 锁都是 `static`（活到程序结束），所以该地址始终指向一个有效的 `MutexCore`。
            let m = unsafe { &*(ptr as *const MutexCore) };
            if m.release_owned_by(owner) {
                released += 1;
            }
        }
        i += 1;
    }
    released
}
