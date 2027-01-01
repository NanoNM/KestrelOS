//! OSAL 公共基础类型：对象句柄、句柄表、瞬时时间与任务状态。
//!
//! 这些类型都是 **纯数据**，不包含任何具体 OS 的类型或地址。
//! 句柄只携带 OSAL 自己分配的 `(index, generation)`，适配器不得把内核对象指针
//! 或内核下标直接塞进句柄对外暴露（见 `design.md` §5）。

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use core::time::Duration;

/// 对象句柄的公共部分。
///
/// - `index`：适配器内部槽位号，**不透明**，不承诺与任何内核下标或地址同义；
/// - `generation`：槽位代号，每次释放自增，用于识别"陈旧句柄"（见
///   [`HandleTable`]）。
///
/// 构造句柄是 **Adapter 的职责**；Middleware 只能把拿到的句柄原样传回。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObjectHandle {
    index: u32,
    generation: u32,
}

impl ObjectHandle {
    /// "无句柄"哨兵。
    ///
    /// 任何接受句柄的 OSAL 接口收到它，都必须返回 [`crate::OsalError::InvalidHandle`]。
    /// 适配器也可以用它在自己的表里表示空槽位。
    pub const INVALID: Self = Self {
        index: u32::MAX,
        generation: u32::MAX,
    };

    /// 由适配器构造句柄（`index`/`generation` 由适配器分配）。
    ///
    /// 这一构造器对内不可封装：适配器不在本 crate 内，必须能把内部槽位包装成句柄。
    /// 契约只要求：`index`/`generation` 是 **OSAL 自己的编号**，不得解释为内核地址。
    pub const fn new(index: u32, generation: u32) -> Self {
        Self { index, generation }
    }

    /// 槽位号（不透明）。
    pub const fn index(self) -> u32 {
        self.index
    }

    /// 槽位代号（不透明）。
    pub const fn generation(self) -> u32 {
        self.generation
    }

    /// 是否是 [`ObjectHandle::INVALID`]。
    pub const fn is_invalid(self) -> bool {
        self.index == Self::INVALID.index && self.generation == Self::INVALID.generation
    }
}

/// 定义"强类型句柄"：在公共句柄外面套一层类型，防止把互斥锁句柄传给队列接口。
macro_rules! typed_handle {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name(ObjectHandle);

        impl $name {
            /// 由适配器把公共句柄包装成强类型句柄。
            pub const fn from_raw(raw: ObjectHandle) -> Self {
                Self(raw)
            }

            /// 取出底层公共句柄。
            pub const fn raw(self) -> ObjectHandle {
                self.0
            }
        }
    };
}

typed_handle!(
    /// 任务句柄。
    TaskHandle
);
typed_handle!(
    /// 互斥锁句柄。
    MutexHandle
);
typed_handle!(
    /// 信号量句柄。
    SemaphoreHandle
);
typed_handle!(
    /// 事件组句柄。
    EventHandle
);
typed_handle!(
    /// 消息队列句柄。
    QueueHandle
);

/// 适配器可复用的句柄槽位表（**参考实现**，不是契约的一部分）。
///
/// 用途：把适配器内部的固定长度对象池（KestrelOS 的静态对象、FreeRTOS 的句柄池等）
/// 映射成带代号（generation）的 [`ObjectHandle`]，从而让"对象已释放但句柄仍在用"
/// 能被识别成 [`crate::OsalError::InvalidHandle`]，而不是用到错误对象。
///
/// 性质：
///
/// - 固定容量 `N`，无动态内存；`const fn new()` → 可直接写成 `static`；
/// - 并发安全：`acquire`/`release`/`is_valid` 都只做原子操作，可在任务与 ISR 中调用；
/// - `generation` 在**释放时**自增，因此旧句柄立刻失效；`u32` 回绕后理论上存在
///   与旧句柄重合的可能（需要 2^32 次复用同一槽位）。
///
/// 时钟/临界区都不需要：全部状态就是每槽一个 `AtomicBool` + 一个 `AtomicU32`。
///
/// 适配器可以完全不用它，自己实现等效表；本表只是避免每个 Adapter 重复造轮子。
pub struct HandleTable<const N: usize> {
    in_use: [AtomicBool; N],
    generation: [AtomicU32; N],
}

impl<const N: usize> HandleTable<N> {
    /// 构造一张空表（可直接作为 `static`）。
    pub const fn new() -> Self {
        Self {
            in_use: [const { AtomicBool::new(false) }; N],
            generation: [const { AtomicU32::new(0) }; N],
        }
    }

    /// 表的容量。
    pub const fn capacity(&self) -> usize {
        N
    }

    /// 当前占用槽位数（扫描，O(N)）。
    pub fn used(&self) -> usize {
        let mut n = 0;
        for i in 0..N {
            if self.in_use[i].load(Ordering::Acquire) {
                n += 1;
            }
        }
        n
    }

    /// 分配一个槽位；表满返回 `None`。
    ///
    /// 适配器在分配失败时应把 `None` 映射成 [`crate::OsalError::ResourceExhausted`]。
    pub fn acquire(&self) -> Option<ObjectHandle> {
        for i in 0..N {
            // 只有 0→1 的那一方拿到槽位，因此随后读到的 generation 一定已被释放方自增过。
            if self.in_use[i]
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                let generation = self.generation[i].load(Ordering::Acquire);
                return Some(ObjectHandle::new(i as u32, generation));
            }
        }
        None
    }

    /// 释放句柄对应的槽位。
    ///
    /// 返回 `true` 表示确实由本次调用释放；`false` 表示句柄无效/陈旧（重复释放、
    /// 越界、代号不匹配），适配器应据此返回 [`crate::OsalError::InvalidHandle`]。
    ///
    /// 顺序很重要：**先自增 generation（槽位仍标记占用），再清占用位**。
    /// 若反过来，并发 `acquire` 可能抢到槽位却读到旧的 generation，拿到一个
    /// 立刻失效的句柄。
    pub fn release(&self, handle: ObjectHandle) -> bool {
        let i = handle.index() as usize;
        if i >= N {
            return false;
        }
        let current = self.generation[i].load(Ordering::Acquire);
        if handle.generation() != current {
            return false;
        }
        if self.generation[i]
            .compare_exchange(current, current.wrapping_add(1), Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            // 另一个执行流已经释放（或已代为释放）同一个槽位。
            return false;
        }
        self.in_use[i].store(false, Ordering::Release);
        true
    }

    /// 句柄是否仍然有效（槽位在占用 **且** 代号匹配）。
    ///
    /// 适配器在每个接口入口做这次校验，即可统一把陈旧句柄变成 `InvalidHandle`。
    pub fn is_valid(&self, handle: ObjectHandle) -> bool {
        let i = handle.index() as usize;
        if i >= N {
            return false;
        }
        self.in_use[i].load(Ordering::Acquire)
            && self.generation[i].load(Ordering::Acquire) == handle.generation()
    }
}

impl<const N: usize> Default for HandleTable<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> core::fmt::Debug for HandleTable<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("HandleTable")
            .field("capacity", &N)
            .field("used", &self.used())
            .finish()
    }
}

/// OSAL 单调瞬时时间点。
///
/// 单位固定为 **微秒**，原点由适配器定义（通常为启动时刻），语义要求：
///
/// - 单调不减：`now()` 连续两次调用满足 `later >= earlier`；
/// - 不承诺与墙钟/日历时间对齐；
/// - `u64` 微秒可表示约 584 个世纪，不考虑回绕；
/// - 精度由 [`crate::TimeOps::resolution`] 声明，不承诺微秒级真实分辨率。
///
/// 跨 OS 的要点：`core::time::Instant` 在 `no_std` 下不可用，因此 OSAL 自带这一类型，
/// 由适配器从内核节拍/高分辨率计数器扩展成 `u64` 微秒（见 `design.md` §7）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instant(u64);

impl Instant {
    /// 原点（0 微秒）。
    pub const ZERO: Self = Self(0);

    /// 由微秒数构造。
    pub const fn from_micros(micros: u64) -> Self {
        Self(micros)
    }

    /// 微秒数。
    pub const fn micros(self) -> u64 {
        self.0
    }

    /// 加一个时长；溢出时饱和到 `u64::MAX` 微秒。
    pub const fn saturating_add(self, duration: Duration) -> Self {
        let add = duration.as_micros();
        let add = if add > u64::MAX as u128 {
            u64::MAX
        } else {
            add as u64
        };
        match self.0.checked_add(add) {
            Some(sum) => Self(sum),
            None => Self(u64::MAX),
        }
    }

    /// 从 `self` 到 `later` 经过的时长。
    ///
    /// 用回绕减法：要求两次采样间隔小于 2^63 微秒（约 29 万年），否则结果会失真。
    /// 若 `later` 早于 `self`（适配器违反单调性），返回 `Duration::ZERO` 而不是回绕成
    /// 一个巨大的值——让违反单调性的后果是"看起来没走时间"，而不是"看起来过了很久"。
    pub fn elapsed_to(self, later: Self) -> Duration {
        if later.0 < self.0 {
            return Duration::ZERO;
        }
        Duration::from_micros(later.0 - self.0)
    }
}

/// 任务运行状态（跨 OS 归一化）。
///
/// KestrelOS 的 `kernel::task::TaskState` 恰好是这四态；其它 OS 若有 `Suspended`
/// 之类的状态，适配器映射到最接近的一态并在文档中记录（见 `design.md` §7）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskState {
    /// 已创建但尚未参与调度（或已退出待回收）。
    Dormant,
    /// 就绪，等待 CPU。
    Ready,
    /// 正在 CPU 上运行（任一时刻至多一个）。
    Running,
    /// 阻塞中（等延时、等队列、等锁、等信号量、等事件）。
    Blocked,
}

impl TaskState {
    /// 稳定的短名（诊断输出用，不随语言/版本变化）。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dormant => "DORMANT",
            Self::Ready => "READY",
            Self::Running => "RUNNING",
            Self::Blocked => "BLOCKED",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_handle_is_recognised() {
        assert!(ObjectHandle::INVALID.is_invalid());
        assert!(!ObjectHandle::new(0, 0).is_invalid());
    }

    #[test]
    fn typed_handle_round_trips() {
        let raw = ObjectHandle::new(7, 3);
        let task = TaskHandle::from_raw(raw);
        assert_eq!(task.raw(), raw);
        assert_eq!(task, TaskHandle::from_raw(raw));
        assert_ne!(task, TaskHandle::from_raw(ObjectHandle::new(7, 4)));
    }

    #[test]
    fn handle_table_allocates_and_invalidates() {
        let table: HandleTable<4> = HandleTable::new();
        assert_eq!(table.capacity(), 4);
        assert_eq!(table.used(), 0);

        let a = table.acquire().expect("table has room");
        let b = table.acquire().expect("table has room");
        assert_ne!(a, b);
        assert!(table.is_valid(a));
        assert!(table.is_valid(b));
        assert_eq!(table.used(), 2);

        assert!(table.release(a));
        // 被释放的句柄立刻失效；重复释放必须失败。
        assert!(!table.is_valid(a));
        assert!(!table.release(a));
        assert!(table.is_valid(b));

        // 再次分配同一槽位会得到新的 generation。
        let c = table.acquire().expect("table has room");
        assert_eq!(c.index(), a.index());
        assert_ne!(c.generation(), a.generation());
        assert!(!table.is_valid(a));
        assert!(table.is_valid(c));
    }

    #[test]
    fn handle_table_reports_exhaustion() {
        let table: HandleTable<1> = HandleTable::new();
        let a = table.acquire().expect("table has room");
        assert!(table.acquire().is_none());
        assert!(table.release(a));
        assert!(table.acquire().is_some());
    }

    #[test]
    fn handle_table_rejects_out_of_range_handles() {
        let table: HandleTable<2> = HandleTable::new();
        let bogus = ObjectHandle::new(5, 0);
        assert!(!table.is_valid(bogus));
        assert!(!table.release(bogus));
        assert!(!table.is_valid(ObjectHandle::INVALID));
        assert!(!table.release(ObjectHandle::INVALID));
    }

    #[test]
    fn instant_is_monotonic_and_saturating() {
        let a = Instant::from_micros(1_000);
        let b = Instant::from_micros(3_500);
        assert_eq!(a.elapsed_to(b), Duration::from_micros(2_500));
        // 逆序不得产生"巨大经过时间"。
        assert_eq!(b.elapsed_to(a), Duration::ZERO);
        assert_eq!(a, a);
        assert!(a < b);

        // 饱和而不是回绕。
        let near_max = Instant::from_micros(u64::MAX - 1);
        assert_eq!(
            near_max.saturating_add(Duration::from_micros(10)),
            Instant::from_micros(u64::MAX)
        );
        assert_eq!(
            Instant::from_micros(u64::MAX).saturating_add(Duration::from_micros(1)),
            Instant::from_micros(u64::MAX)
        );
    }

    #[test]
    fn task_state_names_are_stable() {
        assert_eq!(TaskState::Running.as_str(), "RUNNING");
        assert_eq!(TaskState::Dormant.as_str(), "DORMANT");
    }
}
