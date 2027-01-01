//! OSAL 内存与资源管理抽象。
//!
//! # 设计取向：**默认不支持**
//!
//! 指南 §4.2 要求"不强制依赖动态内存"。因此本能力是可选的
//! （[`crate::Capabilities::MEMORY`]），而当前所有已知目标**都不声明**它：
//!
//! | OS | 现状 |
//! | --- | --- |
//! | KestrelOS | 无堆分配器（全静态：静态 TCB/栈块/队列）；`alloc/free` 返回 `NotSupported` |
//! | FreeRTOS | 可选 heap_1..heap_5；适配器可按是否链接堆声明 |
//! | Zephyr | 有 `k_malloc`（系统堆）；同样按配置声明 |
//!
//! Middleware 因此**不得**把本能力当作可用前提：需要内存的地方一律接受调用方提供的
//! 静态缓冲区（`&'static mut [u8]` 或固定长度数组），只有在能力可用时才可以把它当优化。
//!
//! # 契约
//!
//! - `alloc` 返回的块**归调用方独占**，直到 `free` 把它消费掉；
//! - [`MemBlock`] 不是 `Copy`/`Clone`：类型系统直接排除"释放两次"和"释放后继续用"的
//!   常见错误；
//! - 分配失败属于正常路径（`ResourceExhausted`），不是异常；
//! - `stats()` 永远可用（即使能力未声明），用于观测"是否曾经有人试图分配"——
//!   在无堆目标上 `alloc_failures` 非零即说明有 Middleware 违反了"不得依赖堆"的约定。

use crate::error::OsalError;

/// 一块由 [`MemoryOps::alloc`] 返回的内存。
///
/// 单一所有权：`free` 消费它，因此不可能重复释放；也没有 `Copy`/`Clone`。
#[derive(Debug)]
pub struct MemBlock {
    ptr: *mut u8,
    len: usize,
    align: usize,
}

// SAFETY: `MemBlock` 只持有"一块堆内存的所有权"，本身不含线程私有状态；
// 谁持有它谁就该决定跨任务传递（搬运所有权到另一个任务是安全的）。
// 显式实现是必要的，因为裸指针默认不是 Send/Sync。
unsafe impl Send for MemBlock {}

impl MemBlock {
    /// 由适配器构造，并将分配块的独占所有权转移给返回的 `MemBlock`。
    ///
    /// # Safety
    ///
    /// 调用方必须保证：
    /// - `ptr` 非空，且按 `align` 字节对齐；
    /// - `align` 是非零的 2 的幂；
    /// - `ptr` 指向至少 `len` 字节、可读写且在整个所有权期间有效的分配；
    /// - `len` 大于 0，且该范围不跨越地址空间边界；
    /// - 该分配来自与之后调用 `MemoryOps::free` 相同的分配器；
    /// - 所有权已独占转移给此块，调用方不再通过其他指针或引用访问该内存。
    ///
    /// 违反这些条件可能导致未定义行为或错误释放。
    pub const unsafe fn from_raw_parts(ptr: *mut u8, len: usize, align: usize) -> Self {
        Self { ptr, len, align }
    }

    /// 字节数。
    pub const fn len(&self) -> usize {
        self.len
    }

    /// 对齐（字节）。
    pub const fn align(&self) -> usize {
        self.align
    }

    /// 是否为空块（`len == 0`）。
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// 只读视图。
    ///
    /// # Safety
    ///
    /// - 块必须仍然有效（未被 `free`——`free` 会消费 `self`，因此只要还有 `&MemBlock`
    ///   就一定没有释放过）；
    /// - 同一块内存不得同时存在其它 `&mut` 引用（调用方保证没有并发可变别名）。
    pub unsafe fn as_slice(&self) -> &[u8] {
        // SAFETY: 由调用方保证的指针有效性与无别名。
        unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
    }

    /// 可变视图。
    ///
    /// # Safety
    ///
    /// 同 [`MemBlock::as_slice`]，且调用方必须确保本块不存在其它正在使用的引用。
    pub unsafe fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: 由调用方保证的指针有效性与独占访问。
        unsafe { core::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

/// 内存统计（诊断用；**任何**适配器都应实现，即使它不支持分配）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MemoryStats {
    /// 可供 Middleware 使用的总字节数（无堆目标为 0）。
    pub capacity_bytes: usize,
    /// 当前已分配字节数。
    pub used_bytes: usize,
    /// 历史峰值已分配字节数。
    pub peak_bytes: usize,
    /// 累计分配失败次数（含"能力未声明导致的拒绝"，用于发现违规依赖堆的 Middleware）。
    pub alloc_failures: u32,
}

/// 内存能力接口（可选能力 [`crate::Capabilities::MEMORY`]）。
pub trait MemoryOps {
    /// 分配 `size` 字节、按 `align` 字节对齐的内存。
    ///
    /// - `size == 0`：返回 [`crate::OsalError::InvalidParameter`]（不返回"零长度块"，
    ///   避免两种表示同一件事）；
    /// - `align` 必须是 2 的幂，否则 `InvalidParameter`；
    /// - 未声明 `MEMORY` ⇒ `NotSupported`；
    /// - 无可用空间 ⇒ `ResourceExhausted`。
    ///
    /// 任意任务上下文可调用；**ISR 中调用返回 `WrongContext`**（中断里分配会拉高最坏
    /// 中断延迟，且多数 OS 的分配器不可重入）。
    fn alloc(&self, size: usize, align: usize) -> Result<MemBlock, OsalError>;

    /// 归还一块内存（消费所有权）。
    ///
    /// 未声明 `MEMORY` 时不应走到这里（也不该拿到 `MemBlock`）；实现可以安全地忽略。
    fn free(&self, block: MemBlock);

    /// 内存统计；不支持分配的实现也必须返回全 0 统计（并累计 `alloc_failures`）。
    fn stats(&self) -> MemoryStats;
}
