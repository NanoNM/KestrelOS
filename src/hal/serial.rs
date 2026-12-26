//! 串口**字节流接口**（Task 3：已移除自建的 `Read`/`Write` trait，改用 `embedded-io`）。
//!
//! # 接口归属
//!
//! | 层 | 接口 | 位置 |
//! | --- | --- | --- |
//! | 应用/驱动用的字节流 | `embedded_io::Read` / `Write` / `ReadReady` / `WriteReady` | 平台适配器实现（[`super::stm32f4::Serial`]、[`super::mock::MockUart`]） |
//! | 错误类型 | `crate::hal::HalError`（实现 `embedded_io::Error`） | [`super::HalError`] |
//! | 本模块保留 | [`RingBuffer`]（ISR→任务的 SPSC 环）、[`SerialPort`]（平台内部收发原语）、[`IoState`]（每实例中断状态）、[`SerialFault`]（错误分类） | 本文件 |
//!
//! 自研的 `serial::Read`/`serial::Write`/`serial::Error`/`serial::ErrorType` **已删除**：
//! 任何需要"读一段字节/写一段字节"的代码都用 `embedded_io` 的标准 trait，
//! 这样第三方驱动（`embedded-sdmmc`、`embedded-io` 生态、`defmt` 输出等）可以与本 HAL 直接对接。
//!
//! # 等待语义（如实，M3-3 起一直保持）
//!
//! `embedded_io::Read::read` 在这里是**有界自旋**：先在 `spin_limit` 次轮询内等第一个字节，
//! 拿不到返回 [`crate::hal::HalError::Timeout`]（`ErrorKind::TimedOut`）；有数据时把当前已就绪的
//! 字节一次取走，返回实际字节数。**它不是任务阻塞**，不会让出 CPU。真正让出 CPU 的任务级等待见
//! [`crate::hal::block`]（`WaitMode::Block`）与平台实现的 `Serial::read_block`/`tx_flush_block`。
//!
//! 因此 `read` 返回 `Ok(0)` 的语义是"对端此刻没有数据（且未超时前的缓冲已空）"，
//! 与 `embedded-io` 文档里"阻塞式 read 直到至少 1 字节或 EOF"的**契约不同**：
//! 调用方应先查 [`embedded_io::ReadReady::read_ready`]（已实现），再决定是否调用 `read`。
//! 这条差异写进了 `docs/architecture/storage-design.md` §3.2 与 `docs/hal-landscape-chibios-freertos.md`。

/// 串口错误类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// 其它错误。
    Other,
    /// 超时（读等待超过自旋上限）。
    Timeout,
    /// 帧错误（FE）。
    Framing,
    /// 噪声（NE）。
    Noise,
    /// 溢出（ORE）。
    Overrun,
    /// 校验错误（PE）。
    Parity,
}

impl core::fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let s = match self {
            ErrorKind::Other => "other",
            ErrorKind::Timeout => "timeout",
            ErrorKind::Framing => "framing",
            ErrorKind::Noise => "noise",
            ErrorKind::Overrun => "overrun",
            ErrorKind::Parity => "parity",
        };
        f.write_str(s)
    }
}

/// 串口错误类别（仅作诊断分类；对外错误类型是 [`crate::hal::HalError`]，
/// 它实现 `embedded_io::Error`，见模块文档）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SerialFault {
    /// 超时（读等待超过自旋上限）。
    Timeout,
    /// 帧错误（FE）。
    Framing,
    /// 噪声（NE）。
    Noise,
    /// 溢出（ORE）。
    Overrun,
    /// 校验错误（PE）。
    Parity,
}

impl SerialFault {
    /// 转成 `embedded-io` 的错误类别。
    pub fn to_io_kind(self) -> embedded_io::ErrorKind {
        match self {
            SerialFault::Timeout => embedded_io::ErrorKind::TimedOut,
            SerialFault::Framing | SerialFault::Noise | SerialFault::Parity => {
                embedded_io::ErrorKind::InvalidData
            }
            SerialFault::Overrun => embedded_io::ErrorKind::Other,
        }
    }
}

// ---------------------------------------------------------------------------
// M2-03：有界 SPSC 环形缓冲（中断生产者 → 任务消费者）
// ---------------------------------------------------------------------------

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, Ordering};

/// 固定容量的单生产者/单消费者字节环。
///
/// # 用途
///
/// 中断驱动的串口接收：**只有**外设 ISR 调 [`RingBuffer::push`]（生产者），**只有**持有
/// 对应 `Serial` 句柄的任务调 [`RingBuffer::pop`]/[`RingBuffer::clear`]（消费者）。容量
/// `N` 个字节，不需要一个空位（用 `len` 独立计数）——因此 `N` 可以完全是 2 的幂。
///
/// # 并发不变量（`unsafe impl Sync` 的依据）
///
/// - `head` 只由生产者写（`push`），`tail` 只由消费者写（`pop`/`clear`）；两者都是单调递增
///   的 `u32` 计数（自然回绕用 `wrapping_sub`），不是取模下标。
/// - `buf[i % N]` 的写入发生在生产者发布新 `head` 之前（`Release`），消费者在读到新 `head`
///   之后（`Acquire`）才读该槽；消费者读完并推进 `tail`（`Release`）之后生产者也才复用它
///   （`Acquire`）。因此任一槽位不会同时被读写。
/// - 满时 `push` 丢弃**新**字节并递增 `overflow`（不覆盖已有数据）；ISR 内永不阻塞。
/// - `clear()` 只能在确认没有并发 `push` 时调用（持有 `Serial` 且其接收中断已关闭）。
/// - 单核假设；SMP 下需跨核内存序审查（本阶段不实现 SMP）。
pub struct RingBuffer<const N: usize> {
    buf: UnsafeCell<[u8; N]>,
    head: AtomicU32,
    tail: AtomicU32,
    overflow: AtomicU32,
}

// SAFETY: 见类型文档的 SPSC 不变量：head 由生产者独占写、tail 由消费者独占写，
// 槽位访问由 Release/Acquire 配对保护；`buf` 的不同槽位不会被并发地一写一读。
unsafe impl<const N: usize> Sync for RingBuffer<N> {}

impl<const N: usize> RingBuffer<N> {
    /// 新建空环（`const`，可直接用于 `static`）。
    pub const fn new() -> Self {
        Self {
            buf: UnsafeCell::new([0u8; N]),
            head: AtomicU32::new(0),
            tail: AtomicU32::new(0),
            overflow: AtomicU32::new(0),
        }
    }

    /// 容量（字节）。
    pub const fn capacity(&self) -> usize {
        N
    }

    /// 当前可读字节数。
    pub fn len(&self) -> usize {
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Acquire);
        head.wrapping_sub(tail) as usize
    }

    /// 是否为空。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 是否已满。
    pub fn is_full(&self) -> bool {
        self.len() >= N
    }

    /// 生产一个字节（ISR 侧）。成功 `true`；已满则返回 `false` 并累加溢出计数（不覆盖旧数据）。
    pub fn push(&self, byte: u8) -> bool {
        if N == 0 {
            self.overflow.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if (head.wrapping_sub(tail) as usize) >= N {
            self.overflow.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        // SAFETY: 该槽位当前为空（head-tail < N）；只有生产者写它。
        unsafe {
            (*self.buf.get())[head as usize % N] = byte;
        }
        self.head.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    /// 消费一个字节（任务侧）。空则 `None`。
    pub fn pop(&self) -> Option<u8> {
        if N == 0 {
            return None;
        }
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        // SAFETY: 该槽位已由生产者写入并发布（head > tail）；只有消费者读它。
        let byte = unsafe { (*self.buf.get())[tail as usize % N] };
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        Some(byte)
    }

    /// 清空（仅消费者、且确认生产者不会并发 `push` 时调用）。
    pub fn clear(&self) {
        let head = self.head.load(Ordering::Acquire);
        self.tail.store(head, Ordering::Release);
    }

    /// 因已满而丢弃的字节数（累计，诊断/自测）。
    pub fn overflow_count(&self) -> u32 {
        self.overflow.load(Ordering::Relaxed)
    }
}

impl<const N: usize> Default for RingBuffer<N> {
    fn default() -> Self {
        Self::new()
    }
}


// ---------------------------------------------------------------------------
// 中断模式串口的**通用状态机**（F4/H743 共用；芯片只实现 `SerialPort`）
// ---------------------------------------------------------------------------

/// 中断模式串口的芯片侧原语（适配器实现它，[`IoState`] 用它）。
pub trait SerialPort {
    /// ISR 里取一次 RX 事件：`(读到的字节, 错误位或)`。
    fn irq_rx(&self) -> (Option<u8>, u32);
    /// TXE 是否就绪（可以写下一个字节）。
    fn irq_tx_ready(&self) -> bool;
    /// ISR 里写一个字节到发送寄存器。
    fn irq_write_tx(&self, byte: u8);
    /// 开关接收 / 发送空中断源。
    fn irq_set_enables(&self, rx: bool, tx: bool);
}

/// "RX 环可能非空"的事件位（配合 [`IoState::rx_events`]）。
pub const RX_EVENT_BIT: u32 = 1 << 0;

/// 中断模式串口的每实例状态：RX/TX 环 + 错误位 + 标志 + 事件。
///
/// 芯片适配器只需把它声明成一个 `static`（`N` = 实例个数），ISR 里调
/// [`IoState::service_irq`]，其余逻辑（入环/出环/通知事件）全是共用的。
pub struct IoState<const N: usize, const RX: usize, const TX: usize> {
    /// 每实例接收环（ISR 写、任务读）。
    pub rx_rings: [RingBuffer<RX>; N],
    /// 每实例异步发送环（任务写、ISR 读）。
    pub tx_rings: [RingBuffer<TX>; N],
    /// 每实例累计的接收错误位（PE/FE/NE/ORE）。
    pub rx_errors: [core::sync::atomic::AtomicU32; N],
    /// 每实例"发送中"标志（环非空且 TXE 中断已开）。
    pub tx_active: [core::sync::atomic::AtomicBool; N],
    /// 每实例"RX 中断已开"标志。
    pub rx_irq_on: [core::sync::atomic::AtomicBool; N],
    /// 每实例"环里可能有数据"事件（任务用 `Block` 等待时用）。
    pub rx_events: [crate::kernel::event::Event; N],
}

impl<const N: usize, const RX: usize, const TX: usize> IoState<N, RX, TX> {
    /// 常量初始化（可放 `static`）。
    pub const fn new() -> Self {
        Self {
            rx_rings: [const { RingBuffer::new() }; N],
            tx_rings: [const { RingBuffer::new() }; N],
            rx_errors: [const { core::sync::atomic::AtomicU32::new(0) }; N],
            tx_active: [const { core::sync::atomic::AtomicBool::new(false) }; N],
            rx_irq_on: [const { core::sync::atomic::AtomicBool::new(false) }; N],
            rx_events: [const { crate::kernel::event::Event::new() }; N],
        }
    }

    /// ISR 服务体（ISR 上下文：只做有界寄存器读写 + 原子计数，不加锁、不打印、不阻塞）。
    ///
    /// 1. 取 RX 字节 → 推进环 → 置 `RX_EVENT_BIT`（唤醒等待者）；
    /// 2. 累计错误位；
    /// 3. 若在发送且 TXE 就绪 → 发环里下一个字节；环空则关 TXE 中断源并清"发送中"。
    pub fn service_irq<P: SerialPort>(&self, idx: usize, port: &P) {
        use core::sync::atomic::Ordering;
        let (byte, errors) = port.irq_rx();
        if let Some(b) = byte {
            if self.rx_rings[idx].push(b) {
                self.rx_events[idx].set_from_isr(RX_EVENT_BIT);
            }
        }
        if errors != 0 {
            self.rx_errors[idx].fetch_or(errors, Ordering::Relaxed);
        }
        if self.tx_active[idx].load(Ordering::Acquire) && port.irq_tx_ready() {
            if let Some(b) = self.tx_rings[idx].pop() {
                port.irq_write_tx(b);
            } else {
                self.tx_active[idx].store(false, Ordering::Release);
                port.irq_set_enables(self.rx_irq_on[idx].load(Ordering::Acquire), false);
            }
        }
    }
}
