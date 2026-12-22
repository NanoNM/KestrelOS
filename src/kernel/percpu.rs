//! 每核状态抽象（M3-2）：`PerCpu<T>` 与核标识。
//!
//! # 为什么现在就要它
//!
//! M1/M2 把若干"语义上每核一份"的状态写成了全局单例：调度器的当前任务/就绪位图/任务计数、
//! 端口层钩子的临界区深度与切换挂起标志。单核（`N=1`）时行为等价，但这些字段一旦被其他核
//! 访问，语义就不再成立（见 `docs/architecture/multicore-constraints.md` C1/C2/C4）。
//!
//! 本模块提供**最小可扩展形态**：
//!
//! - [`PerCpu<T>`]：每核一份的静态容器，当前 `N = [`MAX_CPUS`] = 1`；
//! - [`cpu_id`]：当前执行核编号，默认 `0`；端口可用 [`install_cpu_id`] 安装真实来源。
//!
//! # 边界（如实）
//!
//! - 这**不是** SMP 实现：没有核间中断、没有跨核锁、没有每核栈/MPU 切换；
//! - `PerCpu<T>` 只表达"每核一份"的存放与访问；跨核互斥仍由将来的跨核锁承担（C3）；
//! - 现有多核前仍为单核：`get_for(cpu)` 在 `N=1` 时只接受 0，其他值返回当前槽（并 debug_assert）。

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicUsize, Ordering};

/// 当前支持的核数。M3 只有 1 个核；SMP 实现时改这里并注册真实 `cpu_id` 来源。
pub const MAX_CPUS: usize = 1;

static CPU_ID_HOOK: AtomicUsize = AtomicUsize::new(0);

/// 当前执行核编号（`0..MAX_CPUS`）。
///
/// 未安装钩子时恒为 `0`（单核端口无需安装，行为与 M1/M2 完全一致）。
pub fn cpu_id() -> usize {
    let hook = CPU_ID_HOOK.load(Ordering::Acquire);
    if hook == 0 {
        return 0;
    }
    // SAFETY: 钩子由端口在启动早期安装，函数指针类型固定。
    let f: fn() -> usize = unsafe { core::mem::transmute(hook) };
    let id = f();
    if id < MAX_CPUS { id } else { 0 }
}

/// 核号来源钩子（端口安装）。单核端口不需要调用。
pub fn install_cpu_id(hook: fn() -> usize) {
    CPU_ID_HOOK.store(hook as usize, Ordering::Release);
}

/// 每核状态容器：当前 `MAX_CPUS = 1`，即"只有一个核的槽位"。
///
/// 用法（内核现状）：
///
/// ```ignore
/// static CURRENT: PerCpu<AtomicUsize> = PerCpu::new(AtomicUsize::new(0));
/// let cur = CURRENT.get().load(Ordering::Acquire);   // 当前核的那一份
/// ```
///
/// `PerCpu<T>` 本身不加锁：单核下每个槽只被本核访问（中断与线程都关在本核）。
/// 跨核访问需要调用方自带跨核锁（C3）；SMP 实现时把 `MAX_CPUS` 改为真实核数、
/// 并把内部从单槽扩成 `[UnsafeCell<T>; MAX_CPUS]`，公开 API 不变。
pub struct PerCpu<T> {
    inner: UnsafeCell<T>,
}

// SAFETY: 单核语义下 `get()` 只会被本核的中断/线程访问，与 M1/M2 全局单例语义相同；
// 跨核并发访问必须由调用方用跨核锁保护（C3）。
unsafe impl<T: Sync> Sync for PerCpu<T> {}

impl<T> PerCpu<T> {
    /// 用初始值构造（`const` 以便放 `static`）。
    pub const fn new(init: T) -> Self {
        Self {
            inner: UnsafeCell::new(init),
        }
    }

    /// 当前核的槽位引用。
    #[inline]
    pub fn get(&self) -> &T {
        // SAFETY: 单核语义下仅本核访问，且调用方与 M1/M2 相同地遵守临界区纪律。
        unsafe { &*self.inner.get() }
    }

    /// 指定核的槽位引用（SMP 前只接受 0；越界在 debug 构建断言，release 夹取为当前槽）。
    #[inline]
    pub fn get_for(&self, cpu: usize) -> &T {
        debug_assert!(cpu < MAX_CPUS, "PerCpu: 核号越界（N=1）");
        self.get()
    }
}

/// 诊断：容量（`MAX_CPUS`）。
pub const fn capacity() -> usize {
    MAX_CPUS
}
