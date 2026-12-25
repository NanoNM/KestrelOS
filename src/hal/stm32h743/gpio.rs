//! STM32H743 HAL 的 GPIO 适配器（`GpioOutput` / `GpioInput` + `embedded-hal` digital trait）。
//!
//! 与 F4 适配器同形状；底层走 `platform::gpio`（通用 GPIO 原语）与 `platform::stm32h743::gpio`
//! （复用/AF 配置在 I2C 适配器里用）。

use crate::hal::pin::PinClaim;
use crate::hal::reclaim::Tracked;
use crate::hal::HalError;
use crate::platform::{gpio, Pin};
use super::ownership::{claim_pin, pack, pin_code, release_pin_key, track};

/// HAL GPIO **输出**引脚：占用一个物理引脚（`PinClaim`），实现 `digital::{OutputPin, StatefulOutputPin}`。
pub struct GpioOutput {
    pin: Pin,
    claim: PinClaim,
    reclaim: Option<Tracked>,
}

impl GpioOutput {
    /// 占用 `pin` 并配置为推挽输出，初值 `initial_high`。
    pub fn new(pin: Pin, initial_high: bool) -> Result<Self, HalError> {
        let claim = claim_pin(pin)?;
        if !gpio::init_output(pin) {
            return Err(HalError::Config);
        }
        gpio::write(pin, initial_high);
        let reclaim = track(pack([pin_code(pin), 0, 0, 0]), release_pin_key);
        Ok(Self { pin, claim, reclaim })
    }

    /// 占用 `pin` 并配置为开漏输出，初值 `initial_high`（高电平不主动驱动，需要上拉，读回的是 ODR）。
    pub fn new_open_drain(pin: Pin, initial_high: bool) -> Result<Self, HalError> {
        let claim = claim_pin(pin)?;
        if !gpio::init_output_open_drain(pin) {
            return Err(HalError::Config);
        }
        gpio::write(pin, initial_high);
        let reclaim = track(pack([pin_code(pin), 0, 0, 0]), release_pin_key);
        Ok(Self { pin, claim, reclaim })
    }

    /// 底层抽象引脚标号。
    pub fn pin(&self) -> Pin {
        self.pin
    }

    /// 转换为输入（保留同一个引脚占用）。
    pub fn into_input(self, pull: gpio::Pull) -> Result<GpioInput, HalError> {
        let GpioOutput { pin, claim, reclaim } = self;
        if !gpio::init_input(pin, pull) {
            return Err(HalError::Config);
        }
        Ok(GpioInput { pin, claim, reclaim })
    }

    /// 显式关闭：引脚恢复高阻输入、释放占用与回收记录。
    pub fn close(self) -> Result<(), HalError> {
        let key = pack([pin_code(self.pin), 0, 0, 0]);
        crate::kernel::port::critical(|| release_pin_key(key));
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
    pin: Pin,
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
        let reclaim = track(pack([pin_code(pin), 0, 0, 0]), release_pin_key);
        Ok(Self { pin, claim, reclaim })
    }

    /// 底层抽象引脚标号。
    pub fn pin(&self) -> Pin {
        self.pin
    }

    /// 转换为输出（保留同一个引脚占用）。
    pub fn into_output(self, initial_high: bool) -> Result<GpioOutput, HalError> {
        let GpioInput { pin, claim, reclaim } = self;
        if !gpio::init_output(pin) {
            return Err(HalError::Config);
        }
        gpio::write(pin, initial_high);
        Ok(GpioOutput { pin, claim, reclaim })
    }

    /// 显式关闭：引脚恢复高阻输入、释放占用与回收记录。
    pub fn close(self) -> Result<(), HalError> {
        let key = pack([pin_code(self.pin), 0, 0, 0]);
        crate::kernel::port::critical(|| release_pin_key(key));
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

