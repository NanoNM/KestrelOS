//! QEMU mock 板的引脚标号（**仅作记录**：QEMU 没有 GPIO，句柄是 `hal::mock::MockPin`）。

use crate::platform::{Pin, Port};

/// 与 kestrel-f405 对齐的 LED1 标号（mock）。
pub const LED1: Pin = Pin::new(Port::B, 12);
/// LED2（mock）。
pub const LED2: Pin = Pin::new(Port::B, 13);
/// BUTTON（mock）。
pub const BUTTON: Pin = Pin::new(Port::D, 8);

/// 板级引脚表（mock 板不需要可配置项）。
#[derive(Clone, Copy)]
pub struct BoardPins;
