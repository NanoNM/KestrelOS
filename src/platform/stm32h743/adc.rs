//! STM32H743 ADC1（**H7 新 ADC**：`ISR/CR/CFGR/SMPR/SQR/DR` + `ADC12_COMMON.CCR`）—— 单次/连续转换。
//!
//! 2026-12-26 新增（1.0 P2）。**未实机验证**（没有接任何模拟输入；板级引脚也未声明）。
//!
//! # 硬件事实（RM0433 §25；偏移/位域核对自 ST CMSIS `stm32h743xx.h`）
//!
//! - ADC1/ADC2 基址 `0x4002_2000`/`0x4002_2100`（**D2/AHB1**，不是 F4 的 APB2）；ADC3 `0x5802_6000`；
//!   公共寄存器 `ADC12_COMMON` @ `0x4002_2300`、`ADC3_COMMON` @ `0x5802_6300`；
//! - 时钟门控 `RCC_AHB1ENR.ADC12EN`（bit5）；内核时钟选择 `RCC_D3CCIPR.ADCSEL`（bit17:16）；
//!   **本驱动用同步时钟**：`ADC12_COMMON.CCR.CKMODE`（bit17:16）= `00`（AHB 同步），
//!   `PRESC`（bit21:18）按 AHB 分频使 ADCCLK ≤ 50 MHz（H743 手册上限）；
//! - 寄存器偏移：`ISR +0x00`、`IER +0x04`、`CR +0x08`、`CFGR +0x0C`、`CFGR2 +0x10`、
//!   `SMPR1 +0x14`、`SMPR2 +0x18`、`LTR1 +0x1C`、`HTR1 +0x20`、`DIFSEL +0x30`、
//!   `CALFACT +0x34`、`SQR1 +0x38`、`SQR2..4 +0x3C..`、`DR +0x40`；
//! - 位域：`CR.ADEN`(0)、`CR.ADDIS`(1)、`CR.ADSTART`(2)、`CR.ADSTP`(4)、`CR.BOOST`(8:9)、
//!   `CR.ADVREGEN`(28)、`CR.DEEPPWD`(29)、`CR.ADCAL`(31)；`ISR.ADRDY`(0)、`ISR.EOC`(2)、
//!   `ISR.EOS`(3)、`ISR.OVR`(4)；`CFGR.RES`(2:4)、`CFGR.EXTSEL`(5:9)、`CFGR.EXTEN`(10:11)、
//!   `CFGR.OVRMOD`(12)、`CFGR.CONT`(13)；`SQR1.L`(0:3)、`SQR1.SQ1`(6:10)；通道采样时间在 `SMPR1`（通道 0..9）/
//!   `SMPR2`（通道 10..19）。
//!
//! # 范围（如实）
//!
//! - 只做 **ADC1、单通道、16 位数据寄存器（12 位结果右对齐）、同步时钟、无 DMA、无中断、
//!   无看门狗、无注入组、无多重模式、无差分**。
//! - **触发方式**：`CFGR.EXTEN = 00`（外部触发关闭，只靠 `CR.ADSTART` 软件启动）。这与 F4 侧不同
//!   （F4 的 ADC v1 必须写 `CR2.EXTSEL=SWSTART + EXTEN=01`）；本驱动**不**声明 `EXTSEL` 的
//!   "软件触发编码"语义（RM0433 的 EXTSEL 值表未离线核对），因此显式写 0 且 EXTEN=00。
//! - 初始化顺序按 RM0433 §25.4.3：退掉 DEEPPWD → 开 ADVREGEN（等 tADCVREG）→ 关 ADCAL（不开校准，
//!   校准需要 4 个 ADCCLK 周期并等 `ADCAL=0`，本驱动**不做**校准，因为未验证；调用方需要时可另开
//!   `CR.ADCAL`）→ 置 ADEN 等 `ADRDY`。
//! - 引脚模拟模式（`MODER=11`）**不由本驱动完成**：板级引脚未声明，调用方需自行配模拟。

use core::ptr::{read_volatile, write_volatile};

use super::{clock, rcc};

const ADC1_BASE: u32 = 0x4002_2000;
const ADC12_COMMON: u32 = 0x4002_2300;

const ISR: u32 = 0x00;
const CR: u32 = 0x08;
const CFGR: u32 = 0x0C;
const SMPR1: u32 = 0x14;
const SMPR2: u32 = 0x18;
const SQR1: u32 = 0x38;
const DR: u32 = 0x40;
const CCR: u32 = 0x08; // ADC12_COMMON + 0x308 的低偏移（见 RM0433：CCR 在公共块 +0x08）

const ISR_ADRDY: u32 = 1 << 0;
const ISR_EOC: u32 = 1 << 2;
const ISR_OVR: u32 = 1 << 4;

const CR_ADEN: u32 = 1 << 0;
const CR_ADSTART: u32 = 1 << 2;
const CR_ADSTP: u32 = 1 << 4;
/// `CR.BOOST` = `11`（ADC 时钟 > 25 MHz 时手册要求提升）。
const CR_BOOST_11: u32 = 0b11 << 8;
const CR_ADVREGEN: u32 = 1 << 28;
const CR_DEEPPWD: u32 = 1 << 29;

const CFGR_RES_12BIT: u32 = 0b000 << 2;
const CFGR_EXTSEL_SHIFT: u32 = 5;
const CFGR_EXTEN_SHIFT: u32 = 10;
const CFGR_OVRMOD: u32 = 1 << 12;
const CFGR_CONT: u32 = 1 << 13;

/// `SQR1.L`（bits 3:0）= 序列长度 − 1；`SQR1.SQ1`（bits 10:6）第 1 个通道号。
const SQR1_L_MASK: u32 = 0xF;
const SQR1_SQ1_SHIFT: u32 = 6;
const SQR1_SQ1_MASK: u32 = 0x1F << SQR1_SQ1_SHIFT;

/// `CCR.CKMODE`（bits 17:16）：`00` = 同步 AHB 时钟。
const CCR_CKMODE_SHIFT: u32 = 16;
const CCR_CKMODE_MASK: u32 = 0x3 << CCR_CKMODE_SHIFT;
const CCR_CKMODE_PCLK_DIV1: u32 = 0b00;
/// `CCR.PRESC`（bits 21:18）：同步模式下的分频选择（DIV1/2/4）。
const CCR_PRESC_SHIFT: u32 = 18;
const CCR_PRESC_MASK: u32 = 0xF << CCR_PRESC_SHIFT;

/// ADCCLK 上限（RM0433：ADC 同步时钟 ≤ 50 MHz 且 `BOOST=11` 时 ≤ 50 MHz）。
const ADCCLK_MAX_HZ: u32 = 50_000_000;

/// 等 `ADRDY`/`EOC` 的自旋上限。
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

/// 采样时间档位（H7 编码见 RM0433 §25.4.8；本驱动列出常见档）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SampleTime {
    /// 1.5 周期（编码 0）。
    Cycles1_5,
    /// 2.5 周期（编码 1）。
    Cycles2_5,
    /// 8.5 周期（编码 2）。
    Cycles8_5,
    /// 16.5 周期（编码 3）。
    Cycles16_5,
    /// 32.5 周期（编码 4）。
    Cycles32_5,
    /// 64.5 周期（编码 5）。
    Cycles64_5,
    /// 387.5 周期（编码 6）。
    Cycles387_5,
    /// 810.5 周期（编码 7）。
    Cycles810_5,
}

impl SampleTime {
    fn code(self) -> u32 {
        match self {
            SampleTime::Cycles1_5 => 0,
            SampleTime::Cycles2_5 => 1,
            SampleTime::Cycles8_5 => 2,
            SampleTime::Cycles16_5 => 3,
            SampleTime::Cycles32_5 => 4,
            SampleTime::Cycles64_5 => 5,
            SampleTime::Cycles387_5 => 6,
            SampleTime::Cycles810_5 => 7,
        }
    }

    /// 采样窗口周期数（以 0.5 周期为单位的整数：值 × 2）。
    pub fn cycles_x2(self) -> u32 {
        match self {
            SampleTime::Cycles1_5 => 3,
            SampleTime::Cycles2_5 => 5,
            SampleTime::Cycles8_5 => 17,
            SampleTime::Cycles16_5 => 33,
            SampleTime::Cycles32_5 => 65,
            SampleTime::Cycles64_5 => 129,
            SampleTime::Cycles387_5 => 775,
            SampleTime::Cycles810_5 => 1621,
        }
    }
}

/// ADC 错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AdcError {
    /// 通道号越界（ADC1 通道 0..=19）。
    Channel,
    /// `AHB / 4` 仍高于 ADCCLK 上限（50 MHz）→ 无法给出合法分频。
    Clock,
    /// `ADRDY` 未在自旋上限内就位（电源/时钟未生效）。
    Ready,
    /// 轮询 `EOC` 超时。
    Timeout,
    /// 转换溢出（`ISR.OVR`）。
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

/// 初始化 ADC1：开时钟、退掉 DEEPPWD、开 ADVREGEN、置 ADEN 并等 `ADRDY`。
pub fn init(sample: SampleTime) -> Result<Adc, AdcError> {
    let ahb = clock::info().hclk_hz;
    if ahb == 0 {
        return Err(AdcError::Clock);
    }
    // 同步时钟分频只能 DIV1/DIV2/DIV4（PRESC=0/1/2）。
    let (code, div) = [(0u32, 1u32), (1, 2), (2, 4)]
        .into_iter()
        .find(|(_, d)| ahb / d <= ADCCLK_MAX_HZ)
        .ok_or(AdcError::Clock)?;
    let adcclk_hz = ahb / div;
    rcc::Peripheral::Adc1.enable();
    let base = ADC1_BASE;
    // 公共块：同步时钟 + 分频。
    let ccr = rd(ADC12_COMMON + CCR);
    wr(
        ADC12_COMMON + CCR,
        (ccr & !CCR_CKMODE_MASK & !CCR_PRESC_MASK)
            | (CCR_CKMODE_PCLK_DIV1 << CCR_CKMODE_SHIFT)
            | (code << CCR_PRESC_SHIFT),
    );
    // 退掉深度掉电 → 开电压调节器 → 等 tADCVREG（手册：≥ 4 µs；这里用有界自旋近似）。
    wr(base + CR, rd(base + CR) & !CR_DEEPPWD);
    wr(base + CR, rd(base + CR) | CR_ADVREGEN);
    let mut n = 0u32;
    while n < 4000 {
        n += 1;
        core::hint::spin_loop();
    }
    // 12 位 + 软件触发 + 过采样关闭；BOOST 按 ADCCLK 是否 > 25 MHz 选择。
    let boost = if adcclk_hz > 25_000_000 {
        CR_BOOST_11
    } else {
        0
    };
    wr(base + CR, rd(base + CR) | boost);
    let cfgr = rd(base + CFGR);
    wr(
        base + CFGR,
        (cfgr & !(0x7 << 2) & !(0xF << CFGR_EXTEN_SHIFT))
            | CFGR_RES_12BIT
            | CFGR_OVRMOD
            | (0b00000 << CFGR_EXTSEL_SHIFT)
            | (0b00 << CFGR_EXTEN_SHIFT),
    );
    // 使能 ADC 并等 ADRDY。
    wr(base + CR, rd(base + CR) | CR_ADEN);
    let mut k = 0u32;
    while rd(base + ISR) & ISR_ADRDY == 0 {
        k = k.wrapping_add(1);
        if k >= SPIN_LIMIT {
            return Err(AdcError::Ready);
        }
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

    /// 读回 `CCR`（诊断）。
    pub fn ccr(&self) -> u32 {
        rd(ADC12_COMMON + CCR)
    }

    /// 读回 `CR`（诊断）。
    pub fn cr(&self) -> u32 {
        rd(ADC1_BASE + CR)
    }

    /// 读回 `CFGR`（诊断）。
    pub fn cfgr(&self) -> u32 {
        rd(ADC1_BASE + CFGR)
    }

    /// 读回 `ISR`（诊断）。
    pub fn isr(&self) -> u32 {
        rd(ADC1_BASE + ISR)
    }

    /// 读回某通道的采样时间编码（诊断）。
    pub fn sample_code(&self, channel: u8) -> u32 {
        let (reg, shift) = smpr_loc(channel);
        (rd(ADC1_BASE + reg) >> shift) & 0x7
    }

    /// 配置单通道 + 采样时间（`SMPR` + `SQR1.L=0`/`SQ1=channel`）。
    pub fn configure_channel(&mut self, channel: u8) -> Result<(), AdcError> {
        if channel > 19 {
            return Err(AdcError::Channel);
        }
        let (reg, shift) = smpr_loc(channel);
        let v = rd(ADC1_BASE + reg);
        wr(
            ADC1_BASE + reg,
            (v & !(0x7 << shift)) | (self.sample.code() << shift),
        );
        let sqr1 = rd(ADC1_BASE + SQR1);
        wr(
            ADC1_BASE + SQR1,
            (sqr1 & !SQR1_L_MASK & !SQR1_SQ1_MASK) | ((channel as u32) << SQR1_SQ1_SHIFT),
        );
        self.channel = Some(channel);
        Ok(())
    }

    /// 软件触发一次转换并轮询 `EOC`，返回 12 位结果（右对齐；`DR` 低 16 位）。
    pub fn poll_once(&mut self) -> Result<u16, AdcError> {
        self.channel.ok_or(AdcError::Channel)?;
        let base = ADC1_BASE;
        // 单次：CONT=0，软件触发。
        let cfgr = rd(base + CFGR);
        wr(base + CFGR, cfgr & !CFGR_CONT);
        wr(base + ISR, ISR_OVR); // 写 1 清 OVR
        wr(base + CR, rd(base + CR) | CR_ADSTART);
        let mut n = 0u32;
        loop {
            let isr = rd(base + ISR);
            if isr & ISR_OVR != 0 {
                wr(base + ISR, ISR_OVR);
                return Err(AdcError::Overrun);
            }
            if isr & ISR_EOC != 0 {
                return Ok((rd(base + DR) & 0xFFFF) as u16);
            }
            n = n.wrapping_add(1);
            if n >= SPIN_LIMIT {
                return Err(AdcError::Timeout);
            }
            core::hint::spin_loop();
        }
    }

    /// 启动连续转换（`CONT=1` + 一次软件触发）。
    pub fn start_continuous(&mut self) -> Result<(), AdcError> {
        if self.channel.is_none() {
            return Err(AdcError::Channel);
        }
        let base = ADC1_BASE;
        wr(base + CFGR, rd(base + CFGR) | CFGR_CONT);
        wr(base + ISR, ISR_OVR);
        wr(base + CR, rd(base + CR) | CR_ADSTART);
        self.continuous = true;
        Ok(())
    }

    /// 读一个连续转换结果。
    pub fn read_continuous(&mut self) -> Result<u16, AdcError> {
        if !self.continuous {
            return Err(AdcError::Channel);
        }
        let base = ADC1_BASE;
        let mut n = 0u32;
        loop {
            let isr = rd(base + ISR);
            if isr & ISR_OVR != 0 {
                wr(base + ISR, ISR_OVR);
                return Err(AdcError::Overrun);
            }
            if isr & ISR_EOC != 0 {
                return Ok((rd(base + DR) & 0xFFFF) as u16);
            }
            n = n.wrapping_add(1);
            if n >= SPIN_LIMIT {
                return Err(AdcError::Timeout);
            }
            core::hint::spin_loop();
        }
    }

    /// 停止连续转换（`ADSTP` 后清 `CONT`）。
    pub fn stop(&mut self) {
        let base = ADC1_BASE;
        wr(base + CR, rd(base + CR) | CR_ADSTP);
        let mut n = 0u32;
        while rd(base + CR) & CR_ADSTP != 0 {
            n = n.wrapping_add(1);
            if n >= SPIN_LIMIT {
                break;
            }
            core::hint::spin_loop();
        }
        wr(base + CFGR, rd(base + CFGR) & !CFGR_CONT);
        self.continuous = false;
    }

    /// 关闭 ADC：停转换、清 `ADEN`、关时钟门控。
    pub fn deinit(&self) {
        let base = ADC1_BASE;
        wr(base + CR, rd(base + CR) | CR_ADSTP);
        wr(base + CR, rd(base + CR) & !CR_ADEN);
        rcc::Peripheral::Adc1.disable();
    }

    /// 转换一次所需时间（纳秒；采样窗口 + 12 位逐次逼近 ≈ 12.5 周期）。
    pub fn conversion_ns(&self) -> u32 {
        if self.adcclk_hz == 0 {
            return 0;
        }
        // cycles_x2 以半周期为单位：采样 + 12.5 周期 = (cycles_x2 + 25) / 2。
        let half = (self.sample.cycles_x2() + 25) as u64;
        ((half * 500_000_000) / self.adcclk_hz as u64).max(1) as u32
    }
}

/// 通道 → (`SMPR` 偏移, 位偏移)：通道 0..9 在 `SMPR1`，10..19 在 `SMPR2`；每通道 3 位。
fn smpr_loc(channel: u8) -> (u32, u32) {
    if channel <= 9 {
        (SMPR1, (channel as u32) * 3)
    } else {
        (SMPR2, ((channel as u32) - 10) * 3)
    }
}
