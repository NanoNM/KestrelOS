//! STM32F4 HAL 的串口适配器（`Serial`：阻塞/中断双模式 + RX/TX 环形缓冲 + USART IRQ 分发）。

use super::ownership::*;
use super::irq::IrqLine;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use crate::arch::armv7m::nvic;
use crate::platform::stm32f4::{dma, uart};
use crate::platform::Pin;
use crate::hal::HalError;
use crate::hal::block as hal_block;
use crate::hal::dma as hal_dma;
use crate::hal::pin::{PeripheralClaim, PeripheralKind, PinClaim};
use crate::hal::reclaim::Tracked;
use crate::hal::serial;

// ============================ UART ============================

/// 每实例接收环容量（字节）。超过即由 `push` 丢弃新字节并计入 `rx_overruns()`。
pub const UART_RX_RING_CAP: usize = 128;
/// 每实例异步发送环容量（字节）。
pub const UART_TX_RING_CAP: usize = 128;

pub(super) static STATE: crate::hal::serial::IoState<3, UART_RX_RING_CAP, UART_TX_RING_CAP> =
    crate::hal::serial::IoState::new();

/// M3-3：每实例的"RX 有数据"事件（ISR 置位 1，任务在 [`Serial::read_block`] 里阻塞等待）。
///
/// 与 `RX_RINGS` 配套：ISR 先把字节推进环、再 `set_from_isr(1)`；等待者醒来后重新检查环，
/// 因此虚假唤醒/多字节到达都不会出错（事件只当"可能该看了"的通知，不携带数据）。
/// 事件位：RX 环可能非空（`hal::serial::RX_EVENT_BIT`）。
pub(super) use crate::hal::serial::RX_EVENT_BIT;

fn usart_inst(idx: usize) -> uart::Instance {
    match idx {
        0 => uart::Instance::Usart1,
        1 => uart::Instance::Usart2,
        _ => uart::Instance::Usart3,
    }
}

/// USART 中断服务体：把平台 uart 的 IRQ 原语接到通用状态机 `IoState::service_irq`。
fn usart_irq(idx: usize) {
    STATE.service_irq(idx, &UsartPort(usart_inst(idx)));
}

/// `SerialPort` 的 STM32F4 实现（薄封装 `platform::stm32f4::uart`）。
struct UsartPort(uart::Instance);

impl crate::hal::serial::SerialPort for UsartPort {
    fn irq_rx(&self) -> (Option<u8>, u32) {
        let ev = uart::irq_rx_event(self.0);
        (ev.byte, ev.errors)
    }
    fn irq_tx_ready(&self) -> bool {
        uart::irq_tx_ready(self.0)
    }
    fn irq_write_tx(&self, byte: u8) {
        uart::irq_write_tx(self.0, byte)
    }
    fn irq_set_enables(&self, rx: bool, tx: bool) {
        uart::irq_set_enables(self.0, rx, tx)
    }
}

fn usart0_irq() {
    usart_irq(0);
}
fn usart1_irq() {
    usart_irq(1);
}
fn usart2_irq() {
    usart_irq(2);
}

static USART_IRQ_HANDLERS: [crate::arch::armv7m::irq::Handler; 3] = [usart0_irq, usart1_irq, usart2_irq];

/// HAL 同步串口（USART）。`!Copy`/`!Clone`：实例只有一个所有者，TX/RX 由同一句柄持有。
///
/// # 三种用法（可混合）
///
/// 1. **有界自旋**：`embedded_io::Read`/`embedded_io::Write` trait（`write`/`read`/`flush`）；无中断、无缓冲。
/// 2. **中断驱动**（M2-03）：`enable_rx_interrupt()` 安装 USART IRQ handler（经 `IrqLine` 占用该线），
///    RX 字节由 ISR 写入每实例的 SPSC `RingBuffer<128>`；`queue_write()` 把字节放入 TX 环并由
///    TXE 中断逐字节发出；`try_read/available/rx_overruns/rx_errors/tx_pending/tx_flush`。
/// 3. **DMA**（M2-04，仅 USART1）：`write_dma`/`read_dma`/`exchange_dma`（DMA2 stream7/5，ch4）；
///    首次使用时才占用两条流。
///
/// # 所有权与生命周期
///
/// 构造占用 USART 实例 + TX/RX 引脚 + 回收记录；`Drop` 关闭中断源、卸 handler、清环（保守：
/// 不关 USART）；`close()` 显式 deinit（CR1=0、CR3=0、关时钟）+ 恢复引脚高阻 + 释放占用。
/// 多任务共享：同一句柄 `&mut self` 独占；跨任务共享由应用规定单一串口任务（TX/RX 拆分未实现）。
#[derive(Debug)]
pub struct Serial {
    uart: uart::Uart,
    claims: [PinClaim; 2],
    instance: PeripheralClaim,
    inst: uart::Instance,
    /// 读等待的自旋上限（`read` 取第一个字节时使用）。
    spin_limit: u32,
    reclaim: Option<Tracked>,
    /// 中断模式下占用的 IRQ 线（未启用中断时为 `None`）。
    irq: Option<IrqLine>,
    /// DMA 流（仅 USART1；首次 DMA 传输时占用）。
    dma_tx: Option<hal_dma::StreamClaim>,
    dma_rx: Option<hal_dma::StreamClaim>,
    dma_reclaim: Option<Tracked>,
    /// 最近一次 DMA 操作诊断：`[tx_flags, rx_flags, tx_ndtr, rx_ndtr, src_addr, dst_addr]`。
    last_dma: [u32; 6],
}

impl Serial {
    /// 用 H6 驱动初始化串口（AF7，8N1，BRR 由 PCLK 计算）。
    pub fn init(inst: uart::Instance, tx: Pin, rx: Pin, baud: u32) -> Result<Self, HalError> {
        let idx = uart_instance_index(inst);
        let instance = PeripheralClaim::claim(PeripheralKind::Usart, idx)?;
        let claims = [claim_pin(tx)?, claim_pin(rx)?];
        let uart = uart::init(inst, tx, rx, baud)
            .map_err(|_| HalError::Config)?;
        let reclaim = track(
            pack([idx, pin_code(tx), pin_code(rx), 0]),
            release_serial,
        );
        Ok(Self {
            uart,
            claims,
            instance,
            inst,
            spin_limit: hal_block::SPIN_LIMIT_DEFAULT,
            reclaim,
            irq: None,
            dma_tx: None,
            dma_rx: None,
            dma_reclaim: None,
            last_dma: [0; 6],
        })
    }

    /// M3-1：统一配置入口（`UartConfig`，M3-3 起支持 8/9 数据位 × 无/偶/奇校验 × 1/2 停止位）。
    ///
    /// `UartConfig::new(baud)` 等价于 `init(inst, tx, rx, baud)`；保留 `init` 是为兼容既有调用方。
    pub fn init_with(
        inst: uart::Instance,
        tx: Pin,
        rx: Pin,
        cfg: crate::platform::config::UartConfig,
    ) -> Result<Self, HalError> {
        let idx = uart_instance_index(inst);
        let instance = PeripheralClaim::claim(PeripheralKind::Usart, idx)?;
        let claims = [claim_pin(tx)?, claim_pin(rx)?];
        let uart = uart::init_cfg(inst, tx, rx, cfg).map_err(|_| HalError::Config)?;
        let reclaim = track(pack([idx, pin_code(tx), pin_code(rx), 0]), release_serial);
        Ok(Self {
            uart,
            claims,
            instance,
            inst,
            spin_limit: hal_block::SPIN_LIMIT_DEFAULT,
            reclaim,
            irq: None,
            dma_tx: None,
            dma_rx: None,
            dma_reclaim: None,
            last_dma: [0; 6],
        })
    }

    /// M3-3：读回帧格式寄存器 `(CR1, CR2)`（校验/数据位/停止位核对用）。
    pub fn frame(&self) -> (u32, u32) {
        (self.uart.cr1(), self.uart.cr2())
    }

    /// 诊断：最近一次 DMA 操作的 `[tx_flags, rx_flags, tx_ndtr, rx_ndtr, src_addr, dst_addr]`。
    pub fn last_dma(&self) -> [u32; 6] {
        self.last_dma
    }
    /// 覆盖读自旋上限（消费并返回自身）。
    pub fn with_spin_limit(mut self, spin_limit: u32) -> Self {
        self.spin_limit = spin_limit;
        self
    }
    /// 读回 `BRR`（诊断）。
    pub fn brr(&self) -> u32 {
        self.uart.brr()
    }
    /// 读回有效波特率（诊断）。
    pub fn effective_baud(&self) -> u32 {
        self.uart.effective_baud()
    }
    /// 底层平台串口（只读诊断）。
    pub fn raw(&self) -> &uart::Uart {
        &self.uart
    }

    fn idx(&self) -> usize {
        self.inst.index()
    }

    /// 确保 USART IRQ 已占用并安装 handler（首次启用中断/异步发送时调用）。
    fn ensure_irq(&mut self) -> Result<(), HalError> {
        if self.irq.is_some() {
            return Ok(());
        }
        let idx = self.idx();
        let mut line = IrqLine::claim_internal(self.inst.irq())?;
        line.set_priority(crate::arch::armv7m::PERIPHERAL_PRIO_DEFAULT)?;
        line.install_handler(USART_IRQ_HANDLERS[idx])?;
        nvic::clear_pending(self.inst.irq());
        line.enable()?;
        self.irq = Some(line);
        Ok(())
    }

    /// 使能接收中断（安装 handler、占 IRQ 线、置 RXNEIE）。可重复调用。
    pub fn enable_rx_interrupt(&mut self) -> Result<(), HalError> {
        self.ensure_irq()?;
        let idx = self.idx();
        STATE.rx_irq_on[idx].store(true, Ordering::Release);
        // M3-3：清掉上一次会话遗留的"RX 有数据"通知（环内容保留），避免 `read_block` 被旧事件空唤。
        STATE.rx_events[idx].clear(RX_EVENT_BIT);
        uart::irq_set_enables(self.inst, true, STATE.tx_active[idx].load(Ordering::Acquire));
        // 清一次旧错误计数（保留环内已收字节）。
        STATE.rx_errors[idx].store(0, Ordering::Relaxed);
        Ok(())
    }

    /// 关闭 RX/TX 中断源、卸 handler、关 NVIC，并清空本实例的环与错误计数。
    pub fn disable_interrupts(&mut self) {
        let idx = self.idx();
        uart::irq_set_enables(self.inst, false, false);
        STATE.rx_irq_on[idx].store(false, Ordering::Release);
        STATE.tx_active[idx].store(false, Ordering::Release);
        // `IrqLine::drop`：关 NVIC、清 pending、卸 handler、释放 Claim。
        self.irq = None;
        STATE.rx_rings[idx].clear();
        STATE.tx_rings[idx].clear();
        STATE.rx_errors[idx].store(0, Ordering::Relaxed);
        // 环已清空 → 对应的"有数据"通知也作废。
        STATE.rx_events[idx].clear(RX_EVENT_BIT);
    }

    /// 非阻塞取一个已接收字节（中断模式取环；纯轮询模式直接读 RDR）。无数据 → `None`。
    pub fn try_read(&mut self) -> Option<u8> {
        let idx = self.idx();
        if STATE.rx_irq_on[idx].load(Ordering::Acquire) {
            STATE.rx_rings[idx].pop()
        } else {
            self.uart.try_read_byte()
        }
    }

    /// 当前环内可读字节数（仅中断模式有意义）。
    pub fn available(&self) -> usize {
        STATE.rx_rings[self.idx()].len()
    }

    /// 因 RX 环满而丢弃的字节数（累计；`enable_rx_interrupt` 时清零）。
    pub fn rx_overruns(&self) -> u32 {
        STATE.rx_rings[self.idx()].overflow_count()
    }

    /// 接收错误累计位图（PE bit0 / FE bit1 / NE bit2 / ORE bit3；由 ISR 观察到的 SR 位累加）。
    pub fn rx_errors(&self) -> u32 {
        STATE.rx_errors[self.idx()].load(Ordering::Relaxed)
    }

    /// 把 `data` 放入发送环并启动 TXE 中断；返回本次实际入环的字节数
    /// （环满时少于 `data.len()`；一个都没入且 `data` 非空 → `Err(HalError::Busy)`）。
    ///
    /// 这是**中断驱动的排队发送**，不是 `Future`/async：调用立即返回，发送在后台由 ISR 完成；
    /// 需要等待完成时调用 [`Serial::tx_flush`]。
    pub fn queue_write(&mut self, data: &[u8]) -> Result<usize, HalError> {
        if data.is_empty() {
            return Ok(0);
        }
        // 阻塞模式写与异步队列不能并发：先冲刷阻塞写（其本身是轮询 TXE→DR）。
        self.ensure_irq()?;
        let idx = self.idx();
        let mut n = 0;
        for &b in data {
            if STATE.tx_rings[idx].push(b) {
                n += 1;
            } else {
                break;
            }
        }
        if n == 0 {
            return Err(HalError::Busy);
        }
        STATE.tx_active[idx].store(true, Ordering::Release);
        uart::irq_set_enables(self.inst, STATE.rx_irq_on[idx].load(Ordering::Acquire), true);
        Ok(n)
    }

    /// 诊断：TX DMA 流的 NDTR（未占用 DMA 时 `None`）。
    pub fn dma_tx_remaining(&self) -> Option<u32> {
        dma::Stream::new(dma::Controller::Dma2, 7).map(|s| s.ndtr())
    }
    /// 诊断：RX DMA 流的 NDTR（未占用 DMA 时 `None`）。
    pub fn dma_rx_remaining(&self) -> Option<u32> {
        dma::Stream::new(dma::Controller::Dma2, 5).map(|s| s.ndtr())
    }
    /// 诊断：是否已占用 DMA 流对。
    pub fn dma_claimed(&self) -> bool {
        self.dma_tx.is_some() && self.dma_rx.is_some()
    }
    /// 发送队列中尚未交给硬件的字节数 + 在途标志（0 表示 ISR 已把最后一个字节写入 DR）。
    pub fn tx_pending(&self) -> usize {
        let idx = self.idx();
        STATE.tx_rings[idx].len() + usize::from(STATE.tx_active[idx].load(Ordering::Acquire))
    }

    /// 等发送环清空、最后一个字节移位完成（USART TC）。**有界自旋**（不让出 CPU）；超时 `Err(Timeout)`。
    ///
    /// M3-3：这是自旋，不是阻塞等待；任务上下文要阻塞请用 [`Serial::tx_flush_block`]。
    pub fn tx_flush(&mut self) -> Result<(), HalError> {
        let idx = self.idx();
        let mut n = 0u32;
        while STATE.tx_active[idx].load(Ordering::Acquire) || !STATE.tx_rings[idx].is_empty() {
            n = n.wrapping_add(1);
            if n >= self.spin_limit {
                return Err(HalError::Timeout);
            }
            core::hint::spin_loop();
        }
        if self.uart.flush() {
            Ok(())
        } else {
            Err(HalError::Timeout)
        }
    }

    /// M3-3：**任务级阻塞读**（中断环模式）：环里没数据时任务进入内核阻塞，由 USART ISR
    /// 置位 [`RX_EVENTS`] 唤醒（事件驱动，不是自旋）；超时按系统节拍计。
    ///
    /// 与 [`embedded_io::Read::read`] 的区别：`read` 是**有界自旋**（不让出 CPU），本函数让出 CPU。
    /// 需要先 `enable_rx_interrupt()`（没有中断源就没有唤醒途径 → `Err(HalError::Config)`）。
    /// 返回已取到的字节数（≥1）；无数据且超时返回 `Err(HalError::Timeout)`。
    pub fn read_block(
        &mut self,
        buf: &mut [u8],
        timeout: crate::kernel::ipc::Timeout,
    ) -> Result<usize, HalError> {
        if buf.is_empty() {
            return Ok(0);
        }
        let idx = self.idx();
        if !STATE.rx_irq_on[idx].load(Ordering::Acquire) {
            return Err(HalError::Config);
        }
        let deadline = crate::kernel::wait::deadline_of(timeout);
        loop {
            let mut n = 0usize;
            while n < buf.len() {
                match STATE.rx_rings[idx].pop() {
                    Some(b) => {
                        buf[n] = b;
                        n += 1;
                    }
                    None => break,
                }
            }
            if n > 0 {
                return Ok(n);
            }
            // 环空：等 ISR 通知（真正阻塞，不再自旋）。
            let wait_timeout = match deadline {
                None => crate::kernel::ipc::Timeout::Forever,
                Some(_) => match crate::kernel::wait::remaining_ticks(deadline) {
                    Some(rem) if rem > 0 => crate::kernel::ipc::Timeout::Ticks(rem),
                    _ => return Err(HalError::Timeout),
                },
            };
            match STATE.rx_events[idx].wait(RX_EVENT_BIT, false, true, wait_timeout) {
                Ok(_) => continue,
                Err(_) => {
                    // 超时：再取一次（ISR 可能刚把字节推进环）。
                    if let Some(b) = STATE.rx_rings[idx].pop() {
                        buf[0] = b;
                        return Ok(1);
                    }
                    return Err(HalError::Timeout);
                }
            }
        }
    }

    /// M3-3：阻塞版等待发送完成（任务阻塞、按节拍轮询谓词）。
    ///
    /// 说明（如实）：USART 发送完成目前**没有**中断事件源（TC 未接中断），所以这里是
    /// `hal::block::WaitMode::Block` 的"节拍轮询式阻塞等待"，不是事件驱动唤醒；
    /// 旧的自旋版 [`Serial::tx_flush`] 保留为有界自旋（ISR 安全）。
    pub fn tx_flush_block(
        &mut self,
        timeout: crate::kernel::ipc::Timeout,
    ) -> Result<(), HalError> {
        {
            let idx = self.idx();
            hal_block::wait_until(
                || !STATE.tx_active[idx].load(Ordering::Acquire) && STATE.tx_rings[idx].is_empty(),
                hal_block::WaitMode::block(timeout),
            )?;
        }
        if self.uart.flush() {
            Ok(())
        } else {
            Err(HalError::Timeout)
        }
    }

    /// 首次 DMA 传输时才占用并登记两条流（仅 USART1：DMA2 stream7 TX / stream5 RX，ch4）。
    fn ensure_dma(&mut self) -> Result<(), HalError> {
        if self.inst != uart::Instance::Usart1 {
            return Err(HalError::Unsupported);
        }
        if self.dma_tx.is_some() && self.dma_rx.is_some() {
            return Ok(());
        }
        let tx = hal_dma::StreamClaim::claim(hal_dma::CONTROLLER_DMA2, 7)?;
        let rx = match hal_dma::StreamClaim::claim(hal_dma::CONTROLLER_DMA2, 5) {
            Ok(r) => r,
            Err(e) => {
                drop(tx);
                return Err(e);
            }
        };
        self.dma_reclaim = track(pack([7, 5, 0, 0]), release_serial_dma);
        self.dma_tx = Some(tx);
        self.dma_rx = Some(rx);
        Ok(())
    }

    fn dma_stream(&self, stream: u8) -> Result<dma::Stream, HalError> {
        dma::Stream::new(dma::Controller::Dma2, stream).ok_or(HalError::Config)
    }

    /// M2-04：DMA 发送（仅 USART1，字节宽度，阻塞至 DMA 完成 + USART TC）。
    ///
    /// 经 `CR3.DMAT` + DMA2 stream7（ch4，内存→外设）把 `data` 写入 USART DR。完成后清 DMAT、
    /// 等 TC。缓冲须在 SRAM（非 CCM）且调用期间有效。中断模式的异步 TX 在途时先冲刷。
    pub fn write_dma(&mut self, data: &[u8]) -> Result<(), HalError> {
        if self.inst != uart::Instance::Usart1 {
            return Err(HalError::Unsupported);
        }
        if data.is_empty() {
            return Ok(());
        }
        if !dma_range_ok(data.as_ptr(), data.len()) {
            return Err(HalError::Config);
        }
        let idx = self.idx();
        if STATE.tx_active[idx].load(Ordering::Acquire) || !STATE.tx_rings[idx].is_empty() {
            self.tx_flush()?;
        }
        self.ensure_dma()?;
        dma::enable_controller(dma::Controller::Dma2);
        let s = self.dma_stream(7)?;
        s.abort(1_000_000);
        s.configure_ex(&dma::Config {
            dir: dma::Dir::MemoryToPeripheral,
            pinc: false,
            minc: true,
            width: dma::Width::Byte,
            circular: false,
            priority: dma::Priority::High,
            items: data.len() as u32,
            par: self.uart.dr_addr(),
            m0ar: data.as_ptr() as u32,
            channel: 4,
            tc_ie: false,
        })
        .map_err(|_| HalError::Config)?;
        self.uart.set_dma(true, false);
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        s.enable();
        let mut n = 0u32;
        let mut result = Ok(());
        loop {
            let f = s.flags();
            if f & ((1 << 0) | (1 << 2) | (1 << 3)) != 0 {
                result = Err(HalError::Bus);
                break;
            }
            // 完成判据：TCIF 置位。F405 实机观察到 USART1 TX 的 DMA 传输虽然把数据写进了 DR、
            // NDTR 归零，但 TCIF 未置位 → 本阻塞等待会超时返回 `Err(Timeout)`（见设计文档 §12：
            // 外设方向 DMA 数据面 NOT VERIFIED）。
            if f & (1 << 5) != 0 {
                break;
            }
            n = n.wrapping_add(1);
            if n >= 5_000_000 {
                result = Err(HalError::Timeout);
                break;
            }
            core::hint::spin_loop();
        }
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        self.last_dma = [
            s.flags(),
            0,
            s.ndtr(),
            0,
            data.as_ptr() as u32,
            self.uart.dr_addr(),
        ];
        s.abort(1_000_000);
        self.uart.set_dma(false, false);
        result?;
        if self.uart.flush() {
            Ok(())
        } else {
            Err(HalError::Timeout)
        }
    }

    /// M2-04：DMA 接收（仅 USART1，字节宽度，阻塞）。返回实际收到的字节数。
    ///
    /// 经 `CR3.DMAR` + DMA2 stream5（ch4，外设→内存）收字节；当缓冲被填满（DMA TCIF）或 USART
    /// 空闲线（IDLE）出现时结束，读取 NDTR 得到实际数量。**接收中断模式下调用返回 `Err(Busy)`**
    /// （ISR 与 DMA 不能同时消费 DR）。超时中止流并清 DMAR，返回 `Err(Timeout)`。
    pub fn read_dma(&mut self, buf: &mut [u8]) -> Result<usize, HalError> {
        if self.inst != uart::Instance::Usart1 {
            return Err(HalError::Unsupported);
        }
        if buf.is_empty() {
            return Ok(0);
        }
        if STATE.rx_irq_on[self.idx()].load(Ordering::Acquire) {
            return Err(HalError::Busy);
        }
        if !dma_range_ok(buf.as_ptr(), buf.len()) {
            return Err(HalError::Config);
        }
        self.ensure_dma()?;
        dma::enable_controller(dma::Controller::Dma2);
        let s = self.dma_stream(5)?;
        s.abort(1_000_000);
        self.uart.clear_idle();
        s.configure_ex(&dma::Config {
            dir: dma::Dir::PeripheralToMemory,
            pinc: false,
            minc: true,
            width: dma::Width::Byte,
            circular: false,
            priority: dma::Priority::High,
            items: buf.len() as u32,
            par: self.uart.dr_addr(),
            m0ar: buf.as_mut_ptr() as u32,
            channel: 4,
            tc_ie: false,
        })
        .map_err(|_| HalError::Config)?;
        self.uart.set_dma(false, true);
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        s.enable();
        let mut n = 0u32;
        let mut result: Result<(), HalError> = Ok(());
        let mut idle = false;
        loop {
            let f = s.flags();
            if f & ((1 << 0) | (1 << 2) | (1 << 3)) != 0 {
                result = Err(HalError::Bus);
                break;
            }
            if f & (1 << 5) != 0 {
                break;
            }
            if self.uart.idle_pending() {
                idle = true;
                break;
            }
            n = n.wrapping_add(1);
            if n >= 5_000_000 {
                result = Err(HalError::Timeout);
                break;
            }
            core::hint::spin_loop();
        }
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        let remaining = s.ndtr() as usize;
        self.last_dma = [0, s.flags(), 0, s.ndtr(), 0, buf.as_ptr() as u32];
        s.abort(1_000_000);
        self.uart.set_dma(false, false);
        if idle {
            self.uart.clear_idle();
        }
        result?;
        Ok(buf.len().saturating_sub(remaining))
    }

    /// M2-04：同时 arm RX DMA 与 TX DMA（仅 USART1）——用于全双工外设或单线半双工自环。
    ///
    /// 先 arm RX（stream5）再 arm TX（stream7），等待 TX 完成且 RX 填满或出现 IDLE；返回接收到的
    /// 字节数（由 NDTR 得出）。`rx` 可大于 `tx`：TX 完成后空闲线使 RX 提前结束。
    pub fn exchange_dma(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<usize, HalError> {
        if self.inst != uart::Instance::Usart1 {
            return Err(HalError::Unsupported);
        }
        if tx.is_empty() || rx.is_empty() {
            return Err(HalError::Config);
        }
        if STATE.rx_irq_on[self.idx()].load(Ordering::Acquire) {
            return Err(HalError::Busy);
        }
        if !dma_range_ok(tx.as_ptr(), tx.len()) || !dma_range_ok(rx.as_ptr(), rx.len()) {
            return Err(HalError::Config);
        }
        self.ensure_dma()?;
        dma::enable_controller(dma::Controller::Dma2);
        let tx_s = self.dma_stream(7)?;
        let rx_s = self.dma_stream(5)?;
        tx_s.abort(1_000_000);
        rx_s.abort(1_000_000);
        self.uart.clear_idle();
        rx_s
            .configure_ex(&dma::Config {
                dir: dma::Dir::PeripheralToMemory,
                pinc: false,
                minc: true,
                width: dma::Width::Byte,
                circular: false,
                priority: dma::Priority::High,
                items: rx.len() as u32,
                par: self.uart.dr_addr(),
                m0ar: rx.as_mut_ptr() as u32,
                channel: 4,
                tc_ie: false,
            })
            .map_err(|_| HalError::Config)?;
        tx_s.configure_ex(&dma::Config {
            dir: dma::Dir::MemoryToPeripheral,
            pinc: false,
            minc: true,
            width: dma::Width::Byte,
            circular: false,
            priority: dma::Priority::High,
            items: tx.len() as u32,
            par: self.uart.dr_addr(),
            m0ar: tx.as_ptr() as u32,
            channel: 4,
            tc_ie: false,
        })
        .map_err(|_| HalError::Config)?;
        self.uart.set_dma(true, true);
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        rx_s.enable();
        tx_s.enable();
        let mut n = 0u32;
        let mut result: Result<(), HalError> = Ok(());
        let mut idle = false;
        loop {
            let ftx = tx_s.flags();
            let frx = rx_s.flags();
            if ftx & ((1 << 0) | (1 << 2) | (1 << 3)) != 0
                || frx & ((1 << 0) | (1 << 2) | (1 << 3)) != 0
            {
                result = Err(HalError::Bus);
                break;
            }
            // 完成判据：两流都置 TCIF。实机观察到 USART1 TX 流不置 TCIF（数据已写入 DR、NDTR
            // 归零）→ 该路径超时返回 `Err(Timeout)`，数据面标记 NOT VERIFIED。
            let tx_done = ftx & (1 << 5) != 0;
            let rx_done = frx & (1 << 5) != 0;
            if tx_done && rx_done {
                break;
            }
            if tx_done && self.uart.idle_pending() {
                idle = true;
                break;
            }
            n = n.wrapping_add(1);
            if n >= 8_000_000 {
                result = Err(HalError::Timeout);
                break;
            }
            core::hint::spin_loop();
        }
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        let remaining = rx_s.ndtr() as usize;
        self.last_dma = [
            tx_s.flags(),
            rx_s.flags(),
            tx_s.ndtr(),
            rx_s.ndtr(),
            tx.as_ptr() as u32,
            rx.as_ptr() as u32,
        ];
        tx_s.abort(1_000_000);
        rx_s.abort(1_000_000);
        self.uart.set_dma(false, false);
        if idle {
            self.uart.clear_idle();
        }
        result?;
        Ok(rx.len().saturating_sub(remaining))
    }

    /// 显式关闭（M2-09）：关中断源并卸 handler、清环、deinit USART（CR1=0/CR3=0/关时钟）、
    /// 恢复 TX/RX 引脚为高阻、中止并释放 DMA 流、释放占用与回收记录。
    pub fn close(self) -> Result<(), HalError> {
        let mk = |port: u8, num: u8| ((port << 4) | (num & 0x0F)) as u8;
        let key = pack([
            uart_instance_index(self.inst),
            mk(self.claims[0].port_index() as u8, self.claims[0].pin_number()),
            mk(self.claims[1].port_index() as u8, self.claims[1].pin_number()),
            0,
        ]);
        let has_dma = self.dma_tx.is_some();
        crate::kernel::port::critical(|| {
            release_serial(key);
            if has_dma {
                release_serial_dma(pack([7, 5, 0, 0]));
            }
        });
        core::mem::forget(self);
        Ok(())
    }
}

impl Drop for Serial {
    /// 保守收尾：只关本句柄开过的中断源并卸 handler（`IrqLine::drop`），清环；不 deinit USART。
    fn drop(&mut self) {
        let idx = self.idx();
        uart::irq_set_enables(self.inst, false, false);
        STATE.rx_irq_on[idx].store(false, Ordering::Release);
        STATE.tx_active[idx].store(false, Ordering::Release);
        self.irq = None;
        STATE.rx_rings[idx].clear();
        STATE.tx_rings[idx].clear();
    }
}

impl crate::hal::reclaim::TrackedResource for Serial {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

impl embedded_io::ErrorType for Serial {
    type Error = HalError;
}

impl embedded_io::Write for Serial {
    fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        // 有中断驱动的 TX 在途：先冲刷，避免轮询写与 ISR 同时写 DR。
        if STATE.tx_active[self.idx()].load(Ordering::Acquire) || !STATE.tx_rings[self.idx()].is_empty() {
            self.tx_flush()?;
        }
        if STATE.rx_irq_on[self.idx()].load(Ordering::Acquire) {
            // 中断 RX 模式下不能同时阻塞轮询 RDR；写仍然只碰 TX，不受影响。
        }
        let n = self.uart.write(buf);
        if n == 0 && !buf.is_empty() {
            return Err(HalError::Busy);
        }
        Ok(n)
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.tx_flush()
    }
}

impl embedded_io::Read for Serial {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        let idx = self.idx();
        if STATE.rx_irq_on[idx].load(Ordering::Acquire) {
            // 中断模式：有界等到环内出现第一个字节，再尽量取走。
            let mut n = 0u32;
            while STATE.rx_rings[idx].is_empty() {
                n = n.wrapping_add(1);
                if n >= self.spin_limit {
                    return Err(HalError::Timeout);
                }
                core::hint::spin_loop();
            }
            let mut got = 0;
            while got < buf.len() {
                match STATE.rx_rings[idx].pop() {
                    Some(b) => {
                        buf[got] = b;
                        got += 1;
                    }
                    None => break,
                }
            }
            return Ok(got);
        }
        // 阻塞轮询第一个字节（有上限），其余只取"已就绪"的字节。
        match self.uart.read_byte_timeout(self.spin_limit) {
            Some(first) => buf[0] = first,
            None => return Err(HalError::Timeout),
        }
        let mut n = 1;
        while n < buf.len() {
            match self.uart.try_read_byte() {
                Some(b) => {
                    buf[n] = b;
                    n += 1;
                }
                None => break,
            }
        }
        Ok(n)
    }
}

// ---------------------------------------------------------------------------
// Task 3：`embedded-io` 就绪查询（标准 trait，替代自建串口 trait）
// ---------------------------------------------------------------------------

impl embedded_io::ReadReady for Serial {
    /// 是否已有可读字节（中断模式看环形缓冲，轮询模式看 USART RXNE）。
    fn read_ready(&mut self) -> Result<bool, Self::Error> {
        let idx = self.idx();
        if STATE.rx_irq_on[idx].load(Ordering::Acquire) {
            return Ok(!STATE.rx_rings[idx].is_empty());
        }
        Ok(self.uart.rx_ready())
    }
}

impl embedded_io::WriteReady for Serial {
    /// 发送寄存器是否可写（TXE）。
    fn write_ready(&mut self) -> Result<bool, Self::Error> {
        Ok(self.uart.tx_ready())
    }
}
