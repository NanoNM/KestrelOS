//! OSAL 契约一致性集成测试：用宿主机上的**最小测试适配器**（`MockOs`）验证契约自洽。
//!
//! 目的有三个：
//!
//! 1. **可满足性**：证明八个能力 trait + [`kestrel_osal::Osal`] 这套契约确实能被一个 OS
//!    实现出来，不是纸面设计；
//! 2. **可机械验证**：[`kestrel_osal::conformance::audit`] 对"诚实适配器"通过、
//!    对"撒谎适配器"失败；
//! 3. **分发方式成立**：时间/同步/IPC/内存/诊断/能力声明可 `&dyn` 使用；
//!    任务/临界区只能静态分发（设计文档 §3.3 的承诺，改坏了这里会红）。
//!
//! `MockOs` 是**测试适配器**，不是 OS 实现：不阻塞、不抢占、不在真线程上跑，只保证
//! "语义符合契约的可见部分"。真正的 OS 适配器（阶段 O2）要跑常驻自测与实机证据，
//! 不能拿本文件当验收证据。

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use core::time::Duration;

use kestrel_osal::conformance::audit;
use kestrel_osal::{
    Capabilities, CapabilityOps, CriticalOps, DiagnosticsOps, IpcOps, LogLevel, MemBlock, MemoryOps,
    OsalError, Priority, QueueStats, SemaphoreHandle, SyncOps, SystemStats, TaskEntry, TaskHandle,
    TaskInfo, TaskOps, TaskState, TimeOps, Timeout, WaitMode,
};

/// 测试堆：只为让 `MEMORY` 能力"声明了就能用"有一个真实返回地址。
static mut MOCK_HEAP: [u8; 256] = [0; 256];
static MOCK_HEAP_NEXT: AtomicU32 = AtomicU32::new(0);

const MAX_SLOTS: usize = 4;
const QUEUE_CAPACITY: usize = 4;
const QUEUE_SLOT_BYTES: usize = 8;

/// 队列槽位的定长存储（单线程测试用）。
struct MockQueueSlot {
    len: AtomicU32,
    bytes: [AtomicU32; QUEUE_SLOT_BYTES],
    closed: AtomicBool,
}

impl MockQueueSlot {
    const fn new() -> Self {
        Self {
            len: AtomicU32::new(0),
            bytes: [const { AtomicU32::new(0) }; QUEUE_SLOT_BYTES],
            closed: AtomicBool::new(false),
        }
    }
}

/// 最小测试适配器。
struct MockOs {
    caps: Capabilities,
    /// 为 `true` 时"撒谎"：不声明 `MEMORY`，但 `alloc` 仍然成功（负向测试用）。
    lie_about_memory: bool,
    clock_micros: AtomicU64,
    in_isr: AtomicBool,
    tasks: kestrel_osal::HandleTable<MAX_SLOTS>,
    mutexes: kestrel_osal::HandleTable<MAX_SLOTS>,
    mutex_held: [AtomicBool; MAX_SLOTS],
    semaphores: kestrel_osal::HandleTable<MAX_SLOTS>,
    sem_count: [AtomicU32; MAX_SLOTS],
    sem_max: [AtomicU32; MAX_SLOTS],
    events: kestrel_osal::HandleTable<MAX_SLOTS>,
    event_flags: [AtomicU32; MAX_SLOTS],
    queues: kestrel_osal::HandleTable<MAX_SLOTS>,
    queue_slots: [MockQueueSlot; MAX_SLOTS],
    log_lines: AtomicU32,
}

impl MockOs {
    /// 只含必须能力的最小适配器（没有互斥锁/信号量/事件/队列/内存/任务枚举）。
    fn minimal() -> Self {
        Self::with_caps(Capabilities::MANDATORY, false)
    }

    /// 全部能力齐备的适配器。
    fn full() -> Self {
        Self::with_caps(
            Capabilities::MANDATORY
                | Capabilities::TASK_EXTERNAL_DELETE
                | Capabilities::TASK_PRIORITY_SET
                | Capabilities::MUTEX
                | Capabilities::MUTEX_PRIORITY_INHERITANCE
                | Capabilities::SEMAPHORE
                | Capabilities::EVENT
                | Capabilities::IPC
                | Capabilities::IPC_FROM_ISR
                | Capabilities::IPC_CLOSE
                | Capabilities::IPC_DELETE
                | Capabilities::MEMORY
                | Capabilities::DIAG_TASKS,
            false,
        )
    }

    /// 撒谎的适配器：不声明 `MEMORY`，却让 `alloc` 成功。
    fn liar_about_memory() -> Self {
        Self::with_caps(Capabilities::MANDATORY, true)
    }

    fn with_caps(caps: Capabilities, lie_about_memory: bool) -> Self {
        Self {
            caps,
            lie_about_memory,
            clock_micros: AtomicU64::new(1_000),
            in_isr: AtomicBool::new(false),
            tasks: kestrel_osal::HandleTable::new(),
            mutexes: kestrel_osal::HandleTable::new(),
            mutex_held: [const { AtomicBool::new(false) }; MAX_SLOTS],
            semaphores: kestrel_osal::HandleTable::new(),
            sem_count: [const { AtomicU32::new(0) }; MAX_SLOTS],
            sem_max: [const { AtomicU32::new(0) }; MAX_SLOTS],
            events: kestrel_osal::HandleTable::new(),
            event_flags: [const { AtomicU32::new(0) }; MAX_SLOTS],
            queues: kestrel_osal::HandleTable::new(),
            queue_slots: [const { MockQueueSlot::new() }; MAX_SLOTS],
            log_lines: AtomicU32::new(0),
        }
    }

    fn slot(handle: kestrel_osal::ObjectHandle) -> usize {
        handle.index() as usize
    }
}

fn mock_task_entry(_: usize) {}

impl CapabilityOps for MockOs {
    fn capabilities(&self) -> Capabilities {
        self.caps
    }
}

impl TaskOps for MockOs {
    fn task_create(
        &self,
        _name: &'static str,
        _entry: TaskEntry,
        _arg: usize,
        _priority: Priority,
        stack_bytes: usize,
    ) -> Result<TaskHandle, OsalError> {
        if !self.caps.contains(Capabilities::TASK) {
            return Err(OsalError::NotSupported);
        }
        if stack_bytes == 0 {
            return Err(OsalError::InvalidParameter);
        }
        self.tasks
            .acquire()
            .map(TaskHandle::from_raw)
            .ok_or(OsalError::ResourceExhausted)
    }

    fn task_delete(&self, task: TaskHandle) -> Result<(), OsalError> {
        if !self.caps.contains(Capabilities::TASK_EXTERNAL_DELETE) {
            return Err(OsalError::NotSupported);
        }
        if !self.tasks.is_valid(task.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        self.tasks.release(task.raw());
        Ok(())
    }

    fn task_exit(&self) -> ! {
        panic!("mock: task_exit must never return")
    }

    fn task_self(&self) -> Option<TaskHandle> {
        if self.in_isr.load(Ordering::Relaxed) {
            return None;
        }
        Some(TaskHandle::from_raw(kestrel_osal::ObjectHandle::new(0, 0)))
    }

    fn task_yield(&self) -> Result<(), OsalError> {
        if self.in_isr.load(Ordering::Relaxed) {
            return Err(OsalError::WrongContext);
        }
        Ok(())
    }

    fn task_priority(&self, task: TaskHandle) -> Result<Priority, OsalError> {
        if !self.tasks.is_valid(task.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        Ok(Priority::new(100))
    }

    fn task_set_priority(&self, task: TaskHandle, _priority: Priority) -> Result<(), OsalError> {
        if !self.caps.contains(Capabilities::TASK_PRIORITY_SET) {
            return Err(OsalError::NotSupported);
        }
        if !self.tasks.is_valid(task.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        Ok(())
    }
}

impl TimeOps for MockOs {
    fn now(&self) -> kestrel_osal::Instant {
        kestrel_osal::Instant::from_micros(self.clock_micros.load(Ordering::Relaxed))
    }

    fn resolution(&self) -> Duration {
        Duration::from_millis(1)
    }

    fn delay(&self, duration: Duration) -> Result<(), OsalError> {
        if !self.caps.contains(Capabilities::TIME_DELAY) {
            return Err(OsalError::NotSupported);
        }
        if self.in_isr.load(Ordering::Relaxed) {
            return Err(OsalError::WrongContext);
        }
        // mock 不真的睡：直接把时钟往前拨。
        self.clock_micros
            .fetch_add(duration.as_micros() as u64, Ordering::Relaxed);
        Ok(())
    }

    fn delay_until(&self, deadline: kestrel_osal::Instant) -> Result<(), OsalError> {
        if !self.caps.contains(Capabilities::TIME_DELAY) {
            return Err(OsalError::NotSupported);
        }
        if self.in_isr.load(Ordering::Relaxed) {
            return Err(OsalError::WrongContext);
        }
        let now = self.now();
        if deadline <= now {
            return Ok(());
        }
        let wait = now.elapsed_to(deadline);
        self.delay(wait)
    }
}

impl SyncOps for MockOs {
    fn mutex_create(&self) -> Result<kestrel_osal::MutexHandle, OsalError> {
        if !self.caps.contains(Capabilities::MUTEX) {
            return Err(OsalError::NotSupported);
        }
        self.mutexes
            .acquire()
            .map(kestrel_osal::MutexHandle::from_raw)
            .ok_or(OsalError::ResourceExhausted)
    }

    fn mutex_lock(
        &self,
        mutex: kestrel_osal::MutexHandle,
        timeout: Timeout,
    ) -> Result<(), OsalError> {
        if !self.caps.contains(Capabilities::MUTEX) {
            return Err(OsalError::NotSupported);
        }
        if !self.mutexes.is_valid(mutex.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        let i = Self::slot(mutex.raw());
        if self
            .mutex_held[i]
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            return Ok(());
        }
        // mock 不阻塞：按超时策略直接回答。
        match timeout.normalized() {
            Timeout::NoWait => Err(OsalError::WouldBlock),
            _ => Err(OsalError::Timeout),
        }
    }

    fn mutex_try_lock(&self, mutex: kestrel_osal::MutexHandle) -> Result<(), OsalError> {
        self.mutex_lock(mutex, Timeout::NoWait)
    }

    fn mutex_unlock(&self, mutex: kestrel_osal::MutexHandle) -> Result<(), OsalError> {
        if self.in_isr.load(Ordering::Relaxed) {
            return Err(OsalError::WrongContext);
        }
        if !self.caps.contains(Capabilities::MUTEX) {
            return Err(OsalError::NotSupported);
        }
        if !self.mutexes.is_valid(mutex.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        let i = Self::slot(mutex.raw());
        if !self.mutex_held[i].swap(false, Ordering::AcqRel) {
            return Err(OsalError::PermissionDenied);
        }
        Ok(())
    }

    fn semaphore_create(&self, initial: u32, max: u32) -> Result<SemaphoreHandle, OsalError> {
        if !self.caps.contains(Capabilities::SEMAPHORE) {
            return Err(OsalError::NotSupported);
        }
        if max == 0 || initial > max {
            return Err(OsalError::InvalidParameter);
        }
        let raw = self
            .semaphores
            .acquire()
            .ok_or(OsalError::ResourceExhausted)?;
        let i = Self::slot(raw);
        self.sem_count[i].store(initial, Ordering::Release);
        self.sem_max[i].store(max, Ordering::Release);
        Ok(SemaphoreHandle::from_raw(raw))
    }

    fn semaphore_take(
        &self,
        semaphore: SemaphoreHandle,
        timeout: Timeout,
    ) -> Result<(), OsalError> {
        match self.semaphore_try_take(semaphore) {
            Ok(()) => Ok(()),
            Err(OsalError::WouldBlock) => match timeout.normalized() {
                Timeout::NoWait => Err(OsalError::WouldBlock),
                _ => Err(OsalError::Timeout),
            },
            Err(other) => Err(other),
        }
    }

    fn semaphore_try_take(&self, semaphore: SemaphoreHandle) -> Result<(), OsalError> {
        if !self.caps.contains(Capabilities::SEMAPHORE) {
            return Err(OsalError::NotSupported);
        }
        if !self.semaphores.is_valid(semaphore.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        let i = Self::slot(semaphore.raw());
        let mut current = self.sem_count[i].load(Ordering::Acquire);
        loop {
            if current == 0 {
                return Err(OsalError::WouldBlock);
            }
            match self.sem_count[i].compare_exchange_weak(
                current,
                current - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Ok(()),
                Err(actual) => current = actual,
            }
        }
    }

    fn semaphore_give(&self, semaphore: SemaphoreHandle) -> Result<(), OsalError> {
        if !self.caps.contains(Capabilities::SEMAPHORE) {
            return Err(OsalError::NotSupported);
        }
        if !self.semaphores.is_valid(semaphore.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        let i = Self::slot(semaphore.raw());
        let max = self.sem_max[i].load(Ordering::Acquire);
        let mut current = self.sem_count[i].load(Ordering::Acquire);
        loop {
            if current >= max {
                return Err(OsalError::WouldBlock);
            }
            match self.sem_count[i].compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Ok(()),
                Err(actual) => current = actual,
            }
        }
    }

    fn semaphore_count(&self, semaphore: SemaphoreHandle) -> Result<u32, OsalError> {
        if !self.caps.contains(Capabilities::SEMAPHORE) {
            return Err(OsalError::NotSupported);
        }
        if !self.semaphores.is_valid(semaphore.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        Ok(self.sem_count[Self::slot(semaphore.raw())].load(Ordering::Acquire))
    }

    fn event_create(&self) -> Result<kestrel_osal::EventHandle, OsalError> {
        if !self.caps.contains(Capabilities::EVENT) {
            return Err(OsalError::NotSupported);
        }
        let raw = self.events.acquire().ok_or(OsalError::ResourceExhausted)?;
        let i = Self::slot(raw);
        self.event_flags[i].store(0, Ordering::Release);
        Ok(kestrel_osal::EventHandle::from_raw(raw))
    }

    fn event_set(&self, event: kestrel_osal::EventHandle, bits: u32) -> Result<u32, OsalError> {
        if !self.caps.contains(Capabilities::EVENT) {
            return Err(OsalError::NotSupported);
        }
        if !self.events.is_valid(event.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        Ok(self.event_flags[Self::slot(event.raw())].fetch_or(bits, Ordering::AcqRel))
    }

    fn event_clear(&self, event: kestrel_osal::EventHandle, bits: u32) -> Result<u32, OsalError> {
        if !self.caps.contains(Capabilities::EVENT) {
            return Err(OsalError::NotSupported);
        }
        if !self.events.is_valid(event.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        Ok(self.event_flags[Self::slot(event.raw())].fetch_and(!bits, Ordering::AcqRel))
    }

    fn event_get(&self, event: kestrel_osal::EventHandle) -> Result<u32, OsalError> {
        if !self.caps.contains(Capabilities::EVENT) {
            return Err(OsalError::NotSupported);
        }
        if !self.events.is_valid(event.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        Ok(self.event_flags[Self::slot(event.raw())].load(Ordering::Acquire))
    }

    fn event_wait(
        &self,
        event: kestrel_osal::EventHandle,
        bits: u32,
        mode: WaitMode,
        clear_on_exit: bool,
        timeout: Timeout,
    ) -> Result<u32, OsalError> {
        match self.event_try_wait(event, bits, mode) {
            Ok(flags) => {
                if clear_on_exit {
                    let _ = self.event_clear(event, bits);
                }
                Ok(flags)
            }
            Err(OsalError::WouldBlock) => match timeout.normalized() {
                Timeout::NoWait => Err(OsalError::WouldBlock),
                _ => Err(OsalError::Timeout),
            },
            Err(other) => Err(other),
        }
    }

    fn event_try_wait(
        &self,
        event: kestrel_osal::EventHandle,
        bits: u32,
        mode: WaitMode,
    ) -> Result<u32, OsalError> {
        let flags = self.event_get(event)?;
        let satisfied = match mode {
            WaitMode::All => flags & bits == bits,
            WaitMode::Any => flags & bits != 0,
        };
        if satisfied {
            Ok(flags)
        } else {
            Err(OsalError::WouldBlock)
        }
    }
}

impl IpcOps for MockOs {
    fn queue_create(
        &self,
        capacity: usize,
        slot_bytes: usize,
    ) -> Result<kestrel_osal::QueueHandle, OsalError> {
        if !self.caps.contains(Capabilities::IPC) {
            return Err(OsalError::NotSupported);
        }
        if capacity == 0 || slot_bytes == 0 {
            return Err(OsalError::InvalidParameter);
        }
        if capacity > QUEUE_CAPACITY || slot_bytes > QUEUE_SLOT_BYTES {
            return Err(OsalError::InvalidParameter);
        }
        let raw = self.queues.acquire().ok_or(OsalError::ResourceExhausted)?;
        let i = Self::slot(raw);
        let slot = &self.queue_slots[i];
        slot.len.store(0, Ordering::Release);
        slot.closed.store(false, Ordering::Release);
        Ok(kestrel_osal::QueueHandle::from_raw(raw))
    }

    fn queue_delete(&self, queue: kestrel_osal::QueueHandle) -> Result<(), OsalError> {
        // 能力检查先于句柄检查：未声明 `IPC_DELETE` 时无论句柄是什么都必须 NotSupported。
        if !self.caps.contains(Capabilities::IPC_DELETE) {
            return Err(OsalError::NotSupported);
        }
        if !self.queues.is_valid(queue.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        self.queues.release(queue.raw());
        Ok(())
    }

    fn queue_send(
        &self,
        queue: kestrel_osal::QueueHandle,
        msg: &[u8],
        timeout: Timeout,
    ) -> Result<(), OsalError> {
        match self.queue_try_send(queue, msg) {
            Ok(()) => Ok(()),
            Err(OsalError::WouldBlock) => match timeout.normalized() {
                Timeout::NoWait => Err(OsalError::WouldBlock),
                _ => Err(OsalError::Timeout),
            },
            Err(other) => Err(other),
        }
    }

    fn queue_try_send(
        &self,
        queue: kestrel_osal::QueueHandle,
        msg: &[u8],
    ) -> Result<(), OsalError> {
        if !self.caps.contains(Capabilities::IPC) {
            return Err(OsalError::NotSupported);
        }
        if !self.queues.is_valid(queue.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        if msg.is_empty() || msg.len() > QUEUE_SLOT_BYTES {
            return Err(OsalError::InvalidParameter);
        }
        let slot = &self.queue_slots[Self::slot(queue.raw())];
        if slot.closed.load(Ordering::Acquire) {
            return Err(OsalError::Closed);
        }
        if slot.len.load(Ordering::Acquire) as usize >= QUEUE_CAPACITY {
            return Err(OsalError::WouldBlock);
        }
        // 单线程测试：只存一条消息（测完即取走），不做环形索引。
        for (i, byte) in msg.iter().enumerate() {
            slot.bytes[i].store(*byte as u32, Ordering::Release);
        }
        slot.len.store(msg.len() as u32, Ordering::Release);
        Ok(())
    }

    fn queue_receive(
        &self,
        queue: kestrel_osal::QueueHandle,
        out: &mut [u8],
        timeout: Timeout,
    ) -> Result<usize, OsalError> {
        match self.queue_try_receive(queue, out) {
            Ok(n) => Ok(n),
            Err(OsalError::WouldBlock) => match timeout.normalized() {
                Timeout::NoWait => Err(OsalError::WouldBlock),
                _ => Err(OsalError::Timeout),
            },
            Err(other) => Err(other),
        }
    }

    fn queue_try_receive(
        &self,
        queue: kestrel_osal::QueueHandle,
        out: &mut [u8],
    ) -> Result<usize, OsalError> {
        if !self.caps.contains(Capabilities::IPC) {
            return Err(OsalError::NotSupported);
        }
        if !self.queues.is_valid(queue.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        if out.len() < QUEUE_SLOT_BYTES {
            return Err(OsalError::InvalidParameter);
        }
        let slot = &self.queue_slots[Self::slot(queue.raw())];
        let len = slot.len.load(Ordering::Acquire) as usize;
        if len == 0 {
            return Err(if slot.closed.load(Ordering::Acquire) {
                OsalError::Closed
            } else {
                OsalError::WouldBlock
            });
        }
        for i in 0..len {
            out[i] = slot.bytes[i].load(Ordering::Acquire) as u8;
        }
        slot.len.store(0, Ordering::Release);
        Ok(len)
    }

    fn queue_close(&self, queue: kestrel_osal::QueueHandle) -> Result<(), OsalError> {
        if !self.caps.contains(Capabilities::IPC_CLOSE) {
            return Err(OsalError::NotSupported);
        }
        if !self.queues.is_valid(queue.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        self.queue_slots[Self::slot(queue.raw())]
            .closed
            .store(true, Ordering::Release);
        Ok(())
    }

    fn queue_len(&self, queue: kestrel_osal::QueueHandle) -> Result<usize, OsalError> {
        if !self.caps.contains(Capabilities::IPC) {
            return Err(OsalError::NotSupported);
        }
        if !self.queues.is_valid(queue.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        Ok(self.queue_slots[Self::slot(queue.raw())]
            .len
            .load(Ordering::Acquire) as usize)
    }

    fn queue_capacity(&self, queue: kestrel_osal::QueueHandle) -> Result<usize, OsalError> {
        if !self.caps.contains(Capabilities::IPC) {
            return Err(OsalError::NotSupported);
        }
        if !self.queues.is_valid(queue.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        Ok(QUEUE_CAPACITY)
    }

    fn queue_slot_bytes(&self, queue: kestrel_osal::QueueHandle) -> Result<usize, OsalError> {
        if !self.caps.contains(Capabilities::IPC) {
            return Err(OsalError::NotSupported);
        }
        if !self.queues.is_valid(queue.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        Ok(QUEUE_SLOT_BYTES)
    }

    fn queue_stats(&self, queue: kestrel_osal::QueueHandle) -> Result<QueueStats, OsalError> {
        if !self.caps.contains(Capabilities::IPC) {
            return Err(OsalError::NotSupported);
        }
        if !self.queues.is_valid(queue.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        Ok(QueueStats {
            capacity: QUEUE_CAPACITY,
            len: self.queue_len(queue)?,
            sent_total: 0,
            received_total: 0,
            full_events: 0,
            closed: self.queue_slots[Self::slot(queue.raw())]
                .closed
                .load(Ordering::Acquire),
        })
    }
}

impl CriticalOps for MockOs {
    fn critical<R, F: FnOnce() -> R>(&self, f: F) -> R {
        // 宿主机单线程测试：不真的关中断，只验证"可嵌套 + 返回值带出"。
        f()
    }

    fn in_isr(&self) -> bool {
        self.in_isr.load(Ordering::Relaxed)
    }
}

/// 取测试堆基址（`static mut` 在 edition 2024 下只能通过 `&raw mut` 取裸指针）。
fn mock_heap_base() -> *mut u8 {
    &raw mut MOCK_HEAP as *mut u8
}

impl MemoryOps for MockOs {
    fn alloc(&self, size: usize, align: usize) -> Result<MemBlock, OsalError> {
        if !self.caps.contains(Capabilities::MEMORY) && !self.lie_about_memory {
            return Err(OsalError::NotSupported);
        }
        if size == 0 || !align.is_power_of_two() {
            return Err(OsalError::InvalidParameter);
        }
        let offset = MOCK_HEAP_NEXT.fetch_add(size as u32, Ordering::Relaxed) as usize;
        if offset + size > 256 {
            return Err(OsalError::ResourceExhausted);
        }
        let base = mock_heap_base();
        // SAFETY: offset + size 已做上界检查，base 指向 256 字节的静态缓冲。
        let ptr = unsafe { base.add(offset) };
        // SAFETY: ptr 指向静态测试堆中经过边界检查的唯一分配区间；
        // 测试适配器将该区间的独占所有权交给 MemBlock。
        Ok(unsafe { MemBlock::from_raw_parts(ptr, size, align) })
    }

    fn free(&self, _block: MemBlock) {
        // 测试堆不做回收。
    }

    fn stats(&self) -> kestrel_osal::MemoryStats {
        let used = MOCK_HEAP_NEXT.load(Ordering::Relaxed) as usize;
        kestrel_osal::MemoryStats {
            capacity_bytes: 256,
            used_bytes: used,
            peak_bytes: used,
            alloc_failures: 0,
        }
    }
}

impl DiagnosticsOps for MockOs {
    fn log(&self, _level: LogLevel, _message: &str) {
        self.log_lines.fetch_add(1, Ordering::Relaxed);
    }

    fn system_stats(&self) -> SystemStats {
        SystemStats {
            tasks_alive: self.tasks.used() as u32,
            task_limit: MAX_SLOTS as u32,
            mutex_objects: self.mutexes.used() as u32,
            semaphore_objects: self.semaphores.used() as u32,
            event_objects: self.events.used() as u32,
            queue_objects: self.queues.used() as u32,
            object_limit: MAX_SLOTS as u32,
            time_monotonic_violations: 0,
            time_lost_sync: 0,
        }
    }

    fn tasks(&self, out: &mut [TaskInfo]) -> usize {
        if !self.caps.contains(Capabilities::DIAG_TASKS) {
            return 0;
        }
        let mut written = 0;
        for i in 0..MAX_SLOTS {
            if written >= out.len() {
                break;
            }
            let raw = kestrel_osal::ObjectHandle::new(i as u32, 0);
            if self.tasks.is_valid(raw) {
                out[written] = TaskInfo {
                    handle: Some(TaskHandle::from_raw(raw)),
                    name: "mock-task",
                    state: TaskState::Ready,
                    priority: Priority::new(3),
                    effective_priority: Priority::new(3),
                    stack_used_bytes: 128,
                    stack_capacity_bytes: 1024,
                    cpu_time: Duration::from_millis(1),
                    retired: false,
                };
                written += 1;
            }
        }
        written
    }

    fn task_info(&self, task: TaskHandle) -> Result<TaskInfo, OsalError> {
        if !self.caps.contains(Capabilities::DIAG_TASKS) {
            return Err(OsalError::NotSupported);
        }
        if !self.tasks.is_valid(task.raw()) {
            return Err(OsalError::InvalidHandle);
        }
        Ok(TaskInfo {
            handle: Some(task),
            name: "mock-task",
            ..TaskInfo::empty()
        })
    }

    fn reset_stats(&self) {}
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[test]
fn full_adapter_passes_conformance_audit() {
    let os = MockOs::full();
    let report = audit(&os);
    let failures: Vec<&'static str> = report.failures().collect();
    assert!(report.is_ok(), "unexpected audit failures: {failures:?}");
    assert!(report.checked() >= 5);
}

#[test]
fn minimal_adapter_passes_conformance_audit() {
    let os = MockOs::minimal();
    let report = audit(&os);
    let failures: Vec<&'static str> = report.failures().collect();
    assert!(report.is_ok(), "unexpected audit failures: {failures:?}");
}

#[test]
fn audit_catches_capability_lie() {
    let os = MockOs::liar_about_memory();
    let report = audit(&os);
    assert!(!report.is_ok(), "audit must catch a lying adapter");
    let failures: Vec<&'static str> = report.failures().collect();
    assert!(
        failures.iter().any(|f| f.contains("memory")),
        "memory lie must be reported: {failures:?}"
    );
}

#[test]
fn optional_traits_are_object_safe() {
    // 这些 `&dyn` 绑定是设计文档 §3.3 的承诺：改坏契约会让本测试编译失败。
    let os = MockOs::full();
    let caps: &dyn CapabilityOps = &os;
    let time: &dyn TimeOps = &os;
    let sync: &dyn SyncOps = &os;
    let ipc: &dyn IpcOps = &os;
    let mem: &dyn MemoryOps = &os;
    let diag: &dyn DiagnosticsOps = &os;

    assert!(caps.capabilities().contains(Capabilities::IPC));
    assert!(time.now().micros() >= 1_000);
    assert_eq!(
        sync.event_get(kestrel_osal::EventHandle::from_raw(
            kestrel_osal::ObjectHandle::INVALID
        )),
        Err(OsalError::InvalidHandle)
    );
    assert_eq!(
        ipc.queue_len(kestrel_osal::QueueHandle::from_raw(
            kestrel_osal::ObjectHandle::INVALID
        )),
        Err(OsalError::InvalidHandle)
    );
    assert_eq!(mem.stats().capacity_bytes, 256);
    diag.log(LogLevel::Info, "dyn dispatch works");
}

#[test]
fn generic_osal_usage_walks_the_happy_path() {
    fn use_everything<O: kestrel_osal::Osal>(os: &O) -> Result<(), OsalError> {
        // 时间：单调 + 分辨率 + 延时。
        let t0 = os.now();
        assert!(t0.micros() > 0);
        assert!(os.resolution() > Duration::ZERO);
        os.delay(Duration::from_millis(2))?;
        assert!(os.now() >= t0);
        assert_eq!(os.elapsed_since(t0), Duration::from_millis(2));

        // 临界区：可嵌套、返回值带出。
        let nested = os.critical(|| os.critical(|| 40 + 2));
        assert_eq!(nested, 42);
        assert!(!os.in_isr());
        assert!(os.in_task());

        // 任务：创建 / 查询 / 改优先级 / 让出 / 删除。
        let task = os.task_create("bus", mock_task_entry, 0, Priority::new(5), 1024)?;
        assert_eq!(os.task_priority(task)?, Priority::new(100));
        os.task_set_priority(task, Priority::new(7))?;
        os.task_yield()?;
        os.task_delete(task)?;

        // 互斥锁：加锁 → 重复加锁被拒 → 解锁 → 重复解锁被拒。
        let m = os.mutex_create()?;
        os.mutex_lock(m, Timeout::FOREVER)?;
        assert_eq!(os.mutex_lock(m, Timeout::NoWait), Err(OsalError::WouldBlock));
        os.mutex_unlock(m)?;
        assert_eq!(os.mutex_unlock(m), Err(OsalError::PermissionDenied));

        // 信号量：计数与上下界。
        let s = os.semaphore_create(1, 2)?;
        assert_eq!(os.semaphore_count(s)?, 1);
        os.semaphore_take(s, Timeout::NO_WAIT)?;
        assert_eq!(
            os.semaphore_take(s, Timeout::NO_WAIT),
            Err(OsalError::WouldBlock)
        );
        os.semaphore_give(s)?;
        os.semaphore_give(s)?;
        assert_eq!(os.semaphore_give(s), Err(OsalError::WouldBlock));
        assert_eq!(os.semaphore_count(s)?, 2);

        // 事件组：置位 / 等待 / 清位。
        let e = os.event_create()?;
        assert_eq!(
            os.event_try_wait(e, 0b10, WaitMode::All),
            Err(OsalError::WouldBlock)
        );
        assert_eq!(os.event_set(e, 0b10)?, 0);
        assert_eq!(os.event_try_wait(e, 0b10, WaitMode::Any)?, 0b10);
        assert_eq!(
            os.event_wait(e, 0b10, WaitMode::All, true, Timeout::NO_WAIT)?,
            0b10
        );
        assert_eq!(os.event_get(e)?, 0);

        // IPC：发一条、收一条、关闭后拒绝。
        let q = os.queue_create(4, 8)?;
        assert_eq!(os.queue_capacity(q)?, 4);
        assert_eq!(os.queue_slot_bytes(q)?, 8);
        os.queue_send(q, b"hello", Timeout::NO_WAIT)?;
        let mut buf = [0u8; 8];
        assert_eq!(os.queue_receive(q, &mut buf, Timeout::NO_WAIT)?, 5);
        assert_eq!(&buf[..5], b"hello");
        assert_eq!(
            os.queue_receive(q, &mut buf, Timeout::NO_WAIT),
            Err(OsalError::WouldBlock)
        );
        os.queue_close(q)?;
        assert_eq!(os.queue_try_send(q, b"x"), Err(OsalError::Closed));
        assert!(os.queue_stats(q)?.closed);
        os.queue_delete(q)?;

        // 内存：分配 → 长度 → 归还。
        let block = os.alloc(16, 4)?;
        assert_eq!(block.len(), 16);
        assert_eq!(block.align(), 4);
        os.free(block);

        // 诊断：日志、统计、任务枚举。
        os.log(LogLevel::Info, "happy path");
        let stats = os.system_stats();
        assert_eq!(stats.task_limit, MAX_SLOTS as u32);
        let mut infos = [TaskInfo::empty(); 2];
        assert_eq!(os.tasks(&mut infos), 0); // 任务已删除
        assert_eq!(os.task_info(task), Err(OsalError::InvalidHandle));
        os.reset_stats();
        Ok(())
    }

    let os = MockOs::full();
    use_everything(&os).expect("happy path must not fail");
}

#[test]
fn invalid_handles_are_rejected_everywhere() {
    let os = MockOs::full();
    let bogus = kestrel_osal::ObjectHandle::INVALID;

    assert_eq!(
        os.mutex_lock(kestrel_osal::MutexHandle::from_raw(bogus), Timeout::NO_WAIT),
        Err(OsalError::InvalidHandle)
    );
    assert_eq!(
        os.semaphore_count(SemaphoreHandle::from_raw(bogus)),
        Err(OsalError::InvalidHandle)
    );
    assert_eq!(
        os.event_get(kestrel_osal::EventHandle::from_raw(bogus)),
        Err(OsalError::InvalidHandle)
    );
    assert_eq!(
        os.queue_len(kestrel_osal::QueueHandle::from_raw(bogus)),
        Err(OsalError::InvalidHandle)
    );
    assert_eq!(
        os.task_delete(TaskHandle::from_raw(bogus)),
        Err(OsalError::InvalidHandle)
    );
}

#[test]
fn undeclared_capabilities_report_not_supported() {
    let os = MockOs::minimal();
    let caps = os.capabilities();

    assert!(!caps.contains(Capabilities::MUTEX));
    assert_eq!(os.mutex_create(), Err(OsalError::NotSupported));
    assert_eq!(os.semaphore_create(0, 1), Err(OsalError::NotSupported));
    assert_eq!(os.event_create(), Err(OsalError::NotSupported));
    assert_eq!(os.queue_create(1, 4), Err(OsalError::NotSupported));
    assert!(matches!(
        os.alloc(8, 4),
        Err(OsalError::NotSupported)
    ));
    assert_eq!(
        os.task_set_priority(
            TaskHandle::from_raw(kestrel_osal::ObjectHandle::new(0, 0)),
            Priority::new(1)
        ),
        Err(OsalError::NotSupported)
    );
    let mut infos = [TaskInfo::empty(); 1];
    assert_eq!(os.tasks(&mut infos), 0);
}

#[test]
fn timeout_semantics_are_uniform() {
    let os = MockOs::full();
    let q = os.queue_create(4, 8).expect("queue");
    let mut buf = [0u8; 8];

    // 空队列：NoWait→WouldBlock，Finite→Timeout。
    assert_eq!(
        os.queue_receive(q, &mut buf, Timeout::NO_WAIT),
        Err(OsalError::WouldBlock)
    );
    assert_eq!(
        os.queue_receive(q, &mut buf, Timeout::from_millis(5)),
        Err(OsalError::Timeout)
    );
    // Finite(0) 必须等价于 NoWait（适配器负责归一化）。
    let zero = Timeout::Finite(Duration::ZERO);
    assert!(zero.is_no_wait());
    assert_eq!(os.queue_receive(q, &mut buf, zero), Err(OsalError::WouldBlock));

    // 被占用的互斥锁：同一套超时语义。
    let m = os.mutex_create().expect("mutex");
    os.mutex_lock(m, Timeout::NO_WAIT).expect("lock");
    assert_eq!(
        os.mutex_lock(m, Timeout::from_millis(5)),
        Err(OsalError::Timeout)
    );
}

#[test]
fn delay_from_isr_is_wrong_context() {
    let os = MockOs::full();
    os.in_isr.store(true, Ordering::Relaxed);
    assert!(os.in_isr());
    assert!(!os.in_task());
    assert_eq!(
        os.delay(Duration::from_millis(1)),
        Err(OsalError::WrongContext)
    );
    assert_eq!(os.task_yield(), Err(OsalError::WrongContext));
    assert!(os.task_self().is_none());
    os.in_isr.store(false, Ordering::Relaxed);
    assert!(os.task_self().is_some());

    // Mutex 解锁属于任务所有权操作，不允许从 ISR 执行。
    let mutex = os.mutex_create().expect("mutex");
    os.mutex_lock(mutex, Timeout::NO_WAIT).expect("lock");
    os.in_isr.store(true, Ordering::Relaxed);
    assert_eq!(os.mutex_unlock(mutex), Err(OsalError::WrongContext));
    os.in_isr.store(false, Ordering::Relaxed);
    os.mutex_unlock(mutex).expect("task context unlock");
}

#[test]
fn audit_reports_capability_dependency_violations() {
    // 声明了 IPC_CLOSE 却没有 IPC：依赖不闭合，审计必须报出（而不是只怪罪 mandatory）。
    let os = MockOs::with_caps(Capabilities::MANDATORY | Capabilities::IPC_CLOSE, false);
    let report = audit(&os);
    let failures: Vec<&'static str> = report.failures().collect();
    assert!(!report.is_ok(), "unclosed dependency must fail the audit");
    assert!(
        failures.iter().any(|f| f.contains("dependency")),
        "dependency violation must be reported explicitly: {failures:?}"
    );

    // 声明了 MUTEX_PRIORITY_INHERITANCE 却没有 MUTEX：同样必须报出。
    let os = MockOs::with_caps(Capabilities::MANDATORY | Capabilities::MUTEX_PRIORITY_INHERITANCE, false);
    let report = audit(&os);
    let failures: Vec<&'static str> = report.failures().collect();
    assert!(
        failures.iter().any(|f| f.contains("dependency")),
        "priority-inheritance without mutex must be reported: {failures:?}"
    );

    // 补上前置能力后依赖闭合，审计恢复通过。
    let os = MockOs::with_caps(Capabilities::MANDATORY | Capabilities::IPC | Capabilities::IPC_CLOSE, false);
    let report = audit(&os);
    let failures: Vec<&'static str> = report.failures().collect();
    assert!(report.is_ok(), "closed dependency set must pass: {failures:?}");
}

#[test]
fn ipc_delete_gates_queue_delete() {
    // 未声明 IPC_DELETE（但声明了 IPC）：queue_delete 必须返回 NotSupported。
    let os = MockOs::with_caps(Capabilities::MANDATORY | Capabilities::IPC, false);
    let q = os.queue_create(4, 8).expect("queue");
    assert_eq!(os.queue_delete(q), Err(OsalError::NotSupported));
    // 句柄仍然有效（删除被拒不影响对象），关闭语义独立于删除语义。
    assert_eq!(os.queue_len(q), Ok(0));

    // MockOs 当前把能力检查放在句柄检查之前（这是本测试适配器的实现选择，
    // 契约尚未确立通用的判错优先级），因此无效句柄也先得到 NotSupported。
    assert_eq!(
        os.queue_delete(kestrel_osal::QueueHandle::from_raw(
            kestrel_osal::ObjectHandle::INVALID
        )),
        Err(OsalError::NotSupported)
    );

    // 声明 IPC_DELETE 后正常工作，且删除后句柄失效。
    let os = MockOs::full();
    let q = os.queue_create(4, 8).expect("queue");
    assert_eq!(os.queue_delete(q), Ok(()));
    assert_eq!(os.queue_len(q), Err(OsalError::InvalidHandle));
}
