//! STM32F4 的阻塞延时 = 共享的 [`crate::hal::delay::DwtDelay`]（不再各芯片抄一份）。

pub use crate::hal::delay::DwtDelay;
