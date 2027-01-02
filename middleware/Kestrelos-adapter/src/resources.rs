//! 共享资源管理：OSAL 句柄表 + 静态内核对象池。
//!
//! # 设计（Adapter guide.md §3.3）
//!
//! - **静态分配**：所有 OSAL 对象都存放在本模块的 `static` 池里，没有堆、没有全局
//!   allocator，容量在链接期确定。
//! - **句柄 = 槽位 + 代号（generation）**：句柄里的 `index` 是 OSAL 自己的槽位号，
//!   与内核下标/地址无固定关系；`generation` 在槽位释放时自增，用来识别陈旧句柄。
//! - **不只凭句柄判断对象有效性**：`Kernel` 互斥锁/信号量/事件组/队列没有"删除"接口，
//!   所以这些内核对象在池里**终生存在**（槽位一旦分配就永不回收）；Adapter 因此可以
//!   安全地把 `&'static` 内核对象带出临界区再调用阻塞接口。任务槽位会在任务退出/被
//!   删除时回收，用 generation 拒绝陈旧句柄。
//! - **并发**：所有表读写都在 `kernel::port::critical` 临界区内完成（单核 + 关中断 =
//!   相对任务/ISR 原子）。临界区里只做表操作，**绝不做阻塞调用**；阻塞类内核调用在
//!   临界区外进行，只在进入前取一次 `&'static` 对象引用与内核下标。
//!
//! 注意：临界区依赖 `port` 的 `irq_save/irq_restore` 钩子已安装（启动流程早期完成）。

use core::cell::UnsafeCell;

use kestrel_osal::{ObjectHandle, TaskHandle};

use kestrel::kernel::event::Event;
use kestrel::kernel::port;
use kestrel::kernel::sync::{Mutex, Semaphore};

/// OSAL 任务槽位数（内核应用任务池 7 块栈 + 1 个余量）。
pub const TASK_SLOTS: usize = 8;
/// 互斥锁槽位数。
pub const MUTEX_SLOTS: usize = 8;
/// 信号量槽位数。
pub const SEM_SLOTS: usize = 8;
/// 事件组槽位数。
pub const EVENT_SLOTS: usize = 8;

/// "内核任务下标尚未确定"的哨兵。
pub const NO_INDEX: usize = usize::MAX;

/// 临界区保护的可变单元。
///
/// `with` 是唯一的读写入口（内部用 `port::critical` 关中断）；`init` 只用于
/// "槽位尚未对外可见"时的一次性写入；`reference` 用于永久对象（槽位永不重建）。
pub struct SyncCell<T>(UnsafeCell<T>);

// SAFETY: 所有访问都通过 `port::critical`（单核关中断），或发生在对象对外可见前的
// 一次性初始化。
unsafe impl<T> Sync for SyncCell<T> {}

impl<T> SyncCell<T> {
    /// 构造（可直接写入 `static`）。
    pub const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }

    /// 在临界区内读写。**闭包内不得调用任何可能阻塞的内核接口**。
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        port::critical(|| {
            // SAFETY: 临界区内不存在其它访问者；单核上中断被屏蔽，故也不会被抢占。
            unsafe { f(&mut *self.0.get()) }
        })
    }

    /// 一次性写入（槽位对外可见之前）。
    pub fn init(&self, value: T) {
        self.with(|slot| *slot = value);
    }

    /// 取得永久对象的共享引用。
    ///
    /// 仅对"分配后永不重建"的池元素调用（信号量池）；`&'static self` 保证单元本身
    /// 是静态的。
    pub fn reference(&'static self) -> &'static T {
        // SAFETY: 槽位只在对外可见前写入一次；此后只有共享读取，内部状态由内核原子量
        // 与内核自己的临界区保护。
        unsafe { &*self.0.get() }
    }
}

/// 固定容量的带 generation 句柄表（用于互斥锁/信号量/事件组/队列）。
///
/// 与 `kestrel_osal::HandleTable` 的区别：这里用临界区而不是每槽原子量来实现
/// "校验 + 查询"的原子性，且支持按指定槽位预留（IPC 队列的槽位由形状决定）。
pub struct HandlePool<const N: usize> {
    state: SyncCell<[SlotState; N]>,
}

#[derive(Clone, Copy)]
struct SlotState {
    used: bool,
    generation: u32,
}

impl<const N: usize> HandlePool<N> {
    /// 空表。
    pub const fn new() -> Self {
        Self {
            state: SyncCell::new([SlotState {
                used: false,
                generation: 0,
            }; N]),
        }
    }

    /// 预留第一个空闲槽位。
    pub fn acquire(&self) -> Option<ObjectHandle> {
        self.state.with(|slots| {
            let index = slots.iter().position(|s| !s.used)?;
            let slot = &mut slots[index];
            slot.used = true;
            Some(ObjectHandle::new(index as u32, slot.generation))
        })
    }

    /// 预留指定槽位（已被占用时返回 `None`）。
    pub fn acquire_at(&self, index: usize) -> Option<ObjectHandle> {
        self.state.with(|slots| {
            let slot = slots.get_mut(index)?;
            if slot.used {
                return None;
            }
            slot.used = true;
            Some(ObjectHandle::new(index as u32, slot.generation))
        })
    }

    /// 释放槽位；陈旧/越界句柄返回 `false`。
    pub fn release(&self, handle: ObjectHandle) -> bool {
        self.state.with(|slots| {
            let Some(slot) = slots.get_mut(handle.index() as usize) else {
                return false;
            };
            if !slot.used || slot.generation != handle.generation() {
                return false;
            }
            slot.used = false;
            slot.generation = slot.generation.wrapping_add(1);
            true
        })
    }

    /// 句柄有效时返回其槽位号。
    pub fn slot_of(&self, handle: ObjectHandle) -> Option<usize> {
        let index = handle.index() as usize;
        self.state.with(|slots| {
            let slot = slots.get(index)?;
            (slot.used && slot.generation == handle.generation()).then_some(index)
        })
    }

    /// 是否有效。
    pub fn is_valid(&self, handle: ObjectHandle) -> bool {
        self.slot_of(handle).is_some()
    }

    /// 已占用槽位数。
    pub fn used(&self) -> usize {
        self.state.with(|slots| slots.iter().filter(|s| s.used).count())
    }
}

// ---------------------------------------------------------------------------
// 任务槽位表
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct TaskSlot {
    used: bool,
    generation: u32,
    /// 传给内核任务入口的标记值（`app_param`），每次创建唯一。
    marker: usize,
    /// OSAL 任务入口（`fn(usize)` 的地址）。
    entry: usize,
    /// 传给入口的参数。
    arg: usize,
    /// 对应内核任务下标；`NO_INDEX` = 尚未确定。
    kernel_index: usize,
}

impl TaskSlot {
    const EMPTY: Self = Self {
        used: false,
        generation: 0,
        marker: 0,
        entry: 0,
        arg: 0,
        kernel_index: NO_INDEX,
    };
}

/// 任务槽位表：OSAL 任务句柄 ↔ 内核任务下标。
pub struct TaskTable {
    slots: SyncCell<[TaskSlot; TASK_SLOTS]>,
    next_marker: SyncCell<usize>,
}

impl TaskTable {
    /// 空表。
    pub const fn new() -> Self {
        Self {
            slots: SyncCell::new([TaskSlot::EMPTY; TASK_SLOTS]),
            next_marker: SyncCell::new(1),
        }
    }

    /// 预留一个槽位并记录入口/参数，返回 `(句柄, 内核入口标记)`。
    pub fn acquire(&self, entry: usize, arg: usize) -> Option<(TaskHandle, usize)> {
        self.slots.with(|slots| {
            let index = slots.iter().position(|s| !s.used)?;
            let marker = self.next_marker.with(|n| {
                let m = *n;
                *n = n.wrapping_add(1);
                if *n == 0 {
                    *n = 1;
                }
                m
            });
            let slot = &mut slots[index];
            slot.used = true;
            slot.marker = marker;
            slot.entry = entry;
            slot.arg = arg;
            slot.kernel_index = NO_INDEX;
            Some((
                TaskHandle::from_raw(ObjectHandle::new(index as u32, slot.generation)),
                marker,
            ))
        })
    }

    /// 释放句柄对应槽位；陈旧句柄返回 `false`。
    pub fn release(&self, handle: TaskHandle) -> bool {
        self.slots.with(|slots| {
            let Some(slot) = slots.get_mut(handle.raw().index() as usize) else {
                return false;
            };
            if !slot.used || slot.generation != handle.raw().generation() {
                return false;
            }
            slot.used = false;
            slot.generation = slot.generation.wrapping_add(1);
            true
        })
    }

    fn slot_mut<'a>(slots: &'a mut [TaskSlot; TASK_SLOTS], handle: TaskHandle) -> Option<&'a mut TaskSlot> {
        let slot = slots.get_mut(handle.raw().index() as usize)?;
        if slot.used && slot.generation == handle.raw().generation() {
            Some(slot)
        } else {
            None
        }
    }

    /// 记录句柄对应的内核任务下标。
    pub fn set_kernel_index(&self, handle: TaskHandle, index: usize) -> bool {
        self.slots.with(|slots| match Self::slot_mut(slots, handle) {
            Some(slot) => {
                slot.kernel_index = index;
                true
            }
            None => false,
        })
    }

    /// 记录内核任务下标（按入口标记；供任务跳板在自身首次运行时调用）。
    pub fn set_kernel_index_by_marker(&self, marker: usize, index: usize) -> bool {
        self.slots.with(|slots| {
            for slot in slots.iter_mut() {
                if slot.used && slot.marker == marker {
                    slot.kernel_index = index;
                    return true;
                }
            }
            false
        })
    }

    /// 句柄对应的内核任务下标（已知时）。
    pub fn kernel_index(&self, handle: TaskHandle) -> Option<usize> {
        self.slots.with(|slots| {
            let slot = slots.get(handle.raw().index() as usize)?;
            if !slot.used || slot.generation != handle.raw().generation() {
                return None;
            }
            (slot.kernel_index != NO_INDEX).then_some(slot.kernel_index)
        })
    }

    /// 句柄对应的入口标记。
    pub fn marker(&self, handle: TaskHandle) -> Option<usize> {
        self.slots.with(|slots| {
            let slot = slots.get(handle.raw().index() as usize)?;
            (slot.used && slot.generation == handle.raw().generation()).then_some(slot.marker)
        })
    }

    /// 按内核下标反查 OSAL 任务句柄（系统任务没有句柄 → `None`）。
    pub fn find_by_kernel(&self, index: usize) -> Option<TaskHandle> {
        self.slots.with(|slots| {
            slots
                .iter()
                .enumerate()
                .find(|(_, s)| s.used && s.kernel_index == index)
                .map(|(i, s)| TaskHandle::from_raw(ObjectHandle::new(i as u32, s.generation)))
        })
    }

    /// 跳板查入口/参数：按标记找槽位，返回 `(entry, arg)`。
    pub fn lookup_by_marker(&self, marker: usize) -> Option<(usize, usize)> {
        self.slots.with(|slots| {
            slots
                .iter()
                .find(|s| s.used && s.marker == marker)
                .map(|s| (s.entry, s.arg))
        })
    }

    /// 跳板/任务退出时按标记释放槽位。
    pub fn release_by_marker(&self, marker: usize) -> bool {
        self.slots.with(|slots| {
            for slot in slots.iter_mut() {
                if slot.used && slot.marker == marker {
                    slot.used = false;
                    slot.generation = slot.generation.wrapping_add(1);
                    return true;
                }
            }
            false
        })
    }

    /// 已占用槽位数。
    pub fn used(&self) -> usize {
        self.slots.with(|slots| slots.iter().filter(|s| s.used).count())
    }
}

// ---------------------------------------------------------------------------
// 静态池
// ---------------------------------------------------------------------------

/// OSAL 任务槽位表。
pub static TASKS: TaskTable = TaskTable::new();
/// 互斥锁句柄表。
pub static MUTEXES: HandlePool<MUTEX_SLOTS> = HandlePool::new();
/// 信号量句柄表。
pub static SEMAPHORES: HandlePool<SEM_SLOTS> = HandlePool::new();
/// 事件组句柄表。
pub static EVENTS: HandlePool<EVENT_SLOTS> = HandlePool::new();

/// 互斥锁内核对象池（`const fn new()`，直接放静态区）。
pub static MUTEX_POOL: [Mutex; MUTEX_SLOTS] = [const { Mutex::new() }; MUTEX_SLOTS];
/// 信号量内核对象池（计数在创建时写入，见 `sync::semaphore_create`）。
pub static SEMAPHORE_POOL: [SyncCell<Semaphore>; SEM_SLOTS] =
    [const { SyncCell::new(Semaphore::new(0)) }; SEM_SLOTS];
/// 信号量的 OSAL 上限（内核信号量没有上限，由 Adapter 在 `give` 时强制）。
pub static SEMAPHORE_MAX: SyncCell<[u32; SEM_SLOTS]> = SyncCell::new([0; SEM_SLOTS]);
/// 事件组内核对象池。
pub static EVENT_POOL: [Event; EVENT_SLOTS] = [const { Event::new() }; EVENT_SLOTS];

/// 当前内核任务下标。
#[inline]
pub fn current_task_index() -> usize {
    kestrel::kernel::sched::current_index()
}

/// 当前是否在 ISR（内核端口钩子；未注册时恒 `false`）。
#[inline]
pub fn in_isr() -> bool {
    port::in_isr()
}
