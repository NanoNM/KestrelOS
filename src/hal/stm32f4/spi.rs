//! STM32F4 HAL 的 SPI 适配器（`Spi` + `SpiBus<u8/u16>`）与 `SpiDeviceCs` 组合别名。

use super::ownership::*;
use super::delay::DwtDelay;
use super::gpio::GpioOutput;
use core::sync::atomic::Ordering;
use crate::platform::stm32f4::{dma, spi};
use crate::platform::Pin;
use crate::hal::HalError;
use crate::hal::dma as hal_dma;
use crate::hal::pin::{PeripheralClaim, PeripheralKind, PinClaim};
use crate::hal::reclaim::Tracked;

// ============================ SPI ============================

/// HAL SPI 主机总线（全双工，8 位帧）。`!Copy`/`!Clone`：总线只有一个所有者。
///
/// 构造时占用 SCK/MISO/MOSI 三个引脚（`PinClaim`）；同一引脚第二次 `init` 会因引脚已被占用而
/// 返回 `Err(HalError::Config)`（不再出现 M1 那样"两次初始化同一 SPI1"的静默破坏）。
pub struct Spi {
    bus: spi::Spi,
    claims: [PinClaim; 3],
    instance: PeripheralClaim,
    inst: spi::Instance,
    data_bits: u8,
    reclaim: Option<Tracked>,
    /// M2-04：首次 `transfer_dma` 时才占用 DMA 流（仅 SPI1：DMA2 stream3 TX / stream2 RX，ch3）。
    dma_tx: Option<hal_dma::StreamClaim>,
    dma_rx: Option<hal_dma::StreamClaim>,
    dma_reclaim: Option<Tracked>,
    /// 最近一次 `transfer_dma` 的 `[tx_flags, rx_flags, tx_ndtr, rx_ndtr]`（诊断）。
    last_dma_flags: [u32; 4],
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
    /// 用 H7 驱动初始化 SPI（引脚复用由本函数完成：AF5 推挽）。占用实例与 SCK/MISO/MOSI 三个引脚。
    pub fn init(
        inst: spi::Instance,
        sck: Pin,
        miso: Pin,
        mosi: Pin,
        cfg: spi::Config,
    ) -> Result<Self, HalError> {
        let idx = spi_instance_index(inst);
        let instance = PeripheralClaim::claim(PeripheralKind::Spi, idx)?;
        let claims = [claim_pin(sck)?, claim_pin(miso)?, claim_pin(mosi)?];
        let bus = spi::init(inst, sck, miso, mosi, cfg).map_err(|e| match e {
            spi::SpiError::Pin | spi::SpiError::Config => HalError::Config,
            spi::SpiError::Timeout => HalError::Timeout,
            spi::SpiError::Hardware => HalError::Bus,
        })?;
        let reclaim = track(
            pack([idx, pin_code(sck), pin_code(miso), pin_code(mosi)]),
            release_spi,
        );
        Ok(Self {
            bus,
            claims,
            instance,
            inst,
            data_bits: cfg.data_bits,
            reclaim,
            dma_tx: None,
            dma_rx: None,
            dma_reclaim: None,
            last_dma_flags: [0; 4],
        })
    }
    /// 诊断：最近一次 `transfer_dma` 的 `[tx_flags, rx_flags, tx_ndtr, rx_ndtr]`。
    pub fn last_dma_flags(&self) -> [u32; 4] {
        self.last_dma_flags
    }
    /// 读回 `CR1`（诊断）。
    pub fn cr1(&self) -> u32 {
        self.bus.cr1()
    }
    /// 读回 `CR2`（诊断）：bit1 `TXDMAEN` / bit0 `RXDMAEN` 是外设侧 DMA 请求位（M3-3 错误路径核对用）。
    pub fn cr2(&self) -> u32 {
        self.bus.cr2()
    }
    /// 是否已占用 DMA 流对（诊断）。
    pub fn dma_claimed(&self) -> bool {
        self.dma_tx.is_some() && self.dma_rx.is_some()
    }
    /// 读回实际 SCK 频率（诊断）。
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
        self.bus.transfer_word(word).map_err(|e| match e {
            spi::SpiError::Pin | spi::SpiError::Config => HalError::Config,
            spi::SpiError::Timeout => HalError::Timeout,
            spi::SpiError::Hardware => HalError::Bus,
        })
    }
    fn tx(&self, byte: u8) -> Result<u8, HalError> {
        if self.data_bits != 8 {
            return Err(HalError::Config);
        }
        self.bus.transfer_byte(byte).map_err(|e| match e {
            spi::SpiError::Pin | spi::SpiError::Config => HalError::Config,
            spi::SpiError::Timeout => HalError::Timeout,
            spi::SpiError::Hardware => HalError::Bus,
        })
    }

    /// M2-04：SPI 全双工 DMA 传输（仅 SPI1、8 位帧、`tx.len() == rx.len()`）。
    ///
    /// 占用（首次调用时）DMA2 stream3（TX，ch3）与 stream2（RX，ch3）。先 arm RX 再 arm TX，
    /// 阻塞等到两流完成或超时（`Err(Timeout)` 时中止两流并清 DMA 请求位，不留半配置）。
    /// 缓冲借用期间保持有效；必须位于 SRAM（非 CCM），字节宽度无对齐要求。
    /// 其他实例 → `Err(Unsupported)`；16 位帧 DMA 未实现 → `Err(Config)`。
    pub fn transfer_dma(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<(), HalError> {
        if self.inst != spi::Instance::Spi1 {
            return Err(HalError::Unsupported);
        }
        if self.data_bits != 8 {
            return Err(HalError::Config);
        }
        if tx.len() != rx.len() || tx.is_empty() {
            return Err(HalError::Config);
        }
        if !dma_range_ok(tx.as_ptr(), tx.len()) || !dma_range_ok(rx.as_ptr(), rx.len()) {
            return Err(HalError::Config);
        }
        self.ensure_dma()?;
        const TX_STREAM: u8 = 3;
        const RX_STREAM: u8 = 2;
        const CHANNEL: u8 = 3;
        dma::enable_controller(dma::Controller::Dma2);
        let Some(tx_s) = dma::Stream::new(dma::Controller::Dma2, TX_STREAM) else {
            return Err(HalError::Config);
        };
        let Some(rx_s) = dma::Stream::new(dma::Controller::Dma2, RX_STREAM) else {
            return Err(HalError::Config);
        };
        tx_s.abort(1_000_000);
        rx_s.abort(1_000_000);
        let len = tx.len() as u32;
        let par = self.bus.dr_addr();
        rx_s.configure_ex(&dma::Config {
            dir: dma::Dir::PeripheralToMemory,
            pinc: false,
            minc: true,
            width: dma::Width::Byte,
            circular: false,
            priority: dma::Priority::High,
            items: len,
            par,
            m0ar: rx.as_mut_ptr() as u32,
            channel: CHANNEL,
            tc_ie: false,
        }).map_err(|_| HalError::Config)?;
        tx_s.configure_ex(&dma::Config {
            dir: dma::Dir::MemoryToPeripheral,
            pinc: false,
            minc: true,
            width: dma::Width::Byte,
            circular: false,
            priority: dma::Priority::High,
            items: len,
            par,
            m0ar: tx.as_ptr() as u32,
            channel: CHANNEL,
            tc_ie: false,
        }).map_err(|_| HalError::Config)?;
        self.bus.set_dma(true, true);
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        rx_s.enable();
        tx_s.enable();
        let mut done_tx = false;
        let mut done_rx = false;
        let mut n = 0u32;
        let mut io_err = false;
        while !(done_tx && done_rx) {
            let ftx = tx_s.flags();
            let frx = rx_s.flags();
            if ftx & ((1 << 0) | (1 << 2) | (1 << 3)) != 0 || frx & ((1 << 0) | (1 << 2) | (1 << 3)) != 0 {
                io_err = true;
                break;
            }
            if ftx & (1 << 5) != 0 {
                done_tx = true;
            }
            if frx & (1 << 5) != 0 {
                done_rx = true;
            }
            n = n.wrapping_add(1);
            if n >= 5_000_000 {
                break;
            }
            core::hint::spin_loop();
        }
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        tx_s.abort(1_000_000);
        rx_s.abort(1_000_000);
        self.bus.set_dma(false, false);
        self.last_dma_flags = [tx_s.flags(), rx_s.flags(), tx_s.ndtr(), rx_s.ndtr()];
        if io_err {
            return Err(HalError::Bus);
        }
        if done_tx && done_rx {
            Ok(())
        } else {
            Err(HalError::Timeout)
        }
    }

    /// 首次 DMA 传输时才占用并登记两条 DMA 流。
    fn ensure_dma(&mut self) -> Result<(), HalError> {
        if self.dma_tx.is_some() && self.dma_rx.is_some() {
            return Ok(());
        }
        let tx = hal_dma::StreamClaim::claim(hal_dma::CONTROLLER_DMA2, 3)?;
        let rx = match hal_dma::StreamClaim::claim(hal_dma::CONTROLLER_DMA2, 2) {
            Ok(r) => r,
            Err(e) => {
                drop(tx);
                return Err(e);
            }
        };
        self.dma_reclaim = track(pack([3, 2, 0, 0]), release_spi_dma);
        self.dma_tx = Some(tx);
        self.dma_rx = Some(rx);
        Ok(())
    }

    /// 显式关闭（M2-09）：中止并释放 DMA 流、deinit SPI（SPE=0、关时钟）、恢复引脚为高阻、释放占用。
    pub fn close(self) -> Result<(), HalError> {
        let mk = |port: u8, num: u8| ((port << 4) | (num & 0x0F)) as u8;
        let key = pack([
            spi_instance_index(self.inst),
            mk(self.claims[0].port_index() as u8, self.claims[0].pin_number()),
            mk(self.claims[1].port_index() as u8, self.claims[1].pin_number()),
            mk(self.claims[2].port_index() as u8, self.claims[2].pin_number()),
        ]);
        let has_dma = self.dma_tx.is_some();
        crate::kernel::port::critical(|| {
            release_spi(key);
            if has_dma {
                release_spi_dma(pack([3, 2, 0, 0]));
            }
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
        for w in words.iter_mut() {
            *w = self.tx(0xFF)?;
        }
        Ok(())
    }
    fn write(&mut self, words: &[u8]) -> Result<(), Self::Error> {
        for &b in words {
            let _ = self.tx(b)?;
        }
        Ok(())
    }
    fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Self::Error> {
        for (i, r) in read.iter_mut().enumerate() {
            let out = write.get(i).copied().unwrap_or(0xFF);
            *r = self.tx(out)?;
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
        self.bus.wait_idle().then_some(()).ok_or(HalError::Timeout)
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
        self.bus.wait_idle().then_some(()).ok_or(HalError::Timeout)
    }
}

/// STM32F4 上的 `SpiDevice`：SPI 总线 + 一个 GPIO 输出作软件片选（低有效）+ DWT 延时。
pub type SpiDeviceCs = crate::hal::spi::CsSpiDevice<Spi, GpioOutput, DwtDelay>;

/// 把已初始化的 SPI 总线与一个**已占用的**片选输出引脚组合成 `SpiDevice<u8>`。
///
/// 两者都被 move 进设备：设备独占总线 + 自己的片选（`CsSpiDevice`）。要把一条总线分给多个设备，
/// 用 [`crate::hal::spi::SharedSpiBus`] + 各自的 `GpioOutput` 片选。
pub fn spi_device(bus: Spi, cs: GpioOutput) -> SpiDeviceCs {
    crate::hal::spi::CsSpiDevice::new(bus, cs, DwtDelay)
}
