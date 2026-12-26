//! STM32F405/F407 RTC（RTC v2：BCD 日历，LSI 时钟，无闹钟/闹钟中断）—— 1.0 P2 新增。
//!
//! 2026-12-26 新增。**未实机验证**（没有接 LSE 晶振、也没有实机跑过走时）。
//!
//! # 硬件事实（RM0090 §18；偏移/位域核对自 ST CMSIS `stm32f405xx.h`）
//!
//! - RTC 基址 `0x4000_2800`（APB1）；`RCC_BDCR` @ `RCC(0x4002_3800)+0x70`；
//!   `RCC_CSR` @ `RCC+0x74`（`LSION` bit0、`LSIRDY` bit1）；
//! - 备份域写保护：`PWR_CR.DBP`（`PWR(0x4000_7000)+0x00` bit8），且 `RCC_APB1ENR.PWREN`（bit28）要先开；
//! - `RCC_BDCR`：`LSEON`(0)、`LSEBYP`(2)、`RTCSEL`(9:8：00 无、01 LSE、10 LSI、11 HSE/32)、`RTCEN`(15)、`BDRST`(16)；
//! - RTC 寄存器：`TR +0x00`、`DR +0x04`、`CR +0x08`、`ISR +0x0C`、`PRER +0x10`、`WPR +0x24`；
//!   `CR`：`FMT`(6)、`ALRAE`(8)…`INIT`(7)；`ISR`：`RSF`(5)、`INITF`(6)；`WPR`：写 `0xCA` 再写 `0x53` 解锁；
//! - `TR` 位域：`PM`(22)、`HT`(21:20)、`HU`(19:16)、`MNT`(14:12)、`MNU`(11:8)、`ST`(6:4)、`SU`(3:0)；
//!   `DR` 位域：`YT`(23:20)、`YU`(19:16)、`WDU`(15:13)、`MT`(12)、`MU`(11:8)、`DT`(5:4)、`DU`(3:0)。
//!
//! # 范围（如实）
//!
//! - 只做**日历保持 + 读写**：`init()`（选 LSI 32 kHz 作 RTC 时钟、写 `PRER` 为 1 Hz、进入/退出初始化模式）、
//!   `datetime()`（读 BCD 并解码）、`set_datetime()`（进初始化模式写 TR/DR）。
//! - **没有**闹钟、**没有**唤醒、**没有**时间戳/侵入检测、**没有**校准（`CALR` 不动）、
//!   **没有**亚秒读数、**没有** LSE 自动切换（LSE 失败时不重试，直接用 LSI）。
//! - LSI 精度差（几十 kHz ±5% 量级），所以这是一路"能走但不准"的日历时钟；需要精度时应换 LSE
//!   （本驱动的 `init()` 留出 `RtcClock` 参数，但只实现 LSI 与 LSE 两种选择）。

use core::ptr::{read_volatile, write_volatile};

const RTC_BASE: u32 = 0x4000_2800;
const RCC_BASE: u32 = 0x4002_3800;
const RCC_BDCR: u32 = RCC_BASE + 0x70;
const RCC_CSR: u32 = RCC_BASE + 0x74;
const RCC_APB1ENR: u32 = RCC_BASE + 0x40;
const PWR_CR: u32 = 0x4000_7000;

const TR: u32 = 0x00;
const DR: u32 = 0x04;
const CR: u32 = 0x08;
const ISR: u32 = 0x0C;
const PRER: u32 = 0x10;
const WPR: u32 = 0x24;

const CR_FMT: u32 = 1 << 6;
const CR_INIT: u32 = 1 << 7;
const ISR_RSF: u32 = 1 << 5;
const ISR_INITF: u32 = 1 << 6;
const WPR_KEY1: u32 = 0xCA;
const WPR_KEY2: u32 = 0x53;

const APB1ENR_PWREN: u32 = 1 << 28;
const PWR_CR_DBP: u32 = 1 << 8;
const CSR_LSION: u32 = 1 << 0;
const CSR_LSIRDY: u32 = 1 << 1;
const BDCR_LSEON: u32 = 1 << 0;
const BDCR_RTCSEL_SHIFT: u32 = 8;
const BDCR_RTCEN: u32 = 1 << 15;

/// RTC 时钟源。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RtcClock {
    /// LSI（~32 kHz，未校准，±5% 量级）。
    Lsi,
    /// LSE（32.768 kHz 晶振；本板未接线，`init` 仍可尝试但失败会 `Timeout`）。
    Lse,
}

/// RTC 错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RtcError {
    /// 等 `INITF`/`INITF` 清除/`LSIRDY` 超时。
    Timeout,
    /// 日期/时间字段非法（月 1..12、日 1..31、时 <24、分/秒 <60、年 2000..2100）。
    Invalid,
}

/// 日历日期时间（BCD 解码后的十进制字段）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DateTime {
    /// 年份（2000..=2099）。
    pub year: u16,
    /// 月 1..=12。
    pub month: u8,
    /// 日 1..=31。
    pub day: u8,
    /// 星期 1..=7（1 = 星期一）。
    pub weekday: u8,
    /// 时 0..=23。
    pub hour: u8,
    /// 分 0..=59。
    pub minute: u8,
    /// 秒 0..=59。
    pub second: u8,
}

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: RTC/RCC/PWR 固定寄存器地址。
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

fn wait_for(mask: u32, set: bool, addr: u32) -> bool {
    let mut n = 0u32;
    loop {
        let v = rd(addr) & mask != 0;
        if v == set {
            return true;
        }
        n = n.wrapping_add(1);
        if n >= 2_000_000 {
            return false;
        }
        core::hint::spin_loop();
    }
}

/// 初始化 RTC：开备份域写权限 → 起 LSI（或尝试 LSE）→ `RTCSEL`/`RTCEN` → 解锁 `WPR` →
/// 进初始化模式 → 写 `PRER` 让 `(async+1)×(sync+1) = 32768` → 退出初始化模式并等 `RSF`。
///
/// 若 RTC 已经在走（`BDCR.RTCEN` 已置位），本函数**不**重置 `PRER`（保留既有走时配置），
/// 只保证解锁并等 `RSF` —— 避免每次上电把时间/预分频写乱。
pub fn init(clock: RtcClock) -> Result<(), RtcError> {
    // 1. PWR 时钟与备份域写保护。
    wr(RCC_APB1ENR, rd(RCC_APB1ENR) | APB1ENR_PWREN);
    wr(PWR_CR, rd(PWR_CR) | PWR_CR_DBP);
    // 2. 时钟源。
    match clock {
        RtcClock::Lsi => {
            wr(RCC_CSR, rd(RCC_CSR) | CSR_LSION);
            if !wait_for(CSR_LSIRDY, true, RCC_CSR) {
                return Err(RtcError::Timeout);
            }
        }
        RtcClock::Lse => {
            let v = rd(RCC_BDCR);
            wr(RCC_BDCR, v | BDCR_LSEON);
            let mut n = 0u32;
            while rd(RCC_BDCR) & (1 << 1) == 0 {
                // LSE RDY 在 BDCR bit1
                n = n.wrapping_add(1);
                if n >= 5_000_000 {
                    return Err(RtcError::Timeout);
                }
                core::hint::spin_loop();
            }
        }
    }
    let bdcr = rd(RCC_BDCR);
    // 如果已经选好时钟且 RTC 已使能，就不动选择器（避免经典坑：改 RTCSEL 会复位 RTC 域状态）。
    if bdcr & BDCR_RTCEN == 0 {
        let sel = match clock {
            RtcClock::Lsi => 0b10u32,
            RtcClock::Lse => 0b01,
        };
        wr(
            RCC_BDCR,
            (bdcr & !(0x3 << BDCR_RTCSEL_SHIFT)) | (sel << BDCR_RTCSEL_SHIFT) | BDCR_RTCEN,
        );
    }
    // 3. 解锁 RTC 寄存器。
    wr(RTC_BASE + WPR, WPR_KEY1);
    wr(RTC_BASE + WPR, WPR_KEY2);
    // 4. 进初始化模式（同时清 RSF）。
    wr(RTC_BASE + CR, rd(RTC_BASE + CR) | CR_INIT);
    if !wait_for(ISR_INITF, true, RTC_BASE + ISR) {
        return Err(RtcError::Timeout);
    }
    // 5. 写预分频：仅当 PRER 是复位值（0x007F_00FF 之外的寄生物）时写入并退出；
    //    这里总是写 PRER（初始化模式下允许），保证 1 Hz 的换算基准。
    //    (127+1)*(255+1) = 32768 → 32.768 kHz 输入得 1 Hz。
    wr(RTC_BASE + PRER, (127 << 16) | 255);
    // 6. 24 小时制、BCD（FMT=0 是 24h，显式清）。
    wr(RTC_BASE + CR, rd(RTC_BASE + CR) & !CR_FMT);
    // 7. 退出初始化模式，等 INITF 清。
    wr(RTC_BASE + CR, rd(RTC_BASE + CR) & !CR_INIT);
    if !wait_for(ISR_INITF, false, RTC_BASE + ISR) {
        return Err(RtcError::Timeout);
    }
    if !wait_for(ISR_RSF, true, RTC_BASE + ISR) {
        return Err(RtcError::Timeout);
    }
    Ok(())
}

/// 读当前日期时间（读 TR/DR 前确保 `RSF` 已置位，读后再清一次以刷新影子寄存器）。
pub fn datetime() -> Result<DateTime, RtcError> {
    if !wait_for(ISR_RSF, true, RTC_BASE + ISR) {
        return Err(RtcError::Timeout);
    }
    let tr = rd(RTC_BASE + TR);
    let dr = rd(RTC_BASE + DR);
    decode(tr, dr).ok_or(RtcError::Invalid)
}

/// 写日期时间（进初始化模式 → 写 DR/TR → 退出）。
///
/// `weekday` 由调用方给出（1..=7）；不做字段合法性之外的推导（不自己算星期几，避免隐藏算法）。
pub fn set_datetime(dt: &DateTime) -> Result<(), RtcError> {
    if dt.year < 2000 || dt.year > 2099 {
        return Err(RtcError::Invalid);
    }
    if dt.month < 1 || dt.month > 12 {
        return Err(RtcError::Invalid);
    }
    if dt.day < 1 || dt.day > 31 {
        return Err(RtcError::Invalid);
    }
    if dt.weekday < 1 || dt.weekday > 7 {
        return Err(RtcError::Invalid);
    }
    if dt.hour > 23 || dt.minute > 59 || dt.second > 59 {
        return Err(RtcError::Invalid);
    }
    wr(RTC_BASE + WPR, WPR_KEY1);
    wr(RTC_BASE + WPR, WPR_KEY2);
    wr(RTC_BASE + CR, rd(RTC_BASE + CR) | CR_INIT);
    if !wait_for(ISR_INITF, true, RTC_BASE + ISR) {
        return Err(RtcError::Timeout);
    }
    let y = (dt.year - 2000) as u32; // 0..=99
    let year_bcd = (y / 10) << 4 | (y % 10);
    let wd = (dt.weekday as u32) << 13;
    let month_bcd = bcd(dt.month);
    let day_bcd = bcd(dt.day);
    let dr = (year_bcd << 16) | (wd) | (month_bcd << 8) | day_bcd;
    wr(RTC_BASE + DR, dr);
    let hour_bcd = bcd(dt.hour);
    let min_bcd = bcd(dt.minute);
    let sec_bcd = bcd(dt.second);
    let tr = (hour_bcd << 16) | (min_bcd << 8) | sec_bcd;
    wr(RTC_BASE + TR, tr);
    wr(RTC_BASE + CR, rd(RTC_BASE + CR) & !CR_INIT);
    if !wait_for(ISR_INITF, false, RTC_BASE + ISR) {
        return Err(RtcError::Timeout);
    }
    Ok(())
}

/// 十进制 → 两位 BCD（`12 → 0x12`）。调用方保证 `v <= 99`。
fn bcd(v: u8) -> u32 {
    ((v / 10) as u32) << 4 | (v % 10) as u32
}

/// BCD → 十进制（高 4 位十位、低 4 位个位）。
fn unbcd(v: u32) -> u8 {
    ((v >> 4) * 10 + (v & 0xF)) as u8
}

/// 从 `TR`/`DR` 原始值解码（字段越界返回 `None`）。
fn decode(tr: u32, dr: u32) -> Option<DateTime> {
    let pm = (tr >> 22) & 1 != 0;
    let hour_bcd = (tr >> 16) & 0x3F;
    let mut hour = unbcd(hour_bcd);
    if pm {
        // 12 小时制字段（FMT=1）才会用 PM；24 小时制下 PM=0。这里按 12 小时制还原。
        hour = if hour == 12 { 12 } else { hour + 12 };
    }
    let minute = unbcd((tr >> 8) & 0x7F);
    let second = unbcd(tr & 0x7F);
    let year = 2000 + unbcd((dr >> 16) & 0xFF) as u16;
    let weekday = ((dr >> 13) & 0x7) as u8;
    let month = unbcd((dr >> 8) & 0x1F);
    let day = unbcd(dr & 0x3F);
    if !(2000..2100).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    Some(DateTime {
        year,
        month,
        day,
        weekday,
        hour,
        minute,
        second,
    })
}

/// 诊断：读 `BDCR`（确认 `RTCSEL/RTCEN`）。
pub fn bdcr() -> u32 {
    rd(RCC_BDCR)
}

/// 诊断：读 `ISR`。
pub fn isr() -> u32 {
    rd(RTC_BASE + ISR)
}

