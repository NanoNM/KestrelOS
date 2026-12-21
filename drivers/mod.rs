//! # Drivers 层（`drivers/`）—— 芯片无关的器件驱动
//!
//! 规则（详见 `docs/architecture/driver-design.md`）：
//!
//! - Driver **只依赖 `hal::` 的 trait / 类型**（`SpiDevice`、`OutputPin`、`DelayNs`、`I2c`…），
//!   不出现 `platform::*` 路径、不出现寄存器地址、不出现具体 MCU/Board 引脚或外设实例；
//! - 一个 Driver 是"协议/寄存器序列"的实现：它拿到一个已经初始化好的 HAL 设备句柄
//!   （`SpiDevice<u8>` 等）就能工作，背后是 STM32F4 真实引脚还是 `hal::mock` 由调用方决定；
//! - 特殊器件允许用户在自己的工程里写私有 Driver（未来 `drivers/user/`），不要求进官方目录。
//!
//! 当前官方目录只有一个用于演示分层与测试方式的示例驱动：[`official::jedec_id`]
//! （读取 SPI NOR Flash 的 JEDEC ID，如 W25Q 系列 `0x9F` 指令；**未接任何真实 SPI Flash →
//! 实机 `NOT VERIFIED`**，仅 mock 验证）。飞控传感器驱动（MPU6000/BMI088/ICM42688/BMP280/
//! MS5611/GPS 等）属后续任务，需真实器件与实机证据后才会加入。

pub mod official;
