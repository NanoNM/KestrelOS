//! M2-06：平台无关的**时钟剖面**抽象（HAL）。
//!
//! 只暴露"运行期读回的频率"，不提供时钟树配置 API：本阶段时钟树由平台 `init()` 固定为
//! HSE 8 MHz → PLL 168 MHz（失败回退 HSI 16 MHz），外设驱动必须按读回的频率换算自己的分频
//! （定时器 1 µs 基准、UART BRR、SPI/ I2C 分频都由运行期读数算出）。因此本 trait 是"平台事实的
//! 只读视图"，不是可编程时钟控制器。

/// 时钟剖面（全部为运行期读回值，不是常量表）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ClockProfile {
    /// 系统时钟 SYSCLK。
    pub sysclk_hz: u32,
    /// AHB 总线时钟。
    pub hclk_hz: u32,
    /// APB1 外设时钟。
    pub pclk1_hz: u32,
    /// APB2 外设时钟。
    pub pclk2_hz: u32,
    /// APB1 定时器计数时钟（APB1 预分频 ≠1 时 = 2×PCLK1）。
    pub apb1_timer_hz: u32,
    /// APB2 定时器计数时钟。
    pub apb2_timer_hz: u32,
}

/// 平台时钟只读接口。
pub trait Clock {
    /// 读取当前时钟剖面。
    fn profile(&self) -> ClockProfile;
}
