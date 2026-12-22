//! GPIO 引脚驱动（**平台层**）—— 按抽象引脚标号配置/读写引脚。
//!
//! # 分层
//!
//! - **用户代码**只做两件事：声明"哪根脚接了什么"（`Pin::new(Port::X, n)`），以及
//!   决定什么时候读/写（例：`user/led.rs` 声明 PC13 低电平点亮，任务里调用本模块）。
//! - **平台层**负责所有寄存器级操作：本文件的通用驱动 + 各平台自己的
//!   `current::resolve(pin)`（把标号翻译成具体寄存器地址与位号）。用户代码里
//!   不出现任何寄存器地址、也不直接读写 volatile 寄存器。
//!
//! 换芯片/换板子时只改平台（`resolve` 映射表），用户代码不变。
//!
//! # 在 QEMU 上的行为
//!
//! 仿真平台没有 GPIO：`resolve` 恒返回 `None`，于是 `init_output/init_input`
//! 返回 `false`，`write/toggle` 空操作，`read/read_output` 返回 `None` ——
//! 同一份用户代码在仿真器与实机都能编译运行。
//!
//! # 用法
//!
//! ```ignore
//! use crate::platform::gpio::{self, Pull};
//! use crate::platform::{Pin, Port};
//!
//! const BUTTON: Pin = Pin::new(Port::A, 0);   // 用户声明：PA0 接按键
//! const BUZZER: Pin = Pin::new(Port::B, 5);   // 用户声明：PB5 接蜂鸣器
//!
//! gpio::init_input(BUTTON, Pull::Up);         // 输入 + 上拉（按键按下为低）
//! gpio::init_output(BUZZER);                  // 推挽输出
//! if gpio::read(BUTTON) == Some(false) {      // 读到低电平 = 按下
//!     gpio::write(BUZZER, true);              // 拉高
//! }
//! ```
#![allow(dead_code)]

use super::{resolve, Pin, PinMap};
use core::sync::atomic::{compiler_fence, Ordering};

/// 输入引脚的上拉/下拉配置（对应 PUPDR 的 00/01/10）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pull {
    /// 无上下拉（浮空输入；引脚悬空时读数不确定）。
    None,
    /// 内部上拉（悬空时读到高电平）。
    Up,
    /// 内部下拉（悬空时读到低电平）。
    Down,
}

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: 地址来自平台 `resolve`（硬件寄存器地址），只在解析成功时调用。
    unsafe { core::ptr::read_volatile(addr as *const u32) }
}

#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上；只写解析出来的那一个 GPIO 端口及其时钟使能寄存器。
    unsafe { core::ptr::write_volatile(addr as *mut u32, value) }
}

/// 打开该 GPIO 端口的外设时钟（平台给出使能寄存器地址与位掩码；已开则空转）。
fn enable_clock(m: &PinMap) {
    if m.rcc_en != 0 && m.rcc_en_mask != 0 {
        let v = rd(m.rcc_en);
        if v & m.rcc_en_mask == 0 {
            wr(m.rcc_en, v | m.rcc_en_mask);
            compiler_fence(Ordering::SeqCst);
            // 时钟生效后再访问 GPIO，稍等几个周期。
            for _ in 0..64 {
                core::hint::spin_loop();
            }
        }
    }
}

/// 把引脚配置为**通用推挽输出**（MODER=01、OTYPER=0、PUPDR=00），电平保持原值。
/// 返回 `true` 表示硬件存在并已配置；`false` 表示平台没有这个引脚（QEMU）。
pub fn init_output(pin: Pin) -> bool {
    let Some(m) = resolve(pin) else {
        return false;
    };
    let p = m.pin as u32;
    enable_clock(&m);
    // MODER[2p+1:2p] = 01：通用输出。
    let moder = rd(m.moder);
    wr(m.moder, (moder & !(0b11 << (p * 2))) | (0b01 << (p * 2)));
    // OTYPER[p] = 0：推挽。
    wr(m.otyper, rd(m.otyper) & !(1 << p));
    // PUPDR[2p+1:2p] = 00：无上下拉。
    wr(m.pupdr, rd(m.pupdr) & !(0b11 << (p * 2)));
    true
}

/// 把引脚配置为**开漏输出**（MODER=01、OTYPER=1、PUPDR=00），电平保持原值。
///
/// 开漏输出高电平时不主动驱动（需要外部上拉），用于电平位移/线与总线。返回 `true` 表示硬件存在。
pub fn init_output_open_drain(pin: Pin) -> bool {
    let Some(m) = resolve(pin) else {
        return false;
    };
    let p = m.pin as u32;
    enable_clock(&m);
    let moder = rd(m.moder);
    wr(m.moder, (moder & !(0b11 << (p * 2))) | (0b01 << (p * 2)));
    wr(m.otyper, rd(m.otyper) | (1 << p));
    wr(m.pupdr, rd(m.pupdr) & !(0b11 << (p * 2)));
    true
}

/// 把引脚配置为**数字输入**（MODER=00）并设置上下拉。返回 `true` 表示硬件存在。
pub fn init_input(pin: Pin, pull: Pull) -> bool {
    let Some(m) = resolve(pin) else {
        return false;
    };
    let p = m.pin as u32;
    enable_clock(&m);
    // MODER[2p+1:2p] = 00：输入。
    wr(m.moder, rd(m.moder) & !(0b11 << (p * 2)));
    // PUPDR[2p+1:2p] = 00/01/10。
    let pull_bits: u32 = match pull {
        Pull::None => 0b00,
        Pull::Up => 0b01,
        Pull::Down => 0b10,
    };
    wr(m.pupdr, (rd(m.pupdr) & !(0b11 << (p * 2))) | (pull_bits << (p * 2)));
    true
}

/// 输出电平：`high = true` 拉高，`false` 拉低（写 BSRR，单周期、无读改写竞争）。
pub fn write(pin: Pin, high: bool) {
    let Some(m) = resolve(pin) else {
        return;
    };
    let p = m.pin as u32;
    if high {
        wr(m.bsrr, 1 << p); // BSy：置位
    } else {
        wr(m.bsrr, 1 << (p + 16)); // BRy：复位
    }
}

/// 翻转输出电平（读回 ODR 再写反相；供闪烁用）。
pub fn toggle(pin: Pin) {
    if let Some(high) = read_output(pin) {
        write(pin, !high);
    }
}

/// 读回**输出锁存值**（ODR）：上一次写了高还是低。硬件不存在返回 `None`。
pub fn read_output(pin: Pin) -> Option<bool> {
    let m = resolve(pin)?;
    Some((rd(m.odr) >> m.pin) & 1 == 1)
}

/// 读引脚**实际电平**（IDR）：输入模式下是外部电平，输出模式下是引脚当前电平
/// （开漏/外部拉低时可能与 ODR 不同）。硬件不存在返回 `None`。
pub fn read(pin: Pin) -> Option<bool> {
    let m = resolve(pin)?;
    Some((rd(m.idr) >> m.pin) & 1 == 1)
}

// ---------------------------------------------------------------------------
// H4（阶段 1）：复用功能（Alternate Function）配置 —— 供 UART/SPI/I2C 使用
// ---------------------------------------------------------------------------

/// 复用功能引脚的输出驱动类型（OTYPER）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AltDrive {
    /// 推挽（UART TX、SPI SCK/MOSI/MISO 等）。
    PushPull,
    /// 开漏（I2C SCL/SDA：必须配合上拉）。
    OpenDrain,
}

/// H4：把引脚配置为**复用功能** `af`（AF0–AF15）：MODER=10（复用）、OTYPER 按 [`AltDrive`]、
/// PUPDR 按 `pull`，并把 `AFRL/AFRH` 的 4 位字段写为 `af`。返回 `true` 表示平台有该引脚。
///
/// 只做引脚级配置：对应外设时钟（USART/SPI/I2C）由外设驱动自己开（见路线图 §8.5 H6–H8）。
/// `af` > 15 视为非法，返回 `false`（不改寄存器）。
pub fn init_alt(pin: Pin, af: u8, drive: AltDrive, pull: Pull) -> bool {
    if af > 15 {
        return false;
    }
    let Some(m) = resolve(pin) else {
        return false;
    };
    let p = m.pin as u32;
    enable_clock(&m);
    // MODER[2p+1:2p] = 10：复用功能。
    let moder = rd(m.moder);
    wr(m.moder, (moder & !(0b11 << (p * 2))) | (0b10 << (p * 2)));
    // OTYPER[p]：0 推挽 / 1 开漏。
    let od = matches!(drive, AltDrive::OpenDrain);
    let otyper = rd(m.otyper);
    wr(m.otyper, if od { otyper | (1 << p) } else { otyper & !(1 << p) });
    // PUPDR[2p+1:2p]：00 无 / 01 上拉 / 10 下拉。
    let pull_bits: u32 = match pull {
        Pull::None => 0b00,
        Pull::Up => 0b01,
        Pull::Down => 0b10,
    };
    let pupdr = rd(m.pupdr);
    wr(m.pupdr, (pupdr & !(0b11 << (p * 2))) | (pull_bits << (p * 2)));
    // AFR：AFR[0] 在 GPIO 基址 +0x20（引脚 0–7），AFR[1] +0x24（引脚 8–15）。
    // PinMap::moder 就是 GPIO 基址（偏移 0），所以 AFR 地址 = moder + 0x20 + (p/8)*4。
    let afr_addr = m.moder + 0x20 + (p / 8) * 4;
    let shift = (p % 8) * 4;
    let afr = rd(afr_addr);
    wr(afr_addr, (afr & !(0xF << shift)) | ((af as u32) << shift));
    true
}

/// H4 诊断/自测：读回引脚的复用配置 → `Some((MODER 两位模式, AF 号, 是否开漏))`。
/// `MODER 模式`：0 输入、1 输出、2 复用、3 模拟。平台没有该引脚返回 `None`。
pub fn alt_config(pin: Pin) -> Option<(u32, u8, bool)> {
    let m = resolve(pin)?;
    let p = m.pin as u32;
    let mode = (rd(m.moder) >> (p * 2)) & 0b11;
    let afr = rd(m.moder + 0x20 + (p / 8) * 4);
    let af = ((afr >> ((p % 8) * 4)) & 0xF) as u8;
    let open_drain = (rd(m.otyper) >> p) & 1 == 1;
    Some((mode, af, open_drain))
}

/// 输出速度（OSPEEDR：00 低、01 中、10 高速、11 极高速）。复位默认 00。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OutputSpeed {
    /// 低速（~2 MHz）。
    Low,
    /// 中速（~25 MHz）。
    Medium,
    /// 高速（~50 MHz）。
    High,
    /// 极高速（~100 MHz，供 84 MHz SPI 等）。
    VeryHigh,
}

impl OutputSpeed {
    fn bits(self) -> u32 {
        match self {
            OutputSpeed::Low => 0b00,
            OutputSpeed::Medium => 0b01,
            OutputSpeed::High => 0b10,
            OutputSpeed::VeryHigh => 0b11,
        }
    }
}

/// 设置引脚输出速度（OSPEEDR 两位）。硬件不存在时无操作。
///
/// 输出/复用模式下才有效；输入模式下该字段被忽略（读写无害）。
pub fn set_speed(pin: Pin, speed: OutputSpeed) {
    let Some(m) = resolve(pin) else {
        return;
    };
    let p = m.pin as u32;
    // OSPEEDR 在 GPIO 基址 +0x08（MODER +0x00、OTYPER +0x04、OSPEEDR +0x08、PUPDR +0x0C）。
    let ospeedr = m.moder + 0x08;
    let v = rd(ospeedr);
    wr(ospeedr, (v & !(0b11 << (p * 2))) | (speed.bits() << (p * 2)));
}

/// 读回引脚的 OSPEEDR 两位（0..3；诊断/自测）。
pub fn speed_config(pin: Pin) -> Option<u32> {
    let m = resolve(pin)?;
    let p = m.pin as u32;
    Some((rd(m.moder + 0x08) >> (p * 2)) & 0b11)
}

/// 把引脚恢复为**高阻模拟输入**（MODER=11、PUPDR=00、AF 字段清零）——`deinit` 的底层动作。
///
/// 选模拟模式而不是普通输入：外设不再驱动该引脚（避免残留输出），也不引入上下拉。
/// 返回 `true` 表示平台有该引脚。注意：调用方必须先确认没有其它外设仍在使用该引脚。
pub fn deinit(pin: Pin) -> bool {
    let Some(m) = resolve(pin) else {
        return false;
    };
    let p = m.pin as u32;
    // MODER = 11（模拟）。
    let moder = rd(m.moder);
    wr(m.moder, (moder & !(0b11 << (p * 2))) | (0b11 << (p * 2)));
    // OTYPER 推挽、PUPDR 无上下拉。
    wr(m.otyper, rd(m.otyper) & !(1 << p));
    wr(m.pupdr, rd(m.pupdr) & !(0b11 << (p * 2)));
    wr(m.moder + 0x08, rd(m.moder + 0x08) & !(0b11 << (p * 2)));
    // AFR 字段清零（AF0），避免残留复用号继续把外设信号接到引脚。
    let afr_addr = m.moder + 0x20 + (p / 8) * 4;
    let shift = (p % 8) * 4;
    wr(afr_addr, rd(afr_addr) & !(0xF << shift));
    true
}

/// H4 诊断：读回引脚的 PUPDR 两位（0 无、1 上拉、2 下拉）。
pub fn pull_config(pin: Pin) -> Option<u32> {
    let m = resolve(pin)?;
    let p = m.pin as u32;
    Some((rd(m.pupdr) >> (p * 2)) & 0b11)
}
