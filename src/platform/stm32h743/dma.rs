//! STM32H743 DMA（DMA1/DMA2 stream + **DMAMUX1** 请求路由）—— 最小可用子集。
//!
//! 2026-12-26 新增（H7 全层级完善阶段）。**未实机验证**（没有上电跑过，也没有做任何
//! 数据面断言；H7 上没有探针）。
//!
//! # 硬件事实（RM0433 §16/§17；偏移/位域核对自 ST CMSIS `stm32h743xx.h`）
//!
//! | 块 | 基址 | 说明 |
//! | --- | --- | --- |
//! | DMA1 | 0x4002_0000 | 8 个 stream，stream n 在 `+0x10 + 0x20*n`；`LISR+0x00/HISR+0x04/LIFCR+0x08/HIFCR+0x0C` |
//! | DMA2 | 0x4002_0400 | 同上 |
//! | DMAMUX1 | 0x4002_0800 | 16 个通道（`CCR` 每通道 4 字节）：通道 0..7 = DMA1 stream 0..7，通道 8..15 = DMA2 stream 0..7 |
//!
//! **与 F4 的关键差异**：H7 的 `SxCR` 里**没有 `CHSEL`**——每个 stream 的外设请求由
//! **DMAMUX1** 的路由表选（`DMAMUX_CxCR.DMAREQ_ID`，7 位）。请求号表来自 ST HAL
//! `stm32h7xx_hal_dma.h`（`DMA_REQUEST_*`）：`MEM2MEM=0`、`TIM2_CH1=18`、`I2C1_RX=33`、
//! `I2C1_TX=34`、`SPI1_RX=37`、`SPI1_TX=38`、`USART1_RX=41`、`USART1_TX=42`…（完整表见
//! [`Request`]）。
//!
//! `SxCR` 位域（与 F4 同构）：`EN`(0)、`DMEIE`(1)、`TEIE`(2)、`HTIE`(3)、`TCIE`(4)、`PFCTRL`(5)、
//! `DIR`(6:7)、`CIRC`(8)、`PINC`(9)、`MINC`(10)、`PSIZE`(11:12)、`MSIZE`(13:14)、`PINCOS`(15)、
//! `PL`(16:17)、`DBM`(18)、`CT`(19)、`PBURST`(21:22)、`MBURST`(23:24)。
//!
//! # 范围（如实）
//!
//! - 只做 **内存到内存**（`DIR=10`，DMAMUX 请求 = `DMA_REQUEST_MEM2MEM` = 0）的阻塞拷贝；
//! - 提供 [`Stream::set_request`] 供将来外设方向 DMA（USART/SPI/I2C）使用，但**H7 的串口/SPI
//!   驱动没有 DMA 接口**（`hal::stm32h743::Serial`/`Spi` 只轮询），所以外设方向 DMA 是
//!   **未实现**，不是"配置好了只是没测"；
//! - **没有**中断/错误回调（`DIER` 等价位全 0，靠轮询 `SR` 标志）、**没有**双缓冲（DBM）、
//!   **没有** FIFO burst 调优（`FCR` 保持默认）、**没有**循环模式 API。
//!
//! # 内存可达性（H7 特有的坑）
//!
//! **DMA1/DMA2 不能访问 DTCM（0x2000_0000 起始的 128 KiB）**（RM0433 §2.5）：本仓库的
//! `link/stm32h743/memory.x` 把主 RAM 放在 DTCM，所以直接对静态缓冲区做 DMA 会失败。
//! [`in_dtcm`] 提供一个便宜的前置检查；真正要用 DMA 时要换到 AXI SRAM（0x2400_0000）等
//! DMA 可达区域。这条**未实机验证**，是按手册写的硬约束提醒。

use core::ptr::{read_volatile, write_volatile};

use super::rcc;

// ---- 实例与基址 -------------------------------------------------------------

const DMA1_BASE: u32 = 0x4002_0000;
const DMA2_BASE: u32 = 0x4002_0400;
const DMAMUX1_BASE: u32 = 0x4002_0800;

/// DMA 控制器（DMA1/DMA2）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Controller {
    Dma1,
    Dma2,
}

impl Controller {
    /// 控制器基址。
    pub fn base(self) -> u32 {
        match self {
            Controller::Dma1 => DMA1_BASE,
            Controller::Dma2 => DMA2_BASE,
        }
    }

    /// 控制器编号（0 = DMA1，1 = DMA2；与 `hal::dma::CONTROLLER_DMA*` 一致）。
    pub fn index(self) -> u8 {
        match self {
            Controller::Dma1 => 0,
            Controller::Dma2 => 1,
        }
    }

    /// DMAMUX 通道基号（DMA1 → 0，DMA2 → 8）。
    fn mux_channel_base(self) -> u32 {
        self.index() as u32 * 8
    }

    fn peripheral(self) -> rcc::Peripheral {
        match self {
            Controller::Dma1 => rcc::Peripheral::Dma1,
            Controller::Dma2 => rcc::Peripheral::Dma2,
        }
    }
}

/// DMAMUX1 请求号（ST HAL `stm32h7xx_hal_dma.h` 的 `DMA_REQUEST_*` 子集）。
///
/// 只列本仓库有对应外设驱动的请求；其余请求可用 [`Stream::set_request`] 直接传原始编号
/// （编号表不在本仓库里，**不要猜**）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Request {
    /// 内存到内存（0）。
    Mem2Mem = 0,
    /// TIM2 通道 1（18）。
    Tim2Ch1 = 18,
    /// TIM2 更新（22）。
    Tim2Up = 22,
    /// I2C1 接收（33）。
    I2c1Rx = 33,
    /// I2C1 发送（34）。
    I2c1Tx = 34,
    /// SPI1 接收（37）。
    Spi1Rx = 37,
    /// SPI1 发送（38）。
    Spi1Tx = 38,
    /// USART1 接收（41）。
    Usart1Rx = 41,
    /// USART1 发送（42）。
    Usart1Tx = 42,
    /// USART2 接收（43）。
    Usart2Rx = 43,
    /// USART2 发送（44）。
    Usart2Tx = 44,
    /// SPI3 接收（61）。
    Spi3Rx = 61,
    /// SPI3 发送（62）。
    Spi3Tx = 62,
    /// USART6 接收（71）。
    Usart6Rx = 71,
    /// USART6 发送（72）。
    Usart6Tx = 72,
}

// ---- 寄存器 -----------------------------------------------------------------

const CR: u32 = 0x00;
const NDTR: u32 = 0x04;
const PAR: u32 = 0x08;
const MAR: u32 = 0x0C;
const FCR: u32 = 0x10;
const LISR: u32 = 0x00;
const HISR: u32 = 0x04;
const LIFCR: u32 = 0x08;
const HIFCR: u32 = 0x0C;

const SXCR_EN: u32 = 1 << 0;
const SXCR_DIR_SHIFT: u32 = 6;
/// `DIR=10`：内存到内存。
const SXCR_DIR_MEM2MEM: u32 = 0b10 << SXCR_DIR_SHIFT;
/// `DIR=01`：内存到外设（读内存、写外设）。
const SXCR_DIR_MEM2PERIPH: u32 = 0b01 << SXCR_DIR_SHIFT;
const SXCR_PINC: u32 = 1 << 9;
const SXCR_MINC: u32 = 1 << 10;
const SXCR_PSIZE_SHIFT: u32 = 11;
const SXCR_MSIZE_SHIFT: u32 = 13;

/// 每个 stream 在 `LISR/HISR` 里占 6 位。
const STREAM_FLAG_BITS: u32 = 6;
/// `FEIF`(0)、`DMEIF`(2)、`TEIF`(3)、`HTIF`(4)、`TCIF`(5) 的 6 位全掩码。
const STREAM_FLAG_MASK: u32 = 0b11_1101;
const FLAG_TCIF: u32 = 1 << 5;
const FLAG_TEIF: u32 = 1 << 3;
const FLAG_DMEIF: u32 = 1 << 2;
const FLAG_FEIF: u32 = 1 << 0;
/// Any error flag: `TEIF | DMEIF | FEIF`.
const FLAG_ERRORS: u32 = FLAG_TEIF | FLAG_DMEIF | FLAG_FEIF;

const DMAMUX_CCR: u32 = 0x00;
const DMAMUX_REQ_MASK: u32 = 0xFF;

/// 等待 `EN` 清零 / 传输完成的自旋上限。
const SPIN_LIMIT: u32 = 20_000_000;

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: DMA/DMAMUX 寄存器固定地址。
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

/// 数据宽度。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Byte,
    HalfWord,
    Word,
}

impl Size {
    fn code(self) -> u32 {
        match self {
            Size::Byte => 0,
            Size::HalfWord => 1,
            Size::Word => 2,
        }
    }

    fn bytes(self) -> usize {
        match self {
            Size::Byte => 1,
            Size::HalfWord => 2,
            Size::Word => 4,
        }
    }
}

/// DMA 错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DmaError {
    /// 参数不成立（stream 号越界、长度不一致、对齐/可达性不满足）。
    Config,
    /// 流没有在自旋上限内停下（`EN` 仍为 1）。
    Busy,
    /// 传输完成标志没有在自旋上限内置位。
    Timeout,
    /// 错误标志：`(flags, controller_index, stream_index)` —— `TEIF/DMEIF/FEIF` 之一。
    Transfer(u32),
}

/// 地址是否落在 DTCM（0x2000_0000..0x2002_0000，128 KiB）——DMA1/2 **不可达**。
#[inline]
pub fn in_dtcm(addr: usize) -> bool {
    (0x2000_0000..0x2002_0000).contains(&addr)
}

fn stream_base(ctrl: Controller, stream: u8) -> u32 {
    ctrl.base() + 0x10 + (stream as u32) * 0x20
}

fn mux_ccr_addr(ctrl: Controller, stream: u8) -> u32 {
    DMAMUX1_BASE + (ctrl.mux_channel_base() + stream as u32) * 4 + DMAMUX_CCR
}

/// 标志位在 `LISR/HISR` 中的移位：stream 0..3 → LISR，4..7 → HISR，组内 `(s%4)*6`。
fn flag_shift(stream: u8) -> u32 {
    (stream as u32 % 4) * STREAM_FLAG_BITS
}

fn flag_regs(ctrl: Controller, stream: u8) -> (u32, u32) {
    if stream < 4 {
        (ctrl.base() + LISR, ctrl.base() + LIFCR)
    } else {
        (ctrl.base() + HISR, ctrl.base() + HIFCR)
    }
}

/// 一个已启用的 DMA stream 句柄（`!Copy`）。
#[derive(Debug)]
pub struct Stream {
    ctrl: Controller,
    index: u8,
}

impl Stream {
    /// 取用 `ctrl` 的 `index`（0..=7）stream：打开控制器时钟、确保流处于停止态、清标志。
    pub fn new(ctrl: Controller, index: u8) -> Result<Stream, DmaError> {
        if index > 7 {
            return Err(DmaError::Config);
        }
        ctrl.peripheral().enable();
        let s = Stream { ctrl, index };
        // 保守：先关流并等 EN 清零（若它正在跑，说明配置前就被别的代码用了）。
        if s.is_enabled() {
            s.disable()?;
        }
        s.clear_flags();
        Ok(s)
    }

    /// 控制器。
    pub fn controller(&self) -> Controller {
        self.ctrl
    }

    /// stream 号（0..=7）。
    pub fn index(&self) -> u8 {
        self.index
    }

    fn base(&self) -> u32 {
        stream_base(self.ctrl, self.index)
    }

    /// 读回 `SxCR`（诊断）。
    pub fn cr(&self) -> u32 {
        rd(self.base() + CR)
    }

    /// 读回 `SxNDTR`（诊断）。
    pub fn ndtr(&self) -> u32 {
        rd(self.base() + NDTR)
    }

    /// 读回 `SxPAR`（诊断）。
    pub fn par(&self) -> u32 {
        rd(self.base() + PAR)
    }

    /// 读回 `SxMAR`（诊断）。
    pub fn mar(&self) -> u32 {
        rd(self.base() + MAR)
    }

    /// 读回 `SxFCR`（诊断）。
    pub fn fcr(&self) -> u32 {
        rd(self.base() + FCR)
    }

    /// 读回本 stream 的标志位（已右移到组内低位）：`TCIF`(5)/`HTIF`(4)/`TEIF`(3)/`DMEIF`(2)/`FEIF`(0)。
    pub fn flags(&self) -> u32 {
        let (isr, _) = flag_regs(self.ctrl, self.index);
        (rd(isr) >> flag_shift(self.index)) & STREAM_FLAG_MASK
    }

    /// 清本 stream 的全部标志（写 `LIFCR/HIFCR` 的 6 位组）。
    pub fn clear_flags(&self) {
        let (_, ifcr) = flag_regs(self.ctrl, self.index);
        wr(ifcr, STREAM_FLAG_MASK << flag_shift(self.index));
    }

    /// 流是否使能（`SxCR.EN`）。
    pub fn is_enabled(&self) -> bool {
        rd(self.base() + CR) & SXCR_EN != 0
    }

    /// 关闭流并等 `EN` 清零（有界自旋）。
    pub fn disable(&self) -> Result<(), DmaError> {
        let base = self.base();
        let v = rd(base + CR);
        wr(base + CR, v & !SXCR_EN);
        let mut n = 0u32;
        while rd(base + CR) & SXCR_EN != 0 {
            n = n.wrapping_add(1);
            if n >= SPIN_LIMIT {
                return Err(DmaError::Busy);
            }
            core::hint::spin_loop();
        }
        Ok(())
    }

    /// 设置 DMAMUX1 的本 stream 请求号（原始值，写 `DMAREQ_ID` 字段）。
    pub fn set_request(&self, request_id: u8) {
        let addr = mux_ccr_addr(self.ctrl, self.index);
        let v = rd(addr);
        wr(addr, (v & !DMAMUX_REQ_MASK) | (request_id as u32 & DMAMUX_REQ_MASK));
    }

    /// 用枚举设置请求号。
    pub fn set_request_enum(&self, request: Request) {
        self.set_request(request as u8);
    }

    /// 读回 DMAMUX1 的本 stream 请求号（诊断）。
    pub fn request_id(&self) -> u8 {
        (rd(mux_ccr_addr(self.ctrl, self.index)) & DMAMUX_REQ_MASK) as u8
    }

    /// 配置 `PAR`/`MAR`/`NDTR`（数值形式，供外设方向 DMA 与内部 mem2mem 共用）。
    pub fn set_addrs(&self, par: u32, mar: u32, ndtr: u16) {
        let base = self.base();
        wr(base + PAR, par);
        wr(base + MAR, mar);
        wr(base + NDTR, ndtr as u32);
    }

    /// 配置 CR 为**内存到内存**（`DIR=10`、`MINC|PINC`、指定数据宽度），并写 DMAMUX 请求 0。
    fn config_mem2mem(&self, size: Size) {
        let base = self.base();
        let cr = SXCR_DIR_MEM2MEM
            | SXCR_MINC
            | SXCR_PINC
            | (size.code() << SXCR_PSIZE_SHIFT)
            | (size.code() << SXCR_MSIZE_SHIFT);
        wr(base + CR, cr);
        self.set_request(Request::Mem2Mem as u8);
    }

    /// 阻塞的内存到内存拷贝（`size` 决定每次搬运的宽度；`units` 是单位数）。
    ///
    /// 返回前保证：流已关、标志已清。出错时也会尝试关流并清标志。
    pub fn mem2mem(
        &self,
        src: usize,
        dst: usize,
        units: u16,
        size: Size,
    ) -> Result<(), DmaError> {
        if units == 0 {
            return Err(DmaError::Config);
        }
        // 对齐：地址必须按单位宽度对齐（硬件不会帮你对齐）。
        let align = size.bytes();
        if src % align != 0 || dst % align != 0 {
            return Err(DmaError::Config);
        }
        if in_dtcm(src) || in_dtcm(dst) {
            return Err(DmaError::Config);
        }
        if self.is_enabled() {
            self.disable()?;
        }
        self.clear_flags();
        self.config_mem2mem(size);
        self.set_addrs(dst as u32, src as u32, units);
        let base = self.base();
        wr(base + CR, rd(base + CR) | SXCR_EN);
        // 轮询完成（TCIF）或错误（TEIF/DMEIF/FEIF）。
        let mut n = 0u32;
        let result = loop {
            let f = self.flags();
            if f & FLAG_TCIF != 0 {
                break Ok(());
            }
            if f & FLAG_ERRORS != 0 {
                break Err(DmaError::Transfer(f));
            }
            n = n.wrapping_add(1);
            if n >= SPIN_LIMIT {
                break Err(DmaError::Timeout);
            }
            core::hint::spin_loop();
        };
        // 收尾：关流（EN=0）、清标志。
        let _ = self.disable();
        self.clear_flags();
        result
    }

    /// 内存到内存的 32 位字拷贝（`hal::dma::MemCopy` 的平台实现路径）。
    pub fn mem_copy_words(&self, src: &[u32], dst: &mut [u32]) -> Result<(), DmaError> {
        if src.len() != dst.len() || src.is_empty() || src.len() > u16::MAX as usize {
            return Err(DmaError::Config);
        }
        self.mem2mem(
            src.as_ptr() as usize,
            dst.as_mut_ptr() as usize,
            src.len() as u16,
            Size::Word,
        )
    }

    /// 外设方向的配置入口（**未在外设驱动中使用**，见模块文档）：方向 `MemToPeriph`、
    /// 请求号 `request`、`PAR`=外设地址、`MAR`=内存地址、`NDTR`=单位数、`memsize`/`periphsize`。
    ///
    /// 只配置并启动，不轮询（调用方自己看 [`Stream::flags`]）。返回前不等待完成。
    pub fn start_periph(
        &self,
        request: Request,
        periph_addr: u32,
        mem_addr: u32,
        units: u16,
        mem_size: Size,
        periph_size: Size,
        mem_inc: bool,
    ) -> Result<(), DmaError> {
        if units == 0 {
            return Err(DmaError::Config);
        }
        if self.is_enabled() {
            self.disable()?;
        }
        self.clear_flags();
        let base = self.base();
        let mut cr = SXCR_DIR_MEM2PERIPH
            | (periph_size.code() << SXCR_PSIZE_SHIFT)
            | (mem_size.code() << SXCR_MSIZE_SHIFT);
        if mem_inc {
            cr |= SXCR_MINC;
        }
        wr(base + CR, cr);
        self.set_request(request as u8);
        self.set_addrs(periph_addr, mem_addr, units);
        wr(base + CR, rd(base + CR) | SXCR_EN);
        Ok(())
    }

    /// 等本 stream 的 `TCIF`（有界自旋）；错误或超时返回 `Err`。**不**关流。
    pub fn wait_complete(&self) -> Result<(), DmaError> {
        let mut n = 0u32;
        loop {
            let f = self.flags();
            if f & FLAG_TCIF != 0 {
                return Ok(());
            }
            if f & FLAG_ERRORS != 0 {
                return Err(DmaError::Transfer(f));
            }
            n = n.wrapping_add(1);
            if n >= SPIN_LIMIT {
                return Err(DmaError::Timeout);
            }
            core::hint::spin_loop();
        }
    }
}
