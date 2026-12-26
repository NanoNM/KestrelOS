//! STM32F405/F407 ADC（ADC1，**F4 传统 ADC**：`SR/CR1/CR2/SMPR/SQR/DR` + `CCR`）—— 单次/连续转换。
//!
//! 2026-12-26 新增（1.0 P2）。**未实机验证**（没有接任何模拟输入；板级引脚也未声明）。
//!
//! # 硬件事实（RM0090 §13；偏移/位域核对自 ST CMSIS `stm32f405xx.h`）
//!
//! - ADC1 基址 `0x4001_2000`（APB2）；ADC2 `0x4001_2100`；ADC3 `0x4001_2200`；
//!   公共寄存器 `ADC123_COMMON` @ `0x4001_2300`（本驱动只用 `CCR` 的 `ADCPRE`）；
//! - `RCC_APB2ENR.ADC1EN`（bit8）使能 ADC1 时钟（ADC2/3 为 bit9/bit10，本驱动只开 ADC1）；
//! - 寄存器偏移：`SR +0x00`、`CR1 +0x04`、`CR2 +0x08`、`SMPR1 +0x0C`、`SMPR2 +0x10`、
//!   `JOFRx +0x14..`、`HTR +0x24`、`LTR +0x28`、`SQR1 +0x2C`、`SQR2 +0x30`、`SQR3 +0x34`、
//!   `JSQR +0x38`、`JDRx +0x3C..`、`DR +0x4C`；
//! - 位域：`SR.EOC`(1)、`SR.STRT`(4)、`SR.OVR`(5)；`CR1.SCAN`(8)、`CR1.RES`(24:25)、`CR1.EOCIE`(5)；
//!   `CR2.ADON`(0)、`CR2.CONT`(1)、`CR2.ALIGN`(11)、`CR2.EXTSEL`(24:27)、`CR2.EXTEN`(28:29)、
//!   `CR2.SWSTART`(30)；`SQR1.L`(20:23)、`SQR3.SQ1`(0:4)；`SMPR2.SMPx`、`SMPR1.SMP10..`；
//!   `CCR.ADCPRE`(16:17)：00=/2、01=/4、10=/6、11=/8。
//!
//! # 范围（如实）
//!
//! - 只做 **ADC1、单通道、12 位、无 DMA、无中断、无看门狗、无注入组、无多重模式**：
//!   `poll_once()`（软件触发单次转换 + 轮询 `EOC`）与 `start_continuous()`/`read_continuous()`
//!   （软件触发连续转换，靠 `CONT=1`）。
//! - 采样时间按通道号选择注册 `SMPR`（最短 3 周期 / 最长 480 周期）。
//! - 引脚复用（模拟模式 `MODER=11`）**不由本驱动完成**：调用方需先把引脚配为模拟
//!   （`platform::gpio::init_analog`），因为模拟通道与引脚映射属于板级事实。
//! - ADC 时钟：`ADCPRE` 按 PCLK2 分频使 ADCCLK ≤ 36 MHz（RM0090 §13.4 上限）；本驱动读回
//!   `clock::info().pclk2_hz` 选分频，选不出 ≤36 MHz 时返回 `Config`。

use core::ptr::{read_volatile, write_volatile};

use super::{clock, rcc};

const ADC1_BASE: u32 = 0x4001_2000;
const ADC123_COMMON: u32 = 0x4001_2300;

const SR: u32 = 0x00;
const CR1: u32 = 0x04;
const CR2: u32 = 0x08;
const SMPR1: u32 = 0x0C;
const SMPR2: u32 = 0x10;
const SQR1: u32 = 0x2C;
const SQR3: u32 = 0x34;
const DR: u32 = 0x4C;
const CCR: u32 = 0x00; // 相对 ADC123_COMMON

const SR_EOC: u32 = 1 << 1;
const SR_STRT: u32 = 1 << 4;
const SR_OVR: u32 = 1 << 5;

/// `CR1.RES` = `00` → 12 位（复位默认值，显式写以减少歧义）。
const CR1_RES_12BIT: u32 = 0b00 << 24;

const CR2_ADON: u32 = 1 << 0;
const CR2_CONT: u32 = 1 << 1;
/// `CR2.ALIGN` = 0 → 右对齐。
const CR2_ALIGN_RIGHT: u32 = 0;
/// `CR2.EXTSEL` = `0b1110`（SWSTART 由软件触发）与 `CR2.EXTEN` = `0b01`（上升沿）。
const CR2_EXTSEL_SWSTART: u32 = 0b1110 << 24;
const CR2_EXTEN_RISING: u32 = 0b01 << 28;
const CR2_SWSTART: u32 = 1 << 30;

/// `SQR1.L`（bits 23:20）= 序列长度 − 1；单通道 → 0。
const SQR1_L_SHIFT: u32 = 20;
const SQR3_SQ1_SHIFT: u32 = 0;
const SQR3_SQ1_MASK: u32 = 0x1F;

/// `CCR.ADCPRE`（bits 17:16）。
const CCR_ADCPRE_SHIFT: u32 = 16;
const CCR_ADCPRE_MASK: u32 = 0x3 << CCR_ADCPRE_SHIFT;

/// ADCCLK 上限（RM0090 §13.4：36 MHz）。
const ADCCLK_MAX_HZ: u32 = 36_000_000;

/// 等待 `EOC`/`ADON` 的自旋上限。
const SPIN_LIMIT: u32 = 5_000_000;

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: ADC 寄存器固定地址；调用方已使能时钟。
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

/// 采样时间档位（RM0090 §13.4 的 SMPx 编码）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SampleTime {
    /// 3 个 ADC 时钟周期（编码 0）。
    Cycles3,
    /// 15 周期（编码 1）。
    Cycles15,
    /// 28 周期（编码 2）。
    Cycles28,
    /// 56 周期（编码 3）。
    Cycles56,
    /// 84 周期（编码 4）。
    Cycles84,
    /// 112 周期（编码 5）。
    Cycles112,
    /// 144 周期（编码 6）。
    Cycles144,
    /// 480 周期（编码 7）。
    Cycles480,
}

impl SampleTime {
    fn code(self) -> u32 {
        match self {
            SampleTime::Cycles3 => 0,
            SampleTime::Cycles15 => 1,
            SampleTime::Cycles28 => 2,
            SampleTime::Cycles56 => 3,
            SampleTime::Cycles84 => 4,
            SampleTime::Cycles112 => 5,
            SampleTime::Cycles144 => 6,
            SampleTime::Cycles480 => 7,
        }
    }

    /// 采样窗口的 ADC 时钟周期数（换算采样率用）。
    pub fn cycles(self) -> u32 {
        match self {
            SampleTime::Cycles3 => 3,
            SampleTime::Cycles15 => 15,
            SampleTime::Cycles28 => 28,
            SampleTime::Cycles56 => 56,
            SampleTime::Cycles84 => 84,
            SampleTime::Cycles112 => 112,
            SampleTime::Cycles144 => 144,
            SampleTime::Cycles480 => 480,
        }
    }
}

/// ADC 错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AdcError {
    /// 通道号越界（ADC1 外部通道 0..=15）。
    Channel,
    /// `PCLK2 / 2` 仍高于 ADCCLK 上限（36 MHz）→ 无法给出合法分频。
    Clock,
    /// 轮询 `EOC`/`ADON` 超时。
    Timeout,
    /// 转换溢出（`SR.OVR`）。
    Overrun,
}

/// 已初始化的 ADC1（`!Copy`）。
#[derive(Debug)]
pub struct Adc {
    adcclk_hz: u32,
    presc_code: u32,
    sample: SampleTime,
    channel: Option<u8>,
    continuous: bool,
}

/// 初始化 ADC1：开时钟、开 ADC、按 PCLK2 选 `ADCPRE` 使 ADCCLK ≤ 36 MHz。
pub fn init(sample: SampleTime) -> Result<Adc, AdcError> {
    let pclk2 = clock::info().pclk2_hz;
    if pclk2 == 0 {
        return Err(AdcError::Clock);
    }
    // ADCPRE 编码：0=/2、1=/4、2=/6、3=/8。
    let (code, div) = [
        (0u32, 2u32),
        (1, 4),
        (2, 6),
        (3, 8),
    ]
    .into_iter()
    .find(|(_, d)| pclk2 / d <= ADCCLK_MAX_HZ)
    .ok_or(AdcError::Clock)?;
    let adcclk_hz = pclk2 / div;
    rcc::Peripheral::Adc1.enable();
    // CCR.ADCPRE；同时保证 ADON 相关配置从复位态开始。
    let ccr = rd(ADC123_COMMON + CCR);
    wr(
        ADC123_COMMON + CCR,
        (ccr & !CCR_ADCPRE_MASK) | (code << CCR_ADCPRE_SHIFT),
    );
    // ADON 首次置 1 是从掉电唤醒（需要稳定时间），随后再置 1 才真正使能转换器。
    wr(ADC1_BASE + CR2, rd(ADC1_BASE + CR2) | CR2_ADON);
    let mut n = 0u32;
    while n < 64 {
        n += 1;
        core::hint::spin_loop();
    }
    Ok(Adc {
        adcclk_hz,
        presc_code: code,
        sample,
        channel: None,
        continuous: false,
    })
}

impl Adc {
    /// 当前 ADCCLK（Hz）。
    pub fn adcclk_hz(&self) -> u32 {
        self.adcclk_hz
    }

    /// 读回 `CCR.ADCPRE` 编码（诊断）。
    pub fn prescaler_code(&self) -> u32 {
        self.presc_code
    }

    /// 读回 `CCR`（诊断）。
    pub fn ccr(&self) -> u32 {
        rd(ADC123_COMMON + CCR)
    }

    /// 读回 `CR2`（诊断）。
    pub fn cr2(&self) -> u32 {
        rd(ADC1_BASE + CR2)
    }

    /// 读回 `SR`（诊断）。
    pub fn sr(&self) -> u32 {
        rd(ADC1_BASE + SR)
    }

    /// 读回某通道的采样时间编码（诊断）。
    pub fn sample_code(&self, channel: u8) -> u32 {
        let (reg, shift) = smpr_loc(channel);
        (rd(ADC1_BASE + reg) >> shift) & 0x7
    }

    /// 配置单通道 + 采样时间（写入 `SMPR` 与 `SQR3.SQ1`、`SQR1.L=0`）。
    pub fn configure_channel(&mut self, channel: u8) -> Result<(), AdcError> {
        if channel > 15 {
            return Err(AdcError::Channel);
        }
        let (reg, shift) = smpr_loc(channel);
        let v = rd(ADC1_BASE + reg);
        wr(
            ADC1_BASE + reg,
            (v & !(0x7 << shift)) | (self.sample.code() << shift),
        );
        // 序列长度 = 1（L = 0），第 1 个转换 = channel。
        wr(ADC1_BASE + SQR1, rd(ADC1_BASE + SQR1) & !(0xF << SQR1_L_SHIFT));
        let sq3 = rd(ADC1_BASE + SQR3);
        wr(
            ADC1_BASE + SQR3,
            (sq3 & !(SQR3_SQ1_MASK << SQR3_SQ1_SHIFT))
                | ((channel as u32) << SQR3_SQ1_SHIFT),
        );
        self.channel = Some(channel);
        Ok(())
    }

    /// 软件触发一次转换并轮询 `EOC`，返回 12 位结果（右对齐）。
    pub fn poll_once(&mut self) -> Result<u16, AdcError> {
        let channel = self.channel.ok_or(AdcError::Channel)?;
        let _ = channel;
        let base = ADC1_BASE;
        // 帧格式在 CR1（RES=12 位）；触发配置在 CR2（CONT=0、EXTSEL=SWSTART、EXTEN=上升沿）。
        let cr1 = rd(base + CR1);
        wr(base + CR1, (cr1 & !(0x3 << 24)) | CR1_RES_12BIT);
        let cr2 = rd(base + CR2);
        wr(
            base + CR2,
            (cr2 & !CR2_CONT & !CR2_ALIGN_RIGHT & !(0xF << 24) & !(0x3 << 28))
                | CR2_ADON
                | CR2_ALIGN_RIGHT
                | CR2_EXTSEL_SWSTART
                | CR2_EXTEN_RISING,
        );
        // 清残留标志后触发。
        wr(base + SR, 0);
        wr(base + CR2, rd(base + CR2) | CR2_SWSTART);
        let mut n = 0u32;
        loop {
            let sr = rd(base + SR);
            if sr & SR_OVR != 0 {
                wr(base + SR, 0);
                return Err(AdcError::Overrun);
            }
            if sr & SR_EOC != 0 {
                let v = rd(base + DR) & 0x0FFF;
                return Ok(v as u16);
            }
            n = n.wrapping_add(1);
            if n >= SPIN_LIMIT {
                return Err(AdcError::Timeout);
            }
            core::hint::spin_loop();
        }
    }

    /// 启动连续转换（`CONT=1` + 软件触发一次）。之后用 [`Adc::read_continuous`] 取值。
    pub fn start_continuous(&mut self) -> Result<(), AdcError> {
        if self.channel.is_none() {
            return Err(AdcError::Channel);
        }
        let base = ADC1_BASE;
        let cr2 = rd(base + CR2) | CR2_ADON | CR2_CONT | CR2_EXTSEL_SWSTART | CR2_EXTEN_RISING;
        wr(base + CR2, cr2);
        wr(base + SR, 0);
        wr(base + CR2, rd(base + CR2) | CR2_SWSTART);
        self.continuous = true;
        Ok(())
    }

    /// 读一个连续转换结果（有界等待 `EOC`）。未启动连续模式 → `Err(Channel)`。
    pub fn read_continuous(&mut self) -> Result<u16, AdcError> {
        if !self.continuous {
            return Err(AdcError::Channel);
        }
        let base = ADC1_BASE;
        let mut n = 0u32;
        loop {
            let sr = rd(base + SR);
            if sr & SR_OVR != 0 {
                wr(base + SR, 0);
                return Err(AdcError::Overrun);
            }
            if sr & SR_EOC != 0 {
                return Ok((rd(base + DR) & 0x0FFF) as u16);
            }
            n = n.wrapping_add(1);
            if n >= SPIN_LIMIT {
                return Err(AdcError::Timeout);
            }
            core::hint::spin_loop();
        }
    }

    /// 停止连续转换（清 `CONT`、清 `SWSTART`）。
    pub fn stop(&mut self) {
        let base = ADC1_BASE;
        wr(base + CR2, rd(base + CR2) & !(CR2_CONT | CR2_SWSTART));
        self.continuous = false;
    }

    /// 关闭 ADC：停转换、清 `ADON`、关时钟门控。
    pub fn deinit(&self) {
        let base = ADC1_BASE;
        wr(base + CR2, rd(base + CR2) & !(CR2_ADON | CR2_CONT | CR2_SWSTART));
        wr(base + SR, 0);
        rcc::Peripheral::Adc1.disable();
    }

    /// 转换一次所需时间（纳秒级估算：采样周期 + 12 位逐次逼近 ≈ 12 个 ADC 时钟）。
    pub fn conversion_ns(&self) -> u32 {
        if self.adcclk_hz == 0 {
            return 0;
        }
        let cycles = (self.sample.cycles() + 12) as u64;
        ((cycles * 1_000_000_000) / self.adcclk_hz as u64).max(1) as u32
    }
}

/// 通道 → (`SMPR` 偏移, 位偏移)：通道 0..9 在 `SMPR2`，10..15 在 `SMPR1`；每通道 3 位。
fn smpr_loc(channel: u8) -> (u32, u32) {
    if channel <= 9 {
        (SMPR2, (channel as u32) * 3)
    } else {
        (SMPR1, ((channel as u32) - 10) * 3)
    }
}

/// `CR1` 读回（诊断；本驱动不改 `CR1`，保留给调用方对照复位值）。
pub fn cr1() -> u32 {
    rd(ADC1_BASE + CR1)
}
