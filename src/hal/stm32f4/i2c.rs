//! STM32F4 HAL 的 I2C 适配器（`I2c` + `embedded_hal::i2c::I2c` 与总线恢复）。

use super::ownership::*;
use crate::platform::stm32f4::i2c;
use crate::platform::Pin;
use crate::hal::HalError;
use crate::hal::pin::{PeripheralClaim, PeripheralKind, PinClaim};
use crate::hal::reclaim::Tracked;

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

impl crate::hal::reclaim::TrackedResource for I2c {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

/// M3-4-C（C3）：I2C 的总线级恢复 = 既有 `I2c::recover()`（SWRST + 重写 `CR2/CCR/TRISE/CR1`）。
///
/// 边界：**不含 9 个 SCL 脉冲的消死锁**（与 [`I2c::recover`] 的文档一致）；不改变引脚占用与时钟。
impl crate::hal::bus::RecoverableBus for I2c {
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
            if crate::hal::i2c::should_merge_write_read(operations, i) {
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
