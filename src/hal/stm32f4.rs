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

use crate::arch::armv7m::nvic;
use crate::platform::stm32f4::{dma, i2c, spi, uart};
use crate::platform::{Pin, gpio};

use super::HalError;
use super::dma as hal_dma;
use super::irq as hal_irq;
use super::pin::{PeripheralClaim, PeripheralKind, PinClaim};
use super::serial;

/// 把抽象引脚翻译成注册表键并占用（M1.2）。
fn claim_pin(pin: Pin) -> Result<PinClaim, HalError> {
    PinClaim::claim(pin.port.index() as u8, pin.number)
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
        Ok(Self { pin, claim })
    }
    /// 底层抽象引脚标号。
    pub fn pin(&self) -> Pin {
        self.pin
    }
    /// 转换为输入（**保留同一个引脚占用**，不会出现"释放后被第三方抢走"的窗口）。
    ///
    /// 转换失败（平台没有该引脚）时句柄被消费、占用被释放，引脚回到未占用状态。
    pub fn into_input(self, pull: gpio::Pull) -> Result<GpioInput, HalError> {
        let GpioOutput { pin, claim } = self;
        if !gpio::init_input(pin, pull) {
            return Err(HalError::Config);
        }
        Ok(GpioInput { pin, claim })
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
}

impl GpioInput {
    /// 占用 `pin` 并配置为输入（带上下拉）。
    pub fn new(pin: Pin, pull: gpio::Pull) -> Result<Self, HalError> {
        let claim = claim_pin(pin)?;
        if !gpio::init_input(pin, pull) {
            return Err(HalError::Config);
        }
        Ok(Self { pin, claim })
    }
    /// 底层抽象引脚标号。
    pub fn pin(&self) -> Pin {
        self.pin
    }
    /// 转换为输出（保留同一个引脚占用）；失败时句柄被消费、占用被释放。
    pub fn into_output(self, initial_high: bool) -> Result<GpioOutput, HalError> {
        let GpioInput { pin, claim } = self;
        if !gpio::init_output(pin) {
            return Err(HalError::Config);
        }
        gpio::write(pin, initial_high);
        Ok(GpioOutput { pin, claim })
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
#[derive(Debug)]
pub struct Spi {
    bus: spi::Spi,
    claims: [PinClaim; 3],
    instance: PeripheralClaim,
}

impl Spi {
    /// 用 H7 驱动初始化 SPI（引脚复用由本函数完成：AF5 推挽）。
    pub fn init(
        inst: spi::Instance,
        sck: Pin,
        miso: Pin,
        mosi: Pin,
        cfg: spi::Config,
    ) -> Result<Self, HalError> {
        let instance = PeripheralClaim::claim(PeripheralKind::Spi, spi_instance_index(inst))?;
        let claims = [claim_pin(sck)?, claim_pin(miso)?, claim_pin(mosi)?];
        spi::init(inst, sck, miso, mosi, cfg)
            .map(|bus| Self {
                bus,
                claims,
                instance,
            })
            .map_err(|_| HalError::Config)
    }
    /// 读回 `CR1`（诊断）。
    pub fn cr1(&self) -> u32 {
        self.bus.cr1()
    }
    /// 读回实际 SCK 频率（诊断）。
    pub fn clock_hz(&self) -> u32 {
        self.bus.clock_hz()
    }
    fn tx(&self, byte: u8) -> Result<u8, HalError> {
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
}

impl I2c {
    /// 用 H8 驱动初始化 I2C（AF4 开漏 + 上拉，由驱动完成）。
    pub fn init(inst: i2c::Instance, scl: Pin, sda: Pin, speed_hz: u32) -> Result<Self, HalError> {
        let instance = PeripheralClaim::claim(PeripheralKind::I2c, i2c_instance_index(inst))?;
        let claims = [claim_pin(scl)?, claim_pin(sda)?];
        i2c::init(inst, scl, sda, speed_hz)
            .map(|bus| Self {
                bus,
                claims,
                instance,
            })
            .map_err(|_| HalError::Config)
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

/// HAL 同步串口（USART 轮询）。`!Copy`/`!Clone`：实例只有一个所有者，TX/RX 由同一句柄持有。
///
/// 构造时占用 TX/RX 两个引脚；同一引脚第二次 `init` 返回 `Err(HalError::Config)`。
/// **没有** TX/RX 拆分 API（未实现，见 `docs/architecture/m1-2-ownership-design.md` §7）：
/// 跨任务共享必须由应用显式串行化（例如交给单一"串口任务"）。
#[derive(Debug)]
pub struct Serial {
    uart: uart::Uart,
    claims: [PinClaim; 2],
    instance: PeripheralClaim,
    /// 读等待的自旋上限（`read` 取第一个字节时使用）。
    spin_limit: u32,
}

impl Serial {
    /// 用 H6 驱动初始化串口（AF7，8N1，BRR 由 PCLK 计算）。
    pub fn init(inst: uart::Instance, tx: Pin, rx: Pin, baud: u32) -> Result<Self, HalError> {
        let instance = PeripheralClaim::claim(PeripheralKind::Usart, uart_instance_index(inst))?;
        let claims = [claim_pin(tx)?, claim_pin(rx)?];
        uart::init(inst, tx, rx, baud)
            .map(|uart| Self {
                uart,
                claims,
                instance,
                spin_limit: 2_000_000,
            })
            .map_err(|_| HalError::Config)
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
///
/// `!Copy`/`!Clone`：一个句柄占用一个 stream（[`super::dma::StreamClaim`]），第二个
/// [`DmaMem2Mem::claim`] 同一 stream 返回 `Err(HalError::Config)`。
/// **只实现内存到内存阻塞拷贝**（外设方向 DMA 未实现，见设计文档 §8）。
#[derive(Debug)]
pub struct DmaMem2Mem {
    stream: dma::Stream,
    claim: hal_dma::StreamClaim,
}

impl DmaMem2Mem {
    /// 占用 DMA2 stream `index`（0..=7）。已被占用或索引非法 → `Err(HalError::Config)`。
    pub fn claim(index: u8) -> Result<Self, HalError> {
        let claim = hal_dma::StreamClaim::claim(hal_dma::CONTROLLER_DMA2, index)?;
        let stream = dma::Stream::new(dma::Controller::Dma2, index).ok_or(HalError::Config)?;
        Ok(Self { stream, claim })
    }
    /// 当前占用的 stream 号（诊断）。
    pub fn stream_index(&self) -> u8 {
        self.claim.stream()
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

// ============================ IRQ ============================

/// 一条**已被占用**的 IRQ 线（[`super::irq::Claim`]，`!Copy`/`!Clone`）。
///
/// 所有操作只作用于本句柄占用的那条线；第二个 [`IrqLine::claim`] 同一 IRQ 返回
/// `Err(HalError::Config)`。**注意**：handler 仍是链接期静态向量（无动态注册框架），
/// `IrqLine` 只负责占用与寄存器操作，不安装 handler（见 `hal::irq` 模块文档）。
#[derive(Debug)]
pub struct IrqLine {
    claim: hal_irq::Claim,
}

impl IrqLine {
    /// 占用 IRQ 线 `irq`。
    pub fn claim(irq: u16) -> Result<Self, HalError> {
        Ok(Self {
            claim: hal_irq::Claim::claim(irq)?,
        })
    }
    /// 被占用的 IRQ 号。
    pub fn irq(&self) -> u16 {
        self.claim.irq()
    }
    /// 使能。
    pub fn enable(&self) -> Result<(), HalError> {
        nvic::enable(self.irq());
        Ok(())
    }
    /// 禁用。
    pub fn disable(&self) -> Result<(), HalError> {
        nvic::disable(self.irq());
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
    /// 当前优先级。
    pub fn priority(&self) -> u8 {
        nvic::priority(self.irq())
    }
    /// 设置优先级。
    pub fn set_priority(&self, prio: u8) {
        nvic::set_priority(self.irq(), prio)
    }
}
