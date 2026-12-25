#![allow(unreachable_code)]

//! 调试控制台：把格式化文本送到当前平台的输出后端。
//!
//! # 为什么需要这一层
//!
//! 两个固件的输出手段完全不同：
//!
//! | 平台 | 后端（`platform::CONSOLE`） | 机制 | 实现位置 |
//! | --- | --- | --- | --- |
//! | QEMU `mps2-an386` | `ConsoleBackend::Semihosting` | `BKPT #0xAB` + `SYS_WRITE0` | 本文件 |
//! | QEMU `virt` (RISC-V) | `ConsoleBackend::Uart` | 轮询 `LSR.THRE`，写 `THR` | `arch::riscv32::console` |
//! | STM32H743 实机 | `ConsoleBackend::Rtt` | SEGGER RTT 上行环形缓冲（SWD 读 RAM） | [`crate::rtt`] |
//! | STM32F407 实机 | `ConsoleBackend::Rtt` | SEGGER RTT 上行环形缓冲（SWD 读 RAM） | [`crate::rtt`] |
//!
//! 平台层**只声明**"这个平台用哪种后端"（`platform::CONSOLE` 是个抽象枚举），
//! 协议实现各自独立：RTT 不在平台文件里，UART 在架构端口里。所以"平台只存储
//! 抽象层"这条规则对本文件也成立 —— 这里只有分发与格式化缓冲。
//!
//! 内核、自测套件、演示任务都不应该知道这件事，否则"同一套代码跑两个 ISA"就
//! 无从谈起。因此所有输出走 [`_print`]/[`_println`]，后端在编译期单选。
//!
//! # 为什么不分配内存
//!
//! `no_std` 且无堆。格式化的中间结果放进一块 **256 字节**的栈上缓冲，整行写完
//! 或缓冲满时一次性刷给后端。这意味着：
//!
//! - 单行输出超过 256 字节时会被自动切成多块（不会截断，只是多几次后端调用）；
//! - 缓冲在对端写阻塞时占用 256 字节栈 —— 任务栈默认 2 KiB，可接受；
//! - 中断里**不要**打印（会把一次 ms 级中断拖到几十微秒以上，直接破坏实时性）。
//!
//! # 语义边界
//!
//! 这里的输出是**开发期诊断**，不是产品级日志：没有时间戳、没有级别过滤、
//! 没有背压。产品级日志见 `kernel::ipc` 的有界异步队列 + 日志服务任务；
//! 本层只服务于启动自检与自测套件。

use core::fmt::{self, Write};

// ---------------------------------------------------------------------------
// ARCH-PORT-001 S1（P-18）：**控制台后端的唯一事实源是 `platform::CONSOLE`**。
//
// 下面每个 `backend_write` 分支都带一条编译期断言：分发的 `cfg` 必须与平台声明的后端一致，
// 否则**编译失败**（而不是"平台说 RTT、实际走了半主机"这类静默不一致）。
// ---------------------------------------------------------------------------

#[cfg(all(
    feature = "arch-armv7m",
    not(any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405"))
))]
const _: () = assert!(matches!(
    crate::platform::CONSOLE,
    crate::platform::ConsoleBackend::Semihosting
));

#[cfg(any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405"))]
const _: () = assert!(matches!(
    crate::platform::CONSOLE,
    crate::platform::ConsoleBackend::Rtt
));

#[cfg(feature = "arch-riscv32")]
const _: () = assert!(matches!(
    crate::platform::CONSOLE,
    crate::platform::ConsoleBackend::Uart
));

/// 后端写入：把一段 UTF-8 文本送到当前平台声明的控制台后端。
///
/// 分发按 `platform::CONSOLE`（平台保存的抽象选择）在**编译期**完成：每个分支都
/// 有 `cfg` 约束，实际只会留下一份实现，不产生运行时分支。
fn backend_write(s: &str) {
    // ---- ARM 半主机（QEMU mps2-an386）----
    #[cfg(all(
        feature = "arch-armv7m",
        not(any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405"))
    ))]
    semihosting_write(s);

    // ---- SEGGER RTT（STM32H743 / STM32F407）：协议实现在独立的 `crate::rtt` ----
    #[cfg(any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405"))]
    crate::rtt::write(s.as_bytes());

    // ---- 16550 UART（QEMU virt / RISC-V）：实现在架构端口 ----
    #[cfg(feature = "arch-riscv32")]
    for &byte in s.as_bytes() {
        crate::arch::riscv32::console::write_byte(byte);
    }
}

/// ARM 半主机后端：把文本切成 NUL 结尾的块后调用 `SYS_WRITE0`（0x04）。
#[cfg(all(
    feature = "arch-armv7m",
    not(any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405"))
))]
fn semihosting_write(s: &str) {
    // ARM 半主机 `SYS_WRITE0`（0x04）要求**以 NUL 结尾**的字符串，且长度不限。
    // 为避免每次调用都分配/复制大段内存，把文本切块，每块放进一个 128 字节的
    // 栈缓冲并补 NUL —— 这与 `hprintln!` 的行为一致，但对超长行更有界。
    let bytes = s.as_bytes();
    let mut chunk = [0u8; 128];
    let mut i = 0;
    while i < bytes.len() {
        let n = core::cmp::min(128 - 1, bytes.len() - i);
        chunk[..n].copy_from_slice(&bytes[i..i + n]);
        chunk[n] = 0;
        // SAFETY: 只读一块有效的、以 NUL 结尾的栈缓冲；半主机调用是同步的，
        // 返回时 QEMU 已完成读取。调用前提（`-semihosting-config enable=on`）
        // 由平台的启动脚本保证。
        unsafe {
            cortex_m::asm::semihosting_syscall(0x04, chunk.as_ptr() as u32);
        }
        i += n;
    }
}

/// 缓冲写入器：把 `core::fmt` 的输出攒成一段段 UTF-8，再交给后端。
struct Console {
    buf: [u8; 256],
    len: usize,
}

impl Console {
    const fn new() -> Self {
        Self {
            buf: [0; 256],
            len: 0,
        }
    }

    /// 刷出缓冲。后端调用可能很慢（半主机陷入 QEMU），所以只在这里调用。
    fn flush(&mut self) {
        if self.len == 0 {
            return;
        }
        // SAFETY: `buf[..len]` 全部来自 `write_str`，必然是合法 UTF-8 —— 但为了
        // 不让一个坏的分片把控制台打乱，这里按 `from_utf8` 检查一次，失败时降级
        // 为丢弃（诊断层不应因为诊断文本坏了而 panic）。
        if let Ok(s) = core::str::from_utf8(&self.buf[..self.len]) {
            backend_write(s);
        }
        self.len = 0;
    }
}

impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for &byte in s.as_bytes() {
            if self.len == self.buf.len() {
                self.flush();
            }
            self.buf[self.len] = byte;
            self.len += 1;
        }
        Ok(())
    }
}

/// 格式化输出（不自动换行）。
pub fn _print(args: fmt::Arguments<'_>) {
    let mut c = Console::new();
    // 忽略 `fmt::Error`：写控制台失败（例如未开半主机）不应变成 panic，
    // 否则连"为什么没有输出"都看不到。
    let _ = c.write_fmt(args);
    c.flush();
}

/// 格式化输出并追加一个换行。
pub fn _println(args: fmt::Arguments<'_>) {
    let mut c = Console::new();
    let _ = c.write_fmt(args);
    let _ = c.write_str("\n");
    c.flush();
}

/// 停机：关中断后原地自旋。
///
/// 为什么不是 `loop {}` 了事：关中断能让"停机"这件事可预期（不再被中断打断），
/// 真板子上也更省电（Cortex-M 上用 `wfi`）。
///
/// ARM 端口上有调试器（`DHCSR.C_DEBUGEN=1`）时改用纯忙等：2026-12-20 在 F407 上实测，
/// `cpsid i + wfi` 睡下去后 `probe-rs attach` 会拿不到目标（DAP `WAIT` 响应），FAIL-FAST 的
/// 诊断只能靠"事先已经在流式抓 RTT"才看得到；有调试器时忙等让 SWD 一直可读、可重烧。
pub fn halt() -> ! {
    #[cfg(feature = "arch-armv7m")]
    {
        let debugged = crate::arch::armv7m::cpu::debugger_attached();
        loop {
            // SAFETY: 纯 CPU 指令，无内存副作用。
            unsafe {
                if debugged {
                    core::arch::asm!("cpsid i", "nop", options(nomem, nostack));
                } else {
                    core::arch::asm!("cpsid i", "wfi", options(nomem, nostack));
                }
            }
        }
    }
    #[cfg(feature = "arch-riscv32")]
    loop {
        // SAFETY: 关闭本 hart 的中断后 `wfi`；不涉及内存。
        unsafe {
            core::arch::asm!("csrci mstatus, 8", "wfi", options(nomem, nostack));
        }
    }
    #[cfg(not(any(feature = "arch-armv7m", feature = "arch-riscv32")))]
    loop {
        core::hint::spin_loop();
    }
}

/// 结束模拟运行（自测完成时使用）。
///
/// # 两种平台的不同出口
///
/// - ARM 半主机：`SYS_EXIT`（0x18），参数 0x20026 = `ADP_Stopped_ApplicationExit`
///   表示"应用正常结束"，QEMU 随之退出，**退出码即 `code`**。这是让 CI 能直接
///   用退出码判断自测通过与否的关键。
/// - RISC-V QEMU `virt`：syscon 的 test-finisher 寄存器，写 0x5555 表示成功
///   （0x3333 表示失败，0x10000 表示 "exit" 并回落到 0）。
pub fn exit(code: u32) -> ! {
    // 真实芯片（STM32H743 / STM32F407）：没有半主机/没有 QEMU 退出设备。固件不"退出"，
    // 直接停机；退出码对硬件无意义（保留参数以维持端口契约）。
    #[cfg(any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405"))]
    {
        let _ = code;
        halt()
    }
    #[cfg(all(
        feature = "arch-armv7m",
        not(any(feature = "platform-stm32h743", feature = "platform-stm32f407", feature = "platform-stm32f405"))
    ))]
    {
        // 半主机 SYS_EXIT 的 32 位 ABI：r0 = 调用号，r1 = 原因码。
        //
        // KI-025（2026-12-18 第三轮发现并修复）：旧实现无视 `code`，永远传
        // `ADP_Stopped_ApplicationExit`（0x20026）。QEMU 把 0x20026 映射为**退出码 0**，
        // 于是"自测失败"的固件也让 QEMU 以 0 结束，`run.sh` 打印 `OK: 自测通过`、
        // 退出码 0 —— 验证链路会把红灯报成绿灯（变异测试时暴露）。
        //
        // 修复：`code == 0` 仍用 `ADP_Stopped_ApplicationExit`（退出码 0）；
        // 非零用 `ADP_Stopped_RunTimeErrorUnknown`（0x20023），QEMU 映射为退出码 1。
        // 调用方（run.sh）据此把失败传播为脚本的非零退出。
        let reason: u32 = if code == 0 { 0x20026 } else { 0x20023 };
        // SAFETY: 半主机调用；调用后不再返回，QEMU 终止客户机。
        unsafe {
            cortex_m::asm::semihosting_syscall(0x18, reason);
        }
    }
    #[cfg(feature = "arch-riscv32")]
    {
        // SAFETY: `0x0010_0000` 是 QEMU virt 的 syscon 设备（见平台文档）。
        unsafe {
            (0x0010_0000 as *mut u32).write_volatile(if code == 0 { 0x5555 } else { 0x3333 });
        }
    }
    halt()
}
