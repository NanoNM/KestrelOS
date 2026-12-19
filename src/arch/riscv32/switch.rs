//! 陷阱入口、上下文切换与切换计数（RISC-V RV32 机器模式）。
//!
//! # 这个模块是 RISC-V 端口里 Cortex-M `PendSV` + `SVCall` + 异常入口的合体
//!
//! Cortex-M 有硬件自动入栈、有 `EXC_RETURN`、有 PendSV 这个"最低优先级、专门
//! 用来切任务"的异常。RISC-V 机器模式**一样都没有**：
//!
//! - 陷入时硬件**不压栈**，通用寄存器原封不动；
//! - 只有一个 `mtvec` 指向的陷阱入口，所有原因（中断、异常、`ecall`）共用它；
//! - 没有优先级的概念（标准机器模式只有 MIE 一位总开关），因此**不做嵌套中断**：
//!   陷阱处理期间 `mstatus.MIE` 恒为 0。
//!
//! 因此本文件用裸汇编做了三件事：
//!
//! 1. [`trap_entry`]（`mtvec` 指向它）：把 x1、x3–x31 与 `mepc`/`mstatus`
//!    保存成一张 [`TrapFrame`] 到**当前栈**上，然后调用 Rust 决策函数
//!    [`rust_trap_handler`]；
//! 2. [`restore_context`]：按 Rust 决策函数返回的帧指针恢复全部寄存器与
//!    `mepc`/`mstatus`，最后 `mret`。`start_first_task` 与陷阱返回共用它；
//! 3. [`rust_trap_handler`]：普通 Rust，读 `mcause` 分派：
//!    - **机器定时器中断**（`0x8000_0007`）：重新装填 `mtimecmp` →
//!      `time::on_tick()` → `sched::on_tick()`，结合端口挂起标志决定是否
//!      调用 `sched::on_context_saved`；
//!    - **`ecall`**（`mcause == 11`）：这是内核 `request_switch` 钩子的实现 ——
//!      线程上下文里执行 `ecall` 同步陷入，立即做切换决策；
//!    - **其它任何原因**：打印 `mcause`/`mepc`/`mstatus` 后停机（调试路径）。
//!
//! # 切换协议（与内核的唯一接口）
//!
//! ```text
//! saved = 当前帧地址
//! next  = sched::on_context_saved(saved)      // 内核决策：返回下一个任务的帧
//! if next != saved { switch_count += 1 }      // 只有真的换了任务才算一次切换
//! return next                                 // 汇编恢复 next 指向的帧并 mret
//! ```
//!
//! 内核可以返回同一个 `saved`（当前任务仍是最该跑的），此时**不做恢复**、
//! 只是 `mret` 回到被打断的地方，切换计数也不增加。这与 Cortex-M 端口的
//! `pendsv_switch` 逐字对应。
//!
//! # 为什么 `request_switch()` 要用 `ecall`，而不是像 Cortex-M 那样"置一个挂起位"
//!
//! Cortex-M 的 `PendSV` 由硬件在合适的时机异步拉起；RISC-V 机器模式没有
//! "挂起一个异常"的通用机制（`mip.MSIP` 是给机器软件中断用的，且要先把它
//! 接到 `mtvec`，语义上反而更绕）。本项目选用 `ecall`：
//!
//! - 它**同步**陷入，调用 `request_switch()` 的那一刻就完成保存/决策/切换；
//! - 被切换走的任务重新被调度回来时，从 `ecall` 的下一条指令继续执行
//!   （`mepc + 4`，由处理函数在保存的帧里把 `mepc` 加 4 得到）；
//! - 不依赖任何异步硬件机制，行为在 QEMU 上完全确定。
//!
//! 代价是：`ecall` 只能在 **`mstatus.MIE = 1` 的线程上下文**里执行。若在
//! `MIE = 0` 时（临界区内，或定时器陷阱处理函数里）执行 `ecall`，会立刻产生
//! 一个嵌套陷阱，而此时栈上已经压着一张未恢复的帧、`mstatus` 也被硬件改写成
//! "来自陷阱"的值 —— 轻则帧格式错乱，重则无限嵌套。所以
//! [`super::cpu::request_switch`] 先读 `mstatus.MIE`：
//!
//! - `MIE = 1`（任务上下文）→ 直接 `ecall`；
//! - `MIE = 0`（陷阱上下文，或被人为关中断）→ 只置端口静态标志
//!   `SWITCH_PENDING`，由当前或下一次陷阱返回前统一处理（见
//!   [`rust_trap_handler`] 的定时器分支）。
//!
//! 内核的 `port::critical` 已经保证"临界区内请求的切换延迟到最外层恢复中断
//! 之后再调用钩子"，所以任务上下文里到达这里的 `request_switch` 总是
//! `MIE = 1`；`MIE = 0` 这条分支主要服务于**陷阱内部**（定时器处理里
//! `time::on_tick()` 发布节拍事件、或将来 ISR 里队列 `try_send` 唤醒了更高
//! 优先级任务时，内核会调用 `request_switch`）。
//!
//! # 为什么陷阱处理期间不嵌套中断
//!
//! 1. 进入陷阱时硬件已把 `MIE` 清 0，我们的恢复路径靠 `mret` 从 `MPIE` 恢复；
//!    保持 `MIE = 0` 让整条"保存 → 决策 → 恢复"路径对外是不可分割的；
//! 2. 若允许嵌套，第二次陷入会把帧压在同一叠栈上、覆盖同一个 `mscratch`
//!    （见 [`trap_entry`] 对 `mscratch` 的用法），需要额外的嵌套计数才能正确
//!    恢复 —— 当前没有这个需求，也就不引入这份复杂度。
//!
//! 因此定时器中断的响应延迟上界 = 最长的一次临界区/陷阱处理时间，而不是
//! 由中断优先级仲裁决定。这是本端口的已知限制，写在 `docs/riscv-port-log.md`。

use core::arch::naked_asm;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::kernel;

use super::cpu;
use super::task::TrapFrame;

/// `mcause` 的"中断"位（最高位）。
const MCAUSE_INTERRUPT: u32 = 0x8000_0000;
/// 机器定时器中断的原因码：`0x8000_0007`。
const MCAUSE_MACHINE_TIMER: u32 = MCAUSE_INTERRUPT | 7;
/// 来自机器模式的 `ecall` 异常码（非中断，最高位为 0）。
const MCAUSE_ECALL_M: u32 = 11;

// ---------------------------------------------------------------------------
// 计数（端口契约：`switch::entered_count` / `switch::switch_count`）
// ---------------------------------------------------------------------------

/// 进入切换边界的次数。
///
/// 语义：**端口真正调用 `sched::on_context_saved` 做一次重新调度决策的次数**，
/// 含两类来源：
///
/// - 定时器中断返回前判定"需要重新调度"（`sched::on_tick()` 返回 `true`，或
///   端口挂起标志 `SWITCH_PENDING` 被置位）；
/// - 线程上下文通过 `ecall` 主动请求切换（`block_current` / `yield_now` /
///   唤醒抢占 / 临界区外延迟提交）。
///
/// 与 Cortex-M 的 `entered_count`（PendSV 真正被执行的次数）**不完全同义**：
/// Cortex-M 的 PendSV 是硬件异步拉起的，每次 tick 都会进一次；RISC-V 的定时器
/// 陷阱每次都进，但**不需要重新调度时不会调用 `on_context_saved`**，因此不计入
/// 本计数。也就是说本计数 ≤ tick 数，且"进了定时器中断但无事可做"不算进入
/// 切换边界。这个定义对演示打印足够，且不会把"无事可做的 tick"混进切换统计。
static ENTERED: AtomicU32 = AtomicU32::new(0);

/// 真正发生了上下文切换的次数：`on_context_saved` 返回的帧与传入的帧**不同**。
///
/// 为什么只在 `next != saved` 时自增：调度器在"当前任务仍是最该跑的"时会原样
/// 返回 `saved`（例如节拍到来但没有更高优先级就绪者、时间片到期却没有同优先级
/// 竞争者、`yield_now` 时没有别的就绪者）。此时端口只是 `mret` 回到原地，
/// 寄存器一个都没换 —— 把它算成一次切换会让
/// `sched.time_slice_preempts`（要求 ≥ 2）之类的判据失去意义。
static CONTEXT_SWITCHES: AtomicU32 = AtomicU32::new(0);

/// 机器定时器中断被真正处理的总次数（诊断用：与 `kernel::time::ticks()` 对照，
/// 可以核对"每一次定时器中断都恰好推进一拍"）。
static TIMER_TRAPS: AtomicU32 = AtomicU32::new(0);

/// 进入切换边界的次数（见 [`ENTERED`] 的文档）。
#[inline]
pub fn entered_count() -> u32 {
    ENTERED.load(Ordering::Relaxed)
}

/// 真正切换到**不同**上下文的次数（见 [`CONTEXT_SWITCHES`] 的文档）。
#[inline]
pub fn switch_count() -> u32 {
    CONTEXT_SWITCHES.load(Ordering::Relaxed)
}

/// 机器定时器中断累计处理次数（诊断用，不属于端口契约）。
#[inline]
pub fn timer_trap_count() -> u32 {
    TIMER_TRAPS.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------------------
// 裸汇编：陷阱入口与恢复路径
// ---------------------------------------------------------------------------

/// 陷阱入口 —— `mtvec` 指向这里（direct 模式）。裸汇编，硬件不压栈。
///
/// # 它做的事（逐条见函数体内注释）
///
/// ```text
/// mscratch ← sp                 ; 暂存被打断者的 sp
/// sp       ← sp − 144           ; 在被打断者自己的栈上开一张帧
/// [sp+4 … sp+124] ← x1, x3..x31 ; 保存除 x2 以外的所有通用寄存器
/// [sp+8]   ← mscratch           ; 保存 x2（sp）
/// [sp+128] ← mepc               ; 保存 PC
/// [sp+132] ← mstatus            ; 保存机器状态
/// a0       ← sp
/// call rust_trap_handler        ; 返回下一个要恢复的帧指针（仍在 a0）
/// j    restore_context          ; 恢复该帧并 mret（与首次启动共用）
/// ```
///
/// # 为什么 `mscratch` 可以这样用
///
/// 要把寄存器存到栈上，必须先有一个指向栈的基址寄存器；可 `x1..x31` 里每个
/// 寄存器都装着被打断者的活值（包括 `sp` 自己），借哪个都会破坏现场。
/// `mscratch` 是机器模式专门留给陷阱入口做暂存的 CSR，不在通用寄存器里，
/// 因此是唯一的选择。它的内容是**瞬态**的：入口在读走之后就不再需要，
/// 恢复路径完全不看它（`sp` 由帧地址推出），所以任务切换不会因为
/// `mscratch` 里残留了别的任务的 `sp` 而出错。这也是本端口能不做嵌套中断的
/// 原因之一：没有第二个陷阱会来覆盖它。
///
/// # 为什么用 `sp` 做基址、而不是把帧放到固定全局区
///
/// 帧必须跟着任务走：任务 A 被切走时它的帧留在 A 的栈上，A 的 `sp`（也就是
/// 上下文句柄）被交给内核记账；恢复 B 时直接从 B 的帧还原。若帧放在全局区，
/// 每个任务都需要一块专属缓冲区，且上下文句柄不再是"栈上的地址"，与内核
/// `Task::new` 的 `debug_assert!(context ∈ 栈范围)` 也不再吻合。
///
/// # 为什么调用 Rust 函数前不额外对齐
///
/// RISC-V psABI 要求调用点 `sp` 16 字节对齐。[`super::task::TaskStack`] 保证
/// 栈顶 16 字节对齐，帧大小 144 = 9 × 16 也是 16 的倍数，所以进入陷阱前被打断
/// 者的 `sp` 按 ABI 本来就 16 对齐，减 144 之后仍 16 对齐。
///
/// # `naked_asm!` 的书写约定
///
/// 每条指令单独一个字符串字面量并以 `\n` 结尾（多个字符串会被直接拼接）；
/// 注释写在 Rust 侧。`.p2align 2` 把入口对齐到 4 字节 —— `mtvec` 的 direct
/// 模式要求基址低 2 位为 0，而 `+c`（压缩指令扩展）下普通函数默认只保证
/// 2 字节对齐。`init_trap_vector` 里有 `debug_assert` 核对这一点。
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn trap_entry() {
    naked_asm!(
        // ---------------------------------------------------------------
        // ① 在被打断者的栈上开一张 144 字节的帧
        // ---------------------------------------------------------------
        // .p2align 2  → 4 字节对齐（mtvec direct 模式的硬性要求）。
        ".p2align 2",
        // csrw mscratch, sp
        //   把被打断者的 sp 暂存到 mscratch。这是保存现场之前唯一可用的
        //   临时去处：此时所有通用寄存器都还装着被打断者的值。
        "csrw mscratch, sp",
        // addi sp, sp, -144
        //   帧大小 = TRAP_FRAME_BYTES = 36 字 = 144 字节（16 的倍数）。
        "addi sp, sp, -144",
        // ---------------------------------------------------------------
        // ② 保存 x1、x3–x31（x2/sp 稍后从 mscratch 补写到槽 2）
        // ---------------------------------------------------------------
        // sw xN, 4*N(sp)：槽号 = 寄存器号，偏移 = 槽号 × 4。
        // x0 不保存（恒为零）；x2 由 mscratch 写回；其余 29 个逐条保存。
        "sw x1, 4(sp)",
        "sw x3, 12(sp)",
        "sw x4, 16(sp)",
        "sw x5, 20(sp)",
        "sw x6, 24(sp)",
        "sw x7, 28(sp)",
        "sw x8, 32(sp)",
        "sw x9, 36(sp)",
        "sw x10, 40(sp)",
        "sw x11, 44(sp)",
        "sw x12, 48(sp)",
        "sw x13, 52(sp)",
        "sw x14, 56(sp)",
        "sw x15, 60(sp)",
        "sw x16, 64(sp)",
        "sw x17, 68(sp)",
        "sw x18, 72(sp)",
        "sw x19, 76(sp)",
        "sw x20, 80(sp)",
        "sw x21, 84(sp)",
        "sw x22, 88(sp)",
        "sw x23, 92(sp)",
        "sw x24, 96(sp)",
        "sw x25, 100(sp)",
        "sw x26, 104(sp)",
        "sw x27, 108(sp)",
        "sw x28, 112(sp)",
        "sw x29, 116(sp)",
        "sw x30, 120(sp)",
        "sw x31, 124(sp)",
        // ---------------------------------------------------------------
        // ③ 补上 sp 槽、mepc、mstatus
        // ---------------------------------------------------------------
        // csrr t0, mscratch → t0 已在槽 5（偏移 20）保存，可安全借用。
        "csrr t0, mscratch",
        // sw t0, 8(sp)：把被打断者的 sp 写进槽 2（仅诊断；恢复不看它）。
        "sw t0, 8(sp)",
        // csrr t0, mepc → sw t0, 128(sp)：保存陷入时的 PC。
        "csrr t0, mepc",
        "sw t0, 128(sp)",
        // csrr t0, mstatus → sw t0, 132(sp)：保存陷入时的机器状态
        // （此时硬件已把 MIE 清 0、MPIE 置为原来的 MIE、MPP 置为陷入前特权级）。
        "csrr t0, mstatus",
        "sw t0, 132(sp)",
        // ---------------------------------------------------------------
        // ④ 调 Rust 决策函数：frame 在 a0，返回下一个帧指针也在 a0
        // ---------------------------------------------------------------
        // mv a0, sp：参数 = 当前帧地址（也就是新的上下文句柄）。
        "mv a0, sp",
        // call {handler}：只在这一条指令处使用返回地址 ra；它已被保存进
        // 帧（槽 1），Rust 函数自身的序言/尾声会照常使用 ra，不影响现场。
        "call {handler}",
        // j {restore}：尾跳转到恢复路径（同一份代码也服务于首次启动）。
        // 不能 `ret`：这里没有"调用者"，恢复路径也不看 ra。
        "j {restore}",
        handler = sym rust_trap_handler,
        restore = sym restore_context,
    )
}

/// 从一张陷阱帧恢复全部寄存器并 `mret`。永不返回。
///
/// # 谁调用它
///
/// - [`trap_entry`]：Rust 决策函数返回"下一个要运行的帧"之后尾跳转到这里；
/// - [`super::task::start_first_task`]：首次启动任务时直接进入这里（`a0` = 初始帧）。
///
/// 两条路径共用它，因此"任务第一次跑起来"与"任务被抢占后恢复"用的是同一种
/// 帧格式、同一段恢复代码。
///
/// # 参数约定（裸函数，没有 Rust 参数可写）
///
/// `a0` = 要恢复的 `TrapFrame` 地址（[`trap_entry`] 的 `call` 返回值 / 上下文句柄）。
///
/// # 恢复顺序为什么是"先 CSR、再通用寄存器、最后 sp/a0/t0"
///
/// ```text
/// t0 ← a0                         ; t0 当基址，它自己最后才从帧里恢复
/// mepc    ← [t0+128]
/// mstatus ← [t0+132]
/// x1, x3, x4, x6..x9, x11..x31 ← 帧
/// sp ← t0 + 144                   ; 恢复被打断者的栈指针
/// a0 ← [sp − 104]                 ; = 帧偏移 40 − 144
/// t0 ← [sp − 124]                 ; = 帧偏移 20 − 144
/// mret
/// ```
///
/// - `mstatus` 要在所有 `lw` 之前写回：写进去的 `MIE` 位是 0（帧里保存的就是
///   陷入后的值；初始帧也是 0），所以恢复过程中不会响应中断。真正的开中断由
///   `mret` 从 `MPIE` 原子地完成；
/// - `sp` 由帧地址直接算出（帧是入口处从 `sp` 减 144 得到的），不读槽 2 —
///   这样 `sp` 的恢复不依赖"槽 2 是否被正确写回"，少一个出错点；
/// - `a0`（第一个参数/返回值）与 `t0`（基址）必须在 `sp` 恢复之后才能写回，
///   所以用 `sp` 做基址的最后两条 `lw` 完成收尾。
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn restore_context(frame: *const TrapFrame) -> ! {
    naked_asm!(
        // 与入口同样：4 字节对齐（这里不是 mtvec 目标，但保持一致、便于反汇编核对）。
        ".p2align 2",
        // t0 ← a0：以帧指针为基址（t0 槽 5 的内容稍后从帧里恢复）。
        "mv t0, a0",
        // mepc ← [t0 + 128]：恢复返回地址。对 ecall 路径，处理函数已把它加了 4，
        // 所以 mret 回到 ecall 的下一条指令。
        "lw t1, 128(t0)",
        "csrw mepc, t1",
        // mstatus ← [t0 + 132]：恢复 MPP/MPIE/MIE（MIE=0，开中断交给 mret）。
        "lw t1, 132(t0)",
        "csrw mstatus, t1",
        // ---- 通用寄存器（跳过 x2/sp、x5/t0、x10/a0，它们最后处理）----
        "lw x1, 4(t0)",
        "lw x3, 12(t0)",
        "lw x4, 16(t0)",
        "lw x6, 24(t0)",
        "lw x7, 28(t0)",
        "lw x8, 32(t0)",
        "lw x9, 36(t0)",
        "lw x11, 44(t0)",
        "lw x12, 48(t0)",
        "lw x13, 52(t0)",
        "lw x14, 56(t0)",
        "lw x15, 60(t0)",
        "lw x16, 64(t0)",
        "lw x17, 68(t0)",
        "lw x18, 72(t0)",
        "lw x19, 76(t0)",
        "lw x20, 80(t0)",
        "lw x21, 84(t0)",
        "lw x22, 88(t0)",
        "lw x23, 92(t0)",
        "lw x24, 96(t0)",
        "lw x25, 100(t0)",
        "lw x26, 104(t0)",
        "lw x27, 108(t0)",
        "lw x28, 112(t0)",
        "lw x29, 116(t0)",
        "lw x30, 120(t0)",
        "lw x31, 124(t0)",
        // ---- 收尾：先恢复 sp，再用 sp 作基址恢复 a0 与 t0 ----
        // addi sp, t0, 144：sp = 帧地址 + 帧大小 = 被打断者原来的 sp。
        "addi sp, t0, 144",
        // lw a0, -104(sp)：帧偏移 40（x10/a0）− 144。
        "lw a0, -104(sp)",
        // lw t0, -124(sp)：帧偏移 20（x5/t0）− 144。
        "lw t0, -124(sp)",
        // mret：PC ← mepc；MIE ← MPIE；特权级 ← MPP。任务从这里"凭空"开始/继续。
        "mret",
    )
}

// ---------------------------------------------------------------------------
// Rust 决策函数（由 trap_entry 的 `call` 进入）
// ---------------------------------------------------------------------------

/// 陷阱的原因分类（只用于分派，不保留）。
enum TrapCause {
    /// 机器定时器中断。
    MachineTimer,
    /// 来自机器模式的 `ecall`（线程上下文里的切换请求）。
    EcallFromM,
    /// 加载/存储/取指访问故障（`mcause` = 1/5/7）且 PMP 护栏已安装 → M7 负向路径。
    AccessFault,
    /// 其它一切（未预期的中断或异常）—— 致命，打印后停机。
    Fatal,
}

/// `mcause` 的同步异常码（不含最高位中断位）。
const MCAUSE_INST_ACCESS_FAULT: u32 = 1;
const MCAUSE_LOAD_ACCESS_FAULT: u32 = 5;
const MCAUSE_STORE_ACCESS_FAULT: u32 = 7;

#[inline]
fn classify(mcause: u32) -> TrapCause {
    if mcause == MCAUSE_MACHINE_TIMER {
        TrapCause::MachineTimer
    } else if mcause == MCAUSE_ECALL_M {
        TrapCause::EcallFromM
    } else if (mcause == MCAUSE_LOAD_ACCESS_FAULT
        || mcause == MCAUSE_STORE_ACCESS_FAULT
        || mcause == MCAUSE_INST_ACCESS_FAULT)
        && crate::arch::riscv32::pmp::is_armed()
    {
        // 只有护栏已安装时才把访问故障归入 M7 路径：否则仍是普通的致命陷阱
        // （例如真的踩了未映射地址），避免把真实的内存错误误报成"护栏拦截"。
        TrapCause::AccessFault
    } else {
        TrapCause::Fatal
    }
}

/// 陷阱的 Rust 部分：读 `mcause`、分派、返回下一个要恢复的帧。
///
/// 运行在**被中断任务的栈**上（帧之下），`mstatus.MIE = 0`（硬件在陷入时清除）。
/// 返回值的帧可能是：
///
/// - 传入的 `frame` 本身（不切换，`mret` 回到被打断处）；
/// - 另一个任务的帧（`sched::on_context_saved` 选出）。
///
/// 写成普通 `extern "C"` 函数：只有[`trap_entry`]那一小段是不可测的汇编，决策
/// 逻辑全部是可以用普通 Rust 读懂的代码。
#[unsafe(no_mangle)]
extern "C" fn rust_trap_handler(frame: *mut TrapFrame) -> *mut TrapFrame {
    let mcause: u32;
    // SAFETY: 读 mcause CSR 是纯寄存器读。
    unsafe {
        core::arch::asm!("csrr {}, mcause", out(reg) mcause, options(nomem, nostack));
    }
    match classify(mcause) {
        TrapCause::MachineTimer => on_timer_trap(frame),
        TrapCause::EcallFromM => on_ecall_trap(frame),
        TrapCause::AccessFault => {
            // M7：PMP 护栏拦截。打印语言无关的 FAIL-FAST 标记 + 本地化原因 +
            // mtval（出错地址）+ mcause，然后停机（与 ARM 的 MemoryManagement 对称）。
            let mtval: u32;
            // SAFETY: 读 mtval CSR 是纯寄存器读。
            unsafe {
                core::arch::asm!("csrr {}, mtval", out(reg) mtval, options(nomem, nostack));
            }
            crate::kprintln!(
                "{} {}",
                crate::text::FAIL_FAST_PREFIX,
                crate::text::PMPFAULT_DETECTED
            );
            crate::kprintln!("{} {:#010x}", crate::text::PMPFAULT_ADDR_LABEL, mtval);
            crate::kprintln!("{} {:#010x}", crate::text::PMPFAULT_CAUSE_LABEL, mcause);
            crate::console::halt()
        }
        TrapCause::Fatal => {
            // SAFETY: `frame` 指向刚由 trap_entry 写好、位于当前栈上的帧。
            let (mepc, mstatus) = unsafe { ((*frame).mepc, (*frame).mstatus) };
            fatal_trap(mcause, mepc, mstatus)
        }
    }
}

/// 机器定时器中断：推进时间 → 调度记账 → 需要时做切换决策。
///
/// # 为什么要先把 `mtimecmp` 往前推
///
/// 机器定时器的中断挂起位 `mip.MTIP` 是"`mtime ≥ mtimecmp`"的**电平**，不是
/// 可清除的边沿标志。若不在返回前把 `mtimecmp` 推到未来，`mret` 一开中断就会
/// 立刻再次陷入 —— 表现为"系统卡死、只打印一行就没了"的中断风暴。
/// [`cpu::rearm_timer`] 因此是本函数的第一件事，先于任何可能很慢的操作。
///
/// # 什么时候切换
///
/// `need = sched::on_tick() || 端口挂起标志`：
///
/// - `on_tick()` 返回 `true`：超时唤醒了任务 / 同优先级时间片到期且有竞争者 /
///   出现了更高优先级就绪任务；
/// - 端口挂起标志：定时器处理期间（`MIE = 0`）有代码调用过 `request_switch()`
///   —— 目前 `time::on_tick()` 发布节拍事件是 `try_send`（不唤醒阻塞者），
///   但将来 ISR 里唤醒高优先级任务时会走到这条路径，现在就把协议留好。
///
/// 不满足时原样返回 `frame`：**不调用** `sched::on_context_saved`，不计入
/// `entered_count`，也不碰 `switch_count`。
fn on_timer_trap(frame: *mut TrapFrame) -> *mut TrapFrame {
    TIMER_TRAPS.fetch_add(1, Ordering::Relaxed);
    cpu::rearm_timer();
    kernel::time::on_tick();
    let need = kernel::sched::on_tick();
    let pending = cpu::take_switch_pending();
    if need || pending {
        decide_switch(frame)
    } else {
        frame
    }
}

/// `ecall` 异常：线程上下文里 `request_switch()` 的同步实现。
///
/// # 为什么先把 `mepc` 加 4
///
/// RISC-V 规定 `ecall` 陷入时 `mepc` 指向 **`ecall` 这条指令本身**（而不是下一条）。
/// 若不加 4，被重新调度回来时 `mret` 会再次执行同一条 `ecall` —— 表现为
/// "任务一让出就再也回不来、无限抢占"。`mepc += 4` 写进保存的帧里，
/// 无论本次是否切换，恢复后都从 `ecall` 的下一条指令继续。
///
/// # 为什么这里一定切换决策
///
/// `ecall` 只由 `request_switch()` 在 `MIE = 1` 时发出，含义就是"请重新调度"；
/// 内核可能返回同一个帧（没有更该跑的任务），那就不算切换。
fn on_ecall_trap(frame: *mut TrapFrame) -> *mut TrapFrame {
    // SAFETY: `frame` 指向 trap_entry 写好的当前帧；MIE=0 且单核，无并发写者。
    unsafe {
        (*frame).mepc = (*frame).mepc.wrapping_add(4);
    }
    decide_switch(frame)
}

/// 调用内核做一次重新调度决策，按结果记账并返回下一个帧。
///
/// 这是 `entered_count` / `switch_count` 唯一的自增点，与 Cortex-M 端口的
/// `pendsv_switch` 一一对应：
///
/// - 进入即计一次"进入切换边界"（[`ENTERED`]）；
/// - 只有 `next != saved` 才计一次真实切换（[`CONTEXT_SWITCHES`]）。
fn decide_switch(frame: *mut TrapFrame) -> *mut TrapFrame {
    ENTERED.fetch_add(1, Ordering::Relaxed);
    let saved = frame as usize;
    let next = kernel::sched::on_context_saved(saved);
    if next != saved {
        CONTEXT_SWITCHES.fetch_add(1, Ordering::Relaxed);
    }
    next as *mut TrapFrame
}

/// 未预期的陷阱：打印原因后停机（调试路径，正常固件永远不该走到这里）。
///
/// 打印走 `kprint!`（UART 轮询），此时 `MIE = 0`，不需要也不应该开中断。
/// 不试图从异常中恢复：在没有任何故障隔离的机器模式单地址空间里，"继续跑"
/// 只会让一个已损坏的现场产生更难解释的二次故障。停机并留下 `mcause`/`mepc`/
/// `mstatus` 是最诚实的处理。
fn fatal_trap(mcause: u32, mepc: u32, mstatus: u32) -> ! {
    crate::kprintln!("{}", crate::text::PANIC);
    crate::kprintln!(
        "RISCV TRAP: mcause={:#010x} mepc={:#010x} mstatus={:#010x}",
        mcause,
        mepc,
        mstatus
    );
    crate::console::halt()
}
