//! 任务的账本：任务控制块（TCB）。
//!
//! # 本模块只做"记账"，不碰任何硬件
//!
//! 一个任务在运行期需要被记住的信息分两类：
//!
//! | 类别 | 例子 | 属于哪一层 |
//! | --- | --- | --- |
//! | **与 CPU 无关的身份/状态** | 任务号、名字、优先级、状态、等待原因、截止 tick、栈范围 | 内核（本文件） |
//! | **与 CPU 强相关的上下文** | 栈指针指向的异常帧 / 陷阱帧、保存的寄存器 | 架构层 |
//!
//! 本模块只负责第一类。第二类被压缩成一个不透明的整数（[`Task::context`]）：
//! 内核只知道"这是某个上下文句柄"，不知道它后面是 Cortex-M 的 16 字异常帧，
//! 还是 RISC-V 的 34 字陷阱帧。切换时把这个句柄原样交回架构层。
//!
//! # 为什么是静态分配
//!
//! 任务栈与 TCB 都是 `static`，在编译期确定地址：没有分配器就没有碎片、没有
//! 分配失败路径、没有"创建到一半失败"的回滚。槽位数是调度器的策略参数
//! （[`crate::kernel::sched::MAX_TASKS`]），不是本模块的实现细节。
//!
//! # 为什么状态字段用原子量
//!
//! TCB 会被两类执行流同时看到：任务自身（读状态、读结果）与中断/异常上下文
//! （节拍中断改状态、切换时写上下文句柄）。32 位对齐的原子量在单核上是单指令，
//! 读写不撕裂；**多字段之间的一致性**则由调度器的临界区（[`crate::kernel::port::critical`]）
//! 保证，而不是靠单个原子字段。
//!
//! # 分层约束
//!
//! 本文件不允许出现任何架构专有标识符（见 [`crate::kernel`] 的模块文档）。
//! 任务栈的地址范围由架构层在准备初始上下文时报上来。

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering};

/// 任务标识。`u16` 对静态任务表足够，上层只把它当作不透明编号。
pub type TaskId = u16;

/// 任务的运行状态。
///
/// ```text
/// Dormant ──(首次被调度)──▶ Running ──(被更高优先级抢占)──▶ Ready ──▶ Running
///                              │  ▲
///                  block()     │  │ wake()/超时
///                              ▼  │
///                            Blocked
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskState {
    /// 已创建，尚未参与调度。
    Dormant,
    /// 在就绪位图中，等待 CPU。（注意：正在运行的任务**不在**就绪位图里。）
    Ready,
    /// 正在 CPU 上运行。全系统任一时刻至多一个。
    Running,
    /// 正在等待某个事件（延时到期、队列可读/可写等），可能带超时。
    Blocked,
}

impl TaskState {
    const fn to_u8(self) -> u8 {
        match self {
            TaskState::Dormant => 0,
            TaskState::Ready => 1,
            TaskState::Running => 2,
            TaskState::Blocked => 3,
        }
    }

    /// 未知值返回 `None`，让诊断路径可以退化成 `?` 而不是 panic。
    const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(TaskState::Dormant),
            1 => Some(TaskState::Ready),
            2 => Some(TaskState::Running),
            3 => Some(TaskState::Blocked),
            _ => None,
        }
    }
}

/// 任务阻塞的原因。决定"谁有资格把它唤醒"。
///
/// - [`WaitKind::Delay`] 只由节拍超时唤醒；
/// - [`WaitKind::Send`] / [`WaitKind::Receive`] 归某个队列管，队列可主动唤醒；
/// - [`WaitKind::Mutex`] 归互斥锁管：由持有者在解锁时**定向移交**并唤醒；等待期间
///   调度器会把持有者的有效优先级提升到等待者的水平（优先级继承，见 `sched::recompute_effective_priorities`）；
/// - [`WaitKind::Notification`] 归计数信号量管：由 `give`/`try_give` 唤醒；
/// - [`WaitKind::None`] 仅用于不阻塞的状态（Ready/Running/Dormant）。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaitKind {
    /// 不在等待。
    None,
    /// 纯延时（`delay`），没有外部事件能唤醒它。
    Delay,
    /// 等待队列出现空位。
    Send,
    /// 等待队列出现消息。
    Receive,
    /// 等待互斥锁（带优先级继承；无超时）。
    Mutex,
    /// 等待计数信号量（`Semaphore::take`）。
    Notification,
    /// 等待事件组（`Event::wait`，M3-2）。
    Event,
}

impl WaitKind {
    const fn to_u8(self) -> u8 {
        match self {
            WaitKind::None => 0,
            WaitKind::Delay => 1,
            WaitKind::Send => 2,
            WaitKind::Receive => 3,
            WaitKind::Mutex => 4,
            WaitKind::Notification => 5,
            WaitKind::Event => 6,
        }
    }

    const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(WaitKind::None),
            1 => Some(WaitKind::Delay),
            2 => Some(WaitKind::Send),
            3 => Some(WaitKind::Receive),
            4 => Some(WaitKind::Mutex),
            5 => Some(WaitKind::Notification),
            6 => Some(WaitKind::Event),
            _ => None,
        }
    }
}

/// 被唤醒的原因。阻塞 API 恢复执行后读取它来区分"事件到了"与"超时了"。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WakeReason {
    /// 还没被唤醒过（或已被读取并清零）。
    None,
    /// 被事件唤醒（队列有数据/空位、显式 wake）。
    Event,
    /// 等待超时。
    Timeout,
}

impl WakeReason {
    const fn to_u8(self) -> u8 {
        match self {
            WakeReason::None => 0,
            WakeReason::Event => 1,
            WakeReason::Timeout => 2,
        }
    }

    const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(WakeReason::None),
            1 => Some(WakeReason::Event),
            2 => Some(WakeReason::Timeout),
            _ => None,
        }
    }
}

/// 每个任务默认的时间片长度（单位：tick）。
///
/// 只在**同优先级**任务之间生效：时间片耗尽不会让低优先级任务抢占高优先级任务。
/// 取 2 的理由：足够小，让轮转在 200 Hz 的 QEMU 上也很快可观测；又大于 1，能
/// 证明"时间片是 N 个 tick"而不是"每 tick 无条件切换"（M4 的行为）。
pub const DEFAULT_TIME_SLICE: u32 = 2;

/// 任务栈底哨兵字（栈溢出的运行时检测）：架构端口在 `TaskStack::prepare` 时把栈的
/// **最低一个字**写成这个值，任务正常使用栈不会碰它；一旦它被改写，说明栈已经向下
/// 溢出到了边界。`Task::stack_guard_intact` 与 `sched::on_context_saved` 在每次任务
/// 被换出时检查它（K3），被破坏就 `fail_fast`。
///
/// 两种架构端口（Cortex-M / RISC-V）共用这一个值，保证内核层可以架构无关地检查。
pub const STACK_GUARD_WORD: u32 = 0xDEAD_BEEF;

/// 任务栈的填充图案（K11 栈高水位统计）：架构端口 `TaskStack::prepare` 把 `[1..]` 除外的
/// 可用栈区全部填成这个值（`[0]` 是栈底哨兵 [`STACK_GUARD_WORD`]）。任务运行会把用过的
/// 字改写成别的值，所以从栈底向上数"第一个不再是图案的字"即可得到历史峰值。
///
/// 与哨兵值必须**不同**（否则"从没写过"与"写成了溢出"无法区分）。
pub const STACK_PATTERN_WORD: u32 = 0xC0FF_EE00;

/// 任务控制块。
///
/// 所有可变字段都是原子量；多字段一致更新由调度器在临界区内完成。
pub struct Task {
    /// 任务编号，由创建者分配，全系统唯一。
    id: TaskId,
    /// 任务名，仅用于调试输出。
    name: &'static str,
    /// **基础**优先级：数值越大优先级越高。创建时由创建者指定；之后可由调度器在
    /// 临界区内通过 [`Task::set_priority`] 在运行时修改（`vTaskPrioritySet` 语义）。
    /// 调度器实际比较的是 [`Task::effective_priority`]（可能因优先级继承而临时更高）。
    priority: AtomicU8,
    /// 每个调度周期重新装填的时间片长度（tick）。
    base_slice: u32,
    /// 任务栈的最低地址（含），单位字节。
    stack_lower: usize,
    /// 任务栈的最高地址（不含），单位字节。
    stack_upper: usize,
    /// 不透明上下文句柄：架构层产生，内核只保存、不解释。
    context: AtomicUsize,
    /// 当前状态，见 [`TaskState`]。
    state: AtomicU8,
    /// 当前等待原因，见 [`WaitKind`]。
    wait_kind: AtomicU8,
    /// 绝对截止 tick；0 表示没有超时（无限等待）。
    ///
    /// 回绕安全的比较由调度器完成（`now.wrapping_sub(deadline) < 2^31`）。
    wake_tick: AtomicU32,
    /// 被唤醒的原因，由阻塞 API 读取后清零。
    wake_reason: AtomicU8,
    /// 等待的对象（队列/信号量/互斥锁地址）。只用于诊断；真正的唤醒由对象在自己的
    /// 临界区内从等待位图里选人，不会反向解引用这个地址。
    wait_obj: AtomicUsize,
    /// 当 [`WaitKind::Mutex`] 时：所等待互斥锁的当前持有者任务下标（否则 `usize::MAX`）。
    ///
    /// 优先级继承的重算只需要这个字段：扫描所有 `Blocked + Mutex` 的任务，把它们的
    /// 有效优先级传播给各自 `wait_owner`，迭代至不动点。因此重算逻辑留在调度器里，
    /// 不需要让调度器了解互斥锁对象的内部结构。
    wait_owner: AtomicUsize,
    /// **有效**优先级 = `max(基础优先级, 因优先级继承得到的提升)`。调度器所有比较
    /// 都使用它。未持有被争用锁时等于基础优先级。只由调度器在临界区内修改。
    effective_priority: AtomicU8,
    /// 当前时间片还剩多少 tick。
    slice: AtomicU32,
    /// 是否以**非特权**线程模式运行（`true` = 用户态任务，只能经系统调用进内核）。
    ///
    /// 默认 `false`：现有内核任务全部保持特权级，行为不变。由创建者在任务首次
    /// 被调度之前用 [`Task::set_unprivileged`] 设置；架构端口在每次切入该任务时
    /// 据此设置 `CONTROL.nPRIV`（ARM）或将来使用 U 模式（RISC-V，尚未实现）。
    unprivileged: AtomicBool,
    /// KI-001（K12 剩余）：本任务的**私有数据区** `[lower, upper)`（单位字节）。
    ///
    /// 只有非特权任务需要它：ARM 端口在切入该任务时把 MPU 的一个区域编程为这段内存
    /// （读写、不可执行），切出时撤掉。特权任务为 `(0, 0)`（不使用，行为不变）。
    /// 内核只保存这两个数字，**不解释**地址的含义（与 `context` 同样是不透明句柄）。
    data_lower: AtomicUsize,
    data_upper: AtomicUsize,
    /// 应用任务的入口地址与参数（仅 `tasks::task_create` 创建的任务使用；由核内
    /// `app_trampoline` 在任务启动时读出并调用 `entry(param)`）。默认 0（未设置）。
    app_entry: AtomicUsize,
    app_param: AtomicUsize,
    /// 该任务被**换出**的次数（K11 运行时统计；只在 `sched::on_context_saved` 里自增）。
    switches_out: AtomicU32,
    /// K12：该任务运行时是否启用**每任务栈底护栏**（由架构端口在切入时按此编程 MPU 区域）。
    /// 默认 `false`（不改变既有行为）；由 `tasks::task_enable_stack_guard`/`sched::set_guarded` 打开。
    stack_guarded: AtomicBool,
    /// 该任务是否已经**退役**（K5 任务删除）。
    ///
    /// `true` 表示这个 TCB 还占着槽位，但它描述的任务已经终止：状态为 `Dormant`、不在
    /// 就绪位图里、调度器永远不会再选中它。退役的槽位是"可回收"的：下一次任务创建可以
    /// 用 [`TaskTable::replace_at`] 就地把新 TCB 写进这里（见 [`TaskSlot::replace`] 的
    /// 内存序约定）。
    retired: AtomicBool,
    /// 该任务被节拍中断"抓到正在运行"的累计次数（K11：每任务 CPU 时间占用，单位 tick）。
    ///
    /// 归账点只在 `sched::on_tick`：每一拍把 1 tick 记给当时**正在运行**的那个任务
    /// （`state == Running`）。因此它是"CPU 时间"而不是"墙钟时间"：阻塞/就绪等待的时间
    /// 不计入。分辨率是 1 tick（QEMU 200 Hz → 5 ms；H743 1 kHz → 1 ms）。
    cpu_ticks: AtomicU32,
    /// **任务通知值**（K7）：`vTaskNotifyGive` / `xTaskNotify` 投递到该任务的一个 32 位字。
    /// 计数型语义（`notify_give`/`notify_take`）把它当计数器，位掩码语义（`notify_bits`/
    /// `notify_wait_bits`）把它当位图；两种语义共用同一个字，由使用者自行选择其一。
    /// 只有本任务自己等待时消费它；投递方可来自任何任务或中断。
    notify_value: AtomicU32,
    /// **外部资源令牌**：内核不理解它的含义，只保管与交出。门面层用它记录"这个任务占了
    /// 哪一块静态栈池"（K5 栈池回收：任务退役后，下一次创建据此归还那一块）。
    /// 默认 [`NO_TOKEN`]。
    external_token: AtomicUsize,
}

/// 外部资源令牌的"无"值。
pub const NO_TOKEN: usize = usize::MAX;

impl Task {
    /// 创建一个处于 [`TaskState::Dormant`] 的任务。
    ///
    /// # 参数
    ///
    /// - `id`：任务号，调用者负责唯一性；
    /// - `name`：调试用名字；
    /// - `priority`：固定优先级，越大越高（建议把最高可用值留给空闲任务为 0）；
    /// - `context`：架构层给出的不透明上下文句柄；
    /// - `stack_lower` / `stack_upper`：任务栈地址范围 `[lower, upper)`。
    ///
    /// # 调试断言
    ///
    /// 上下文必须落在栈范围内、范围非空。这些值由静态内存布局决定，运行期不会
    /// 变化，检查只对开发期写错常量/传错参数有用。
    pub fn new(
        id: TaskId,
        name: &'static str,
        priority: u8,
        context: usize,
        stack_lower: usize,
        stack_upper: usize,
    ) -> Self {
        debug_assert!(stack_upper > stack_lower, "{}", crate::text::ASSERT_STACK_RANGE_EMPTY);
        debug_assert!(
            context >= stack_lower && context <= stack_upper,
            "{}",
            crate::text::ASSERT_CONTEXT_OUT_OF_STACK
        );

        Self {
            id,
            name,
            priority: AtomicU8::new(priority),
            base_slice: DEFAULT_TIME_SLICE,
            stack_lower,
            stack_upper,
            context: AtomicUsize::new(context),
            state: AtomicU8::new(TaskState::Dormant.to_u8()),
            wait_kind: AtomicU8::new(WaitKind::None.to_u8()),
            wake_tick: AtomicU32::new(0),
            wake_reason: AtomicU8::new(WakeReason::None.to_u8()),
            wait_obj: AtomicUsize::new(0),
            wait_owner: AtomicUsize::new(usize::MAX),
            effective_priority: AtomicU8::new(priority),
            slice: AtomicU32::new(DEFAULT_TIME_SLICE),
            unprivileged: AtomicBool::new(false),
            data_lower: AtomicUsize::new(0),
            data_upper: AtomicUsize::new(0),
            app_entry: AtomicUsize::new(0),
            app_param: AtomicUsize::new(0),
            switches_out: AtomicU32::new(0),
            stack_guarded: AtomicBool::new(false),
            retired: AtomicBool::new(false),
            cpu_ticks: AtomicU32::new(0),
            notify_value: AtomicU32::new(0),
            external_token: AtomicUsize::new(NO_TOKEN),
        }
    }

    /// 覆盖默认时间片长度（仅在任务启动前调用有意义）。
    pub fn with_time_slice(mut self, ticks: u32) -> Self {
        self.base_slice = if ticks == 0 { 1 } else { ticks };
        self.slice.store(self.base_slice, Ordering::Relaxed);
        self
    }

    /// 任务号。
    #[inline]
    pub fn id(&self) -> TaskId {
        self.id
    }

    /// 任务名（调试用）。
    #[inline]
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// **基础**优先级（越大越高）。用于显示与继承重算的基准。
    ///
    /// 默认在创建时确定；运行时可用 [`Task::set_priority`] 修改（只应由调度器调用）。
    #[inline]
    pub fn priority(&self) -> u8 {
        self.priority.load(Ordering::Relaxed)
    }

    /// 修改基础优先级。**只应由调度器在临界区内调用**（见 `sched::set_priority`：
    /// 它同时负责重算有效优先级、必要时请求一次重调度）；修改后必须重算有效优先级。
    #[inline]
    pub fn set_priority(&self, value: u8) {
        self.priority.store(value, Ordering::Relaxed);
    }

    /// **有效**优先级：调度器实际比较的值（基础优先级经优先级继承提升后的结果）。
    #[inline]
    pub fn effective_priority(&self) -> u8 {
        self.effective_priority.load(Ordering::Relaxed)
    }

    /// 设置有效优先级。**只应由调度器在临界区内调用**（`recompute_effective_priorities`
    /// 或任务创建阶段）；其他模块请通过互斥锁 API 间接影响它。
    #[inline]
    pub fn set_effective_priority(&self, value: u8) {
        self.effective_priority.store(value, Ordering::Relaxed);
    }

    /// 设置应用任务的入口与参数（供 `tasks::task_create` 使用）。
    #[inline]
    pub fn set_app_entry(&self, entry: usize, param: usize) {
        self.app_param.store(param, Ordering::Release);
        self.app_entry.store(entry, Ordering::Release);
    }

    /// 应用任务入口地址（0 表示未设置）。
    #[inline]
    pub fn app_entry(&self) -> usize {
        self.app_entry.load(Ordering::Acquire)
    }

    /// 应用任务参数。
    #[inline]
    pub fn app_param(&self) -> usize {
        self.app_param.load(Ordering::Acquire)
    }

    /// 该任务是否以非特权线程模式运行。
    #[inline]
    pub fn unprivileged(&self) -> bool {
        self.unprivileged.load(Ordering::Acquire)
    }

    /// KI-001：登记本任务的私有数据区 `[lower, upper)`（字节）。`(0, 0)` = 无私有数据区。
    ///
    /// 只在任务首次被调度之前设置；架构端口在切入/切出时按它装/撤 MPU 区域。
    #[inline]
    pub fn set_data_region(&self, lower: usize, upper: usize) {
        // 用 Relaxed 即可：设置有发生在"任务首次被调度"之前的顺序关系。
        self.data_lower.store(lower, Ordering::Relaxed);
        self.data_upper.store(upper, Ordering::Relaxed);
    }

    /// KI-001：本任务的私有数据区（`None` = 无）。返回内核只做**数值**搬运，不解释地址。
    #[inline]
    pub fn data_region(&self) -> Option<(usize, usize)> {
        let lower = self.data_lower.load(Ordering::Relaxed);
        let upper = self.data_upper.load(Ordering::Relaxed);
        if upper > lower && lower != 0 {
            Some((lower, upper))
        } else {
            None
        }
    }

    /// 设置该任务的特权级属性（`true` = 非特权）。只应在任务首次运行之前设置。
    #[inline]
    pub fn set_unprivileged(&self, value: bool) {
        self.unprivileged.store(value, Ordering::Release);
    }

    /// 不透明上下文句柄。**内核不要解释这个值。**
    #[inline]
    pub fn context(&self) -> usize {
        self.context.load(Ordering::Relaxed)
    }

    /// 更新上下文句柄。只应由调度器在保存上下文时调用。
    #[inline]
    pub fn set_context(&self, context: usize) {
        self.context.store(context, Ordering::Relaxed);
    }

    /// 栈的最低地址（含），单位字节。
    #[inline]
    pub fn stack_lower(&self) -> usize {
        self.stack_lower
    }

    /// 栈的最高地址（不含），单位字节。
    #[inline]
    pub fn stack_upper(&self) -> usize {
        self.stack_upper
    }

    /// 栈容量，单位字节。
    #[inline]
    pub fn stack_size(&self) -> usize {
        self.stack_upper - self.stack_lower
    }

    /// 该任务被换出的次数（K11 运行时统计）：每次 `sched::on_context_saved` 保存它的
    /// 上下文时加一。可用于粗略比较任务活跃度（不等于"运行时长"）。
    #[inline]
    pub fn switches_out(&self) -> u32 {
        self.switches_out.load(Ordering::Relaxed)
    }

    /// 记一次换出（只应由调度器在临界区内调用）。
    #[inline]
    pub fn bump_switches_out(&self) {
        // RT-02.4：只有 `sched::on_context_saved`（在临界区内、且同一时刻只有一个任务被换出）
        // 写这个计数器，因此普通 load/store 就够 —— 每次切换省掉一条 `ldrex/strex`。
        // 读者（诊断/自测）只会看到"换出前或换出后"的完整 32 位值。
        let v = self.switches_out.load(Ordering::Relaxed);
        self.switches_out.store(v.wrapping_add(1), Ordering::Relaxed);
    }

    /// 该任务是否启用了每任务栈底护栏（K12）。
    #[inline]
    pub fn stack_guarded(&self) -> bool {
        self.stack_guarded.load(Ordering::Acquire)
    }

    /// 打开/关闭该任务的栈底护栏（只应由调度器在任务创建阶段调用）。
    #[inline]
    pub fn set_stack_guarded(&self, value: bool) {
        self.stack_guarded.store(value, Ordering::Release);
    }

    /// 该任务是否已退役（已删除、等待槽位被复用）。
    #[inline]
    pub fn is_retired(&self) -> bool {
        self.retired.load(Ordering::Acquire)
    }

    /// 标记退役。**只应由调度器在临界区内、任务已经不会再被调度时调用**（K5：任务
    /// 删除 / 退出）。退役是单向的：同一个 TCB 不会被"复活"，复用的是它占的槽位——
    /// 由 `TaskTable::replace_at` 写入一张全新的 TCB。
    #[inline]
    pub fn mark_retired(&self) {
        self.retired.store(true, Ordering::Release);
    }

    /// 累计 CPU 时间（tick，K11）：被节拍中断抓到"正在运行"的次数。
    #[inline]
    pub fn cpu_ticks(&self) -> u32 {
        self.cpu_ticks.load(Ordering::Relaxed)
    }

    /// 记 1 tick 的 CPU 时间（只应由调度器在节拍记账里调用）。
    #[inline]
    pub fn bump_cpu_ticks(&self) {
        // RT-02.4：只有节拍 ISR（`sched::on_tick`）写这个计数器，所以不需要原子读改写：
        // 普通 load/store 就够（32 位对齐，读者只会看到旧值或新值）。
        let c = self.cpu_ticks.load(Ordering::Relaxed);
        self.cpu_ticks.store(c.wrapping_add(1), Ordering::Relaxed);
    }

    /// 当前任务通知值（K7）。
    #[inline]
    pub fn notify_value(&self) -> u32 {
        self.notify_value.load(Ordering::Acquire)
    }

    /// 直接写入通知值（K7；计数型/位型通用底层操作，只应由调度器在临界区内调用）。
    #[inline]
    pub fn notify_store(&self, value: u32) {
        self.notify_value.store(value, Ordering::Release);
    }

    /// 按位或进通知值（K7 `eSetBits`），返回写入前的旧值。
    #[inline]
    pub fn notify_or(&self, bits: u32) -> u32 {
        self.notify_value.fetch_or(bits, Ordering::AcqRel)
    }

    /// 通知值加一（饱和到 `u32::MAX`，K7 `vTaskNotifyGive`）。
    #[inline]
    pub fn notify_increment(&self) {
        let mut cur = self.notify_value.load(Ordering::Relaxed);
        loop {
            let next = cur.saturating_add(1);
            match self.notify_value.compare_exchange_weak(
                cur,
                next,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return,
                Err(v) => cur = v,
            }
        }
    }

    /// 读外部资源令牌（见 [`Task::external_token`]）。
    #[inline]
    pub fn external_token(&self) -> usize {
        self.external_token.load(Ordering::Relaxed)
    }

    /// 写外部资源令牌；[`NO_TOKEN`] 表示没有。
    #[inline]
    pub fn set_external_token(&self, token: usize) {
        self.external_token.store(token, Ordering::Release);
    }

    /// 栈的历史峰值使用量（字，不含栈底哨兵字）。实现：从栈底第二个字向上做 **volatile 读**，
    /// 找到第一个不再是填充图案 [`STACK_PATTERN_WORD`] 的字；它到栈顶的距离就是曾被写过的字数。
    /// 返回 0 表示整块栈从未被写过（任务还没运行过）。O(N)，N = 栈字数，适合诊断 API，不适合中断里高频调用。
    ///
    /// 注意：这是"历史最深处"的近似——任务把某处写回成图案值（罕见）会少算；任务尚未启动时
    /// 整块是图案 → 返回 0。与架构端口 `TaskStack::high_water_words` 的语义一致。
    pub fn stack_high_water_words(&self) -> usize {
        let words = self.stack_size() / core::mem::size_of::<u32>();
        if words <= 1 {
            return 0;
        }
        let base = self.stack_lower as *const u32;
        let mut i = 1usize;
        // SAFETY: 栈范围 [stack_lower, stack_upper) 由创建者保证有效；这里只做 volatile 读。
        while i < words && unsafe { base.add(i).read_volatile() } == STACK_PATTERN_WORD {
            i += 1;
        }
        if i == words { 0 } else { words - i }
    }

    /// 栈容量（字）。
    #[inline]
    pub fn stack_capacity_words(&self) -> usize {
        self.stack_size() / core::mem::size_of::<u32>()
    }

    /// 栈底哨兵是否仍完好（K3 运行时栈溢出检测）。
    ///
    /// 读 `stack_lower` 处的一个字（架构端口 `TaskStack::prepare` 写入的
    /// [`STACK_GUARD_WORD`]）并比较。用 volatile 读避免编译器把它当成"没变"而优化掉。
    /// 只读一个字，可在上下文保存路径上调用。栈从未初始化（Dormant 且未 prepare 过）
    /// 时该字为 0 ≠ 哨兵 → 返回 `false`，所以只应对**已经运行过**的任务调用。
    #[inline]
    pub fn stack_guard_intact(&self) -> bool {
        // SAFETY: `stack_lower` 是本任务静态栈的最低字，由创建者保证有效且 4 字节对齐。
        unsafe { (self.stack_lower as *const u32).read_volatile() == STACK_GUARD_WORD }
    }

    /// 当前状态。未知字节返回 `None`。
    #[inline]
    pub fn state(&self) -> Option<TaskState> {
        TaskState::from_u8(self.state.load(Ordering::Acquire))
    }

    /// 当前等待原因。未知字节返回 `None`。
    #[inline]
    pub fn wait_kind(&self) -> Option<WaitKind> {
        WaitKind::from_u8(self.wait_kind.load(Ordering::Relaxed))
    }

    /// 截止 tick（0 = 无超时）。
    #[inline]
    pub fn wake_tick(&self) -> u32 {
        self.wake_tick.load(Ordering::Relaxed)
    }

    /// 等待对象的诊断地址。
    #[inline]
    pub fn wait_obj(&self) -> usize {
        self.wait_obj.load(Ordering::Relaxed)
    }

    /// 等待互斥锁时记录持有者下标；`usize::MAX` 表示不是互斥锁等待。
    #[inline]
    pub fn wait_owner(&self) -> usize {
        self.wait_owner.load(Ordering::Relaxed)
    }

    /// 设置所等待互斥锁的持有者（仅由同步模块在阻塞前调用）。
    #[inline]
    pub fn set_wait_owner(&self, owner: usize) {
        self.wait_owner.store(owner, Ordering::Relaxed);
    }

    /// 标记为就绪（只改状态字段；就绪位图由调度器维护）。
    #[inline]
    pub fn mark_ready(&self) {
        self.state.store(TaskState::Ready.to_u8(), Ordering::Release);
    }

    /// 标记为正在运行。
    #[inline]
    pub fn mark_running(&self) {
        self.state.store(TaskState::Running.to_u8(), Ordering::Release);
    }

    /// 标记为阻塞。等待原因/截止时间由 [`Task::set_wait`] 先行写入。
    #[inline]
    pub fn mark_blocked(&self) {
        self.state.store(TaskState::Blocked.to_u8(), Ordering::Release);
    }

    /// 标记为休眠且清除等待信息（用于初始注册）。
    #[inline]
    pub fn mark_dormant(&self) {
        self.state.store(TaskState::Dormant.to_u8(), Ordering::Release);
    }

    /// 写入等待信息：原因、绝对截止 tick（0 = 无限）、对象地址。
    ///
    /// 只改字段，不改状态 —— 状态与就绪位图的一致性由调度器在临界区内保证。
    #[inline]
    pub fn set_wait(&self, kind: WaitKind, deadline: u32, obj: usize) {
        self.wait_kind.store(kind.to_u8(), Ordering::Relaxed);
        self.wake_tick.store(deadline, Ordering::Relaxed);
        self.wait_obj.store(obj, Ordering::Relaxed);
        self.wake_reason.store(WakeReason::None.to_u8(), Ordering::Relaxed);
    }

    /// 清除等待信息（唤醒时调用）。
    #[inline]
    pub fn clear_wait(&self) {
        self.wait_kind.store(WaitKind::None.to_u8(), Ordering::Relaxed);
        self.wake_tick.store(0, Ordering::Relaxed);
        self.wait_obj.store(0, Ordering::Relaxed);
        self.wait_owner.store(usize::MAX, Ordering::Relaxed);
    }

    /// 设置唤醒原因。
    #[inline]
    pub fn set_wake_reason(&self, reason: WakeReason) {
        self.wake_reason.store(reason.to_u8(), Ordering::Relaxed);
    }

    /// 读取并清除唤醒原因。
    #[inline]
    pub fn take_wake_reason(&self) -> WakeReason {
        let raw = self.wake_reason.swap(WakeReason::None.to_u8(), Ordering::AcqRel);
        WakeReason::from_u8(raw).unwrap_or(WakeReason::None)
    }

    /// 重装时间片。
    #[inline]
    pub fn reload_slice(&self) {
        self.slice.store(self.base_slice, Ordering::Relaxed);
    }

    /// 时间片减一，返回剩余量。
    #[inline]
    pub fn tick_slice(&self) -> u32 {
        let left = self.slice.load(Ordering::Relaxed);
        if left > 0 {
            self.slice.store(left - 1, Ordering::Relaxed);
            left - 1
        } else {
            0
        }
    }

    /// 该任务是否落在本任务的栈内（含上界，栈为空时 SP 可以等于上界）。
    pub fn stack_contains(&self, addr: usize) -> bool {
        addr >= self.stack_lower && addr <= self.stack_upper
    }
}

/// 一个可以存放 TCB 的静态槽位：只能安装一次，之后只读地共享。
///
/// `Task` 必须活到程序结束（架构层会保存指向它栈/上下文的句柄），所以用
/// `static` 槽位 + 一次性安装；`Task` 内部的可变字段全是原子量，`&'static Task`
/// 足以完成全部操作。
struct TaskSlot {
    inner: UnsafeCell<Option<Task>>,
    installed: AtomicU8,
}

// SAFETY: 见 [`TaskSlot`] 文档：`install` 只成功一次且在启动阶段（尚无并发读者）
// 完成；之后所有可变状态都经原子量访问。
unsafe impl Sync for TaskSlot {}

impl TaskSlot {
    const fn empty() -> Self {
        Self {
            inner: UnsafeCell::new(None),
            installed: AtomicU8::new(0),
        }
    }

    /// 把任务放进槽里。重复调用返回 `false`，槽内容保持不变。
    fn install(&'static self, task: Task) -> bool {
        if self
            .installed
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        // SAFETY: CAS 保证只有一条执行流到达这里，且此时还没有任何读者。
        unsafe {
            *self.inner.get() = Some(task);
        }
        true
    }

    /// 取出已安装的任务。未安装时返回 `None`。
    fn get(&'static self) -> Option<&'static Task> {
        if self.installed.load(Ordering::Acquire) == 0 {
            return None;
        }
        // SAFETY: `installed != 0` 意味着 `Some(..)` 已写入且之后不再修改。
        unsafe { (*self.inner.get()).as_ref() }
    }

    /// 就地替换一张**已退役**的 TCB（K5 槽位复用）。成功返回 `true`。
    ///
    /// # 内存序与别名约定（为什么可以"写回去"）
    ///
    /// - 只有 `old.is_retired()` 的槽位可被替换：退役任务状态为 `Dormant`、不在就绪
    ///   位图里，调度器（包括节拍中断）不会碰它；替换方必须处于
    ///   [`crate::kernel::port::critical`] 临界区内（由 [`crate::kernel::sched::attach`]
    ///   保证），此刻单核上没有任何并发读者。
    /// - `installed` 标志保持 1 不变：槽位的内存地址与 `Option<Task>` 的存储位置都不变，
    ///   因此**旧引用不会悬垂**——它指向的仍是这块内存，只是内容换成了新任务的 TCB。
    ///   调用方不得保留"旧任务的 TCB 内容"这类快照语义（需要快照请用
    ///   `tasks::task_stats`）；任何持有旧 `&'static Task` 的代码在复用后读到的都是新任务。
    fn replace(&'static self, task: Task) -> bool {
        if self.installed.load(Ordering::Acquire) == 0 {
            return false;
        }
        // SAFETY: 见函数文档。调用者在临界区内，且目标 TCB 已退役（无可观察的并发读者）。
        unsafe {
            let slot = &mut *self.inner.get();
            let recyclable = matches!(slot.as_ref(), Some(old) if old.is_retired());
            if !recyclable {
                return false;
            }
            *slot = Some(task);
            true
        }
    }
}

/// 一张静态任务表：N 个槽位，按安装顺序编号 `0..N`。
pub struct TaskTable<const N: usize> {
    slots: [TaskSlot; N],
}

impl<const N: usize> TaskTable<N> {
    /// 创建一张空表（`const fn`，可直接写进 `static`）。
    pub const fn empty() -> Self {
        Self {
            slots: [const { TaskSlot::empty() }; N],
        }
    }

    /// 槽位数量。
    #[inline]
    pub const fn capacity(&self) -> usize {
        N
    }

    /// 把任务放进第 `index` 个槽。越界或重复安装返回 `false`。
    pub fn install_at(&'static self, index: usize, task: Task) -> bool {
        match self.slots.get(index) {
            Some(slot) => slot.install(task),
            None => false,
        }
    }

    /// 读取第 `index` 个槽。空槽或越界返回 `None`。
    pub fn get(&'static self, index: usize) -> Option<&'static Task> {
        self.slots.get(index).and_then(|slot| slot.get())
    }

    /// 在 `index` 处就地写入新任务，前提是该槽位原先的 TCB 已退役（K5 槽位复用）。
    ///
    /// 调用者必须保证位于临界区内（见 [`TaskSlot::replace`]）。空槽、在役槽、越界都
    /// 返回 `false` 且不改动任何内容。
    pub fn replace_at(&'static self, index: usize, task: Task) -> bool {
        match self.slots.get(index) {
            Some(slot) => slot.replace(task),
            None => false,
        }
    }
}
