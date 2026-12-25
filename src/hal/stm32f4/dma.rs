//! STM32F4 HAL 的 DMA 内存到内存拷贝（`DmaMem2Mem`）。

use super::ownership::*;
use crate::platform::stm32f4::dma;
use crate::hal::HalError;
use crate::hal::dma as hal_dma;
use crate::hal::reclaim::Tracked;

// ============================ DMA ============================

/// HAL DMA：把 `src` → `dst` 的 32 位字拷贝交给 DMA2 的 MEM2MEM 流。
///
/// `!Copy`/`!Clone`：一个句柄占用一个 stream（[`crate::hal::dma::StreamClaim`]），第二个
/// [`DmaMem2Mem::claim`] 同一 stream 返回 `Err(HalError::Config)`。
/// **只实现内存到内存阻塞拷贝**；外设方向 DMA 由 [`Spi::transfer_dma`] 与
/// [`Serial::write_dma`] 等提供（M2-04）。
#[derive(Debug)]
pub struct DmaMem2Mem {
    stream: dma::Stream,
    claim: hal_dma::StreamClaim,
    reclaim: Option<Tracked>,
}

impl DmaMem2Mem {
    /// 占用 DMA2 stream `index`（0..=7）。已被占用或索引非法 → `Err(HalError::Config)`。
    pub fn claim(index: u8) -> Result<Self, HalError> {
        let claim = hal_dma::StreamClaim::claim(hal_dma::CONTROLLER_DMA2, index)?;
        let stream = dma::Stream::new(dma::Controller::Dma2, index).ok_or(HalError::Config)?;
        let reclaim = track(
            pack([hal_dma::CONTROLLER_DMA2, index, 0, 0]),
            release_mem_dma,
        );
        Ok(Self {
            stream,
            claim,
            reclaim,
        })
    }
    /// 当前占用的 stream 号（诊断）。
    pub fn stream_index(&self) -> u8 {
        self.claim.stream()
    }
    /// 中止正在进行的传输（清 EN、等 EN=0、清标志）。阻塞拷贝本身不会返回中途状态；
    /// 本方法用于外设传输被 `close()`/回收时确保流停下。
    pub fn abort(&self) {
        self.stream.abort(1_000_000);
    }
    /// M3-3：中止并**报告是否真的停下**（`EN` 在上限内清零 + 标志已清 → `Ok`）。
    ///
    /// 回收/错误路径需要知道流是否真的停了（旧 `abort()` 静默失败）；
    /// 返回 `Err(HalError::Timeout)` 表示硬件没在自旋上限内停下，调用方应视为异常状态。
    pub fn abort_checked(&self) -> Result<(), HalError> {
        self.stream
            .abort_checked(1_000_000)
            .map_err(|_| HalError::Timeout)
    }
    /// M3-3：读回本流的 NDTR 与 CR（诊断，用于确认"传输结束后已禁用且计数归零"）。
    pub fn diagnostics(&self) -> (u32, u32) {
        (self.stream.cr(), self.stream.ndtr())
    }
    /// 显式关闭：中止流、清占用位与回收记录。`Drop` 只释放登记（保守语义）。
    pub fn close(self) -> Result<(), HalError> {
        let key = pack([
            hal_dma::CONTROLLER_DMA2,
            self.claim.stream(),
            0,
            0,
        ]);
        crate::kernel::port::critical(|| release_mem_dma(key));
        core::mem::forget(self);
        Ok(())
    }
}

impl crate::hal::dma::MemCopy for DmaMem2Mem {
    type Error = HalError;
    fn copy_words(&mut self, src: &[u32], dst: &mut [u32]) -> Result<(), Self::Error> {
        if src.len() != dst.len() || src.is_empty() {
            return Err(HalError::Config);
        }
        let s = src.as_ptr() as usize;
        let d = dst.as_mut_ptr() as usize;
        if dma::in_ccm(s) || dma::in_ccm(d) {
            // CCM 不能被 DMA 访问（RM0090 §2.1.10）。
            return Err(HalError::Config);
        }
        dma::mem_copy_words(&self.stream, s, d, src.len()).map_err(|e| match e {
            dma::DmaError::Config => HalError::Config,
            dma::DmaError::Timeout => HalError::Timeout,
            dma::DmaError::Transfer(_) => HalError::Bus,
        })
    }
}

impl crate::hal::reclaim::TrackedResource for DmaMem2Mem {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}
