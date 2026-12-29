//! 架构无关的内核核心。
//!
//! # 目录职责（本项目最重要的分层约束之一）
//!
//! ```text
//! bin → runtime → platform → arch → kernel → text
//! ```
//!
//! 依赖方向**只能向右**。因此本模块（以及它下面的所有子模块）
//!
//! - 不允许 `use cortex_m::...`、`use cortex_m_rt::...`、`riscv...`；
//! - 不允许出现 `SYST` / `SCB` / `PendSV` / `NVIC` / `PSP` / `mepc` / `CSR` 等任何架构专有概念；
//! - 不允许出现 QEMU、STM32F4、STM32H7、雅特力、MPS2 等任何平台/芯片专有概念。
//!
//! 内核如果需要 CPU 做某事（请求切换、开关中断），只能通过 [`port`] 里注册的
//! **函数指针钩子**请求 —— 依赖倒置，内核不知道实现者是谁。
//!
//! 验收时可以机械地检查这条约束（`./run.sh --check`）：
//!
//! ```text
//! grep -rn "cortex_m\|SYST\|SCB\|PendSV\|mepc\|CSR" src/kernel/ | grep -v '://!'
//! ```
//!
//! 应当没有任何输出。滤掉文档注释不是作弊：这些行只是陈述约束本身；真正的代码
//! 引用（`use`、调用、类型名）都不在文档注释里。
//!
//! # 子模块
//!
//! - [`time`]：系统节拍（tick）计数与时间换算。内核唯一接受"时间推进"的入口。
//! - [`task`]：任务控制块（TCB）与任务状态。**只记账，不碰硬件**。
//! - [`sched`]：固定优先级抢占调度器（就绪位图、阻塞/唤醒、超时、同优先级时间片）。
//! - [`ipc`]：有界异步消息队列（非阻塞 + 阻塞/超时 + ISR 安全 + 优先级唤醒）。
//! - [`sync`]：计数信号量与带优先级继承的非递归互斥锁（M7 同步原语）。
//! - [`timer`]：软件定时器（K6）：节拍驱动的到点记账 + 守护任务派发回调。
//! - [`tickless`]：tickless idle（K10）：空闲时把节拍定时器重编程到下一个截止时刻再响。
//! - [`tickstat`]：节拍负载计量（K13，诊断）：每拍处理耗时 / 最大值 / 超周期次数，由端口按需喂数。
//! - [`waitreg`]：等待对象登记表（K15/KI-032）：对象在登记等待者时登记"清除等待位"的函数，供终止阻塞任务时摘除等待位。
//! - [`port`]：内核与架构端口之间唯一的函数指针契约（请求切换、临界区）。
//!
//! # 已验证范围
//!
//! 这些模块的同一份代码在 Cortex-M4（QEMU mps2-an386）与 RISC-V RV32（QEMU virt）
//! 上被同一套自测套件验证（见 `src/selftest.rs` 与 `docs/`）。

pub mod event;
pub mod health;
pub mod hires;
pub mod ipc;
pub mod mailbox;
pub mod wait;
pub mod percpu;
pub mod port;
pub mod rtprof;
pub mod sched;
pub mod sync;
pub mod syscall;
pub mod task;
pub mod time;
pub mod tickless;
pub mod tickstat;
pub mod timer;
pub mod waitreg;
