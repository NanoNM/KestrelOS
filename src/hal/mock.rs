//! 平台无关的 HAL mock：在 QEMU / 主机 / 任何架构上验证"只依赖 trait 的驱动无关代码"。
//!
//! 这些类型**不接触任何寄存器、不依赖任何架构或平台模块**，因此双 ISA 都会编译并运行断言
//! `hal.mock_traits`：
//!
//! - [`MockPin`]：`embedded_hal::digital::{OutputPin, StatefulOutputPin, InputPin}`；
//! - [`MockSpiBus`]：`embedded_hal::spi::SpiBus<u8>`——**回环**模型（MOSI 短接 MISO 的移位寄存器）：
//!   `transfer_in_place` 原样返回写出的字节，`transfer` 的读缓冲得到写缓冲的字节，`read` 收到空闲字节
//!   `0xFF`，`write` 记入 `last_write`；
//! - [`MockI2c`]：`embedded_hal::i2c::I2c<SevenBitAddress>`——一个带 128 字节寄存器文件的假从设备
//!   （默认地址 `0x50`）：`write` 首字节设寄存器指针、其余写入；`read` 从指针处读出；地址不符 → `NoAck`；
//!   M3-4-D 起还支持注入一次总线错误 [`MockI2c::fail_next`] 与按地址取值/写值（寄存器空间到 0x7F，
//!   够 DPS310 的 0x00..0x28 + 18 字节校准块）；
//! - [`MockUart`]：自研 [`super::serial::{Read, Write}`]——`echo=true` 时写出的字节进入读缓冲（环回）；
//! - [`MockDelay`]：`embedded_hal::delay::DelayNs`——只累计请求的纳秒数，不真的忙等；
//! - [`MockDma`]：自研 [`super::dma::MemCopy`]；[`MockIrq`]：自研 [`super::irq::Controller`]。

use super::{HalError, serial};

// ============================ GPIO ============================

/// mock 引脚：一个电平位 + 方向位 + 最近 8 次输出变化的历史（验证片选"先拉低、后释放"的时序）。
///
/// M1.2：`!Copy`/`!Clone`。它是 mock 板交给应用的"引脚资源"，复制会掩盖唯一性（两个副本各自
/// 维护电平/历史，却看起来像同一引脚）。注意：mock 引脚**不参与** `hal::pin` 物理引脚位图
/// （它没有物理引脚），仿真下的唯一性只由类型层保证。
#[derive(Debug, PartialEq, Eq)]
pub struct MockPin {
    level: bool,
    output: bool,
    history: [bool; 8],
    history_len: u8,
}

impl MockPin {
    /// 输出引脚，初始电平 `initial`。
    pub fn output(initial: bool) -> Self {
        Self {
            level: initial,
            output: true,
            history: [false; 8],
            history_len: 0,
        }
    }
    /// 输入引脚，外部电平 `level`。
    pub fn input(level: bool) -> Self {
        Self {
            level,
            output: false,
            history: [false; 8],
            history_len: 0,
        }
    }
    /// 输出引脚最近的电平变化序列（最多 8 次，旧的在前）。输入引脚/未写过时为空。
    pub fn history(&self) -> &[bool] {
        &self.history[..self.history_len as usize]
    }
    fn record(&mut self, level: bool) {
        let n = self.history_len as usize;
        if n < 8 {
            self.history[n] = level;
            self.history_len += 1;
        } else {
            // 满了就左移一格，保留最近 8 次。
            self.history.copy_within(1..8, 0);
            self.history[7] = level;
        }
    }
    /// 当前电平（输出驱动值或输入读数）。
    pub fn level(&self) -> bool {
        self.level
    }
    /// 是否为输出引脚。
    pub fn is_output(&self) -> bool {
        self.output
    }
    /// 外部改变输入电平（模拟按键/信号）。
    pub fn drive_input(&mut self, level: bool) {
        if !self.output {
            self.level = level;
        }
    }
}

impl embedded_hal::digital::ErrorType for MockPin {
    // 与 `MockSpiBus`/`GpioPin` 同为 `HalError`：`SpiDevice` 要求片选与总线错误类型一致。
    type Error = HalError;
}

impl embedded_hal::digital::OutputPin for MockPin {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        if self.output {
            self.level = false;
            self.record(false);
        }
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        if self.output {
            self.level = true;
            self.record(true);
        }
        Ok(())
    }
}

impl embedded_hal::digital::StatefulOutputPin for MockPin {
    fn is_set_high(&mut self) -> Result<bool, Self::Error> {
        Ok(self.output && self.level)
    }
    fn is_set_low(&mut self) -> Result<bool, Self::Error> {
        Ok(self.output && !self.level)
    }
}

impl embedded_hal::digital::InputPin for MockPin {
    fn is_high(&mut self) -> Result<bool, Self::Error> {
        Ok(self.output || self.level)
    }
    fn is_low(&mut self) -> Result<bool, Self::Error> {
        Ok(!(self.output || self.level))
    }
}

// ============================ SPI ============================

/// mock SPI 回环总线。见模块文档。
#[derive(Debug)]
pub struct MockSpiBus {
    /// 最近一次 `write`/`transfer_in_place` 写出的字节（最多记录 8 个）。
    pub last_write: [u8; 8],
    /// `last_write` 里有效字节数。
    pub last_write_len: usize,
    /// `read` 时主机移出的空闲字节（MISO 回环得到的就是它）。
    pub idle_byte: u8,
    /// 完成的 `flush` 次数。
    pub flushes: u32,
    /// 是否处于故障注入态：下一次操作返回 `Err(HalError::Bus)`（验证错误传播）。
    pub fail_next: bool,
}

impl MockSpiBus {
    /// 新建回环总线（空闲字节 `0xFF`）。
    pub fn new() -> Self {
        Self {
            last_write: [0; 8],
            last_write_len: 0,
            idle_byte: 0xFF,
            flushes: 0,
            fail_next: false,
        }
    }
    fn record_write(&mut self, words: &[u8]) {
        let n = words.len().min(8);
        self.last_write[..n].copy_from_slice(&words[..n]);
        self.last_write_len = n;
    }
    fn check_fault(&mut self) -> Result<(), HalError> {
        if self.fail_next {
            self.fail_next = false;
            Err(HalError::Bus)
        } else {
            Ok(())
        }
    }
}

impl Default for MockSpiBus {
    fn default() -> Self {
        Self::new()
    }
}

impl super::reclaim::TrackedResource for MockSpiBus {
    fn token(&self) -> Option<&super::reclaim::Tracked> {
        None
    }
}

impl embedded_hal::spi::ErrorType for MockSpiBus {
    type Error = HalError;
}

impl embedded_hal::spi::SpiBus<u8> for MockSpiBus {
    fn read(&mut self, words: &mut [u8]) -> Result<(), Self::Error> {
        self.check_fault()?;
        // 主机读时移出空闲字节；回环把它原样收回。
        for w in words.iter_mut() {
            *w = self.idle_byte;
        }
        Ok(())
    }
    fn write(&mut self, words: &[u8]) -> Result<(), Self::Error> {
        self.check_fault()?;
        self.record_write(words);
        Ok(())
    }
    fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Self::Error> {
        self.check_fault()?;
        self.record_write(write);
        for (i, r) in read.iter_mut().enumerate() {
            *r = write.get(i).copied().unwrap_or(self.idle_byte);
        }
        Ok(())
    }
    fn transfer_in_place(&mut self, words: &mut [u8]) -> Result<(), Self::Error> {
        self.check_fault()?;
        // 回环：发出的字节 == 收回的字节，缓冲内容不变。
        self.record_write(words);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.check_fault()?;
        self.flushes = self.flushes.wrapping_add(1);
        Ok(())
    }
}

// ============================ I2C ============================

/// mock I2C 从设备：一个地址 + 128 字节寄存器文件 + 当前寄存器指针。
///
/// M3-4-D：寄存器文件由 8 字节扩到 [`MockI2c::REG_COUNT`] = 128 字节（指针按长度回绕）。
/// 动机是 DPS310 的寄存器空间（0x00..0x28 含 18 字节校准块）放不进 8 字节；既有自测只用 0..7
/// 的读写，扩大文件不改变它的期望。
#[derive(Debug)]
pub struct MockI2c {
    /// 从设备 7 位地址（默认 `0x50`）。
    pub addr: u8,
    /// 寄存器文件（128 字节）。
    pub regs: [u8; 128],
    /// 当前寄存器指针。
    pub reg: u8,
    /// 成功的写事务数。
    pub writes: u32,
    /// 成功的读事务数。
    pub reads: u32,
    /// M3-4-C：成功的总线级恢复次数（`RecoverableBus::recover_bus`）。
    pub recovers: u32,
    /// M3-4-C：为 `true` 时 `recover_bus()` 返回 `Err(HalError::Bus)`（自测覆盖失败分支）。
    pub fail_recover: bool,
    /// M3-4-D：为 `true` 时**下一次**事务返回 `Err(HalError::Bus)` 并自动清零（总线错误注入）。
    pub fail_next: bool,
}

impl MockI2c {
    /// 寄存器文件字节数（地址按它回绕）。
    pub const REG_COUNT: usize = 128;

    /// 新建从设备：地址 `addr`，寄存器初值全 0。
    pub fn new(addr: u8) -> Self {
        Self {
            addr,
            regs: [0; 128],
            reg: 0,
            writes: 0,
            reads: 0,
            recovers: 0,
            fail_recover: false,
            fail_next: false,
        }
    }

    /// 读寄存器文件里的值（诊断/断言用；不回绕指针、不计数）。
    pub fn reg_value(&self, reg: u8) -> u8 {
        self.regs[(reg as usize) % Self::REG_COUNT]
    }

    /// 写寄存器文件里的值（搭测试场景用；不改指针、不计数）。
    pub fn set_reg(&mut self, reg: u8, value: u8) {
        self.regs[(reg as usize) % Self::REG_COUNT] = value;
    }

    /// 批量写寄存器文件（`(寄存器, 值)` 列表）。
    pub fn set_regs(&mut self, pairs: &[(u8, u8)]) {
        for &(reg, value) in pairs {
            self.set_reg(reg, value);
        }
    }
}

/// M3-4-C（C3）：mock 的总线级恢复——只清寄存器指针并计数（寄存器内容属于"从设备"，不因
/// 总线恢复而改变）；`fail_recover=true` 时返回 `Err(HalError::Bus)` 供自测覆盖失败路径。
impl super::bus::RecoverableBus for MockI2c {
    fn recover_bus(&mut self) -> Result<(), HalError> {
        if self.fail_recover {
            return Err(HalError::Bus);
        }
        self.reg = 0;
        self.recovers = self.recovers.wrapping_add(1);
        Ok(())
    }
}

impl super::reclaim::TrackedResource for MockI2c {
    fn token(&self) -> Option<&super::reclaim::Tracked> {
        None
    }
}

impl embedded_hal::i2c::ErrorType for MockI2c {
    type Error = HalError;
}

/// M3-4-D：mock 从设备也是"已绑定 7 位地址"的句柄（驱动层只要 [`super::i2c::I2cTarget`]）。
impl super::i2c::I2cTarget for MockI2c {
    fn addr7(&self) -> u8 {
        self.addr
    }
}

impl embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress> for MockI2c {
    fn transaction(
        &mut self,
        address: embedded_hal::i2c::SevenBitAddress,
        operations: &mut [embedded_hal::i2c::Operation<'_>],
    ) -> Result<(), Self::Error> {
        // 总线错误注入（M3-4-D）：只影响下一次事务，模拟"地址之后的传输失败"。
        if self.fail_next {
            self.fail_next = false;
            return Err(HalError::Bus);
        }
        if address != self.addr {
            // 没有设备应答该地址。
            return Err(HalError::NoAck);
        }
        for op in operations.iter_mut() {
            match op {
                embedded_hal::i2c::Operation::Write(bytes) => {
                    let mut it = bytes.iter();
                    if let Some(&first) = it.next() {
                        self.reg = first;
                    }
                    for &b in it {
                        let idx = (self.reg as usize) % Self::REG_COUNT;
                        self.regs[idx] = b;
                        self.reg = self.reg.wrapping_add(1);
                    }
                    self.writes = self.writes.wrapping_add(1);
                }
                embedded_hal::i2c::Operation::Read(buf) => {
                    for b in buf.iter_mut() {
                        let idx = (self.reg as usize) % Self::REG_COUNT;
                        *b = self.regs[idx];
                        self.reg = self.reg.wrapping_add(1);
                    }
                    self.reads = self.reads.wrapping_add(1);
                }
            }
        }
        Ok(())
    }
}

// ============================ UART ============================

/// mock 同步串口：`echo=true` 时写出的字节立即进入读缓冲（环回）；`echo=false` 时读缓冲为空。
#[derive(Debug)]
pub struct MockUart {
    rx: [u8; 16],
    rx_len: usize,
    /// 最近写出的字节（最多 16 个）。
    pub tx: [u8; 16],
    /// `tx` 有效字节数。
    pub tx_len: usize,
    /// 完成的 `flush` 次数。
    pub flushes: u32,
    /// 是否环回（写 → 读）。
    pub echo: bool,
}

impl MockUart {
    /// 新建串口；`echo=true` 为环回（写出的字节可被读回）。
    pub fn new(echo: bool) -> Self {
        Self {
            rx: [0; 16],
            rx_len: 0,
            tx: [0; 16],
            tx_len: 0,
            flushes: 0,
            echo,
        }
    }
    /// 读缓冲里可读字节数。
    pub fn available(&self) -> usize {
        self.rx_len
    }
}

impl embedded_io::ErrorType for MockUart {
    type Error = HalError;
}

impl embedded_io::Write for MockUart {
    fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        let n = buf.len().min(16);
        self.tx[..n].copy_from_slice(&buf[..n]);
        self.tx_len = n;
        if self.echo {
            let room = 16 - self.rx_len;
            let m = n.min(room);
            self.rx[self.rx_len..self.rx_len + m].copy_from_slice(&buf[..m]);
            self.rx_len += m;
        }
        Ok(n)
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.flushes = self.flushes.wrapping_add(1);
        Ok(())
    }
}

impl embedded_io::Read for MockUart {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        let n = buf.len().min(self.rx_len);
        buf[..n].copy_from_slice(&self.rx[..n]);
        // 把剩余字节前移。
        self.rx.copy_within(n..self.rx_len, 0);
        self.rx_len -= n;
        Ok(n)
    }
}

// ============================ Delay ============================

/// mock 延时：只累计请求的纳秒/调用次数（不忙等），用来验证 `DelayNs` 的默认方法路由。
#[derive(Debug, Clone, Copy, Default)]
pub struct MockDelay {
    /// 累计请求的纳秒数。
    pub total_ns: u64,
    /// `delay_ns` 被调用的次数。
    pub calls: u32,
}

impl embedded_hal::delay::DelayNs for MockDelay {
    fn delay_ns(&mut self, ns: u32) {
        self.total_ns += ns as u64;
        self.calls = self.calls.wrapping_add(1);
    }
}

// ============================ DMA ============================

/// mock DMA：用普通循环实现 `MemCopy`，记录传输次数与最后长度。
#[derive(Debug, Clone, Copy, Default)]
pub struct MockDma {
    /// 完成的拷贝次数。
    pub transfers: u32,
    /// 最后一次拷贝的字数。
    pub last_words: usize,
}

impl super::dma::MemCopy for MockDma {
    type Error = HalError;
    fn copy_words(&mut self, src: &[u32], dst: &mut [u32]) -> Result<(), Self::Error> {
        if src.len() != dst.len() || src.is_empty() {
            return Err(HalError::Config);
        }
        dst.copy_from_slice(src);
        self.transfers = self.transfers.wrapping_add(1);
        self.last_words = src.len();
        Ok(())
    }
}

// ============================ IRQ ============================

/// mock 中断控制器：128 条中断的使能位图与挂起位图。
#[derive(Debug, Clone, Copy)]
pub struct MockIrq {
    enabled: [u32; 4],
    pending: [u32; 4],
}

impl MockIrq {
    /// 新建（全部禁用、无挂起）。
    pub fn new() -> Self {
        Self {
            enabled: [0; 4],
            pending: [0; 4],
        }
    }
    fn locate(irq: u16) -> Result<(usize, u32), HalError> {
        if irq >= 128 {
            return Err(HalError::Config);
        }
        Ok(((irq as usize) / 32, 1u32 << (irq % 32)))
    }
}

impl Default for MockIrq {
    fn default() -> Self {
        Self::new()
    }
}

impl super::irq::Controller for MockIrq {
    type Error = HalError;
    fn enable(&mut self, irq: u16) -> Result<(), Self::Error> {
        let (w, b) = Self::locate(irq)?;
        self.enabled[w] |= b;
        Ok(())
    }
    fn disable(&mut self, irq: u16) -> Result<(), Self::Error> {
        let (w, b) = Self::locate(irq)?;
        self.enabled[w] &= !b;
        Ok(())
    }
    fn is_enabled(&self, irq: u16) -> Result<bool, Self::Error> {
        let (w, b) = Self::locate(irq)?;
        Ok(self.enabled[w] & b != 0)
    }
    fn set_pending(&mut self, irq: u16) -> Result<(), Self::Error> {
        let (w, b) = Self::locate(irq)?;
        self.pending[w] |= b;
        Ok(())
    }
    fn clear_pending(&mut self, irq: u16) -> Result<(), Self::Error> {
        let (w, b) = Self::locate(irq)?;
        self.pending[w] &= !b;
        Ok(())
    }
    fn is_pending(&self, irq: u16) -> Result<bool, Self::Error> {
        let (w, b) = Self::locate(irq)?;
        Ok(self.pending[w] & b != 0)
    }
}

impl embedded_io::ReadReady for MockUart {
    fn read_ready(&mut self) -> Result<bool, Self::Error> {
        Ok(self.rx_len > 0)
    }
}

impl embedded_io::WriteReady for MockUart {
    fn write_ready(&mut self) -> Result<bool, Self::Error> {
        Ok(true)
    }
}
