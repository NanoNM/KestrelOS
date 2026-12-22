//! H8：STM32F4 I2C 主机驱动（I2C1/I2C2/I2C3，100 kHz 标准 / 400 kHz 快速，轮询）。
//!
//! # 寄存器事实（RM0090 §27）
//!
//! - 基址：I2C1 `0x4000_5400`、I2C2 `0x4000_5800`、I2C3 `0x4000_5C00`（全在 APB1，PCLK1 = 42 MHz）；
//! - 偏移：`CR1 +0x00`、`CR2 +0x04`、`OAR1 +0x08`、`OAR2 +0x0C`、`DR +0x10`、`SR1 +0x14`、`SR2 +0x18`、
//!   `CCR +0x1C`、`TRISE +0x20`；
//! - `CR2.FREQ[5:0]` = PCLK1 的 MHz 数（42）；`CCR`：标准模式 `PCLK1 / (2·f)`、快速 2:1 `PCLK1 / (3·f)`；
//!   `TRISE`：标准 `PCLK1(MHz)+1`、快速 `PCLK1(MHz)·300/1000 + 1`；
//! - `CR1`：PE bit0、START bit8、STOP bit9、ACK bit10、SWRST bit15；
//! - `SR1`：SB bit0、ADDR bit1、BTF bit2、STOPF bit4、RxNE bit6、TxE bit7、BERR bit8、ARLO bit9、
//!   AF bit10（无应答）、OVR bit11、TIMEOUT bit14；
//! - `SR2`：MSL bit0、BUSY bit1、TRA bit2。
//!
//! # 本切片的边界
//!
//! 总线上**没有从设备**（用户 2026-12-20 告知）：实机断言只验证「配置读回 + 总线空闲高电平 +
//! START/地址发送 → 无应答（AF）→ STOP → BUSY 清零」这条真实可达路径；`write/read` 已实现但
//! 未接器件 → 数据收发 `NOT VERIFIED`（待接上器件后补测）。

use core::ptr::{read_volatile, write_volatile};

use super::clock;
use crate::platform::gpio::{self, AltDrive, Pull};
use crate::platform::{Pin, PinMap};

const RCC_APB1ENR: u32 = 0x4002_3800 + 0x40;

const I2C1_BASE: u32 = 0x4000_5400;
const I2C2_BASE: u32 = 0x4000_5800;
const I2C3_BASE: u32 = 0x4000_5C00;

const CR1_PE: u32 = 1 << 0;
const CR1_START: u32 = 1 << 8;
const CR1_STOP: u32 = 1 << 9;
const CR1_ACK: u32 = 1 << 10;
const CR1_SWRST: u32 = 1 << 15;

const SR1_SB: u32 = 1 << 0;
const SR1_ADDR: u32 = 1 << 1;
const SR1_BTF: u32 = 1 << 2;
const SR1_STOPF: u32 = 1 << 4;
const SR1_RXNE: u32 = 1 << 6;
const SR1_TXE: u32 = 1 << 7;
const SR1_BERR: u32 = 1 << 8;
const SR1_ARLO: u32 = 1 << 9;
const SR1_AF: u32 = 1 << 10;
const SR1_OVR: u32 = 1 << 11;
const SR1_ERRORS: u32 = SR1_BERR | SR1_ARLO | SR1_AF | SR1_OVR;

const SR2_MSL: u32 = 1 << 0;
const SR2_BUSY: u32 = 1 << 1;

/// I2C 外设实例。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Instance {
    I2c1,
    I2c2,
    I2c3,
}

impl Instance {
    fn base(self) -> u32 {
        match self {
            Instance::I2c1 => I2C1_BASE,
            Instance::I2c2 => I2C2_BASE,
            Instance::I2c3 => I2C3_BASE,
        }
    }
    fn rcc_mask(self) -> u32 {
        match self {
            Instance::I2c1 => 1 << 21,
            Instance::I2c2 => 1 << 22,
            Instance::I2c3 => 1 << 23,
        }
    }
    fn pclk_hz(self) -> u32 {
        clock::info().pclk1_hz
    }
}

/// 初始化错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum I2cError {
    Pin,
    Speed,
    Timeout,
    NoAck,
    Bus,
}

/// 地址探测结果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Probe {
    /// 从设备应答（ACK）。
    Ack,
    /// 无应答（AF）——总线上该地址没有设备。
    NoAck,
    /// 等待标志超时（总线被拉低/时钟延展等）。
    Timeout,
    /// 总线错误（BERR/ARLO/OVR）。
    BusError,
}

/// 已初始化的 I2C 主机。
// M1.2：句柄 `!Copy`/`!Clone`（唯一所有者）；平台驱动只保存寄存器视图。
#[derive(Debug)]
pub struct I2c {
    base: u32,
    speed_hz: u32,
}

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: I2C 外设寄存器固定地址；调用方保证已使能时钟。
    unsafe { read_volatile(addr as *const u32) }
}
#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

/// 由 PCLK1 与目标速率算 `(CCR, TRISE)`；只支持 100 kHz（标准）与 400 kHz（快速 2:1）。
pub fn timing(pclk1: u32, speed_hz: u32) -> Option<(u32, u32)> {
    if pclk1 == 0 {
        return None;
    }
    let mhz = pclk1 / 1_000_000;
    match speed_hz {
        100_000 => {
            let ccr = pclk1 / (2 * speed_hz);
            if ccr < 4 {
                return None;
            }
            Some((ccr, mhz + 1))
        }
        400_000 => {
            let ccr = pclk1 / (3 * speed_hz);
            if ccr < 1 {
                return None;
            }
            // 快速模式：TRISE = PCLK1(MHz) * 300ns + 1
            let trise = mhz * 300 / 1000 + 1;
            Some((ccr, trise))
        }
        _ => None,
    }
}

/// H8：初始化 `inst` 为主机，`scl`/`sda` 配成 AF4 开漏 + 上拉。
pub fn init(inst: Instance, scl: Pin, sda: Pin, speed_hz: u32) -> Result<I2c, I2cError> {
    if !gpio::init_alt(scl, 4, AltDrive::OpenDrain, Pull::Up)
        || !gpio::init_alt(sda, 4, AltDrive::OpenDrain, Pull::Up)
    {
        return Err(I2cError::Pin);
    }
    let pclk1 = inst.pclk_hz();
    let (ccr, trise) = timing(pclk1, speed_hz).ok_or(I2cError::Speed)?;
    let en = rd(RCC_APB1ENR);
    if en & inst.rcc_mask() == 0 {
        wr(RCC_APB1ENR, en | inst.rcc_mask());
        for _ in 0..64 {
            core::hint::spin_loop();
        }
    }
    let base = inst.base();
    // 复位外设（SWRST）以清掉上次遗留状态。
    wr(base, CR1_SWRST);
    wr(base, 0);
    wr(base + 0x04, (pclk1 / 1_000_000) & 0x3F); // CR2.FREQ
    wr(base + 0x1C, ccr & 0x0FFF); // CCR（F/S=0，DUTY=0）
    wr(base + 0x20, trise & 0x3F); // TRISE
    wr(base, CR1_PE | CR1_ACK);
    Ok(I2c { base, speed_hz })
}

impl I2c {
    /// 读回 `CR1`。
    pub fn cr1(&self) -> u32 {
        rd(self.base)
    }
    /// 读回 `CR2`。
    pub fn cr2(&self) -> u32 {
        rd(self.base + 0x04)
    }
    /// 读回 `CCR`。
    pub fn ccr(&self) -> u32 {
        rd(self.base + 0x1C)
    }
    /// 读回 `TRISE`。
    pub fn trise(&self) -> u32 {
        rd(self.base + 0x20)
    }
    /// 读回 `SR1`。
    pub fn sr1(&self) -> u32 {
        rd(self.base + 0x14)
    }
    /// 读回 `SR2`。
    pub fn sr2(&self) -> u32 {
        rd(self.base + 0x18)
    }
    /// 目标速率（Hz）。
    pub fn speed_hz(&self) -> u32 {
        self.speed_hz
    }

    fn wait_sr1(&self, mask: u32, limit: u32) -> Result<u32, I2cError> {
        let mut n = 0u32;
        loop {
            let sr = rd(self.base + 0x14);
            if sr & mask != 0 {
                return Ok(sr);
            }
            n = n.wrapping_add(1);
            if n >= limit {
                return Err(I2cError::Timeout);
            }
            core::hint::spin_loop();
        }
    }

    /// 清 `AF` 标志并产生 STOP（释放总线）。返回是否在超时内等到 `BUSY=0`。
    fn abort_stop(&self, limit: u32) -> bool {
        // 清 AF：读 SR1 再写 CR1（AF 为 rc_w0 位）。
        let sr = rd(self.base + 0x14);
        let _ = sr;
        wr(self.base + 0x14, !SR1_AF);
        wr(self.base, rd(self.base) | CR1_STOP);
        let mut n = 0u32;
        loop {
            if rd(self.base + 0x18) & SR2_BUSY == 0 {
                break;
            }
            n = n.wrapping_add(1);
            if n >= limit {
                return false;
            }
            core::hint::spin_loop();
        }
        // 清 STOPF：读 SR1 再写 CR1。
        let _ = rd(self.base + 0x14);
        wr(self.base, rd(self.base));
        true
    }

    /// 探测 7 位地址 `addr7`：START → 发 `addr<<1`（写方向）→ 看 ADDR（ACK）还是 AF（无应答）→ STOP。
    pub fn probe(&self, addr7: u8) -> Probe {
        const LIMIT: u32 = 2_000_000;
        // 总线必须空闲。
        if rd(self.base + 0x18) & SR2_BUSY != 0 {
            return Probe::Timeout;
        }
        wr(self.base, rd(self.base) | CR1_START);
        match self.wait_sr1(SR1_SB, LIMIT) {
            Ok(_) => {}
            Err(_) => {
                let _ = self.abort_stop(LIMIT);
                return Probe::Timeout;
            }
        }
        wr(self.base + 0x10, ((addr7 as u32) << 1) & 0xFE);
        let res = loop {
            let sr = rd(self.base + 0x14);
            if sr & SR1_ADDR != 0 {
                // 有设备应答：清 ADDR（读 SR1 再读 SR2），再 STOP。
                let _ = rd(self.base + 0x18);
                let _ = self.abort_stop(LIMIT);
                break Probe::Ack;
            }
            if sr & SR1_AF != 0 {
                let _ = self.abort_stop(LIMIT);
                break Probe::NoAck;
            }
            if sr & (SR1_BERR | SR1_ARLO | SR1_OVR) != 0 {
                let _ = self.abort_stop(LIMIT);
                break Probe::BusError;
            }
        };
        // 记录：STOP 之后 BUSY 必须清零（由调用方读 sr2 判定）。
        res
    }

    /// 写一段数据到 `addr7`（START → 地址 → 字节流 → STOP）。无器件时返回 `NoAck`。
    pub fn write(&self, addr7: u8, data: &[u8]) -> Result<(), I2cError> {
        const LIMIT: u32 = 2_000_000;
        if rd(self.base + 0x18) & SR2_BUSY != 0 {
            return Err(I2cError::Timeout);
        }
        wr(self.base, rd(self.base) | CR1_START);
        let _ = self.wait_sr1(SR1_SB, LIMIT)?;
        wr(self.base + 0x10, ((addr7 as u32) << 1) & 0xFE);
        let mut n = 0u32;
        loop {
            let sr = rd(self.base + 0x14);
            if sr & SR1_ADDR != 0 {
                let _ = rd(self.base + 0x18);
                break;
            }
            if sr & SR1_AF != 0 {
                let _ = self.abort_stop(LIMIT);
                return Err(I2cError::NoAck);
            }
            if sr & (SR1_BERR | SR1_ARLO | SR1_OVR) != 0 {
                let _ = self.abort_stop(LIMIT);
                return Err(I2cError::Bus);
            }
            n = n.wrapping_add(1);
            if n >= LIMIT {
                let _ = self.abort_stop(LIMIT);
                return Err(I2cError::Timeout);
            }
            core::hint::spin_loop();
        }
        for &b in data {
            let _ = self.wait_sr1(SR1_TXE, LIMIT)?;
            wr(self.base + 0x10, (b as u32) & 0xFF);
            // 每字节后检查 AF（从设备 NACK 数据字节）
            let mut k = 0u32;
            loop {
                let sr = rd(self.base + 0x14);
                if sr & SR1_AF != 0 {
                    let _ = self.abort_stop(LIMIT);
                    return Err(I2cError::NoAck);
                }
                if sr & SR1_BTF != 0 {
                    break;
                }
                k = k.wrapping_add(1);
                if k >= LIMIT {
                    let _ = self.abort_stop(LIMIT);
                    return Err(I2cError::Timeout);
                }
                core::hint::spin_loop();
            }
        }
        wr(self.base, rd(self.base) | CR1_STOP);
        let _ = self.abort_stop(LIMIT);
        Ok(())
    }

    /// 从 `addr7` 读 `buf.len()` 字节（START → 地址读 → 收字节 → STOP）。
    pub fn read(&self, addr7: u8, buf: &mut [u8]) -> Result<(), I2cError> {
        const LIMIT: u32 = 2_000_000;
        if buf.is_empty() {
            return Ok(());
        }
        if rd(self.base + 0x18) & SR2_BUSY != 0 {
            return Err(I2cError::Timeout);
        }
        wr(self.base, rd(self.base) | CR1_START);
        let _ = self.wait_sr1(SR1_SB, LIMIT)?;
        wr(self.base + 0x10, ((addr7 as u32) << 1) | 1);
        let mut n = 0u32;
        loop {
            let sr = rd(self.base + 0x14);
            if sr & SR1_ADDR != 0 {
                let _ = rd(self.base + 0x18);
                break;
            }
            if sr & SR1_AF != 0 {
                let _ = self.abort_stop(LIMIT);
                return Err(I2cError::NoAck);
            }
            if sr & (SR1_BERR | SR1_ARLO | SR1_OVR) != 0 {
                let _ = self.abort_stop(LIMIT);
                return Err(I2cError::Bus);
            }
            n = n.wrapping_add(1);
            if n >= LIMIT {
                let _ = self.abort_stop(LIMIT);
                return Err(I2cError::Timeout);
            }
            core::hint::spin_loop();
        }
        let total = buf.len();
        for (i, slot) in buf.iter_mut().enumerate() {
            // 最后一个字节前清 ACK（产生 NACK 结束读），再置 STOP。
            if i + 1 == total {
                wr(self.base, rd(self.base) & !CR1_ACK);
                wr(self.base, rd(self.base) | CR1_STOP);
            }
            let _ = self.wait_sr1(SR1_RXNE, LIMIT)?;
            *slot = (rd(self.base + 0x10) & 0xFF) as u8;
        }
        wr(self.base, rd(self.base) | CR1_ACK);
        let _ = self.abort_stop(LIMIT);
        Ok(())
    }
}

/// 诊断：I2C1 默认引脚是否在平台上可用（QEMU 无 GPIO → false）。
pub fn pins_available() -> bool {
    matches!(
        crate::platform::resolve(Pin::new(crate::platform::Port::B, 6)),
        Some(PinMap { .. })
    )
}
