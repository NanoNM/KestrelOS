//! QEMU `virt`（RISC-V）的调试控制台后端：16550 UART0。
//!
//! # 为什么在架构层而不是平台层
//!
//! `src/console.rs` 在 `arch-riscv32` 下直接调用
//! [`crate::arch::riscv32::console::write_byte`]，也就是说这个函数是**端口契约**
//! 的一部分（与 Cortex-M 的半主机调用同级）。它之所以放在 `arch` 而不是
//! `platform`，是因为契约的落点必须由端口提供。
//!
//! # 分层说明：为什么 UART 地址常量在本模块而不是 `platform`
//!
//! "16550 的 THR/LSR 偏移"是**器件**事实，"UART0 在 `0x1000_0000`"是 **QEMU virt**
//! 事实。严格分层的话后者该放 `platform`。但依赖方向是 `platform → arch`，
//! 若本模块反过来引用 `platform` 的常量就形成了环。本端口是一对一的
//! "RV32IMAC / QEMU virt"端口（不是可换板子的通用 RISC-V 端口），因此把这两个
//! 地址作为[本模块的公开常量](UART0_BASE)声明，`platform::qemu_virt_riscv32`
//! 再 `pub use` 它们对外说明"这台机器的串口在哪"。将来要支持第二块 RISC-V 板子
//! 时，正确做法是由平台在启动早期调用 `console::init(base)` 注入基址，而不是
//! 让 arch 读取 platform。
//!
//! # 为什么必须轮询 `LSR.THRE` 才能写 `THR`
//!
//! 16550 的发送保持寄存器（THR）只有一个字节的深度。若上一字节还没被移位
//! 寄存器取走就再写，新字节会**覆盖**旧字节 —— 输出表现为丢字（日志变成
//! 半截、UTF-8 被切成乱码）。发送保持寄存器空标志 `LSR` bit5（THRE）为 1
//! 表示可以写入下一字节。这是本项目**唯一**的阻塞等待点：等的是 UART 的发送
//! 队列，不是任何内核锁，因此不会造成优先级反转；但它确实是"慢设备"，
//! 所以演示固件把打印交给最低优先级非空闲任务（`logger`）异步消费。
//!
//! 严格地说 16550 还有 `LSR.TEMT`（bit6，发送器完全空）表示最后一个字节也已
//! 移出。对 QEMU 的模拟 UART 两者行为一致；轮询 THRE 已足以避免覆盖，并且在
//! 真实 16550 上也完全正确（THRE=1 意味着 THR 可写）。
//!
//! # 为什么没有中断/DMA 路径
//!
//! 当前控制台只服务开发期诊断（启动自检、自测结论、演示日志）。轮询足够、
//! 并且行为完全确定 —— 不需要 PLIC 配置、不需要 ISR、不需要环形缓冲。
//! 把控制台做成中断驱动属于"驱动层"工作，与本端口的验收目标（同一份内核与
//! 自测套件在第二个 ISA 上得到同样结论）无关。
//!
//! # 已知限制
//!
//! - 没有做 UART 初始化（波特率、FIFO、线路控制）。QEMU virt 的 16550 复位后
//!   即可直接写 THR，`-nographic` 把它接到宿主的标准输入输出。真实板子上
//!   必须先配波特率分频与线路控制寄存器；
//! - 不做输入：没有接收路径，也没有接收中断。
//!
//! # 地址事实（来源）
//!
//! QEMU `hw/riscv/virt.c` 里 UART0 位于 `0x1000_0000`，映射的是一颗
//! `serial` 16550A，寄存器间距 1 字节：
//!
//! ```text
//! 0x1000_0000  RBR/THR（读=接收，写=发送）
//! 0x1000_0005  LSR（线路状态）
//! ```

/// QEMU virt 的 UART0 基址（`hw/riscv/virt.c` 的 `VIRT_UART0`）。
///
/// 仅对 QEMU `virt` 机型成立；真实 RISC-V 板子的串口地址来自 SoC 手册/设备树。
pub const UART0_BASE: usize = 0x1000_0000;

/// 16550 的发送保持寄存器（THR，只写）偏移：基址 + 0。
pub const UART_THR: usize = 0;

/// 16550 的线路状态寄存器（LSR，只读）偏移：基址 + 5。
pub const UART_LSR: usize = 5;

/// `LSR` 的"发送保持寄存器空"位（bit5）。
const LSR_THRE: u8 = 0x20;

/// 把一字节写到 UART0 的发送保持寄存器（阻塞到硬件可接收为止）。
///
/// 逐字节而不是整串：调用方（`console.rs`）已经用 256 字节缓冲把格式化的
/// 输出攒成一段段文本，这里只做"把字节送出去"这一件最机械的事。
pub fn write_byte(b: u8) {
    // SAFETY: 这两个地址是 QEMU virt 上 UART0 的寄存器（平台文档里有出处）。
    // 轮询等待 THRE 后写 THR，是 16550 的标准轮询发送序列。
    unsafe {
        while !lsr_thre() {
            core::hint::spin_loop();
        }
        ((UART0_BASE + UART_THR) as *mut u8).write_volatile(b);
    }
}

/// 读 `LSR` 并判断 THRE 是否为 1。
#[inline]
fn lsr_thre() -> bool {
    // SAFETY: 见 `write_byte`。读 LSR 无副作用（读 LSR 不会清任何标志；
    // 16550 的清标志方式是读 LSR 之后读数据寄存器，这里两者都不做）。
    unsafe { (((UART0_BASE + UART_LSR) as *const u8).read_volatile() & LSR_THRE) != 0 }
}
