//! STM32F4 HAL 的所有权簿记（key 打包 / 引脚编码 / 各外设的释放表 / track）。
//!
//! 芯片相关但机械的部分：哪个外设释放时要归还哪些引脚、哪条 IRQ。

use core::sync::atomic::Ordering;
use crate::arch::armv7m::nvic;
use crate::hal::dma as hal_dma;
use super::serial::STATE;
use super::timer::{TIMER_CALLBACK, TIMER_FIRES};
use crate::hal::pin::{PeripheralKind, PinClaim};
use crate::hal::reclaim::{Releaser, Tracked};
use crate::hal::HalError;
use crate::platform::stm32f4::{dma, exti, i2c, spi, timer, uart};
use crate::platform::{gpio, Pin};

/// 把抽象引脚翻译成注册表键并占用（M1.2）。
pub(super) fn spi_instance_index(inst: spi::Instance) -> u8 {
    match inst {
        spi::Instance::Spi1 => 0,
        spi::Instance::Spi2 => 1,
        spi::Instance::Spi3 => 2,
    }
}
pub(super) fn i2c_instance_index(inst: i2c::Instance) -> u8 {
    match inst {
        i2c::Instance::I2c1 => 0,
        i2c::Instance::I2c2 => 1,
        i2c::Instance::I2c3 => 2,
    }
}
pub(super) fn uart_instance_index(inst: uart::Instance) -> u8 {
    match inst {
        uart::Instance::Usart1 => 0,
        uart::Instance::Usart2 => 1,
        uart::Instance::Usart3 => 2,
    }
}

// ===========================================================================
// M2-09：任务终止回收的键与释放函数（见 `hal::reclaim`）
// ===========================================================================

pub(super) use crate::hal::ownership::{claim_pin, code_parts, key_byte, pack, pin_code, pin_of, track};

/// 回收：引脚（deinit 为高阻模拟输入 + 清占用位）。键 = `[code,0,0,0]`，`code` 为引脚紧凑编码。
pub(super) fn release_pin(key: u32) {
    let (port, pin) = code_parts(key_byte(key, 0));
    if let Some(p) = pin_of(port, pin) {
        gpio::deinit(p);
    }
    crate::hal::pin::raw_release_pin(port, pin);
}

/// 回收：SPI 实例 + 3 引脚。键 = `[inst, sck_code, miso_code, mosi_code]`。
pub(super) fn release_spi(key: u32) {
    let inst = key_byte(key, 0);
    let inst_enum = match inst {
        0 => spi::Instance::Spi1,
        1 => spi::Instance::Spi2,
        _ => spi::Instance::Spi3,
    };
    spi::force_deinit(inst_enum);
    crate::hal::pin::raw_release_peripheral(PeripheralKind::Spi, inst);
    for i in 1..4u32 {
        let (port, pin) = code_parts(key_byte(key, i));
        if let Some(p) = pin_of(port, pin) {
            gpio::deinit(p);
        }
        crate::hal::pin::raw_release_pin(port, pin);
    }
}

/// 回收：I2C 实例 + 2 引脚。键 = `[inst, scl_code, sda_code, 0]`。
pub(super) fn release_i2c(key: u32) {
    let inst = key_byte(key, 0);
    let inst_enum = match inst {
        0 => i2c::Instance::I2c1,
        1 => i2c::Instance::I2c2,
        _ => i2c::Instance::I2c3,
    };
    i2c::force_deinit(inst_enum);
    crate::hal::pin::raw_release_peripheral(PeripheralKind::I2c, inst);
    for i in 1..3u32 {
        let (port, pin) = code_parts(key_byte(key, i));
        if let Some(p) = pin_of(port, pin) {
            gpio::deinit(p);
        }
        crate::hal::pin::raw_release_pin(port, pin);
    }
}

/// 回收：USART 实例 + 2 引脚 +（若曾启用）IRQ。键 = `[inst, tx_code, rx_code, 0]`。
pub(super) fn release_serial(key: u32) {
    let inst = key_byte(key, 0);
    let inst_enum = match inst {
        0 => uart::Instance::Usart1,
        1 => uart::Instance::Usart2,
        _ => uart::Instance::Usart3,
    };
    let irq = inst_enum.irq();
    // 先关中断源与 NVIC，清挂起，再卸 handler，避免"已使能但无人处理"。
    uart::irq_set_enables(inst_enum, false, false);
    uart::force_dma_off(inst_enum);
    nvic::disable(irq);
    nvic::clear_pending(irq);
    crate::arch::armv7m::irq::take_handler(irq);
    crate::hal::irq::raw_release_claim(irq);
    uart::force_deinit(inst_enum);
    crate::hal::pin::raw_release_peripheral(PeripheralKind::Usart, inst);
    // 清该实例的静态环（任务已终止，无并发访问者）。
    let i = inst as usize;
    STATE.rx_rings[i].clear();
    STATE.tx_rings[i].clear();
    STATE.rx_errors[i].store(0, Ordering::Relaxed);
    STATE.tx_active[i].store(false, Ordering::Relaxed);
    STATE.rx_irq_on[i].store(false, Ordering::Relaxed);
    for i in 1..3u32 {
        let (port, pin) = code_parts(key_byte(key, i));
        if let Some(p) = pin_of(port, pin) {
            gpio::deinit(p);
        }
        crate::hal::pin::raw_release_pin(port, pin);
    }
}

/// 回收：SPI1 的 DMA 流对（均在 DMA2，通道 3）。键 = `[tx_stream, rx_stream, 0, 0]`。
pub(super) fn release_spi_dma(key: u32) {
    let tx = key_byte(key, 0);
    let rx = key_byte(key, 1);
    for st in [tx, rx] {
        if let Some(s) = dma::Stream::new(dma::Controller::Dma2, st) {
            s.abort(1_000_000);
        }
        crate::hal::dma::raw_release_stream(hal_dma::CONTROLLER_DMA2, st);
    }
    spi::force_deinit(spi::Instance::Spi1);
}

/// 回收：USART1 的 DMA 流对（均在 DMA2，通道 4）。键 = `[tx_stream, rx_stream, 0, 0]`。
pub(super) fn release_serial_dma(key: u32) {
    let tx = key_byte(key, 0);
    let rx = key_byte(key, 1);
    uart::force_dma_off(uart::Instance::Usart1);
    for st in [tx, rx] {
        if let Some(s) = dma::Stream::new(dma::Controller::Dma2, st) {
            s.abort(1_000_000);
        }
        crate::hal::dma::raw_release_stream(hal_dma::CONTROLLER_DMA2, st);
    }
}

/// 回收：DMA stream。键 = `[controller, stream, periph_kind, inst]`。
/// `periph_kind`：0 = 无、1 = SPI、2 = USART。会中止流并清外设的 DMA 请求位。
pub(super) fn release_stream(key: u32) {
    let ctrl = key_byte(key, 0);
    let stream = key_byte(key, 1);
    let kind = key_byte(key, 2);
    let inst = key_byte(key, 3);
    let controller = if ctrl == 0 {
        dma::Controller::Dma1
    } else {
        dma::Controller::Dma2
    };
    if let Some(st) = dma::Stream::new(controller, stream) {
        st.abort(1_000_000);
    }
    match kind {
        1 => {
            if let Some(i) = spi_instance(inst) {
                spi::force_deinit(i);
            }
        }
        2 => {
            let u = if inst == 0 {
                uart::Instance::Usart1
            } else if inst == 1 {
                uart::Instance::Usart2
            } else {
                uart::Instance::Usart3
            };
            uart::force_dma_off(u);
        }
        _ => {}
    }
    crate::hal::dma::raw_release_stream(ctrl, stream);
}

pub(super) fn spi_instance(inst: u8) -> Option<spi::Instance> {
    match inst {
        0 => Some(spi::Instance::Spi1),
        1 => Some(spi::Instance::Spi2),
        2 => Some(spi::Instance::Spi3),
        _ => None,
    }
}

/// 回收：独立 IRQ 线（卸 handler、关 NVIC、清挂起、清占用）。键 = `[irq_lo, irq_hi, 0, 0]`。
pub(super) fn release_irq(key: u32) {
    let irq = (key_byte(key, 0) as u16) | ((key_byte(key, 1) as u16) << 8);
    nvic::disable(irq);
    nvic::clear_pending(irq);
    crate::arch::armv7m::irq::take_handler(irq);
    crate::hal::irq::raw_release_claim(irq);
}

/// 回收：EXTI 线（mask + 清挂起）。键 = `[line,0,0,0]`。引脚由 `GpioInput` 自己的 token 释放。
pub(super) fn release_exti(key: u32) {
    let line = key_byte(key, 0);
    exti::force_deinit(line);
}

/// 回收：MEM2MEM 流。键 = `[controller, stream, 0, 0]`。
pub(super) fn release_mem_dma(key: u32) {
    let ctrl = key_byte(key, 0);
    let stream = key_byte(key, 1);
    let controller = if ctrl == 0 {
        dma::Controller::Dma1
    } else {
        dma::Controller::Dma2
    };
    if let Some(s) = dma::Stream::new(controller, stream) {
        s.abort(1_000_000);
    }
    crate::hal::dma::raw_release_stream(ctrl, stream);
}

/// 回收：硬件定时器（实例 + IRQ）。键 = `[inst_idx,0,0,0]`。
pub(super) fn release_timer(key: u32) {
    let idx = key_byte(key, 0);
    let inst = match idx {
        0 => timer::Instance::Tim2,
        1 => timer::Instance::Tim3,
        2 => timer::Instance::Tim4,
        3 => timer::Instance::Tim5,
        4 => timer::Instance::Tim1,
        _ => timer::Instance::Tim8,
    };
    for ch in 0..4u8 {
        crate::hal::pin::raw_release_channel(idx, ch);
    }
    let irq = inst.irq();
    timer::Timer::force_deinit(inst);
    nvic::disable(irq);
    nvic::clear_pending(irq);
    crate::arch::armv7m::irq::take_handler(irq);
    crate::hal::irq::raw_release_claim(irq);
    crate::hal::pin::raw_release_peripheral(PeripheralKind::Timer, idx);
    TIMER_FIRES[idx as usize].store(0, Ordering::Relaxed);
    TIMER_CALLBACK[idx as usize].store(0, Ordering::Relaxed);
}

/// DMA 可达性检查：切片 `[ptr, ptr+len)` 必须全部落在 SRAM 且不触碰 CCM（RM0090 §2.1.10）。
pub(super) fn dma_range_ok(ptr: *const u8, len: usize) -> bool {
    let start = ptr as usize;
    let end = start.saturating_add(len);
    !dma::in_ccm(start) && (len == 0 || !dma::in_ccm(end - 1))
}

/// 释放 ADC 实例：关时钟门控 + 归还 HAL 注册表占用（实例序号 0 = ADC1）。
pub(super) fn release_adc(key: u32) {
    let _ = key;
    use crate::platform::stm32f4::rcc::Peripheral;
    Peripheral::Adc1.disable();
    crate::hal::pin::raw_release_peripheral(crate::hal::pin::PeripheralKind::Adc, 0);
}

/// 释放 RTC 占用（**不**关备份域时钟，避免丢日历）。
pub(super) fn release_rtc(key: u32) {
    let _ = key;
    crate::hal::pin::raw_release_peripheral(crate::hal::pin::PeripheralKind::Rtc, 0);
}
