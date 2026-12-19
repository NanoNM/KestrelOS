//! RISC-V RV32IMAC（机器模式）架构端口 —— QEMU `virt` 上的第二个 ISA。
//!
//! # 这个端口证明了什么
//!
//! 内核（`src/kernel/`）、运行时（`src/runtime.rs`）、自测套件（`src/selftest.rs`）
//! 与演示（`src/demo.rs`）**一行不改**，只换掉本目录与
//! `platform::qemu_virt_riscv32`，同一份 M5 调度器 / M6 IPC 就在 RISC-V 上跑出
//! 同样的 14/14。为此本端口必须实现 `src/arch/mod.rs` 里的中性端口契约（与
//! Cortex-M 端口同名同义）：
//!
//! | 契约项 | 本端口的实现 |
//! | --- | --- |
//! | [`task::TaskStack`] / [`task::InitialStack`] | 静态栈 + 144 字节陷阱帧（[`task`]） |
//! | [`task::start_first_task`] | 恢复初始帧并 `mret`（[`task`] → [`switch::restore_context`]） |
//! | [`switch::entered_count`] / [`switch::switch_count`] | 进入切换边界 / 真实切换（[`switch`]） |
//! | [`cpu::idle`] / [`cpu::irq_save`] / [`cpu::irq_restore`] / [`cpu::request_switch`] | `wfi`、`mstatus.MIE` 令牌、`ecall` 或挂起标志（[`cpu`]） |
//! | [`console::write_byte`] | 16550 UART0 轮询发送（[`console`]） |
//! | 定时器与陷阱 | CLINT `mtime` + `mtvec` → [`switch::trap_entry`]（[`cpu`] 初始化） |
//!
//! # 模块结构
//!
//! ```text
//! arch/riscv32/
//! ├── mod.rs      本文件：端口说明与模块导出
//! ├── cpu.rs      CPU 原语（idle/临界区/request_switch）+ 陷阱向量/定时器初始化
//! ├── switch.rs   陷阱入口、恢复路径（裸汇编）+ Rust 决策函数 + 切换计数
//! ├── task.rs     任务栈、陷阱帧布局、初始上下文、start_first_task
//! └── console.rs  16550 UART 轮询发送
//! ```
//!
//! 启动代码在 `src/bin/riscv.rs`（`_start`：设 `sp`、清 `.bss`、`call rust_main`），
//! 链接脚本是工程根目录的 `link-riscv32.x`，平台适配是
//! `src/platform/qemu_virt_riscv32.rs`。
//!
//! # 与 Cortex-M 端口的根本差别（读代码前先知道这几件事）
//!
//! | 主题 | Cortex-M (`armv7m`) | RISC-V (`riscv32`) |
//! | --- | --- | --- |
//! | 陷入时硬件 | 自动把 8 字基本帧压到当前栈 | **什么都不压**，寄存器原封不动 |
//! | 保存现场 | PendSV 里 `stmdb {r4-r11}` 补 8 字 | 入口逐条 `sw` 保存 x1、x3–x31 + `mepc` + `mstatus` |
//! | 返回状态在哪 | `EXC_RETURN`（`lr`） | `mepc` / `mstatus` 两个 CSR（必须在帧里每任务一份） |
//! | 返回方式 | `bx lr` | `csrw mepc; csrw mstatus; mret` |
//! | 任务用哪个栈 | 线程模式用 PSP，异常恒用 MSP（双栈） | 只有一个 `sp`：任务与陷阱处理共用任务栈 |
//! | 请求切换 | 置 `ICSR.PENDSVSET`（PendSV 异步拉起） | `ecall` 同步陷入（`MIE=0` 时只能置挂起标志） |
//! | 临界区 | `PRIMASK`（`cpsid i`） | `mstatus.MIE`（bit3） |
//! | 定时器 | SysTick（Core clock，24 位递减） | CLINT `mtime`/`mtimecmp`（64 位递增，10 MHz） |
//! | 中断优先级/嵌套 | NVIC 优先级 + 硬件自动嵌套 | **无**：只有 MIE 一位，不嵌套 |
//! | 控制台 | ARM 半主机 | 16550 UART0 轮询 |
//! | 进入特权级 | 一直是特权线程模式 | 一直机器模式（M-mode），无 S/U 模式 |
//!
//! # 一次调度的完整路径（对照 Cortex-M 的 SysTick → PendSV）
//!
//! ```text
//! 定时器中断:
//!   CLINT mtime 到点 → MTIP 置位 → mstatus.MIE=1 且 mie.MTIE=1 → 硬件陷入
//!     → mtvec = trap_entry（硬件: mepc=被打断处, mcause=0x80000007, MIE=0）
//!     → trap_entry 在任务栈上压 144 字节帧
//!     → rust_trap_handler: rearm_timer() → time::on_tick() → sched::on_tick()
//!         ├─ 不需要重调度 → 返回同一帧 → restore_context → mret 回原地
//!         └─ 需要重调度   → sched::on_context_saved(frame) → 下一个帧
//!                            → restore_context(下一个帧) → mret 进入另一个任务
//!
//! 任务主动阻塞/让出（线程上下文，MIE=1）:
//!   sched::block_current → port::critical(改状态) → port::request_switch()
//!     → cpu::request_switch: MIE=1 → ecall
//!     → 同一条 trap_entry（mcause=11）→ 帧里 mepc += 4
//!     → sched::on_context_saved(frame) → 下一个帧 → restore_context → mret
//! ```
//!
//! # 明确没做什么（不要把没验证过的能力当成已有）
//!
//! - **无 FPU / 向量扩展**：目标 `riscv32imac-unknown-none-elf` 没有 F/D/V。
//!   任务若发出浮点指令会因非法指令陷入陷阱并被 [`switch`] 判为致命；
//! - **无 S-mode / U-mode / MMU / MPU（PMP）**：一切都在机器模式、单一物理
//!   地址空间里；任务与内核同级；
//! - **无嵌套中断**：陷阱处理期间 `mstatus.MIE = 0`（硬件自动清），处理函数
//!   返回前不会再有中断进来。没有 PLIC、没有外部中断、没有软中断；
//! - **无独立陷阱栈**：陷阱帧与处理函数都在被打断任务的栈上；
//! - **无 SMP / 多 hart**：只启动 hart0，`mscratch` 当单核暂存用；
//! - **定时器时基是 QEMU virt 的 10 MHz `mtime`**；真实板子的 timebase 与
//!   CLINT 地址可能不同，必须由平台重新核实（见
//!   `platform::qemu_virt_riscv32::TIMEBASE_HZ`）；
//! - **控制台只轮询发送**，不接中断、不接收输入。
//!
//! # 依赖方向
//!
//! 与 Cortex-M 端口相同：本模块**可以**向下依赖 `kernel`（陷阱处理里调
//! `time::on_tick()` / `sched::*`），`kernel` 绝不反向依赖本模块 —— 内核需要
//! 端口做的事全部经 `kernel::port` 注册的函数指针完成。

pub mod console;
pub mod cpu;
pub mod pmp;
pub mod switch;
pub mod task;
