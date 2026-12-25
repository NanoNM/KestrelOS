//! STM32F4 HAL 的 GPIO 适配器（`GpioOutput` / `GpioInput` + `embedded-hal` digital trait）。

use super::ownership::*;
use crate::platform::{Pin, gpio};
use crate::hal::HalError;
use crate::hal::pin::PinClaim;
use crate::hal::reclaim::Tracked;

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

impl crate::hal::reclaim::TrackedResource for GpioOutput {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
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
    pub(super) pin: Pin,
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

impl crate::hal::reclaim::TrackedResource for GpioInput {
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
