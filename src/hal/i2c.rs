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
//! # repeated START 现况（不得虚报；**M3-4-C 修正了此处旧说法**）
//!
//! **已支持"相邻 `Write → Read` 合并为一次 repeated START 事务"**（M2-03 起）：
//! 判定在纯函数 [`should_merge_write_read`]，真正发出合并序列的是底层总线实现
//! （`hal::stm32f4::I2c::transaction` 调用 `write_read`：`START → addr(W) → wr… → Sr → addr(R) → rd… → STOP`）。
//! 经 [`SharedI2c`]/[`I2cDevice`] 的事务**委托**底层 `B::transaction`，所以共享句柄同样得到合并语义。
//!
//! 未合并的组合（两条 `Write`、两条 `Read`、`Read` + `Write`）仍然是各自独立的 START…STOP；
//! 单独调用 `write()`/`read()` 也各是一条完整事务。因此"同一个 `operations` 切片"不等于"一次原子事务"——
//! 只有相邻 `[Write, Read]` 才是。
//!
//! **仍然不得虚报的两点**：① 数据相位（ACK 之后、repeated START 成功之后的读写序列）在本板上
//! 没有真实从器件 → `NOT VERIFIED`；② 总线恢复只做 `SWRST` + 重写配置（[`super::bus::RecoverableBus`]），
//! **不含 9 个 SCL 脉冲的消死锁**、不支持 10 位地址/SMBus。
//!
//! 历史说明：M1.2 设计文档（[`docs/architecture/m1-2-ownership-design.md`]）写的"repeated START 不支持"
//! 是当时的真实状态；M2-03 实现合并事务后该结论已不成立，历史文档只加注、不改历史验证结论。
//!
//! # 边界
//!
//! - 锁只在任务上下文使用（见 [`super::lock`] 模块文档）；ISR 不得取锁。
//! - [`SharedI2c::with_bus`] 绕过地址语义直接访问底层总线（诊断/特殊序列），闭包内不得再次调用
//!   本总线上设备的 `transaction`（同一任务重复加锁会 `fail_fast`）。
//! - 等锁超时（M3-4-C）：[`SharedI2c::recover_timeout`]、[`I2cDevice::transaction_timeout`]；trait
//!   `embedded_hal::i2c::I2c::transaction` 仍是永久等待（embedded-hal 1.0 没有超时参数）。

use core::cell::UnsafeCell;

use super::HalError;
use super::lock::BusLock;
use crate::kernel::ipc::Timeout;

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

    /// 发生过多少次等锁超时（诊断/自测用；M3-4-C）。
    pub fn lock_timeouts(&self) -> u32 {
        self.lock.timeouts()
    }

    /// 锁当前是否被持有（诊断）。
    pub fn is_locked(&self) -> bool {
        self.lock.is_held()
    }
}

impl<B: super::bus::RecoverableBus> SharedI2c<B> {
    /// M3-4-C（C3）：**总线级恢复**——先取总线锁，再委托 [`super::bus::RecoverableBus::recover_bus`]。
    ///
    /// 因为恢复发生在锁内，它不会插入另一个任务正在进行的设备事务中间；恢复失败即返回
    /// `Err(HalError::Bus)`（总线仍不可用，调用方应把设备标为 `Faulted`）。
    ///
    /// 边界：只复位/重写 I2C 外设状态与配置（**不含 9 个 SCL 脉冲的消死锁**，见
    /// [`super::bus`] 模块文档）。
    pub fn recover(&self) -> Result<(), HalError> {
        let _guard = self.lock.acquire();
        // SAFETY: 持有 lock，无其它路径能同时得到 &mut B。
        unsafe { (*self.bus.get()).recover_bus() }
    }

    /// 带等锁超时的总线级恢复（M3-4-C）：等锁超时 → `Err(HalError::Timeout)`；
    /// 内核的等待超时错误与总线传输超时在上游共享同一类别（见设计 §5.3 的 Q1 裁决）。
    pub fn recover_timeout(&self, timeout: Timeout) -> Result<(), HalError> {
        let _guard = match self.lock.acquire_timeout(timeout) {
            Ok(g) => g,
            Err(_) => return Err(HalError::Timeout),
        };
        // SAFETY: 持有 lock。
        unsafe { (*self.bus.get()).recover_bus() }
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
    /// 底层共享总线的等锁超时计数（诊断；M3-4-C）。
    pub fn bus_timeouts(&self) -> u32 {
        self.bus.lock.timeouts()
    }
}

impl<B> I2cDevice<'_, B>
where
    B: embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress, Error = HalError>,
{
    /// M3-4-C（C1/C3）：**带等锁超时的事务**。
    ///
    /// 语义与 `I2c::transaction(self.addr, ops)` 完全相同（整段持锁、合并 `Write→Read`、错误即停），
    /// 只是等锁有界：超时 → `Err(HalError::Timeout)` 且不持锁（计进 [`SharedI2c::lock_timeouts`]）。
    /// 地址固定为本设备的地址（不需要再传 `address`）。
    pub fn transaction_timeout(
        &mut self,
        timeout: Timeout,
        operations: &mut [embedded_hal::i2c::Operation<'_>],
    ) -> Result<(), HalError> {
        let _guard = match self.bus.lock.acquire_timeout(timeout) {
            Ok(g) => g,
            Err(_) => return Err(HalError::Timeout),
        };
        // SAFETY: 持有 lock，无其它路径能同时得到 &mut B。
        let bus = unsafe { &mut *self.bus.bus.get() };
        bus.transaction(self.addr, operations)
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

/// M3-4-D：**已绑定 7 位地址**的 I2C 从设备句柄——驱动层唯一需要的总线能力：把绑定好的地址
/// 原样回填给事务。
///
/// # 为什么需要这个 trait
///
/// `embedded_hal::i2c::I2c::transaction` 每次调用都要传地址，但**驱动不该知道"这块板把器件接在哪个
/// 地址"**——那是 Board/应用侧的连接事实（`docs/architecture/m3-4-driver-design.md` §6.1）。
/// 绑定关系在取句柄时确定一次（[`SharedI2c::device`]），驱动只把它回填给事务。
///
/// # 边界
///
/// - 只加一条方法，不改 `embedded_hal::i2c::I2c` 的任何语义；
/// - 不提供等锁超时版本（`Timeout` 属于内核类型，驱动层不得依赖 `kernel`；等锁有界的入口仍是
///   [`I2cDevice::transaction_timeout`]，由应用侧使用）。
pub trait I2cTarget: embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress> {
    /// 本句柄固定的 7 位地址（不含读写位）。
    fn addr7(&self) -> u8;
}

impl<B> I2cTarget for I2cDevice<'_, B>
where
    B: embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress, Error = HalError>,
{
    fn addr7(&self) -> u8 {
        self.addr
    }
}

impl<T: I2cTarget + ?Sized> I2cTarget for &mut T {
    fn addr7(&self) -> u8 {
        (**self).addr7()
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
