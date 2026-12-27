//! STM32H743 定时器 DMA 句柄（P4）。
//!
//! # 请求号来源（不猜）
//!
//! 只暴露**已核对**的请求号常量：`platform::stm32h743::dma::Request::{Tim2Ch1, Tim2Up}`
//! （18 / 22，来源 `stm32h7xx_hal_dma.h` 的 `DMA_REQUEST_TIM2_*`，见 `dma.rs` 模块注释）。
//! TIM1/TIM8/TIM3-5 的请求号**本仓库没有 ST 官方依据**，因此**不提供**；调用方若需要，
//! 必须自行按 RM0433 DMAMUX 章节核对后扩展 `Request` 枚举，不得用猜的值。
//!
//! # 生命周期
//!
//! - 缓冲区以 `&[u32]` 借用传入 → 传输完成前调用方无法释放/改写（Rust 借用检查）。
//! - `StreamClaim` 保证一个 DMA 流不会被两个句柄同时占用。
//! - 完成 / 错误 / 超时：`wait_complete()`（内部有自旋上限）→ 映射为 `HalError::Timeout` /
//!   `HalError::Bus` / `HalError::Busy`；任何失败路径都会先 `disable()` 再返回。
//! - DTCM 中的缓冲区不可用于 DMA（`dma::in_dtcm` 检查后拒绝，返回 `HalError::Config`）。
//!
//! # 限制（如实）
//!
//! - 未在 H743 真机上跑过（`NOT VERIFIED`）：本轮探针不可用，只有编译通过。
//! - DTCM 判定按 `0x2000_0000..0x2002_0000`（仓库既有 `in_dtcm` 实现）。

use crate::hal::dma::StreamClaim;
use crate::hal::HalError;
use crate::platform::stm32h743::dma::{self, Controller, Request, Size, Stream};

/// 定时器 DMA 绑定句柄（占用一个 DMA 流）。
pub struct TimerDmaBinding {
    stream: Stream,
    _claim: StreamClaim,
    controller: Controller,
    index: u8,
}

impl TimerDmaBinding {
    /// 占用 `(controller, index)` 这个 DMA 流（重复占用 → `Err(HalError::Busy)`）。
    pub fn new(controller: Controller, index: u8) -> Result<Self, HalError> {
        let claim = StreamClaim::claim(controller.index(), index)?;
        let stream = Stream::new(controller, index)
            .map_err(|e| match e {
                dma::DmaError::Busy => HalError::Busy,
                dma::DmaError::Timeout => HalError::Timeout,
                dma::DmaError::Transfer(_) => HalError::Bus,
                dma::DmaError::Config => HalError::Config,
            })?;
        Ok(Self {
            stream,
            _claim: claim,
            controller,
            index,
        })
    }

    /// 控制器/流号（诊断）。
    pub fn location(&self) -> (Controller, u8) {
        (self.controller, self.index)
    }

    /// 把 `buf` 里的字按顺序写到 `periph_addr`（例：TIM2->CCR1 = `0x4000_0034`），
    /// 由 `request` 触发（例：`Request::Tim2Up` 更新事件）。
    ///
    /// 语义：`NDTR = buf.len()`、内存递增、外设地址固定、32 位宽。
    /// 返回 `Ok(())` 仅在传输完成标志置位后；失败时先关流再返回错误。
    pub fn write_words(
        &mut self,
        request: Request,
        periph_addr: u32,
        buf: &[u32],
    ) -> Result<(), HalError> {
        if buf.is_empty() || buf.len() > 0xFFFF {
            return Err(HalError::Config);
        }
        // DMA 访问不到 DTCM；宁可拒绝也不要静默传垃圾。
        if dma::in_dtcm(buf.as_ptr() as usize) {
            return Err(HalError::Config);
        }
        self.stream
            .start_periph(
                request,
                periph_addr,
                buf.as_ptr() as u32,
                buf.len() as u16,
                Size::Word,
                Size::Word,
                true,
            )
            .map_err(map_dma_err)?;
        let r = self.stream.wait_complete().map_err(map_dma_err);
        if r.is_err() {
            let _ = self.stream.disable();
        }
        r
    }
}

impl TimerDmaBinding {
    /// 剩余传输单元数（`NDTR` 读回；0 = 已传完）。诊断用。
    pub fn ndtr(&self) -> u32 {
        self.stream.ndtr()
    }
}

fn map_dma_err(e: dma::DmaError) -> HalError {
    match e {
        dma::DmaError::Config => HalError::Config,
        dma::DmaError::Busy => HalError::Busy,
        dma::DmaError::Timeout => HalError::Timeout,
        dma::DmaError::Transfer(_) => HalError::Bus,
    }
}
