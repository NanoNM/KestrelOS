//! 等待对象登记表（KI-032）：让调度器能在**终止一个阻塞中的任务**时，把它从所等待对象的
//! 等待位图里摘掉——而不需要内核调度器认识队列/信号量/互斥锁的具体类型。
//!
//! # 为什么需要
//!
//! 阻塞任务的下标会出现在某个可等待对象（`ipc::Queue` 的 `send_waiters`/`recv_waiters`、
//! `sync::Semaphore` / `MutexCore` 的 `waiters`）的位图里。任务自己醒来时会清掉自己的位；
//! 但"被别的任务删除"时它没有机会运行。若不清，对象之后仍可能把它选为等待者并"唤醒"一个
//! 已退役的任务（消息/信号量名额被交给不会运行的人）。
//!
//! 做法：对象在**登记等待者时**把自己的地址与一个清除函数的指针登记进本表（惰性、幂等）。
//! `sched::terminate(index)` 只需按任务的 `wait_obj` 地址查表调用清除函数即可。
//! 表里只存 `static` 对象的地址（队列/信号量/互斥锁都是 `static`），永不释放。
//!
//! 与 `sync::TRACKED_MUTEXES` 同一思路（那张表用于"代任务释放它持有的锁"）。

use core::sync::atomic::{AtomicUsize, Ordering};

/// 清除函数：参数 `(对象地址, 要摘掉的任务下标)`。
pub type ClearWaiterFn = fn(usize, usize);

/// 最多登记的可等待对象数（远超当前内核自带的静态队列/信号量/互斥锁数）。
///
/// M3-4-C 起 32 → 48：自测里新增的静态等待对象（互斥锁/信号量，每对象一格、只追加不回收）
/// 把 32 格占满后，新对象的 `register` 被静默忽略 → 终止一个阻塞在该对象上的任务时它的等待位
/// 残留，名额可能被"交给"已退役任务（QEMU ARM 首次实测：`api.task_terminate_other` 的
/// `dead_not_woken=false`）。两表都是 `AtomicUsize`，48 格 = 384 B 静态 RAM。
pub const MAX_WAIT_OBJECTS: usize = 48;

static OBJECTS: [AtomicUsize; MAX_WAIT_OBJECTS] = [const { AtomicUsize::new(0) }; MAX_WAIT_OBJECTS];
static CLEARERS: [AtomicUsize; MAX_WAIT_OBJECTS] = [const { AtomicUsize::new(0) }; MAX_WAIT_OBJECTS];

/// 幂等登记：`obj` 已登记则什么也不做；表满则忽略（最坏情况是终止阻塞任务时它的等待位残留）。
#[inline]
pub fn register(obj: usize, clear: ClearWaiterFn) {
    if obj == 0 {
        return;
    }
    let f = clear as usize;
    let mut i = 0;
    while i < MAX_WAIT_OBJECTS {
        let cur = OBJECTS[i].load(Ordering::Acquire);
        if cur == obj {
            return;
        }
        if cur == 0 {
            if OBJECTS[i]
                .compare_exchange(0, obj, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                CLEARERS[i].store(f, Ordering::Release);
                return;
            }
            // 竞争失败：重新读该槽（它现在是别人）→ 继续循环。
            continue;
        }
        i += 1;
    }
}

/// 从对象 `obj` 的等待位图里摘掉任务 `index`。找不到对象（未登记/已为 0）返回 `false`。
pub fn clear_waiter(obj: usize, index: usize) -> bool {
    if obj == 0 {
        return false;
    }
    let mut i = 0;
    while i < MAX_WAIT_OBJECTS {
        if OBJECTS[i].load(Ordering::Acquire) == obj {
            let f = CLEARERS[i].load(Ordering::Acquire);
            if f != 0 {
                // SAFETY: `f` 只会由本模块的 `register` 写入某个 `ClearWaiterFn` 的函数指针。
                let clear: ClearWaiterFn = unsafe { core::mem::transmute::<usize, ClearWaiterFn>(f) };
                clear(obj, index);
                return true;
            }
        }
        i += 1;
    }
    false
}

/// 已登记的对象数（诊断用）。
pub fn registered_count() -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < MAX_WAIT_OBJECTS {
        if OBJECTS[i].load(Ordering::Acquire) != 0 {
            n += 1;
        }
        i += 1;
    }
    n
}
