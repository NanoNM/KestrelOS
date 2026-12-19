//! 常驻演示固件（默认运行模式，不打开 `selftest` feature 时使用）。
//!
//! # 它演示什么
//!
//! 1. **M1–M4 回归基线**（仅 Cortex-M 端口打印其架构专属证据）：启动横幅、
//!    计时自检、静态任务栈、PSP 双栈分离、R4–R11 入口捕获；
//! 2. **M5 固定优先级抢占**：`task0`(6) > `pulse`(4) > `task1`(3) > `logger`(2) > `idle`(0)，
//!    每个任务用 `delay(period)` 主动睡眠，醒来时按优先级抢占当时在跑的低优先级任务；
//! 3. **M6 异步 IPC**：
//!    - `pulse` 任务阻塞接收内核的节拍事件队列（ISR 生产、任务消费）；
//!    - 每个整秒 `pulse` 向有界日志队列 `LOG_Q` 投递一条心跳；
//!    - `task0`/`task1` 也在各自报告周期向 `LOG_Q` **非阻塞**投递一条状态消息；
//!    - `logger` 任务阻塞接收并打印 —— 生产者从不等待慢速控制台，队列满时显式丢弃并计数；
//! 4. **M7 雏形：驱动服务任务**：`logger` 是"控制台驱动"的所有者，其他任务通过
//!    消息队列提交日志请求。这是把慢设备从实时任务里拿出去的最小服务模型。
//!
//! # 关于"直接打印"的诚实说明
//!
//! 半主机/UART 输出是"慢设备"：一次调用可能耗费微秒到毫秒级。本演示仍保留
//! `task0/task1` 的周期状态报告**直接打印**，因为那是 M3/M4 回归诊断输出
//! （PSP / 栈水位 / 哨兵），属于演示观测而非产品实时路径。
//!
//! 真正的实时任务输出走 `LOG_Q`：非阻塞投递、满则丢弃并计数、由最低优先级非空闲
//! 任务 `logger` 异步消费 —— 这才是推荐做法，也是 M7 驱动服务任务的雏形。

use core::sync::atomic::{AtomicU32, Ordering};

use crate::arch::{TaskStack, current as arch};
use crate::kernel::ipc::{Queue, TICK_EVENTS, Timeout};
use crate::kernel::task::{Task, TaskId, TaskState};
use crate::kernel::{sched, time};
use crate::text::*;

const IDX_TASK0: usize = 0;
const IDX_TASK1: usize = 1;
const IDX_IDLE: usize = 2;
const IDX_LOGGER: usize = 3;
const IDX_PULSE: usize = 4;

const PRIO_TASK0: u8 = 6;
const PRIO_PULSE: u8 = 4;
const PRIO_TASK1: u8 = 3;
const PRIO_LOGGER: u8 = 2;
const PRIO_IDLE: u8 = 0;

static TASK0_STACK: TaskStack = TaskStack::new();
static TASK1_STACK: TaskStack = TaskStack::new();
static IDLE_STACK: TaskStack = TaskStack::new();
static LOGGER_STACK: TaskStack = TaskStack::new();
static PULSE_STACK: TaskStack = TaskStack::new();

/// 有界日志请求队列：`[值, tick]`，容量 8。
static LOG_Q: Queue<8, 2> = Queue::new();

/// 日志被丢弃的次数（队列满时非阻塞投递失败）。
static LOG_DROPS: AtomicU32 = AtomicU32::new(0);

/// 非阻塞投递一条日志；满则丢弃并计数，绝不阻塞调用者。
fn log_try(value: u32, tick: u32, from: u32) {
    let msg = [value ^ from, tick];
    if LOG_Q.try_send(&msg).is_err() {
        LOG_DROPS.fetch_add(1, Ordering::Relaxed);
    }
}

/// `task0`：最高优先级工作任务的周期性报告。
extern "C" fn task0_entry() -> ! {
    task_entry_common(0, "task0", &TASK0_STACK, true)
}

/// `task1`：较低优先级工作任务的周期性报告。
extern "C" fn task1_entry() -> ! {
    task_entry_common(1, "task1", &TASK1_STACK, false)
}

/// 两个工作任务共用的周期体：睡一个整秒 → 异步提交日志 + 打印状态。
fn task_entry_common(index: usize, name: &'static str, stack: &'static TaskStack, first: bool) -> ! {
    // 取一个真实落在本任务栈上的局部变量地址（`#[inline(never)]` 防止被优化进寄存器）。
    let local: u32 = 0;
    let local_addr = address_of(&local);
    let psp = arch::task::current_stack_pointer();

    if first {
        crate::kprintln!("{}", RULE_LIGHT);
        crate::kprintln!("{}", M3_TASK_RUNNING);
        crate::kprintln!("{}", Psp { psp });
        crate::kprintln!("{}", LocalAddr { addr: local_addr });
        let inside = sched::task_at(index)
            .map(|t| t.stack_contains(local_addr))
            .unwrap_or(false);
        crate::kprintln!("{}", LocalInStack { inside });
        if inside {
            crate::kprintln!("{}", M3_PSP_STACK_OK);
        } else {
            crate::kprintln!("{}", M3_PSP_STACK_SUSPECT);
        }
        #[cfg(feature = "arch-armv7m")]
        {
            let msp = arch::task::read_msp();
            crate::kprintln!("{}", Msp { msp: msp as usize });
            crate::kprintln!("{}", ThreadPsp { on_psp: arch::task::thread_uses_psp() });
            crate::kprintln!("{}", RestoreOk { ok: stack.entry_signature_ok() });
            crate::kprintln!("{}", StacksDistinct { distinct: msp as usize != psp });
        }
        crate::kprintln!("{}", RULE_LIGHT);
    }

    let period = time::ticks_per_second().max(1);
    let mut seq = 0u32;
    loop {
        sched::delay(period);
        seq = seq.wrapping_add(1);
        let now = time::ticks();
        // 异步日志：实时任务只做一次有界拷贝，不等待控制台。
        log_try(seq, now, index as u32 + 1);

        crate::kprintln!(
            "{}",
            TaskReport {
                task: name,
                tick: now,
                millis: time::millis(),
                pendsv: arch::switch::entered_count(),
                switches: arch::switch::switch_count(),
                psp: arch::task::current_stack_pointer(),
                used_words: stack.high_water_words(),
                cap_words: stack.capacity_words(),
                guard_ok: stack.guard_intact(),
            }
        );
        let _ = sched::current_task().map(|t| t.state() == Some(TaskState::Running));
    }
}

/// `logger`：控制台服务的唯一所有者，阻塞等待日志请求并打印。
///
/// 它是"驱动任务"的最小形态：设备（控制台）只被这一个任务触碰；其他任务通过
/// 固定容量队列提交请求，不直接调用慢速输出。
extern "C" fn logger_entry() -> ! {
    let mut msg = [0u32; 2];
    loop {
        if LOG_Q.receive(&mut msg, Timeout::Forever).is_err() {
            // 队列被关闭：服务退出（演示里不会发生）。
            loop {
                arch::cpu::idle();
            }
        }
        crate::kprintln!(
            "{}",
            IpcMessage {
                value: msg[0],
                sent: LOG_Q.sent_count(),
                received: LOG_Q.received_count(),
            }
        );
    }
}

/// `pulse`：消费 ISR 节拍事件并在每个整秒向日志服务投递一条心跳。
///
/// 它演示"ISR 非阻塞生产 → 任务阻塞消费"的完整链路；同时自身的优先级(4)高于
/// `task1`(3)，会抢占正在运行的 `task1`。
extern "C" fn pulse_entry() -> ! {
    let hz = time::ticks_per_second().max(1);
    let mut msg = [0u32; 1];
    loop {
        if TICK_EVENTS.receive(&mut msg, Timeout::Forever).is_err() {
            continue;
        }
        let tick = msg[0];
        if tick % hz == 0 {
            // 心跳以 0xFF00 标记，与工作任务的序号区分。
            log_try(0xFF00 | (tick / hz & 0xFF), tick, 0);
        }
    }
}

#[inline(never)]
fn address_of(x: &u32) -> usize {
    x as *const u32 as usize
}

fn state_name(state: Option<TaskState>) -> &'static str {
    match state {
        Some(TaskState::Dormant) => STATE_DORMANT,
        Some(TaskState::Ready) => STATE_READY,
        Some(TaskState::Running) => STATE_RUNNING,
        Some(TaskState::Blocked) => STATE_BLOCKED,
        None => STATE_UNKNOWN,
    }
}

/// 启动演示固件：准备 5 个静态任务（含空闲），打印 M3–M5 启动诊断，进入调度。
pub fn start() -> ! {
    // ---- task0：手工准备并注册，以便打印初始栈诊断（与 M3/M4 基线对应）----
    crate::kprintln!("{}", RULE_LIGHT);
    crate::kprintln!("{}", M3_SETUP_TITLE);
    let initial = TASK0_STACK.prepare(task0_entry);
    crate::kprintln!(
        "{}",
        StackRange {
            lower: TASK0_STACK.lower_bound(),
            upper: TASK0_STACK.upper_bound(),
            bytes: TASK0_STACK.upper_bound() - TASK0_STACK.lower_bound(),
        }
    );
    crate::kprintln!("{}", InitialSp { sp: initial.context() });
    crate::kprintln!("{}", Aligned8 { aligned: initial.context() % 8 == 0 });
    #[cfg(feature = "arch-armv7m")]
    {
        crate::kprintln!(
            "{}",
            FramePointers { context: initial.context(), hw_sp: initial.hw_frame_sp() }
        );
        crate::kprintln!("{}", SignatureOk { ok: initial.r4_r11_signature_ok() });
        let msp_before = arch::task::read_msp();
        crate::kprintln!("{}", MspBefore { msp: msp_before as usize });
        crate::kprintln!("{}", ThreadPsp { on_psp: arch::task::thread_uses_psp() });
    }

    let task0 = Task::new(
        TaskId::from(IDX_TASK0 as u16),
        "task0",
        PRIO_TASK0,
        initial.context(),
        TASK0_STACK.lower_bound(),
        TASK0_STACK.upper_bound(),
    );

    let mut ok = sched::register(IDX_TASK0, task0);
    ok &= crate::runtime::spawn(IDX_TASK1, "task1", PRIO_TASK1, &TASK1_STACK, task1_entry);
    ok &= crate::runtime::spawn(IDX_IDLE, "idle", PRIO_IDLE, &IDLE_STACK, crate::runtime::idle_entry);
    ok &= crate::runtime::spawn(IDX_LOGGER, "logger", PRIO_LOGGER, &LOGGER_STACK, logger_entry);
    ok &= crate::runtime::spawn(IDX_PULSE, "pulse", PRIO_PULSE, &PULSE_STACK, pulse_entry);

    crate::kprintln!("{}", TcbInstalled { installed: ok });
    if let Some(t) = sched::task_at(IDX_TASK0) {
        crate::kprintln!(
            "{}",
            TcbSummary {
                id: t.id(),
                name: t.name(),
                state: state_name(t.state()),
                stack_bytes: t.stack_size(),
            }
        );
        let same = t.stack_lower() == TASK0_STACK.lower_bound()
            && t.stack_upper() == TASK0_STACK.upper_bound()
            && t.context() == initial.context();
        crate::kprintln!("{}", TcbCrosscheck { same });
    }
    crate::kprintln!("{}", TaskCount { count: sched::task_count() });

    crate::kprintln!("{}", RULE_LIGHT);
    crate::kprintln!("{}", M5_TITLE);
    for i in 0..sched::task_count() {
        if let Some(t) = sched::task_at(i) {
            crate::kprintln!(
                "{}",
                TaskLine {
                    index: i,
                    name: t.name(),
                    priority: t.priority(),
                    state: state_name(t.state()),
                }
            );
        }
    }
    crate::kprintln!("{}", RULE_LIGHT);
    crate::kprintln!("{}", M6_TITLE);
    crate::kprintln!("{}", M3_SWITCHING);
    crate::kprintln!("{}", RULE_LIGHT);

    crate::runtime::start_scheduler()
}
