//! STM32H743 HAL 的所有权簿记（key 打包 / 引脚编码 / 释放表）。


pub(super) use crate::hal::ownership::{claim_pin, code_parts, key_byte, pack, pin_code, pin_of, track};

/// 释放引脚：恢复为高阻数字输入（无上下拉）。
pub(super) fn release_pin_key(key: u32) {
    let port = key_byte(key, 0) >> 4;
    let number = key_byte(key, 0) & 0x0F;
    if let Some(pin) = pin_of(port, number) {
        crate::platform::gpio::init_input(pin, crate::platform::gpio::Pull::None);
    }
    // 归还 HAL 注册表里的占用（`close()` 会 forget 掉原句柄，所以必须显式释放）。
    crate::hal::pin::raw_release_pin(port, number);
}

/// 释放 I2C 实例：清 `CR1.PE`（关外设时钟由寄存器的 ENR 位完成）。
pub(super) fn release_i2c(key: u32) {
    use crate::platform::stm32h743::rcc::Peripheral;
    let idx = key_byte(key, 0);
    let periph = match idx {
        1 => Peripheral::I2c1,
        2 => Peripheral::I2c2,
        3 => Peripheral::I2c3,
        4 => Peripheral::I2c4,
        _ => return,
    };
    periph.disable();
    crate::hal::pin::raw_release_peripheral(crate::hal::pin::PeripheralKind::I2c, idx.saturating_sub(1));
}
