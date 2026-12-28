//! Cortex-M7 Cache 控制与 DMA 一致性维护（Flight Readiness M1-1）。
//!
//! # 为什么需要
//!
//! STM32H743（Cortex-M7）的 D-Cache 默认**关闭**（复位后 `SCB.CCR.DC = 0`），因此「CPU 写缓冲区 →
//! DMA 读」天然一致。但一旦将来打开 D-Cache（性能优化），所有 DMA 缓冲区就必须在传输前后做
//! 维护（写回/失效），否则会出现「DMA 读到旧数据 / CPU 读到被 Cache 掩盖的新数据」这类**间歇性**
//! 数据错乱（实机上表现为偶发、随编译优化与执行时序变化，极难定位）。
//!
//! 本模块提供 M1-1 要求的统一入口：
//!
//! - [`cache_state`]：读回 I/D-Cache 使能状态（证据/断言用，不猜）；
//! - [`enable_icache_dcache`]：按 ARMv7-M 协议开启 I/D-Cache（带**全失效**前置步骤）；
//! - [`clean_range`] / [`invalidate_range`] / [`clean_invalidate_range`]：按地址维护（自动按
//!   `DCACHE_LINE_BYTES` 对齐、覆盖整个地址范围，不会漏掉首尾部分 Cache 行）；
//! - [`dma_sync_for_device`] / [`dma_sync_after_device`]：DMA 传输前后的一对语义化钩子。
//!
//! # 对齐规则（ARMv7-M，Cortex-M7）
//!
//! - 一条 D-Cache 行固定 **32 字节**（`DCACHE_LINE_BYTES`）。
//! - 按地址维护必须**整行**操作：本模块把 `addr` 向下对齐到行边界，把区间向上扩展到整行，
//!   因此**重叠的相邻行会被一并维护**（协议允许：失效重叠行可能丢弃同一条线上其他数据的脏
//!   内容，所以调用方仍需保证「同一个 32 字节行内不混放 DMA 缓冲区与需要保留的脏数据」）。
//! - DMA 缓冲区建议用 [`crate::hal::stm32h743::dma_buffer::DmaBuffer`]（32 字节对齐 + AXI SRAM）。
//!
//! # 当前本仓库的 Cache 状态（2026-12-27 实机读回）
//!
//! `platform::stm32h743::init_with()` **不**打开 D-Cache/I-Cache（保持复位默认关闭）。原因：
//! 1. RTT 日志缓冲由 CPU 写、调试器经 SWD 读——D-Cache 打开后每次打印都必须 clean，否则
//!    取证日志会读到陈旧内容（本项目大量依赖 RTT 证据）；
//! 2. 现有 DMA 使用点（Timer DMA、SPI DMA、存储驱动）都在 AXI SRAM，关闭 D-Cache 时
//!    CPU/DMA 一致性天然成立，风险最低。
//!
//! 因此本模块在**当前配置**下 `clean_*`/`invalidate_*` 全部是**快速返回的空操作**（依据
//! `SCB::dcache_enabled()` 实读），而 `enable_icache_dcache()` 留给需要性能时显式打开；
//! 自测断言 `m1.h743_cache_state` 会把「Cache 实际状态」作为证据打印出来，不靠假设。

use cortex_m::peripheral::SCB;

/// Cortex-M7 一条 D-Cache 行的大小（字节）。
///
/// 依据：ARMv7-M 架构 `CTR.DMINLINE` 在 Cortex-M7 上为 32 字节（2^5）。本仓库固定 32 而不是
/// 运行时读 `CTR`——因为 Cache 关闭时 `CTR` 仍可读，但固定的常量更易审计；`m1.h743_cache_state`
/// 会把真正的 `CTR` 值打印出来与常量交叉核对。
pub const DCACHE_LINE_BYTES: usize = 32;

/// 当前 I-Cache 是否使能（读 `SCB.CCR.IC`）。
pub fn icache_enabled() -> bool {
    SCB::icache_enabled()
}

/// 当前 D-Cache 是否使能（读 `SCB.CCR.DC`）。
pub fn dcache_enabled() -> bool {
    SCB::dcache_enabled()
}

/// 读回 (I-Cache, D-Cache) 使能状态（`(icache, dcache)`）。
pub fn cache_state() -> (bool, bool) {
    (icache_enabled(), dcache_enabled())
}

/// 开启 I-Cache 与 D-Cache（带协议要求的失效与屏障）。
///
/// 顺序（ARMv7-M）：先 `ICIALLU`（I-Cache 全失效）+ `DSB/ISB`，再置 `CCR.IC`；D-Cache 必须先
/// `DCISW` 全失效（避免脏行与后续数据不一致）再置 `CCR.DC`，最后 `DSB/ISB`。
/// `cortex-m` 的 `SCB::enable_dcache` 内部已含「读 CCSIDR 得 cache 大小并逐行失效」的逻辑。
///
/// **注意**：本函数不改变 RTT/其他外设的使用方式；打开 D-Cache 之后，所有 DMA 缓冲区必须走
/// [`dma_sync_for_device`] / [`dma_sync_after_device`]（或 `DmaBuffer` 的同名方法）。
pub fn enable_icache_dcache() {
    let mut cp = unsafe { cortex_m::Peripherals::steal() };
    let mut scb = cp.SCB;
    let mut cpuid = cp.CPUID;
    if !SCB::icache_enabled() {
        unsafe { scb.enable_icache() };
    }
    if !SCB::dcache_enabled() {
        scb.enable_dcache(&mut cpuid);
    }
}

/// 只开启 **I-Cache**（指令缓存），不动 D-Cache。
///
/// # 为什么不连带开 D-Cache
///
/// RT-02 的内核实时性优化只想要"取指不再每个字都吃 Flash 等待周期"。I-Cache 对 DMA 完全
/// 透明（DMA 只写 RAM，不写代码），因此可以**无条件**打开；D-Cache 则会引入 CPU↔DMA 一致性
/// 问题，必须配合 M1-1 的 clean/invalidate（或 MPU Non-Cacheable 区域）逐驱动处理 —— 那是
/// 另一条已经建立好的路线，不在本次取指优化里顺手打开。
///
/// 幂等；已开时只做一次 `DSB/ISB` 返回。QEMU/仿真上 `enable_icache` 也是无害的（只是置 CCR.IC）。
pub fn enable_icache_only() {
    let mut cp = unsafe { cortex_m::Peripherals::steal() };
    if !SCB::icache_enabled() {
        unsafe { cp.SCB.enable_icache() };
    }
    // SAFETY: 屏障指令无内存副作用；保证 CCR.IC 的写入对后续取指生效。
    unsafe { core::arch::asm!("dsb", "isb", options(nostack, preserves_flags)) };
}

/// 把整个 D-Cache 写回并失效（set/way 全扫）。
///
/// 用途：在「临时打开 D-Cache 的验证窗口」结束时把全部脏行写回 RAM，保证后续关闭后
/// 内存与缓存一致（见 `m1.h743_dcache_dma_consistency`）。
pub fn clean_invalidate_all() {
    let mut cp = unsafe { cortex_m::Peripherals::steal() };
    cp.SCB.clean_invalidate_dcache(&mut cp.CPUID);
}

/// 关闭 D-Cache 与 I-Cache（先把 D-Cache 写回失效），恢复到复位后的状态。
///
/// 只应在测试窗口结束时调用；产品线程一旦启用 Cache，不要中途关闭（会改变所有已测时序）。
pub fn disable_icache_dcache() {
    let mut cp = unsafe { cortex_m::Peripherals::steal() };
    cp.SCB.disable_dcache(&mut cp.CPUID);
    if SCB::icache_enabled() {
        unsafe { cp.SCB.disable_icache() };
    }
}

/// 把 `[addr, addr+len)` 向下/向上扩到整 Cache 行。
fn line_range(addr: usize, len: usize) -> (usize, usize) {
    if len == 0 {
        return (addr, 0);
    }
    let start = addr & !(DCACHE_LINE_BYTES - 1);
    let end = addr.saturating_add(len);
    let end = (end + (DCACHE_LINE_BYTES - 1)) & !(DCACHE_LINE_BYTES - 1);
    (start, end - start)
}

/// 写回（clean）`[addr, addr+len)` 所在的所有 Cache 行：让 DMA 能看到 CPU 刚写的数据。
///
/// D-Cache 关闭时是空操作（数据本来就在 SRAM 里）。
pub fn clean_range(addr: usize, len: usize) {
    if !dcache_enabled() {
        return;
    }
    let (start, size) = line_range(addr, len);
    if size == 0 {
        return;
    }
    let mut cp = unsafe { cortex_m::Peripherals::steal() };
    cp.SCB.clean_dcache_by_address(start, size);
}

/// 失效（invalidate）`[addr, addr+len)` 所在的所有 Cache 行：丢弃陈旧 Cache 行，让 CPU 之后
/// 读到 DMA 新写入的数据。
///
/// D-Cache 关闭时是空操作。
///
/// **安全**：失效会丢弃这些行里尚未写回的脏数据；调用方必须保证该范围在 DMA 期间没有
/// 未写回的 CPU 脏数据（即先 [`clean_range`] 再启动 DMA，或用 `DmaBuffer` 的成对钩子）。
pub fn invalidate_range(addr: usize, len: usize) {
    if !dcache_enabled() {
        return;
    }
    let (start, size) = line_range(addr, len);
    if size == 0 {
        return;
    }
    let mut cp = unsafe { cortex_m::Peripherals::steal() };
    // SAFETY: 见本函数文档的安全前提；这里只做架构规定的地址型失效。
    unsafe {
        cp.SCB.invalidate_dcache_by_address(start, size);
    }
}

/// 写回并失效（clean+invalidate）：DMA 传输前后都可用的保守操作。
pub fn clean_invalidate_range(addr: usize, len: usize) {
    if !dcache_enabled() {
        return;
    }
    let (start, size) = line_range(addr, len);
    if size == 0 {
        return;
    }
    let mut cp = unsafe { cortex_m::Peripherals::steal() };
    cp.SCB.clean_invalidate_dcache_by_address(start, size);
}

/// DMA **传输前**调用：把 CPU 写入缓冲区的内容刷出到 SRAM（DMA 才能读到）。
pub fn dma_sync_for_device(addr: usize, len: usize) {
    clean_range(addr, len);
}

/// DMA **传输后**调用：让 CPU 区丢弃陈旧 Cache 行，读到 DMA 写入的新数据。
pub fn dma_sync_after_device(addr: usize, len: usize) {
    invalidate_range(addr, len);
}

/// 地址区间是否落在 DMA1/DMA2（通用 DMA）**不可访问**的 TCM 里。
///
/// 依据：RM0433 §2.5「内存映射」——DTCM（0x2000_0000..0x2002_0000，128 KiB）与 ITCM
/// （0x0000_0000..0x0001_0000）只能被 CPU（通过 AXI/AHB 的 TCM 接口）访问，
/// **DMA1/DMA2 的 AHB 主机端口到不了 TCM**。AHB SRAM1/2、D2 SRAM3、AXI SRAM（0x2400_0000）
/// 均可被 DMA1/DMA2 访问。
pub fn dma_accessible(addr: usize, len: usize) -> bool {
    if len == 0 {
        return true;
    }
    let end = addr.saturating_add(len);
    let overlaps = |lo: usize, hi: usize| addr < hi && end > lo;
    // DTCM / ITCM 不可达。
    !(overlaps(0x2000_0000, 0x2002_0000) || overlaps(0x0000_0000, 0x0001_0000))
}

// ---- M1-1：把 DMA 缓冲区所在的段配成 MPU Non-Cacheable ----

/// 把 `[addr, addr+len)` 配成 MPU **Normal、不可缓存**区域（区域号
/// [`crate::arch::armv7m::mpu::DMA_NONCACHE_REGION`]），成功返回 `true`。
///
/// # 为什么这是 DMA 一致性的另一条路线
///
/// 路线 A（本模块 [`dma_sync_for_device`]/[`dma_sync_after_device`]）：每次传输前后做
/// 按地址 Cache 维护，适用于**必须走 Cache**的大块数据；
/// 路线 B（本函数）：把缓冲区所在段设为**不可缓存**，硬件保证 CPU/DMA 看到同一份数据，
/// 驱动完全不必维护——代价是这段内存的访问不享受 Cache 加速。DMA 缓冲区正是应该走 B 的。
///
/// # 约束（MPU 硬性要求）
///
/// - 区域大小必须是 2 的幂、`>= 4096`（本函数把小于 4 KiB 的请求提升到 4 KiB，避免
///   过度细化导致相邻数据被一起设为不可缓存）；
/// - `addr` 必须按该大小对齐 —— 因此调用方应当用 `#[repr(align(4096))]` 的静态缓冲区
///   （见 [`crate::hal::stm32h743::dma_buffer::DmaArena`]）。
///
/// 失败（未对齐/核无 MPU）返回 `false`，区域保持原样。
pub fn arm_non_cacheable(addr: usize, len: usize) -> bool {
    use crate::arch::armv7m::mpu;
    if len == 0 {
        return false;
    }
    let size = len.next_power_of_two().max(4096);
    // AP = 0b011（特权读/写），不可执行（XN）—— 数据区没有必要可执行。
    mpu::set_region(mpu::DMA_NONCACHE_REGION, addr, size, 0b011, false)
}

/// 读回 [`arm_non_cacheable`] 装上的区域的 `(基址, RASR)`（证据/断言用）。
pub fn non_cacheable_region() -> Option<(usize, u32)> {
    crate::arch::armv7m::mpu::region_attr(crate::arch::armv7m::mpu::DMA_NONCACHE_REGION)
}

/// 撤销 [`arm_non_cacheable`] 装上的区域。
pub fn clear_non_cacheable() -> bool {
    crate::arch::armv7m::mpu::clear_region(crate::arch::armv7m::mpu::DMA_NONCACHE_REGION)
}

/// 从 `RASR` 值解出「是否 Normal 且不可缓存」（`TEX=0b001, C=0, B=0`）。
///
/// 自测用它把「属性位真的对」写成断言，而不是只看 `ENABLE`。
pub fn rasr_is_normal_non_cacheable(rasr: u32) -> bool {
    const TEX: u32 = 0b111 << 19;
    const C: u32 = 1 << 17;
    const B: u32 = 1 << 16;
    (rasr & 1) != 0 && (rasr & TEX) == (0b001 << 19) && (rasr & (C | B)) == 0
}

