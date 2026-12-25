//! bmp388气压计入口
//! 
//! writer NanoNM（人类） 2026年12月25日17点53分
use crate::drivers::device::{DeviceHealth, DeviceState};
use crate::hal::{DelayNs, I2cOperation, I2cTarget};

pub mod regs;
pub mod calibration;


pub const DRIVER: &str = "bmp388";
