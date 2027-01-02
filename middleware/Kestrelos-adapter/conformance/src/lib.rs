#![no_std]

//! 装配 crate：把 **OS（`kestrel`）**、**契约（`kestrel-osal`）** 与 **Adapter
//! （`kestrelos-adapter`）** 一起链进固件，在任务上下文里实跑 OSAL Conformance 审计
//! 与一组功能检查。
//!
//! 依赖方向（无环）：
//!
//! ```text
//! osal-conformance（本 crate）──▶ kestrel（OS）＋ kestrelos-adapter ──▶ kestrel-osal
//! ```
//!
//! 启动顺序与仓库 `src/runtime.rs` 的 `boot` 相同（平台初始化 → 注册 idle/测试任务 →
//! 启动调度器），只是把“运行模式”换成了 OSAL 审计；不修改根 crate（OS）任何一行。
//!
//! 结果通过 `kestrel::console::exit(code)` 交给 QEMU：0 = PASS，1 = 有检查失败，
//! 3 = 前置步骤失败（如 `queue_create` 返回意外错误）。

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};
use core::time::Duration;

use kestrel_osal::{
    Capabilities, CapabilityOps, CriticalOps, DiagnosticsOps, IpcOps, LogLevel, MemoryOps,
    OsalError, Priority, SemaphoreHandle, SyncOps, TaskInfo, TaskOps, TimeOps, Timeout, WaitMode,
};
use kestrelos_adapter::adapter;

use kestrel::arch::TaskStack;

static IDLE_STACK: TaskStack = TaskStack::new();
/// 检查任务栈：8 KiB（2048 字）。RISC-V debug 构建下默认 4 KiB 会被打印与 Adapter
/// 调用链用满（实跑观察到 1023/1024 字）。
static CHECK_STACK: TaskStack<2048> = TaskStack::new();

/// 启动固件：平台初始化 → 注册 idle 与检查任务 → 进入调度器（永不返回）。
pub fn run() -> ! {
    kestrel::kprintln!("[osal] KestrelOS OSAL adapter: conformance firmware");
    kestrel::platform::current::init_with(&kestrel::board::CLOCK);

    let mut ok = true;
    ok &= kestrel::runtime::spawn(0, "idle", 0, &IDLE_STACK, kestrel::runtime::idle_entry);
    kestrel::kernel::sched::set_idle(0);
    ok &= kestrel::runtime::spawn(1, "osal_check", 5, &CHECK_STACK, check_entry);
    if !ok {
        kestrel::kprintln!("[osal] FATAL: scheduler spawn failed");
        kestrel::console::exit(2);
    }
    kestrel::runtime::start_scheduler()
}

// ---------------------------------------------------------------------------
// 测试辅助
// ---------------------------------------------------------------------------

/// 仅供本固件单写者使用的静态单元（测试代码，不进入 Adapter）。
struct StaticCell<T: Copy>(UnsafeCell<T>);

// SAFETY: 测试固件只在单核上、按确定顺序读写这三个单元（父任务写、子任务读）。
unsafe impl<T: Copy> Sync for StaticCell<T> {}

impl<T: Copy> StaticCell<T> {
    const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }
    fn get(&self) -> T {
        // SAFETY: 见类型注释；子任务只在父任务写入之后运行。
        unsafe { *self.0.get() }
    }
    fn set(&self, value: T) {
        // SAFETY: 见类型注释。
        unsafe { *self.0.get() = value; }
    }
}

static NOTIFY: StaticCell<Option<SemaphoreHandle>> = StaticCell::new(None);
static WAIT: StaticCell<Option<SemaphoreHandle>> = StaticCell::new(None);
static CHILD_SAW_SELF: AtomicBool = AtomicBool::new(false);

struct Tally {
    passed: u32,
    total: u32,
}

impl Tally {
    fn check(&mut self, name: &str, cond: bool) {
        self.total += 1;
        if cond {
            self.passed += 1;
            kestrel::kprintln!("[osal] PASS {}", name);
        } else {
            kestrel::kprintln!("[osal] FAIL {}", name);
        }
    }
}

fn expect<T>(result: Result<T, OsalError>, what: &str) -> T {
    match result {
        Ok(v) => v,
        Err(e) => {
            kestrel::kprintln!("[osal] FATAL {}: {}", what, e);
            kestrel::console::exit(3)
        }
    }
}

/// 由 Adapter 创建的 OSAL 任务：先回报"自己有句柄"，唤醒父任务，然后阻塞等待被删除。
fn child_task(_arg: usize) {
    let o = adapter::adapter();
    CHILD_SAW_SELF.store(o.task_self().is_some(), Ordering::Relaxed);
    if let Some(sem) = NOTIFY.get() {
        let _ = o.semaphore_give(sem);
    }
    if let Some(sem) = WAIT.get() {
        let _ = o.semaphore_take(sem, Timeout::Forever);
    }
}

// ---------------------------------------------------------------------------
// 检查任务
// ---------------------------------------------------------------------------

extern "C" fn check_entry() -> ! {
    let o = adapter::adapter();
    let mut t = Tally { passed: 0, total: 0 };

    // ---- 1. OSAL Conformance 审计（任务上下文）----
    kestrel::kprintln!("[osal] ---- conformance::audit ----");
    let report = adapter::conformance_audit();
    t.check("conformance.audit_ok", report.is_ok());
    kestrel::kprintln!(
        "[osal] audit checked={} failed={}",
        report.checked(),
        report.failed()
    );
    for f in report.failures() {
        kestrel::kprintln!("[osal] audit failure: {}", f);
    }

    // ---- 2. 能力声明与依赖闭合 ----
    let caps = o.capabilities();
    t.check(
        "cap.mandatory_complete",
        caps.missing(Capabilities::MANDATORY).is_empty(),
    );
    t.check(
        "cap.dependency_closure",
        caps.dependency_violations().is_empty(),
    );
    t.check(
        "cap.task_sync_ipc_declared",
        caps.contains(Capabilities::TASK)
            && caps.contains(Capabilities::TASK_EXTERNAL_DELETE)
            && caps.contains(Capabilities::TASK_PRIORITY_SET)
            && caps.contains(Capabilities::MUTEX)
            && caps.contains(Capabilities::MUTEX_PRIORITY_INHERITANCE)
            && caps.contains(Capabilities::SEMAPHORE)
            && caps.contains(Capabilities::EVENT)
            && caps.contains(Capabilities::IPC),
    );
    t.check(
        "cap.ipc_close_and_from_isr_declared",
        caps.contains(Capabilities::IPC_CLOSE) && caps.contains(Capabilities::IPC_FROM_ISR),
    );
    t.check(
        "cap.diag_tasks_declared",
        caps.contains(Capabilities::DIAG_TASKS) && caps.contains(Capabilities::DIAG_INTERNAL_TASKS),
    );
    t.check(
        "cap.memory_delete_isr_not_declared",
        !caps.contains(Capabilities::MEMORY)
            && !caps.contains(Capabilities::IPC_DELETE)
            && !caps.contains(Capabilities::ISR_CONTEXT_DETECT),
    );

    // ---- 3. Task ----
    let notify = expect(o.semaphore_create(0, 1), "semaphore_create(notify)");
    let wait = expect(o.semaphore_create(0, 1), "semaphore_create(wait)");
    NOTIFY.set(Some(notify));
    WAIT.set(Some(wait));

    let child = expect(
        // 栈请求 4 KiB（内核最大档 1024 字）：RISC-V debug 构建的调用链比 ARM 更深，
        // 请求 512 B 会落到内核最小档（256 字 = 1 KiB）并在 RISC-V 上溢出
        // （`stack_guard_intact` FAIL-FAST）。OSAL 的 `stack_bytes` 是最小值语义。
        o.task_create("osal_child", child_task, 0, Priority::new(2), 4096),
        "task_create",
    );
    // 父任务优先级 5 > 子任务 2；父阻塞在 notify 上 → 子运行 → give → 父醒来。
    let woken = o.semaphore_take(notify, Timeout::Finite(Duration::from_millis(100)));
    t.check("task.child_woke_parent", woken.is_ok());
    t.check(
        "task.osal_task_has_self_handle",
        CHILD_SAW_SELF.load(Ordering::Relaxed),
    );
    t.check(
        "task.priority_query",
        o.task_priority(child) == Ok(Priority::new(2)),
    );
    t.check(
        "task.set_priority",
        o.task_set_priority(child, Priority::new(3)).is_ok(),
    );
    t.check(
        "task.priority_after_set",
        o.task_priority(child) == Ok(Priority::new(3)),
    );
    t.check(
        "task.info_matches_handle_and_name",
        matches!(o.task_info(child), Ok(i) if i.handle == Some(child) && i.name == "osal_child"),
    );
    t.check(
        "task.self_is_none_for_kernel_spawned",
        o.task_self().is_none(),
    );

    // 诊断：枚举任务时能看到带 OSAL 句柄的任务。
    let mut infos = [TaskInfo::empty(); 8];
    let n = o.tasks(&mut infos);
    t.check("diag.tasks_enumerated", n >= 3);
    t.check(
        "diag.tasks_include_osal_handle",
        infos[..n].iter().any(|i| i.handle == Some(child)),
    );

    t.check("task.delete", o.task_delete(child).is_ok());
    let _ = o.delay(Duration::from_millis(2));
    t.check(
        "task.deleted_handle_invalid",
        matches!(o.task_priority(child), Err(OsalError::InvalidHandle)),
    );
    t.check(
        "task.delete_stale_handle",
        matches!(o.task_delete(child), Err(OsalError::InvalidHandle)),
    );
    t.check(
        "task.create_zero_stack",
        matches!(
            o.task_create("bad0", child_task, 0, Priority::new(1), 0),
            Err(OsalError::InvalidParameter)
        ),
    );
    t.check(
        "task.create_oversize_stack",
        matches!(
            o.task_create("bad1", child_task, 0, Priority::new(1), 5 * 4096),
            Err(OsalError::InvalidParameter)
        ),
    );
    t.check("task.yield", o.task_yield().is_ok());

    // ---- 4. Sync: Mutex ----
    let m = expect(o.mutex_create(), "mutex_create");
    t.check("sync.mutex_lock", o.mutex_lock(m, Timeout::NO_WAIT).is_ok());
    t.check(
        "sync.mutex_relock_is_deadlock",
        matches!(o.mutex_try_lock(m), Err(OsalError::Deadlock)),
    );
    t.check("sync.mutex_unlock", o.mutex_unlock(m).is_ok());
    t.check(
        "sync.mutex_unlock_not_owner",
        matches!(o.mutex_unlock(m), Err(OsalError::PermissionDenied)),
    );
    t.check("sync.mutex_try_lock", o.mutex_try_lock(m).is_ok());
    t.check("sync.mutex_unlock_2", o.mutex_unlock(m).is_ok());

    // ---- 5. Sync: Semaphore ----
    let s = expect(o.semaphore_create(1, 2), "semaphore_create(1,2)");
    t.check(
        "sync.sem_create_invalid_args",
        matches!(o.semaphore_create(2, 1), Err(OsalError::InvalidParameter))
            && matches!(o.semaphore_create(0, 0), Err(OsalError::InvalidParameter)),
    );
    t.check("sync.sem_take", o.semaphore_take(s, Timeout::NO_WAIT).is_ok());
    t.check("sync.sem_count_zero", o.semaphore_count(s) == Ok(0));
    t.check(
        "sync.sem_try_take_empty",
        matches!(o.semaphore_try_take(s), Err(OsalError::WouldBlock)),
    );
    t.check("sync.sem_give_1", o.semaphore_give(s).is_ok());
    t.check("sync.sem_give_2", o.semaphore_give(s).is_ok());
    t.check("sync.sem_count_max", o.semaphore_count(s) == Ok(2));
    t.check(
        "sync.sem_give_at_max",
        matches!(o.semaphore_give(s), Err(OsalError::WouldBlock)),
    );

    // ---- 6. Sync: Event ----
    let e = expect(o.event_create(), "event_create");
    t.check("sync.event_set_prev", o.event_set(e, 0b101) == Ok(0));
    t.check("sync.event_get", o.event_get(e) == Ok(0b101));
    t.check(
        "sync.event_wait_any_clear_on_exit",
        o.event_wait(e, 0b100, WaitMode::Any, true, Timeout::NO_WAIT) == Ok(0b101),
    );
    t.check("sync.event_cleared_bit", o.event_get(e) == Ok(0b001));
    t.check(
        "sync.event_wait_all_nowait_wouldblock",
        matches!(
            o.event_wait(e, 0b110, WaitMode::All, false, Timeout::NO_WAIT),
            Err(OsalError::WouldBlock)
        ),
    );
    t.check(
        "sync.event_try_wait_ok",
        o.event_try_wait(e, 0b001, WaitMode::Any) == Ok(0b001),
    );
    t.check("sync.event_clear", o.event_clear(e, 0b001) == Ok(0b001));

    // ---- 7. IPC ----
    let q = expect(o.queue_create(2, 8), "queue_create(2,8)");
    t.check("ipc.capacity_rounded_up", o.queue_capacity(q) == Ok(4));
    t.check("ipc.slot_bytes_rounded_up", o.queue_slot_bytes(q) == Ok(12));
    t.check(
        "ipc.create_invalid_args",
        matches!(o.queue_create(0, 8), Err(OsalError::InvalidParameter))
            && matches!(o.queue_create(1, 0), Err(OsalError::InvalidParameter))
            && matches!(o.queue_create(9, 8), Err(OsalError::InvalidParameter))
            && matches!(o.queue_create(1, 61), Err(OsalError::InvalidParameter)),
    );
    t.check(
        "ipc.send_blocking_with_budget",
        o.queue_send(q, b"hello", Timeout::Finite(Duration::from_millis(5)))
            .is_ok(),
    );
    t.check("ipc.len_after_send", o.queue_len(q) == Ok(1));
    let oversize = [0u8; 13];
    t.check(
        "ipc.send_oversize_rejected",
        matches!(
            o.queue_send(q, &oversize, Timeout::NO_WAIT),
            Err(OsalError::InvalidParameter)
        ),
    );
    let mut buf = [0u8; 12];
    t.check(
        "ipc.receive_length",
        o.queue_receive(q, &mut buf, Timeout::Finite(Duration::from_millis(5))) == Ok(5),
    );
    t.check("ipc.receive_payload", &buf[..5] == b"hello");
    t.check(
        "ipc.empty_try_receive_wouldblock",
        matches!(o.queue_try_receive(q, &mut buf), Err(OsalError::WouldBlock)),
    );
    let mut small = [0u8; 4];
    t.check(
        "ipc.receive_small_buffer_rejected",
        matches!(
            o.queue_receive(q, &mut small, Timeout::NO_WAIT),
            Err(OsalError::InvalidParameter)
        ),
    );
    let mut sent = 0;
    for i in 0..4u8 {
        if o.queue_try_send(q, &[i]).is_ok() {
            sent += 1;
        }
    }
    t.check("ipc.fill_to_capacity", sent == 4);
    t.check(
        "ipc.full_try_send_wouldblock",
        matches!(o.queue_try_send(q, &[9]), Err(OsalError::WouldBlock)),
    );
    t.check(
        "ipc.full_send_times_out",
        matches!(
            o.queue_send(q, &[9], Timeout::Finite(Duration::from_millis(1))),
            Err(OsalError::Timeout)
        ),
    );
    t.check("ipc.close", o.queue_close(q).is_ok());
    t.check(
        "ipc.send_after_close",
        matches!(o.queue_send(q, &[0], Timeout::NO_WAIT), Err(OsalError::Closed)),
    );
    t.check(
        "ipc.receive_after_close",
        matches!(
            o.queue_receive(q, &mut buf, Timeout::NO_WAIT),
            Err(OsalError::Closed)
        ),
    );
    t.check(
        "ipc.stats_report_closed",
        matches!(o.queue_stats(q), Ok(st) if st.closed),
    );
    t.check(
        "ipc.delete_not_supported",
        matches!(o.queue_delete(q), Err(OsalError::NotSupported)),
    );

    // ---- 8. Time ----
    let t0 = o.now();
    t.check("time.resolution_nonzero", o.resolution() > Duration::ZERO);
    t.check("time.delay", o.delay(Duration::from_millis(3)).is_ok());
    let t1 = o.now();
    t.check(
        "time.monotonic_after_delay",
        t1.micros() > t0.micros(),
    );
    t.check(
        "time.delay_until_past_returns_ok",
        o.delay_until(kestrel_osal::Instant::from_micros(0)).is_ok(),
    );

    // ---- 9. Memory（未声明 MEMORY）----
    t.check(
        "memory.alloc_not_supported",
        matches!(o.alloc(16, 4), Err(OsalError::NotSupported)),
    );
    let mstats = o.stats();
    t.check("memory.stats_no_capacity", mstats.capacity_bytes == 0);
    t.check("memory.alloc_failures_counted", mstats.alloc_failures >= 1);

    // ---- 10. Critical / Diagnostics ----
    t.check("critical.in_isr_false", !o.in_isr());
    t.check("critical.section_returns_value", o.critical(|| 42u32) == 42);
    let stats = o.system_stats();
    t.check("diag.tasks_alive", stats.tasks_alive >= 2);
    t.check(
        "diag.object_counts",
        stats.mutex_objects >= 1 && stats.semaphore_objects >= 2 && stats.event_objects >= 1 && stats.queue_objects >= 1,
    );
    t.check(
        "diag.time_lost_sync_readable",
        stats.time_lost_sync <= u32::MAX,
    );
    o.log(LogLevel::Info, "osal conformance checks finished");

    // ---- 汇总 ----
    kestrel::kprintln!("[osal] SUMMARY passed={} total={}", t.passed, t.total);
    if t.passed == t.total {
        kestrel::kprintln!("[osal] RESULT PASS");
        kestrel::console::exit(0)
    } else {
        kestrel::kprintln!("[osal] RESULT FAIL");
        kestrel::console::exit(1)
    }
}
