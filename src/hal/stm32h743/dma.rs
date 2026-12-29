//! STM32H743 HAL 的 DMA（`DmaMem2Mem`：内存到内存字拷贝）与 stream 句柄。
//!
//! 2026-12-26 新增（H7 全层级完善阶段）。**未实机验证**。
//!
//! 底层是 `platform::stm32h743::dma`（DMA1/DMA2 stream + **DMAMUX1** 请求路由）。与 F4 的差异：
//! H7 的 `SxCR` **没有 `CHSEL`**，请求号由 DMAMUX1 的 `CCxCR.DMAREQ_ID` 给出；内存到内存用
//! 请求号 `0`（`DMA_REQUEST_MEM2MEM`）。
//!
//! # 能力与限制
//!
//! - 只有 `hal::dma::MemCopy`（32 位字、阻塞）。
//! - **没有**外设方向 DMA 的 HAL 门面：`platform::stm32h743::dma::Stream::start_periph` 存在，
//!   但 `Serial`/`Spi` 都**不**接 DMA（轮询实现），所以没有可用的外设 DMA 路径。
//! - **DTCM 不可达**：本仓库 `link/stm32h743/memory.x` 的主 RAM 在 DTCM（0x2000_0000），
//!   DMA1/DMA2 访问不到（RM0433 §2.5）。`copy_words` 会先检查并返回 `Err(Config)`。
//!   要真正跑起来必须把缓冲放到 AXI SRAM（0x2400_0000）；本仓库当前没有这样的段。

use crate::hal::dma as hal_dma;
use crate::hal::reclaim::Tracked;
use crate::hal::HalError;
use crate::platform::stm32h743::dma;

use super::ownership::{pack, release_mem_dma, track};

/// HAL 的 DMA 内存到内存拷贝句柄（占用一个 stream；`!Copy`）。
#[derive(Debug)]
pub struct DmaMem2Mem {
    stream: dma::Stream,
    claim: hal_dma::StreamClaim,
    reclaim: Option<Tracked>,
}

impl DmaMem2Mem {
    /// 占用 `ctrl` 的 `index`（0..=7）stream，并登记回收。
    pub fn claim(ctrl: dma::Controller, index: u8) -> Result<Self, HalError> {
        let ci = ctrl.index();
        let claim = hal_dma::StreamClaim::claim(ci, index)?;
        let stream = dma::Stream::new(ctrl, index).map_err(map_dma_error)?;
        let reclaim = track(pack([ci, index, 0, 0]), release_mem_dma);
        Ok(Self {
            stream,
            claim,
            reclaim,
        })
    }

    /// 默认用 DMA1 的 `index` stream（等价于 `claim(Controller::Dma1, index)`）。
    pub fn claim_index(index: u8) -> Result<Self, HalError> {
        Self::claim(dma::Controller::Dma1, index)
    }

    /// 控制器。
    pub fn controller(&self) -> dma::Controller {
        self.stream.controller()
    }

    /// stream 号（诊断）。
    pub fn stream_index(&self) -> u8 {
        self.claim.stream()
    }

    /// 读回 `(CR, NDTR)`（诊断）。
    pub fn diagnostics(&self) -> (u32, u32) {
        (self.stream.cr(), self.stream.ndtr())
    }

    /// 当前 DMAMUX 请求号（诊断）。
    pub fn request_id(&self) -> u8 {
        self.stream.request_id()
    }

    /// 中止正在进行的传输（关流并清标志）；`EN` 未在上限内清零 → `Err(Timeout)`。
    pub fn abort_checked(&self) -> Result<(), HalError> {
        self.stream
            .disable()
            .map_err(|_| HalError::Timeout)
            .map(|_| self.stream.clear_flags())
    }

    /// 显式关闭：关流、清标志、归还占用与回收记录。
    pub fn close(self) -> Result<(), HalError> {
        let _ = self.stream.disable();
        self.stream.clear_flags();
        let key = pack([self.stream.controller().index(), self.stream.index(), 0, 0]);
        crate::kernel::port::critical(|| release_mem_dma(key));
        core::mem::forget(self);
        Ok(())
    }
}

/// 平台 DMA 错误 → [`HalError`]。
fn map_dma_error(e: dma::DmaError) -> HalError {
    match e {
        dma::DmaError::Config => HalError::Config,
        dma::DmaError::Busy => HalError::Busy,
        dma::DmaError::Timeout => HalError::Timeout,
        dma::DmaError::Transfer(_) => HalError::Bus,
    }
}

impl crate::hal::dma::MemCopy for DmaMem2Mem {
    type Error = HalError;

    fn copy_words(&mut self, src: &[u32], dst: &mut [u32]) -> Result<(), Self::Error> {
        if src.len() != dst.len() || src.is_empty() {
            return Err(HalError::Config);
        }
        self.stream
            .mem_copy_words(src, dst)
            .map_err(map_dma_error)
    }
}

impl crate::hal::reclaim::TrackedResource for DmaMem2Mem {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}
