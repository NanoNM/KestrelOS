//! 正交编码器演示（`app-timer-encoder`）：PA0 = TIM5_CH1、PA1 = TIM5_CH2（均 AF2）。
//!
//! 只通过 Board 资源接口（`TimerEncoderResource::into_encoder`）取句柄。
//! 打印：每 500 ms 的位置读数（`CNT`）。
//!
//! **证据边界**：没有两路正交脉冲输入时位置不变 —— 只证明配置/句柄可用；
//! 正反转计数仍是 `NOT VERIFIED`（需要外部脉冲源）。

use super::DeviceSlot;
use crate::board::TimerEncoderResource;
use crate::hal::timer::Encoder;
use crate::tasks::*;

static ENC_SLOT: DeviceSlot<TimerEncoderResource> = DeviceSlot::new();

/// 启动任务。
pub fn start(res: TimerEncoderResource) -> bool {
    if !ENC_SLOT.put(res) {
        crate::kprintln!("[encoder] 资源槽重复分配");
        return false;
    }
    task_create(encoder_task, "encoder", 1024, core::ptr::null_mut(), 2)
}

#[unsafe(no_mangle)]
extern "C" fn encoder_task(_param: *mut u8) -> ! {
    let Some(res) = ENC_SLOT.take() else {
        crate::kprintln!("[encoder] 资源未分配");
        return idle();
    };
    let pin = res.pin();
    let pin2 = res.pin2();
    let (mut enc, _c1, _c2) = match res.into_encoder(false) {
        Ok(v) => v,
        Err(e) => {
            crate::kprintln!("[encoder] 初始化失败: {:?}", e);
            return idle();
        }
    };
    crate::kprintln!(
        "[encoder] TIM5 编码器模式 1 已配置：PA0(TI1)/PA1(TI2)，pin = P{}{}，pin2 = {}",
        port_letter(pin),
        pin.number,
        match pin2 {
            Some(p2) => {
                if port_letter(p2) == 'A' {
                    "PA"
                } else {
                    "P?"
                }
            }
            None => "无",
        }
    );

    let mut prev = enc.position();
    loop {
        delay_ms(500);
        let pos = enc.position();
        if pos != prev {
            crate::kprintln!("[encoder] 位置 {} -> {}（正转/反转由你接线决定）", prev, pos);
            prev = pos;
        } else {
            crate::kprintln!("[encoder] 位置保持 {}（未检测到脉冲）", pos);
        }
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
