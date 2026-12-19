//! FreeRTOS 风格的任务编写 API（应用层唯一需要了解的门面）。
//!
//! # 为什么有这个模块
//!
//! 之前写一个任务要自己声明静态 `TaskStack`、自己挑槽位下标、入口签名固定为
//! `extern "C" fn() -> !`、还要手动 `runtime::spawn`。本模块把它收成 FreeRTOS
//! `xTaskCreate` 的风格：**只写任务函数 + 一次 `task_create` 调用**，栈由内核的
//! 静态栈池提供，槽位自动分配。
//!
//! ```ignore
//! use kestrel::tasks::*;
//!
//! extern "C" fn my_task(param: *mut u8) -> ! {
//!     let id = param as usize;
//!     loop {
//!         kestrel::kprintln!("task {} tick={}", id, ticks());
//!         delay_ms(500);
//!     }
//! }
//!
//! pub fn main() -> ! {
//!     task_create(my_task, "my_task", 1024, 42usize as *mut u8, 3);
//!     start_scheduler()
//! }
//! ```
//!
//! # 与 FreeRTOS 的对应
//!
//! | FreeRTOS | 本模块 | 说明 |
//! | --- | --- | --- |
//! | `xTaskCreate(fn, name, stackDepth, param, prio, handle)` | `task_create(entry, name, stack_words, param, priority) -> bool` | 参数顺序一致（少了 `handle`；返回是否成功） |
//! | 任务函数 `void f(void *pvParameters)` | `extern "C" fn(*mut u8) -> !` | 参数就是 `param` |
//! | `vTaskDelay(ticks)` | `delay_ticks(n)` | 睡 n 个系统节拍 |
//! | `pdMS_TO_TICKS(ms)` / `vTaskDelay(pdMS_TO_TICKS(ms))` | `ms_to_ticks(ms)` / `delay_ms(ms)` | 按当前节拍频率换算 |
//! | `taskYIELD()` | `task_yield()` | 同优先级轮转 |
//! | `xTaskGetTickCount()` | `ticks()` | 自启动起累计节拍 |
//! | `vTaskStartScheduler()` | `start_scheduler()` | 永不返回 |
//! | 空闲任务 | 内核自动有一个 idle 任务 | 与 demo/selftest 一致 |
//!
//! # 这里**不是** FreeRTOS（边界，务必如实看）
//!
//! - **没有堆**：`task_create` 的栈来自内核静态栈池 [`APP_TASK_POOL`] 个任务（默认 6 个），
//!   每个栈固定 `TASK_STACK_WORDS` 字（4 KiB）；`stack_words` 只用于检查（≤ 1024，
//!   大于容量返回 `false`），不会按需分配更大/更小的栈。池用完返回 `false`。
//! - **不能删除/复用任务**：没有 `vTaskDelete`；任务返回会进 `task_exit_trap` panic，
//!   任务必须 `-> !` 永不返回。
//! - **优先级是 0..=255 的数值**（越大越高），没有 FreeRTOS 的 `configMAX_PRIORITIES` 上限。
//! - **任务函数运行在特权线程模式**（与 demo/selftest 一样）；非特权任务目前仍只能按
//!   `selftest.rs` 里 `unpriv_entry` 的方式手工建模（见 `docs/known-issues.md` KI-001）。
//! - 没有与 FreeRTOS API 字节级同名同签名的 C 头文件/兼容层；这是 Rust 风格的等价门面。
//! - 所有对象都是静态的、单核的；不含 FreeRTOS 的软件定时器、任务通知、事件组等。

use core::sync::atomic::{AtomicUsize, Ordering};

use crate::arch::TaskStack;
use crate::kernel::sched;
use crate::kernel::time;
use crate::kernel::task::TaskState;

/// 应用任务入口：参数是 `task_create` 传入的 `param`，永不返回。
pub type TaskEntry = extern "C" fn(*mut u8) -> !;

/// 内核为应用任务提供的静态栈池大小（可创建的应用任务上限）。
pub const APP_TASK_POOL: usize = 6;

/// 静态栈池：每块栈与 demo/selftest 的任务栈相同（`TASK_STACK_WORDS` 字）。
static POOL: [TaskStack; APP_TASK_POOL] = [const { TaskStack::new() }; APP_TASK_POOL];
static POOL_NEXT: AtomicUsize = AtomicUsize::new(0);

/// 按 FreeRTOS `xTaskCreate` 的习惯创建一个任务（从静态栈池分配栈与槽位）。
///
/// 参数顺序与 `xTaskCreate` 对齐：`entry, name, stack_words, param, priority`。
/// 返回 `true` 表示已注册为就绪任务（**此时调度器还没启动也没关系**；调用
/// [`start_scheduler`] 后才开始运行）。
///
/// 失败条件（返回 `false`）：栈池耗尽、任务表已满、或 `stack_words` 超出单栈容量。
pub fn task_create(
    entry: TaskEntry,
    name: &'static str,
    stack_words: usize,
    param: *mut u8,
    priority: u8,
) -> bool {
    // 栈容量是固定的：`stack_words` 超限直接拒绝，而不是悄悄给一块小栈。
    if stack_words == 0 || stack_words > crate::arch::current::task::TASK_STACK_WORDS {
        return false;
    }
    let pool_index = POOL_NEXT.fetch_add(1, Ordering::AcqRel);
    if pool_index >= APP_TASK_POOL {
        // 回退计数，保持"已用数量"的语义准确（并发创建不在支持范围）。
        POOL_NEXT.fetch_sub(1, Ordering::AcqRel);
        return false;
    }
    let index = sched::task_count();
    if index >= sched::capacity() {
        POOL_NEXT.fetch_sub(1, Ordering::AcqRel);
        return false;
    }
    if !crate::runtime::spawn(index, name, priority, &POOL[pool_index], app_trampoline) {
        POOL_NEXT.fetch_sub(1, Ordering::AcqRel);
        return false;
    }
    if let Some(t) = sched::task_at(index) {
        // 记下真实入口与参数；任务第一次被调度时由 `app_trampoline` 读出并调用。
        t.set_app_entry(entry as *const () as usize, param as usize);
        true
    } else {
        false
    }
}

/// 应用任务的统一跳板（内核态粘连代码）：读出本任务的入口/参数并调用之。
extern "C" fn app_trampoline() -> ! {
    let Some(t) = sched::current_task() else {
        park()
    };
    let addr = t.app_entry();
    if addr == 0 {
        park()
    }
    let param = t.app_param() as *mut u8;
    // SAFETY: 地址由 `task_create` 从合法的 `extern "C" fn(*mut u8) -> !` 写入。
    let entry: TaskEntry = unsafe { core::mem::transmute::<usize, TaskEntry>(addr) };
    entry(param)
}

/// 永远阻塞（兜底，仅在异常情况下进入）。
fn park() -> ! {
    loop {
        sched::delay(500_000_000);
    }
}

/// 把毫秒换算成节拍数（`pdMS_TO_TICKS` 的对应物）。不足 1 拍返回 1（`ms>0` 时）。
#[inline]
pub fn ms_to_ticks(ms: u32) -> u32 {
    let hz = time::ticks_per_second().max(1);
    let ticks = ((ms as u64) * (hz as u64) / 1000) as u32;
    if ms > 0 && ticks == 0 { 1 } else { ticks }
}

/// 睡 `n` 个系统节拍（`vTaskDelay` 的对应物）。
#[inline]
pub fn delay_ticks(n: u32) {
    sched::delay(n);
}

/// 睡 `ms` 毫秒（按当前节拍频率换算；实际精度受节拍量化限制）。
#[inline]
pub fn delay_ms(ms: u32) {
    sched::delay(ms_to_ticks(ms));
}

/// 睡到**绝对节拍时刻** `deadline`（`vTaskDelayUntil` 的底层原语；回绕安全）。
///
/// 已经到期则立即返回。与相对延时 [`delay_ticks`] 不同：周期任务用它（或更省心的
/// [`delay_periodic`]）不会因为"处理耗时 + 相对延时"而累积周期漂移。
#[inline]
pub fn delay_until(deadline: u32) {
    sched::delay_until(deadline);
}

/// 周期延时（`vTaskDelayUntil` 的完整语义）：下一次唤醒时刻 = `last_wake + period_ticks`，
/// 睡到那个绝对时刻，并返回新的 `last_wake` 供下一轮继续传回。
///
/// 用法：
/// ```ignore
/// let mut last = ticks();
/// loop {
///     last = delay_periodic(last, ms_to_ticks(10)); // 固定 10 ms 周期，不随执行时间漂移
///     // … 处理 …
/// }
/// ```
/// `period_ticks` 为 0 时按 1 处理（避免原地空转）。若某轮已经落后（deadline 已过），
/// `delay_until` 会立即返回，下一轮仍按原计划推进（不追赶、不累积）。
#[inline]
pub fn delay_periodic(last_wake: u32, period_ticks: u32) -> u32 {
    let next = last_wake.wrapping_add(period_ticks.max(1));
    sched::delay_until(next);
    next
}

/// 运行时修改**当前任务**的基础优先级（`vTaskPrioritySet(NULL, p)` 的对应物）。
///
/// 数值越大优先级越高（0..=255）。返回 `false` 表示调度器未启动或没有当前任务。
/// 若降低后已有更高优先级的就绪任务，本调用返回前就会发生抢占切换；
/// 若因互斥锁继承而被临时提升，提升量会按新基础优先级重算。
pub fn set_self_priority(priority: u8) -> bool {
    if !sched::is_started() {
        return false;
    }
    sched::set_priority(sched::current_index(), priority)
}

/// 让出 CPU（`taskYIELD` 的对应物）：同优先级有其它就绪任务时轮转到下一个。
#[inline]
pub fn task_yield() {
    sched::yield_now();
}

/// 当前系统节拍计数（`xTaskGetTickCount` 的对应物）。
#[inline]
pub fn ticks() -> u32 {
    time::ticks()
}

/// 当前节拍频率（Hz）。
#[inline]
pub fn tick_hz() -> u32 {
    time::ticks_per_second()
}

/// 已注册任务数（含内核自动创建的 idle 任务）。
#[inline]
pub fn task_count() -> usize {
    sched::task_count()
}

/// 当前任务的状态名（`"RUNNING"` / `"READY"` / `"BLOCKED"` / `"DORMANT"`），诊断用。
#[inline]
pub fn current_state_tag() -> &'static str {
    sched::state_tag(sched::current_index())
}

/// 当前任务是否在运行态（诊断用）。
#[inline]
pub fn current_is_running() -> bool {
    sched::current_task()
        .map(|t| t.state() == Some(TaskState::Running))
        .unwrap_or(false)
}

/// 运行时任务统计快照（K11 可观测性）：只读、无堆，供诊断/教学/性能分析使用。
#[derive(Clone, Copy)]
pub struct TaskStats {
    /// 槽位下标。
    pub index: usize,
    /// 任务名。
    pub name: &'static str,
    /// 状态名：`"RUNNING"` / `"READY"` / `"BLOCKED"` / `"DORMANT"`。
    pub state: &'static str,
    /// 基础优先级（0..=255）。
    pub priority: u8,
    /// 有效优先级（含优先级继承带来的临时提升）。
    pub effective_priority: u8,
    /// 栈的历史峰值使用量（字，不含栈底哨兵）。
    pub stack_used_words: usize,
    /// 栈容量（字）。
    pub stack_capacity_words: usize,
    /// 栈底哨兵是否完好（false = 发生过栈溢出式写入）。
    pub stack_guard_ok: bool,
    /// 被换出的次数（粗略活跃度指标，不等于运行时长）。
    pub switches_out: u32,
}

/// 取任务 `index` 的运行时统计快照；下标越界返回 `None`。
///
/// 例：遍历全部任务 `for i in 0..task_count() { if let Some(s) = task_stats(i) { … } }`。
/// 栈水位是 O(栈字数) 的扫描，适合偶尔调用，不要放在高频循环里。
pub fn task_stats(index: usize) -> Option<TaskStats> {
    let t = sched::task_at(index)?;
    Some(TaskStats {
        index,
        name: t.name(),
        state: sched::state_tag(index),
        priority: t.priority(),
        effective_priority: t.effective_priority(),
        stack_used_words: t.stack_high_water_words(),
        stack_capacity_words: t.stack_capacity_words(),
        stack_guard_ok: t.stack_guard_intact(),
        switches_out: t.switches_out(),
    })
}

/// 按名字查找任务槽位下标；找不到返回 `None`。
pub fn task_find(name: &str) -> Option<usize> {
    let mut i = 0;
    while i < sched::task_count() {
        if sched::task_name(i) == Some(name) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// 内核自动补的 idle 任务栈（与 demo/selftest 的 idle 任务一致：优先级 0）。
static IDLE_STACK: TaskStack = TaskStack::new();

/// 启动调度器（`vTaskStartScheduler` 的对应物）：永不返回。
///
/// 与 FreeRTOS 一样，调度器自带一个最低优先级的 idle 任务：这里在启动前自动注册
/// （若任务表还有空位）。这样应用只要创建自己的任务，不必手写 idle。
pub fn start_scheduler() -> ! {
    let idle_index = sched::task_count();
    if idle_index < sched::capacity() {
        let _ = crate::runtime::spawn(
            idle_index,
            "idle",
            0,
            &IDLE_STACK,
            crate::runtime::idle_entry,
        );
    }
    crate::runtime::start_scheduler()
}
