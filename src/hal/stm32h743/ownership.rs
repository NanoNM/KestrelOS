//! STM32H743 HAL 的所有权簿记（key 打包 / 引脚编码 / 释放表）。


pub(super) use crate::hal::ownership::{claim_pin, key_byte, pack, pin_code, pin_of, track};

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

/// 释放 USART/UART 实例：关时钟门控 + 归还 HAL 注册表占用（序号 1..=8）。
pub(super) fn release_usart(key: u32) {
    use crate::platform::stm32h743::rcc::Peripheral;
    let idx = key_byte(key, 0);
    let periph = match idx {
        1 => Peripheral::Usart1,
        2 => Peripheral::Usart2,
        3 => Peripheral::Usart3,
        4 => Peripheral::Uart4,
        5 => Peripheral::Uart5,
        6 => Peripheral::Usart6,
        7 => Peripheral::Uart7,
        8 => Peripheral::Uart8,
        _ => return,
    };
    periph.disable();
    crate::hal::pin::raw_release_peripheral(
        crate::hal::pin::PeripheralKind::Usart,
        idx.saturating_sub(1),
    );
}

/// 释放 SPI 实例：关时钟门控 + 归还 HAL 注册表占用（序号 1..=6）。
pub(super) fn release_spi(key: u32) {
    use crate::platform::stm32h743::rcc::Peripheral;
    let idx = key_byte(key, 0);
    let periph = match idx {
        1 => Peripheral::Spi1,
        2 => Peripheral::Spi2,
        3 => Peripheral::Spi3,
        4 => Peripheral::Spi4,
        5 => Peripheral::Spi5,
        6 => Peripheral::Spi6,
        _ => return,
    };
    periph.disable();
    crate::hal::pin::raw_release_peripheral(
        crate::hal::pin::PeripheralKind::Spi,
        idx.saturating_sub(1),
    );
}

/// 释放 TIM 实例：关时钟门控 + 归还 HAL 注册表占用（key 的第 1 字节 = 序号 0..=3）。
pub(super) fn release_timer(key: u32) {
    use crate::platform::stm32h743::rcc::Peripheral;
    let idx = key_byte(key, 0);
    let periph = match idx {
        0 => Peripheral::Tim2,
        1 => Peripheral::Tim3,
        2 => Peripheral::Tim4,
        3 => Peripheral::Tim5,
        4 => Peripheral::Tim1,
        5 => Peripheral::Tim8,
        _ => return,
    };
    for ch in 0..4u8 {
        crate::hal::pin::raw_release_channel(idx, ch);
    }
    periph.disable();
    crate::hal::pin::raw_release_peripheral(crate::hal::pin::PeripheralKind::Timer, idx);
}

/// 释放一条 IRQ 线：关 NVIC、清挂起、卸 handler、归还 `hal::irq` 占用。
/// 键的第 0/1 字节 = IRQ 号低/高字节。
pub(super) fn release_irq(key: u32) {
    use crate::arch::armv7m::nvic;
    let irq = (key_byte(key, 0) as u16) | ((key_byte(key, 1) as u16) << 8);
    nvic::disable(irq);
    nvic::clear_pending(irq);
    crate::arch::armv7m::irq::take_handler(irq);
    crate::hal::irq::raw_release_claim(irq);
}

/// 释放内存到内存 DMA stream：关流、清标志、归还 `hal::dma` 占用。
/// 键的第 0/1 字节 = 控制器号（0=DMA1，1=DMA2）/ stream 号。
pub(super) fn release_mem_dma(key: u32) {
    use crate::platform::stm32h743::dma;
    let ci = key_byte(key, 0);
    let index = key_byte(key, 1);
    let ctrl = match ci {
        0 => dma::Controller::Dma1,
        1 => dma::Controller::Dma2,
        _ => return,
    };
    if index <= 7 {
        if let Ok(stream) = dma::Stream::new(ctrl, index) {
            let _ = stream.disable();
            stream.clear_flags();
        }
        crate::hal::dma::raw_release_stream(ci, index);
    }
}

/// 释放 ADC 实例：关时钟门控 + 归还 HAL 注册表占用（实例序号 0 = ADC1）。
pub(super) fn release_adc(key: u32) {
    let _ = key;
    use crate::platform::stm32h743::rcc::Peripheral;
    Peripheral::Adc1.disable();
    crate::hal::pin::raw_release_peripheral(crate::hal::pin::PeripheralKind::Adc, 0);
}

/// 释放 RTC 占用（**不**关备份域时钟，避免丢日历）。
pub(super) fn release_rtc(key: u32) {
    let _ = key;
    crate::hal::pin::raw_release_peripheral(crate::hal::pin::PeripheralKind::Rtc, 0);
}
