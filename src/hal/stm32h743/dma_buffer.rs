//! DMA 安全缓冲区（Flight Readiness M1-1 / M1-5）。
//!
//! # 规则（实机可审计）
//!
//! 1. **对齐**：`DmaBuffer` 的起始地址按 [`DMA_ALIGN`]（32 字节 = Cortex-M7 D-Cache 行大小）对齐。
//!    这样 `clean`/`invalidate` 的地址型维护不会误伤同一 Cache 行里的其它数据。
//! 2. **区域**：缓冲区是普通静态量，位于本仓库 `link/stm32h743/memory.x` 的 `RAM`
//!    （**AXI SRAM 0x2400_0000**），DMA1/DMA2 可访问；DTCM（0x2000_0000）不可达，本类型构造/
//!    使用时校验（[`DmaBuffer::is_dma_accessible`]）。
//! 3. **生命周期**：`DmaBuffer<N>` 是 `!Copy` 的静态量；传输期间必须保持独占借用
//!    （Rust 借用检查保证），传输结束后才可把 `&mut [u8]` 交回给 CPU。
//! 4. **一致性**：CPU 写 → DMA 读之前调 [`DmaBuffer::prepare_for_dma`]（clean）；
//!    DMA 写 → CPU 读之后调 [`DmaBuffer::finish_from_dma`]（invalidate）。
//!    当前 D-Cache **关闭**时两者都是空操作（见 `platform::stm32h743::cache`），
//!    但调用点必须成对保留——否则将来打开 D-Cache 会立刻出现间歇性数据错乱。

use crate::platform::stm32h743::cache;

/// DMA 缓冲区对齐（字节）。等于 Cortex-M7 的一条 D-Cache 行。
pub const DMA_ALIGN: usize = cache::DCACHE_LINE_BYTES;

/// 32 字节对齐的字节缓冲区。
///
/// **内部可变性的原因（实机发现）**：若直接用 `[u8; N]`，编译器会把
/// “全零的不可变 static”放进 **Flash（.rodata）**，DMA 写它就会写到 Flash（读不到回写、
/// 甚至触发总线错误）。用 `UnsafeCell` 承载字节后，静态实例必居 **.bss（AXI SRAM 0x2400_0000）**。
#[repr(align(32))]
pub struct DmaBuffer<const N: usize> {
    data: core::cell::UnsafeCell<[u8; N]>,
}

// SAFETY: DMA 缓冲区的共享边界由调用方保证（传输期间 CPU 不访问）。
unsafe impl<const N: usize> Sync for DmaBuffer<N> {}

impl<const N: usize> DmaBuffer<N> {
    /// 创建一个零填充的 DMA 缓冲区（建议放 `static`，不要放栈上：栈在任务栈里，
    /// 位置不保证对齐，也不便于 DMA 期间保持生命周期）。
    pub const fn new() -> Self {
        Self {
            data: core::cell::UnsafeCell::new([0u8; N]),
        }
    }

    /// 起始地址（必然 32 字节对齐）。
    pub fn as_ptr(&self) -> *const u8 {
        self.data.get() as *const u8
    }

    /// 可变起始地址。
    pub fn as_mut_ptr(&self) -> *mut u8 {
        self.data.get() as *mut u8
    }

    /// 只读视图（仅在不会与 DMA 并发修改时使用）。
    pub fn as_slice(&self) -> &[u8] {
        // SAFETY: 由调用方保证没有活跃的可变引用/DMA 写入。
        unsafe { &*self.data.get() }
    }

    /// 可变视图（调用方保证独占）。
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: 仅在 `&mut self` 期间取得，元素独占。
        unsafe { &mut *self.data.get() }
    }

    /// 长度。
    pub fn len(&self) -> usize {
        N
    }

    /// 是否为空。
    pub fn is_empty(&self) -> bool {
        N == 0
    }

    /// 是否 32 字节对齐（应当恒为真；自测会断言）。
    pub fn is_aligned(&self) -> bool {
        (self.as_ptr() as usize) % DMA_ALIGN == 0
    }

    /// 是否位于 DMA1/DMA2 可访问的区域（非 DTCM/ITCM）。
    pub fn is_dma_accessible(&self) -> bool {
        cache::dma_accessible(self.as_ptr() as usize, N)
    }

    /// DMA 传输**前**（CPU 写 → DMA 读）：把 CPU 写的内容刷到 SRAM。
    pub fn prepare_for_dma(&self) {
        cache::dma_sync_for_device(self.as_ptr() as usize, N);
    }

    /// DMA 传输**后**（DMA 写 → CPU 读）：让 CPU 丢掉陈旧 Cache 行。
    pub fn finish_from_dma(&mut self) {
        cache::dma_sync_after_device(self.as_ptr() as usize, N);
    }

    /// 填 0。
    pub fn clear(&mut self) {
        for b in self.as_mut_slice().iter_mut() {
            *b = 0;
        }
    }
}

impl<const N: usize> Default for DmaBuffer<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// M1-1：按 **4 KiB 对齐** 的 DMA 缓冲区，可整体配成 MPU Non-Cacheable（见
/// [`NonCacheableDmaBuffer::arm_non_cacheable`]）。
///
/// 与 [`DmaBuffer`] 的区别只有对齐：MPU 区域要求「基址按区域大小对齐」，所以想做
/// "不可缓存"的缓冲区必须以 4096 字节对齐（区域大小取 2 的幂且 ≥ 4 KiB）。
/// 建议只对**不需要 Cache 加速**的 DMA 缓冲区使用它；对需要 Cache 的数据仍用
/// `DmaBuffer` + 显式维护（`prepare_for_dma` / `finish_from_dma`）。
#[repr(align(4096))]
pub struct NonCacheableDmaBuffer<const N: usize> {
    data: core::cell::UnsafeCell<[u8; N]>,
}

// SAFETY: 同 `DmaBuffer`——共享边界由调用方保证。
unsafe impl<const N: usize> Sync for NonCacheableDmaBuffer<N> {}

impl<const N: usize> NonCacheableDmaBuffer<N> {
    /// 创建零填充缓冲区。
    pub const fn new() -> Self {
        Self {
            data: core::cell::UnsafeCell::new([0u8; N]),
        }
    }

    /// 起始地址（必然 4096 字节对齐）。
    pub fn as_ptr(&self) -> *const u8 {
        self.data.get() as *const u8
    }

    /// 可变起始地址。
    pub fn as_mut_ptr(&self) -> *mut u8 {
        self.data.get() as *mut u8
    }

    /// 可变视图（调用方保证独占）。
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: 仅在 `&mut self` 期间取得。
        unsafe { &mut *self.data.get() }
    }

    /// 只读视图。
    pub fn as_slice(&self) -> &[u8] {
        // SAFETY: 由调用方保证没有活跃的可变引用 / DMA 写入。
        unsafe { &*self.data.get() }
    }

    /// 是否按 4 KiB 对齐（MPU 区域对齐要求）。
    pub fn is_region_aligned(&self) -> bool {
        (self.as_ptr() as usize) & 0xFFF == 0
    }

    /// 把本缓冲区所在段配成 MPU Non-Cacheable（后续 CPU/DMA 不再需要 clean/invalidate）。
    /// 成功返回 `true`；未对齐/无 MPU 返回 `false`。
    pub fn arm_non_cacheable(&self) -> bool {
        cache::arm_non_cacheable(self.as_ptr() as usize, N)
    }

    /// 撤销不可缓存配置。
    pub fn clear_non_cacheable(&self) -> bool {
        cache::clear_non_cacheable()
    }
}

impl<const N: usize> Default for NonCacheableDmaBuffer<N> {
    fn default() -> Self {
        Self::new()
    }
}
