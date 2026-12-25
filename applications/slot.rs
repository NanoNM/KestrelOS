//! `DeviceSlot<T>`：**应用层**的一次性设备句柄交接槽（M1.2）。
//!
//! 从 `applications/mod.rs` 拆出来（2026-12-26）：入口文件只应有 `main()` 与示例应用的挂载，
//! 通用基础设施放在独立模块里，方便多个示例/板级应用共用，也避免入口文件继续膨胀。
//!
//! # 语义（与 `hal::slot::SharedSlot<T>` 对照）
//!
//! | 类型 | 层 | 语义 | 成功后 | 典型用途 |
//! | --- | --- | --- | --- | --- |
//! | [`DeviceSlot<T>`] | Application | 一次性 **move 交接** | 值被 `take()` 到任务栈 | 独占句柄（I2C 总线、LED、按键…）交给对应任务 |
//! | `hal::slot::SharedSlot<T>` | HAL | **发布一次**、多任务共享 `&'static` | 值永久驻留，只能 `get()` | `SharedSpiBus` / `SharedI2c` 这类多设备共享总线 |
//!
//! 两者都保留、不合并（语义不同：一个把所有权移给任务，一个发布共享引用）。
//! 依旧存在安全问题
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU8, Ordering};

const SLOT_EMPTY: u8 = 0;
const SLOT_WRITING: u8 = 1;
const SLOT_FILLED: u8 = 2;
const SLOT_TAKEN: u8 = 3;
const SLOT_LEASED: u8 = 4;

/// 一个静态的**一次性设备句柄交接槽**：`Application` 把某个任务所需的唯一句柄 `put` 进来，该任务在
/// 入口处 `take` 一次，把句柄 move 到自己的栈上独占使用。
///
/// # 为什么不是"全局共享硬件资源"
///
/// - 一个槽只存**一个**句柄；没有 `&T` 共享访问接口（`lease` 仅供需要 `'static` 共享引用的总线
///   对象使用，进入 `LEASED` 后 `take` 永久失败）；
/// - `put`/`take` 各只成功一次（`AtomicU8` 状态机），任务拿到的句柄按值 move 走；
/// - 应用不声明 `static BOARD`/`static ALL_RESOURCES` 之类的聚合全局；槽是模块私有 `static`，
///   只被 `put` 方（`start()`）与其对应的那个任务入口引用。
///
/// # 边界
///
/// - `T` 必须是该任务专用的设备句柄类型（由应用代码写死，不经 `*mut u8` 类型擦除传递，因此没有
///   "类型不匹配"的 UB 入口）；任务入口忽略 `task_create` 的 `param`。
/// - 句柄一旦 `take` 到任务栈上，任务被 `task_terminate` 终止时栈上值不会 `Drop`（无 unwind）：
///   占用（引脚/外设/DMA/IRQ）直到复位才释放 —— 任务不得在持有设备句柄时自行终止；应用应在
///   设计上让持有设备句柄的任务常驻。
/// - 单核假设：状态机用 `AtomicU8` 即可（SMP 需跨核内存序约定，M1.2 不实现）。
pub struct DeviceSlot<T> {
    inner: UnsafeCell<Option<T>>,
    state: AtomicU8,
}

// SAFETY: `inner` 只在状态机允许的唯一一个窗口中访问：
// - `put`：`EMPTY -> WRITING` 的胜出者独占写入，写完后 `Release` 发布 `FILLED`；
// - `take`：`FILLED -> TAKEN` 的胜出者独占移出（`Acquire` 读取到写入的值）；
// - `lease`：`FILLED -> LEASED` 的胜出者发布共享引用，此后 `take`/`put` 永远失败。
// 三个转移互斥，因此同一时刻至多一个访问者拥有 `&mut`/所有权。
unsafe impl<T> Sync for DeviceSlot<T> {}

impl<T> DeviceSlot<T> {
    /// 新建空槽（`const`，用于模块私有 `static`）。
    pub const fn new() -> Self {
        Self {
            inner: UnsafeCell::new(None),
            state: AtomicU8::new(SLOT_EMPTY),
        }
    }
    /// 放入句柄：只能成功一次；返回 `true` 表示已交接。
    pub fn put(&'static self, value: T) -> bool {
        if self
            .state
            .compare_exchange(
                SLOT_EMPTY,
                SLOT_WRITING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return false;
        }
        // SAFETY: 状态机保证只有本次 put 在 WRITING 窗口内写入，且此后才发布 FILLED。
        unsafe {
            *self.inner.get() = Some(value);
        }
        self.state.store(SLOT_FILLED, Ordering::Release);
        true
    }
    /// 取出句柄（仅一次）：成功返回 `Some(T)` 并把所有权交给调用任务；第二次及以后返回 `None`。
    pub fn take(&'static self) -> Option<T> {
        if self
            .state
            .compare_exchange(SLOT_FILLED, SLOT_TAKEN, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return None;
        }
        // SAFETY: 状态机保证只有本次 take 能移出；写入方已 Release 发布 FILLED。
        unsafe { (*self.inner.get()).take() }
    }
    /// 借用为 `'static` 共享引用（用于需要 `'static` 存放的共享总线对象，如 `SharedSpiBus`）。
    /// 进入 `LEASED` 后 `take`/`put` 永久失败；只能成功一次。
    pub fn lease(&'static self) -> Option<&'static T> {
        if self
            .state
            .compare_exchange(
                SLOT_FILLED,
                SLOT_LEASED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return None;
        }
        // SAFETY: 状态机保证对象不会被移出或覆盖；共享引用只读。
        unsafe { (*self.inner.get()).as_ref() }
    }
    /// 槽是否已放入句柄（诊断/自测用）。
    pub fn is_filled(&self) -> bool {
        self.state.load(Ordering::Acquire) == SLOT_FILLED
    }
}
