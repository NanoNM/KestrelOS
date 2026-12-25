//! STM32F4 HAL 的时钟源（`Stm32f4Clock`，实现 `hal::clock::Clock`）。


// ============================ Clock（M2-06） ============================

/// STM32F4 的运行期时钟剖面（`hal::clock::Clock` 实现）：全部字段由寄存器/静态读数换算。
#[derive(Debug, Clone, Copy, Default)]
pub struct Stm32f4Clock;

impl crate::hal::clock::Clock for Stm32f4Clock {
    fn profile(&self) -> crate::hal::clock::ClockProfile {
        let info = crate::platform::stm32f4::clock::info();
        let tc = crate::platform::stm32f4::clock::timer_clocks();
        crate::hal::clock::ClockProfile {
            sysclk_hz: info.sysclk_hz,
            hclk_hz: info.hclk_hz,
            pclk1_hz: info.pclk1_hz,
            pclk2_hz: info.pclk2_hz,
            apb1_timer_hz: tc.apb1_timer_hz,
            apb2_timer_hz: tc.apb2_timer_hz,
        }
    }
}
