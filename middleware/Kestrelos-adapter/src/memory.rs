//! OSAL `MemoryOps` 的 KestrelOS 映射：**默认不支持**（与 design.md §7.8 一致）。
//!
//! KestrelOS 没有堆分配器（TCB、栈块、队列、同步对象全部是静态池），因此 Adapter
//! **不声明** `MEMORY`：
//!
//! - `alloc` 在参数合法、任务上下文的前提下**总是** `NotSupported`，并累计
//!   `alloc_failures`——它度量的是"有 Middleware 违反'不得依赖堆'的约定"；
//! - `free` 不可达（拿不到 `MemBlock`），直接消费掉；
//! - `stats()` 恒可用，返回全 0 容量与当前 `alloc_failures`。
//!
//! 不做"用静态池假装堆"的实现：那会把固定静态内存伪装成通用分配器，掩盖容量耗尽
//! 且违背"不重复实现 Kernel 已有能力 / 不引入未批准机制"的约束。

use kestrel_osal::{MemBlock, MemoryOps, MemoryStats, OsalError};

use super::adapter::KestrelAdapter;
use super::resources::{SyncCell, in_isr};

/// 累计分配失败次数（含"能力未声明导致的拒绝"）。
static ALLOC_FAILURES: SyncCell<u32> = SyncCell::new(0);

impl MemoryOps for KestrelAdapter {
    fn alloc(&self, size: usize, align: usize) -> Result<MemBlock, OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        if size == 0 || align == 0 || !align.is_power_of_two() {
            return Err(OsalError::InvalidParameter);
        }
        ALLOC_FAILURES.with(|n| *n = n.saturating_add(1));
        Err(OsalError::NotSupported)
    }

    fn free(&self, block: MemBlock) {
        // 不可达：`alloc` 从未成功过。消费掉所有权即可（MemBlock 不是 Copy，不会二次释放）。
        drop(block);
    }

    fn stats(&self) -> MemoryStats {
        MemoryStats {
            capacity_bytes: 0,
            used_bytes: 0,
            peak_bytes: 0,
            alloc_failures: ALLOC_FAILURES.with(|n| *n),
        }
    }
}
