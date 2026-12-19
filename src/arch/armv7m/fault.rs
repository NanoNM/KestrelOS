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
fn report_and_halt(banner: &str) -> ! {
    let cfsr = rd(SCB_CFSR);
    let hfsr = rd(SCB_HFSR);
    let dfsr = rd(SCB_DFSR);
    let mmfar = rd(SCB_MMFAR);
    let bfar = rd(SCB_BFAR);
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
    report_and_halt(text::USAGE_FAULT_DETECTED)
}

/// BusFault：取指/精确数据/非精确数据/入栈/出栈总线错误。
#[exception]
fn BusFault() {
    report_and_halt(text::BUS_FAULT_DETECTED)
}

/// HardFault：无法细分的故障，或（更常见）某个未使能的故障"升级"而来（`HFSR.FORCED`）。
/// cortex-m-rt 要求自定义 `HardFault` 的签名是 `unsafe fn(&ExceptionFrame) -> !`：它把硬件压栈帧
/// 交给我们，并声明"处理器的行为由你负责"。本处理器**不返回、不做任何恢复**：只读 SCB 寄存器
/// 并经 RTT 打印诊断后停机；`MPU_CTRL.HFNMIENA = 0` 使 HardFault 期间 MPU 被硬件旁路。
///
/// SAFETY：不读帧内容（帧指针仅用于满足签名），不修改任何状态；停机是终态。
#[exception]
unsafe fn HardFault(_frame: &cortex_m_rt::ExceptionFrame) -> ! {
    report_and_halt(text::HARDFAULT_DETECTED)
}
