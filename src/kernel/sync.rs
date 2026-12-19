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
//! - 互斥锁非递归：同一任务重复 `lock` 会触发 `debug_assert` 并直接返回（避免自锁死）；
//! - 没有优先级天花板、没有死锁检测、没有多锁原子获取；
//! - 优先级继承是"等待者 → 持有者"的直接传播，链式（A 等 B 的锁、B 等 C 的锁）由
//!   重算的不动点迭代覆盖，但没有传递到"持有者又在等队列"的情形（那不是锁依赖）。

use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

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

/// 非递归互斥锁，等待期间对持有者做**优先级继承**。
///
/// # 协议（全部在一个临界区内完成）
///
/// `lock`：
///
/// ```text
/// owner == NONE        → owner = 当前任务；成功
/// owner == 当前任务    → 非递归：debug_assert 后成功返回（避免自锁死）
/// 其他                 → 登记等待位图；set_wait_owner(owner)；block(Mutex)
///                        （调度器把 owner 的有效优先级提升到 ≥ 本任务）
/// ```
///
/// `unlock`（仅持有者可以调用；非持有者调用是协议错误，被忽略并 debug_assert）：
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
/// # 已知限制
///
/// 非递归；无超时；无优先级天花板；无死锁检测。等待者只按有效优先级排序（同优先级
/// 取槽位下标小者），不是 FIFO。
pub struct Mutex {
    /// 当前持有者任务下标；`NO_TASK` 表示未持有。
    owner: AtomicUsize,
    /// 等待者位图。
    waiters: AtomicU32,
}

// SAFETY: 同 `Semaphore`：字段只在临界区内访问。
unsafe impl Sync for Mutex {}

impl Mutex {
    /// 创建未持有的互斥锁（`const fn`）。
    pub const fn new() -> Self {
        Self {
            owner: AtomicUsize::new(NO_TASK),
            waiters: AtomicU32::new(0),
        }
    }

    /// 当前持有者下标（无临界区读；仅诊断/自测断言用）。
    #[inline]
    pub fn owner(&self) -> Option<usize> {
        let o = self.owner.load(Ordering::Acquire);
        if o == NO_TASK { None } else { Some(o) }
    }

    /// 是否有等待者（近似值；诊断用）。
    #[inline]
    pub fn has_waiters(&self) -> bool {
        self.waiters.load(Ordering::Acquire) != 0
    }

    /// 非阻塞获取。成功返回 `true`；已被他人持有返回 `false`。
    ///
    /// 同一任务重复获取会成功返回（非递归语义，见 [`Mutex`] 文档）。
    pub fn try_lock(&self) -> bool {
        let me = sched::current_index();
        port::critical(|| {
            let owner = self.owner.load(Ordering::Relaxed);
            if owner == NO_TASK {
                self.owner.store(me, Ordering::Release);
                self.register_self();
                return true;
            }
            if owner == me {
                // 递归加锁是调用方违约：release 也快速失败（KI-003），绝不"静默成功"。
                crate::fail_fast(crate::text::ASSERT_MUTEX_NOT_RECURSIVE);
            }
            false
        })
    }

    /// 阻塞获取锁，直到成功（或对象被关闭 —— 当前不提供关闭语义）。
    ///
    /// 返回时一定是持有者。**不会**超时：互斥锁等待定义为永久等待（见模块文档）。
    ///
    /// # 为什么"被唤醒后 owner == 自己"不是递归加锁
    ///
    /// 解锁时做的是**定向移交**：等待者还在阻塞时，`owner` 就已经写成它的下标。
    /// 因此被唤醒的路径上必须**直接认领**（返回），不能再走"看到 owner == 自己就
    /// 当作重复加锁"的检查 —— 那是早期实现的一个真实 bug：高优先级等待者一被唤醒
    /// 就触发 `ASSERT_MUTEX_NOT_RECURSIVE` 停机。只有"未经历阻塞、调用时锁已在自己
    /// 手里"才是真正的递归加锁。
    pub fn lock(&self) {
        loop {
            let mut blocked = false;
            let done = port::critical(|| {
                let me = sched::current_index();
                let owner = self.owner.load(Ordering::Relaxed);
                if owner == NO_TASK {
                    self.owner.store(me, Ordering::Release);
                    self.register_self();
                    return Some(());
                }
                if owner == me {
                    // 同 try_lock：只有"调用时锁已在自己手里"才走到这里（定向移交的
                    // 唤醒路径在下面直接认领）。release 下也必须停机而不是假装成功。
                    crate::fail_fast(crate::text::ASSERT_MUTEX_NOT_RECURSIVE);
                }
                // 登记 + 记录持有者 + 阻塞，全部在同一临界区。
                self.waiters.fetch_or(1u32 << me, Ordering::AcqRel);
                if let Some(t) = sched::current_task() {
                    t.set_wait_owner(owner);
                }
                sched::block_current(WaitKind::Mutex, 0, self as *const Self as usize);
                blocked = true;
                None
            });
            if done.is_some() {
                return;
            }
            debug_assert!(blocked);
            // 被唤醒后：定向移交已把 owner 改成自己。先清自己的等待位（移交路径已清，
            // 幂等），然后直接认领。没有"伪唤醒"路径会走到这里还不拥有锁。
            let me = sched::current_index();
            port::critical(|| {
                self.waiters.fetch_and(!(1u32 << me), Ordering::AcqRel);
            });
            if self.owner.load(Ordering::Acquire) == me {
                return;
            }
        }
    }

    /// 供**系统调用门**使用的阻塞入口：尝试取得锁；若被占用则登记为等待者并阻塞当前
    /// 任务**一次**，随即返回 `true`（调用者必须立刻返回 —— 切换将在异常返回时由挂起
    /// 的重调度完成；被定向移交唤醒后 `owner` 已是当前任务）。
    ///
    /// # 为什么不能直接用 [`Mutex::lock`]
    ///
    /// `lock()` 在 `port::critical` 返回后会循环重试：它依赖"阻塞后调用者马上被切走"。
    /// 在**任务（线程模式）**里这成立（挂起的重调度会立刻抢占线程）；但系统调用处理器运行在
    /// **Handler 模式**，挂起的重调度不能抢占该处理器 —— `lock()` 会再次看到
    /// 锁被占用、再次阻塞、再次循环，处理器永远不返回、重调度永远等不到 → 实测整机挂死。
    /// 因此系统调用路径只做"登记+阻塞一次"就返回，把切换留给异常返回边界。
    pub fn lock_once_or_block(&self) -> bool {
        let me = sched::current_index();
        let mut blocked = false;
        port::critical(|| {
            let owner = self.owner.load(Ordering::Relaxed);
            if owner == NO_TASK {
                self.owner.store(me, Ordering::Release);
                self.register_self();
                return;
            }
            if owner == me {
                crate::fail_fast(crate::text::ASSERT_MUTEX_NOT_RECURSIVE);
            }
            // 与 lock() 相同的原子登记协议：登记等待位 + 记 wait_owner + 阻塞 在同一临界区。
            self.waiters.fetch_or(1u32 << me, Ordering::AcqRel);
            if let Some(t) = sched::current_task() {
                t.set_wait_owner(owner);
            }
            sched::block_current(WaitKind::Mutex, 0, self as *const Self as usize);
            blocked = true;
        });
        blocked
    }

    /// 释放锁。只有持有者应当调用；非持有者调用会被忽略（debug 构建下有断言）。
    pub fn unlock(&self) {
        let me = sched::current_index();
        port::critical(|| {
            let owner = self.owner.load(Ordering::Relaxed);
            if owner != me {
                // 非持有者解锁若被忽略，锁会永远保持被占用（静默死锁）。快速失败。
                crate::fail_fast(crate::text::ASSERT_MUTEX_UNLOCK_NOT_OWNER);
            }
            self.handoff();
        });
    }

    /// 把锁从当前记录的所有者手里交出去：有等待者则**定向移交**给有效优先级最高者
    /// （先写 `owner`、再清等待位、再唤醒，顺序保证被唤醒者一定看到"自己已是 owner"），
    /// 否则置为空闲；最后重算继承优先级（撤回原持有者的提升，链式等待靠不动点迭代）。
    ///
    /// 调用者必须已确认锁确实由某个任务持有，并处于临界区内。
    fn handoff(&self) {
        let mask = self.waiters.load(Ordering::Relaxed);
        if mask != 0
            && let Some(index) = sched::select_highest_waiter(mask)
        {
            self.owner.store(index, Ordering::Release);
            self.waiters.fetch_and(!(1u32 << index), Ordering::AcqRel);
            let _ = sched::wake(index);
        } else {
            self.owner.store(NO_TASK, Ordering::Release);
        }
        sched::recompute_effective_priorities();
    }

    /// 把本锁登记进全局表（K5：任务被删除时内核据此代释放它持有的锁）。
    ///
    /// 只在锁**成功获取**的那条路径上调用；幂等（表中已有本地址则直接返回）。表满时
    /// 不登记 —— 该锁在持有者被删除时不会被代释放（当前内核与自测里的静态互斥锁数量
    /// 远小于 [`TRACKED_MUTEXES`]，并把是否登记的可观测性留给诊断函数
    /// [`tracked_mutex_count`]）。
    fn register_self(&self) {
        let me = self as *const Self as usize;
        let mut i = 0;
        while i < TRACKED_MUTEXES {
            let cur = TRACKED[i].load(Ordering::Acquire);
            if cur == me {
                return;
            }
            if cur == 0 {
                // 获取路径都在临界区内，单核下 CAS 不会失败；仍用 CAS 保持形式上的幂等。
                let _ = TRACKED[i].compare_exchange(0, me, Ordering::AcqRel, Ordering::Acquire);
                return;
            }
            i += 1;
        }
    }

    /// 内核代任务 `owner` 释放本锁（K5）：仅当 `owner` 确实持有本锁时按正常解锁协议
    /// 移交/置空并返回 `true`；否则不动它并返回 `false`。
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

impl Default for Mutex {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// K5：互斥锁登记表 —— 任务被删除时内核代它释放仍持有的锁
// ---------------------------------------------------------------------------

/// 能参与"任务删除时自动释放"的内核互斥锁上限（静态表、无堆）。
pub const TRACKED_MUTEXES: usize = 16;

/// 已登记互斥锁的地址表（0 = 空位）。只有 [`Mutex::register_self`] 写入。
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
            // SAFETY: 表中地址只由 `Mutex::register_self` 从 `&self` 取得，而参与登记的
            // 互斥锁都是 `static`（活到程序结束），所以该地址始终指向一个有效的 `Mutex`。
            let m = unsafe { &*(ptr as *const Mutex) };
            if m.release_owned_by(owner) {
                released += 1;
            }
        }
        i += 1;
    }
    released
}
