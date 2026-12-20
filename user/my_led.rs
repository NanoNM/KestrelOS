//! 板载 LED / 按键应用 —— **用 HAL 门面重写**（阶段 2，选型 A）。
//!
//! 任务逻辑只依赖 `embedded-hal` 1.0 的 trait：
//! `OutputPin + StatefulOutputPin`（翻转 LED）与 `InputPin`（读按键，低有效、内部上拉）。
//! 具体引脚实现由编译期选择：
//!
//! - **STM32F4 实机**（`platform-stm32f405`/`platform-stm32f407` + `hal`）：[`crate::hal::stm32f4::GpioPin`]，
//!   经寄存器驱动 `init_output/init_input/write/read_output/read` 真正驱动 PB12、PB13、PD8；
//! - **其它平台**（QEMU ARM 等启用了 `hal` 的构建）：[`crate::hal::mock::MockPin`]（没有 GPIO，
//!   电平只存在内存里；同一份任务代码照常编译运行）；
//! - **未启用 `hal`** 的构建（例如 RISC-V `./run.sh --arch riscv --app`）：退回旧的
//!   `platform::gpio` 直接调用（行为与重写前一致）。
//!
//! 引脚声明仍是用户代码的事：换板子只改下面三个 `Pin::new(...)`。

use crate::platform::{Pin, Port};
use crate::tasks::*;
use core::sync::atomic::{AtomicBool, Ordering};

const LED1: Pin = Pin::new(Port::B, 12);
const LED2: Pin = Pin::new(Port::B, 13);
const BUTTON: Pin = Pin::new(Port::D, 8);

/// 按键翻转的"闪烁使能"标志（原子布尔，不需要 mut）；初始 `true` = 上电即闪。
static BUTTON_FLG: AtomicBool = AtomicBool::new(true);

#[cfg(feature = "hal")]
mod hal_driver {
    use super::*;
    #[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
    use crate::platform::gpio::Pull;

    /// 实机用 STM32F4 的 `GpioPin`；其它（QEMU/主机）用平台无关的 `MockPin`。
    #[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
    pub type HalPin = crate::hal::stm32f4::GpioPin;
    #[cfg(not(any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
    pub type HalPin = crate::hal::mock::MockPin;

    /// 把引脚配成推挽输出（初始电平 `initial_high`）并返回 HAL 引脚句柄。
    pub fn output_pin(pin: Pin, initial_high: bool) -> Option<HalPin> {
        #[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
        {
            HalPin::output(pin, initial_high)
        }
        #[cfg(not(any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
        {
            let _ = pin;
            Some(HalPin::output(initial_high))
        }
    }

    /// 把引脚配成输入并返回 HAL 引脚句柄。
    ///
    /// 实机：`Pull::Up`（按键接地，按下读到低）。Mock：`true` = 输入电平为高（未按下）。
    pub fn input_pin(pin: Pin) -> Option<HalPin> {
        #[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
        {
            HalPin::input(pin, Pull::Up)
        }
        #[cfg(not(any(feature = "platform-stm32f405", feature = "platform-stm32f407")))]
        {
            let _ = pin;
            Some(HalPin::input(true))
        }
    }
}

/// LED 闪烁循环：**只依赖 `OutputPin + StatefulOutputPin` trait**（不关心背后是真引脚还是 mock）。
#[cfg(feature = "hal")]
fn blink_loop<P>(mut led: P, period_ms: u32) -> !
where
    P: crate::hal::OutputPin + crate::hal::StatefulOutputPin,
{
    loop {
        if BUTTON_FLG.load(Ordering::Acquire) {
            // `toggle()` 是 `StatefulOutputPin` 的默认方法：先 `is_set_high()` 再 `set_low()/set_high()`。
            let _ = led.toggle();
            delay_ms(period_ms);
        } else {
            delay_ms(1);
        }
    }
}

/// 按键扫描循环：**只依赖 `InputPin` trait**（低电平 = 按下，与上拉输入一致）。
#[cfg(feature = "hal")]
fn button_loop<P>(mut button: P) -> !
where
    P: crate::hal::InputPin,
{
    loop {
        if button.is_low().unwrap_or(false) {
            crate::kprintln!("[button] pressed at tick={}", ticks());
            BUTTON_FLG.fetch_xor(true, Ordering::Release);
            delay_ms(200); // 消抖
        }
        delay_ms(10);
    }
}

#[unsafe(no_mangle)]
extern "C" fn blinker1(_param: *mut u8) -> ! {
    #[cfg(feature = "hal")]
    {
        match hal_driver::output_pin(LED1, false) {
            Some(led) => blink_loop(led, 500),
            None => {
                crate::kprintln!("[my_led] LED1 引脚不可用");
                loop {
                    delay_ms(500);
                }
            }
        }
    }
    #[cfg(not(feature = "hal"))]
    {
        crate::platform::gpio::init_output(LED1);
        loop {
            if BUTTON_FLG.load(Ordering::Acquire) {
                crate::platform::gpio::toggle(LED1);
                delay_ms(500);
            } else {
                delay_ms(1);
            }
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn blinker2(_param: *mut u8) -> ! {
    #[cfg(feature = "hal")]
    {
        match hal_driver::output_pin(LED2, false) {
            Some(led) => blink_loop(led, 200),
            None => {
                crate::kprintln!("[my_led] LED2 引脚不可用");
                loop {
                    delay_ms(500);
                }
            }
        }
    }
    #[cfg(not(feature = "hal"))]
    {
        crate::platform::gpio::init_output(LED2);
        loop {
            if BUTTON_FLG.load(Ordering::Acquire) {
                crate::platform::gpio::toggle(LED2);
                delay_ms(200);
            } else {
                delay_ms(1);
            }
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn button_watch(_param: *mut u8) -> ! {
    #[cfg(feature = "hal")]
    {
        match hal_driver::input_pin(BUTTON) {
            Some(button) => button_loop(button),
            None => {
                crate::kprintln!("[my_led] BUTTON 引脚不可用");
                loop {
                    delay_ms(500);
                }
            }
        }
    }
    #[cfg(not(feature = "hal"))]
    {
        crate::platform::gpio::init_input(BUTTON, crate::platform::gpio::Pull::Up);
        loop {
            if crate::platform::gpio::read(BUTTON) == Some(false) {
                crate::kprintln!("[button] pressed at tick={}", ticks());
                BUTTON_FLG.fetch_xor(true, Ordering::Release);
                delay_ms(200); // 消抖
            }
            delay_ms(10);
        }
    }
}

pub fn start() -> bool {
    let ok1 = task_create(blinker1, "blinker1", 512, core::ptr::null_mut(), 3);
    let ok2 = task_create(blinker2, "blinker2", 512, core::ptr::null_mut(), 3);
    let ok_btn = task_create(button_watch, "button_watch", 512, core::ptr::null_mut(), 3);
    ok1 && ok2 && ok_btn
}
