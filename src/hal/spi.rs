//! 片选（CS）驱动的 `SpiDevice` 组合层：把 [`SpiBus<u8>`] 总线 + 一个 [`OutputPin`] 片选
//! 组成 `embedded-hal` 1.0 的 [`SpiDevice<u8>`]，实现"锁总线 → 拉低 CS → 按序执行事务操作 →
//! `flush` → 释放 CS"的合同。
//!
//! 本文件**平台无关、不碰寄存器**（`./run.sh --check` 的 HAL 纯度检查覆盖它）：
//!
//! - 实机：[`crate::hal::stm32f4::spi_device`] 用 `hal::stm32f4::Spi`（H7 驱动）+ `GpioPin` 片选
//!   + `DwtDelay`；
//! - mock / QEMU：[`crate::hal::mock::MockSpiBus`] + `MockPin` + `MockDelay`（见自测 `hal.mock_traits`）。
//!
//! # 语义
//!
//! - `transaction(&mut [Operation])`：片选有效（默认低有效）→ 依次执行 `Read`/`Write`/`Transfer`/
//!   `TransferInPlace`，`DelayNs(ns)` 交给 `DelayNs` 实现 → 全部成功后 `SpiBus::flush` →
//!   释放片选。**出错时也会释放片选**，且总线错误优先于释放片选时的错误（embedded-hal 合同）。
//! - `read`/`write`/`transfer`/`transfer_in_place` 走 `SpiDevice` 的默认方法，等价于只含一个
//!   操作的事务（同样会拉低再释放 CS）。
//! - 片选极性：默认**低有效**（大多数 SPI 从设备）；高有效器件用 [`CsSpiDevice::active_high`]。
//! - 并发：`CsSpiDevice` 独占 `bus` 与片选句柄（所有权），同一总线上多从设备时每个设备各持一个
//!   组合对象；本平台没有共享总线锁（独占所有权即保证不会并发事务）。

use super::{DelayNs, OutputPin, SpiBus, SpiDevice};
use embedded_hal::spi::Operation;

/// 片选统计（诊断/断言用）：事务数、实际驱动 CS 有效的次数、释放 CS 的次数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CsStats {
    /// 进入 `transaction` 的次数（含失败的事务）。
    pub transactions: u32,
    /// 成功把 CS 拉到有效电平的次数。
    pub cs_asserts: u32,
    /// 成功把 CS 释放到无效电平的次数。
    pub cs_deasserts: u32,
}

/// 带片选的 SPI 设备：`B` 是 SPI 总线实现（[`SpiBus<u8>`]），`CS` 是片选输出引脚
/// （[`OutputPin`]，错误类型必须与总线一致），`D` 是事务内 `Operation::DelayNs` 用的延时实现。
#[derive(Debug)]
pub struct CsSpiDevice<B, CS, D> {
    bus: B,
    cs: CS,
    delay: D,
    active_low: bool,
    stats: CsStats,
}

impl<B, CS, D> CsSpiDevice<B, CS, D>
where
    B: SpiBus<u8>,
    CS: OutputPin<Error = B::Error>,
    D: DelayNs,
{
    /// 新建 **低有效** 片选的设备（多数 SPI 从设备：CS 低电平选中）。
    pub fn new(bus: B, cs: CS, delay: D) -> Self {
        Self { bus, cs, delay, active_low: true, stats: CsStats::default() }
    }

    /// 新建 **高有效** 片选的设备（CS 高电平选中）。
    pub fn active_high(bus: B, cs: CS, delay: D) -> Self {
        Self { bus, cs, delay, active_low: false, stats: CsStats::default() }
    }

    /// 底层 SPI 总线（只读）。
    pub fn bus(&self) -> &B {
        &self.bus
    }

    /// 底层 SPI 总线（可变；诊断或故障注入用）。
    pub fn bus_mut(&mut self) -> &mut B {
        &mut self.bus
    }

    /// 片选引脚（只读；读回电平/历史用）。
    pub fn cs(&self) -> &CS {
        &self.cs
    }

    /// 事务内延时器（只读）。
    pub fn delay(&self) -> &D {
        &self.delay
    }

    /// 片选统计。
    pub fn stats(&self) -> CsStats {
        self.stats
    }

    /// 片选是否为低有效。
    pub fn is_active_low(&self) -> bool {
        self.active_low
    }

    fn assert_cs(&mut self) -> Result<(), B::Error> {
        if self.active_low { self.cs.set_low() } else { self.cs.set_high() }
    }

    fn deassert_cs(&mut self) -> Result<(), B::Error> {
        if self.active_low { self.cs.set_high() } else { self.cs.set_low() }
    }
}

impl<B, CS, D> embedded_hal::spi::ErrorType for CsSpiDevice<B, CS, D>
where
    B: SpiBus<u8>,
    CS: OutputPin<Error = B::Error>,
    D: DelayNs,
{
    type Error = B::Error;
}

impl<B, CS, D> SpiDevice<u8> for CsSpiDevice<B, CS, D>
where
    B: SpiBus<u8>,
    CS: OutputPin<Error = B::Error>,
    D: DelayNs,
{
    fn transaction(&mut self, operations: &mut [Operation<'_, u8>]) -> Result<(), Self::Error> {
        self.stats.transactions = self.stats.transactions.wrapping_add(1);
        // 1) 选中设备。
        self.assert_cs()?;
        self.stats.cs_asserts = self.stats.cs_asserts.wrapping_add(1);

        // 2) 按序执行事务操作；第一个错误即停止后续操作。
        let mut result: Result<(), B::Error> = Ok(());
        for op in operations.iter_mut() {
            let step = match op {
                Operation::Read(buf) => self.bus.read(buf),
                Operation::Write(buf) => self.bus.write(buf),
                Operation::Transfer(read, write) => self.bus.transfer(read, write),
                Operation::TransferInPlace(buf) => self.bus.transfer_in_place(buf),
                Operation::DelayNs(ns) => {
                    self.delay.delay_ns(*ns);
                    Ok(())
                }
            };
            if let Err(e) = step {
                result = Err(e);
                break;
            }
        }

        // 3) 成功时 flush 总线（等移位完成）；失败时跳过 flush，直接进入释放片选。
        if result.is_ok() {
            result = self.bus.flush();
        }

        // 4) 无论成功失败都释放片选；总线错误优先于释放片选时的错误。
        let released = self.deassert_cs();
        if released.is_ok() {
            self.stats.cs_deasserts = self.stats.cs_deasserts.wrapping_add(1);
        }
        match result {
            Ok(()) => released,
            Err(e) => Err(e),
        }
    }
}
