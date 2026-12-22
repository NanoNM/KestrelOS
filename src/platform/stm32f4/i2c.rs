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
use super::pinmux;
use super::rcc::{self, Peripheral};
use crate::platform::gpio::{self, AltDrive, OutputSpeed, Pull};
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
    fn peripheral(self) -> Peripheral {
        match self {
            Instance::I2c1 => Peripheral::I2c1,
            Instance::I2c2 => Peripheral::I2c2,
            Instance::I2c3 => Peripheral::I2c3,
        }
    }
    fn pinmux(self) -> pinmux::I2c {
        match self {
            Instance::I2c1 => pinmux::I2c::I2c1,
            Instance::I2c2 => pinmux::I2c::I2c2,
            Instance::I2c3 => pinmux::I2c::I2c3,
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
    /// 初始化时读回的 PCLK1 与外设配置（`recover()` 复位后按它重写寄存器）。
    pclk1_hz: u32,
    ccr: u32,
    trise: u32,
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
///
/// 校验（复用引脚表、`timing`）先于任何寄存器写。
pub fn init(inst: Instance, scl: Pin, sda: Pin, speed_hz: u32) -> Result<I2c, I2cError> {
    if !pinmux::i2c_pins(inst.pinmux(), scl, sda) {
        return Err(I2cError::Pin);
    }
    let pclk1 = inst.pclk_hz();
    let (ccr, trise) = timing(pclk1, speed_hz).ok_or(I2cError::Speed)?;
    let af = pinmux::af_for_i2c(inst.pinmux());
    if !gpio::init_alt(scl, af, AltDrive::OpenDrain, Pull::Up)
        || !gpio::init_alt(sda, af, AltDrive::OpenDrain, Pull::Up)
    {
        return Err(I2cError::Pin);
    }
    gpio::set_speed(scl, OutputSpeed::High);
    gpio::set_speed(sda, OutputSpeed::High);
    inst.peripheral().enable();
    let base = inst.base();
    // 复位外设（SWRST）以清掉上次遗留状态。
    wr(base, CR1_SWRST);
    wr(base, 0);
    wr(base + 0x04, (pclk1 / 1_000_000) & 0x3F); // CR2.FREQ
    wr(base + 0x1C, ccr & 0x0FFF); // CCR（F/S=0，DUTY=0）
    wr(base + 0x20, trise & 0x3F); // TRISE
    wr(base, CR1_PE | CR1_ACK);
    Ok(I2c {
        base,
        speed_hz,
        pclk1_hz: pclk1,
        ccr,
        trise,
    })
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

    /// 有界等待 `SR1` 某位置位；`BERR/ARLO/OVR` 立即报 `Bus`；超时报 `Timeout`。
    fn wait_sr1(&self, mask: u32, limit: u32) -> Result<u32, I2cError> {
        let mut n = 0u32;
        loop {
            let sr = rd(self.base + 0x14);
            if sr & mask != 0 {
                return Ok(sr);
            }
            if sr & (SR1_BERR | SR1_ARLO | SR1_OVR) != 0 {
                return Err(I2cError::Bus);
            }
            n = n.wrapping_add(1);
            if n >= limit {
                return Err(I2cError::Timeout);
            }
            core::hint::spin_loop();
        }
    }

    /// 清 `AF`（rc_w0 位写 0）并产生 STOP，等 `BUSY=0`（有界）后清 `STOPF`。
    ///
    /// 用于错误/正常结束路径；幂等。返回是否在超时内看到总线空闲。
    fn stop_and_release(&self, limit: u32) -> bool {
        let base = self.base;
        // AF 为 rc_w0：写 0 清；其它位写 1 无影响。
        wr(base + 0x14, !SR1_AF);
        wr(base, rd(base) | CR1_STOP);
        let mut n = 0u32;
        let mut ok = true;
        loop {
            if rd(base + 0x18) & SR2_BUSY == 0 {
                break;
            }
            n = n.wrapping_add(1);
            if n >= limit {
                ok = false;
                break;
            }
            core::hint::spin_loop();
        }
        // 清 STOPF：读 SR1 再写 CR1。
        let _ = rd(base + 0x14);
        wr(base, rd(base));
        ok
    }

    /// 等待总线空闲（`BUSY=0`）；超时 `Err(Timeout)`。
    fn wait_idle(&self, limit: u32) -> Result<(), I2cError> {
        let mut n = 0u32;
        while rd(self.base + 0x18) & SR2_BUSY != 0 {
            n = n.wrapping_add(1);
            if n >= limit {
                return Err(I2cError::Timeout);
            }
            core::hint::spin_loop();
        }
        Ok(())
    }

    /// 产生（重复）START 并发送 7 位地址，等 ACK。ADDR 已在返回前清除。
    ///
    /// `repeated = true`：在总线仍被本主机占用时直接置 START（生成 repeated START，不写 STOP）。
    fn start_addr(&self, addr7: u8, read: bool, repeated: bool, limit: u32) -> Result<(), I2cError> {
        let base = self.base;
        if !repeated {
            if self.wait_idle(limit).is_err() {
                return Err(I2cError::Timeout);
            }
        }
        wr(base, rd(base) | CR1_START);
        if let Err(e) = self.wait_sr1(SR1_SB, limit) {
            let _ = self.stop_and_release(limit);
            return Err(e);
        }
        wr(base + 0x10, (((addr7 as u32) << 1) | (read as u32)) & 0xFF);
        let mut n = 0u32;
        loop {
            let sr = rd(base + 0x14);
            if sr & SR1_ADDR != 0 {
                // 清 ADDR：读 SR1（上面已读）再读 SR2。
                let _ = rd(base + 0x18);
                return Ok(());
            }
            if sr & SR1_AF != 0 {
                let _ = self.stop_and_release(limit);
                return Err(I2cError::NoAck);
            }
            if sr & (SR1_BERR | SR1_ARLO | SR1_OVR) != 0 {
                let _ = self.stop_and_release(limit);
                return Err(I2cError::Bus);
            }
            n = n.wrapping_add(1);
            if n >= limit {
                let _ = self.stop_and_release(limit);
                return Err(I2cError::Timeout);
            }
            core::hint::spin_loop();
        }
    }

    /// 写数据字节（地址已 ACK）。每个字节等 TXE；最后一字节后等 BTF（确认已移出），
    /// 以便随后 STOP 或 repeated START。出错时 `stop_and_release`。
    fn write_bytes(&self, data: &[u8], limit: u32) -> Result<(), I2cError> {
        let base = self.base;
        for &b in data {
            if let Err(e) = self.wait_sr1(SR1_TXE, limit) {
                let _ = self.stop_and_release(limit);
                return Err(e);
            }
            let sr = rd(base + 0x14);
            if sr & SR1_AF != 0 {
                let _ = self.stop_and_release(limit);
                return Err(I2cError::NoAck);
            }
            wr(base + 0x10, (b as u32) & 0xFF);
        }
        if !data.is_empty() {
            // 等最后一字节传输完成（BTF）再返回；期间从设备可能 NACK 数据字节。
            let mut n = 0u32;
            loop {
                let sr = rd(base + 0x14);
                if sr & SR1_AF != 0 {
                    let _ = self.stop_and_release(limit);
                    return Err(I2cError::NoAck);
                }
                if sr & SR1_BTF != 0 {
                    return Ok(());
                }
                if sr & (SR1_BERR | SR1_ARLO | SR1_OVR) != 0 {
                    let _ = self.stop_and_release(limit);
                    return Err(I2cError::Bus);
                }
                n = n.wrapping_add(1);
                if n >= limit {
                    let _ = self.stop_and_release(limit);
                    return Err(I2cError::Timeout);
                }
                core::hint::spin_loop();
            }
        }
        Ok(())
    }

    /// 读数据字节（地址已 ACK、ACK 位置位）。按 RM0090 主机接收序列处理 1 / 2 / N 字节：
    /// 最后一个字节前发 NACK 并在其后发 STOP。出错时 `stop_and_release`。
    fn read_bytes(&self, buf: &mut [u8], limit: u32) -> Result<(), I2cError> {
        let base = self.base;
        let n = buf.len();
        if n == 0 {
            return Ok(());
        }
        let clear_ack = || wr(base, rd(base) & !CR1_ACK);
        let set_stop = || wr(base, rd(base) | CR1_STOP);
        let wait_n = |mask: u32| -> Result<(), I2cError> { self.wait_sr1(mask, limit).map(|_| ()) };
        let result: Result<(), I2cError> = (|| {
            if n == 1 {
                // 1 字节：清 ACK → 置 STOP → 等 RXNE → 读 DR。
                clear_ack();
                set_stop();
                wait_n(SR1_RXNE)?;
                buf[0] = (rd(base + 0x10) & 0xFF) as u8;
            } else if n == 2 {
                // 2 字节：等 BTF（两字节都已到达）→ 清 ACK → 置 STOP → 连续读两字节。
                wait_n(SR1_BTF)?;
                clear_ack();
                set_stop();
                wait_n(SR1_RXNE)?;
                buf[0] = (rd(base + 0x10) & 0xFF) as u8;
                wait_n(SR1_RXNE)?;
                buf[1] = (rd(base + 0x10) & 0xFF) as u8;
            } else {
                // N>=3：先读 n-3 字节；等 BTF 后清 ACK 读倒数第三字节；再等 BTF 置 STOP 读最后两字节。
                for slot in buf.iter_mut().take(n - 3) {
                    wait_n(SR1_RXNE)?;
                    *slot = (rd(base + 0x10) & 0xFF) as u8;
                }
                wait_n(SR1_BTF)?;
                clear_ack();
                buf[n - 3] = (rd(base + 0x10) & 0xFF) as u8;
                wait_n(SR1_BTF)?;
                set_stop();
                buf[n - 2] = (rd(base + 0x10) & 0xFF) as u8;
                wait_n(SR1_RXNE)?;
                buf[n - 1] = (rd(base + 0x10) & 0xFF) as u8;
            }
            Ok(())
        })();
        // 恢复 ACK 位；等总线真正空闲。
        let idle = self.wait_idle(limit);
        wr(base, rd(base) | CR1_ACK);
        match result {
            Err(e) => {
                let _ = self.stop_and_release(limit);
                Err(e)
            }
            Ok(()) => match idle {
                Ok(()) => {
                    // 清 STOPF。
                    let _ = rd(base + 0x14);
                    wr(base, rd(base));
                    Ok(())
                }
                Err(e) => {
                    let _ = self.stop_and_release(limit);
                    Err(e)
                }
            },
        }
    }

    /// 探测 7 位地址 `addr7`：START → 发 `addr<<1`（写方向）→ 看 ADDR（ACK）还是 AF（无应答）→ STOP。
    pub fn probe(&self, addr7: u8) -> Probe {
        const LIMIT: u32 = 1_000_000;
        match self.start_addr(addr7, false, false, LIMIT) {
            Ok(()) => {
                let _ = self.stop_and_release(LIMIT);
                Probe::Ack
            }
            Err(I2cError::NoAck) => Probe::NoAck,
            Err(I2cError::Timeout) => Probe::Timeout,
            Err(_) => Probe::BusError,
        }
    }

    /// 写一段数据到 `addr7`（START → 地址 → 字节流 → STOP）。无器件时返回 `NoAck`。
    pub fn write(&self, addr7: u8, data: &[u8]) -> Result<(), I2cError> {
        const LIMIT: u32 = 1_000_000;
        self.start_addr(addr7, false, false, LIMIT)?;
        self.write_bytes(data, LIMIT)?;
        if self.stop_and_release(LIMIT) {
            Ok(())
        } else {
            Err(I2cError::Timeout)
        }
    }

    /// 从 `addr7` 读 `buf.len()` 字节（START → 地址读 → 收字节 → STOP）。
    pub fn read(&self, addr7: u8, buf: &mut [u8]) -> Result<(), I2cError> {
        const LIMIT: u32 = 1_000_000;
        if buf.is_empty() {
            return Ok(());
        }
        self.start_addr(addr7, true, false, LIMIT)?;
        self.read_bytes(buf, LIMIT)
    }

    /// **写后重复 START 读**（I2C 组合事务）：`START → addr(W) → wr… → Sr → addr(R) → rd… → STOP`。
    ///
    /// 中间不产生 STOP；`wr` 为空退化为 `read`，`rd` 为空退化为 `write`。无器件时在第一次地址
    /// 阶段即 `NoAck`（`Sr` 不会发生）—— 数据相位需要真实从设备才能验证（`NOT VERIFIED`）。
    pub fn write_read(&self, addr7: u8, wr: &[u8], rd: &mut [u8]) -> Result<(), I2cError> {
        const LIMIT: u32 = 1_000_000;
        if rd.is_empty() {
            return self.write(addr7, wr);
        }
        if wr.is_empty() {
            return self.read(addr7, rd);
        }
        // 1) 写方向地址 + 写数据（最后字节后等 BTF）。
        self.start_addr(addr7, false, false, LIMIT)?;
        self.write_bytes(wr, LIMIT)?;
        // 2) repeated START（不写 STOP）：清 ACK 位以准备接收最后字节的 NACK。
        self.start_addr(addr7, true, true, LIMIT)?;
        // 3) 读数据 + STOP。
        self.read_bytes(rd, LIMIT)
    }

    /// 错误恢复：关闭外设 → 软件复位（`SWRST`）→ 按初始化时保存的参数重写 CR2/CCR/TRISE/CR1。
    ///
    /// 不清除引脚复用配置（引脚仍归本句柄）。SWRST 只能复位 I2C 外设状态机，**不能**让被
    /// 从设备拉死的 SDA 释放 —— 9 个 SCL 脉冲的总线消死锁未实现（需要把 SCL/SDA 临时切回
    /// GPIO 开漏输出，本平台无此路径且当前硬件无从设备可验证）。
    pub fn recover(&self) -> Result<(), I2cError> {
        let base = self.base;
        wr(base, 0);
        wr(base, CR1_SWRST);
        wr(base, 0);
        wr(base + 0x04, (self.pclk1_hz / 1_000_000) & 0x3F);
        wr(base + 0x1C, self.ccr & 0x0FFF);
        wr(base + 0x20, self.trise & 0x3F);
        wr(base, CR1_PE | CR1_ACK);
        if rd(base + 0x18) & SR2_BUSY != 0 {
            Err(I2cError::Timeout)
        } else {
            Ok(())
        }
    }

    /// 关闭外设：`PE=0`、清 CR1、关外设时钟。幂等。
    pub fn deinit(&self) {
        let base = self.base;
        wr(base, 0);
        self.inst_for_clock().disable();
    }

    /// 回收路径：按实例做寄存器级收尾（不要求持有对象）。
    pub fn force_deinit(inst: Instance) {
        let base = inst.base();
        wr(base, 0);
        inst.peripheral().disable();
    }

    fn inst_for_clock(&self) -> Peripheral {
        match self.base {
            0x4000_5400 => Peripheral::I2c1,
            0x4000_5800 => Peripheral::I2c2,
            _ => Peripheral::I2c3,
        }
    }
}

/// 诊断：I2C1 默认引脚是否在平台上可用（QEMU 无 GPIO → false）。
pub fn pins_available() -> bool {
    matches!(
        crate::platform::resolve(Pin::new(crate::platform::Port::B, 6)),
        Some(PinMap { .. })
    )
}

/// 回收/强制关闭路径的模块级入口：`PE=0` 并关时钟。
pub fn force_deinit(inst: Instance) {
    I2c::force_deinit(inst);
}
/// 诊断：读回实例 `CR1`（不要求持有句柄）。
pub fn cr1_of(inst: Instance) -> u32 {
    rd(inst.base())
}

/// 诊断：读回实例 `SR2`（不要求持有句柄）。
pub fn sr2_of(inst: Instance) -> u32 {
    rd(inst.base() + 0x18)
}

/// 诊断：读回实例 `CR2`。
pub fn cr2_of(inst: Instance) -> u32 {
    rd(inst.base() + 0x04)
}

/// 诊断：读回实例 `TRISE`。
pub fn trise_of(inst: Instance) -> u32 {
    rd(inst.base() + 0x20)
}
