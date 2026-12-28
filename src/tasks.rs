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
//! | `xTimerCreate` / `xTimerStart` / `xTimerStop` | `Timer::new(period_ticks, reload)` / `Timer::start()` / `Timer::stop()` | 软件定时器（K6）：静态 `static` 对象；需先 `tasks::timer_service_start(prio, stack)` 起守护任务，回调在守护任务上下文执行 |
//! | `vTaskNotifyGive(h)` / `ulTaskNotifyTake()` | `notify_give(idx)` / `notify_take(clear,timeout)` | 直接投递到一个任务的通知计数（K7） |
//! | `xTaskNotify(h,v,eSetBits)` / `xTaskNotifyWait()` | `notify_bits(idx, bits)` / `notify_wait_bits(clear,wait,timeout)` | 位掩码语义的任务通知（K7） |
//! | `vTaskDelete(NULL)` | `task_delete_self()` | 删除自己，永不返回；栈块与槽位被回收 |
//! | `vTaskDelete(handle)` | （未提供） | 目前只支持任务删除**自己**；删除其它任务需先解决其等待对象里残留的等待位，属后续工作 |
//! | 空闲任务 | 内核自动有一个 idle 任务 | 与 demo/selftest 一致 |
//!
//! # 这里**不是** FreeRTOS（边界，务必如实看）
//!
//! - **没有堆，但栈大小可选**（K4）：`task_create` 的栈来自内核静态栈池
//!   [`APP_TASK_POOL`] = 7 块，分三个尺寸类——`SMALL_STACK_WORDS`=256 字（1 KiB）×2、
//!   `MEDIUM_STACK_WORDS`=512 字（2 KiB）×2、`LARGE_STACK_WORDS`=1024 字（4 KiB）×3。
//!   `stack_words` 按**够用的最小类**取块（向上取整）；该类占满时**向上借用更大的类**（大块装
//!   小块永远安全），三个类都满才返回 `false`。为 0 或 > 1024 时直接返回 `false`。
//! - **可以删除自己**：`task_delete_self()` 会把任务置为 Dormant 并
//!   **退役**其 TCB，栈块与槽位在下一次 `task_create` 时被复用（K5）；删除时内核代它
//!   释放仍持有的（已登记的）内核互斥锁，等待者获得定向移交。删除**其它**任务尚未提供。
//!   任务函数本身仍然必须 `-> !`：正常的结束方式是在最后调用 `task_delete_self()`。
//! - **优先级是 0..=255 的数值**（越大越高），没有 FreeRTOS 的 `configMAX_PRIORITIES` 上限。
//! - **任务函数运行在特权线程模式**（与 demo/selftest 一样）；非特权任务目前仍只能按
//!   `selftest.rs` 里 `unpriv_entry` 的方式手工建模（见 `docs/known-issues.md` KI-001）。
//! - 没有与 FreeRTOS API 字节级同名同签名的 C 头文件/兼容层；这是 Rust 风格的等价门面。
//! - 所有对象都是静态的、单核的；事件组尚未提供（任务通知见 K7、软件定时器见 K6）。

use core::sync::atomic::{AtomicUsize, Ordering};

use crate::arch::TaskStack;
use crate::kernel::ipc::{Timeout, WaitError};
use crate::kernel::port;
use crate::kernel::sched;
use crate::kernel::task::Task;
use crate::kernel::time;
use crate::kernel::task::TaskState;

/// 应用任务入口：参数是 `task_create` 传入的 `param`，永不返回。
pub type TaskEntry = extern "C" fn(*mut u8) -> !;

/// 内核为应用任务提供的静态栈块总数（2 小 + 2 中 + 3 大 = 7 块，见下）。
pub const APP_TASK_POOL: usize = 7;

/// **小**栈块的字数（1 KiB）。
pub const SMALL_STACK_WORDS: usize = 256;
/// **中**栈块的字数（2 KiB）。
pub const MEDIUM_STACK_WORDS: usize = 512;
/// **大**栈块的字数（4 KiB，等于 `TASK_STACK_WORDS`）。
pub const LARGE_STACK_WORDS: usize = crate::arch::current::task::TASK_STACK_WORDS;

/// 每类栈块的数量：小 2 块 + 中 2 块 + 大 3 块 = [`APP_TASK_POOL`]。
///
/// 大块留 3 块：默认示例（`user/example.rs`）用 3 个 1024 字任务；总静态占用
/// 2×1 KiB + 2×2 KiB + 3×4 KiB = **18 KiB**，比之前的 6×4 KiB = 24 KiB 还少 6 KiB。
pub const SMALL_BLOCKS: usize = 2;
/// 中栈块数量。
pub const MEDIUM_BLOCKS: usize = 2;
/// 大栈块数量。
pub const LARGE_BLOCKS: usize = 3;

// 三张静态栈阵列（K4）：`TaskStack<WORDS>` 是编译期定长的，所以"多尺寸池"用
// "每类一个定长阵列"表达；`task_create(stack_words)` 按请求大小选**够用的最小类**
// （向上取整到 256 / 512 / 1024 字），不再像以前那样一律发 4 KiB。
static SMALL_POOL: [TaskStack<SMALL_STACK_WORDS>; SMALL_BLOCKS] =
    [const { TaskStack::new() }; SMALL_BLOCKS];
static MEDIUM_POOL: [TaskStack<MEDIUM_STACK_WORDS>; MEDIUM_BLOCKS] =
    [const { TaskStack::new() }; MEDIUM_BLOCKS];
static LARGE_POOL: [TaskStack<LARGE_STACK_WORDS>; LARGE_BLOCKS] =
    [const { TaskStack::new() }; LARGE_BLOCKS];

/// 全局栈块编号（0..APP_TASK_POOL，记在 TCB 的外部令牌里）→ 哪一类第几块。
const fn block_class(block: usize) -> (u8, usize) {
    if block < SMALL_BLOCKS {
        (0, block)
    } else if block < SMALL_BLOCKS + MEDIUM_BLOCKS {
        (1, block - SMALL_BLOCKS)
    } else {
        (2, block - SMALL_BLOCKS - MEDIUM_BLOCKS)
    }
}

/// 一个栈块的统一视图（三类之一），用于在没有泛型参数的地方调用 `prepare` 等。
enum Block {
    /// 小栈（256 字）。
    Small(&'static TaskStack<SMALL_STACK_WORDS>),
    /// 中栈（512 字）。
    Medium(&'static TaskStack<MEDIUM_STACK_WORDS>),
    /// 大栈（1024 字）。
    Large(&'static TaskStack<LARGE_STACK_WORDS>),
}

/// 泛型辅助：在任意字数的 `TaskStack<W>` 上准备初始上下文，返回 `(context, lower, upper)`。
fn prepare_block<const W: usize>(
    stack: &'static TaskStack<W>,
    entry: extern "C" fn() -> !,
) -> (usize, usize, usize) {
    let initial = stack.prepare(entry);
    (initial.context(), stack.lower_bound(), stack.upper_bound())
}

impl Block {
    /// 按全局块号取视图。
    fn by_id(block: usize) -> Block {
        match block_class(block) {
            (0, i) => Block::Small(&SMALL_POOL[i]),
            (1, i) => Block::Medium(&MEDIUM_POOL[i]),
            _ => {
                let i = block - SMALL_BLOCKS - MEDIUM_BLOCKS;
                Block::Large(&LARGE_POOL[i])
            }
        }
    }

    /// 栈字数（用于 `pool_used_mask` 之外的诊断）。
    fn words(&self) -> usize {
        match self {
            Block::Small(_) => SMALL_STACK_WORDS,
            Block::Medium(_) => MEDIUM_STACK_WORDS,
            Block::Large(_) => LARGE_STACK_WORDS,
        }
    }

    /// 在栈顶写好初始帧，返回 `(context, lower, upper)`。
    fn prepare(&self, entry: extern "C" fn() -> !) -> (usize, usize, usize) {
        match self {
            Block::Small(s) => prepare_block(s, entry),
            Block::Medium(s) => prepare_block(s, entry),
            Block::Large(s) => prepare_block(s, entry),
        }
    }
}

/// 栈池占用位图：bit i 置位 ⇔ 第 i 块栈被某个存活任务持有（K5 起可回收复用）。
static POOL_USED: AtomicUsize = AtomicUsize::new(0);

/// 池块下标 → 抢占位掩码。
#[inline]
fn pool_bit(index: usize) -> usize {
    1usize << index
}

/// 取一块空闲栈块的全局编号（调用者必须已持有整个创建的临界区）。
///
/// # 分配顺序（K4）
///
/// 先试**够用的最小类**，该类满了再**向上借用更大的类**（大块装小块永远安全，只是多占内存），
/// 三个类都满才返回 `None`。这样：小栈请求优先省内存、但不会因为小类只有 2 块就莫名失败；
/// 大栈请求（如 1024 字）仍然只可能拿到大块，不会拿到装不下的块。
///
/// 例：请求 512 字 → 先试中块（2 块），都占满时借用大块（3 块）；请求 1024 字 → 只能大块。
fn pool_acquire(stack_words: usize) -> Option<usize> {
    // (lo, hi) 区间按"从小到大"排列，逐个区间扫描。
    let ranges: [(usize, usize); 3] = if stack_words <= SMALL_STACK_WORDS {
        [
            (0, SMALL_BLOCKS),
            (SMALL_BLOCKS, SMALL_BLOCKS + MEDIUM_BLOCKS),
            (SMALL_BLOCKS + MEDIUM_BLOCKS, APP_TASK_POOL),
        ]
    } else if stack_words <= MEDIUM_STACK_WORDS {
        [
            (SMALL_BLOCKS, SMALL_BLOCKS + MEDIUM_BLOCKS),
            (SMALL_BLOCKS + MEDIUM_BLOCKS, APP_TASK_POOL),
            (SMALL_BLOCKS, SMALL_BLOCKS),
        ]
    } else {
        [
            (SMALL_BLOCKS + MEDIUM_BLOCKS, APP_TASK_POOL),
            (APP_TASK_POOL, APP_TASK_POOL),
            (APP_TASK_POOL, APP_TASK_POOL),
        ]
    };
    let used = POOL_USED.load(Ordering::Acquire);
    for (lo, hi) in ranges {
        let mut i = lo;
        while i < hi {
            if used & pool_bit(i) == 0 {
                POOL_USED.fetch_or(pool_bit(i), Ordering::AcqRel);
                return Some(i);
            }
            i += 1;
        }
    }
    None
}

/// 归还一块栈块（只应由任务删除路径调用）。
fn pool_release(index: usize) {
    if index < APP_TASK_POOL {
        POOL_USED.fetch_and(!pool_bit(index), Ordering::AcqRel);
    }
}

/// 当前被占用的栈块位图（诊断/自测用）。
#[inline]
pub fn pool_used_mask() -> usize {
    POOL_USED.load(Ordering::Acquire)
}

/// 某一块栈的字数（诊断/自测用：把 `pool_used_mask` 的位翻译回尺寸类别）。
pub fn pool_block_words(block: usize) -> usize {
    if block < APP_TASK_POOL {
        Block::by_id(block).words()
    } else {
        0
    }
}

/// 回收已退役任务占用的栈池块（K5）。
///
/// 每个由 [`task_create`] 创建的任务在自己的 TCB 上记着栈池块下标（`Task::external_token`，
/// 内核只保管不解释）。一个任务退出（[`task_delete_self`] / `syscall::SYS_EXIT`）后，它的
/// TCB 仍留在槽位里并带 `retired` 标记，直到被下一次创建复用。这里扫描全部槽位：凡是
/// 退役 TCB 还带着令牌，就归还那一块并把令牌清成 `NO_TOKEN`（保证同一块只归还一次 ——
/// 退役 TCB 可能在槽位被复用之前被扫描多轮）。由 `task_create` 在分配前调用（"创建时
/// 惰性回收"），因此不需要内核在退出路径里反向调用门面。
fn reclaim_pool_blocks() {
    let count = sched::task_count();
    let mut slot = 0;
    while slot < count {
        if let Some(t) = sched::task_at(slot)
            && t.is_retired()
        {
            let token = t.external_token();
            if token != crate::kernel::task::NO_TOKEN {
                pool_release(token);
                t.set_external_token(crate::kernel::task::NO_TOKEN);
            }
        }
        slot += 1;
    }
}

/// 立即回收已退役任务占用的栈池块（K5），返回本次归还的块数。
///
/// `task_create` 每次都会先做同样的回收（"创建时惰性回收"），所以正常使用不必显式调用；
/// 这个函数是给诊断/自测与"长时间只有退出、没有创建"的场景用的：让栈资源立刻回到池里。
pub fn reclaim_stack_blocks() -> usize {
    port::critical(|| {
        let before = POOL_USED.load(Ordering::Acquire);
        reclaim_pool_blocks();
        let after = POOL_USED.load(Ordering::Acquire);
        (before & !after).count_ones() as usize
    })
}

/// 当前栈池里**空闲**的栈块数（诊断/自测用）。
///
/// 自测套件里有很多用例各自创建任务；某个用例刚 `task_delete_self` 的任务要等它在下一个
/// 异常边界被真正换下、TCB 标记退役之后，它的栈块才能被 [`reclaim_stack_blocks`] 归还。
/// 用例在创建前想知道"现在到底有没有块"，不必再把这一瞬态当成失败（RT-02 期间实时性
/// 打点改变了各处时序，这类瞬态就显形了）。
pub fn stack_blocks_free() -> usize {
    APP_TASK_POOL - POOL_USED.load(Ordering::Acquire).count_ones() as usize
}

/// 按 FreeRTOS `xTaskCreate` 的习惯创建一个任务（从静态栈池分配栈与槽位）。
///
/// 参数顺序与 `xTaskCreate` 对齐：`entry, name, stack_words, param, priority`。
/// 返回 `true` 表示已注册为就绪任务（**此时调度器还没启动也没关系**；调用
/// [`start_scheduler`] 后才开始运行）。新任务优先级高于当前运行任务时立即抢占。
///
/// # 槽位与栈块的复用（K5）
///
/// 整个创建过程在一个内核临界区内完成：
///
/// 1. 回收已退役任务（[`task_delete_self`]）占用的栈池块；
/// 2. [`sched::vacant_slot`] 选槽位：优先复用**已退役**的槽位（下标最小者），否则追加；
/// 3. 从栈池按 `stack_words` 选**够用的最小尺寸类**（≤256 → 小 256 字；≤512 → 中 512 字；
///    否则大 1024 字），该类满时向上借用更大的类，然后 `prepare` 出初始上下文（K4）；
/// 4. [`sched::register`] 装入 TCB 并置就绪。
///
/// 失败条件（返回 `false`）：`stack_words` 为 0 或超出单栈容量（> 1024 字）、栈池 7 块全被
/// 存活任务占用（小/中/大分别为 2/2/3 块）、任务表满且无退役槽位可复用。任何失败路径都不会
/// 泄漏栈块。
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
    port::critical(|| {
        reclaim_pool_blocks();
        let Some(slot) = sched::vacant_slot() else {
            return false;
        };
        let Some(block) = pool_acquire(stack_words) else {
            return false;
        };
        let view = Block::by_id(block);
        let (context, lower, upper) = view.prepare(app_trampoline);
        let task = Task::new(slot as u16, name, priority, context, lower, upper);
        // 记下真实入口与参数；任务第一次被调度时由 `app_trampoline` 读出并调用。
        task.set_app_entry(entry as *const () as usize, param as usize);
        // 记下栈池块下标（K5：退役后由 `reclaim_pool_blocks` 归还）。
        task.set_external_token(block);
        if !sched::register(slot, task) {
            pool_release(block);
            return false;
        }
        true
    })
}

// ---------------------------------------------------------------------------
// KI-001 / K12 剩余：非特权应用任务创建 API（ARMv7-M）
// ---------------------------------------------------------------------------

/// KI-001：非特权应用任务的**栈**（4 KiB = 1024 字，按 4096 字节对齐）。
///
/// 为什么单独定义而不是直接用 [`TaskStack`]：MPU 区域的大小必须是 2 的幂、基址必须按区域大小
/// 对齐。`TaskStack` 只保证 8 字节对齐；本类型按自身大小对齐，内核才能在每次切入该任务时把它
/// 整段（4096 B）编程成一个"读写、不可执行"的 MPU 区域（区域 4，见 `arch::armv7m::mpu::USER_STACK_REGION`）。
#[repr(align(4096))]
pub struct UserStack1024(pub TaskStack<1024>);

impl UserStack1024 {
    /// 构造一块全零的静态栈（`const`，可直接用于 `static`）。
    pub const fn new() -> Self {
        Self(TaskStack::new())
    }
}

impl Default for UserStack1024 {
    fn default() -> Self {
        Self::new()
    }
}

/// KI-001：非特权应用任务的**私有数据区**（256 字节，按 256 字节对齐）。
///
/// 只有该任务自己（运行时）与特权代码（调试/初始化）能访问；其它非特权任务无法看到它。
/// 用 `UnsafeCell` 是必要的：任务会经内部可变性写它，且必须位于 RAM（`.bss`）而不是 `.rodata`。
#[repr(align(256))]
pub struct UserData256(pub core::cell::UnsafeCell<[u32; 64]>);

// SAFETY: 这块数据只交给一个任务（`task_create_unprivileged` 的 `data` 参数），由它独占写；
// 调试/自测在特权侧读取时用 `read_volatile`，不存在并发数据竞争。
unsafe impl Sync for UserData256 {}

impl UserData256 {
    /// 构造一块全零的静态数据区（`const`）。
    pub const fn new() -> Self {
        Self(core::cell::UnsafeCell::new([0; 64]))
    }
    /// 数据区起始地址（字节），可直接作为任务的 `param` 传入。
    pub fn as_ptr(&self) -> *mut u8 {
        self.0.get() as *mut u8
    }
    /// 数据区字节数。
    pub const fn bytes(&self) -> usize {
        256
    }
}

impl Default for UserData256 {
    fn default() -> Self {
        Self::new()
    }
}

/// KI-001 / K12 剩余：创建一个以**非特权线程模式**运行的应用任务（ARMv7-M）。
///
/// 与 [`task_create`] 的区别：
///
/// - 入口签名是 `extern "C" fn() -> !`（不经 `app_trampoline`——那个跳板会读内核 TCB，非特权模式读不到；
///   任务要访问自己的数据区，在入口里对 `static` 取地址即可，编译成 PC 相对常量，不碰内核内存）；
/// - 任务的栈必须来自 [`UserStack1024`]（4096 字节对齐、4 KiB），**不占**内核的静态栈池；
/// - 内核在任务启动前装好 MPU **Flash 只读可执行区域**（区域 1，`platform::FLASH_MPU_BASE/BYTES`）；
/// - 每次切入该任务时，`apply_thread_privilege` 把它的栈装进区域 4、把 `data`（若有）装进区域 5
///   （AP=0b011 读写、XN 不可执行）；切出（或切到特权任务）时撤掉区域 4/5；
/// - 除 Flash、自己的栈、自己的数据区之外，**所有内存对它是不可访问的**（PRIVDEFENA 只惠及特权）。
///   它只能用 SVC 系统调用（`arch::armv7m::syscall`）请求内核服务。
///
/// 返回 `false`：槽位用尽、栈不对齐/尺寸不对、或 Flash 区域装不上。
///
/// # 约定
///
/// - 非特权任务**不能**直接调用内核函数（会访问内核静态量 → MemManage）；入口里只做纯计算 /
///   读写自己的数据 / 发 SVC 系统调用；
/// - 入口不返回（`-> !`）；结束时用 `sys::exit` 或由特权任务 [`task_terminate`] 终止。
#[cfg(feature = "arch-armv7m")]
pub fn task_create_unprivileged(
    entry: extern "C" fn() -> !,
    name: &'static str,
    stack: &'static UserStack1024,
    priority: u8,
    data: Option<&'static UserData256>,
) -> bool {
    use crate::arch::armv7m::mpu;
    port::critical(|| {
        // Flash：特权/非特权只读、可执行。
        if !mpu::set_region(
            mpu::USER_FLASH_REGION,
            crate::platform::current::FLASH_MPU_BASE,
            crate::platform::current::FLASH_MPU_BYTES,
            0b110,
            true,
        ) {
            return false;
        }
        let lower = stack.0.lower_bound();
        let upper = stack.0.upper_bound();
        let len = upper - lower;
        // 栈必须是"长度 2 的幂、基址按长度对齐"（UserStack1024 恒满足；手写别的类型则在此拒绝）。
        if len == 0 || !len.is_power_of_two() || lower & (len - 1) != 0 {
            return false;
        }
        if let Some(d) = data {
            let dlen = d.bytes();
            let dlo = d.as_ptr() as usize;
            if !dlen.is_power_of_two() || dlo & (dlen - 1) != 0 {
                return false;
            }
        }
        let Some(slot) = sched::vacant_slot() else {
            return false;
        };
        // 入口直接是任务函数（不经 `app_trampoline`：那个跳板会读内核 TCB，非特权模式读不到）。
        // 任务要访问自己的数据区，就在入口里对 `static` 取地址（编译成 PC 相对常量，不碰内核内存）。
        // 非特权任务走 `prepare_raw`：不经寄存器捕获包装（它会写栈外的 EntryRegs → 被 MPU 拦）。
        let initial = stack.0.prepare_raw(entry);
        let task = Task::new(slot as u16, name, priority, initial.context(), lower, upper);
        task.set_unprivileged(true);
        if let Some(d) = data {
            let lo = d.as_ptr() as usize;
            task.set_data_region(lo, lo + d.bytes());
        }
        sched::register(slot, task)
    })
}


/// 删除**当前任务**（`vTaskDelete(NULL)` 的对应物），永不返回（K5）。
///
/// 内核在一个临界区内完成：
///
/// 1. 代当前任务释放它仍持有的内核互斥锁（已登记进 `sync` 全局表的那些）：有等待者则
///    定向移交给有效优先级最高者并唤醒，无等待者则置空闲，并重算优先级继承；
/// 2. TCB 置为 `Dormant` 并标记**退役**——调度器不再选中它；
/// 3. 请求一次切换：CPU 在下一个异常/陷阱边界交给其它就绪任务，本任务不会恢复执行。
///
/// 它占用的栈池块与任务槽位在下一次 [`task_create`] 时被回收复用（不泄漏）。
///
/// # 约定
///
/// - 只应在任务函数里作为最后一步调用（类型是 `-> !`，任务不会返回）；
/// - 任务代码里局部变量的析构不会运行（Rust 的 `Drop` 在 `-> !` 里被跳过）；需要释放的
///   资源请用内核对象（互斥锁/信号量/队列）。
/// 终止**任意其它任务**（KI-032；FreeRTOS `vTaskDelete(handle)` 的对应物）。
///
/// - `index`：目标任务下标（可用 [`task_find`] 按名字查，或用 [`task_stats`] 的下标）；
/// - 返回 `true` 表示确实终止了一个在役任务；`false` = 下标非法/已退役/不存在；
/// - 目标是**当前任务**时等价于 [`task_delete_self`]（本函数随后不再返回）；
/// - 内核会：把它从所等待对象的等待位图里摘掉（队列/信号量/互斥锁，`kernel::waitreg`）、
///   代它释放持有的内核互斥锁与用户态互斥锁（有等待者则定向移交）、TCB 置 `Dormant` + 退役、
///   清就绪位；其槽位与栈块由后续 [`task_create`] 复用；
/// - 空闲任务受保护：登记过（`start_scheduler` / 自测套件调 `sched::set_idle`）后对它调用返回 `false`、不改状态。
///
/// 被终止的任务不会收到任何通知、也不会运行任何析构代码（与自删除相同）。
pub fn task_terminate(index: usize) -> bool {
    if index == crate::kernel::sched::current_index() {
        task_delete_self();
    }
    crate::kernel::sched::terminate(index)
}

pub fn task_delete_self() -> ! {
    sched::exit_current();
    // ARM：PendSV 是异步挂起的，exit_current 返回后可能还会执行几条指令才被换走。
    // 此时本任务已退役（Dormant、不在就绪位图），永远不会再被调度器选中；这里只是
    // 原地等待切换发生，不访问任何共享状态。RISC-V：request_switch 是同步陷入，不会到这里。
    loop {
        core::hint::spin_loop();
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

/// **仍在役**的任务数（K5）：不含已删除/已退出但槽位尚未被复用的退役任务。
///
/// 与 [`task_count`] 的区别：后者是槽位**高水位**，任务删除后不会下降（槽位仍然存在，
/// 只是可以被复用）；本函数统计其中仍未退役的 TCB 数量。
#[inline]
pub fn live_task_count() -> usize {
    sched::live_task_count()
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
    /// 栈的最低地址（含），单位字节。用于验证栈池块的复用（同一地址 = 同一块栈）。
    pub stack_lower: usize,
    /// 栈底哨兵是否完好（false = 发生过栈溢出式写入）。
    pub stack_guard_ok: bool,
    /// 被换出的次数（粗略活跃度指标，不等于运行时长）。
    pub switches_out: u32,
    /// 是否已退役（已删除/已退出；槽位可以被下一次 `task_create` 复用）。
    pub retired: bool,
    /// 累计 CPU 时间（K11，单位 tick）：该任务被节拍中断抓到"正在运行"的拍数。
    ///
    /// 是 CPU 时间不是墙钟时间（阻塞/就绪等待不计）。分辨率 1 tick；`cpu_ticks / elapsed_ticks`
    /// 就是粗略的 CPU 占用率。新任务从 0 开始。
    pub cpu_ticks: u32,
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
        stack_lower: t.stack_lower(),
        stack_guard_ok: t.stack_guard_intact(),
        switches_out: t.switches_out(),
        retired: t.is_retired(),
        cpu_ticks: t.cpu_ticks(),
    })
}

/// 任务 `index` 的累计 CPU 时间（K11，单位 tick）；下标越界返回 `None`。
///
/// 与 [`TaskStats::cpu_ticks`] 同源，供只需要 CPU 占用、不想扫描栈水位的调用者使用（O(1)）。
pub fn cpu_ticks(index: usize) -> Option<u32> {
    sched::task_at(index).map(|t| t.cpu_ticks())
}

// ---------------------------------------------------------------------------
// M1-5：运行期栈阈值告警
// ---------------------------------------------------------------------------

/// 栈使用率告警阈值（百分比）。超过它的任务会被 [`stack_alarms`] 报出来。
///
/// 90% 是「余量已经不够一次最坏中断嵌套」的经验阈值（M1-5 任务书要求「栈边界可检测」）。
pub const STACK_ALARM_PERCENT: u32 = 90;
/// 一次最多报告多少个告警任务（避免调用方需要堆）。
pub const MAX_STACK_ALARMS: usize = 8;

/// 栈告警报告：`(任务数, 告警数)` + 每个告警任务的 `(名字, 已用字, 容量字)`。
///
/// 运行期用法（例如 1 Hz 的健康检查任务）：
///
/// ```ignore
/// let mut entries: [(&'static str, usize, usize); MAX_STACK_ALARMS] =
///     [("-", 0, 0); MAX_STACK_ALARMS];
/// let (tasks, alarms) = tasks::stack_alarms(&mut entries);
/// if alarms > 0 { /* 上报/降级/触发安全动作 */ }
/// ```
///
/// 返回 `(统计的存活任务数, 告警任务数)`；告警数可能大于写入 `entries` 的条数
/// （`entries` 只装前 [`MAX_STACK_ALARMS`] 个）。扫描栈水位是 O(栈字数)，不要放在高频循环里。
pub fn stack_alarms(entries: &mut [(&'static str, usize, usize)]) -> (usize, usize) {
    let n = sched::task_count();
    let mut tasks = 0usize;
    let mut alarms = 0usize;
    for i in 0..n {
        let Some(t) = sched::task_at(i) else { continue };
        if t.is_retired() {
            continue;
        }
        let cap = t.stack_capacity_words();
        if cap == 0 {
            continue;
        }
        tasks += 1;
        let used = t.stack_high_water_words();
        let percent = (used as u32 * 100) / cap as u32;
        if percent >= STACK_ALARM_PERCENT {
            if alarms < entries.len() {
                entries[alarms] = (t.name(), used, cap);
            }
            alarms += 1;
        }
    }
    (tasks, alarms)
}

/// K12（ARM）：为任务 `index` 打开**每任务栈底护栏**：它运行期间 MPU 区域 0 指向
/// `[栈底向下对齐 32 字节 - 32, 对齐点)` 的"任何特权级都不可访问"区域，栈一旦向下越界写就会
/// 触发 MemManage；任务切出后区域 0 被撤掉。返回 `false` 表示下标越界。RISC-V 端口为无操作
/// （PMP 按任务区域未实现）。只应在任务创建后、首次运行前调用（槽位复用后需重新调用）。
#[inline]
pub fn task_enable_stack_guard(index: usize) -> bool {
    sched::set_guarded(index, true)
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

// ---------------------------------------------------------------------------
// K7：任务通知 / 轻量事件（`xTaskNotifyGive` / `xTaskNotifyWait` 对应物）
// ---------------------------------------------------------------------------

/// 给任务 `index` 的通知计数加一（`vTaskNotifyGive` 的对应物，K7）。
///
/// 通知是**直接投递到一个任务**的 32 位字，不需要先创建信号量对象：适合"中断/高优先级
/// 任务叫我干活"这类一对一场景。若对方正阻塞在 [`notify_take`] 上，会被唤醒并按优先级
/// 规则决定是否立即抢占当前任务。返回 `false` 表示下标非法或该任务已退出。
#[inline]
pub fn notify_give(index: usize) -> bool {
    sched::notify_give(index)
}

/// 给任务 `index` 的通知值按位或 `bits`（`xTaskNotify(eSetBits)` 的对应物，K7）。返回 `bool` 同上。
#[inline]
pub fn notify_bits(index: usize, bits: u32) -> bool {
    sched::notify_bits(index, bits)
}

/// 把任务 `index` 的通知值直接写成 `value`（`xTaskNotify(eSetValue)` 的对应物，K7）。
#[inline]
pub fn notify_set(index: usize, value: u32) -> bool {
    sched::notify_set(index, value)
}

/// 计数型等待（`ulTaskNotifyTake` 的对应物，K7）。语义见 [`kernel::sched::notify_take`]。
#[inline]
pub fn notify_take(clear_on_exit: bool, timeout: Timeout) -> Result<u32, WaitError> {
    sched::notify_take(clear_on_exit, timeout)
}

/// 位掩码等待（`xTaskNotifyWait` 的对应物，K7）。语义见 [`kernel::sched::notify_wait_bits`]。
#[inline]
pub fn notify_wait_bits(clear_mask: u32, wait_mask: u32, timeout: Timeout) -> Result<u32, WaitError> {
    sched::notify_wait_bits(clear_mask, wait_mask, timeout)
}

/// 读任务 `index` 当前的通知值（诊断用；不消费）。`None` = 下标非法或已退出。
#[inline]
pub fn notify_value(index: usize) -> Option<u32> {
    sched::notify_value(index)
}

/// 当前任务的通知值（诊断用；不消费）。
#[inline]
pub fn self_notify_value() -> u32 {
    sched::current_task().map(|t| t.notify_value()).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// K6：软件定时器守护任务（`Timer Service Task` 对应物）
// ---------------------------------------------------------------------------

pub use crate::kernel::timer::{Timer, TimerCallback};

/// 守护任务的名字（`tasks::task_find("timer_svc")` 可以找到它）。
pub const TIMER_SERVICE_NAME: &str = "timer_svc";

/// 启动软件定时器的**守护任务**（K6）：之后每个到点的 [`Timer`] 回调都在这个任务的上下文里执行。
///
/// 需要先调用它（一次即可）再 `Timer::start`，否则到点只会记账（`fires()` 增长）而没人派发回调。
/// `priority` 建议取"高于普通业务任务、低于硬实时任务"的中间值；`stack_words` 是它自己的栈
/// （回调在它的栈上运行，要为最重的回调留余量）。返回 `false` 表示已启动过、或栈/栈池/任务表不足。
///
/// 回调里可以调用阻塞 API（它在任务上下文）；但**不要**在回调里停止/删除守护任务自己。
pub fn timer_service_start(priority: u8, stack_words: usize) -> bool {
    if crate::kernel::timer::service_index().is_some() {
        return false;
    }
    crate::kernel::timer::clear_service_stop();
    let ok = task_create(
        timer_service_entry,
        TIMER_SERVICE_NAME,
        stack_words,
        core::ptr::null_mut(),
        priority,
    );
    if ok {
        if let Some(idx) = task_find(TIMER_SERVICE_NAME) {
            crate::kernel::timer::set_service(Some(idx));
            return true;
        }
    }
    false
}

/// 请求守护任务退出（派发完当前一批到期回调后自行 `task_delete_self`）。返回是否已发出请求。
pub fn timer_service_stop() -> bool {
    let Some(idx) = crate::kernel::timer::service_index() else {
        return false;
    };
    crate::kernel::timer::request_service_stop();
    sched::notify_give(idx)
}

/// 守护任务入口：永久等待任务通知（K7），每次醒来派发一整批到点回调（K6）。
extern "C" fn timer_service_entry(_param: *mut u8) -> ! {
    loop {
        // 无限等待通知：节拍里 `timer::on_tick` 到点时会 `notify_give` 本任务。
        let _ = sched::notify_take(true, Timeout::Forever);
        let _ = crate::kernel::timer::dispatch_due();
        if crate::kernel::timer::service_stop_requested() && crate::kernel::timer::due_mask() == 0 {
            // 退出：先注销自己，再自删除（K5 回收槽位与栈块）。
            crate::kernel::timer::set_service(None);
            crate::kernel::timer::clear_service_stop();
            task_delete_self()
        }
    }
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
        // 记下空闲任务下标：`task_terminate` 会拒绝终止它（KI-032 的边界护栏）。
        sched::set_idle(idle_index);
    }
    crate::runtime::start_scheduler()
}
