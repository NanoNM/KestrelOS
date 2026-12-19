//! 架构端口：一次构建只链接一个 CPU 端口。
//!
//! # 端口的职责（交接文档 §13.6）
//!
//! - 为任务准备初始上下文（[`TaskStack::prepare`]）；
//! - 启动第一个任务（`start_first_task`）；
//! - 保存/恢复被调用者保存寄存器，并调用内核的 `sched::on_context_saved`；
//! - 提供"请求重新调度"和"开关中断"两个钩子给内核注册（见 `kernel::port`）；
//! - 提供本架构的定时器/中断控制器初始化（由 `platform` 调用）。
//!
//! # 端口契约（两个 ISA 必须同名同义实现）
//!
//! | 项 | Cortex-M (`armv7m`) | RISC-V RV32 (`riscv32`) |
//! | --- | --- | --- |
//! | [`TaskStack::new`] / `prepare(entry)` | 静态栈 + 16 字异常帧 | 静态栈 + 陷阱帧 |
//! | `start_first_task(context)` | SVC 异常返回进入 PSP | 构造 `mret` 进入任务 |
//! | `switch::entered_count` / `switch_count` | PendSV 进入/真实切换 | 定时器/ecall 陷阱/真实切换 |
//! | `cpu::idle` | `wfi` | `wfi` |
//! | 定时器与中断 | SysTick + PendSV（[`armv7m`]） | CLINT `mtime` + `mtvec`（`riscv32`） |
//!
//! 自测套件只使用上表的**中性名字**（`crate::arch::TaskStack` 等），因此同一份
//! 测试源码在两个端口上原样编译运行。

#[cfg(all(feature = "arch-armv7m", feature = "arch-riscv32"))]
compile_error!("arch-armv7m 与 arch-riscv32 互斥：每次构建只能选择一个架构端口");

#[cfg(not(any(feature = "arch-armv7m", feature = "arch-riscv32")))]
compile_error!("必须启用一个架构端口 feature：arch-armv7m 或 arch-riscv32");

#[cfg(feature = "arch-armv7m")]
pub mod armv7m;
#[cfg(feature = "arch-armv7m")]
pub use armv7m as current;

#[cfg(feature = "arch-riscv32")]
pub mod riscv32;
#[cfg(feature = "arch-riscv32")]
pub use riscv32 as current;

/// 当前端口的任务栈类型（两个端口同名同义）。
pub use current::task::TaskStack;
/// 当前端口的初始上下文。
pub use current::task::InitialStack;
