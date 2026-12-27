//! SEGGER RTT 上行通道（Real-Time Transfer）—— 独立的调试传输实现。
//!
//! # 为什么单独成模块、不放在平台文件里
//!
//! 平台层只保存**硬件事实与抽象信息**（时钟、引脚映射、用哪种控制台后端）。
//! RTT 是一套**协议实现**：RAM 里的控制块布局、环形缓冲的写入规则、与调试器
//! 共享 `RdOff/WrOff` 的并发约定 —— 这些不依赖任何平台细节（RTT 不需要配置
//! 外设寄存器，只需要一块 RAM 和一个约定好的符号名），所以放在顶层独立模块。
//! 换一个同样走 RTT 的芯片平台时，直接复用本模块即可。
//!
//! # 协议要点（与 SEGGER RTT 头文件一致的 32 位目标布局）
//!
//! ```text
//! offset 0  : acID[16] = "SEGGER RTT\0\0\0\0\0\0"
//! offset 16 : MaxNumUpBuffers   = 1   （只有上行：目标 → 调试器）
//! offset 20 : MaxNumDownBuffers = 0   （不接收下行，省去调试器写目标内存的复杂度）
//! offset 24 : aUp[0]   { sName, pBuffer, SizeOfBuffer, WrOff, RdOff, Flags }
//! offset 48 : aDown[0] { 全 0（未使用） }
//! ```
//!
//! 调试器（probe-rs attach / J-Link RTT Viewer）在 ELF 符号表里找 `_SEGGER_RTT`，
//! 轮询 `WrOff` 并更新 `RdOff`。目标侧只推进 `WrOff`；`RdOff` 由调试器写，
//! 所以每次都必须 volatile 读回，不能缓存。
//!
//! # 语义
//!
//! - 缓冲**满时丢弃**剩余字节（诊断输出不能阻塞实时任务，也不能反过来等调试器）；
//! - 写入期间短暂关中断（PRIMASK），避免多任务并发打印把环形缓冲写乱；
//! - 没有调试器连接时写入照常进行（只是没人读走，缓冲满后丢弃），不会卡住。

use core::cell::UnsafeCell;

/// 上行缓冲大小（字节）。调试器刷新越慢，能容忍的突发日志越长；代价只是 RAM。
///
/// 历史：8192 → 16384（M3-3）→ **32768**（2026-12-27，F407 缺结论行）。
/// 2026-12-27：F407 实机 selftest 的输出已涨到 ~15.5 KiB（107 条断言），
/// 加上 T39/T40 与汇总（~600 B）已逼近 16 KiB 环上限（16383）；加了阶段诊断后总量
/// 超过 16383，`write()` 会把**尾部整段丢弃** → 结论行永远到不了主机，现场表现正是
/// 「日志停在最后一条断言、无汇总、三次 attach 都取不到结论」。
/// 环容量必须留足余量，否则新增任何一条日志都可能重现「缺结论行」。
/// F4 上这块在 CCM（`link/stm32f4*/memory.x` 的 `.ccmram`，仅 CPU 与调试器可访问），
/// CCM 64 KiB 里除 32 KiB 缓冲外仍有 32 KiB 给 MSP。
pub const UP_BUFFER_SIZE: usize = 32_768;

/// 环形上行缓冲本体。
struct UpBuf(UnsafeCell<[u8; UP_BUFFER_SIZE]>);
// SAFETY: 只有 `write()` 会写它（写入时关中断保护）；调试器通过 SWD 读这块内存
// 并写控制块的 `RdOff`，不写缓冲本体。
unsafe impl Sync for UpBuf {}

// 在 SRAM 只有 128 KiB 的平台（STM32F407）上，把这块 8 KiB 环形缓冲放进 CCM RAM
// （`link/stm32f407/memory.x` 里的 `.ccmram` 段，NOLOAD、仅 CPU 与调试器可访问），
// 否则自测固件的 .bss 装不进 SRAM。其它平台保持默认（普通 .bss）。
#[cfg_attr(
    feature = "platform-stm32f4",
    unsafe(link_section = ".ccmram")
)]
static UP_BUFFER: UpBuf = UpBuf(UnsafeCell::new([0u8; UP_BUFFER_SIZE]));

/// 通道名（RTT 协议要求 NUL 结尾的 C 字符串，probe-rs 用它作为终端通道名）。
static UP_NAME: &[u8] = b"Terminal\0";

/// RTT 通道描述（`aUp[0]` / `aDown[0]`）。
#[repr(C)]
pub struct RttChannel {
    pub name: *const u8,
    pub buffer: *mut u8,
    pub size: u32,
    /// 目标写入位置（目标维护）。
    pub wr_off: u32,
    /// 调试器读取位置（调试器维护；目标只读）。
    pub rd_off: u32,
    /// 通道标志（0 = 阻塞模式标志位不置位；目标侧满则丢弃，见模块文档）。
    pub flags: u32,
}

/// RTT 控制块（`_SEGGER_RTT` 的布局）。
#[repr(C)]
pub struct RttControlBlock {
    pub id: [u8; 16],
    pub max_up: u32,
    pub max_down: u32,
    pub up: RttChannel,
    pub down: RttChannel,
}

/// 控制块包装，使其可安全地作为 `static` 放在共享内存里。
pub struct RttCb(UnsafeCell<RttControlBlock>);
// SAFETY: 按 RTT 协议约定访问：目标只写 `WrOff`（及缓冲），调试器只写 `RdOff`。
unsafe impl Sync for RttCb {}

/// RTT 控制块。符号名 `_SEGGER_RTT` 是调试器发现控制块的依据，**不能改**。
#[unsafe(no_mangle)]
pub static _SEGGER_RTT: RttCb = RttCb(UnsafeCell::new(RttControlBlock {
    id: *b"SEGGER RTT\0\0\0\0\0\0",
    max_up: 1,
    max_down: 0,
    up: RttChannel {
        name: UP_NAME.as_ptr(),
        buffer: UP_BUFFER.0.get() as *mut u8,
        size: UP_BUFFER_SIZE as u32,
        wr_off: 0,
        rd_off: 0,
        flags: 0,
    },
    down: RttChannel {
        name: core::ptr::null(),
        buffer: core::ptr::null_mut(),
        size: 0,
        wr_off: 0,
        rd_off: 0,
        flags: 0,
    },
}));

/// 向 RTT 上行缓冲写入一段字节；缓冲满时丢弃剩余字节（从不阻塞、从不等待）。
pub fn write(bytes: &[u8]) {
    // 关中断保护整个"读 RdOff → 拷贝 → 发布 WrOff"过程：
    // 否则两个任务同时打印会把同一段缓冲写花。临界区只覆盖内存拷贝（无打印、无等待）。
    cortex_m::interrupt::free(|_| {
        // SAFETY: `_SEGGER_RTT.0` 指向本模块的静态控制块；临界区内独占访问。
        let cb = unsafe { &mut *_SEGGER_RTT.0.get() };
        let up = &mut cb.up;
        let size = up.size as usize;
        // SAFETY: `up.buffer` 指向静态数组 `UP_BUFFER`，长度恰为 `size`；临界区内独占写。
        let buf = unsafe { core::slice::from_raw_parts_mut(up.buffer, size) };
        // RdOff 由调试器更新，必须 volatile 读；WrOff 自己维护。
        // SAFETY: 地址指向静态控制块里的有效字段。
        let rd = unsafe { core::ptr::read_volatile(&up.rd_off) } as usize % size;
        let mut wr = up.wr_off as usize % size;
        for &b in bytes {
            let next = (wr + 1) % size;
            if next == rd {
                break; // 满：丢弃剩余字节
            }
            buf[wr] = b;
            wr = next;
        }
        // 先让缓冲内容对调试器可见，再发布 WrOff（Release 语义 + DSB 屏障）。
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::Release);
        // SAFETY: 同上，写静态控制块的有效字段。
        unsafe { core::ptr::write_volatile(&mut up.wr_off, wr as u32) };
        cortex_m::asm::dsb();
        // M1-1：**D-Cache 开启时**，刚写入的缓冲内容与 `WrOff` 可能只在 Cache 里；调试器经
        // AHB 直接读 SRAM（不走 Cache），不刷出去就会出现「日志少了/卡住」。这里把上行缓冲
        // 与控制块写回 SRAM。D-Cache 关闭时 `clean_range` 是空操作（一次 `SCB::CCR` 读）。
        #[cfg(all(feature = "platform-stm32h743", feature = "arch-armv7m"))]
        {
            use core::mem::size_of;
            crate::platform::stm32h743::cache::clean_range(
                _SEGGER_RTT.0.get() as usize,
                size_of::<RttControlBlock>(),
            );
            crate::platform::stm32h743::cache::clean_range(up.buffer as usize, size);
        }
    });
}
