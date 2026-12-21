//! 官方示例：板载 LED 闪烁 + 按键切换（**Application 层**）。
//!
//! 迁移自 `user/my_led.rs`（架构重构 M1）：
//!
//! | 项 | 迁移前 | 迁移后 |
//! | --- | --- | --- |
//! | 引脚声明 | 写死在应用里（`Pin::new(Port::B,12)` …） | 来自 Board 资源（`boards/kestrel_f405/pins.rs`：LED1 PB12、LED2 PB13、BUTTON PD8）；QEMU 用 `boards/qemu_mock` |
//! | 引脚配置 | 应用直接选 `hal::stm32f4::GpioPin` / 旧 `platform::gpio` | `board.led_output(..)` / `board.button_input(..)`（Board → HAL 句柄；应用不碰寄存器/引脚配置细节） |
//! | 任务 | `blinker1`(512,3) `blinker2`(512,3) `button_watch`(512,3) | **不变**（名称/栈/优先级） |
//! | 行为 | LED1 500 ms 翻转、LED2 200 ms 翻转、按键低有效翻转使能并以 200 ms 消抖、每 10 ms 扫描 | **不变**（未改消抖逻辑） |
//!
//! 任务循环只依赖 `embedded-hal` 1.0 trait：`blink_loop<P: OutputPin + StatefulOutputPin>`、
//! `button_loop<P: InputPin>`。底层是真引脚（F405：`hal::stm32f4::GpioPin`）还是 mock 引脚
//! （QEMU：`hal::mock::MockPin`）由 Board feature 决定，应用代码完全相同。

use crate::board::Board;
use crate::tasks::*;
use core::sync::atomic::{AtomicBool, Ordering};

/// 按键翻转的"闪烁使能"标志（原子布尔，不需要 mut）；初始 `true` = 上电即闪。
static BUTTON_FLG: AtomicBool = AtomicBool::new(true);

/// LED 闪烁循环：**只依赖 `OutputPin + StatefulOutputPin` trait**。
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
fn button_loop<P>(mut button: P) -> !
where
    P: crate::hal::InputPin,
{
    loop {
        if button.is_low().unwrap_or(false) {
            crate::kprintln!("[button] pressed at tick={}", ticks());
            BUTTON_FLG.fetch_xor(true, Ordering::Release);
            delay_ms(200); // 消抖（与原实现一致）
        }
        delay_ms(10);
    }
}

#[unsafe(no_mangle)]
extern "C" fn blinker1(_param: *mut u8) -> ! {
    let board = Board::take();
    match board.led_output(board.leds.led1) {
        Some(led) => blink_loop(led, 500),
        None => {
            crate::kprintln!("[my_led] LED1 引脚不可用");
            loop {
                delay_ms(500);
            }
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn blinker2(_param: *mut u8) -> ! {
    let board = Board::take();
    match board.led_output(board.leds.led2) {
        Some(led) => blink_loop(led, 200),
        None => {
            crate::kprintln!("[my_led] LED2 引脚不可用");
            loop {
                delay_ms(500);
            }
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn button_watch(_param: *mut u8) -> ! {
    let board = Board::take();
    match board.button_input(board.button) {
        Some(button) => button_loop(button),
        None => {
            crate::kprintln!("[my_led] BUTTON 引脚不可用");
            loop {
                delay_ms(500);
            }
        }
    }
}

/// 创建三个任务（名称/栈/优先级与迁移前一致）。
pub fn start() -> bool {
    let ok1 = task_create(blinker1, "blinker1", 512, core::ptr::null_mut(), 3);
    let ok2 = task_create(blinker2, "blinker2", 512, core::ptr::null_mut(), 3);
    let ok_btn = task_create(button_watch, "button_watch", 512, core::ptr::null_mut(), 3);
    ok1 && ok2 && ok_btn
}
