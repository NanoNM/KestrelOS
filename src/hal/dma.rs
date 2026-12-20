//! DMA 门面 trait（HAL 自研；`embedded-hal` 1.0 没有 DMA trait）。
//!
//! 只暴露平台无关的"内存到内存按字拷贝"这一最小子集：它足以证明 DMA 控制器被正确配置与轮询
//! （`m7.dma_mem2mem`、`hal.mock_traits`），也是外设方向 DMA（USART/SPI + DMA）将来要扩展的地方。
//! 缓冲必须在 DMA 可见的 SRAM（STM32F4 的 CCM 不可 DMA，见 `platform::stm32f4::dma::in_ccm`）。

/// 内存到内存的字拷贝（32 位）。
pub trait MemCopy {
    /// 错误类型。
    type Error;
    /// 把 `src` 的每个 `u32` 经 DMA 搬到 `dst` 对应位置；长度不一致返回错误。
    fn copy_words(&mut self, src: &[u32], dst: &mut [u32]) -> Result<(), Self::Error>;
}
