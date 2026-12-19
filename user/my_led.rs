use crate::tasks::*;
use crate::platform::gpio;
use crate::platform::{Pin, Port};
use core::sync::atomic::{AtomicBool, Ordering};

const LED1: Pin = Pin::new(Port::B, 12);
const LED2: Pin = Pin::new(Port::B, 13);
const BUTTON: Pin = Pin::new(Port::D, 8);

// 原子布尔，不需要 mut
static BUTTON_FLG: AtomicBool = AtomicBool::new(true);

#[unsafe(no_mangle)]
extern "C" fn blinker1(_param: *mut u8) -> ! {
    gpio::init_output(LED1);
    loop {
        if BUTTON_FLG.load(Ordering::Acquire) {
            gpio::toggle(LED1);
            delay_ms(500);
        } else {
            delay_ms(1);
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn blinker2(_param: *mut u8) -> ! {
    gpio::init_output(LED2);
    loop {
        if BUTTON_FLG.load(Ordering::Acquire) {
            gpio::toggle(LED2);
            delay_ms(200);
        } else {
            delay_ms(1);
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn button_watch(_param: *mut u8) -> ! {
    gpio::init_input(BUTTON, gpio::Pull::Up);
    loop {
        if gpio::read(BUTTON) == Some(false) {
            crate::kprintln!("[button] pressed at tick={}", ticks());
            // 翻转原子标志
            BUTTON_FLG.fetch_xor(true, Ordering::Release);
            delay_ms(200); // 消抖
        }
        delay_ms(10);
    }
}

pub fn start() -> bool {
    let ok1 = task_create(blinker1, "blinker1", 512, core::ptr::null_mut(), 3);
    let ok2 = task_create(blinker2, "blinker2", 512, core::ptr::null_mut(), 3);
    let ok_btn = task_create(button_watch, "button_watch", 512, core::ptr::null_mut(), 3);
    ok1 && ok2 && ok_btn
}
