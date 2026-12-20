//! STM32F4407 平台适配（实现见共享模块 [`crate::platform::stm32f4`]）。
//!
//! 保留本模块名是为了让既有文档/日志里的 `stm32f407` 路径与 cfg 名称继续可解析；
//! 实际寄存器、时钟与引脚映射都在 `stm32f4` 里，差异只由 feature 选择。
pub use crate::platform::stm32f4::*;
