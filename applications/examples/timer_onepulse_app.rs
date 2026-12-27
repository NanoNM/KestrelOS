//! 单脉冲（One Pulse）演示（`app-timer-onepulse`）：TIM1（PA8 = TIM1_CH1 的板级登记引脚）。
//!
//! 只通过 Board 资源接口（`TimerOnePulseResource::into_one_pulse`）取句柄。
//! 循环：`arm(1_000_000)`（1 MHz tick 下 1 秒）→ 等 `finished()` → 打印。
//!
//! **证据边界（如实）**：
//! - `OnePulseChannel` 只做「计数到 ticks 后硬件自动停 + 置 UIF」，**不驱动引脚**
//!   （要引脚脉冲需 PWM + OPM 组合，本仓库未提供该组合 → 引脚波形 `NOT VERIFIED`）。
//! - 板级已提供 PA8=AF1 的登记信息，但本演示**不配置该引脚**，因为句柄不输出。

use super::DeviceSlot;
use crate::board::TimerOnePulseResource;
use crate::hal::timer::OnePulse;
use crate::tasks::*;

static OP_SLOT: DeviceSlot<TimerOnePulseResource> = DeviceSlot::new();

/// 启动任务。
pub fn start(res: TimerOnePulseResource) -> bool {
    if !OP_SLOT.put(res) {
        crate::kprintln!("[one-pulse] 资源槽重复分配");
        return false;
    }
    task_create(onepulse_task, "one-pulse", 1024, core::ptr::null_mut(), 2)
}

#[unsafe(no_mangle)]
extern "C" fn onepulse_task(_param: *mut u8) -> ! {
    let Some(res) = OP_SLOT.take() else {
        crate::kprintln!("[one-pulse] 资源未分配");
        return idle();
    };
    let pin = res.pin();
    let mut op = match res.into_one_pulse() {
        Ok(v) => v,
        Err(e) => {
            crate::kprintln!("[one-pulse] 初始化失败: {:?}", e);
            return idle();
        }
    };
    crate::kprintln!(
        "[one-pulse] TIM1 单脉冲句柄就绪（板级登记引脚 PA8 = TIM1_CH1/AF1；本句柄不驱动它）",
    );

    loop {
        match op.arm(1_000_000) {
            Ok(()) => {}
            Err(e) => {
                crate::kprintln!("[one-pulse] arm 失败: {:?}", e);
                delay_ms(1_000);
                continue;
            }
        }
        let mut ticks = 0u32;
        let mut finished = false;
        while ticks < 200_000 {
            if op.finished() {
                finished = true;
                break;
            }
            ticks += 1;
        }
        crate::kprintln!(
            "[one-pulse] arm(1_000_000) → finished={}（轮询 {} 次）；单次脉冲帧后硬件已自动停计数",
            finished,
            ticks
        );
        delay_ms(1_000);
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
