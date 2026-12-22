//! 统一等待模型（M3-2）：等待/唤醒/超时的公共入口。
//!
//! # 模型（所有可等待对象共用）
//!
//! 1. **检查条件 → 登记等待位图 → 阻塞当前任务** 三步必须在**同一个 `port::critical`** 内完成
//!    （否则存在丢唤醒窗口）；
//! 2. 等待位图是 `u32` 的"任务下标位图"（`bit i` = 任务 i 正在等该对象），
//!    并用 [`crate::kernel::waitreg`] 登记 `clear_waiter`，以便任务被**终止**时把它摘掉；
//! 3. 事件发生时由对象调用 [`wake_one`] / [`wake_all`] 选择"有效优先级最高"的等待者唤醒；
//! 4. 被唤醒的任务回到调用点后**先清自己的位再重试条件**（防虚假唤醒 / 被更高优先级抢占后状态已变）；
//! 5. 超时用绝对 tick（[`deadline_of`]），唤醒后由 [`remaining_ticks`] 判断是否到期。
//!
//! 已有原语（`Queue`/`Semaphore`/`Mutex`）沿用同一纪律；M3-2 新增的 `Event`/`Mailbox` 直接复用本模块。
//!
//! # ISR 规则
//!
//! 中断上下文**只能**做无阻塞操作（如 `try_*`/`set`/`give`），不得调用会阻塞的等待 API；
//! 是否在 ISR 由 [`crate::kernel::port::in_isr`] 判断（由端口安装）。

use core::sync::atomic::{AtomicU32, Ordering};

use crate::kernel::ipc::{Timeout, WaitError};
use crate::kernel::port;
use crate::kernel::sched;
use crate::kernel::task::WaitKind;
use crate::kernel::time;
use crate::kernel::waitreg;

/// 计算绝对截止 tick；`None` 表示无限等待（`Timeout::Forever`）。
#[inline]
pub fn deadline_of(timeout: Timeout) -> Option<u32> {
    match timeout {
        Timeout::Immediate => Some(time::ticks()),
        Timeout::Ticks(n) => Some(time::ticks().wrapping_add(n).max(1)),
        Timeout::Forever => None,
    }
}

/// 由截止 tick 计算本次阻塞的 `timeout_ticks` 参数：`Some(n)` 表示还可以等 `n` 拍
/// （`0` = 无限等待，与 `sched::block_current` 约定一致）；`None` = 已到期。
#[inline]
pub fn remaining_ticks(deadline: Option<u32>) -> Option<u32> {
    match deadline {
        None => Some(0),
        Some(d) => {
            let now = time::ticks();
            if sched::deadline_reached(now, d) {
                None
            } else {
                Some(d.wrapping_sub(now).max(1))
            }
        }
    }
}

/// 在调用方已进入临界区的前提下，把当前任务登记进 `bitmap` 并阻塞。
///
/// `obj` 是等待对象地址（供 [`crate::kernel::sched::terminate`] 经 `waitreg` 清理等待位），
/// `clear` 是该对象的等待位清除函数。返回后当前任务已被挂起；恢复执行由调用方的循环重试条件。
pub fn arm_wait(
    bitmap: &AtomicU32,
    obj: usize,
    clear: ClearWaiterFn,
    kind: WaitKind,
    timeout_ticks: u32,
) {
    let me = sched::current_index();
    debug_assert!(
        me < 32,
        "{}",
        crate::text::ASSERT_WAITER_INDEX
    );
    bitmap.fetch_or(1u32 << me, Ordering::AcqRel);
    waitreg::register(obj, clear);
    sched::block_current(kind, timeout_ticks, obj);
}

/// 从等待位图里摘掉当前任务的位（在临界区内调用）。
pub fn disarm_wait(bitmap: &AtomicU32) {
    let me = sched::current_index();
    port::critical(|| {
        bitmap.fetch_and(!(1u32 << me), Ordering::AcqRel);
    });
}

/// 唤醒 `bitmap` 中有效优先级最高的等待者（无等待者返回 `None`）。
///
/// 必须在临界区内调用（或在中断上下文里、且该中断不会被本对象的临界区打断）。
pub fn wake_one(bitmap: &AtomicU32) -> Option<usize> {
    let mask = bitmap.load(Ordering::Acquire);
    if mask == 0 {
        return None;
    }
    sched::wake_highest_waiter(mask)
}

/// 唤醒 `bitmap` 中的全部等待者（各自回到调用点重试条件）。
pub fn wake_all(bitmap: &AtomicU32) {
    let mask = bitmap.load(Ordering::Acquire);
    if mask != 0 {
        sched::wake_all(mask);
    }
}

/// 等待对象提供的"清除等待位"函数类型（与 `waitreg::ClearWaiterFn` 同形）。
pub type ClearWaiterFn = waitreg::ClearWaiterFn;

/// 统一返回类型别名（事件/邮箱的阻塞 API 使用）。
pub type WaitResult<T> = Result<T, WaitError>;
