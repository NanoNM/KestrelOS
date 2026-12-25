//! STM32H743 I2C（I2C v2 外设）—— **阶段一**：实例映射、时钟、GPIO AF、TIMINGR 与回读校验。
//!
//! writer NanoNM（人类）2026-12-25 留的占位；2026-12-26 补齐阶段一。
//!
//! # 与 STM32F4 的关系
//!
//! **完全独立**：不引用 F4 的 `i2c.rs`，也不套用 F4 的 `CCR`/`TRISE`/`SR1`/`SR2` 逻辑。
//! H743 是 I2C v2 外设：时序用 `TIMINGR`（SCLL/SCLH/SDADEL/SCLDEL/PRESC），状态用
//! `ISR`/`ICR`（而不是 F4 的 SR1/SR2），配置走 `CR2.SADD/NBYTES/START`。
//!
//! # 硬件事实（RM0433 §53；寄存器偏移按 I2C v2）
//!
//! | 实例 | 基址 | 总线 | 内核时钟 | RCC 使能/复位 |
//! | --- | --- | --- | --- | --- |
//! | I2C1 | 0x4000_5400 | APB1 | PCLK1（D2CCIP2R.I2C123SEL=0） | APB1LENR bit21 / APB1LRSTR bit21 |
//! | I2C2 | 0x4000_5800 | APB1 | PCLK1 | APB1LENR bit22 / APB1LRSTR bit22 |
//! | I2C3 | 0x4000_5C00 | APB1 | PCLK1 | APB1LENR bit23 / APB1LRSTR bit23 |
//! | I2C4 | 0x5800_1C00 | APB4 | PCLK4（D3CCIPR.I2C4SEL=0） | APB4ENR bit7 / APB4RSTR bit7 |
//!
//! 寄存器：CR1 +0x00、CR2 +0x04、OAR1 +0x08、OAR2 +0x0C、TIMINGR +0x10、TIMEOUTR +0x14、
//! ISR +0x18、ICR +0x1C、PECR +0x20、RXDR +0x24、TXDR +0x28。
//!
//! 内核时钟**不写死**：`clock::i2c_kernel_hz()` 读 RCC 分频与 CCIPR 选择器来算
//! （改 PCLK 或换内核时钟源后时序自动跟着变）。
//!
//! # 阶段一范围
//!
//! 只做初始化：RCC 门控 + 引脚 AF/开漏/上拉/速度 + `TIMINGR` + `CR1.PE=1` + 回读校验。
//! **没有**收发事务（`START/NBYTES/TXDR/RXDR` 留下阶段二）；未接从设备时总线保持空闲。

use core::ptr::{read_volatile, write_volatile};

use crate::platform::Pin;

use super::{clock, gpio, pinmux, rcc};

// ---- 实例 ------------------------------------------------------------------

const I2C1_BASE: u32 = 0x4000_5400;
const I2C2_BASE: u32 = 0x4000_5800;
const I2C3_BASE: u32 = 0x4000_5C00;
const I2C4_BASE: u32 = 0x5800_1C00;

/// I2C 实例（I2C1..I2C4）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Instance {
    I2c1,
    I2c2,
    I2c3,
    I2c4,
}

impl Instance {
    /// 寄存器基址。
    pub fn base(self) -> u32 {
        match self {
            Instance::I2c1 => I2C1_BASE,
            Instance::I2c2 => I2C2_BASE,
            Instance::I2c3 => I2C3_BASE,
            Instance::I2c4 => I2C4_BASE,
        }
    }

    /// 序号 1..=4。
    pub fn index(self) -> u8 {
        match self {
            Instance::I2c1 => 1,
            Instance::I2c2 => 2,
            Instance::I2c3 => 3,
            Instance::I2c4 => 4,
        }
    }

    /// 时钟模块的实例枚举（`clock::i2c_kernel_hz` 的参数类型）。
    pub fn clock_instance(self) -> clock::I2cClockInstance {
        match self {
            Instance::I2c1 => clock::I2cClockInstance::I2c1,
            Instance::I2c2 => clock::I2cClockInstance::I2c2,
            Instance::I2c3 => clock::I2cClockInstance::I2c3,
            Instance::I2c4 => clock::I2cClockInstance::I2c4,
        }
    }

    fn peripheral(self) -> rcc::Peripheral {
        match self {
            Instance::I2c1 => rcc::Peripheral::I2c1,
            Instance::I2c2 => rcc::Peripheral::I2c2,
            Instance::I2c3 => rcc::Peripheral::I2c3,
            Instance::I2c4 => rcc::Peripheral::I2c4,
        }
    }

    fn pinmux(self) -> pinmux::I2c {
        match self {
            Instance::I2c1 => pinmux::I2c::I2c1,
            Instance::I2c2 => pinmux::I2c::I2c2,
            Instance::I2c3 => pinmux::I2c::I2c3,
            Instance::I2c4 => pinmux::I2c::I2c4,
        }
    }
}

// ---- 寄存器偏移与位域（I2C v2） ---------------------------------------------

const CR1: u32 = 0x00;
const CR2: u32 = 0x04;
const TIMINGR: u32 = 0x10;
const ISR: u32 = 0x18;
const ICR: u32 = 0x1C;

/// `CR1.PE`（bit0）：外设使能。
const CR1_PE: u32 = 1 << 0;
/// `CR1.ANFOFF`（bit12）：0 = 模拟滤波器开（默认）。
const CR1_ANFOFF: u32 = 1 << 12;
/// `CR1.DNF`（bits 11:8）：数字滤波器长度（0 = 关）。
const CR1_DNF_SHIFT: u32 = 8;
const CR1_DNF_MASK: u32 = 0xF << CR1_DNF_SHIFT;
/// `ISR.BUSY`（bit15）：总线忙。
const ISR_BUSY: u32 = 1 << 15;
/// `ISR.NACKF`（bit4）。
pub const ISR_NACKF: u32 = 1 << 4;
/// `ISR` 的其余标志位。
const ISR_TXIS: u32 = 1 << 1;
const ISR_RXNE: u32 = 1 << 2;
const ISR_STOPF: u32 = 1 << 5;
const ISR_TC: u32 = 1 << 6;
/// 错误标志：`BERR`(bit8)、`ARLO`(9)、`OVR`(10)、`TIMEOUT`(12)。
const ISR_ERR_MASK: u32 = (1 << 8) | (1 << 9) | (1 << 10) | (1 << 12);

/// `CR2` 字段：`SADD`（bit0..9；7 位地址左移一位）、`RD_WRN`(10)、`START`(13)、`STOP`(14)、
/// `NBYTES`(16..23)、`RELOAD`(24)、`AUTOEND`(25)、`PEC`(26)。
const CR2_RD_WRN: u32 = 1 << 10;
const CR2_START: u32 = 1 << 13;
const CR2_STOP: u32 = 1 << 14;
const CR2_NBYTES_SHIFT: u32 = 16;
const CR2_AUTOEND: u32 = 1 << 25;

/// `ICR`：清所有标志（`STOPCF|NACKCF|BERRCF|ARLOCF|OVRCF|PECCF|TIMOUTCF|ALERTCF`）。
const ICR_CLEAR_ALL: u32 = 0x3F38;

/// `RXDR` / `TXDR` 偏移。
const RXDR: u32 = 0x24;
const TXDR: u32 = 0x28;

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: I2C 寄存器固定地址；调用方保证外设时钟已使能。
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

// ---- 错误 ------------------------------------------------------------------

/// I2C 错误（阶段一：初始化；阶段二：传输）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum I2cError {
    /// 引脚不是该实例合法的 SCL/SDA 对（见 `pinmux::i2c_pins`）。
    Pin,
    /// 目标速率不支持（只支持 100 kHz / 400 kHz）或无法算出一组合法时序。
    Speed,
    /// 取不到该实例的内核时钟（CCIPR 选择器不是默认 PCLK 路径）。
    KernelClock,
    /// 初始化后回读校验失败（CR1.PE 或 TIMINGR 不符）。
    Verify,
    /// 7 位地址超出 0x00..=0x7F。
    Addr,
    /// 从机对地址/数据回 NACK（最典型：该地址上没有器件）。
    NoAck,
    /// 等标志超时（总线被拉住 / 从机时钟拉伸过久）。返回前已把总线释放。
    Timeout,
    /// 总线错误标志（`BERR`/`ARLO`/`OVR`/`TIMEOUT`）或传输前总线已忙。
    Bus,
    /// 单次消息超过 255 字节（`CR2.NBYTES` 只有 8 位；`RELOAD` 分段留阶段三）。
    TooLong,
}

// ---- TIMINGR 计算 ----------------------------------------------------------

/// 时序参数（各字段已换算成 TIMINGR 里的值）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Timing {
    /// `PRESC`：t_PRESC = (PRESC+1) × t_I2CCLK。
    pub presc: u32,
    /// `SCLL`：t_SCLL = (SCLL+1) × t_PRESC。
    pub scll: u32,
    /// `SCLH`：t_SCLH = (SCLH+1) × t_PRESC。
    pub sclh: u32,
    /// `SDADEL`：t_SDADEL = SDADEL × t_PRESC。
    pub sdadel: u32,
    /// `SCLDEL`：t_SCLDEL = (SCLDEL+1) × t_PRESC。
    pub scldel: u32,
    /// 计算时用的内核时钟（Hz）——只作诊断/回读比对用。
    pub kernel_hz: u32,
    /// 目标速率（Hz）。
    pub speed_hz: u32,
}

impl Timing {
    /// 拼成 `TIMINGR` 寄存器值：`PRESC[31:28] SCLDEL[23:20] SDADEL[19:16] SCLH[15:8] SCLL[7:0]`。
    pub const fn timingr(&self) -> u32 {
        ((self.presc & 0xF) << 28)
            | ((self.scldel & 0xF) << 20)
            | ((self.sdadel & 0xF) << 16)
            | ((self.sclh & 0xFF) << 8)
            | (self.scll & 0xFF)
    }
}

/// 总线电气参数（按时序余量与引脚实际 RC 调整；默认是 I2C 规范上限内的常见值）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BusParams {
    /// SCL/SDA 上升时间（ns）——由外部上拉与线容决定，占掉高电平时间。
    pub rise_ns: u32,
    /// SCL/SDA 下降时间（ns）——驱动器压摆能力。
    pub fall_ns: u32,
    /// 输入滤波器引入的固定延迟（ns）：模拟滤波器（ANFOFF=0）典型 30–50 ns。
    pub filter_ns: u32,
}

impl Default for BusParams {
    fn default() -> Self {
        BusParams {
            rise_ns: 300,
            fall_ns: 100,
            filter_ns: 50,
        }
    }
}

/// 由内核时钟与目标速率算 `TIMINGR` 时序。
///
/// # 计算依据（RM0433 §53.4.10 的 TIMINGR 定义）
///
/// 记 `t_I2CCLK = 1 / kernel_hz`、`t_PRESC = (PRESC+1) × t_I2CCLK`。每条计数的时间是：
///
/// ```text
/// t_SCLL   = (SCLL+1)   × t_PRESC     （驱动 SCL 低电平的计数）
/// t_SCLH   = (SCLH+1)   × t_PRESC     （释放 SCL 到下一个低电平的计数）
/// t_SDADEL =  SDADEL    × t_PRESC     （SCL 下降沿到 SDA 变化，数据保持）
/// t_SCLDEL = (SCLDEL+1) × t_PRESC     （SDA 变化到 SCL 上升沿，数据建立）
/// ```
///
/// 开漏总线的**上升沿由外部上拉拉起来**，外设只能决定"拉低"和"释放"的时刻，于是：
///
/// ```text
/// T_actual ≈ t_SCLL + t_SCLH + t_rise          （周期 = 低 + 高 + 上升沿）
///   t_LOW  = t_SCLL          （低电平由外设主动拉低，含下降沿）
///   t_HIGH = t_SCLH + t_rise （释放后先上升 t_rise，再保持到下次拉低）
/// ```
///
/// 步骤：
/// 1. **选 PRESC**：取满足下列三条**字段容量**下限的最小 `t_PRESC`（分辨率最好），
///    再按 `t_I2CCLK` 向上取整到能实现的档位（上限 15，即 `PRESC ≤ 15`）：
///    - `t_PRESC ≥ (t_LOW_min + t_filter) / 256`（SCLL 只有 8 位）；
///    - `t_PRESC ≥ (t_su_dat + t_filter) / 16`（SCLDEL 只有 4 位）；
///    - `t_PRESC ≥ (t_fall + t_filter) / 15`（SDADEL 只有 4 位且无 +1）。
/// 2. **SCLL**：`ceil((t_LOW_min + t_filter) / t_PRESC) - 1`（低电平覆盖规范 t_LOW 再加滤波延迟）；
/// 3. **SCLH**：`ceil((t_period - t_SCLL - t_rise) / t_PRESC) - 1`
///    （周期扣掉低电平和上升沿，剩下的由外设计数 → `t_HIGH = t_SCLH + t_rise`）；
/// 4. **SDADEL**（数据保持，SCL 下降沿到 SDA 变化）：`ceil((t_fall + t_filter) / t_PRESC)`；
/// 5. **SCLDEL**（数据建立，SDA 变化到 SCL 上升）：`ceil((t_su_dat + t_filter) / t_PRESC) - 1`；
///    其中 `t_su_dat` 取规范最小建立时间（100 kHz: 250 ns、400 kHz: 100 ns）。
///
/// 规范最小时间：100 kHz（标准模式）tLOW=4.7 µs、tHIGH=4.0 µs；400 kHz（快速模式）
/// tLOW=1.3 µs、tHIGH=0.6 µs。算完用**上述实际公式回代校验**：`t_SCLL ≥ tLOW_min`、
/// `t_SCLH + t_rise ≥ tHIGH_min`、`f_SCL = 1/(t_SCLL+t_SCLH+t_rise)` 与目标偏差 ±20% 内，
/// 且各字段不溢出，否则返回 `None`（调用方不下寄存器）。
pub fn timing(kernel_hz: u32, speed_hz: u32, p: BusParams) -> Option<Timing> {
    if kernel_hz == 0 {
        return None;
    }
    // 只有 100 kHz / 400 kHz 两种模式（其它速率留阶段二按需扩展）。
    let (t_low_min, t_high_min, t_su_dat): (u32, u32, u32) = match speed_hz {
        100_000 => (4_700, 4_000, 250),
        400_000 => (1_300, 600, 100),
        _ => return None,
    };
    let t_period = 1_000_000_000u32 / speed_hz; // ns
    // 内核时钟周期（ns，向下取整至少 1）。
    let t_i2c = (1_000_000_000u32 / kernel_hz).max(1);

    // 1) 字段容量下限 → 最小可用的 t_PRESC（向上取整到 t_I2CCLK 的整数倍档位）。
    let ceil_div = |a: u32, b: u32| -> u32 { a / b + u32::from(a % b != 0) };
    let t_presc_min = ceil_div(t_low_min + p.filter_ns, 256)
        .max(ceil_div(t_su_dat + p.filter_ns, 16))
        .max(ceil_div(p.fall_ns + p.filter_ns, 15))
        .max(t_i2c);
    let presc = (ceil_div(t_presc_min, t_i2c)).saturating_sub(1).min(15);
    let t_presc = (presc + 1) * t_i2c;

    // 2) SCLL。
    let scll = ceil_div(t_low_min + p.filter_ns, t_presc).saturating_sub(1);
    // 3) SCLH：扣掉低电平与上升沿。
    let t_scll = (scll + 1) * t_presc;
    let overhead = p.rise_ns.saturating_add(t_scll);
    if t_period <= overhead {
        return None;
    }
    let sclh = ceil_div(t_period - overhead, t_presc).saturating_sub(1);
    // 4) SDADEL。
    let sdadel = ceil_div(p.fall_ns + p.filter_ns, t_presc).min(15);
    // 5) SCLDEL。
    let scldel = ceil_div(t_su_dat + p.filter_ns, t_presc).saturating_sub(1);

    // 字段宽度校验（8 位 / 4 位）。
    if scll > 0xFF || sclh > 0xFF || sdadel > 0xF || scldel > 0xF {
        return None;
    }

    // 回代校验：低/高电平不低于规范最小值，实际频率在目标 ±20% 内。
    let t_sclh = (sclh + 1) * t_presc;
    if t_scll < t_low_min || t_sclh + p.rise_ns < t_high_min {
        return None;
    }
    let f_actual = 1_000_000_000u64 / (t_scll as u64 + t_sclh as u64 + p.rise_ns as u64);
    let dev = (f_actual as i64 - speed_hz as i64).abs();
    if dev * 100 > speed_hz as i64 * 20 {
        return None;
    }

    Some(Timing {
        presc,
        scll,
        sclh,
        sdadel,
        scldel,
        kernel_hz,
        speed_hz,
    })
}

// ---- 初始化 ----------------------------------------------------------------

/// 已初始化的 I2C 主机（阶段二起可在其上做 probe / write / read / write_read / recover）。
pub struct I2c {
    inst: Instance,
    scl: Pin,
    sda: Pin,
    kernel_hz: u32,
    timing: Timing,
    /// 单次传输的等标志预算（µs）。
    timeout_us: u32,
}

impl I2c {
    /// 读回 `CR1`。
    pub fn cr1(&self) -> u32 {
        rd(self.inst.base() + CR1)
    }

    /// 读回 `TIMINGR`。
    pub fn timingr(&self) -> u32 {
        rd(self.inst.base() + TIMINGR)
    }

    /// 读回 `ISR`。
    pub fn isr(&self) -> u32 {
        rd(self.inst.base() + ISR)
    }

    /// 阶段一：总线是否空闲（`ISR.BUSY == 0`）。
    pub fn is_idle(&self) -> bool {
        self.isr() & ISR_BUSY == 0
    }

    /// 本次初始化算出的时序参数。
    pub fn timing(&self) -> Timing {
        self.timing
    }

    /// 本次初始化用的内核时钟（Hz）。
    pub fn kernel_hz(&self) -> u32 {
        self.kernel_hz
    }

    /// 目标速率（Hz）。
    pub fn speed_hz(&self) -> u32 {
        self.timing.speed_hz
    }

    /// 实例。
    pub fn instance(&self) -> Instance {
        self.inst
    }

    /// 设置单次传输的等标志预算（µs；默认 25 ms，符合 I2C 规范的 25 ms 上限量级）。
    pub fn set_timeout_us(&mut self, us: u32) {
        self.timeout_us = us.max(1);
    }

    /// 当前等标志预算（µs）。
    pub fn timeout_us(&self) -> u32 {
        self.timeout_us
    }

    /// 读回 `CR2`（诊断）。
    pub fn cr2(&self) -> u32 {
        rd(self.inst.base() + CR2)
    }

    /// 诊断：错误标志是否为 0（`BERR`/`ARLO`/`OVR`/`TIMEOUT`）。
    pub fn no_error_flags(&self) -> bool {
        self.isr() & ISR_ERR_MASK == 0
    }

    /// 诊断：标志是否全清（除 `BUSY` 之外的 `ISR` 应为 0 —— `TXE`/`TXIS` 在空闲时会置位，
    /// 因此只看错误/完成标志）。
    pub fn flags_clear(&self) -> bool {
        let isr = self.isr();
        isr & (ISR_NACKF | ISR_STOPF | ISR_TC | ISR_ERR_MASK) == 0
    }

    // ---- 阶段二：主机传输 ------------------------------------------------

    /// 等 `ISR` 的 `mask` 置位：`Ok(true)` = 置位；`Ok(false)` = 期间出现 NACK；
    /// 错误标志（`BERR`/`ARLO`/`OVR`/`TIMEOUT`）→ `Bus`；超预算 → `Timeout`。
    fn wait_any(&self, mask: u32) -> Result<bool, I2cError> {
        let base = self.inst.base();
        // 预算换算：按 CPU 时钟把 µs 折成迭代次数（每轮约 3–4 个指令周期，取 1/4 保守）。
        let per_us = (clock::sysclk_hz() / 4_000_000).max(1);
        let mut n = (self.timeout_us.saturating_mul(per_us)).max(1);
        loop {
            let isr = rd(base + ISR);
            if isr & ISR_NACKF != 0 {
                return Ok(false);
            }
            if isr & ISR_ERR_MASK != 0 {
                return Err(I2cError::Bus);
            }
            if isr & mask != 0 {
                return Ok(true);
            }
            if n == 0 {
                return Err(I2cError::Timeout);
            }
            n -= 1;
        }
    }

    /// 等 `AUTOEND` 传输结束：`STOPF`（硬件自动发了 STOP）。
    fn wait_stop(&self) -> Result<bool, I2cError> {
        self.wait_any(ISR_STOPF)
    }

    /// 传输失败后的收尾：必要时手工发 STOP，清标志，保证总线回到空闲。
    fn abort(&self) {
        let base = self.inst.base();
        let isr = rd(base + ISR);
        // 只在"总线仍被占用且没有 STOP 在途"时手工补 STOP。
        if isr & ISR_BUSY != 0 && isr & ISR_STOPF == 0 {
            wr(base + CR2, rd(base + CR2) | CR2_STOP);
            // 短等（约 1 ms 量级）：STOP 正常在几个位时间内完成（100 kHz 下 ≤ 100 µs）。
            let per_us = (clock::sysclk_hz() / 4_000_000).max(1);
            let mut n = per_us.saturating_mul(1_000);
            while n > 0 && rd(base + ISR) & ISR_STOPF == 0 {
                n -= 1;
            }
        }
        // 读走可能残留的接收字节（RXNE 只能靠读 RXDR 清）。
        if rd(base + ISR) & ISR_RXNE != 0 {
            let _ = rd(base + RXDR);
        }
        wr(base + ICR, ICR_CLEAR_ALL);
    }

    /// 地址探测：`START + 读地址`（`RD_WRN=1`，读 1 字节后自动 STOP）。
    ///
    /// `Ok(())` = 该地址有器件应答（ACK）；`Err(NoAck)` = 无器件。读地址不会写任何寄存器。
    pub fn probe(&self, addr7: u8) -> Result<(), I2cError> {
        if addr7 > 0x7F {
            return Err(I2cError::Addr);
        }
        self.begin()?;
        let base = self.inst.base();
        wr(
            base + CR2,
            ((addr7 as u32) << 1) | CR2_RD_WRN | (1 << CR2_NBYTES_SHIFT) | CR2_START | CR2_AUTOEND,
        );
        match self.wait_stop() {
            Ok(true) => {
                if rd(base + ISR) & ISR_RXNE != 0 {
                    let _ = rd(base + RXDR);
                }
                wr(base + ICR, ICR_CLEAR_ALL);
                Ok(())
            }
            Ok(false) => {
                self.abort();
                Err(I2cError::NoAck)
            }
            Err(e) => {
                self.abort();
                Err(e)
            }
        }
    }

    /// 主机发送：`START + 地址(写) + data + STOP`（`AUTOEND=1`）。
    pub fn write(&self, addr7: u8, data: &[u8]) -> Result<(), I2cError> {
        if addr7 > 0x7F {
            return Err(I2cError::Addr);
        }
        if data.is_empty() || data.len() > 255 {
            return Err(I2cError::TooLong);
        }
        self.begin()?;
        let base = self.inst.base();
        wr(
            base + CR2,
            ((addr7 as u32) << 1)
                | ((data.len() as u32) << CR2_NBYTES_SHIFT)
                | CR2_START
                | CR2_AUTOEND,
        );
        for &b in data {
            match self.wait_any(ISR_TXIS) {
                Ok(true) => wr(base + TXDR, b as u32),
                Ok(false) => {
                    self.abort();
                    return Err(I2cError::NoAck);
                }
                Err(e) => {
                    self.abort();
                    return Err(e);
                }
            }
        }
        match self.wait_stop() {
            Ok(true) => {
                wr(base + ICR, ICR_CLEAR_ALL);
                Ok(())
            }
            Ok(false) => {
                self.abort();
                Err(I2cError::NoAck)
            }
            Err(e) => {
                self.abort();
                Err(e)
            }
        }
    }

    /// 主机接收：`START + 地址(读) + N 字节 + STOP`（`AUTOEND=1`）。
    pub fn read(&self, addr7: u8, buf: &mut [u8]) -> Result<(), I2cError> {
        if addr7 > 0x7F {
            return Err(I2cError::Addr);
        }
        if buf.is_empty() || buf.len() > 255 {
            return Err(I2cError::TooLong);
        }
        self.begin()?;
        let base = self.inst.base();
        wr(
            base + CR2,
            ((addr7 as u32) << 1)
                | ((buf.len() as u32) << CR2_NBYTES_SHIFT)
                | CR2_RD_WRN
                | CR2_START
                | CR2_AUTOEND,
        );
        for slot in buf.iter_mut() {
            match self.wait_any(ISR_RXNE) {
                Ok(true) => *slot = (rd(base + RXDR) & 0xFF) as u8,
                Ok(false) => {
                    self.abort();
                    return Err(I2cError::NoAck);
                }
                Err(e) => {
                    self.abort();
                    return Err(e);
                }
            }
        }
        match self.wait_stop() {
            Ok(true) => {
                wr(base + ICR, ICR_CLEAR_ALL);
                Ok(())
            }
            Ok(false) => {
                self.abort();
                Err(I2cError::NoAck)
            }
            Err(e) => {
                self.abort();
                Err(e)
            }
        }
    }

    /// 写后读（**repeated START**）：`START + addr(W) + wr_bytes`，**不发 STOP**，
    /// 再用 `CR2.RD_WRN + NBYTES` 触发第二个 START（地址读）+ `rd_bytes` + STOP。
    ///
    /// 读寄存器的标准形态（从机内部地址指针在 repeated START 期间保持）。
    pub fn write_read(
        &self,
        addr7: u8,
        wr_bytes: &[u8],
        rd_bytes: &mut [u8],
    ) -> Result<(), I2cError> {
        if addr7 > 0x7F {
            return Err(I2cError::Addr);
        }
        if wr_bytes.is_empty() || wr_bytes.len() > 255 {
            return Err(I2cError::TooLong);
        }
        if rd_bytes.is_empty() || rd_bytes.len() > 255 {
            return Err(I2cError::TooLong);
        }
        self.begin()?;
        let base = self.inst.base();
        let sadd = (addr7 as u32) << 1;

        // 第一段：写方向，**不开 AUTOEND**（发完 TC 后保住总线，不发 STOP）。
        wr(
            base + CR2,
            sadd | ((wr_bytes.len() as u32) << CR2_NBYTES_SHIFT) | CR2_START,
        );
        for &b in wr_bytes {
            match self.wait_any(ISR_TXIS) {
                Ok(true) => wr(base + TXDR, b as u32),
                Ok(false) => {
                    self.abort();
                    return Err(I2cError::NoAck);
                }
                Err(e) => {
                    self.abort();
                    return Err(e);
                }
            }
        }
        // 第一段结束：TC 置位（没有 STOP）。
        match self.wait_any(ISR_TC) {
            Ok(true) => {}
            Ok(false) => {
                self.abort();
                return Err(I2cError::NoAck);
            }
            Err(e) => {
                self.abort();
                return Err(e);
            }
        }

        // 第二段：再置 `START`（总线仍被占用 → 硬件发 **repeated START**，不夹 STOP）
        // + `RD_WRN` 切到读 + `NBYTES` + `AUTOEND`（读完自动 STOP）。
        wr(
            base + CR2,
            sadd
                | ((rd_bytes.len() as u32) << CR2_NBYTES_SHIFT)
                | CR2_RD_WRN
                | CR2_START
                | CR2_AUTOEND,
        );
        for slot in rd_bytes.iter_mut() {
            match self.wait_any(ISR_RXNE) {
                Ok(true) => *slot = (rd(base + RXDR) & 0xFF) as u8,
                Ok(false) => {
                    self.abort();
                    return Err(I2cError::NoAck);
                }
                Err(e) => {
                    self.abort();
                    return Err(e);
                }
            }
        }
        match self.wait_stop() {
            Ok(true) => {
                wr(base + ICR, ICR_CLEAR_ALL);
                Ok(())
            }
            Ok(false) => {
                self.abort();
                Err(I2cError::NoAck)
            }
            Err(e) => {
                self.abort();
                Err(e)
            }
        }
    }

    /// 传输前置检查：外设已使能、总线空闲、标志已清。不满足 → `Bus`（先尝试清标志再判）。
    fn begin(&self) -> Result<(), I2cError> {
        let base = self.inst.base();
        if rd(base + CR1) & CR1_PE == 0 {
            return Err(I2cError::Verify);
        }
        wr(base + ICR, ICR_CLEAR_ALL);
        if rd(base + ISR) & ISR_BUSY != 0 {
            return Err(I2cError::Bus);
        }
        Ok(())
    }

    /// 总线恢复：按 I2C 规范用 GPIO 手动敲 9 个 SCL 时钟 + 一个 STOP，再回到 AF 复用。
    ///
    /// 触发场景：从机在传输中掉电/复位，把 SDA 拉低导致 `ISR.BUSY` 卡住。
    /// 恢复期间 `CR1.PE=0`（外设释放引脚），完成后重新使能并**回读** `CR1.PE`/`TIMINGR`。
    pub fn recover(&self) -> Result<(), I2cError> {
        let base = self.inst.base();
        let af = pinmux::af_for_pins(self.inst.pinmux(), self.scl, self.sda).ok_or(I2cError::Pin)?;

        // 1) 外设退场：PE=0 + 清标志（引脚回到 GPIO 控制）。
        wr(base + CR1, 0);
        wr(base + ICR, ICR_CLEAR_ALL);

        // 2) 两脚切成开漏 GPIO 输出（保持 OTYPER 开漏，写高 = 释放总线）。
        if !gpio::set_open_drain_output(self.scl) || !gpio::set_open_drain_output(self.sda) {
            return Err(I2cError::Pin);
        }
        gpio::write_level(self.scl, true);
        gpio::write_level(self.sda, true);
        spin_us(self.kernel_hz, 5);

        // 3) 最多 9 个时钟：SDA 被从机拉住时，每来一个 SCL 它会吐出一位，直到释放 SDA。
        for _ in 0..9 {
            gpio::write_level(self.scl, false);
            spin_us(self.kernel_hz, 5);
            gpio::write_level(self.scl, true);
            spin_us(self.kernel_hz, 5);
        }

        // 4) 手工 STOP：SCL 高电平期间 SDA 由低到高。
        gpio::write_level(self.sda, false);
        spin_us(self.kernel_hz, 5);
        gpio::write_level(self.scl, true);
        spin_us(self.kernel_hz, 5);
        gpio::write_level(self.sda, true);
        spin_us(self.kernel_hz, 5);

        // 5) 回到 AF 复用并恢复外设配置（TIMINGR 保留原值；PE=1）。
        let pins = [(self.scl, af), (self.sda, af)];
        for (pin, af) in pins {
            if !gpio::init_alt(
                pin,
                af,
                gpio::AltDrive::OpenDrain,
                gpio::Pull::Up,
                gpio::OutputSpeed::VeryHigh,
            ) {
                return Err(I2cError::Pin);
            }
        }
        wr(base + TIMINGR, self.timing.timingr());
        wr(base + CR1, CR1_PE);
        wr(base + ICR, ICR_CLEAR_ALL);
        if rd(base + CR1) & CR1_PE == 0 || rd(base + TIMINGR) != self.timing.timingr() {
            return Err(I2cError::Verify);
        }
        if rd(base + ISR) & ISR_BUSY != 0 {
            return Err(I2cError::Bus);
        }
        Ok(())
    }

    /// 关闭外设并释放时钟。
    pub fn deinit(&self) {
        let base = self.inst.base();
        wr(base + CR1, rd(base + CR1) & !CR1_PE);
        self.inst.peripheral().disable();
    }
}

/// 粗略的 µs 级忙等（用内核时钟折算迭代次数；只用于总线恢复的时序间隔，不做精度保证）。
fn spin_us(kernel_hz: u32, us: u32) {
    // 每轮约 4 个指令周期。
    let iters = (kernel_hz / 4_000_000).max(1).saturating_mul(us);
    let mut n = iters;
    while n > 0 {
        core::hint::spin_loop();
        n -= 1;
    }
}

/// 初始化 `inst` 为主机（100 kHz / 400 kHz），配置 `scl`/`sda` 的 AF、开漏、上拉、速度。
///
/// 顺序（按 RM0433 的 I2C 初始化建议）：
/// 1. 校验引脚对与速率（不合法直接返回，绝不先动寄存器）；
/// 2. 取内核时钟（`clock::i2c_kernel_hz`，不写死 PCLK1）；
/// 3. 打开并复位 I2C 外设的 RCC 门控（`rcc::Peripheral::*`：使能 + 复位脉冲）；
/// 4. GPIO：AF + 开漏 + 上拉 + 高速；
/// 5. `CR1.PE = 0` → 写 `TIMINGR` → `CR1.PE = 1`；
/// 6. **回读校验**：`CR1.PE == 1` 且 `TIMINGR == 计算值`，否则 `Err(I2cError::Verify)`。
pub fn init(
    inst: Instance,
    scl: Pin,
    sda: Pin,
    speed_hz: u32,
    params: BusParams,
) -> Result<I2c, I2cError> {
    // 1) 引脚对校验。
    let af = pinmux::af_for_pins(inst.pinmux(), scl, sda).ok_or(I2cError::Pin)?;

    // 2) 内核时钟（不写死：来自 clock::i2c_kernel_hz）。
    let kernel_hz = clock::i2c_kernel_hz(inst.clock_instance()).ok_or(I2cError::KernelClock)?;
    let timing = timing(kernel_hz, speed_hz, params).ok_or(I2cError::Speed)?;

    // 3) RCC：使能 + 复位脉冲（复位前先把 PE 清掉，避免遗留状态影响）。
    let periph = inst.peripheral();
    periph.enable();
    periph.reset();

    // 4) GPIO AF / 开漏 / 上拉 / 高速。
    if !gpio::init_alt(
        scl,
        af,
        gpio::AltDrive::OpenDrain,
        gpio::Pull::Up,
        gpio::OutputSpeed::VeryHigh,
    ) {
        return Err(I2cError::Pin);
    }
    if !gpio::init_alt(
        sda,
        af,
        gpio::AltDrive::OpenDrain,
        gpio::Pull::Up,
        gpio::OutputSpeed::VeryHigh,
    ) {
        return Err(I2cError::Pin);
    }

    // 5) CR1.PE=0 → TIMINGR → CR1.PE=1（模拟滤波器保持开、DNF=0）。
    let base = inst.base();
    wr(base + CR1, 0);
    // 先清掉可能残留的标志（阶段一不产生传输，但复位后清一遍更稳）。
    wr(base + ICR, 0x3F38);
    wr(base + TIMINGR, timing.timingr());
    wr(base + CR1, CR1_PE);

    // 6) 回读校验。
    let cr1 = rd(base + CR1);
    let timingr = rd(base + TIMINGR);
    if cr1 & CR1_PE == 0 || timingr != timing.timingr() {
        return Err(I2cError::Verify);
    }
    // 顺带确认没有误开数字滤波器/模拟滤波器被关（与 TIMINGR 的滤波余量假设一致）。
    if cr1 & CR1_ANFOFF != 0 || (cr1 & CR1_DNF_MASK) != 0 {
        return Err(I2cError::Verify);
    }
    let _ = ISR_NACKF; // NACK 标志位（传输阶段用；此处保留常量引用避免告警）。

    Ok(I2c {        inst,
        scl,
        sda,
        kernel_hz,
        timing,
        timeout_us: DEFAULT_TIMEOUT_US,
    })
}

/// 默认等标志预算（µs）：I2C 规范里标准模式的事务上限约 25 ms。
pub const DEFAULT_TIMEOUT_US: u32 = 25_000;
