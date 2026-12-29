//! XH-H743 板级引脚映射（纯常量，不写寄存器）。
//!
//! 依据：I2C1 的引脚 = **PB6 (SCL) / PB7 (SDA)**（AF4，开漏 + 上拉）——2026-12-26 实机自测
//! `m7h.i2c_config` + `m7h.i2c_transfer` 通过（`docs/architecture/stm32h743-i2c-phase1.md`）。
//! 最小路径下本板只描述 I2C1；未验证的连接不在此虚构。

use crate::platform::{Pin, Port};

/// I2C1 时钟（AF4 开漏 + 上拉）：**PB6**（用户确认的板级接线）。
pub const I2C1_SCL: Pin = Pin::new(Port::B, 6);
/// I2C1 数据（AF4 开漏 + 上拉）：**PB7**。
pub const I2C1_SDA: Pin = Pin::new(Port::B, 7);

// ---------------------------------------------------------------------------
// SPI1 + ICM42688（SPI 六轴传感器，2026-12-26 用户声明的板级接线）
// ---------------------------------------------------------------------------

pub const SPI1_SCK: Pin = Pin::new(Port::A, 5);
pub const SPI1_MISO: Pin = Pin::new(Port::A, 6);
pub const SPI1_MOSI: Pin = Pin::new(Port::A, 7);
pub const SPI1_CS: Pin = Pin::new(Port::A, 4); 
pub const GYRO_INT: Pin = Pin::new(Port::B, 0); // ICM42688 INT1
// ---------------------------------------------------------------------------
// SPI3 + W25N01GV（SPI NAND，2026-12-26 用户声明的板级接线）
// ---------------------------------------------------------------------------
//
// 四个 SPI3 引脚都在 RM0433 的 SPI3 复用集合里（AF6），核对来源：ST 的
// `STM32_open_pin_data/mcu/STM32H743IITx.xml`（PC10=SPI3_SCK、PC11=SPI3_MISO、
// PB2=SPI3_MOSI、PA15=SPI3_NSS）。PA15 走**软件片选**（GPIO 输出），不用硬件 NSS。

/// SPI3 时钟（AF6）：**PC10**。
pub const SPI3_SCK: Pin = Pin::new(Port::C, 10);
/// SPI3 数据入（AF6）：**PC11**。
pub const SPI3_MISO: Pin = Pin::new(Port::C, 11);
/// SPI3 数据出（AF6）：**PB2**（注意：PB2 在 RM0433 的 SPI3 复用表里，之前 H7 pinmux 漏了它，已补）。
pub const SPI3_MOSI: Pin = Pin::new(Port::B, 2);
/// SPI3 软件片选（普通 GPIO 输出，低有效）：**PA15**（复位后是 JTDI，SWD 调试不受影响）。
pub const SPI3_CS: Pin = Pin::new(Port::A, 15);

// ---------------------------------------------------------------------------
// spi4 + icm42688（SPI 六轴传感器，2026-12-26 用户声明的板级接线）
// ---------------------------------------------------------------------------

/// SPI4 时钟（AF5）：**PE12**。
pub const SPI4_SCK: Pin = Pin::new(Port::E, 12);
/// SPI4 数据入（AF5）：**PE13**。
pub const SPI4_MISO: Pin = Pin::new(Port::E, 13);
/// SPI4 数据出（AF5）：**PE14**。    
pub const SPI4_MOSI: Pin = Pin::new(Port::E, 14);   
/// SPI4 软件片选（普通 GPIO 输出，低有效）：**PE11**。
pub const SPI4_CS: Pin = Pin::new(Port::E, 11);
/// ICM42688 INT1（普通 GPIO 输入，低有效）：**PE15**。
pub const GYRO_INT4: Pin = Pin::new(Port::E, 15);

// ---------------------------------------------------------------------------
// PWM（首个实机 PWM 引脚，设计书 §八）
// ---------------------------------------------------------------------------

/// PWM 输出引脚：**PA3**（当前未被本板其它资源占用；已核查）。
pub const PWM_PA3: Pin = Pin::new(Port::A, 3);
/// PA3 上 TIM2_CH4 的复用功能号 = **AF1**（STM32H743 数据手册 AF 表第 89 页 PA3 行）。
pub const PWM_PA3_AF: u8 = 1;

/// 同一 TIM2 的其他三个通道引脚（现场配线需负责人确认）：
/// PA0=TIM2_CH1/AF1、PA1=TIM2_CH2/AF1、PA2=TIM2_CH3/AF1（H743 数据手册 AF 表第 89 页）。
pub const PWM_PA0: Pin = Pin::new(Port::A, 0);
/// PA0 上 TIM2_CH1 的 AF。
pub const PWM_PA0_AF: u8 = 1;
/// PA1（TIM2_CH2）。
pub const PWM_PA1: Pin = Pin::new(Port::A, 1);
/// PA1 上 TIM2_CH2 的 AF。
pub const PWM_PA1_AF: u8 = 1;
/// PA2（TIM2_CH3）。
pub const PWM_PA2: Pin = Pin::new(Port::A, 2);
/// PA2 上 TIM2_CH3 的 AF。
pub const PWM_PA2_AF: u8 = 1;

/// 高级定时器 TIM1 互补对：PA8 = TIM1_CH1（AF1）、PA7 = TIM1_CH1N（AF1）。
/// 依据：H743 数据手册 AF 表第 89 页（PA8 列 AF1=TIM1_CH1，PA7 列 AF1=TIM1_CH1N）。
pub const PWM_PA8: Pin = Pin::new(Port::A, 8);
/// PA8 上 TIM1_CH1 的 AF。
pub const PWM_PA8_AF: u8 = 1;
/// PA7（TIM1_CH1N 互补输出）。
pub const PWM_PA7: Pin = Pin::new(Port::A, 7);
/// PA7 上 TIM1_CH1N 的 AF。
pub const PWM_PA7_AF: u8 = 1;
