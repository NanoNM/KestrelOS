//! STM32H743 独立看门狗（IWDG1）—— 启动、喂狗与复位原因。
//!
//! 2026-12-26 新增（H7 全层级完善阶段）。**未实机验证**：没有上电跑过，也没有做过
//! "让它真复位一次"的负向测试（H7 上没有探针）。
//!
//! # 硬件事实（RM0433 §47；偏移/位域核对自 ST CMSIS `stm32h743xx.h`）
//!
//! | 项 | 值 |
//! | --- | --- |
//! | IWDG1 基址 | 0x5800_4800（D3/APB4 域；`KR +0x00`、`PR +0x04`、`RLR +0x08`、`SR +0x0C`、`WINR +0x10`） |
//! | LSI | 典型 32 kHz（未校准，实际范围宽） |
//! | 复位标志寄存器 | **`RCC_RSR` @ 0x5802_44D0**（**不是** F4 的 `RCC_CSR`） |
//! | 复位标志位 | `RMVF`=16、`CPURSTF`=17、`D1RSTF`=19、`D2RSTF`=20、`BORRSTF`=21、`PINRSTF`=22、`PORRSTF`=23、`SFTRSTF`=24、**`IWDG1RSTF`=26**、`WWDG1RSTF`=28 |
//!
//! 与 F4 的两处差异（容易照抄错）：
//! 1. H7 的复位标志在 `RCC_RSR` 且**位号不同**（F4 是 `RCC_CSR` 高字节：`RMVF`=24、`IWDGRSTF`=29）；
//! 2. H7 有两个看门狗（IWDG1/IWDG2，IWDG2 在 D3 自治域）——本文件只做 **IWDG1**。
//!
//! # 范围（如实）
//!
//! 只做 **IWDG1 基本用法**：`start(pr, reload)`、`reload()`（喂狗）、读回 `PR/RLR/SR`、
//! 复位原因判定与清除。**没有** 窗口模式（`WINR` 不写）、**没有** IWDG2 自治域配置。
//! 与 F4 一样：`start()` 之后只有复位能停。

use core::ptr::{read_volatile, write_volatile};

const IWDG1_BASE: u32 = 0x5800_4800;
const IWDG_KR: u32 = IWDG1_BASE;
const IWDG_PR: u32 = IWDG1_BASE + 0x04;
const IWDG_RLR: u32 = IWDG1_BASE + 0x08;
const IWDG_SR: u32 = IWDG1_BASE + 0x0C;

/// `RCC_RSR`（RCC 基址 0x5802_4400 + 0xD0）。
const RCC_RSR: u32 = 0x5802_44D0;
const SCB_AIRCR: u32 = 0xE000_ED0C;

const KEY_UNLOCK: u32 = 0x5555;
const KEY_RELOAD: u32 = 0xAAAA;
const KEY_START: u32 = 0xCCCC;

/// LSI 典型频率（Hz；数据手册标称 32 kHz，未校准）。
pub const LSI_HZ: u32 = 32_000;

/// 复位标志位掩码（`RCC_RSR`）。
const RSR_RMVF: u32 = 1 << 16;
const RSR_BORRSTF: u32 = 1 << 21;
const RSR_PINRSTF: u32 = 1 << 22;
const RSR_PORRSTF: u32 = 1 << 23;
const RSR_SFTRSTF: u32 = 1 << 24;
/// 独立看门狗复位标志位（`RCC_RSR.IWDG1RSTF`，bit26）。
pub const CSR_IWDGRSTF: u32 = 1 << 26;
const RSR_WWDG1RSTF: u32 = 1 << 28;
/// 所有复位标志的掩码（H7 的 `RCC_RSR` 标志从 bit17 到 bit31）。
const RSR_FLAG_MASK: u32 = 0xFFFE_0000 & !RSR_RMVF;

/// IWDG 分频比。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prescaler {
    Div4,
    Div8,
    Div16,
    Div32,
    Div64,
    Div128,
    Div256,
}

impl Prescaler {
    /// `PR[2:0]` 编码。
    pub fn code(self) -> u32 {
        match self {
            Prescaler::Div4 => 0,
            Prescaler::Div8 => 1,
            Prescaler::Div16 => 2,
            Prescaler::Div32 => 3,
            Prescaler::Div64 => 4,
            Prescaler::Div128 => 5,
            Prescaler::Div256 => 6,
        }
    }

    /// 分频比数值。
    pub fn divisor(self) -> u32 {
        match self {
            Prescaler::Div4 => 4,
            Prescaler::Div8 => 8,
            Prescaler::Div16 => 16,
            Prescaler::Div32 => 32,
            Prescaler::Div64 => 64,
            Prescaler::Div128 => 128,
            Prescaler::Div256 => 256,
        }
    }
}

/// IWDG 错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IwdgError {
    /// 等 `PVU/RVU` 清零超时。
    Timeout,
    /// 重载值非法（0 或 >0xFFF）。
    Reload,
}

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: IWDG/RCC/SCB 寄存器固定地址。
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

fn wait_sync() -> Result<(), IwdgError> {
    let mut n = 0u32;
    loop {
        if rd(IWDG_SR) & 0b11 == 0 {
            return Ok(());
        }
        n = n.wrapping_add(1);
        if n >= 5_000_000 {
            return Err(IwdgError::Timeout);
        }
        core::hint::spin_loop();
    }
}

/// 预估超时（毫秒；按 [`LSI_HZ`] 典型值，实际 LSI 未校准）。
pub fn timeout_ms(pr: Prescaler, reload: u16) -> u32 {
    (((reload as u32) + 1) * pr.divisor() / (LSI_HZ / 1000)).max(1)
}

/// 启动 IWDG1：启动 → 解锁 → 写 `PR`/`RLR` → 等同步 → 重载。
///
/// **一旦调用，只有复位能停**；调用后必须在超时前周期性 [`reload`]。
pub fn start(pr: Prescaler, reload: u16) -> Result<(), IwdgError> {
    if reload == 0 || reload > 0xFFF {
        return Err(IwdgError::Reload);
    }
    wr(IWDG_KR, KEY_START); // 启动（同时使能 LSI）
    wr(IWDG_KR, KEY_UNLOCK);
    wr(IWDG_PR, pr.code());
    wr(IWDG_RLR, reload as u32);
    wait_sync()?;
    wr(IWDG_KR, KEY_RELOAD); // 装载计数器
    wait_sync()?;
    Ok(())
}

/// 喂狗（重载计数器）。
#[inline]
pub fn reload() {
    wr(IWDG_KR, KEY_RELOAD);
}

/// 读回 `SR`（PVU/RVU/WVU）。
#[inline]
pub fn status() -> u32 {
    rd(IWDG_SR)
}

/// 读回 `RLR`。
#[inline]
pub fn reload_value() -> u32 {
    rd(IWDG_RLR)
}

/// 读回 `PR`。
#[inline]
pub fn prescaler_code() -> u32 {
    rd(IWDG_PR)
}

// ---------------------------------------------------------------------------
// 复位原因（RCC_RSR）
// ---------------------------------------------------------------------------

/// 复位原因（按"最具体"到"最普通"的顺序判定；标志是累积的，可能多位同时置位）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResetCause {
    IndependentWatchdog,
    WindowWatchdog,
    Software,
    BrownOut,
    Pin,
    PowerOn,
    Unknown,
}

/// 读 `RCC_RSR` 的复位标志（已滤掉 `RMVF` 位）。
#[inline]
pub fn reset_flags() -> u32 {
    rd(RCC_RSR) & RSR_FLAG_MASK
}

/// 当前复位原因。多位同时置位时按 IWDG > WWDG > SFT > BOR > PIN > POR 取第一个。
///
/// **注意**：H7 还有 `D1RSTF`/`D2RSTF`/`CPURSTF`（域/内核复位，见 RM0433 §8.3.10），本函数
/// 不把它们单独归因，只按上表判定；需要域级归因的调用方直接读 [`raw_rsr`]。
pub fn reset_cause() -> ResetCause {
    let f = reset_flags();
    if f & CSR_IWDGRSTF != 0 {
        ResetCause::IndependentWatchdog
    } else if f & RSR_WWDG1RSTF != 0 {
        ResetCause::WindowWatchdog
    } else if f & RSR_SFTRSTF != 0 {
        ResetCause::Software
    } else if f & RSR_BORRSTF != 0 {
        ResetCause::BrownOut
    } else if f & RSR_PINRSTF != 0 {
        ResetCause::Pin
    } else if f & RSR_PORRSTF != 0 {
        ResetCause::PowerOn
    } else {
        ResetCause::Unknown
    }
}

/// 清全部复位标志（写 `RCC_RSR.RMVF`）。
///
/// F4 上 `RMVF` 的位号是实测确认的（bit24，见 `platform/stm32f4/iwdg.rs`）；H7 这里是按
/// CMSIS 头（`RCC_RSR_RMVF_Pos = 16`）写的，**未实机确认**（无探针，无法读回验证）。
pub fn clear_reset_flags() -> bool {
    let v = rd(RCC_RSR);
    wr(RCC_RSR, v | RSR_RMVF);
    let mut n = 0u32;
    while n < 64 {
        n += 1;
        core::hint::spin_loop();
    }
    reset_flags() == 0
}

/// 诊断：原始 `RCC_RSR`（未经掩码）。
#[inline]
pub fn raw_rsr() -> u32 {
    rd(RCC_RSR)
}

/// 软件复位（`SCB_AIRCR`：VECTKEY=0x05FA + SYSRESETREQ）；不返回。
pub fn software_reset() -> ! {
    // SAFETY: 写 AIRCR 触发系统复位；之后的指令不会再执行（复位后从向量表重新启动）。
    unsafe {
        core::arch::asm!("dsb", options(nomem, nostack));
        write_volatile(SCB_AIRCR as *mut u32, 0x05FA_0004);
        loop {
            core::hint::spin_loop();
        }
    }
}
