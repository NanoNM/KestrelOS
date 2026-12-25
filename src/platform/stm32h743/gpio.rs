//! STM32H743 GPIO 引脚配置（AF / 开漏 / 上拉 / 速度）。
//!
//! writer NanoNM（人类）2026-12-25 留的占位；2026-12-26 补齐最小实现
//! （H743 I2C 阶段一需要 GPIO AF 配置，后续 UART/SPI 复用同一套）。
//!
//! # 寄存器事实（RM0433 §11 GPIO，地址由 `stm32h743::resolve` 给出 `moder` 基址）
//!
//! | 寄存器 | MODER 相对偏移 |
//! | --- | --- |
//! | MODER  | +0x00（每引脚 2 位：00 输入、01 输出、10 复用、11 模拟） |
//! | OTYPER | +0x04（1 位：0 推挽、1 开漏） |
//! | OSPEEDR| +0x08（每引脚 2 位：00 低速、01 中、10 高、11 极高速） |
//! | PUPDR  | +0x0C（每引脚 2 位：00 无、01 上拉、10 下拉） |
//! | IDR    | +0x10 |
//! | ODR    | +0x14 |
//! | BSRR   | +0x18 |
//! | AFR[0] | +0x20（AF0..AF7，每引脚 4 位） |
//! | AFR[1] | +0x24（AF8..AF15） |
//!
//! `PinMap`（平台公共结构）只给了 MODER/OTYPER/PUPDR/IDR/ODR/BSRR 的地址；`OSPEEDR`
//! 与 `AFR` 按上表偏移从 `moder` 推算（不修改 `platform::PinMap` 公共结构）。

use core::ptr::{read_volatile, write_volatile};

use crate::platform::{Pin, PinMap};

/// 复用输出的驱动方式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AltDrive {
    /// 推挽（USART TX、SPI SCK/MOSI 等）。
    PushPull,
    /// 开漏（I2C SCL/SDA 等，必须配合外部或内部上拉）。
    OpenDrain,
}

/// 上下拉。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pull {
    None,
    Up,
    Down,
}

/// 输出速度档位（引脚的 slew rate 配置）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OutputSpeed {
    Low,
    Medium,
    High,
    VeryHigh,
}

impl OutputSpeed {
    fn code(self) -> u32 {
        match self {
            OutputSpeed::Low => 0b00,
            OutputSpeed::Medium => 0b01,
            OutputSpeed::High => 0b10,
            OutputSpeed::VeryHigh => 0b11,
        }
    }
}

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: GPIO 寄存器固定地址；调用方保证端口时钟已使能。
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

/// `moder` 基址 → 各寄存器的实际地址（偏移见模块文档）。
#[inline]
fn regs(pin: Pin) -> Option<(PinMap, u32)> {
    let map = crate::platform::resolve(pin)?;
    let ospeedr = map.moder + 0x08;
    Some((map, ospeedr))
}

/// 把引脚配成**复用功能**（MODER=10），并设置驱动方式/上下拉/速度。
///
/// 同时打开该 GPIO 端口的 AHB4 时钟（`rcc_en` / `rcc_en_mask`，由平台 `resolve` 给出）。
/// 返回 `false` = 引脚不在平台映射范围（`resolve` 返回 `None`）。
pub fn init_alt(pin: Pin, af: u8, drive: AltDrive, pull: Pull, speed: OutputSpeed) -> bool {
    let Some((map, ospeedr)) = regs(pin) else {
        return false;
    };
    if af > 15 {
        return false;
    }
    // 1) 端口时钟（RCC_AHB4ENR）。
    if map.rcc_en != 0 {
        let cur = rd(map.rcc_en);
        wr(map.rcc_en, cur | map.rcc_en_mask);
    }
    let shift2 = (map.pin as u32) * 2;
    // 2) MODER = 10（复用）。
    let moder = rd(map.moder);
    wr(map.moder, (moder & !(0b11 << shift2)) | (0b10 << shift2));
    // 3) OTYPER：0 推挽 / 1 开漏。
    let otyper = rd(map.otyper);
    let bit = 1u32 << map.pin;
    let otyper = match drive {
        AltDrive::PushPull => otyper & !bit,
        AltDrive::OpenDrain => otyper | bit,
    };
    wr(map.otyper, otyper);
    // 4) PUPDR：00 无、01 上拉、10 下拉。
    let pupdr = rd(map.pupdr);
    let pull_code = match pull {
        Pull::None => 0b00,
        Pull::Up => 0b01,
        Pull::Down => 0b10,
    };
    wr(
        map.pupdr,
        (pupdr & !(0b11 << shift2)) | (pull_code << shift2),
    );
    // 5) OSPEEDR。
    let sp = rd(ospeedr);
    wr(
        ospeedr,
        (sp & !(0b11 << shift2)) | (speed.code() << shift2),
    );
    // 6) AFR[0/1]：每引脚 4 位。
    let afr = map.moder + if map.pin < 8 { 0x20 } else { 0x24 };
    let af_shift = (map.pin as u32 % 8) * 4;
    let cur_af = rd(afr);
    wr(
        afr,
        (cur_af & !(0xF << af_shift)) | (((af & 0xF) as u32) << af_shift),
    );
    true
}

/// 单独设置引脚输出速度（要求引脚已是输出或复用模式）。
pub fn set_speed(pin: Pin, speed: OutputSpeed) -> bool {
    let Some((map, ospeedr)) = regs(pin) else {
        return false;
    };
    let shift2 = (map.pin as u32) * 2;
    let sp = rd(ospeedr);
    wr(
        ospeedr,
        (sp & !(0b11 << shift2)) | (speed.code() << shift2),
    );
    true
}

/// 把引脚配成**开漏 GPIO 输出**（MODER=01，OTYPER=1，保留当前上下拉/速度）。
///
/// 总线恢复（`i2c::recover`）用：外设退场时由软件直接驱动 SCL/SDA。
pub fn set_open_drain_output(pin: Pin) -> bool {
    let Some((map, _)) = regs(pin) else {
        return false;
    };
    if map.rcc_en != 0 {
        let cur = rd(map.rcc_en);
        wr(map.rcc_en, cur | map.rcc_en_mask);
    }
    let shift2 = (map.pin as u32) * 2;
    let moder = rd(map.moder);
    wr(map.moder, (moder & !(0b11 << shift2)) | (0b01 << shift2));
    let otyper = rd(map.otyper);
    wr(map.otyper, otyper | (1 << map.pin));
    true
}

/// 写引脚输出电平（`ODR`）：`true` = 高（开漏时即"释放总线"）。
pub fn write_level(pin: Pin, high: bool) -> bool {
    let Some(map) = crate::platform::resolve(pin) else {
        return false;
    };
    let odr = rd(map.odr);
    let bit = 1u32 << map.pin;
    wr(map.odr, if high { odr | bit } else { odr & !bit });
    true
}

/// 读引脚当前电平（IDR）：`Some(true)` = 高。
pub fn read_level(pin: Pin) -> Option<bool> {
    let map = crate::platform::resolve(pin)?;
    Some(rd(map.idr) & (1 << map.pin) != 0)
}

/// 读回 CR 配置（诊断：MODER/OTYPER/PUPDR/OSPEEDR/AFR 位段）。
pub fn alt_config(pin: Pin) -> Option<(u8, AltDrive, Pull, OutputSpeed, u8)> {
    let (map, ospeedr) = regs(pin)?;
    let shift2 = (map.pin as u32) * 2;
    let mode = ((rd(map.moder) >> shift2) & 0b11) as u8;
    let drive = if rd(map.otyper) & (1 << map.pin) != 0 {
        AltDrive::OpenDrain
    } else {
        AltDrive::PushPull
    };
    let pull = match (rd(map.pupdr) >> shift2) & 0b11 {
        0b01 => Pull::Up,
        0b10 => Pull::Down,
        _ => Pull::None,
    };
    let speed = match (rd(ospeedr) >> shift2) & 0b11 {
        0b00 => OutputSpeed::Low,
        0b01 => OutputSpeed::Medium,
        0b10 => OutputSpeed::High,
        _ => OutputSpeed::VeryHigh,
    };
    let afr = map.moder + if map.pin < 8 { 0x20 } else { 0x24 };
    let af = ((rd(afr) >> ((map.pin as u32 % 8) * 4)) & 0xF) as u8;
    Some((mode, drive, pull, speed, af))
}
