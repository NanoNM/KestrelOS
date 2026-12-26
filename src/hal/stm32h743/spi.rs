//! STM32H743 HAL 的 SPI 适配器（`Spi` + `SpiBus<u8/u16>`）与 `SpiDeviceCs` 组合别名。
//!
//! 2026-12-26 新增（H7 全层级完善阶段）。底层是 `platform::stm32h743::spi`
//! （SPI v2：`CR1/CR2/CFG1/CFG2/SR/IFCR/TXDR/RXDR`），**不是** F4 的 `CR1/CR2/SR/DR` 路径。
//!
//! # 能力（如实）
//!
//! - **轮询**全双工；8 位与 16 位帧；`SpiBus<u8>` 与 `SpiBus<u16>` 都实现。
//! - **没有**中断、**没有** DMA（F4 的 `transfer_dma` 在 H7 上不存在，不做空壳）。
//! - 片选由软件 GPIO 控制（`SpiDeviceCs` = `CsSpiDevice<Spi, GpioOutput, DwtDelay>`）。
//! - **未实机验证**：板上没有接 SPI 器件，时钟频率/时序/数据正确性均为 `NOT VERIFIED`。

use crate::hal::pin::{PeripheralClaim, PeripheralKind, PinClaim};
use crate::hal::reclaim::Tracked;
use crate::hal::HalError;
use crate::platform::stm32h743::spi;
use crate::platform::Pin;

use super::delay::DwtDelay;
use super::gpio::GpioOutput;
use super::ownership::{claim_pin, pack, pin_code, release_pin_key, release_spi, track};

/// 平台 SPI 错误 → [`HalError`]。
fn map_spi_error(e: spi::SpiError) -> HalError {
    use spi::SpiError as E;
    match e {
        E::Pin | E::Frame | E::KernelClock | E::Length => HalError::Config,
        E::Timeout => HalError::Timeout,
        E::Hardware => HalError::Bus,
    }
}

/// HAL SPI 主机总线（全双工，8/16 位帧）。`!Copy`/`!Clone`：总线只有一个所有者。
///
/// 构造时占用 SCK/MISO/MOSI 三个引脚与 SPI 实例；同一引脚第二次 `init` 会撞 HAL 注册表
/// 得到 `Err(HalError::Config)`。
pub struct Spi {
    bus: spi::Spi,
    sck: Pin,
    miso: Pin,
    mosi: Pin,
    claims: [PinClaim; 3],
    instance: PeripheralClaim,
    inst: spi::Instance,
    data_bits: u8,
    reclaim: Option<Tracked>,
}

impl core::fmt::Debug for Spi {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Spi")
            .field("inst", &self.inst)
            .field("data_bits", &self.data_bits)
            .finish()
    }
}

impl Spi {
    /// 初始化 SPI（引脚复用由平台驱动完成：AF5 / SPI3 为 AF6，推挽）。
    pub fn init(
        inst: spi::Instance,
        sck: Pin,
        miso: Pin,
        mosi: Pin,
        cfg: spi::Config,
    ) -> Result<Self, HalError> {
        let idx = inst.index() - 1;
        let instance = PeripheralClaim::claim(PeripheralKind::Spi, idx)?;
        let claims = [claim_pin(sck)?, claim_pin(miso)?, claim_pin(mosi)?];
        let bus = spi::init(inst, sck, miso, mosi, cfg).map_err(map_spi_error)?;
        let reclaim = track(
            pack([inst.index(), pin_code(sck), pin_code(miso), pin_code(mosi)]),
            release_spi,
        );
        Ok(Self {
            bus,
            sck,
            miso,
            mosi,
            claims,
            instance,
            inst,
            data_bits: cfg.data_bits,
            reclaim,
        })
    }

    /// 实例。
    pub fn instance(&self) -> spi::Instance {
        self.inst
    }

    /// 读回 `CR1`（诊断）。
    pub fn cr1(&self) -> u32 {
        self.bus.cr1()
    }

    /// 读回 `CFG1`（诊断）。
    pub fn cfg1(&self) -> u32 {
        self.bus.cfg1()
    }

    /// 读回 `CFG2`（诊断）。
    pub fn cfg2(&self) -> u32 {
        self.bus.cfg2()
    }

    /// 读回 `SR`（诊断）。
    pub fn sr(&self) -> u32 {
        self.bus.sr()
    }

    /// 选定的内核时钟（Hz）。
    pub fn kernel_hz(&self) -> u32 {
        self.bus.kernel_hz()
    }

    /// 实际 SCK 频率（Hz）。
    pub fn clock_hz(&self) -> u32 {
        self.bus.clock_hz()
    }

    /// 当前帧位宽（8 或 16）。
    pub fn data_bits(&self) -> u8 {
        self.data_bits
    }

    /// 16 位帧交换（仅 `data_bits == 16`；否则 `Err(Config)`）。
    pub fn transfer_word(&mut self, word: u16) -> Result<u16, HalError> {
        if self.data_bits != 16 {
            return Err(HalError::Config);
        }
        let mut rx = [0u8; 2];
        self.bus
            .transfer(&word.to_le_bytes(), &mut rx)
            .map_err(map_spi_error)?;
        Ok(u16::from_le_bytes(rx))
    }

    /// `flush`：v2 没有 `BSY` 位——`SR.EOT` 在每帧结束时都会置位并已被清，
    /// 因此这里只检查 `SR` 里的错误标志（`OVR`/`UDR`/`CRCE`），有错返回 `Busy`。
    pub fn wait_idle(&self) -> bool {
        self.bus.sr() & ((1 << 5) | (1 << 6) | (1 << 7)) == 0
    }

    fn tx(&mut self, byte: u8) -> Result<u8, HalError> {
        if self.data_bits != 8 {
            return Err(HalError::Config);
        }
        self.bus.transfer_byte(byte).map_err(map_spi_error)
    }

    /// 显式关闭：清 `SPE` + 关时钟门控 + 引脚恢复高阻 + 释放占用。
    pub fn close(self) -> Result<(), HalError> {
        let key = pack([
            self.inst.index(),
            pin_code(self.sck),
            pin_code(self.miso),
            pin_code(self.mosi),
        ]);
        self.bus.deinit();
        crate::kernel::port::critical(|| {
            release_spi(key);
            release_pin_key(pack([pin_code(self.sck), 0, 0, 0]));
            release_pin_key(pack([pin_code(self.miso), 0, 0, 0]));
            release_pin_key(pack([pin_code(self.mosi), 0, 0, 0]));
        });
        core::mem::forget(self);
        Ok(())
    }
}

impl crate::hal::reclaim::TrackedResource for Spi {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

impl embedded_hal::spi::ErrorType for Spi {
    type Error = HalError;
}

impl embedded_hal::spi::SpiBus<u8> for Spi {
    fn read(&mut self, words: &mut [u8]) -> Result<(), Self::Error> {
        self.bus.read_bytes(words).map_err(map_spi_error)
    }

    fn write(&mut self, words: &[u8]) -> Result<(), Self::Error> {
        self.bus.write_bytes(words).map_err(map_spi_error)
    }

    fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Self::Error> {
        // 长度可不同：按较长的一方传输，缺的一方补 0xFF。
        let n = read.len().max(write.len());
        let mut i = 0;
        while i < n {
            let out = write.get(i).copied().unwrap_or(0xFF);
            let got = self.tx(out)?;
            if i < read.len() {
                read[i] = got;
            }
            i += 1;
        }
        Ok(())
    }

    fn transfer_in_place(&mut self, words: &mut [u8]) -> Result<(), Self::Error> {
        for w in words.iter_mut() {
            *w = self.tx(*w)?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        if self.wait_idle() {
            Ok(())
        } else {
            Err(HalError::Busy)
        }
    }
}

impl embedded_hal::spi::SpiBus<u16> for Spi {
    fn read(&mut self, words: &mut [u16]) -> Result<(), Self::Error> {
        for w in words.iter_mut() {
            *w = self.transfer_word(0xFFFF)?;
        }
        Ok(())
    }

    fn write(&mut self, words: &[u16]) -> Result<(), Self::Error> {
        for &w in words {
            let _ = self.transfer_word(w)?;
        }
        Ok(())
    }

    fn transfer(&mut self, read: &mut [u16], write: &[u16]) -> Result<(), Self::Error> {
        for (i, r) in read.iter_mut().enumerate() {
            let out = write.get(i).copied().unwrap_or(0xFFFF);
            *r = self.transfer_word(out)?;
        }
        Ok(())
    }

    fn transfer_in_place(&mut self, words: &mut [u16]) -> Result<(), Self::Error> {
        for w in words.iter_mut() {
            *w = self.transfer_word(*w)?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        if self.wait_idle() {
            Ok(())
        } else {
            Err(HalError::Busy)
        }
    }
}

/// STM32H743 上的 `SpiDevice`：SPI 总线 + 一个 GPIO 输出作软件片选（低有效）+ DWT 延时。
pub type SpiDeviceCs = crate::hal::spi::CsSpiDevice<Spi, GpioOutput, DwtDelay>;

/// 把已初始化的 SPI 总线与一个已占用的片选输出引脚组合成 `SpiDevice<u8>`。
pub fn spi_device(bus: Spi, cs: GpioOutput) -> SpiDeviceCs {
    crate::hal::spi::CsSpiDevice::new(bus, cs, DwtDelay)
}
