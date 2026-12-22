//! 共享 I2C 总线（M1.2 资源所有权）：一条总线 → 多个从设备 handle。
//!
//! # 分工
//!
//! - 独占式总线句柄（如 `hal::stm32f4::I2c`）是 `!Copy` 的唯一所有者，直接实现
//!   `embedded_hal::i2c::I2c<SevenBitAddress>`；单设备场景无需本模块。
//! - 多个从设备共享同一条总线时，用 [`SharedI2c`] 包住独占句柄，再为每个从设备取一个固定地址的
//!   [`I2cDevice`]。每个设备的事务在**整个 operations 切片**期间持有 [`super::lock::BusLock`]
//!   （内核互斥锁，带优先级继承），因此不会有两个任务同时驱动 START/STOP。
//! - 本模块平台无关、不碰寄存器（纯度检查覆盖）。
//!
//! # repeated START 现况（不得虚报）
//!
//! **不支持**。底层轮询驱动对每次 `write`/`read` 各自产生完整的 START…STOP；`transaction`
//! 只是按顺序执行多条独立事务并全程持锁。因此 `[Write, Read]` 不是原子"写指针 + repeated START
//! 读"，只是两次相邻的完整事务；本板没有第二主设备，所以这种写法在当前硬件上可用，但协议上
//! 不等价。真正实现合并事务属于后续工作，未完成前一律标注 `NOT IMPLEMENTED`。
//!
//! # 边界
//!
//! - 锁只在任务上下文使用（见 [`super::lock`] 模块文档）；ISR 不得取锁。
//! - [`SharedI2c::with_bus`] 绕过地址语义直接访问底层总线（诊断/特殊序列），闭包内不得再次调用
//!   本总线上设备的 `transaction`（同一任务重复加锁会 `fail_fast`）。

use core::cell::UnsafeCell;

use super::HalError;
use super::lock::BusLock;

/// 可被多个 [`I2cDevice`] 共享的 I2C 总线（`!Copy`/`!Clone`；设备以共享引用借用它）。
///
/// 约束 `B::Error = HalError`：共享层需要能表达"地址不匹配/总线被占用"等统一错误。
pub struct SharedI2c<B> {
    lock: BusLock,
    bus: UnsafeCell<B>,
}

// SAFETY: `bus` 只在持有 `lock` 时被可变访问；`with_bus` 与 `I2cDevice::transaction` 都先取锁。
unsafe impl<B: Send> Sync for SharedI2c<B> {}

impl<B: super::reclaim::TrackedResource> SharedI2c<B> {
    /// 用一条独占总线创建共享总线对象（此后总线只能经它访问）。
    ///
    /// M2-09：底层总线句柄从此归共享对象所有，撤销其任务终止回收记录（与 `SharedSpiBus::new` 相同）。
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

impl<B> SharedI2c<B> {
    /// 在持锁状态下独占访问底层总线（诊断或特殊序列；绕过从设备地址抽象）。
    pub fn with_bus<R>(&self, f: impl FnOnce(&mut B) -> R) -> R {
        let _guard = self.lock.acquire();
        // SAFETY: 持有 lock，无其它路径能同时得到 &mut B。
        f(unsafe { &mut *self.bus.get() })
    }

    /// 为指定 7 位地址的从设备创建一个设备句柄（同一地址可取多个，但同一时刻只有一个在事务中）。
    pub fn device(&self, addr7: u8) -> I2cDevice<'_, B> {
        I2cDevice {
            bus: self,
            addr: addr7,
        }
    }

    /// 发生过多少次锁竞争（诊断/自测用）。
    pub fn contention(&self) -> u32 {
        self.lock.contention()
    }

    /// 锁当前是否被持有（诊断）。
    pub fn is_locked(&self) -> bool {
        self.lock.is_held()
    }
}

/// 共享总线上固定 7 位地址的一个从设备（`!Copy`）。
///
/// 实现 `embedded_hal::i2c::I2c<SevenBitAddress>`；trait 方法里的 `address` 必须等于本句柄的
/// 固定地址，否则返回 `Err(HalError::Config)`（防止把 A 设备的句柄误用于 B 地址）。
pub struct I2cDevice<'a, B> {
    bus: &'a SharedI2c<B>,
    addr: u8,
}

impl<B> I2cDevice<'_, B> {
    /// 本设备固定的 7 位地址。
    pub fn address(&self) -> u8 {
        self.addr
    }
    /// 底层共享总线的竞争计数（诊断）。
    pub fn bus_contention(&self) -> u32 {
        self.bus.lock.contention()
    }
}

impl<B> embedded_hal::i2c::ErrorType for I2cDevice<'_, B>
where
    B: embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress, Error = HalError>,
{
    type Error = HalError;
}

impl<B> embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress> for I2cDevice<'_, B>
where
    B: embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress, Error = HalError>,
{
    fn transaction(
        &mut self,
        address: embedded_hal::i2c::SevenBitAddress,
        operations: &mut [embedded_hal::i2c::Operation<'_>],
    ) -> Result<(), Self::Error> {
        if address != self.addr {
            return Err(HalError::Config);
        }
        let _guard = self.bus.lock.acquire();
        // SAFETY: 持有 lock，无其它路径能同时得到 &mut B。
        let bus = unsafe { &mut *self.bus.bus.get() };
        bus.transaction(address, operations)
    }
}

/// M2-03：判断 `operations[i]` 与 `operations[i+1]` 是否应合并为一次 repeated START 事务
/// （`Write → Read`）。纯函数、平台无关，可在 mock/主机上单测；STM32F4 适配器与任何总线
/// 实现共用同一判定。
pub fn should_merge_write_read(
    operations: &[embedded_hal::i2c::Operation<'_>],
    i: usize,
) -> bool {
    matches!(operations.get(i), Some(embedded_hal::i2c::Operation::Write(_)))
        && matches!(operations.get(i + 1), Some(embedded_hal::i2c::Operation::Read(_)))
}
