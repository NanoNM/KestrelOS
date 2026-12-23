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
//!   释放片选。**出错时也会释放片选**：失败后先尽力 `flush` 一次（有界等待总线空闲，避免残余
//!   移位帧影响下一个设备），保留原始总线错误；总线错误优先于释放片选时的错误（embedded-hal 合同）。
//! - `bus_mut()` 是**独占式**设备专用的故障注入/诊断后门（`&mut self`，不会与事务并行）；
//!   共享式 [`SharedSpiDevice`] 不提供它，只有显式持锁的 [`SharedSpiBus::with_bus`]。
//! - `read`/`write`/`transfer`/`transfer_in_place` 走 `SpiDevice` 的默认方法，等价于只含一个
//!   操作的事务（同样会拉低再释放 CS）。
//! - 片选极性：默认**低有效**（大多数 SPI 从设备）；高有效器件用 [`CsSpiDevice::active_high`]。
//! - 并发：[`CsSpiDevice`] **独占** `bus` 与片选句柄（`!Copy`，总线被 move 进设备），因此不存在第二个
//!   访问者；要把**一条总线**分给多个片选设备，使用 [`SharedSpiBus`] + [`SharedSpiDevice`]：
//!   每个设备有自己的 CS，但总线是共享的，事务期间持有 [`super::lock::BusLock`]。
//!   **CS 独占不等于总线安全**：互斥点在"总线锁 + CS 窗口"同一临界段里，而不是谁持有 CS。
//! - 错误路径：CS 释放失败只有在总线操作全部成功时才会作为错误返回；总线错误优先。

use core::cell::UnsafeCell;

use super::lock::BusLock;
use super::{DelayNs, HalError, OutputPin, SpiBus, SpiDevice, StatefulOutputPin};
use crate::kernel::ipc::Timeout;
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
        Self {
            bus,
            cs,
            delay,
            active_low: true,
            stats: CsStats::default(),
        }
    }

    /// 新建 **高有效** 片选的设备（CS 高电平选中）。
    pub fn active_high(bus: B, cs: CS, delay: D) -> Self {
        Self {
            bus,
            cs,
            delay,
            active_low: false,
            stats: CsStats::default(),
        }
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
        if self.active_low {
            self.cs.set_low()
        } else {
            self.cs.set_high()
        }
    }

    fn deassert_cs(&mut self) -> Result<(), B::Error> {
        if self.active_low {
            self.cs.set_high()
        } else {
            self.cs.set_low()
        }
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

        // 3) 成功时 flush 总线（等移位完成，错误向上返回）；失败时也**尽力** flush 一次
        //    （有界等待总线空闲，避免"移位寄存器里还留着上一帧时 CS 已抬高、下一设备接手"），
        //    但保留原始总线错误、不覆盖它。
        if result.is_ok() {
            result = self.bus.flush();
        } else {
            let _ = self.bus.flush();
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

// ===========================================================================
// 共享 SPI 总线（M1.2）：一条总线 → 多个带各自片选的设备
// ===========================================================================

/// 可被多个 [`SharedSpiDevice`] 共享的 SPI 总线。
///
/// 内部是"总线锁 + 被锁保护的总线"：只有持有 [`BusLock`] 的路径才能得到 `&mut B`。
/// `!Copy`/`!Clone`；设备通过共享引用借用它（`&SharedSpiBus<B>`），因此共享的是**访问权**，
/// 不是总线所有权的副本。`SharedSpiBus::with_bus` 的闭包期间独占总线（诊断/整段操作）。
///
/// 锁的边界见 [`super::lock`]：自旋、不公平、不可重入、**只在任务上下文使用**。
pub struct SharedSpiBus<B> {
    lock: BusLock,
    bus: UnsafeCell<B>,
}

// SAFETY: `bus` 只在持有 `lock`（`BusLock`，原子 compare_exchange 获取）时被可变访问；
// `BusLock` 保证同一时刻至多一个持有者。`with_bus` 与每个共享设备事务都先取锁。
unsafe impl<B: Send> Sync for SharedSpiBus<B> {}

impl<B: super::reclaim::TrackedResource> SharedSpiBus<B> {
    /// 用一条总线创建共享总线对象（此后总线只能经它访问）。
    ///
    /// M2-09：底层总线句柄从此归共享对象所有（生命周期由借用保证），撤销它的任务终止回收
    /// 记录——否则创建它的任务退出时会把其它任务仍在使用中的总线 deinit 掉。
    pub fn new(bus: B) -> Self {
        if let Some(t) = super::reclaim::TrackedResource::token(&bus) {
            t.disarm();
        }
        Self {
            lock: BusLock::new(),
            bus: UnsafeCell::new(bus),
        }
    }
}

impl<B> SharedSpiBus<B> {
    /// 在持锁状态下独占访问底层总线（整段互斥；诊断或特殊序列用）。
    pub fn with_bus<R>(&self, f: impl FnOnce(&mut B) -> R) -> R {
        let _guard = self.lock.acquire();
        // SAFETY: 持有 lock，无其它路径可同时得到 &mut B。
        f(unsafe { &mut *self.bus.get() })
    }

    /// 为这条总线创建一个带片选的设备（每个设备拥有自己的 CS 引脚）。
    pub fn device<CS, D>(&self, cs: CS, delay: D) -> SharedSpiDevice<'_, B, CS, D> {
        SharedSpiDevice {
            bus: self,
            cs,
            delay,
            active_low: true,
            stats: CsStats::default(),
            cs_orphans: 0,
        }
    }

    /// 发生过多少次锁竞争（诊断/自测用：证明共享确实被串行化）。
    pub fn contention(&self) -> u32 {
        self.lock.contention()
    }

    /// 锁当前是否被持有（诊断）。
    pub fn is_locked(&self) -> bool {
        self.lock.is_held()
    }

    /// 发生过多少次等锁超时（诊断/自测用；M3-4-C）。
    pub fn lock_timeouts(&self) -> u32 {
        self.lock.timeouts()
    }
}

/// 共享总线上的一个 SPI 设备：`&SharedSpiBus<B>` + 自己的 `CS: OutputPin` + `D: DelayNs`。
///
/// `SpiDevice::transaction` 的临界段 = **取总线锁 → 拉 CS → 全部操作 → flush（成功时）→ 释放 CS → 释放锁**。
/// 整个窗口互斥；任何错误路径都由 RAII（锁守卫）与显式释放保证 CS 与锁都被收回。
pub struct SharedSpiDevice<'a, B, CS, D> {
    bus: &'a SharedSpiBus<B>,
    cs: CS,
    delay: D,
    active_low: bool,
    stats: CsStats,
    /// M3-4-C（C4）：事务开始时发现"片选仍处于有效电平"的次数（上一个持有者没释放，例如任务被终止）。
    cs_orphans: u32,
}

impl<'a, B, CS, D> SharedSpiDevice<'a, B, CS, D> {
    /// 高有效片选版本（与 [`CsSpiDevice::active_high`] 对应）。
    pub fn active_high(bus: &'a SharedSpiBus<B>, cs: CS, delay: D) -> Self {
        Self {
            bus,
            cs,
            delay,
            active_low: false,
            stats: CsStats::default(),
            cs_orphans: 0,
        }
    }
    /// 片选统计（本设备自己的计数）。
    pub fn stats(&self) -> CsStats {
        self.stats
    }
    /// 片选引脚（只读；读回电平/历史用）。
    pub fn cs(&self) -> &CS {
        &self.cs
    }
    /// 事务内延时器（只读）。
    pub fn delay(&self) -> &D {
        &self.delay
    }
    /// 是否低有效片选。
    pub fn is_active_low(&self) -> bool {
        self.active_low
    }
    /// 底层共享总线的竞争计数（诊断）。
    pub fn bus_contention(&self) -> u32 {
        self.bus.lock.contention()
    }
    /// 底层共享总线的等锁超时计数（诊断；M3-4-C）。
    pub fn bus_timeouts(&self) -> u32 {
        self.bus.lock.timeouts()
    }
    /// M3-4-C（C4）：事务开始时"片选仍为有效电平（孤儿片选）"被收回的次数（诊断/自测）。
    pub fn cs_orphans(&self) -> u32 {
        self.cs_orphans
    }
}

impl<B, CS, D> embedded_hal::spi::ErrorType for SharedSpiDevice<'_, B, CS, D>
where
    B: SpiBus<u8>,
    CS: OutputPin<Error = B::Error> + StatefulOutputPin,
    D: DelayNs,
{
    type Error = B::Error;
}

impl<B, CS, D> SpiDevice<u8> for SharedSpiDevice<'_, B, CS, D>
where
    B: SpiBus<u8>,
    CS: OutputPin<Error = B::Error> + StatefulOutputPin,
    D: DelayNs,
{
    fn transaction(&mut self, operations: &mut [Operation<'_, u8>]) -> Result<(), Self::Error> {
        self.transaction_locked(operations, None, || unreachable!())
    }
}

impl<'a, B, CS, D> SharedSpiDevice<'a, B, CS, D>
where
    B: SpiBus<u8>,
    CS: OutputPin<Error = B::Error> + StatefulOutputPin,
    D: DelayNs,
{
    /// 事务核心（M3-4-C：把"等锁方式"参数化；CS 归位 + 原有 5 步窗口照旧）。
    ///
    /// `timeout = None` = 永久等待（trait 实现用，语义与 M1.2 完全相同）；
    /// `Some(t)` = 等锁有界，超时用 `lock_timeout_err()` 构造错误。
    fn transaction_locked<E, F>(
        &mut self,
        operations: &mut [Operation<'_, u8>],
        timeout: Option<Timeout>,
        lock_timeout_err: F,
    ) -> Result<(), E>
    where
        B: SpiBus<u8, Error = E>,
        CS: OutputPin<Error = E> + StatefulOutputPin,
        F: FnOnce() -> E,
    {
        self.stats.transactions = self.stats.transactions.wrapping_add(1);

        // 1) 取总线锁：从这里开始直到函数返回都是本设备的独占窗口（CS 窗口在锁内）。
        let guard = match timeout {
            None => self.bus.lock.acquire(),
            Some(t) => match self.bus.lock.acquire_timeout(t) {
                Ok(g) => g,
                Err(_) => return Err(lock_timeout_err()),
            },
        };
        // SAFETY: guard 持有 BusLock；在 guard 释放前没有其它路径能访问总线。
        let bus = unsafe { &mut *self.bus.bus.get() };

        // 1b) M3-4-C（C4）：**CS 归位**。上一个持有者（最可能是被终止的任务）若把片选留在
        //     **有效**电平，先收回并计数（`cs_orphans`）。否则残留的有效电平会让本设备与"上一个
        //     被杀任务选中的从设备"同时被选中，甚至让整条总线看起来永远在事务里。
        //     归位是"写无效电平"，本来就无效时也无害（幂等）。
        let orphan = if self.active_low {
            self.cs.is_set_low().unwrap_or(false)
        } else {
            self.cs.is_set_high().unwrap_or(false)
        };
        // 只有**确实为孤儿**时才写：正常路径不多写一次、不改变片选历史（现有断言依赖精确历史）。
        if orphan {
            self.cs_orphans = self.cs_orphans.wrapping_add(1);
            if self.active_low {
                self.cs.set_high()?;
            } else {
                self.cs.set_low()?;
            }
        }

        // 2) 选中设备。CS 设置失败：guard 在此提前返回到达作用域末尾时释放（总线锁不会泄漏）。
        if self.active_low {
            self.cs.set_low()?;
        } else {
            self.cs.set_high()?;
        }
        self.stats.cs_asserts = self.stats.cs_asserts.wrapping_add(1);

        // 3) 按序执行事务操作；第一个错误即停止后续操作。
        let mut result: Result<(), E> = Ok(());
        for op in operations.iter_mut() {
            let step = match op {
                Operation::Read(buf) => bus.read(buf),
                Operation::Write(buf) => bus.write(buf),
                Operation::Transfer(read, write) => bus.transfer(read, write),
                Operation::TransferInPlace(buf) => bus.transfer_in_place(buf),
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

        // 4) 成功时 flush（错误向上返回）；失败时也**尽力** flush 一次（有界等待总线空闲，
        //    避免残余移位帧串到下一个设备），但保留原始错误不覆盖它。
        if result.is_ok() {
            result = bus.flush();
        } else {
            let _ = bus.flush();
        }

        // 5) 无论成功失败都释放 CS；总线错误优先于释放 CS 的错误。
        let released = if self.active_low {
            self.cs.set_high()
        } else {
            self.cs.set_low()
        };
        if released.is_ok() {
            self.stats.cs_deasserts = self.stats.cs_deasserts.wrapping_add(1);
        }
        let outcome = match result {
            Ok(()) => released,
            Err(e) => Err(e),
        };

        // 6) 显式释放总线锁（之后才返回；错误路径同样到达这里）。
        drop(guard);
        outcome
    }
}

impl<B, CS, D> SharedSpiDevice<'_, B, CS, D>
where
    B: SpiBus<u8, Error = HalError>,
    CS: OutputPin<Error = HalError> + StatefulOutputPin,
    D: DelayNs,
{
    /// M3-4-C（C1/C4）：**带等锁超时的事务**。
    ///
    /// 语义与 `SpiDevice::transaction` 完全相同（CS 覆盖整段事务、整段持锁、失败尽力 flush 后
    /// 释放 CS），只是等锁有界：超时 → `Err(HalError::Timeout)` 且不持锁、不拉 CS
    /// （计进 [`SharedSpiBus::lock_timeouts`]）。
    pub fn transaction_timeout(
        &mut self,
        timeout: Timeout,
        operations: &mut [Operation<'_, u8>],
    ) -> Result<(), HalError> {
        self.transaction_locked(operations, Some(timeout), || HalError::Timeout)
    }
}
