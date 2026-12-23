//! H10：STM32F4 独立看门狗 IWDG（LSI ~32 kHz，自走时钟）+ H11 复位原因（RCC_CSR）。
//!
//! # 寄存器事实（RM0090 §22 / §7.3.21）
//!
//! - IWDG 基址 `0x4000_3000`：`KR +0x00`、`PR +0x04`、`RLR +0x08`、`SR +0x0C`；
//! - `KR` 键值：`0xCCCC` 启动（同时使能 LSI）、`0xAAAA` 重载计数器（喂狗）、`0x5555` 解锁
//!   `PR`/`RLR` 写保护；写 `PR`/`RLR` 后 `SR.PVU(bit0)`、`SR.RVU(bit1)` 变 1 表示正在同步，
//!   必须等它们清零才能继续（否则下一次写被忽略）；
//! - 超时 = `(RLR + 1) * 分频 / f_LSI`，分频由 `PR[2:0]` 选择：0=/4、1=/8、2=/16、3=/32、
//!   4=/64、5=/128、6=/256；`f_LSI` 典型 32 kHz（数据手册给范围，未校准）；
//! - 一旦启动，只有复位才能停掉 IWDG。
//!
//! # H11 复位原因：`RCC_CSR`（`0x4002_3874`）
//!
//! `BORRSTF bit25`（欠压）、`PINRSTF bit26`、`PORRSTF bit27`（上电）、`SFTRSTF bit28`
//! （软件复位，`SCB_AIRCR.SYSRESETREQ`）、`IWDGRSTF bit29`（独立看门狗）、`WWDGRSTF bit30`、
//! `LPWRRSTF bit31`；`RMVF bit2` 写 1 清除全部复位标志。标志在多次复位间是**累积**的，
//! 所以读取后应调用 [`clear_reset_flags`]。

use core::ptr::{read_volatile, write_volatile};

const IWDG_KR: u32 = 0x4000_3000;
const IWDG_PR: u32 = 0x4000_3004;
const IWDG_RLR: u32 = 0x4000_3008;
const IWDG_SR: u32 = 0x4000_300C;

const RCC_CSR: u32 = 0x4002_3874;
const SCB_AIRCR: u32 = 0xE000_ED0C;

const KEY_UNLOCK: u32 = 0x5555;
const KEY_RELOAD: u32 = 0xAAAA;
const KEY_START: u32 = 0xCCCC;

/// LSI 典型频率（Hz；数据手册标称 32 kHz，实际在 17–47 kHz 范围，未校准）。
pub const LSI_HZ: u32 = 32_000;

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
            Prescaler::Div8 => 2,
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

/// H10：启动 IWDG：解锁 → 写 `PR`/`RLR` → 等同步 → 重载 → 启动（`KR=0xCCCC`）。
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
// H11：复位原因（RCC_CSR）
// ---------------------------------------------------------------------------

const CSR_RMVF: u32 = 1 << 24;
const CSR_BORRSTF: u32 = 1 << 25;
const CSR_PINRSTF: u32 = 1 << 26;
const CSR_PORRSTF: u32 = 1 << 27;
const CSR_SFTRSTF: u32 = 1 << 28;
/// 独立看门狗复位标志位（`RCC_CSR.IWDGRSTF`，bit29）。
///
/// IWDG 负向测试要用它判断"确实发生了 IWDG 复位"（任务书 §7：不能只靠测试标记推断）。
pub const CSR_IWDGRSTF: u32 = 1 << 29;
const CSR_WWDGRSTF: u32 = 1 << 30;
const CSR_LPWRRSTF: u32 = 1 << 31;

/// 复位原因（按优先级从"最具体"到"最普通"判定；标志是累积的，可能多位同时置位）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResetCause {
    IndependentWatchdog,
    WindowWatchdog,
    Software,
    LowPower,
    BrownOut,
    Pin,
    PowerOn,
    Unknown,
}

/// 读 `RCC_CSR` 的复位标志（高字节；未映射的位读 0）。
#[inline]
pub fn reset_flags() -> u32 {
    rd(RCC_CSR) & 0xFE00_0000
}

/// H11：当前复位原因。多位同时置位时按 IWDG > WWDG > SFT > LPWR > BOR > PIN > POR 取第一个。
pub fn reset_cause() -> ResetCause {
    let f = reset_flags();
    if f & CSR_IWDGRSTF != 0 {
        ResetCause::IndependentWatchdog
    } else if f & CSR_WWDGRSTF != 0 {
        ResetCause::WindowWatchdog
    } else if f & CSR_SFTRSTF != 0 {
        ResetCause::Software
    } else if f & CSR_LPWRRSTF != 0 {
        ResetCause::LowPower
    } else if f & CSR_BORRSTF != 0 {
        ResetCause::BrownOut
    } else if f & CSR_PINRSTF != 0 {
        ResetCause::Pin
    } else if f & CSR_PORRSTF != 0 {
        ResetCause::PowerOn
    } else {
        ResetCause::Unknown
    }
}

/// 清全部复位标志。
///
/// **实测更正（F405，2026-12-20）**：STM32F4 的 `RCC_CSR.RMVF` 实际在 **bit24（`0x0100_0000`）**，
/// 不是常见文档抄写的 bit2 —— 逐个候选位探测：写 bit2/bit8/bit16 后 `RCC_CSR` 仍为 `0x3E00_0000`，
/// 写 bit24 后读回 `0x0000_0000`（`raw_csr` 全部清零）。`software_reset()` 的 `AIRCR` 键值也用
/// 实测路径验证过（见 `m7.iwdg_reset_and_cause`）。
pub fn clear_reset_flags() -> bool {
    let v = rd(RCC_CSR);
    wr(RCC_CSR, v | CSR_RMVF);
    let mut n = 0u32;
    while n < 64 {
        n += 1;
        core::hint::spin_loop();
    }
    reset_flags() == 0
}

/// 诊断：原始 `RCC_CSR`（未经掩码）。
#[inline]
pub fn raw_csr() -> u32 {
    rd(RCC_CSR)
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
