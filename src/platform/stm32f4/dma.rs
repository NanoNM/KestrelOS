//! H9：STM32F4 DMA 控制器驱动（DMA1/DMA2，流 + 通道，轮询标志）。
//!
//! # 寄存器事实（RM0090 §10）
//!
//! - 基址：DMA1 `0x4002_6000`、DMA2 `0x4002_6400`；RCC_AHB1ENR bit21 = DMA1EN、bit22 = DMA2EN；
//! - 全局寄存器：`LISR +0x00`、`HISR +0x04`、`LIFCR +0x08`、`HIFCR +0x0C`（写 1 清标志）；
//!   stream 0–3 的标志在 `LISx`，4–7 在 `HISx`；每个 stream 占 6 位：
//!   `FEIF bit0`、`DMEIF bit2`、`TEIF bit3`、`HTIF bit4`、`TCIF bit5`（相对 stream 组的偏移）；
//! - 每个 stream：`CR +0x10 + 0x18·n`、`NDTR +0x14 + 0x18·n`、`PAR +0x18 + 0x18·n`、
//!   `M0AR +0x1C + 0x18·n`、`M1AR +0x20 + 0x18·n`、`FCR +0x24 + 0x18·n`；
//! - `CR`：EN bit0、DMEIE bit1、TEIE bit2、HTIE bit3、TCIE bit4、DIR bits6..7（00 外设→内存、
//!   01 内存→外设、10 内存→内存）、CIRC bit8、PINC bit9、MINC bit10、PSIZE bits11..12、
//!   MSIZE bits13..14、PL bits16..17、MBURST bits23..24、PBURST bits21..22、CHSEL bits25..27。
//!
//! # 内存到内存
//!
//! 只有 **DMA2** 支持 `MEM2MEM`（RM0090 §10.3.3）。本模块的 [`mem_copy_words`] 用
//! `DIR=10`、`PINC=1`、`MINC=1`、`PAR=源`、`M0AR=目的`、32 位宽度、最高优先级，
//! 轮询 `TCIF` 完成、检查 `TEIF/FEIF/DMEIF`。缓冲区**必须在 SRAM**——CCM（0x1000_0000）
//! 不能被 DMA 访问（F407/F405 的启动栈与 RTT 缓冲在 CCM，别拿它们做 DMA 缓冲）。
//!
//! # 边界
//!
//! 外设方向的流配置（USART/SPI + DMA）已提供 [`configure`] 与 [`start`]/[`wait_done`]，
//! 但**尚未**接到具体外设（H6/H7 目前仍是轮询）；那部分等接器件/负载测试时再补，属
//! `NOT VERIFIED`。

use core::ptr::{read_volatile, write_volatile};

const RCC_AHB1ENR: u32 = 0x4002_3800 + 0x30;
const DMA1_BASE: u32 = 0x4002_6000;
const DMA2_BASE: u32 = 0x4002_6400;

const CR_EN: u32 = 1 << 0;
const CR_TCIE: u32 = 1 << 4;
const CR_DIR_M2M: u32 = 0b10 << 6;
const CR_CIRC: u32 = 1 << 8;
const CR_PINC: u32 = 1 << 9;
const CR_MINC: u32 = 1 << 10;
const CR_PSIZE_32: u32 = 0b10 << 11;
const CR_MSIZE_32: u32 = 0b10 << 13;
const CR_PL_HIGH: u32 = 0b10 << 16;

/// DMA 控制器（DMA1 / DMA2）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Controller {
    Dma1,
    Dma2,
}

impl Controller {
    fn base(self) -> u32 {
        match self {
            Controller::Dma1 => DMA1_BASE,
            Controller::Dma2 => DMA2_BASE,
        }
    }
    fn rcc_mask(self) -> u32 {
        match self {
            Controller::Dma1 => 1 << 21,
            Controller::Dma2 => 1 << 22,
        }
    }
}

/// 传输方向。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    PeripheralToMemory,
    MemoryToPeripheral,
    MemoryToMemory,
}

/// 传输宽度（`CR.PSIZE/MSIZE`；00 字节、01 半字、10 字）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Width {
    /// 8 位。
    Byte,
    /// 16 位。
    HalfWord,
    /// 32 位。
    Word,
}

impl Width {
    fn bits(self) -> u32 {
        match self {
            Width::Byte => 0b00,
            Width::HalfWord => 0b01,
            Width::Word => 0b10,
        }
    }
    /// 对齐要求（字节）。
    pub fn alignment(self) -> usize {
        match self {
            Width::Byte => 1,
            Width::HalfWord => 2,
            Width::Word => 4,
        }
    }
}

/// 流优先级（`CR.PL`：00 低、01 中、10 高、11 极高）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Priority {
    /// 低。
    Low,
    /// 中。
    Medium,
    /// 高。
    High,
    /// 极高。
    VeryHigh,
}

impl Priority {
    fn bits(self) -> u32 {
        match self {
            Priority::Low => 0b00,
            Priority::Medium => 0b01,
            Priority::High => 0b10,
            Priority::VeryHigh => 0b11,
        }
    }
}

/// 通用流配置（不含 `EN`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Config {
    /// 传输方向。
    pub dir: Dir,
    /// 外设地址自增（内存到内存模式的"源"按外设侧处理）。
    pub pinc: bool,
    /// 内存地址自增。
    pub minc: bool,
    /// 数据宽度（PSIZE = MSIZE = 本值）。
    pub width: Width,
    /// 循环模式（`CR.CIRC`）。**本仓库不提供循环传输 API**（配置位置位后需由调用方自行管理，
    /// 当前无调用者）—— 保留字段只为如实表达寄存器能力。
    pub circular: bool,
    /// 流优先级。
    pub priority: Priority,
    /// 传输项数（1..=0xFFFF；循环模式允许 0）。
    pub items: u32,
    /// 外设地址（`PAR`）。
    pub par: u32,
    /// 内存地址（`M0AR`）。
    pub m0ar: u32,
    /// 通道选择（0..=7，决定哪个外设请求能触发本流）。
    pub channel: u8,
    /// 传输完成中断使能（`CR.TCIE`）。本仓库不做 DMA 完成中断驱动，恒为 false。
    pub tc_ie: bool,
}

/// DMA 错误。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DmaError {
    /// stream 号非法（0..=7）或该控制器不支持此方向（内存到内存只有 DMA2）。
    Config,
    /// 等传输完成超时。
    Timeout,
    /// 传输错误（TEIF）/ FIFO 错误（FEIF）/ 直接模式错误（DMEIF）。
    Transfer(u32),
}

/// 一个 DMA 流的句柄。
// M1.2：句柄 `!Copy`/`!Clone`（唯一所有者）；平台驱动只保存寄存器视图。
#[derive(Debug)]
pub struct Stream {
    ctrl: Controller,
    index: u8,
}

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: DMA 寄存器固定地址；调用方已使能时钟。
    unsafe { read_volatile(addr as *const u32) }
}
#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

/// 打开 DMA 控制器时钟。
pub fn enable_controller(ctrl: Controller) {
    let v = rd(RCC_AHB1ENR);
    if v & ctrl.rcc_mask() == 0 {
        wr(RCC_AHB1ENR, v | ctrl.rcc_mask());
        for _ in 0..64 {
            core::hint::spin_loop();
        }
    }
}

impl Stream {
    /// 取得 `ctrl` 上的第 `index` 个流（0..=7）；越界返回 `None`。
    pub fn new(ctrl: Controller, index: u8) -> Option<Stream> {
        if index > 7 {
            return None;
        }
        Some(Stream { ctrl, index })
    }

    /// 状态寄存器地址（stream 0–3 用 LISR，4–7 用 HISR）。
    fn status_addr(&self) -> u32 {
        let base = self.ctrl.base();
        if self.index < 4 {
            base
        } else {
            base + 0x04
        }
    }

    /// 清标志寄存器地址（stream 0–3 用 LIFCR，4–7 用 HIFCR）。
    fn clear_addr(&self) -> u32 {
        let base = self.ctrl.base();
        if self.index < 4 {
            base + 0x08
        } else {
            base + 0x0C
        }
    }

    /// 本 stream 在状态寄存器里的 6 位组掩码。
    ///
    /// **寄存器事实（RM0090 §10.5.1/§10.5.2，M3-3 修正）**：低寄存器 `LISR/LIFCR` 的
    /// stream0..3 依次在 bit0/6/12/18；高寄存器 `HISR/HIFCR` 的 stream4/5 在 **bit0/6**，
    /// stream6/7 在 **bit16/22** —— bit12..15 是**保留位**，不是 stream6 的组。
    /// 之前按 `index%4` 一律算 `slot*6`，在 stream 6/7 上会读到/清掉错的位
    /// （症状：MEM2MEM 拷贝数据搬完但 `wait_done` 永远看不到 TCIF → `Err(Timeout)`；
    /// 以及 USART1 TX 用的 stream7 被判"TCIF 不置位"）。
    fn flag_mask(&self) -> (u32, u32) {
        let shift = if self.index < 4 {
            // 低寄存器 `LISR/LIFCR`：stream0..3 依次在 bit0/6/12/18。
            (self.index as u32) * 6
        } else {
            // 高寄存器 `HISR/HIFCR`：stream4/5 在 bit0/6，stream6/7 在 **bit16/22**（bit12..15 保留）。
            let slot = (self.index - 4) as u32;
            if slot < 2 { slot * 6 } else { 16 + (slot - 2) * 6 }
        };
        // 组内：bit0 FE、bit2 DME、bit3 TE、bit4 HT、bit5 TC；清标志时要把 6 位整体写 1。
        (shift, 0b11_1111 << shift)
    }

    fn cr_addr(&self) -> u32 {
        self.ctrl.base() + 0x10 + 0x18 * (self.index as u32)
    }
    fn ndtr_addr(&self) -> u32 {
        self.ctrl.base() + 0x14 + 0x18 * (self.index as u32)
    }
    fn par_addr(&self) -> u32 {
        self.ctrl.base() + 0x18 + 0x18 * (self.index as u32)
    }
    fn m0ar_addr(&self) -> u32 {
        self.ctrl.base() + 0x1C + 0x18 * (self.index as u32)
    }
    fn fcr_addr(&self) -> u32 {
        self.ctrl.base() + 0x24 + 0x18 * (self.index as u32)
    }

    /// 读回 `CR`。
    pub fn cr(&self) -> u32 {
        rd(self.cr_addr())
    }
    /// 读回剩余传输项数 `NDTR`。
    pub fn ndtr(&self) -> u32 {
        rd(self.ndtr_addr())
    }
    /// 读回外设地址 `PAR`。
    pub fn par(&self) -> u32 {
        rd(self.par_addr())
    }
    /// 读回内存地址 `M0AR`。
    pub fn m0ar(&self) -> u32 {
        rd(self.m0ar_addr())
    }
    /// 读回 FIFO 控制 `FCR`。
    pub fn fcr(&self) -> u32 {
        rd(self.fcr_addr())
    }
    /// 读回本流的 6 位标志（返回原始位图，低 6 位有效：FE/DME/TE/HT/TC）。
    pub fn flags(&self) -> u32 {
        let (shift, _) = self.flag_mask();
        (rd(self.status_addr()) >> shift) & 0b11_1111
    }
    /// 清本流的全部标志（写 1 到 LIFCR/HIFCR 对应 6 位）。
    pub fn clear_flags(&self) {
        let (_, clear) = self.flag_mask();
        wr(self.clear_addr(), clear);
    }
    /// 使能流（`CR.EN=1`）。
    pub fn enable(&self) {
        wr(self.cr_addr(), rd(self.cr_addr()) | CR_EN);
    }
    /// 关闭流并清标志。
    pub fn disable(&self) {
        wr(self.cr_addr(), rd(self.cr_addr()) & !CR_EN);
        self.clear_flags();
    }

    /// 通用配置（M2-04）：按 [`Config`] 写 `CR`（不含 EN）、`NDTR`、`PAR`、`M0AR`、`FCR=0`。
    ///
    /// 校验（先于任何寄存器写）：流未使能、`items` 范围、通道 0..=7、内存/外设地址按宽度对齐。
    /// 内存到内存只有 DMA2 支持（RM0090 §10.3.3）→ DMA1 返回 `Config`。
    pub fn configure_ex(&self, cfg: &Config) -> Result<(), DmaError> {
        if self.cr() & CR_EN != 0 {
            return Err(DmaError::Config);
        }
        if cfg.channel > 7 {
            return Err(DmaError::Config);
        }
        if cfg.circular {
            if cfg.items > 0xFFFF {
                return Err(DmaError::Config);
            }
        } else if cfg.items == 0 || cfg.items > 0xFFFF {
            return Err(DmaError::Config);
        }
        if matches!(cfg.dir, Dir::MemoryToMemory) && self.ctrl != Controller::Dma2 {
            return Err(DmaError::Config);
        }
        let align = cfg.width.alignment();
        if (cfg.m0ar as usize) % align != 0 {
            return Err(DmaError::Config);
        }
        if cfg.pinc && (cfg.par as usize) % align != 0 {
            return Err(DmaError::Config);
        }
        let mut cr = (cfg.width.bits() << 11)
            | (cfg.width.bits() << 13)
            | (cfg.priority.bits() << 16)
            | (((cfg.channel as u32) & 0b111) << 25);
        cr |= match cfg.dir {
            Dir::PeripheralToMemory => 0b00 << 6,
            Dir::MemoryToPeripheral => 0b01 << 6,
            Dir::MemoryToMemory => CR_DIR_M2M,
        };
        if cfg.pinc {
            cr |= CR_PINC;
        }
        if cfg.minc {
            cr |= CR_MINC;
        }
        if cfg.circular {
            cr |= CR_CIRC;
        }
        if cfg.tc_ie {
            cr |= CR_TCIE;
        }
        wr(self.cr_addr(), cr);
        wr(self.ndtr_addr(), cfg.items & 0xFFFF);
        wr(self.par_addr(), cfg.par);
        wr(self.m0ar_addr(), cfg.m0ar);
        wr(self.fcr_addr(), 0);
        self.clear_flags();
        Ok(())
    }

    /// 中止本流（M2-04）：清 `EN` → 有界等 `EN` 读回 0 → 清全部标志。幂等。
    pub fn abort(&self, spin_limit: u32) {
        let _ = self.abort_checked(spin_limit);
    }

    /// M3-3：中止本流并**报告是否真的停下**。
    ///
    /// 清 `EN` → 有界等 `EN` 读回 0 → 清全部标志；上限内 `EN` 仍未清零则返回
    /// `Err(DmaError::Timeout)`（旧 [`Stream::abort`] 的静默忽略不适用于回收/错误路径的判定）。
    /// 标志始终会被清掉，使流回到可再次配置的状态。
    pub fn abort_checked(&self, spin_limit: u32) -> Result<(), DmaError> {
        wr(self.cr_addr(), rd(self.cr_addr()) & !CR_EN);
        let mut n = 0u32;
        while self.cr() & CR_EN != 0 {
            n = n.wrapping_add(1);
            if n >= spin_limit {
                self.clear_flags();
                return Err(DmaError::Timeout);
            }
            core::hint::spin_loop();
        }
        self.clear_flags();
        Ok(())
    }

    /// 通用配置（兼容封装）：固定 32 位宽、直接模式、最高优先级、TCIE。请优先用 [`Stream::configure_ex`]。
    ///
    /// `dir`/`pinc`/`minc`/`channel` 由调用方给出（接外设时 channel 决定哪个外设请求）。
    pub fn configure(
        &self,
        dir: Dir,
        pinc: bool,
        minc: bool,
        items: u32,
        par: u32,
        m0ar: u32,
        channel: u8,
    ) -> Result<(), DmaError> {
        if self.cr() & CR_EN != 0 {
            return Err(DmaError::Config);
        }
        let mut cr = CR_PSIZE_32 | CR_MSIZE_32 | CR_PL_HIGH | CR_TCIE;
        cr |= match dir {
            Dir::PeripheralToMemory => 0b00 << 6,
            Dir::MemoryToPeripheral => 0b01 << 6,
            Dir::MemoryToMemory => CR_DIR_M2M,
        };
        if pinc {
            cr |= CR_PINC;
        }
        if minc {
            cr |= CR_MINC;
        }
        cr |= ((channel as u32) & 0b111) << 25;
        wr(self.cr_addr(), cr);
        wr(self.ndtr_addr(), items & 0xFFFF);
        wr(self.par_addr(), par);
        wr(self.m0ar_addr(), m0ar);
        wr(self.fcr_addr(), 0);
        self.clear_flags();
        Ok(())
    }

    /// 等本流完成（`TCIF`）。超时或错误返回 `Err`；完成后清标志。
    pub fn wait_done(&self, spin_limit: u32) -> Result<(), DmaError> {
        let mut n = 0u32;
        loop {
            let f = self.flags();
            // 位定义（组内）：bit0 FE、bit2 DME、bit3 TE、bit4 HT、bit5 TC；
            // 换算到本模块 mask 里同样是这 5 个位（bit1 保留）。
            if f & ((1 << 3) | (1 << 0) | (1 << 2)) != 0 {
                let err = f;
                self.disable();
                return Err(DmaError::Transfer(err));
            }
            if f & (1 << 5) != 0 {
                self.disable();
                return Ok(());
            }
            n = n.wrapping_add(1);
            if n >= spin_limit {
                self.disable();
                return Err(DmaError::Timeout);
            }
            core::hint::spin_loop();
        }
    }
}

/// H9 自检/通用：用 DMA 在 SRAM 内做一次**内存到内存**拷贝（`words` 个 32 位字）。
///
/// 只有 DMA2 支持 `MEM2MEM`；DMA1 请求该方向返回 `DmaError::Config`。
/// 完成后源/目的缓冲内容与标志由调用方检查（本函数只负责搬运与错误判定）。
pub fn mem_copy_words(
    stream: &Stream,
    src: usize,
    dst: usize,
    words: usize,
) -> Result<(), DmaError> {
    if words == 0 || words > 0xFFFF {
        return Err(DmaError::Config);
    }
    if stream.ctrl != Controller::Dma2 {
        return Err(DmaError::Config);
    }
    enable_controller(stream.ctrl);
    stream.disable();
    // MEM2MEM：PAR = 源，M0AR = 目的（RM0090 §10.3.3）。
    stream.configure(
        Dir::MemoryToMemory,
        true,
        true,
        words as u32,
        src as u32,
        dst as u32,
        0,
    )?;
    stream.enable();
    stream.wait_done(5_000_000)
}

/// 诊断：给定地址是否落在不能被 DMA 访问的 CCM（0x1000_0000..0x1001_0000）。
pub fn in_ccm(addr: usize) -> bool {
    (0x1000_0000..0x1001_0000).contains(&addr)
}
