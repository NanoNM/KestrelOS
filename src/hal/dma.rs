//! DMA 门面 trait（HAL 自研；`embedded-hal` 1.0 没有 DMA trait）。
//!
//! 只暴露平台无关的"内存到内存按字拷贝"这一最小子集：它足以证明 DMA 控制器被正确配置与轮询
//! （`m7.dma_mem2mem`、`hal.mock_traits`），也是外设方向 DMA（USART/SPI + DMA）将来要扩展的地方。
//! 缓冲必须在 DMA 可见的 SRAM（STM32F4 的 CCM 不可 DMA，见 `platform::stm32f4::dma::in_ccm`）。

use core::sync::atomic::{AtomicU8, Ordering};

use super::HalError;

/// DMA 控制器标识（与平台适配器约定的编号：0 = DMA1，1 = DMA2）。
pub const CONTROLLER_DMA1: u8 = 0;
/// 见 [`CONTROLLER_DMA1`]。
pub const CONTROLLER_DMA2: u8 = 1;
/// 每个控制器的 stream 数量（STM32F4：0..=7）。
pub const STREAMS_PER_CONTROLLER: u8 = 8;

static CLAIMED: [AtomicU8; 2] = [AtomicU8::new(0), AtomicU8::new(0)];

/// 一个 DMA stream 的占用令牌（`!Copy`/`!Clone`；`Drop` 清位）。
///
/// 位图按（控制器, stream 0..=7）记录；同一 stream 第二次 `claim` 返回
/// `Err(HalError::Config)`。这是运行期防线；句柄本身（[`crate::hal::stm32f4::DmaMem2Mem`]）
/// 同时是 `!Copy` 的类型层防线。
#[derive(Debug)]
pub struct StreamClaim {
    controller: u8,
    stream: u8,
}

impl StreamClaim {
    /// 占用 `controller`（[`CONTROLLER_DMA1`]/[`CONTROLLER_DMA2`]）的 `stream`（0..=7）。
    pub fn claim(controller: u8, stream: u8) -> Result<StreamClaim, HalError> {
        let slot = CLAIMED.get(controller as usize).ok_or(HalError::Config)?;
        if stream >= STREAMS_PER_CONTROLLER {
            return Err(HalError::Config);
        }
        let mask = 1u8 << stream;
        let mut cur = slot.load(Ordering::Acquire);
        loop {
            if cur & mask != 0 {
                return Err(HalError::Config);
            }
            match slot.compare_exchange(cur, cur | mask, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return Ok(StreamClaim { controller, stream }),
                Err(observed) => cur = observed,
            }
        }
    }

    /// 被占用的控制器编号。
    pub fn controller(&self) -> u8 {
        self.controller
    }
    /// 被占用的 stream 号。
    pub fn stream(&self) -> u8 {
        self.stream
    }
}

impl StreamClaim {
    /// M2-09 回收路径专用：清掉 `(controller, stream)` 的占用位。`pub(crate)`，仅由回收释放函数调用。
    pub(crate) fn raw_release(controller: u8, stream: u8) {
        if stream < STREAMS_PER_CONTROLLER
            && let Some(slot) = CLAIMED.get(controller as usize)
        {
            slot.fetch_and(!(1u8 << stream), Ordering::AcqRel);
        }
    }
}

impl Drop for StreamClaim {
    fn drop(&mut self) {
        if let Some(slot) = CLAIMED.get(self.controller as usize) {
            slot.fetch_and(!(1u8 << self.stream), Ordering::AcqRel);
        }
    }
}

/// 该 DMA stream 当前是否被占用（诊断/自测断言用）。
pub fn is_claimed(controller: u8, stream: u8) -> bool {
    match CLAIMED.get(controller as usize) {
        Some(slot) if stream < STREAMS_PER_CONTROLLER => {
            slot.load(Ordering::Acquire) & (1u8 << stream) != 0
        }
        _ => false,
    }
}

/// 内存到内存的字拷贝（32 位）。
pub trait MemCopy {
    /// 错误类型。
    type Error;
    /// 把 `src` 的每个 `u32` 经 DMA 搬到 `dst` 对应位置；长度不一致返回错误。
    fn copy_words(&mut self, src: &[u32], dst: &mut [u32]) -> Result<(), Self::Error>;
}

/// 强制释放一个 DMA stream 的占用登记（M2-09 回收路径；`pub(crate)`，仅由 `hal::stm32f4` 释放函数调用）。
pub(crate) fn raw_release_stream(controller: u8, stream: u8) {
    StreamClaim::raw_release(controller, stream);
}
