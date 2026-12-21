//! HAL 的 STM32F4 平台实现（把 H4–H9 的寄存器驱动包成 `embedded-hal` / 自研 trait）。
//!
//! 只在 `arch-armv7m` + STM32F4 平台下编译。本模块是**特权代码**（KI-001）：非特权任务不能直接
//! 用它，只能通过内核提供的受控路径。
//!
//! | 类型 | 实现的 trait | 底层 |
//! | --- | --- | --- |
//! | [`GpioPin`] | `digital::{OutputPin, StatefulOutputPin, InputPin}` | [`crate::platform::gpio`] |
//! | [`Spi`] | `spi::SpiBus<u8>` | `platform::stm32f4::spi`（H7） |
//! | [`SpiDeviceCs`]（[`spi_device`]） | `spi::SpiDevice<u8>`（总线 + `GpioPin` 片选 + `DwtDelay`） | `hal::spi::CsSpiDevice` 组合 |
//! | [`I2c`] | `i2c::I2c<SevenBitAddress>` | `platform::stm32f4::i2c`（H8） |
//! | [`Serial`] | [`super::serial::{Read, Write}`] | `platform::stm32f4::uart`（H6） |
//! | [`DwtDelay`] | `delay::DelayNs` | `platform::cycles()`（DWT） |
//! | [`DmaMem2Mem`] | [`super::dma::MemCopy`] | `platform::stm32f4::dma`（H9，仅 DMA2 MEM2MEM） |
//! | [`Nvic`] | [`super::irq::Controller`] | [`crate::arch::armv7m::nvic`]（H5） |

use crate::arch::armv7m::nvic;
use crate::platform::stm32f4::{dma, i2c, spi, uart};
use crate::platform::{Pin, gpio};

use super::HalError;
use super::serial;

// ============================ GPIO ============================

/// HAL GPIO 引脚：把抽象引脚标号包成 `digital` trait。
#[derive(Clone, Copy)]
pub struct GpioPin {
    pin: Pin,
}

impl GpioPin {
    /// 包装一个已配置好的引脚（调用方负责先做 `gpio::init_output/init_input/init_alt`）。
    pub const fn new(pin: Pin) -> Self {
        Self { pin }
    }
    /// 配置为推挽输出并包装（`false` 表示平台没有这个引脚）。
    pub fn output(pin: Pin, initial_high: bool) -> Option<Self> {
        if !gpio::init_output(pin) {
            return None;
        }
        gpio::write(pin, initial_high);
        Some(Self { pin })
    }
    /// 配置为输入（带上下拉）并包装。
    pub fn input(pin: Pin, pull: gpio::Pull) -> Option<Self> {
        if !gpio::init_input(pin, pull) {
            return None;
        }
        Some(Self { pin })
    }
    /// 底层抽象引脚标号。
    pub fn pin(self) -> Pin {
        self.pin
    }
}

impl embedded_hal::digital::ErrorType for GpioPin {
    type Error = HalError;
}

impl embedded_hal::digital::OutputPin for GpioPin {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        gpio::write(self.pin, false);
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        gpio::write(self.pin, true);
        Ok(())
    }
}

impl embedded_hal::digital::StatefulOutputPin for GpioPin {
    fn is_set_high(&mut self) -> Result<bool, Self::Error> {
        gpio::read_output(self.pin).ok_or(HalError::Unsupported)
    }
    fn is_set_low(&mut self) -> Result<bool, Self::Error> {
        match gpio::read_output(self.pin) {
            Some(v) => Ok(!v),
            None => Err(HalError::Unsupported),
        }
    }
}

impl embedded_hal::digital::InputPin for GpioPin {
    fn is_high(&mut self) -> Result<bool, Self::Error> {
        gpio::read(self.pin).ok_or(HalError::Unsupported)
    }
    fn is_low(&mut self) -> Result<bool, Self::Error> {
        match gpio::read(self.pin) {
            Some(v) => Ok(!v),
            None => Err(HalError::Unsupported),
        }
    }
}

// ============================ SPI ============================

/// HAL SPI 主机总线（全双工，8 位帧）。
#[derive(Clone, Copy)]
pub struct Spi {
    bus: spi::Spi,
}

impl Spi {
    /// 用 H7 驱动初始化 SPI（引脚复用由调用方先做 `gpio::init_alt`）。
    pub fn init(
        inst: spi::Instance,
        sck: Pin,
        miso: Pin,
        mosi: Pin,
        cfg: spi::Config,
    ) -> Result<Self, HalError> {
        spi::init(inst, sck, miso, mosi, cfg)
            .map(|bus| Self { bus })
            .map_err(|_| HalError::Config)
    }
    /// 读回 `CR1`（诊断）。
    pub fn cr1(self) -> u32 {
        self.bus.cr1()
    }
    /// 读回实际 SCK 频率（诊断）。
    pub fn clock_hz(self) -> u32 {
        self.bus.clock_hz()
    }
    fn tx(self, byte: u8) -> Result<u8, HalError> {
        self.bus.transfer_byte(byte).map_err(|e| match e {
            spi::SpiError::Pin | spi::SpiError::Config => HalError::Config,
            spi::SpiError::Timeout => HalError::Timeout,
            spi::SpiError::Hardware => HalError::Bus,
        })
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

/// STM32F4 上的 `SpiDevice`：SPI 总线 + 一个普通 GPIO 作软件片选（低有效）+ DWT 延时。
pub type SpiDeviceCs = super::spi::CsSpiDevice<Spi, GpioPin, DwtDelay>;

/// 把已初始化的 SPI 总线与片选引脚 `cs_pin` 组合成 `SpiDevice<u8>`。
///
/// 片选引脚会被配置为推挽输出、初始为高（未选中）；`None` 表示平台没有这个引脚。
/// 每个从设备一个 `SpiDeviceCs`（各自持有总线句柄与自己的 CS 引脚）。
pub fn spi_device(bus: Spi, cs_pin: Pin) -> Option<SpiDeviceCs> {
    GpioPin::output(cs_pin, true).map(|cs| super::spi::CsSpiDevice::new(bus, cs, DwtDelay))
}

// ============================ I2C ============================

/// HAL I2C 主机（7 位地址，阻塞）。
#[derive(Clone, Copy)]
pub struct I2c {
    bus: i2c::I2c,
}

impl I2c {
    /// 用 H8 驱动初始化 I2C（引脚复用由调用方先做 `gpio::init_alt`）。
    pub fn init(inst: i2c::Instance, scl: Pin, sda: Pin, speed_hz: u32) -> Result<Self, HalError> {
        i2c::init(inst, scl, sda, speed_hz)
            .map(|bus| Self { bus })
            .map_err(|_| HalError::Config)
    }
    /// 地址探测（诊断用，不经 `I2c` trait）。
    pub fn probe(self, addr7: u8) -> i2c::Probe {
        self.bus.probe(addr7)
    }
    /// 读回 `CCR`（诊断）。
    pub fn ccr(self) -> u32 {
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

impl embedded_hal::i2c::ErrorType for I2c {
    type Error = HalError;
}

impl embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress> for I2c {
    /// 逐条执行操作：`Write` 是一次完整写事务；`Read` 是一次完整读事务。
    ///
    /// 与 `[Write, Read]` 的"寄存器读"语义等价（第一次事务留下寄存器指针，第二次事务从指针读），
    /// 但**不生成 repeated START**：STM32F4 的轮询驱动目前没有合并式 `write_read` 路径。
    fn transaction(
        &mut self,
        address: embedded_hal::i2c::SevenBitAddress,
        operations: &mut [embedded_hal::i2c::Operation<'_>],
    ) -> Result<(), Self::Error> {
        for op in operations.iter_mut() {
            match op {
                embedded_hal::i2c::Operation::Write(bytes) => {
                    self.bus.write(address, bytes).map_err(Self::map)?;
                }
                embedded_hal::i2c::Operation::Read(buf) => {
                    self.bus.read(address, buf).map_err(Self::map)?;
                }
            }
        }
        Ok(())
    }
}

// ============================ UART ============================

/// HAL 同步串口（USART 轮询）。
#[derive(Clone, Copy)]
pub struct Serial {
    uart: uart::Uart,
    /// 读等待的自旋上限（`read` always returns what's available; `read_exact` uses this).
    spin_limit: u32,
}

impl Serial {
    /// 用 H6 驱动初始化串口（引脚复用由调用方先做 `gpio::init_alt`）。
    pub fn init(inst: uart::Instance, tx: Pin, rx: Pin, baud: u32) -> Result<Self, HalError> {
        uart::init(inst, tx, rx, baud)
            .map(|uart| Self { uart, spin_limit: 2_000_000 })
            .map_err(|_| HalError::Config)
    }
    /// 覆盖读自旋上限。
    pub fn with_spin_limit(mut self, spin_limit: u32) -> Self {
        self.spin_limit = spin_limit;
        self
    }
    /// 读回 `BRR`（诊断）。
    pub fn brr(self) -> u32 {
        self.uart.brr()
    }
    /// 读回有效波特率（诊断）。
    pub fn effective_baud(self) -> u32 {
        self.uart.effective_baud()
    }
}

impl serial::ErrorType for Serial {
    type Error = HalError;
}

impl serial::Write for Serial {
    fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        let n = self.uart.write(buf);
        if n == 0 && !buf.is_empty() {
            return Err(HalError::Busy);
        }
        Ok(n)
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.uart.flush().then_some(()).ok_or(HalError::Timeout)
    }
}

impl serial::Read for Serial {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        // 阻塞读第一个字节（有上限），其余只取"已就绪"的字节。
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
#[derive(Clone, Copy)]
pub struct DmaMem2Mem {
    stream: dma::Stream,
}

impl DmaMem2Mem {
    /// 取 DMA2 stream `index`（0..=7）。
    pub fn new(index: u8) -> Option<Self> {
        dma::Stream::new(dma::Controller::Dma2, index).map(|stream| Self { stream })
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
        dma::mem_copy_words(self.stream, s, d, src.len()).map_err(|e| match e {
            dma::DmaError::Config => HalError::Config,
            dma::DmaError::Timeout => HalError::Timeout,
            dma::DmaError::Transfer(_) => HalError::Bus,
        })
    }
}

// ============================ IRQ ============================

/// HAL 中断控制器（NVIC）。
#[derive(Debug, Clone, Copy)]
pub struct Nvic;

impl super::irq::Controller for Nvic {
    type Error = HalError;
    fn enable(&mut self, irq: u16) -> Result<(), Self::Error> {
        nvic::enable(irq);
        Ok(())
    }
    fn disable(&mut self, irq: u16) -> Result<(), Self::Error> {
        nvic::disable(irq);
        Ok(())
    }
    fn is_enabled(&self, irq: u16) -> Result<bool, Self::Error> {
        Ok(nvic::is_enabled(irq))
    }
    fn set_pending(&mut self, irq: u16) -> Result<(), Self::Error> {
        nvic::set_pending(irq);
        Ok(())
    }
    fn clear_pending(&mut self, irq: u16) -> Result<(), Self::Error> {
        nvic::clear_pending(irq);
        Ok(())
    }
    fn is_pending(&self, irq: u16) -> Result<bool, Self::Error> {
        Ok(nvic::is_pending(irq))
    }
}
