//! HAL 的 STM32F4 平台实现（把 H4–H9 的寄存器驱动包成 `embedded-hal` / 自研 trait）。
//!
//! 只在 `arch-armv7m` + STM32F4 平台下编译。本模块是**特权代码**（KI-001）：非特权任务不能直接
//! 用它，只能通过内核提供的受控路径。
//!
//! # 所有权（M1.2）
//!
//! 本模块的句柄都是**唯一所有者**：`!Copy`/`!Clone`，构造时占用物理资源（GPIO 引脚 / 外设引脚 /
//! DMA stream / IRQ 线），`Drop` 时释放占用。因此"同一资源被两个所有者持有"在类型层就写不出来；
//! 绕过类型层直接构造的误用会撞上运行期注册表（[`super::pin::PinClaim`]、[`super::dma::StreamClaim`]、
//! [`super::irq::Claim`]）而得到 `Err(HalError::Config)`。详见
//! `docs/architecture/m1-2-ownership-design.md`。
//!
//! | 类型 | 实现的 trait | 底层 |
//! | --- | --- | --- |
//! | [`GpioOutput`] | `digital::{OutputPin, StatefulOutputPin}` | [`crate::platform::gpio`]（占用 1 个引脚） |
//! | [`GpioInput`] | `digital::InputPin` | [`crate::platform::gpio`]（占用 1 个引脚） |
//! | [`Spi`] | `spi::SpiBus<u8>` | `platform::stm32f4::spi`（H7，占用 SCK/MISO/MOSI 三个引脚） |
//! | [`SpiDeviceCs`]（[`spi_device`]） | `spi::SpiDevice<u8>`（总线 + [`GpioOutput`] 片选 + `DwtDelay`） | `hal::spi::CsSpiDevice` 组合（总线独占） |
//! | [`I2c`] | `i2c::I2c<SevenBitAddress>` | `platform::stm32f4::i2c`（H8，占用 SCL/SDA 两个引脚） |
//! | [`Serial`] | [`super::serial::{Read, Write}`] | `platform::stm32f4::uart`（H6，占用 TX/RX 两个引脚） |
//! | [`DwtDelay`] | `delay::DelayNs` | `platform::cycles()`（DWT） |
//! | [`DmaMem2Mem`] | [`super::dma::MemCopy`] | `platform::stm32f4::dma`（H9，仅 DMA2 MEM2MEM，占用 1 个 stream） |
//! | [`IrqLine`] | （无 trait；`Claim` 占用 + NVIC 操作） | [`crate::arch::armv7m::nvic`]（H5，占用 1 条 IRQ 线） |

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use crate::arch::armv7m::nvic;
use crate::platform::stm32f4::{dma, exti, i2c, spi, timer, uart};
use crate::platform::{Pin, Port, gpio};

use super::HalError;
use super::block as hal_block;
use super::dma as hal_dma;
use super::irq as hal_irq;
use super::pin::{PeripheralClaim, PeripheralKind, PinClaim};
use super::reclaim::{Releaser, Tracked};
use super::serial;

/// 把抽象引脚翻译成注册表键并占用（M1.2）。
fn claim_pin(pin: Pin) -> Result<PinClaim, HalError> {
    PinClaim::claim(pin.port.index() as u8, pin.number)
}

// ===========================================================================
// M2-09：任务终止回收的键与释放函数（见 `hal::reclaim`）
// ===========================================================================

/// 把 4 个字节打包成 32 位回收键（低字节在前）。
fn pack(b: [u8; 4]) -> u32 {
    (b[0] as u32) | ((b[1] as u32) << 8) | ((b[2] as u32) << 16) | ((b[3] as u32) << 24)
}

/// 取回收键的第 `i` 个字节（0..3）。
fn key_byte(key: u32, i: u32) -> u8 {
    (key >> (8 * i)) as u8
}

/// 引脚的紧凑编码：高 4 位 = 端口下标（A=0），低 4 位 = 引脚号。
fn pin_code(pin: Pin) -> u8 {
    ((pin.port.index() as u8) << 4) | (pin.number & 0x0F)
}

/// 从紧凑编码还原 `(port_index, pin_number)`。
fn code_parts(code: u8) -> (u8, u8) {
    (code >> 4, code & 0x0F)
}

/// 把 `(port_index, pin_number)` 转回抽象 `Pin`（仅在合法范围内调用）。
fn pin_of(port: u8, number: u8) -> Option<Pin> {
    let port = match port {
        0 => crate::platform::Port::A,
        1 => crate::platform::Port::B,
        2 => crate::platform::Port::C,
        3 => crate::platform::Port::D,
        4 => crate::platform::Port::E,
        5 => crate::platform::Port::F,
        6 => crate::platform::Port::G,
        7 => crate::platform::Port::H,
        8 => crate::platform::Port::I,
        _ => return None,
    };
    Some(Pin::new(port, number))
}

/// 回收：引脚（deinit 为高阻模拟输入 + 清占用位）。键 = `[code,0,0,0]`，`code` 为引脚紧凑编码。
fn release_pin(key: u32) {
    let (port, pin) = code_parts(key_byte(key, 0));
    if let Some(p) = pin_of(port, pin) {
        gpio::deinit(p);
    }
    super::pin::raw_release_pin(port, pin);
}

/// 回收：SPI 实例 + 3 引脚。键 = `[inst, sck_code, miso_code, mosi_code]`。
fn release_spi(key: u32) {
    let inst = key_byte(key, 0);
    let inst_enum = match inst {
        0 => spi::Instance::Spi1,
        1 => spi::Instance::Spi2,
        _ => spi::Instance::Spi3,
    };
    spi::force_deinit(inst_enum);
    super::pin::raw_release_peripheral(PeripheralKind::Spi, inst);
    for i in 1..4u32 {
        let (port, pin) = code_parts(key_byte(key, i));
        if let Some(p) = pin_of(port, pin) {
            gpio::deinit(p);
        }
        super::pin::raw_release_pin(port, pin);
    }
}

/// 回收：I2C 实例 + 2 引脚。键 = `[inst, scl_code, sda_code, 0]`。
fn release_i2c(key: u32) {
    let inst = key_byte(key, 0);
    let inst_enum = match inst {
        0 => i2c::Instance::I2c1,
        1 => i2c::Instance::I2c2,
        _ => i2c::Instance::I2c3,
    };
    i2c::force_deinit(inst_enum);
    super::pin::raw_release_peripheral(PeripheralKind::I2c, inst);
    for i in 1..3u32 {
        let (port, pin) = code_parts(key_byte(key, i));
        if let Some(p) = pin_of(port, pin) {
            gpio::deinit(p);
        }
        super::pin::raw_release_pin(port, pin);
    }
}

/// 回收：USART 实例 + 2 引脚 +（若曾启用）IRQ。键 = `[inst, tx_code, rx_code, 0]`。
fn release_serial(key: u32) {
    let inst = key_byte(key, 0);
    let inst_enum = match inst {
        0 => uart::Instance::Usart1,
        1 => uart::Instance::Usart2,
        _ => uart::Instance::Usart3,
    };
    let irq = inst_enum.irq();
    // 先关中断源与 NVIC，清挂起，再卸 handler，避免"已使能但无人处理"。
    uart::irq_set_enables(inst_enum, false, false);
    uart::force_dma_off(inst_enum);
    nvic::disable(irq);
    nvic::clear_pending(irq);
    crate::arch::armv7m::irq::take_handler(irq);
    super::irq::raw_release_claim(irq);
    uart::force_deinit(inst_enum);
    super::pin::raw_release_peripheral(PeripheralKind::Usart, inst);
    // 清该实例的静态环（任务已终止，无并发访问者）。
    RX_RINGS[inst as usize].clear();
    TX_RINGS[inst as usize].clear();
    RX_ERRORS[inst as usize].store(0, Ordering::Relaxed);
    TX_ACTIVE[inst as usize].store(false, Ordering::Relaxed);
    RX_IRQ_ON[inst as usize].store(false, Ordering::Relaxed);
    for i in 1..3u32 {
        let (port, pin) = code_parts(key_byte(key, i));
        if let Some(p) = pin_of(port, pin) {
            gpio::deinit(p);
        }
        super::pin::raw_release_pin(port, pin);
    }
}

/// 回收：SPI1 的 DMA 流对（均在 DMA2，通道 3）。键 = `[tx_stream, rx_stream, 0, 0]`。
fn release_spi_dma(key: u32) {
    let tx = key_byte(key, 0);
    let rx = key_byte(key, 1);
    for st in [tx, rx] {
        if let Some(s) = dma::Stream::new(dma::Controller::Dma2, st) {
            s.abort(1_000_000);
        }
        super::dma::raw_release_stream(hal_dma::CONTROLLER_DMA2, st);
    }
    spi::force_deinit(spi::Instance::Spi1);
}

/// 回收：USART1 的 DMA 流对（均在 DMA2，通道 4）。键 = `[tx_stream, rx_stream, 0, 0]`。
fn release_serial_dma(key: u32) {
    let tx = key_byte(key, 0);
    let rx = key_byte(key, 1);
    uart::force_dma_off(uart::Instance::Usart1);
    for st in [tx, rx] {
        if let Some(s) = dma::Stream::new(dma::Controller::Dma2, st) {
            s.abort(1_000_000);
        }
        super::dma::raw_release_stream(hal_dma::CONTROLLER_DMA2, st);
    }
}

/// 回收：DMA stream。键 = `[controller, stream, periph_kind, inst]`。
/// `periph_kind`：0 = 无、1 = SPI、2 = USART。会中止流并清外设的 DMA 请求位。
fn release_stream(key: u32) {
    let ctrl = key_byte(key, 0);
    let stream = key_byte(key, 1);
    let kind = key_byte(key, 2);
    let inst = key_byte(key, 3);
    let controller = if ctrl == 0 {
        dma::Controller::Dma1
    } else {
        dma::Controller::Dma2
    };
    if let Some(st) = dma::Stream::new(controller, stream) {
        st.abort(1_000_000);
    }
    match kind {
        1 => {
            if let Some(i) = spi_instance(inst) {
                spi::force_deinit(i);
            }
        }
        2 => {
            let u = if inst == 0 {
                uart::Instance::Usart1
            } else if inst == 1 {
                uart::Instance::Usart2
            } else {
                uart::Instance::Usart3
            };
            uart::force_dma_off(u);
        }
        _ => {}
    }
    super::dma::raw_release_stream(ctrl, stream);
}

fn spi_instance(inst: u8) -> Option<spi::Instance> {
    match inst {
        0 => Some(spi::Instance::Spi1),
        1 => Some(spi::Instance::Spi2),
        2 => Some(spi::Instance::Spi3),
        _ => None,
    }
}

/// 回收：独立 IRQ 线（卸 handler、关 NVIC、清挂起、清占用）。键 = `[irq_lo, irq_hi, 0, 0]`。
fn release_irq(key: u32) {
    let irq = (key_byte(key, 0) as u16) | ((key_byte(key, 1) as u16) << 8);
    nvic::disable(irq);
    nvic::clear_pending(irq);
    crate::arch::armv7m::irq::take_handler(irq);
    super::irq::raw_release_claim(irq);
}

/// 回收：EXTI 线（mask + 清挂起）。键 = `[line,0,0,0]`。引脚由 `GpioInput` 自己的 token 释放。
fn release_exti(key: u32) {
    let line = key_byte(key, 0);
    exti::force_deinit(line);
}

/// 回收：MEM2MEM 流。键 = `[controller, stream, 0, 0]`。
fn release_mem_dma(key: u32) {
    let ctrl = key_byte(key, 0);
    let stream = key_byte(key, 1);
    let controller = if ctrl == 0 {
        dma::Controller::Dma1
    } else {
        dma::Controller::Dma2
    };
    if let Some(s) = dma::Stream::new(controller, stream) {
        s.abort(1_000_000);
    }
    super::dma::raw_release_stream(ctrl, stream);
}

/// 回收：硬件定时器（实例 + IRQ）。键 = `[inst_idx,0,0,0]`。
fn release_timer(key: u32) {
    let idx = key_byte(key, 0);
    let inst = match idx {
        0 => timer::Instance::Tim2,
        1 => timer::Instance::Tim3,
        2 => timer::Instance::Tim4,
        _ => timer::Instance::Tim5,
    };
    let irq = inst.irq();
    timer::Timer::force_deinit(inst);
    nvic::disable(irq);
    nvic::clear_pending(irq);
    crate::arch::armv7m::irq::take_handler(irq);
    super::irq::raw_release_claim(irq);
    super::pin::raw_release_peripheral(PeripheralKind::Timer, idx);
    TIMER_FIRES[idx as usize].store(0, Ordering::Relaxed);
    TIMER_CALLBACK[idx as usize].store(0, Ordering::Relaxed);
}

/// 登记一条回收记录（调度器启动前/表满/ISR 中返回 `None`，句柄照常工作）。
fn track(key: u32, release: Releaser) -> Option<Tracked> {
    Tracked::register(key, release)
}

/// DMA 可达性检查：切片 `[ptr, ptr+len)` 必须全部落在 SRAM 且不触碰 CCM（RM0090 §2.1.10）。
fn dma_range_ok(ptr: *const u8, len: usize) -> bool {
    let start = ptr as usize;
    let end = start.saturating_add(len);
    !dma::in_ccm(start) && (len == 0 || !dma::in_ccm(end - 1))
}

// ============================ GPIO ============================

/// HAL GPIO **输出**引脚：占用一个物理引脚（`PinClaim`），实现
/// `digital::{OutputPin, StatefulOutputPin}`。
///
/// `!Copy`/`!Clone`：同一引脚同一时刻只有一个 `GpioOutput`/`GpioInput`。要改变方向请用
/// [`GpioOutput::into_input`] / [`GpioInput::into_output`]（消费旧句柄、保留同一个占用）。
pub struct GpioOutput {
    pin: Pin,
    claim: PinClaim,
    /// M2-09：任务终止回收记录（调度器启动前创建的句柄为 `None`）。
    reclaim: Option<Tracked>,
}

impl GpioOutput {
    /// 占用 `pin` 并配置为推挽输出，初值 `initial_high`。
    ///
    /// 失败：引脚已被占用、或平台没有该引脚（QEMU）→ `Err(HalError::Config)`（不占用任何资源）。
    pub fn new(pin: Pin, initial_high: bool) -> Result<Self, HalError> {
        let claim = claim_pin(pin)?;
        if !gpio::init_output(pin) {
            return Err(HalError::Config);
        }
        gpio::write(pin, initial_high);
        let reclaim = track(
            pack([pin_code(pin), 0, 0, 0]),
            release_pin,
        );
        Ok(Self { pin, claim, reclaim })
    }

    /// 占用 `pin` 并配置为**开漏输出**（OTYPER=1），初值 `initial_high`；低速（OSPEEDR=00）。
    ///
    /// 开漏输出高电平时引脚不主动驱动，需要外部上拉（电平位移/线与总线用）。`is_set_high`
    /// 读回的是 ODR 锁存值，不是引脚实际电平。
    pub fn new_open_drain(pin: Pin, initial_high: bool) -> Result<Self, HalError> {
        let claim = claim_pin(pin)?;
        if !gpio::init_output_open_drain(pin) {
            return Err(HalError::Config);
        }
        gpio::write(pin, initial_high);
        let reclaim = track(
            pack([pin_code(pin), 0, 0, 0]),
            release_pin,
        );
        Ok(Self { pin, claim, reclaim })
    }
    /// 底层抽象引脚标号。
    pub fn pin(&self) -> Pin {
        self.pin
    }
    /// 转换为输入（**保留同一个引脚占用**，不会出现"释放后被第三方抢走"的窗口）。
    ///
    /// 转换失败（平台没有该引脚）时句柄被消费、占用被释放，引脚回到未占用状态。
    pub fn into_input(self, pull: gpio::Pull) -> Result<GpioInput, HalError> {
        let GpioOutput {
            pin,
            claim,
            reclaim,
        } = self;
        if !gpio::init_input(pin, pull) {
            return Err(HalError::Config);
        }
        Ok(GpioInput {
            pin,
            claim,
            reclaim,
        })
    }

    /// 显式关闭（M2-09）：把引脚恢复为高阻模拟输入、释放占用与回收记录。
    pub fn close(self) -> Result<(), HalError> {
        let key = pack([pin_code(self.pin), 0, 0, 0]);
        crate::kernel::port::critical(|| release_pin(key));
        core::mem::forget(self);
        Ok(())
    }
}

impl super::reclaim::TrackedResource for GpioOutput {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

/// `spi::Instance` → 实例序号（SPI1=0..SPI3=2）。
fn spi_instance_index(inst: spi::Instance) -> u8 {
    match inst {
        spi::Instance::Spi1 => 0,
        spi::Instance::Spi2 => 1,
        spi::Instance::Spi3 => 2,
    }
}
/// `i2c::Instance` → 实例序号（I2C1=0..I2C3=2）。
fn i2c_instance_index(inst: i2c::Instance) -> u8 {
    match inst {
        i2c::Instance::I2c1 => 0,
        i2c::Instance::I2c2 => 1,
        i2c::Instance::I2c3 => 2,
    }
}
/// `uart::Instance` → 实例序号（USART1=0..USART3=2）。
fn uart_instance_index(inst: uart::Instance) -> u8 {
    match inst {
        uart::Instance::Usart1 => 0,
        uart::Instance::Usart2 => 1,
        uart::Instance::Usart3 => 2,
    }
}

impl embedded_hal::digital::ErrorType for GpioOutput {
    type Error = HalError;
}

impl embedded_hal::digital::OutputPin for GpioOutput {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        gpio::write(self.pin(), false);
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        gpio::write(self.pin(), true);
        Ok(())
    }
}

impl embedded_hal::digital::StatefulOutputPin for GpioOutput {
    fn is_set_high(&mut self) -> Result<bool, Self::Error> {
        gpio::read_output(self.pin()).ok_or(HalError::Unsupported)
    }
    fn is_set_low(&mut self) -> Result<bool, Self::Error> {
        match gpio::read_output(self.pin()) {
            Some(v) => Ok(!v),
            None => Err(HalError::Unsupported),
        }
    }
}

/// HAL GPIO **输入**引脚：占用一个物理引脚（`PinClaim`），实现 `digital::InputPin`。
pub struct GpioInput {
    pin: Pin,
    claim: PinClaim,
    reclaim: Option<Tracked>,
}

impl GpioInput {
    /// 占用 `pin` 并配置为输入（带上下拉）。
    pub fn new(pin: Pin, pull: gpio::Pull) -> Result<Self, HalError> {
        let claim = claim_pin(pin)?;
        if !gpio::init_input(pin, pull) {
            return Err(HalError::Config);
        }
        let reclaim = track(
            pack([pin_code(pin), 0, 0, 0]),
            release_pin,
        );
        Ok(Self {
            pin,
            claim,
            reclaim,
        })
    }
    /// 底层抽象引脚标号。
    pub fn pin(&self) -> Pin {
        self.pin
    }
    /// 转换为输出（保留同一个引脚占用）；失败时句柄被消费、占用被释放。
    pub fn into_output(self, initial_high: bool) -> Result<GpioOutput, HalError> {
        let GpioInput {
            pin,
            claim,
            reclaim,
        } = self;
        if !gpio::init_output(pin) {
            return Err(HalError::Config);
        }
        gpio::write(pin, initial_high);
        Ok(GpioOutput {
            pin,
            claim,
            reclaim,
        })
    }

    /// 显式关闭（M2-09）：把引脚恢复为高阻模拟输入、释放占用与回收记录。
    pub fn close(self) -> Result<(), HalError> {
        let key = pack([pin_code(self.pin), 0, 0, 0]);
        crate::kernel::port::critical(|| release_pin(key));
        core::mem::forget(self);
        Ok(())
    }
}

impl super::reclaim::TrackedResource for GpioInput {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

impl embedded_hal::digital::ErrorType for GpioInput {
    type Error = HalError;
}

impl embedded_hal::digital::InputPin for GpioInput {
    fn is_high(&mut self) -> Result<bool, Self::Error> {
        gpio::read(self.pin()).ok_or(HalError::Unsupported)
    }
    fn is_low(&mut self) -> Result<bool, Self::Error> {
        match gpio::read(self.pin()) {
            Some(v) => Ok(!v),
            None => Err(HalError::Unsupported),
        }
    }
}

// ============================ SPI ============================

/// HAL SPI 主机总线（全双工，8 位帧）。`!Copy`/`!Clone`：总线只有一个所有者。
///
/// 构造时占用 SCK/MISO/MOSI 三个引脚（`PinClaim`）；同一引脚第二次 `init` 会因引脚已被占用而
/// 返回 `Err(HalError::Config)`（不再出现 M1 那样"两次初始化同一 SPI1"的静默破坏）。
pub struct Spi {
    bus: spi::Spi,
    claims: [PinClaim; 3],
    instance: PeripheralClaim,
    inst: spi::Instance,
    data_bits: u8,
    reclaim: Option<Tracked>,
    /// M2-04：首次 `transfer_dma` 时才占用 DMA 流（仅 SPI1：DMA2 stream3 TX / stream2 RX，ch3）。
    dma_tx: Option<hal_dma::StreamClaim>,
    dma_rx: Option<hal_dma::StreamClaim>,
    dma_reclaim: Option<Tracked>,
    /// 最近一次 `transfer_dma` 的 `[tx_flags, rx_flags, tx_ndtr, rx_ndtr]`（诊断）。
    last_dma_flags: [u32; 4],
}

impl core::fmt::Debug for Spi {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Spi")
            .field("inst", &self.inst)
            .field("data_bits", &self.data_bits)
            .finish()
    }
}

impl Spi {
    /// 用 H7 驱动初始化 SPI（引脚复用由本函数完成：AF5 推挽）。占用实例与 SCK/MISO/MOSI 三个引脚。
    pub fn init(
        inst: spi::Instance,
        sck: Pin,
        miso: Pin,
        mosi: Pin,
        cfg: spi::Config,
    ) -> Result<Self, HalError> {
        let idx = spi_instance_index(inst);
        let instance = PeripheralClaim::claim(PeripheralKind::Spi, idx)?;
        let claims = [claim_pin(sck)?, claim_pin(miso)?, claim_pin(mosi)?];
        let bus = spi::init(inst, sck, miso, mosi, cfg).map_err(|e| match e {
            spi::SpiError::Pin | spi::SpiError::Config => HalError::Config,
            spi::SpiError::Timeout => HalError::Timeout,
            spi::SpiError::Hardware => HalError::Bus,
        })?;
        let reclaim = track(
            pack([idx, pin_code(sck), pin_code(miso), pin_code(mosi)]),
            release_spi,
        );
        Ok(Self {
            bus,
            claims,
            instance,
            inst,
            data_bits: cfg.data_bits,
            reclaim,
            dma_tx: None,
            dma_rx: None,
            dma_reclaim: None,
            last_dma_flags: [0; 4],
        })
    }
    /// 诊断：最近一次 `transfer_dma` 的 `[tx_flags, rx_flags, tx_ndtr, rx_ndtr]`。
    pub fn last_dma_flags(&self) -> [u32; 4] {
        self.last_dma_flags
    }
    /// 读回 `CR1`（诊断）。
    pub fn cr1(&self) -> u32 {
        self.bus.cr1()
    }
    /// 读回 `CR2`（诊断）：bit1 `TXDMAEN` / bit0 `RXDMAEN` 是外设侧 DMA 请求位（M3-3 错误路径核对用）。
    pub fn cr2(&self) -> u32 {
        self.bus.cr2()
    }
    /// 是否已占用 DMA 流对（诊断）。
    pub fn dma_claimed(&self) -> bool {
        self.dma_tx.is_some() && self.dma_rx.is_some()
    }
    /// 读回实际 SCK 频率（诊断）。
    pub fn clock_hz(&self) -> u32 {
        self.bus.clock_hz()
    }
    /// 当前帧位宽（8 或 16）。
    pub fn data_bits(&self) -> u8 {
        self.data_bits
    }
    /// 16 位帧交换（仅 `data_bits == 16`；否则 `Err(Config)`）。
    pub fn transfer_word(&mut self, word: u16) -> Result<u16, HalError> {
        if self.data_bits != 16 {
            return Err(HalError::Config);
        }
        self.bus.transfer_word(word).map_err(|e| match e {
            spi::SpiError::Pin | spi::SpiError::Config => HalError::Config,
            spi::SpiError::Timeout => HalError::Timeout,
            spi::SpiError::Hardware => HalError::Bus,
        })
    }
    fn tx(&self, byte: u8) -> Result<u8, HalError> {
        if self.data_bits != 8 {
            return Err(HalError::Config);
        }
        self.bus.transfer_byte(byte).map_err(|e| match e {
            spi::SpiError::Pin | spi::SpiError::Config => HalError::Config,
            spi::SpiError::Timeout => HalError::Timeout,
            spi::SpiError::Hardware => HalError::Bus,
        })
    }

    /// M2-04：SPI 全双工 DMA 传输（仅 SPI1、8 位帧、`tx.len() == rx.len()`）。
    ///
    /// 占用（首次调用时）DMA2 stream3（TX，ch3）与 stream2（RX，ch3）。先 arm RX 再 arm TX，
    /// 阻塞等到两流完成或超时（`Err(Timeout)` 时中止两流并清 DMA 请求位，不留半配置）。
    /// 缓冲借用期间保持有效；必须位于 SRAM（非 CCM），字节宽度无对齐要求。
    /// 其他实例 → `Err(Unsupported)`；16 位帧 DMA 未实现 → `Err(Config)`。
    pub fn transfer_dma(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<(), HalError> {
        if self.inst != spi::Instance::Spi1 {
            return Err(HalError::Unsupported);
        }
        if self.data_bits != 8 {
            return Err(HalError::Config);
        }
        if tx.len() != rx.len() || tx.is_empty() {
            return Err(HalError::Config);
        }
        if !dma_range_ok(tx.as_ptr(), tx.len()) || !dma_range_ok(rx.as_ptr(), rx.len()) {
            return Err(HalError::Config);
        }
        self.ensure_dma()?;
        const TX_STREAM: u8 = 3;
        const RX_STREAM: u8 = 2;
        const CHANNEL: u8 = 3;
        dma::enable_controller(dma::Controller::Dma2);
        let Some(tx_s) = dma::Stream::new(dma::Controller::Dma2, TX_STREAM) else {
            return Err(HalError::Config);
        };
        let Some(rx_s) = dma::Stream::new(dma::Controller::Dma2, RX_STREAM) else {
            return Err(HalError::Config);
        };
        tx_s.abort(1_000_000);
        rx_s.abort(1_000_000);
        let len = tx.len() as u32;
        let par = self.bus.dr_addr();
        rx_s.configure_ex(&dma::Config {
            dir: dma::Dir::PeripheralToMemory,
            pinc: false,
            minc: true,
            width: dma::Width::Byte,
            circular: false,
            priority: dma::Priority::High,
            items: len,
            par,
            m0ar: rx.as_mut_ptr() as u32,
            channel: CHANNEL,
            tc_ie: false,
        }).map_err(|_| HalError::Config)?;
        tx_s.configure_ex(&dma::Config {
            dir: dma::Dir::MemoryToPeripheral,
            pinc: false,
            minc: true,
            width: dma::Width::Byte,
            circular: false,
            priority: dma::Priority::High,
            items: len,
            par,
            m0ar: tx.as_ptr() as u32,
            channel: CHANNEL,
            tc_ie: false,
        }).map_err(|_| HalError::Config)?;
        self.bus.set_dma(true, true);
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        rx_s.enable();
        tx_s.enable();
        let mut done_tx = false;
        let mut done_rx = false;
        let mut n = 0u32;
        let mut io_err = false;
        while !(done_tx && done_rx) {
            let ftx = tx_s.flags();
            let frx = rx_s.flags();
            if ftx & ((1 << 0) | (1 << 2) | (1 << 3)) != 0 || frx & ((1 << 0) | (1 << 2) | (1 << 3)) != 0 {
                io_err = true;
                break;
            }
            if ftx & (1 << 5) != 0 {
                done_tx = true;
            }
            if frx & (1 << 5) != 0 {
                done_rx = true;
            }
            n = n.wrapping_add(1);
            if n >= 5_000_000 {
                break;
            }
            core::hint::spin_loop();
        }
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        tx_s.abort(1_000_000);
        rx_s.abort(1_000_000);
        self.bus.set_dma(false, false);
        self.last_dma_flags = [tx_s.flags(), rx_s.flags(), tx_s.ndtr(), rx_s.ndtr()];
        if io_err {
            return Err(HalError::Bus);
        }
        if done_tx && done_rx {
            Ok(())
        } else {
            Err(HalError::Timeout)
        }
    }

    /// 首次 DMA 传输时才占用并登记两条 DMA 流。
    fn ensure_dma(&mut self) -> Result<(), HalError> {
        if self.dma_tx.is_some() && self.dma_rx.is_some() {
            return Ok(());
        }
        let tx = hal_dma::StreamClaim::claim(hal_dma::CONTROLLER_DMA2, 3)?;
        let rx = match hal_dma::StreamClaim::claim(hal_dma::CONTROLLER_DMA2, 2) {
            Ok(r) => r,
            Err(e) => {
                drop(tx);
                return Err(e);
            }
        };
        self.dma_reclaim = track(pack([3, 2, 0, 0]), release_spi_dma);
        self.dma_tx = Some(tx);
        self.dma_rx = Some(rx);
        Ok(())
    }

    /// 显式关闭（M2-09）：中止并释放 DMA 流、deinit SPI（SPE=0、关时钟）、恢复引脚为高阻、释放占用。
    pub fn close(self) -> Result<(), HalError> {
        let mk = |port: u8, num: u8| ((port << 4) | (num & 0x0F)) as u8;
        let key = pack([
            spi_instance_index(self.inst),
            mk(self.claims[0].port_index() as u8, self.claims[0].pin_number()),
            mk(self.claims[1].port_index() as u8, self.claims[1].pin_number()),
            mk(self.claims[2].port_index() as u8, self.claims[2].pin_number()),
        ]);
        let has_dma = self.dma_tx.is_some();
        crate::kernel::port::critical(|| {
            release_spi(key);
            if has_dma {
                release_spi_dma(pack([3, 2, 0, 0]));
            }
        });
        core::mem::forget(self);
        Ok(())
    }
}

impl super::reclaim::TrackedResource for Spi {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

impl embedded_hal::spi::ErrorType for Spi {
    type Error = HalError;
}

impl embedded_hal::spi::SpiBus<u8> for Spi {
    fn read(&mut self, words: &mut [u8]) -> Result<(), Self::Error> {
        for w in words.iter_mut() {
            *w = self.tx(0xFF)?;
        }
        Ok(())
    }
    fn write(&mut self, words: &[u8]) -> Result<(), Self::Error> {
        for &b in words {
            let _ = self.tx(b)?;
        }
        Ok(())
    }
    fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Self::Error> {
        for (i, r) in read.iter_mut().enumerate() {
            let out = write.get(i).copied().unwrap_or(0xFF);
            *r = self.tx(out)?;
        }
        Ok(())
    }
    fn transfer_in_place(&mut self, words: &mut [u8]) -> Result<(), Self::Error> {
        for w in words.iter_mut() {
            *w = self.tx(*w)?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.bus.wait_idle().then_some(()).ok_or(HalError::Timeout)
    }
}

impl embedded_hal::spi::SpiBus<u16> for Spi {
    fn read(&mut self, words: &mut [u16]) -> Result<(), Self::Error> {
        for w in words.iter_mut() {
            *w = self.transfer_word(0xFFFF)?;
        }
        Ok(())
    }
    fn write(&mut self, words: &[u16]) -> Result<(), Self::Error> {
        for &w in words {
            let _ = self.transfer_word(w)?;
        }
        Ok(())
    }
    fn transfer(&mut self, read: &mut [u16], write: &[u16]) -> Result<(), Self::Error> {
        for (i, r) in read.iter_mut().enumerate() {
            let out = write.get(i).copied().unwrap_or(0xFFFF);
            *r = self.transfer_word(out)?;
        }
        Ok(())
    }
    fn transfer_in_place(&mut self, words: &mut [u16]) -> Result<(), Self::Error> {
        for w in words.iter_mut() {
            *w = self.transfer_word(*w)?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.bus.wait_idle().then_some(()).ok_or(HalError::Timeout)
    }
}

/// STM32F4 上的 `SpiDevice`：SPI 总线 + 一个 GPIO 输出作软件片选（低有效）+ DWT 延时。
pub type SpiDeviceCs = super::spi::CsSpiDevice<Spi, GpioOutput, DwtDelay>;

/// 把已初始化的 SPI 总线与一个**已占用的**片选输出引脚组合成 `SpiDevice<u8>`。
///
/// 两者都被 move 进设备：设备独占总线 + 自己的片选（`CsSpiDevice`）。要把一条总线分给多个设备，
/// 用 [`super::spi::SharedSpiBus`] + 各自的 `GpioOutput` 片选。
pub fn spi_device(bus: Spi, cs: GpioOutput) -> SpiDeviceCs {
    super::spi::CsSpiDevice::new(bus, cs, DwtDelay)
}

// ============================ I2C ============================

/// HAL I2C 主机（7 位地址，阻塞）。`!Copy`/`!Clone`：总线只有一个所有者。
///
/// 构造时占用 SCL/SDA 两个引脚；多从设备共享同一条总线时用 [`super::i2c::SharedI2c`]
/// 包一层（每个从设备一个固定地址 handle）。
#[derive(Debug)]
pub struct I2c {
    bus: i2c::I2c,
    claims: [PinClaim; 2],
    instance: PeripheralClaim,
    inst: i2c::Instance,
    reclaim: Option<Tracked>,
}

impl I2c {
    /// 用 H8 驱动初始化 I2C（AF4 开漏 + 上拉，由驱动完成）。
    pub fn init(inst: i2c::Instance, scl: Pin, sda: Pin, speed_hz: u32) -> Result<Self, HalError> {
        let idx = i2c_instance_index(inst);
        let instance = PeripheralClaim::claim(PeripheralKind::I2c, idx)?;
        let claims = [claim_pin(scl)?, claim_pin(sda)?];
        let bus = i2c::init(inst, scl, sda, speed_hz).map_err(|e| match e {
            i2c::I2cError::Pin | i2c::I2cError::Speed => HalError::Config,
            i2c::I2cError::Timeout => HalError::Timeout,
            i2c::I2cError::NoAck => HalError::NoAck,
            i2c::I2cError::Bus => HalError::Bus,
        })?;
        let reclaim = track(
            pack([idx, pin_code(scl), pin_code(sda), 0]),
            release_i2c,
        );
        Ok(Self {
            bus,
            claims,
            instance,
            inst,
            reclaim,
        })
    }

    /// M3-1：统一配置入口（`I2cConfig`）。
    ///
    /// 等价于 `init(inst, scl, sda, cfg.clock_hz)`；保留 `init` 是为兼容既有调用方。
    pub fn init_with(
        inst: i2c::Instance,
        scl: Pin,
        sda: Pin,
        cfg: crate::platform::config::I2cConfig,
    ) -> Result<Self, HalError> {
        Self::init(inst, scl, sda, cfg.clock_hz)
    }

    /// 底层平台 I2C（只读诊断）。
    pub fn raw(&self) -> &i2c::I2c {
        &self.bus
    }

    /// M2-03：写后重复 START 读（组合事务）——`START → addr(W) → wr → Sr → addr(R) → rd → STOP`。
    pub fn write_read(&mut self, addr7: u8, wr: &[u8], rd: &mut [u8]) -> Result<(), HalError> {
        self.bus.write_read(addr7, wr, rd).map_err(Self::map)
    }

    /// 错误恢复（M2-03）：软件复位 I2C 并按保存的时钟/速率重写配置；成功即总线空闲。
    ///
    /// 不清除引脚复用配置，也不做 9 个 SCL 脉冲的总线消死锁（未实现）。
    pub fn recover(&self) -> Result<(), HalError> {
        self.bus.recover().map_err(Self::map)
    }

    /// 显式关闭（M2-09）：`PE=0`、关外设时钟、引脚恢复高阻、释放占用。
    pub fn close(self) -> Result<(), HalError> {
        let mk = |port: u8, num: u8| ((port << 4) | (num & 0x0F)) as u8;
        let key = pack([
            i2c_instance_index(self.inst),
            mk(self.claims[0].port_index() as u8, self.claims[0].pin_number()),
            mk(self.claims[1].port_index() as u8, self.claims[1].pin_number()),
            0,
        ]);
        crate::kernel::port::critical(|| release_i2c(key));
        core::mem::forget(self);
        Ok(())
    }

    /// 地址探测（诊断用，不经 `I2c` trait）。
    pub fn probe(&self, addr7: u8) -> i2c::Probe {
        self.bus.probe(addr7)
    }
    /// 读回 `CCR`（诊断）。
    pub fn ccr(&self) -> u32 {
        self.bus.ccr()
    }
    fn map(e: i2c::I2cError) -> HalError {
        match e {
            i2c::I2cError::Pin | i2c::I2cError::Speed => HalError::Config,
            i2c::I2cError::Timeout => HalError::Timeout,
            i2c::I2cError::NoAck => HalError::NoAck,
            i2c::I2cError::Bus => HalError::Bus,
        }
    }
}

impl super::reclaim::TrackedResource for I2c {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

/// M3-4-C（C3）：I2C 的总线级恢复 = 既有 `I2c::recover()`（SWRST + 重写 `CR2/CCR/TRISE/CR1`）。
///
/// 边界：**不含 9 个 SCL 脉冲的消死锁**（与 [`I2c::recover`] 的文档一致）；不改变引脚占用与时钟。
impl super::bus::RecoverableBus for I2c {
    fn recover_bus(&mut self) -> Result<(), HalError> {
        self.recover()
    }
}

impl embedded_hal::i2c::ErrorType for I2c {
    type Error = HalError;
}

impl embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress> for I2c {
    /// 执行一组操作（同一次调用内同一个从设备地址）。
    ///
    /// **相邻的 `Write → Read` 合并成一次 repeated START 事务**（`START → addr(W) → wr… →
    /// Sr → addr(R) → rd… → STOP`，M2-03）；其余情况逐条作为独立事务执行（每条自带
    /// START…STOP）。合并判定见 [`should_merge_write_read`]（纯函数，可在 mock/主机上测）。
    fn transaction(
        &mut self,
        address: embedded_hal::i2c::SevenBitAddress,
        operations: &mut [embedded_hal::i2c::Operation<'_>],
    ) -> Result<(), Self::Error> {
        let mut i = 0;
        while i < operations.len() {
            if super::i2c::should_merge_write_read(operations, i) {
                let pair = &mut operations[i..i + 2];
                let (first, second) = pair.split_at_mut(1);
                if let (embedded_hal::i2c::Operation::Write(bytes), embedded_hal::i2c::Operation::Read(buf)) =
                    (&first[0], &mut second[0])
                {
                    self.bus.write_read(address, bytes, buf).map_err(Self::map)?;
                }
                i += 2;
                continue;
            }
            match &mut operations[i] {
                embedded_hal::i2c::Operation::Write(bytes) => {
                    self.bus.write(address, bytes).map_err(Self::map)?;
                }
                embedded_hal::i2c::Operation::Read(buf) => {
                    self.bus.read(address, buf).map_err(Self::map)?;
                }
            }
            i += 1;
        }
        Ok(())
    }
}

// ============================ UART ============================

/// 每实例接收环容量（字节）。超过即由 `push` 丢弃新字节并计入 `rx_overruns()`。
pub const UART_RX_RING_CAP: usize = 128;
/// 每实例异步发送环容量（字节）。
pub const UART_TX_RING_CAP: usize = 128;

static RX_RINGS: [super::serial::RingBuffer<UART_RX_RING_CAP>; 3] =
    [const { super::serial::RingBuffer::new() }; 3];
static TX_RINGS: [super::serial::RingBuffer<UART_TX_RING_CAP>; 3] =
    [const { super::serial::RingBuffer::new() }; 3];
static RX_ERRORS: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
static TX_ACTIVE: [AtomicBool; 3] = [const { AtomicBool::new(false) }; 3];
static RX_IRQ_ON: [AtomicBool; 3] = [const { AtomicBool::new(false) }; 3];

/// M3-3：每实例的"RX 有数据"事件（ISR 置位 1，任务在 [`Serial::read_block`] 里阻塞等待）。
///
/// 与 `RX_RINGS` 配套：ISR 先把字节推进环、再 `set_from_isr(1)`；等待者醒来后重新检查环，
/// 因此虚假唤醒/多字节到达都不会出错（事件只当"可能该看了"的通知，不携带数据）。
static RX_EVENTS: [crate::kernel::event::Event; 3] = [const { crate::kernel::event::Event::new() }; 3];
/// 事件位：RX 环可能非空。
const RX_EVENT_BIT: u32 = 1 << 0;

fn usart_inst(idx: usize) -> uart::Instance {
    match idx {
        0 => uart::Instance::Usart1,
        1 => uart::Instance::Usart2,
        _ => uart::Instance::Usart3,
    }
}

/// USART 中断服务体（ISR 上下文）：只做有界寄存器读写与原子计数，不加锁、不打印、不阻塞。
fn usart_irq(idx: usize) {
    let inst = usart_inst(idx);
    let ev = uart::irq_rx_event(inst);
    if let Some(b) = ev.byte {
        if RX_RINGS[idx].push(b) {
            // M3-3：通知阻塞等待的读者"环里可能有数据"（事件位不携带数据，醒来后自己再取）。
            RX_EVENTS[idx].set_from_isr(RX_EVENT_BIT);
        }
    }
    if ev.errors != 0 {
        RX_ERRORS[idx].fetch_or(ev.errors, Ordering::Relaxed);
    }
    if TX_ACTIVE[idx].load(Ordering::Acquire) && uart::irq_tx_ready(inst) {
        if let Some(b) = TX_RINGS[idx].pop() {
            uart::irq_write_tx(inst, b);
        } else {
            // 环空：关 TXE 中断源并标记空闲（最后一次 TC 由 `tx_flush` 轮询 USART TC 确认）。
            TX_ACTIVE[idx].store(false, Ordering::Release);
            uart::irq_set_enables(inst, RX_IRQ_ON[idx].load(Ordering::Acquire), false);
        }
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
/// 1. **阻塞轮询**：`serial::Read/Write` trait（`write`/`read`/`flush`）；无中断、无缓冲。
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
        RX_IRQ_ON[idx].store(true, Ordering::Release);
        // M3-3：清掉上一次会话遗留的"RX 有数据"通知（环内容保留），避免 `read_block` 被旧事件空唤。
        RX_EVENTS[idx].clear(RX_EVENT_BIT);
        uart::irq_set_enables(self.inst, true, TX_ACTIVE[idx].load(Ordering::Acquire));
        // 清一次旧错误计数（保留环内已收字节）。
        RX_ERRORS[idx].store(0, Ordering::Relaxed);
        Ok(())
    }

    /// 关闭 RX/TX 中断源、卸 handler、关 NVIC，并清空本实例的环与错误计数。
    pub fn disable_interrupts(&mut self) {
        let idx = self.idx();
        uart::irq_set_enables(self.inst, false, false);
        RX_IRQ_ON[idx].store(false, Ordering::Release);
        TX_ACTIVE[idx].store(false, Ordering::Release);
        // `IrqLine::drop`：关 NVIC、清 pending、卸 handler、释放 Claim。
        self.irq = None;
        RX_RINGS[idx].clear();
        TX_RINGS[idx].clear();
        RX_ERRORS[idx].store(0, Ordering::Relaxed);
        // 环已清空 → 对应的"有数据"通知也作废。
        RX_EVENTS[idx].clear(RX_EVENT_BIT);
    }

    /// 非阻塞取一个已接收字节（中断模式取环；纯轮询模式直接读 RDR）。无数据 → `None`。
    pub fn try_read(&mut self) -> Option<u8> {
        let idx = self.idx();
        if RX_IRQ_ON[idx].load(Ordering::Acquire) {
            RX_RINGS[idx].pop()
        } else {
            self.uart.try_read_byte()
        }
    }

    /// 当前环内可读字节数（仅中断模式有意义）。
    pub fn available(&self) -> usize {
        RX_RINGS[self.idx()].len()
    }

    /// 因 RX 环满而丢弃的字节数（累计；`enable_rx_interrupt` 时清零）。
    pub fn rx_overruns(&self) -> u32 {
        RX_RINGS[self.idx()].overflow_count()
    }

    /// 接收错误累计位图（PE bit0 / FE bit1 / NE bit2 / ORE bit3；由 ISR 观察到的 SR 位累加）。
    pub fn rx_errors(&self) -> u32 {
        RX_ERRORS[self.idx()].load(Ordering::Relaxed)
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
            if TX_RINGS[idx].push(b) {
                n += 1;
            } else {
                break;
            }
        }
        if n == 0 {
            return Err(HalError::Busy);
        }
        TX_ACTIVE[idx].store(true, Ordering::Release);
        uart::irq_set_enables(self.inst, RX_IRQ_ON[idx].load(Ordering::Acquire), true);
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
        TX_RINGS[idx].len() + usize::from(TX_ACTIVE[idx].load(Ordering::Acquire))
    }

    /// 等发送环清空、最后一个字节移位完成（USART TC）。**有界自旋**（不让出 CPU）；超时 `Err(Timeout)`。
    ///
    /// M3-3：这是自旋，不是阻塞等待；任务上下文要阻塞请用 [`Serial::tx_flush_block`]。
    pub fn tx_flush(&mut self) -> Result<(), HalError> {
        let idx = self.idx();
        let mut n = 0u32;
        while TX_ACTIVE[idx].load(Ordering::Acquire) || !TX_RINGS[idx].is_empty() {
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
    /// 与 [`serial::Read::read`] 的区别：`read` 是**有界自旋**（不让出 CPU），本函数让出 CPU。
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
        if !RX_IRQ_ON[idx].load(Ordering::Acquire) {
            return Err(HalError::Config);
        }
        let deadline = crate::kernel::wait::deadline_of(timeout);
        loop {
            let mut n = 0usize;
            while n < buf.len() {
                match RX_RINGS[idx].pop() {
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
            match RX_EVENTS[idx].wait(RX_EVENT_BIT, false, true, wait_timeout) {
                Ok(_) => continue,
                Err(_) => {
                    // 超时：再取一次（ISR 可能刚把字节推进环）。
                    if let Some(b) = RX_RINGS[idx].pop() {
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
                || !TX_ACTIVE[idx].load(Ordering::Acquire) && TX_RINGS[idx].is_empty(),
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
        if TX_ACTIVE[idx].load(Ordering::Acquire) || !TX_RINGS[idx].is_empty() {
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
        if RX_IRQ_ON[self.idx()].load(Ordering::Acquire) {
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
        if RX_IRQ_ON[self.idx()].load(Ordering::Acquire) {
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
        RX_IRQ_ON[idx].store(false, Ordering::Release);
        TX_ACTIVE[idx].store(false, Ordering::Release);
        self.irq = None;
        RX_RINGS[idx].clear();
        TX_RINGS[idx].clear();
    }
}

impl super::reclaim::TrackedResource for Serial {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

impl serial::ErrorType for Serial {
    type Error = HalError;
}

impl serial::Write for Serial {
    fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        // 有中断驱动的 TX 在途：先冲刷，避免轮询写与 ISR 同时写 DR。
        if TX_ACTIVE[self.idx()].load(Ordering::Acquire) || !TX_RINGS[self.idx()].is_empty() {
            self.tx_flush()?;
        }
        if RX_IRQ_ON[self.idx()].load(Ordering::Acquire) {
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

impl serial::Read for Serial {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        let idx = self.idx();
        if RX_IRQ_ON[idx].load(Ordering::Acquire) {
            // 中断模式：有界等到环内出现第一个字节，再尽量取走。
            let mut n = 0u32;
            while RX_RINGS[idx].is_empty() {
                n = n.wrapping_add(1);
                if n >= self.spin_limit {
                    return Err(HalError::Timeout);
                }
                core::hint::spin_loop();
            }
            let mut got = 0;
            while got < buf.len() {
                match RX_RINGS[idx].pop() {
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

// ============================ Delay ============================

/// HAL 阻塞延时：用 DWT 周期计数器忙等（真实芯片）。没有周期计数器时退化为按标称频率自旋。
#[derive(Debug, Clone, Copy)]
pub struct DwtDelay;

impl DwtDelay {
    fn spin_ns(ns: u32) {
        let hz = crate::platform::core_clock_hz().max(1);
        // 每纳秒的周期数（用 u64 避免溢出）：cycles = ns * hz / 1e9。
        let want = ((ns as u64) * (hz as u64) / 1_000_000_000).max(1) as u32;
        if let Some(t0) = crate::platform::cycles() {
            while crate::platform::cycles().unwrap_or(t0).wrapping_sub(t0) < want {
                core::hint::spin_loop();
            }
        } else {
            // 没有周期计数器（QEMU）：用同样的自旋次数近似，仅保证"会被调用到"。
            let mut n = 0u32;
            while n < want {
                n += 1;
                core::hint::spin_loop();
            }
        }
    }
}

impl embedded_hal::delay::DelayNs for DwtDelay {
    fn delay_ns(&mut self, ns: u32) {
        Self::spin_ns(ns);
    }
}

// ============================ DMA ============================

/// HAL DMA：把 `src` → `dst` 的 32 位字拷贝交给 DMA2 的 MEM2MEM 流。
///
/// `!Copy`/`!Clone`：一个句柄占用一个 stream（[`super::dma::StreamClaim`]），第二个
/// [`DmaMem2Mem::claim`] 同一 stream 返回 `Err(HalError::Config)`。
/// **只实现内存到内存阻塞拷贝**；外设方向 DMA 由 [`Spi::transfer_dma`] 与
/// [`Serial::write_dma`] 等提供（M2-04）。
#[derive(Debug)]
pub struct DmaMem2Mem {
    stream: dma::Stream,
    claim: hal_dma::StreamClaim,
    reclaim: Option<Tracked>,
}

impl DmaMem2Mem {
    /// 占用 DMA2 stream `index`（0..=7）。已被占用或索引非法 → `Err(HalError::Config)`。
    pub fn claim(index: u8) -> Result<Self, HalError> {
        let claim = hal_dma::StreamClaim::claim(hal_dma::CONTROLLER_DMA2, index)?;
        let stream = dma::Stream::new(dma::Controller::Dma2, index).ok_or(HalError::Config)?;
        let reclaim = track(
            pack([hal_dma::CONTROLLER_DMA2, index, 0, 0]),
            release_mem_dma,
        );
        Ok(Self {
            stream,
            claim,
            reclaim,
        })
    }
    /// 当前占用的 stream 号（诊断）。
    pub fn stream_index(&self) -> u8 {
        self.claim.stream()
    }
    /// 中止正在进行的传输（清 EN、等 EN=0、清标志）。阻塞拷贝本身不会返回中途状态；
    /// 本方法用于外设传输被 `close()`/回收时确保流停下。
    pub fn abort(&self) {
        self.stream.abort(1_000_000);
    }
    /// M3-3：中止并**报告是否真的停下**（`EN` 在上限内清零 + 标志已清 → `Ok`）。
    ///
    /// 回收/错误路径需要知道流是否真的停了（旧 `abort()` 静默失败）；
    /// 返回 `Err(HalError::Timeout)` 表示硬件没在自旋上限内停下，调用方应视为异常状态。
    pub fn abort_checked(&self) -> Result<(), HalError> {
        self.stream
            .abort_checked(1_000_000)
            .map_err(|_| HalError::Timeout)
    }
    /// M3-3：读回本流的 NDTR 与 CR（诊断，用于确认"传输结束后已禁用且计数归零"）。
    pub fn diagnostics(&self) -> (u32, u32) {
        (self.stream.cr(), self.stream.ndtr())
    }
    /// 显式关闭：中止流、清占用位与回收记录。`Drop` 只释放登记（保守语义）。
    pub fn close(self) -> Result<(), HalError> {
        let key = pack([
            hal_dma::CONTROLLER_DMA2,
            self.claim.stream(),
            0,
            0,
        ]);
        crate::kernel::port::critical(|| release_mem_dma(key));
        core::mem::forget(self);
        Ok(())
    }
}

impl super::dma::MemCopy for DmaMem2Mem {
    type Error = HalError;
    fn copy_words(&mut self, src: &[u32], dst: &mut [u32]) -> Result<(), Self::Error> {
        if src.len() != dst.len() || src.is_empty() {
            return Err(HalError::Config);
        }
        let s = src.as_ptr() as usize;
        let d = dst.as_mut_ptr() as usize;
        if dma::in_ccm(s) || dma::in_ccm(d) {
            // CCM 不能被 DMA 访问（RM0090 §2.1.10）。
            return Err(HalError::Config);
        }
        dma::mem_copy_words(&self.stream, s, d, src.len()).map_err(|e| match e {
            dma::DmaError::Config => HalError::Config,
            dma::DmaError::Timeout => HalError::Timeout,
            dma::DmaError::Transfer(_) => HalError::Bus,
        })
    }
}

impl super::reclaim::TrackedResource for DmaMem2Mem {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

// ============================ IRQ ============================

/// 一条**已被占用**的 IRQ 线（[`super::irq::Claim`]，`!Copy`/`!Clone`）。
///
/// M2-05：`install_handler(fn())` 把 handler 装入 `arch::armv7m::irq` 的固定槽位表；`enable()`
/// 要求已安装 handler 且当前优先级在策略分区内（`>= PERIPHERAL_PRIO_MIN`，否则 `Err(Config)` —
/// 请先 `set_priority`）；`Drop` 自动关 NVIC、清挂起、卸 handler、释放占用（不再留下
/// "已使能但无人负责"的中断线）。
#[derive(Debug)]
pub struct IrqLine {
    claim: hal_irq::Claim,
    handler: Option<crate::arch::armv7m::irq::Handler>,
    reclaim: Option<Tracked>,
}

/// 内部构造用：不登记回收记录（嵌入到 `Serial`/`HardwareTimer`/`ExtiInput` 等外层句柄里）。
impl IrqLine {
    fn claim_internal(irq: u16) -> Result<Self, HalError> {
        Ok(Self {
            claim: hal_irq::Claim::claim(irq)?,
            handler: None,
            reclaim: None,
        })
    }
}

impl IrqLine {
    /// 占用 IRQ 线 `irq`（独立句柄；登记任务终止回收）。
    pub fn claim(irq: u16) -> Result<Self, HalError> {
        let claim = hal_irq::Claim::claim(irq)?;
        let reclaim = track(
            pack([(irq & 0xFF) as u8, (irq >> 8) as u8, 0, 0]),
            release_irq,
        );
        Ok(Self {
            claim,
            handler: None,
            reclaim,
        })
    }
    /// 被占用的 IRQ 号。
    pub fn irq(&self) -> u16 {
        self.claim.irq()
    }
    /// 为这条线安装 handler（`fn()`，在 ISR 上下文运行）。重复安装 → `Err(Config)`。
    pub fn install_handler(&mut self, handler: crate::arch::armv7m::irq::Handler) -> Result<(), HalError> {
        if self.handler.is_some() || self.irq() >= 240 {
            return Err(HalError::Config);
        }
        crate::arch::armv7m::irq::register(self.irq(), handler).map_err(|_| HalError::Config)?;
        self.handler = Some(handler);
        Ok(())
    }
    /// 卸载 handler（若当前登记的就是本句柄安装的）。返回是否卸掉了。
    pub fn uninstall_handler(&mut self) -> bool {
        if let Some(h) = self.handler.take() {
            crate::arch::armv7m::irq::unregister(self.irq(), h)
        } else {
            false
        }
    }
    /// 是否已安装 handler。
    pub fn has_handler(&self) -> bool {
        self.handler.is_some()
    }
    /// 使能 NVIC 线。要求：已安装 handler；当前优先级数值 `>= PERIPHERAL_PRIO_MIN`（策略分区）。
    /// 否则返回 `Err(Config)`（不做任何修改）。
    pub fn enable(&self) -> Result<(), HalError> {
        if self.handler.is_none() {
            return Err(HalError::Config);
        }
        if nvic::priority(self.irq()) < crate::arch::armv7m::PERIPHERAL_PRIO_MIN {
            return Err(HalError::Config);
        }
        nvic::enable(self.irq());
        Ok(())
    }
    /// 禁用 NVIC 线（同时清挂起，避免重新使能时立刻进中断）。
    pub fn disable(&self) -> Result<(), HalError> {
        nvic::disable(self.irq());
        nvic::clear_pending(self.irq());
        Ok(())
    }
    /// 是否使能。
    pub fn is_enabled(&self) -> Result<bool, HalError> {
        Ok(nvic::is_enabled(self.irq()))
    }
    /// 软件挂起。
    pub fn set_pending(&self) -> Result<(), HalError> {
        nvic::set_pending(self.irq());
        Ok(())
    }
    /// 清除挂起。
    pub fn clear_pending(&self) -> Result<(), HalError> {
        nvic::clear_pending(self.irq());
        Ok(())
    }
    /// 是否挂起。
    pub fn is_pending(&self) -> Result<bool, HalError> {
        Ok(nvic::is_pending(self.irq()))
    }
    /// 当前优先级（读回 NVIC IPR）。
    pub fn priority(&self) -> u8 {
        nvic::priority(self.irq())
    }
    /// 设置优先级。`prio < PERIPHERAL_PRIO_MIN`（比策略分区更紧急）→ `Err(Config)`，不写寄存器。
    ///
    /// 说明：Cortex-M 数值越小越紧急；本内核把 `0x00..0x7F` 保留给内核/故障路径，外设用
    /// `0x80..=0xFF`。这是**项目策略分区**，不是硬件强制；SysTick/PendSV 仍为最低 (`0xFF`)。
    pub fn set_priority(&self, prio: u8) -> Result<(), HalError> {
        if prio < crate::arch::armv7m::PERIPHERAL_PRIO_MIN {
            return Err(HalError::Config);
        }
        nvic::set_priority(self.irq(), prio);
        Ok(())
    }
    /// 显式关闭：关 NVIC、清挂起、卸 handler、释放占用与回收记录。
    pub fn close(self) -> Result<(), HalError> {
        let irq = self.irq();
        crate::kernel::port::critical(|| release_irq(pack([(irq & 0xFF) as u8, (irq >> 8) as u8, 0, 0])));
        core::mem::forget(self);
        Ok(())
    }
}

impl Drop for IrqLine {
    /// 安全收尾：关 NVIC、清挂起、卸 handler（若有），然后释放占用登记。
    fn drop(&mut self) {
        nvic::disable(self.irq());
        nvic::clear_pending(self.irq());
        self.uninstall_handler();
    }
}

impl super::reclaim::TrackedResource for IrqLine {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

// ============================ EXTI（M2-05） ============================

/// HAL 的 EXTI 输入引脚：`GpioInput` + EXTI 线 + 占用一条 IRQ 线。
///
/// `new(pin, Edge)`：占用 IRQ（由引脚号决定）+ 配置 SYSCFG/EXTI，初始屏蔽。
/// `enable_interrupt(handler)`：安装 `handler`（ISR 内必须清 EXTI 挂起位——用
/// [`exti_clear_pending`]）→ EXTI 解除屏蔽 → NVIC 使能（优先级默认 `0x80`）。
/// `Drop`：禁 NVIC、卸 handler、屏蔽 EXTI 线；引脚占用随 `GpioInput` 释放。
pub struct ExtiInput {
    pin: GpioInput,
    line: exti::Exti,
    irq: Option<IrqLine>,
    armed: bool,
}

impl ExtiInput {
    /// 为 `pin` 建立边沿中断输入（占该线的 IRQ；线与引脚号绑定）。
    pub fn new(pin: GpioInput, edge: exti::Edge) -> Result<Self, HalError> {
        let line_no = pin.pin.number;
        let irq = exti::irq_for_line(line_no).ok_or(HalError::Config)?;
        let line = exti::Exti::init(pin.pin.port, line_no, edge).map_err(|_| HalError::Config)?;
        let mut irq_line = IrqLine::claim_internal(irq)?;
        irq_line.set_priority(crate::arch::armv7m::PERIPHERAL_PRIO_DEFAULT)?;
        Ok(Self {
            pin,
            line,
            irq: Some(irq_line),
            armed: false,
        })
    }
    /// 本句柄的 EXTI 线号 / IRQ 号。
    pub fn line(&self) -> u8 {
        self.line.line()
    }
    /// 对应 NVIC IRQ 号。
    pub fn irq(&self) -> u16 {
        self.line.irq()
    }
    /// 安装 handler、解除 EXTI 屏蔽并使能 NVIC。handler 在 ISR 中运行，必须调用
    /// [`exti_clear_pending`]（或 `clear_pending()` 无法在 `fn()` 中捕获 self，故用自由函数）。
    pub fn enable_interrupt(&mut self, handler: crate::arch::armv7m::irq::Handler) -> Result<(), HalError> {
        let irq = self.irq.as_mut().ok_or(HalError::Config)?;
        if !irq.has_handler() {
            irq.install_handler(handler)?;
        }
        let irq_no = self.line.irq();
        self.line.clear_pending();
        nvic::clear_pending(irq_no);
        self.line.enable();
        irq.enable()?;
        self.armed = true;
        Ok(())
    }
    /// 关闭中断：禁 NVIC、屏蔽 EXTI 线（保留 handler 与配置）。
    pub fn disable_interrupt(&mut self) {
        if let Some(irq) = &self.irq {
            let _ = irq.disable();
        }
        self.line.disable();
        self.armed = false;
    }
    /// EXTI 挂起位是否置位。
    pub fn is_pending(&self) -> bool {
        self.line.is_pending()
    }
    /// 清 EXTI 挂起位。
    pub fn clear_pending(&self) {
        self.line.clear_pending();
    }
    /// 软件触发本线（写 SWIER；真实硬件 EXTI 路径，不依赖引脚电平）。
    pub fn software_trigger(&self) {
        self.line.software_trigger();
    }
    /// 是否已解除屏蔽。
    pub fn is_armed(&self) -> bool {
        self.armed && self.line.is_enabled()
    }
    /// 读引脚电平（转 `InputPin`）。
    pub fn is_high(&mut self) -> Result<bool, HalError> {
        use embedded_hal::digital::InputPin as _;
        self.pin.is_high()
    }
    /// 读引脚电平（低）。
    pub fn is_low(&mut self) -> Result<bool, HalError> {
        use embedded_hal::digital::InputPin as _;
        self.pin.is_low()
    }
    /// 读回 EXTI 寄存器诊断：`(imr_bit, rtsr_bit, ftsr_bit, port_code)`。
    pub fn diagnostics(&self) -> (bool, bool, bool, u32) {
        (
            self.line.imr_bit(),
            self.line.rtsr_bit(),
            self.line.ftsr_bit(),
            self.line.port_code(),
        )
    }
}

impl Drop for ExtiInput {
    fn drop(&mut self) {
        // 先关 NVIC/卸 handler（`irq` 字段的 Drop 也会做同样收尾），再屏蔽线。
        self.irq = None;
        self.line.disable();
        self.line.clear_pending();
    }
}

/// ISR 内清 EXTI 线 `line` 的挂起位（供 `fn()` handler 使用；不需要 `ExtiInput` 的借用）。
pub fn exti_clear_pending(line: u8) {
    exti::clear_pending_raw(line);
}

// ============================ Timer（M2-06） ============================

/// 每个定时器实例的中断计数（`HardwareTimer::fires`）。
static TIMER_FIRES: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
/// 可选用户回调指针（0 = 无）。
static TIMER_CALLBACK: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

fn timer_irq(idx: usize) {
    let inst = match idx {
        0 => timer::Instance::Tim2,
        1 => timer::Instance::Tim3,
        2 => timer::Instance::Tim4,
        _ => timer::Instance::Tim5,
    };
    // 清更新标志（SR.UIF 写 0）。只有本实例中断会进来。
    timer::clear_update_flag(inst);
    TIMER_FIRES[idx].fetch_add(1, Ordering::Relaxed);
    let cb = TIMER_CALLBACK[idx].load(Ordering::Acquire);
    if cb != 0 {
        // SAFETY: 只可能来自 `HardwareTimer::set_callback` 存入的 `fn()`。
        let f: fn() = unsafe { core::mem::transmute::<usize, fn()>(cb) };
        f();
    }
}

fn tim2_irq() {
    timer_irq(0);
}
fn tim3_irq() {
    timer_irq(1);
}
fn tim4_irq() {
    timer_irq(2);
}
fn tim5_irq() {
    timer_irq(3);
}
static TIMER_IRQ_HANDLERS: [crate::arch::armv7m::irq::Handler; 4] = [tim2_irq, tim3_irq, tim4_irq, tim5_irq];

/// HAL 硬件定时器（`hal::timer::Timer` 的 STM32F4 实现，TIM2..TIM5，1 µs 计数分辨率）。
///
/// `claim(inst)` 占用 `PeripheralKind::Timer(inst)` + 该实例的 IRQ 线（但不使能 NVIC、不自动
/// 安装 handler）；`enable_interrupt()` 安装平台 trampoline 并开始计数中断；`fires()` 由 ISR
/// 递增；`stop()` 只停计数；`close()` deinit（停表、关中断、关时钟、恢复占用）。
#[derive(Debug)]
pub struct HardwareTimer {
    timer: timer::Timer,
    claim: PeripheralClaim,
    irq: IrqLine,
    reclaim: Option<Tracked>,
    interrupt_on: bool,
}

impl HardwareTimer {
    /// 占用 TIM 实例与其 IRQ，并配置为 1 µs 计数基准（不启动计数、不使能中断）。
    pub fn claim(inst: timer::Instance) -> Result<Self, HalError> {
        let idx = inst.index() as u8;
        let claim = PeripheralClaim::claim(PeripheralKind::Timer, idx)?;
        let irq = IrqLine::claim_internal(inst.irq())?;
        let timer = timer::Timer::init(inst).map_err(|_| HalError::Config)?;
        let reclaim = track(pack([idx, 0, 6, 0]), release_timer);
        TIMER_FIRES[inst.index()].store(0, Ordering::Relaxed);
        TIMER_CALLBACK[inst.index()].store(0, Ordering::Release);
        Ok(Self {
            timer,
            claim,
            irq,
            reclaim,
            interrupt_on: false,
        })
    }
    /// 实例。
    pub fn instance(&self) -> timer::Instance {
        self.timer.instance()
    }
    /// 计数分辨率（运行期由实际 PSC 与定时器时钟计算）。
    pub fn resolution_hz(&self) -> u32 {
        self.timer.tick_hz()
    }
    /// 读回预分频寄存器（诊断）。
    pub fn prescaler(&self) -> u32 {
        self.timer.prescaler()
    }
    /// 读回 `CR1`/`DIER`/`SR`（诊断）。
    pub fn registers(&self) -> (u32, u32, u32) {
        (self.timer.cr1(), self.timer.dier(), self.timer.sr())
    }
    /// 读回 `ARR` 对应的周期 tick。
    pub fn period_ticks(&self) -> u32 {
        self.timer.period_ticks()
    }

    /// M3-1：用 `TimerConfig`（单次/周期 + tick 数）启动定时。
    pub fn start_with(
        &mut self,
        cfg: crate::platform::config::TimerConfig,
    ) -> Result<(), HalError> {
        use super::timer::Timer as _;
        if cfg.periodic {
            self.start_periodic(cfg.period_ticks)
        } else {
            self.start_oneshot(cfg.period_ticks)
        }
    }
    /// 设置 ISR 内调用的用户回调（可选；ISR 内不得阻塞）。`None` 清除。
    pub fn set_callback(&mut self, callback: Option<fn()>) {
        let v = callback.map(|f| f as usize).unwrap_or(0);
        TIMER_CALLBACK[self.instance().index()].store(v, Ordering::Release);
    }
    /// 安装 timer trampoline 为 IRQ handler、设优先级 `0x80` 并启动计数中断。
    pub fn enable_interrupt(&mut self) -> Result<(), HalError> {
        if self.interrupt_on {
            return Ok(());
        }
        let idx = self.instance().index();
        self.irq.set_priority(crate::arch::armv7m::PERIPHERAL_PRIO_DEFAULT)?;
        self.irq.install_handler(TIMER_IRQ_HANDLERS[idx])?;
        TIMER_FIRES[idx].store(0, Ordering::Relaxed);
        self.timer.enable_update_irq();
        nvic::clear_pending(self.instance().irq());
        self.irq.enable()?;
        self.interrupt_on = true;
        Ok(())
    }
    /// 关闭更新中断（DIER.UIE=0、NVIC 禁用、清挂起），保留 handler 安装。
    pub fn disable_interrupt(&mut self) {
        self.timer.disable_update_irq();
        let _ = self.irq.disable();
        self.interrupt_on = false;
    }
    /// 显式关闭：停表、关中断、卸 handler、deinit（关时钟）、释放占用与回收记录。
    pub fn close(self) -> Result<(), HalError> {
        let idx = self.instance().index() as u8;
        crate::kernel::port::critical(|| release_timer(pack([idx, 0, 0, 0])));
        core::mem::forget(self);
        Ok(())
    }
}

impl Drop for HardwareTimer {
    /// 保守收尾：停计数并关中断源（`irq` 字段的 `Drop` 随后关 NVIC、卸 handler）；不关时钟。
    fn drop(&mut self) {
        self.timer.disable_update_irq();
        self.timer.stop();
    }
}

impl super::timer::ErrorType for HardwareTimer {
    type Error = HalError;
}

impl super::timer::Timer for HardwareTimer {
    fn resolution_hz(&self) -> u32 {
        self.timer.tick_hz()
    }
    fn start_oneshot(&mut self, ticks: u32) -> Result<(), Self::Error> {
        super::timer::validate_ticks(ticks)?;
        self.timer.configure(ticks, true).map_err(|_| HalError::Config)?;
        if self.interrupt_on {
            self.timer.enable_update_irq();
        }
        TIMER_FIRES[self.instance().index()].store(0, Ordering::Relaxed);
        self.timer.start();
        Ok(())
    }
    fn start_periodic(&mut self, ticks: u32) -> Result<(), Self::Error> {
        super::timer::validate_ticks(ticks)?;
        self.timer.configure(ticks, false).map_err(|_| HalError::Config)?;
        if self.interrupt_on {
            self.timer.enable_update_irq();
        }
        TIMER_FIRES[self.instance().index()].store(0, Ordering::Relaxed);
        self.timer.start();
        Ok(())
    }
    fn stop(&mut self) {
        self.timer.stop();
    }
    fn is_running(&self) -> bool {
        self.timer.is_running()
    }
    fn fires(&self) -> u32 {
        TIMER_FIRES[self.instance().index()].load(Ordering::Relaxed)
    }
    fn counter(&self) -> u32 {
        self.timer.counter()
    }
}

impl super::reclaim::TrackedResource for HardwareTimer {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

// ============================ Clock（M2-06） ============================

/// STM32F4 的运行期时钟剖面（`hal::clock::Clock` 实现）：全部字段由寄存器/静态读数换算。
#[derive(Debug, Clone, Copy, Default)]
pub struct Stm32f4Clock;

impl super::clock::Clock for Stm32f4Clock {
    fn profile(&self) -> super::clock::ClockProfile {
        let info = crate::platform::stm32f4::clock::info();
        let tc = crate::platform::stm32f4::clock::timer_clocks();
        super::clock::ClockProfile {
            sysclk_hz: info.sysclk_hz,
            hclk_hz: info.hclk_hz,
            pclk1_hz: info.pclk1_hz,
            pclk2_hz: info.pclk2_hz,
            apb1_timer_hz: tc.apb1_timer_hz,
            apb2_timer_hz: tc.apb2_timer_hz,
        }
    }
}
