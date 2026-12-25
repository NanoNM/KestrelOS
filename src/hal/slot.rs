//! # M3-4-C（C2）：一次性发布、多任务共享引用的静态槽 [`SharedSlot<T>`]
//!
//! # 为什么需要它
//!
//! 一条共享总线（[`super::spi::SharedSpiBus`] / [`super::i2c::SharedI2c`]）要交给多个任务使用，
//! 必须放在 `static` 上。此前应用层只有 `applications::DeviceSlot<T>`（现定义在 `applications/slot.rs`），但那是 **Application 层**
//! 的"一次性 move 交接"（`put` → 某个任务 `take` 到自己栈上）；HAL / Board / 驱动**不得**依赖
//! `applications::`。本类型补的就是这个缺口：**发布一次 → 之后只能取 `&'static` 共享引用**。
//!
//! # 与 `DeviceSlot<T>` 的语义区别（两者都保留，不合并）
//!
//! | 类型 | 层 | 语义 | 成功后 | 典型用途 |
//! | --- | --- | --- | --- | --- |
//! | `applications::DeviceSlot<T>` | Application | 一次性 **move 交接** | 值被 `take()` 到任务栈 | LED / 按键等独占句柄交给对应任务 |
//! | [`SharedSlot<T>`] | HAL | **发布一次**、多任务共享 `&'static` | 值永久驻留，只能 `get()` | `SharedSpiBus` / `SharedI2c` 这类多设备共享总线 |
//!
//! # 状态机与内存序（为什么没有 UB）
//!
//! `EMPTY →(CAS)` `WRITING` →(store Release) `PUBLISHED`：
//!
//! - `publish` 只有 CAS 胜出者进入 `WRITING` 并在窗口内写入 `Some(value)`，写完才 `Release` 发布
//!   `PUBLISHED`；
//! - `get` 只在 `Acquire` 读到 `PUBLISHED` 后才返回引用，因此必然看到完整的值；
//! - 进入 `PUBLISHED` 后值不再被修改/移出（没有 `take`/`remove`），引用一直有效到程序结束。
//!
//! # 边界（如实）
//!
//! - **单核假设**：状态机用 `AtomicU8`（同 `DeviceSlot`）；SMP 需跨核可见性约定，未实现（见
//!   `docs/architecture/multicore-constraints.md`）。
//! - 槽容量只有 1 个值；发布失败（第二次 `publish`）返回 `false`，**不覆盖**已发布的值。
//! - 不提供"清空/重启"：设备模型要求句柄/总线对象一旦发布就与进程同寿命（要换对象需要复位）。
//! 依旧存在安全问题
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU8, Ordering};

const EMPTY: u8 = 0;
const WRITING: u8 = 1;
const PUBLISHED: u8 = 2;

/// 可在 `static` 中创建、一次性发布并共享引用的槽（见模块文档）。
pub struct SharedSlot<T> {
    inner: UnsafeCell<Option<T>>,
    state: AtomicU8,
}

// SAFETY: `inner` 只在 `EMPTY → WRITING` 的 CAS 胜出者手里被写一次；`PUBLISHED` 之后只读。
// `T: Send` 因为值从发布任务"移动"到槽（之后被其它任务共享读取）。`get` 返回 `&T`，因此
// 还要求 `T: Sync` 才能让引用被其它任务使用——由调用方在使用处保证（`get` 的 impl 块已加约束）。
unsafe impl<T: Send> Sync for SharedSlot<T> {}

impl<T> SharedSlot<T> {
    /// 新建空槽（`const`，可直接用于 `static`）。
    pub const fn new() -> Self {
        Self {
            inner: UnsafeCell::new(None),
            state: AtomicU8::new(EMPTY),
        }
    }

    /// 发布一个值：**只能成功一次**；已发布返回 `false`（不覆盖、不丢失原值）。
    pub fn publish(&'static self, value: T) -> bool {
        if self
            .state
            .compare_exchange(EMPTY, WRITING, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        // SAFETY: 状态机保证只有本次 `publish` 在 `WRITING` 窗口内写入。
        unsafe {
            *self.inner.get() = Some(value);
        }
        self.state.store(PUBLISHED, Ordering::Release);
        true
    }

    /// 是否已经发布。
    pub fn is_published(&self) -> bool {
        self.state.load(Ordering::Acquire) == PUBLISHED
    }
}

impl<T: Sync> SharedSlot<T> {
    /// 取 `'static` 共享引用；未发布返回 `None`（发布后恒为 `Some`）。
    pub fn get(&'static self) -> Option<&'static T> {
        if self.state.load(Ordering::Acquire) != PUBLISHED {
            return None;
        }
        // SAFETY: `PUBLISHED` 之后 `inner` 不再被修改，引用有效期到程序结束。
        unsafe { (*self.inner.get()).as_ref() }
    }
}

impl<T> Default for SharedSlot<T> {
    fn default() -> Self {
        Self::new()
    }
}
