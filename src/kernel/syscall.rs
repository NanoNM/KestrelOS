//! 系统调用 ABI：服务号、内核侧实现、以及测试可观察的结果槽。
//!
//! # 为什么 ABI 在内核里、陷入指令在端口里
//!
//! "服务号 0 = 让出、1 = 退出、2 = 上报"是**与 ISA 无关的契约**；而"用哪条指令
//! 陷入（ARM `svc` / RISC-V `ecall`）、参数放哪些寄存器、返回写回异常帧的哪一格"
//! 是端口细节。所以分两层：
//!
//! ```text
//! 用户态任务 → 端口包装（arch/*/syscall.rs：svc/ecall + 寄存器约定）
//!            → 异常处理器（arch/*：读帧 → 调本模块 dispatch）
//!            → kernel::syscall::dispatch（本文件：服务号 → 内核动作）
//! ```
//!
//! 本模块属于内核：不含任何架构字眼（`./run.sh --check` 机械校验）。
//!
//! # 当前的服务集（最小闭环）
//!
//! | 号 | 名称 | 参数 | 返回 | 作用 |
//! | --- | --- | --- | --- | --- |
//! | 0 | `SYS_YIELD` | — | 0 | 当前任务让出 CPU（置 Ready + 请求重调度） |
//! | 1 | `SYS_EXIT` | `code` | 不返回 | 当前任务置 Dormant 并切走；`code` 记入结果槽 |
//! | 2 | `SYS_REPORT` | `value` | 0 | 把一个 32 位值写入内核侧结果槽（测试可观察） |
//! | 其它 | — | — | -1 | 未知服务号：拒绝，任务继续运行 |
//!
//! # 边界（必须如实说明）
//!
//! - **没有指针参数**：当前三个服务都不解引用用户指针，因此不存在"内核替用户
//!   读/写指针"的校验问题；等加入 `SYS_WRITE(buf, len)` 一类服务时必须先检查
//!   `buf..buf+len` 落在调用者自己的栈/数据区域内（用 `Task::stack_contains`）。
//! - 不阻塞、不睡眠、不操作同步对象；`SYS_YIELD` 是唯一引起调度的服务。
//! - 被 `SYS_EXIT` 退出的任务不做锁/信号量清理（KI-024），因此调用者必须在
//!   不持有任何内核对象时退出。
//! - 只有 ARMv7-M 端口接上了系统调用门；RISC-V 端口尚无 U 模式任务，也没有
//!   `ecall` 服务分派（它的 `ecall` 目前只表示"请求切换"）。

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::kernel::sched;
use crate::kernel::ipc::Queue;
use crate::kernel::sync::{Mutex, Semaphore};

/// 让出 CPU。
pub const SYS_YIELD: u32 = 0;
/// 退出当前任务（不返回）；参数 `a0` 为退出码。
pub const SYS_EXIT: u32 = 1;
/// 向内核结果槽上报一个 32 位值。
pub const SYS_REPORT: u32 = 2;
/// 把调用者缓冲区里的字节拷入内核捕获缓冲（带指针/范围校验）。
pub const SYS_WRITE: u32 = 3;
/// 获取内核拥有的用户态互斥锁 `id`（阻塞直到拿到；带优先级继承与定向移交）。
pub const SYS_LOCK: u32 = 4;
/// 释放用户态互斥锁 `id`（只有当前持有者可以释放）。
pub const SYS_UNLOCK: u32 = 5;
/// 取用一个用户态信号量计数：成功 0；若需要阻塞则先阻塞并返回 [`SYS_RETRY`]，用户态重试。
pub const SYS_SEM_TAKE: u32 = 6;
/// 释放一个用户态信号量计数（唤醒最高有效优先级等待者）：成功 0，非法 id 返回 -1。
pub const SYS_SEM_GIVE: u32 = 7;
/// `SYS_SEM_TAKE` 的"已阻塞过，请重新发起调用"返回码。
pub const SYS_RETRY: isize = -2;
/// 向用户态 IPC 队列发送一个 32 位消息（阻塞满时返回 [`SYS_RETRY`]，用户态重试）。
pub const SYS_Q_SEND: u32 = 8;
/// 从用户态 IPC 队列接收一个 32 位消息：>=0 为消息值；[`SYS_RETRY`] 表示已阻塞过、请重试；
/// `-1` 表示非法 id。**消息值限制在 0..=0x7FFF_FFFF**（不得与负返回码混淆）。
pub const SYS_Q_RECV: u32 = 9;

/// 用户态可用的 IPC 队列数量。
pub const USER_QUEUE_COUNT: u32 = 2;

/// 用户态 IPC 队列：内核静态拥有，每个容量 4、每条消息 1 个 u32。
static USER_QUEUES: [Queue<4, 1>; USER_QUEUE_COUNT as usize] =
    [const { Queue::new() }; USER_QUEUE_COUNT as usize];

/// 用户态可用的内核信号量数量。
pub const USER_SEM_COUNT: u32 = 4;

/// 用户态信号量表：内核静态拥有的计数信号量（初值 0）。
static USER_SEMS: [Semaphore; USER_SEM_COUNT as usize] = [const { Semaphore::new(0) }; USER_SEM_COUNT as usize];

/// 用户态可用的内核互斥锁数量。
pub const USER_MUTEX_COUNT: u32 = 8;

/// 用户态互斥锁表：内核静态拥有的 `Mutex`（带优先级继承）。用户只传 `id`，不传地址。
static USER_MUTEXES: [Mutex; USER_MUTEX_COUNT as usize] = [const { Mutex::new() }; USER_MUTEX_COUNT as usize];
/// 未知服务号的返回值（作为 `isize` 写回调用者的返回寄存器）。
pub const SYS_EINVAL: isize = -1;

static REPORT_VALID: AtomicBool = AtomicBool::new(false);
static REPORT_VALUE: AtomicU32 = AtomicU32::new(0);
static EXIT_VALID: AtomicBool = AtomicBool::new(false);
static EXIT_CODE: AtomicU32 = AtomicU32::new(0);

/// `SYS_WRITE` 一次最多接受多少字节（捕获缓冲的大小）。
pub const WRITE_CAPTURE_CAP: usize = 16;
static WRITE_VALID: AtomicBool = AtomicBool::new(false);
static WRITE_LEN: AtomicU32 = AtomicU32::new(0);
struct CaptureBuf(UnsafeCell<[u8; WRITE_CAPTURE_CAP]>);
// SAFETY: 只在系统调用分派（异常处理器、单核、临界上下文）里写；读取方先看 WRITE_VALID。
unsafe impl Sync for CaptureBuf {}
static WRITE_BUF: CaptureBuf = CaptureBuf(UnsafeCell::new([0; WRITE_CAPTURE_CAP]));

/// 清空结果槽（自测开始前调用，避免跨用例残留）。
pub fn reset_results() {
    REPORT_VALID.store(false, Ordering::Release);
    REPORT_VALUE.store(0, Ordering::Release);
    EXIT_VALID.store(false, Ordering::Release);
    EXIT_CODE.store(0, Ordering::Release);
    WRITE_VALID.store(false, Ordering::Release);
    WRITE_LEN.store(0, Ordering::Release);
}

/// 分派一次系统调用。`nr` = 服务号，`a0`/`a1` = 前两个参数；返回值写回调用者。
///
/// 只在异常处理器（内核特权态）中调用。
pub fn dispatch(nr: u32, a0: u32, a1: u32) -> isize {
    match nr {
        SYS_YIELD => {
            sched::yield_now();
            0
        }
        SYS_EXIT => {
            // 记下退出码；随后置 Dormant 并请求一次切换。异常返回时挂起的切换会被
            // 尾链执行，把 CPU 交给下一个就绪任务；本任务不再被调度。
            EXIT_CODE.store(a0, Ordering::Release);
            EXIT_VALID.store(true, Ordering::Release);
            // 退出前释放本任务持有的用户态互斥锁（有等待者则定向移交）。
            let _ = release_user_mutexes_for_current();
            sched::exit_current();
            0
        }
        SYS_REPORT => {
            REPORT_VALUE.store(a0, Ordering::Release);
            REPORT_VALID.store(true, Ordering::Release);
            0
        }
        SYS_WRITE => sys_write(a0 as usize, a1 as usize),
        SYS_LOCK => sys_lock(a0),
        SYS_UNLOCK => sys_unlock(a0),
        SYS_SEM_TAKE => sys_sem_take(a0),
        SYS_SEM_GIVE => sys_sem_give(a0),
        SYS_Q_SEND => sys_q_send(a0, a1),
        SYS_Q_RECV => sys_q_recv(a0),
        _ => SYS_EINVAL,
    }
}

/// `SYS_Q_SEND(id, value)`：把 `value`（低 31 位，见 [`SYS_Q_RECV`] 的说明）发往队列。
/// 成功 0；队列满 → 登记等待 + 阻塞一次 + 返回 `SYS_RETRY`；队列已关闭/非法 id → -1。
fn sys_q_send(id: u32, value: u32) -> isize {
    let Some(q) = USER_QUEUES.get(id as usize) else {
        return SYS_EINVAL;
    };
    if value > 0x7FFF_FFFF {
        return SYS_EINVAL;
    }
    match q.send_once_or_block(&[value]) {
        Ok(false) => 0,
        Ok(true) => SYS_RETRY,
        Err(_) => SYS_EINVAL,
    }
}

/// `SYS_Q_RECV(id)`：从队列取一条消息。>=0 为消息值；空队列 → 登记等待 + 阻塞一次 +
/// 返回 `SYS_RETRY`；非法 id → -1。关闭后的残留消息仍可取出（与内核 `Queue` 语义一致）。
fn sys_q_recv(id: u32) -> isize {
    let Some(q) = USER_QUEUES.get(id as usize) else {
        return SYS_EINVAL;
    };
    let mut out = [0u32; 1];
    match q.receive_once_or_block(&mut out) {
        Ok(false) => out[0] as isize,
        Ok(true) => SYS_RETRY,
        Err(_) => SYS_EINVAL,
    }
}

/// 内核侧（特权）向用户态队列发送一条消息（自测用）；非法 id 或队列满/关闭返回 `false`。
pub fn kernel_q_try_send(id: u32, value: u32) -> bool {
    USER_QUEUES
        .get(id as usize)
        .map(|q| q.try_send(&[value]).is_ok())
        .unwrap_or(false)
}

/// 诊断：用户态队列当前长度（`None` = 非法 id）。
pub fn user_q_len(id: u32) -> Option<usize> {
    USER_QUEUES.get(id as usize).map(|q| q.len())
}

/// `SYS_SEM_TAKE(id)`：尝试取一个计数；没有计数就登记等待者并阻塞一次，返回 [`SYS_RETRY`]。
/// 被 `give` 唤醒后任务从系统调用返回，用户态包装看到 `SYS_RETRY` 会重新调用本服务
/// （计数可能已被更高优先级任务抢先取走，所以"唤醒"不等于"拿到"）。
fn sys_sem_take(id: u32) -> isize {
    let Some(sem) = USER_SEMS.get(id as usize) else {
        return SYS_EINVAL;
    };
    if sem.take_once_or_block() {
        SYS_RETRY
    } else {
        0
    }
}

/// `SYS_SEM_GIVE(id)`：释放一个计数（饱和到 `u32::MAX`），唤醒最高有效优先级等待者。
fn sys_sem_give(id: u32) -> isize {
    let Some(sem) = USER_SEMS.get(id as usize) else {
        return SYS_EINVAL;
    };
    let _ = sem.give();
    0
}

/// 内核侧（特权）给出一个用户态信号量计数（自测用）；非法 id 返回 `false`。
pub fn kernel_sem_give(id: u32) -> bool {
    USER_SEMS
        .get(id as usize)
        .map(|s| {
            let _ = s.give();
            true
        })
        .unwrap_or(false)
}

/// 诊断：用户态信号量 `id` 的当前计数（`None` = 非法 id）。
pub fn user_sem_count(id: u32) -> Option<u32> {
    USER_SEMS.get(id as usize).map(|s| s.count())
}

/// `SYS_LOCK(id)`：在**系统调用处理器**里调用内核 `Mutex::lock()`。
///
/// # 为什么"在异常处理器里阻塞"是可行的
///
/// 若锁空闲：`try_lock()` 直接置 owner 返回 → 处理器把 0 写回异常帧的 `r0` → `svc` 正常返回。
/// 若锁被占用：`lock_once_or_block()` 把**当前任务**置 `Blocked` 并挂起重调度后立即返回；
/// 处理器照常把 0 写进异常帧 `r0` 然后返回。异常返回时挂起的重调度被
/// 尾链执行，把任务上下文（含这份写着返回值的异常帧）保存在它自己的栈上并切走。
/// 之后解锁方**定向移交**并唤醒它，任务从上次的异常帧恢复，`svc` 下一条指令读到的
/// `r0` 就是 0 —— 用户看到的就是一次普通的阻塞调用。
///
/// 非法 `id`（≥ [`USER_MUTEX_COUNT`]）返回 `SYS_EINVAL`，不触碰任何内核对象。
fn sys_lock(id: u32) -> isize {
    let Some(m) = USER_MUTEXES.get(id as usize) else {
        return SYS_EINVAL;
    };
    if m.try_lock() {
        return 0;
    }
    // 被占用：在处理器里只做"登记 + 阻塞一次"就返回（见 Mutex::lock_once_or_block 的
    // 说明：在 Handler 模式里不能用 lock() 的重试循环）。返回值 0 先写进异常帧，
    // 异常返回时挂起的重调度被尾链执行并切走；将来被定向移交唤醒后 owner 已是本任务，用户拿到 0。
    let _blocked = m.lock_once_or_block();
    0
}

/// `SYS_UNLOCK(id)`：只有当前任务持有该锁时才释放；否则返回 `SYS_EINVAL`
/// （**不能**直接调用 `Mutex::unlock()`：非持有者解锁在内核里是 `fail_fast` 停机，
/// 而用户态传入的 `id`/调用顺序是不可信输入，必须可拒绝、不升级为整机停机）。
fn sys_unlock(id: u32) -> isize {
    let Some(m) = USER_MUTEXES.get(id as usize) else {
        return SYS_EINVAL;
    };
    let me = sched::current_index();
    if m.owner() != Some(me) {
        return SYS_EINVAL;
    }
    m.unlock();
    0
}

/// 内核侧（特权）获取一把用户态互斥锁。**只能由内核代码调用**，不是用户态可达接口：
/// 自测用它模拟"内核/驱动先持有锁，用户态任务随后阻塞"。非法 `id` 返回 `false`。
pub fn kernel_try_lock(id: u32) -> bool {
    USER_MUTEXES
        .get(id as usize)
        .map(|m| m.try_lock())
        .unwrap_or(false)
}

/// 内核侧（特权）释放一把用户态互斥锁；非法 `id` 返回 `false`。
pub fn kernel_unlock(id: u32) -> bool {
    USER_MUTEXES
        .get(id as usize)
        .map(|m| {
            m.unlock();
            true
        })
        .unwrap_or(false)
}

/// 释放**当前任务**持有的全部用户态互斥锁，返回释放的个数。
///
/// 在两条"任务离开"路径上调用：`SYS_EXIT`（自愿退出）与 `MemoryManagement` 的
/// "终止违规非特权任务"分支。由内核代替已死的任务做 `unlock`：`Mutex::unlock` 内部
/// 用 `sched::current_index()` 校验持有者，而这两条路径里 `CURRENT` 仍指向该任务且
/// 尚未切换 —— 所以直接调用是合法的。若有等待者，解锁会**定向移交**并唤醒它
/// （等待者因此不会永久阻塞）；同时 `recompute_effective_priorities` 撤回提升。
///
/// 边界：只处理本模块的 `USER_MUTEXES`；任务若还持有内核内部的 `PI_LOCK` 等对象
/// （非特权任务无法直接获取，故当前不存在这种情况），不在本函数范围内。
static TOTAL_RELEASED: AtomicU32 = AtomicU32::new(0);

pub fn release_user_mutexes_for_current() -> u32 {
    release_user_mutexes_of(sched::current_index())
}

/// 内核代**指定任务**（不一定在运行）释放它持有的全部用户态互斥锁（KI-032：终止任意任务）。
///
/// 与 [`release_user_mutexes_for_current`] 的区别只在"是谁"：这里不要求它正是当前任务。
pub fn release_user_mutexes_of(index: usize) -> u32 {
    let me = index;
    let mut released = 0u32;
    let mut i = 0;
    while i < USER_MUTEXES.len() {
        if USER_MUTEXES[i].owner() == Some(me) {
            USER_MUTEXES[i].unlock();
            released += 1;
        }
        i += 1;
    }
    TOTAL_RELEASED.fetch_add(released, Ordering::AcqRel);
    released
}

/// 累计已由内核代任务释放的用户态互斥锁个数（诊断/自测用）。
pub fn total_released_count() -> u32 {
    TOTAL_RELEASED.load(Ordering::Acquire)
}

/// 诊断：用户态互斥锁 `id` 当前持有者（`None` = 空闲或非法 id）。
pub fn user_mutex_owner(id: u32) -> Option<usize> {
    USER_MUTEXES.get(id as usize).and_then(|m| m.owner())
}

/// `SYS_WRITE(ptr, len)` 的内核实现：**先校验、再拷贝**。
///
/// # 校验规则（不可信输入）
///
/// 1. `len <= WRITE_CAPTURE_CAP`（当前捕获缓冲只有 16 字节；超过直接拒绝，不截断）；
/// 2. `ptr + len` 不得回绕；
/// 3. `[ptr, ptr+len)` 必须完整落在**调用者自己任务**的栈范围 `[stack_lower, stack_upper)` 内
///    （`Task::stack_contains` 的同源判据）——内核绝不替用户读它栈外的内存（内核 RAM、
///    其他任务栈、外设寄存器都算越界）。
///
/// 任何一条不满足 → 返回 `SYS_EINVAL`，**不**产生内核故障、也**不**终止任务。
fn sys_write(ptr: usize, len: usize) -> isize {
    if len > WRITE_CAPTURE_CAP {
        return SYS_EINVAL;
    }
    let Some(end) = ptr.checked_add(len) else {
        return SYS_EINVAL;
    };
    let Some(task) = sched::current_task() else {
        return SYS_EINVAL;
    };
    // 区间在任务栈内：lower <= ptr 且 ptr+len <= upper。
    if ptr < task.stack_lower() || end > task.stack_upper() {
        return SYS_EINVAL;
    }
    // SAFETY: 上面已确认 [ptr, ptr+len) 完全落在调用者任务的栈缓冲区内（静态内存、有效可读），
    // 且 len <= 16；目标缓冲为内核静态量、单核异常上下文中独占写入。
    unsafe {
        core::ptr::copy_nonoverlapping(ptr as *const u8, WRITE_BUF.0.get() as *mut u8, len);
    }
    WRITE_LEN.store(len as u32, Ordering::Release);
    WRITE_VALID.store(true, Ordering::Release);
    len as isize
}

/// 把最近一次成功的 `SYS_WRITE` 捕获的字节拷进 `out`，返回字节数（`None` 表示尚无成功调用）。
pub fn captured_write(out: &mut [u8; WRITE_CAPTURE_CAP]) -> Option<usize> {
    if !WRITE_VALID.load(Ordering::Acquire) {
        return None;
    }
    let len = WRITE_LEN.load(Ordering::Acquire) as usize;
    if len > WRITE_CAPTURE_CAP {
        return None;
    }
    // SAFETY: WRITE_BUF 由内核写入、这里只读；len 已核对。
    let src = unsafe { &*WRITE_BUF.0.get() };
    out[..len].copy_from_slice(&src[..len]);
    Some(len)
}

/// 最近一次 `SYS_REPORT` 的值（`None` 表示尚未发生）。
pub fn report_value() -> Option<u32> {
    if REPORT_VALID.load(Ordering::Acquire) {
        Some(REPORT_VALUE.load(Ordering::Acquire))
    } else {
        None
    }
}

/// 最近一次 `SYS_EXIT` 的退出码（`None` 表示尚未有任务经系统调用退出）。
pub fn exit_code() -> Option<u32> {
    if EXIT_VALID.load(Ordering::Acquire) {
        Some(EXIT_CODE.load(Ordering::Acquire))
    } else {
        None
    }
}
