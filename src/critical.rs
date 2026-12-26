//! `critical-section` 适配（Task 3）：让第三方 crate 用到的临界区抽象落到本内核实现。
//!
//! # 为什么需要这一层
//!
//! 生态里很多 `no_std` crate（`heapless` 的部分 API、`embedded-sdmmc`、`littlefs-rust-core` 的
//! 上游生态、日志/分配器等）通过 `critical-section` crate 取得"关中断执行一段代码"的能力。
//! 它们不关心由谁实现，只要求**全进程恰好有一个实现**（`critical_section::set_impl!`）。
//! 本模块提供这个唯一实现，并把它接到 KestrelOS 自己的临界区原语上：
//!
//! - ARMv7-M：`PRIMASK`（与 `arch::armv7m::cpu::irq_save/irq_restore` 完全同一语义，
//!   也与 `kernel::port` 注册的临界区钩子一致）；
//! - RISC-V：`mstatus.MIE`（`arch::riscv32::cpu::irq_save/irq_restore`）。
//!
//! # 契约与边界（如实）
//!
//! - `acquire` 返回的是**进入前的屏蔽状态**，`release` 原样恢复 → 支持嵌套；
//! - 只屏蔽"可配置优先级中断"，不屏蔽 NMI/HardFault（与 RTOS 临界区语义一致）；
//! - 单核假设：不做跨核同步（本仓库不支持 SMP）；
//! - 关中断时间必须短：`critical-section` 常被用在自旋锁/无锁栈里，长临界区会直接抬高中断延迟。
//!   本仓库只把它用于"极短的表操作"，文件系统等长操作仍用 [`crate::storage::vfs::spin`]。
//! - 打开 `cs-impl` feature 后**必须**只有这一处 `set_impl!`；否则链接期会报重复实现。

/// 本仓库的临界区实现标记类型。
pub struct KestrelCriticalSection;

critical_section::set_impl!(KestrelCriticalSection);

// SAFETY:
// - `acquire` 关闭可配置优先级中断并返回中断屏蔽前的状态；`release` 只恢复该状态。
// - 两个函数都是"读/写 CPU 状态寄存器"，不改内存；嵌套由"保存旧状态"保证。
// - 单核设备上这就是完整的临界区语义（无跨核共享数据）。
unsafe impl critical_section::Impl for KestrelCriticalSection {
    unsafe fn acquire() -> critical_section::RawRestoreState {
        #[cfg(feature = "arch-armv7m")]
        {
            crate::arch::armv7m::cpu::irq_save() as critical_section::RawRestoreState
        }
        #[cfg(feature = "arch-riscv32")]
        {
            crate::arch::riscv32::cpu::irq_save() as critical_section::RawRestoreState
        }
        #[cfg(not(any(feature = "arch-armv7m", feature = "arch-riscv32")))]
        {
            // 没有选中任何架构端口：这不是可运行的固件配置，`src/lib.rs` 的 compile_error!
            // 已经拦住了。这里给 0（不关中断）并保持函数可信（不会假装成功）。
            0
        }
    }

    unsafe fn release(token: critical_section::RawRestoreState) {
        #[cfg(feature = "arch-armv7m")]
        {
            crate::arch::armv7m::cpu::irq_restore(token as u32);
        }
        #[cfg(feature = "arch-riscv32")]
        {
            crate::arch::riscv32::cpu::irq_restore(token as u32);
        }
        #[cfg(not(any(feature = "arch-armv7m", feature = "arch-riscv32")))]
        {
            let _ = token;
        }
    }
}
