//! STM32H743 HAL 的 I2C 适配器（`I2c` + `embedded_hal::i2c::I2c`）。
//!
//! 底层是 `platform::stm32h743::i2c`（I2C v2：`TIMINGR` + `ISR/ICR`，阶段一初始化 + 阶段二
//! probe/write/read/write_read/recover）。**不是** F4 的 `CCR/TRISE/SR1/SR2` 路径。

use crate::hal::pin::{PeripheralClaim, PeripheralKind, PinClaim};
use crate::hal::reclaim::Tracked;
use crate::hal::HalError;
use crate::platform::Pin;
use crate::platform::stm32h743::i2c;
use super::ownership::{claim_pin, key_byte, pack, pin_code, release_i2c, release_pin_key, track};
use super::map_i2c_error;

/// 实例 → 注册表用的序号（I2C1=1..I2C4=4，与 `Instance::index()` 一致）。
fn i2c_index(inst: i2c::Instance) -> u8 {
    inst.index()
}

/// HAL I2C 主机（7 位地址，轮询式）。`!Copy`/`!Clone`：总线只有一个所有者。
///
/// 构造时占用 SCL/SDA 两个引脚与外设实例；多从设备共享同一条总线时用
/// [`crate::hal::i2c::SharedI2c`] 包一层（每个从设备一个固定地址 handle）。
pub struct I2c {
    bus: i2c::I2c,
    scl: Pin,
    sda: Pin,
    claims: [PinClaim; 2],
    instance: PeripheralClaim,
    inst: i2c::Instance,
    reclaim: Option<Tracked>,
}

impl I2c {
    /// 初始化 I2C（AF4 开漏 + 上拉，由平台驱动完成；`speed_hz` = 100 kHz / 400 kHz）。
    pub fn init(inst: i2c::Instance, scl: Pin, sda: Pin, speed_hz: u32) -> Result<Self, HalError> {
        let idx = i2c_index(inst);
        let instance = PeripheralClaim::claim(PeripheralKind::I2c, idx.saturating_sub(1))?;
        let claims = [claim_pin(scl)?, claim_pin(sda)?];
        let bus = i2c::init(inst, scl, sda, speed_hz, i2c::BusParams::default())
            .map_err(map_i2c_error)?;
        let reclaim = track(
            pack([idx, pin_code(scl), pin_code(sda), 0]),
            release_i2c,
        );
        Ok(Self {
            bus,
            scl,
            sda,
            claims,
            instance,
            inst,
            reclaim,
        })
    }

    /// 统一配置入口（`I2cConfig`）：等价于 `init(inst, scl, sda, cfg.clock_hz)`。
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

    /// 写后 repeated START 读：`START → addr(W) → wr → Sr → addr(R) → rd → STOP`。
    pub fn write_read(&mut self, addr7: u8, wr: &[u8], rd: &mut [u8]) -> Result<(), HalError> {
        self.bus.write_read(addr7, wr, rd).map_err(map_i2c_error)
    }

    /// 地址探测（不经 `I2c` trait）：`Ok(())` = 有器件应答，`Err(NoAck)` = 无器件。
    pub fn probe(&self, addr7: u8) -> Result<(), HalError> {
        self.bus.probe(addr7).map_err(map_i2c_error)
    }

    /// 总线恢复：9 个 SCL 脉冲 + STOP 后重新初始化（平台驱动完成）。
    pub fn recover(&self) -> Result<(), HalError> {
        self.bus.recover().map_err(map_i2c_error)
    }

    /// 显式关闭：清 `CR1.PE`、关外设时钟、引脚恢复高阻、释放占用。
    pub fn close(self) -> Result<(), HalError> {
        let key = pack([
            i2c_index(self.inst),
            pin_code(self.scl),
            pin_code(self.sda),
            0,
        ]);
        crate::kernel::port::critical(|| {
            release_i2c(key);
            release_pin_key(pack([pin_code(self.scl), 0, 0, 0]));
            release_pin_key(pack([pin_code(self.sda), 0, 0, 0]));
        });
        core::mem::forget(self);
        let _ = key_byte(key, 2);
        Ok(())
    }
}

impl crate::hal::reclaim::TrackedResource for I2c {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

impl crate::hal::bus::RecoverableBus for I2c {
    fn recover_bus(&mut self) -> Result<(), HalError> {
        self.recover()
    }
}

impl embedded_hal::i2c::ErrorType for I2c {
    type Error = HalError;
}

impl embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress> for I2c {
    /// 执行一组操作（同一个从设备地址）；相邻的 `Write → Read` 合并成一次 repeated START 事务。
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
                if let (
                    embedded_hal::i2c::Operation::Write(bytes),
                    embedded_hal::i2c::Operation::Read(buf),
                ) = (&first[0], &mut second[0])
                {
                    self.bus.write_read(address, bytes, buf).map_err(map_i2c_error)?;
                }
                i += 2;
                continue;
            }
            match &mut operations[i] {
                embedded_hal::i2c::Operation::Write(bytes) => {
                    self.bus.write(address, bytes).map_err(map_i2c_error)?;
                }
                embedded_hal::i2c::Operation::Read(buf) => {
                    self.bus.read(address, buf).map_err(map_i2c_error)?;
                }
            }
            i += 1;
        }
        Ok(())
    }
}
