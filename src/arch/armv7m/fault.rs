//! 故障诊断处理器（KI-034）：`UsageFault` / `BusFault` / `HardFault`。
//!
//! # 为什么需要它们
//!
//! 在它们存在之前，内核只使能了 `MemManage`（`SHCSR.MEMFAULTENA`）。任何其它故障——
//! UsageFault（未定义指令、非对齐访问、除零陷阱……）、BusFault（总线错误）、或升级而来的
//! HardFault——都落到 cortex-m-rt 的默认 `HardFault_`：一个 `b .` 自旋。表现是 RTT 日志突然
//! 冻结、没有 `FAIL-FAST`、没有 CFSR/HFSR 可看。2026-12-20 在 STM32H743 上，KI-033 的
//! UNALIGNED UsageFault 升级成 HardFault，就因为这种静默而被旧记录误判成"22/25 后继续"。
//!
//! 现在的契约：
//!
//! - `mpu::init()` 一并置 `USGFAULTENA` 与 `BUSFAULTENA`（加原有的 `MEMFAULTENA`）；
//! - 三个处理器打印 `FAIL-FAST:`（语言无关的机器判定前缀）+ 本地化原因 + `CFSR` / `HFSR` /
//!   `MMFAR` / `BFAR`，然后 `console::halt()` —— **不恢复、不继续跑**：特权代码或升级故障
//!   意味着内核/驱动/环境出了不该出的问题，带着未知状态继续只会在别处更晚爆。
//! - 非特权任务的 MemManage 仍由 `mpu::MemoryManagement` 的"终止任务、调度器继续"分支
//!   处理（KI-024），与本模块无关。
//!
//! # 安全性
//!
//! `MPU_CTRL.HFNMIENA = 0` → 进入 HardFault 后 MPU 被硬件旁路；这些处理器只读 SCB 系统寄存器、
//! 用 MSP 上的少量栈、走既有 RTT 控制台路径，与 `MemoryManagement` 的特权分支同一做法。

use cortex_m_rt::exception;

use crate::text;

// ---- M1-4：故障现场记录（故障地址 / 类型 / 堆栈现场） -------------------------------
//
// 诊断打印是给人看的；这里再留一份**可读的状态**，让自测/监控/事后日志能核对
// 「哪一类故障、CFSR 是什么、故障地址是什么、出错时压栈的 PC 是什么」。
// 全部是无锁原子量（故障处理路径本身也要求常数时间、不分配）。

use core::sync::atomic::{AtomicU32, Ordering};

/// 故障种类：0 = 无，1 = UsageFault，2 = BusFault，3 = HardFault，4 = MemManage（特权），
/// 5 = MemManage（非特权任务，已终止任务并继续调度，见 `mpu::MemoryManagement`）。
pub const KIND_NONE: u32 = 0;
pub const KIND_USAGE: u32 = 1;
pub const KIND_BUS: u32 = 2;
pub const KIND_HARD: u32 = 3;
pub const KIND_MEM_PRIV: u32 = 4;
pub const KIND_MEM_TASK: u32 = 5;

static REC_KIND: AtomicU32 = AtomicU32::new(KIND_NONE);
static REC_CFSR: AtomicU32 = AtomicU32::new(0);
static REC_HFSR: AtomicU32 = AtomicU32::new(0);
static REC_MMFAR: AtomicU32 = AtomicU32::new(0);
static REC_BFAR: AtomicU32 = AtomicU32::new(0);
/// 异常压栈帧里的 PC（出错指令 / 出错时的返回地址）。没有可取帧时为 0。
static REC_PC: AtomicU32 = AtomicU32::new(0);

/// 记录一次故障现场（M1-4）。由故障处理路径调用；其它地方不要写。
pub fn record(kind: u32, cfsr: u32, hfsr: u32, mmfar: u32, bfar: u32, pc: u32) {
    REC_CFSR.store(cfsr, Ordering::Relaxed);
    REC_HFSR.store(hfsr, Ordering::Relaxed);
    REC_MMFAR.store(mmfar, Ordering::Relaxed);
    REC_BFAR.store(bfar, Ordering::Relaxed);
    REC_PC.store(pc, Ordering::Relaxed);
    // 最后写 kind：读到 kind 非 0 时其余字段已经就位（Release/Acquire 配对）。
    REC_KIND.store(kind, Ordering::Release);
}

/// 读回上一次故障现场：`(kind, cfsr, hfsr, mmfar, bfar, pc)`。
pub fn last() -> (u32, u32, u32, u32, u32, u32) {
    (
        REC_KIND.load(Ordering::Acquire),
        REC_CFSR.load(Ordering::Relaxed),
        REC_HFSR.load(Ordering::Relaxed),
        REC_MMFAR.load(Ordering::Relaxed),
        REC_BFAR.load(Ordering::Relaxed),
        REC_PC.load(Ordering::Relaxed),
    )
}

/// 故障种类名（日志用）。
pub fn kind_name(kind: u32) -> &'static str {
    match kind {
        KIND_USAGE => "UsageFault",
        KIND_BUS => "BusFault",
        KIND_HARD => "HardFault",
        KIND_MEM_PRIV => "MemManage(priv)",
        KIND_MEM_TASK => "MemManage(task)",
        _ => "none",
    }
}

/// 清零故障现场记录（自测用）。
pub fn clear_record() {
    REC_KIND.store(KIND_NONE, Ordering::Release);
    REC_CFSR.store(0, Ordering::Relaxed);
    REC_HFSR.store(0, Ordering::Relaxed);
    REC_MMFAR.store(0, Ordering::Relaxed);
    REC_BFAR.store(0, Ordering::Relaxed);
    REC_PC.store(0, Ordering::Relaxed);
}

const SCB_CFSR: usize = 0xE000_ED28;
const SCB_HFSR: usize = 0xE000_ED2C;
const SCB_DFSR: usize = 0xE000_ED30;
const SCB_MMFAR: usize = 0xE000_ED34;
const SCB_BFAR: usize = 0xE000_ED38;

#[inline]
fn rd(addr: usize) -> u32 {
    // SAFETY: 全部是 ARMv7-M 系统寄存器固定地址，读无副作用。
    unsafe { core::ptr::read_volatile(addr as *const u32) }
}

/// 打印故障现场并停机。`banner` 是本地化的故障名称（UsageFault / BusFault / HardFault）。
fn report_and_halt(banner: &str, kind: u32) -> ! {
    let cfsr = rd(SCB_CFSR);
    let hfsr = rd(SCB_HFSR);
    let dfsr = rd(SCB_DFSR);
    let mmfar = rd(SCB_MMFAR);
    let bfar = rd(SCB_BFAR);
    // M1-4：记录可读的故障现场（故障类型 / CFSR / 地址）。压栈 PC 在 HardFault 里可从
    // 异常帧取（见 `HardFault`），其它两个 handler 没有帧参数，记 0。
    record(
        kind,
        cfsr,
        hfsr,
        if cfsr & (1 << 7) != 0 { mmfar } else { 0 },
        if cfsr & (1 << 15) != 0 { bfar } else { 0 },
        0,
    );
    crate::kprintln!("{} {}", text::FAIL_FAST_PREFIX, banner);
    crate::kprintln!("{} {:#010x}", text::FAULT_CFSR_LABEL, cfsr);
    crate::kprintln!("{} {:#010x}", text::FAULT_HFSR_LABEL, hfsr);
    crate::kprintln!("{} {:#010x}", text::FAULT_DFSR_LABEL, dfsr);
    // 只在 VALID 位置位时打印地址：Cortex-M4 上未置 VALID 时这两个寄存器读回**未定义值**
    // （实机实测读回的是寄存器自身地址 0xE000ED34 / 0xE000ED38，容易被误读成"出错地址"）。
    if cfsr & (1 << 7) != 0 {
        crate::kprintln!("{} {:#010x}", text::FAULT_MMFAR_LABEL, mmfar);
    } else {
        crate::kprintln!("{}", text::FAULT_MMFAR_INVALID);
    }
    if cfsr & (1 << 15) != 0 {
        crate::kprintln!("{} {:#010x}", text::FAULT_BFAR_LABEL, bfar);
    } else {
        crate::kprintln!("{}", text::FAULT_BFAR_INVALID);
    }
    crate::console::halt()
}

/// UsageFault：未定义指令（UNDEFINSTR）、非法状态/非法 PC、协处理器不存在（NOCP）、
/// 非对齐访问（UNALIGNED）、除零陷阱（DIVBYZERO）。
#[exception]
fn UsageFault() {
    report_and_halt(text::USAGE_FAULT_DETECTED, KIND_USAGE)
}

/// BusFault：取指/精确数据/非精确数据/入栈/出栈总线错误。
#[exception]
fn BusFault() {
    report_and_halt(text::BUS_FAULT_DETECTED, KIND_BUS)
}

/// HardFault：无法细分的故障，或（更常见）某个未使能的故障"升级"而来（`HFSR.FORCED`）。
/// cortex-m-rt 要求自定义 `HardFault` 的签名是 `unsafe fn(&ExceptionFrame) -> !`：它把硬件压栈帧
/// 交给我们，并声明"处理器的行为由你负责"。本处理器**不返回、不做任何恢复**：只读 SCB 寄存器
/// 并经 RTT 打印诊断后停机；`MPU_CTRL.HFNMIENA = 0` 使 HardFault 期间 MPU 被硬件旁路。
///
/// SAFETY：不读帧内容（帧指针仅用于满足签名），不修改任何状态；停机是终态。
#[exception]
unsafe fn HardFault(frame: &cortex_m_rt::ExceptionFrame) -> ! {
    // M1-4：把异常帧里的 PC 记进故障现场（HardFault 是唯一能拿到帧的处理器）。
    // SAFETY: `frame` 由 cortex-m-rt 传入，指向硬件压栈帧，只读。
    let pc = unsafe { frame.pc() };
    report_and_halt_with_pc(text::HARDFAULT_DETECTED, kind_of_hardfault(), pc)
}

/// HardFault 的细分：`HFSR.FORCED` 置位 = 由别的故障升级而来，否则按通用处理。
fn kind_of_hardfault() -> u32 {
    KIND_HARD
}

/// 带压栈 PC 的停机路径（HardFault 用）。
fn report_and_halt_with_pc(banner: &str, kind: u32, pc: u32) -> ! {
    let cfsr = rd(SCB_CFSR);
    let hfsr = rd(SCB_HFSR);
    record(
        kind,
        cfsr,
        hfsr,
        if cfsr & (1 << 7) != 0 { rd(SCB_MMFAR) } else { 0 },
        if cfsr & (1 << 15) != 0 { rd(SCB_BFAR) } else { 0 },
        pc,
    );
    report_and_halt(banner, kind)
}
