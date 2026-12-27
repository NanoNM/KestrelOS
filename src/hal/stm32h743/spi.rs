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
        E::Pin | E::Frame | E::KernelClock | E::Length | E::Unsupported => HalError::Config,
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

    /// 读回 `CR2`（诊断；M1-1 DMA 调试新增）。
    pub fn cr2(&self) -> u32 {
        self.bus.cr2()
    }

    /// 读回 `IFCR`（诊断；M1-1 DMA 调试新增）。
    pub fn ifcr(&self) -> u32 {
        self.bus.ifcr()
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
    /// **全双工 SPI DMA 传输**（M1-1）：`tx`/`rx` 等长（≤65535 字节），8 位帧。
    ///
    /// 与轮询 `transfer_word` 共享同一 SPI 配置；DMA 使用流程：
    /// 1. 校验缓冲区（DMA 可达、非空、等长）与 SPI 帧长 8 位；
    /// 2. DMA 传输前后做 Cache 维护（D-Cache 关闭时为**空操作**，见 `platform::stm32h743::cache`）；
    /// 3. 复用本 HAL 的实例归属（`self.instance` 已被占用，不会被别的驱动抢走），
    ///    DMA 流由调用方以 `&Stream` 传入并负责 `StreamClaim` 独占；
    /// 4. 平台层 `transfer_dma` 内部完成「启动 RX→TX→CSTART → 等完成 → 无条件收尾」，
    ///    超时/错误后流与 SPI 状态都会恢复，调用方可以继续用 `transfer_word`。
    pub fn transfer_dma(
        &mut self,
        tx: &[u8],
        rx: &mut [u8],
        tx_stream: &crate::platform::stm32h743::dma::Stream,
        rx_stream: &crate::platform::stm32h743::dma::Stream,
    ) -> Result<(), HalError> {
        if tx.len() != rx.len() || tx.is_empty() || tx.len() > u16::MAX as usize {
            return Err(HalError::Config);
        }
        if self.data_bits != 8 {
            return Err(HalError::Config);
        }
        if !crate::platform::stm32h743::cache::dma_accessible(tx.as_ptr() as usize, tx.len())
            || !crate::platform::stm32h743::cache::dma_accessible(rx.as_ptr() as usize, rx.len())
        {
            return Err(HalError::Config);
        }
        self.bus
            .transfer_dma(tx, rx, tx_stream, rx_stream)
            .map_err(map_spi_error)
    }

    /// **中断模式的全双工 SPI DMA**（M1-1）：与 [`Spi::transfer_dma`] 相同的参数校验与语义，
    /// 但完成等待用 RX 流的 TC 中断（平台层 `transfer_dma_irq`）。
    pub fn transfer_dma_irq(
        &mut self,
        tx: &[u8],
        rx: &mut [u8],
        tx_stream: &crate::platform::stm32h743::dma::Stream,
        rx_stream: &crate::platform::stm32h743::dma::Stream,
    ) -> Result<(), HalError> {
        if tx.len() != rx.len() || tx.is_empty() || tx.len() > u16::MAX as usize {
            return Err(HalError::Config);
        }
        if self.data_bits != 8 {
            return Err(HalError::Config);
        }
        if !crate::platform::stm32h743::cache::dma_accessible(tx.as_ptr() as usize, tx.len())
            || !crate::platform::stm32h743::cache::dma_accessible(rx.as_ptr() as usize, rx.len())
        {
            return Err(HalError::Config);
        }
        self.bus
            .transfer_dma_irq(tx, rx, tx_stream, rx_stream)
            .map_err(map_spi_error)
    }

    /// M1-1 故障注入（仅 `m1-selftest` 构建）：与 [`Spi::transfer_dma`] 相同，但用**指定**的    /// DMAMUX 请求号。传与 SPI 无关的请求号（如 `Request::Tim2Up`）即可让传输必然超时，
    /// 用来验证「超时 → 收尾 → 资源恢复 → 可继续用」这条路径。
    #[cfg(feature = "m1-selftest")]
    pub fn transfer_dma_injected(
        &mut self,
        tx: &[u8],
        rx: &mut [u8],
        tx_stream: &crate::platform::stm32h743::dma::Stream,
        rx_stream: &crate::platform::stm32h743::dma::Stream,
        tx_req: crate::platform::stm32h743::dma::Request,
        rx_req: crate::platform::stm32h743::dma::Request,
    ) -> Result<(), HalError> {
        if tx.len() != rx.len() || tx.is_empty() || tx.len() > u16::MAX as usize {
            return Err(HalError::Config);
        }
        if self.data_bits != 8 {
            return Err(HalError::Config);
        }
        self.bus
            .transfer_dma_with_requests(tx, rx, tx_stream, rx_stream, tx_req, rx_req)
            .map_err(map_spi_error)
    }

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
