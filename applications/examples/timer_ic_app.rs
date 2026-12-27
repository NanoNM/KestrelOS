//! 输入捕获演示（`app-timer-ic`）：PA0 = TIM5_CH1（AF2）。
//!
//! 只通过 Board 资源接口（`TimerIcResource::into_capture`）取句柄，不直接碰寄存器。
//! 打印：捕获次数 / 最近一次捕获值 / 溢出计数。
//!
//! **证据边界**：没有外部信号源时，捕获次数保持 0 —— 这只能证明“配置可用、轮询不崩”，
//! 真正的外部信号捕获仍是 `NOT VERIFIED`（需要你接线，例如把 PA3 的 PWM 输出接到 PA0）。

use super::DeviceSlot;
use crate::board::TimerIcResource;
use crate::hal::timer::{Edge, InputCapture};
use crate::tasks::*;

static IC_SLOT: DeviceSlot<TimerIcResource> = DeviceSlot::new();

/// 启动任务。
pub fn start(res: TimerIcResource) -> bool {
    if !IC_SLOT.put(res) {
        crate::kprintln!("[timer-ic] 资源槽重复分配");
        return false;
    }
    task_create(timer_ic_task, "timer-ic", 1024, core::ptr::null_mut(), 2)
}

#[unsafe(no_mangle)]
extern "C" fn timer_ic_task(_param: *mut u8) -> ! {
    let Some(res) = IC_SLOT.take() else {
        crate::kprintln!("[timer-ic] 资源未分配");
        return idle();
    };
    let pin = res.pin();
    let (mut ch, _pin_claim) = match res.into_capture(Edge::Rising) {
        Ok(v) => v,
        Err(e) => {
            crate::kprintln!("[timer-ic] 初始化失败: {:?}", e);
            return idle();
        }
    };
    crate::kprintln!(
        "[timer-ic] PA0/TIM5_CH1 输入捕获已配置（上升沿），pin = P{}{}",
        port_letter(pin),
        pin.number
    );

    let mut last_count = 0u32;
    loop {
        // 轮询：有新捕获就读出并打印（无外部信号时一直是 0）。
        let _ = ch.poll();
        let count = ch.capture_count();
        if count != last_count {
            last_count = count;
            crate::kprintln!(
                "[timer-ic] 捕获 #{}: last={:?} overflow={}",
                count,
                ch.last_capture(),
                ch.overflow_count()
            );
        }
        delay_ms(100);
    }
}

fn idle() -> ! {
    loop {
        delay_ms(1_000);
    }
}

fn port_letter(pin: crate::platform::Pin) -> char {
    match pin.port {
        crate::platform::Port::A => 'A',
        crate::platform::Port::B => 'B',
        crate::platform::Port::C => 'C',
        crate::platform::Port::D => 'D',
        crate::platform::Port::E => 'E',
        crate::platform::Port::F => 'F',
        crate::platform::Port::G => 'G',
        crate::platform::Port::H => 'H',
        _ => '?',
    }
}
