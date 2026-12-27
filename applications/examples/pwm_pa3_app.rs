//! PA3 PWM 输出演示（首个实机 PWM 引脚 = TIM2_CH4 / AF1；设计书 §十 示波器验收用）。
//!
//! 固件按固定顺序切换参数，每档保持 3 秒，同时把「由 PSC/ARR/CCR 读回反算的频率与占空比」
//! 打到 RTT —— 示波器读数由项目负责人提供，本固件不做任何测量。
//!
//! 序列（与设计书 §十 一致）：
//! 1. 50 Hz，脉宽 1000 / 1500 / 2000 µs（占空比 50 / 75 / 100 ‰）；
//! 2. 400 Hz，占空比 25% / 50% / 75%；
//! 3. 1 kHz，50%；
//! 4. 20 kHz，50%；
//! 5. 以上 8 档**循环轮播**，PA3 持续有输出（安全停止由自动化测试路径覆盖，不在此演示）。
//!
//! 注意：本固件**未**按 §P2.6 的自动化测试口径写断言；它只是给示波器验收铺路的演示。

use super::DeviceSlot;
use crate::board::PwmPa3Resource;
use crate::hal::pwm::{PwmExt};
use embedded_hal::pwm::SetDutyCycle;
use crate::tasks::*;

static PWM_SLOT: DeviceSlot<PwmPa3Resource> = DeviceSlot::new();

/// 每档保持时间（毫秒）。
const DWELL_MS: u32 = 10_000;

/// 启动任务。
pub fn start(res: PwmPa3Resource) -> bool {
    if !PWM_SLOT.put(res) {
        crate::kprintln!("[pwm] PA3 资源槽重复分配");
        return false;
    }
    task_create(pwm_task, "pwm", 1024, core::ptr::null_mut(), 2)
}

#[unsafe(no_mangle)]
extern "C" fn pwm_task(_param: *mut u8) -> ! {
    let Some(res) = PWM_SLOT.take() else {
        crate::kprintln!("[pwm] 资源未分配");
        idle()
    };
    let pin = res.pin();
    let af = res.af();
    let mut ch = match res.into_channel(50, 50) {
        Ok(c) => c,
        Err(e) => {
            crate::kprintln!("[pwm] 初始化失败: {:?}", e);
            idle()
        }
    };
    crate::kprintln!(
        "[pwm] PA3 = TIM2_CH4 / AF{}，初始 50 Hz / 占空比 5%（脉宽 1000 µs）",
        af
    );
    // 引脚/定时器读回诊断：确认 PA3 真的进了 AF1 模式、通道使能、计数器在跑。
    {
        let alt = crate::platform::stm32h743::gpio::alt_config(pin);
        crate::kprintln!(
            "[pwm] 诊断：PA3 配置读回={:?}（Some((af,drive,pull,speed,mode)) 且 af=1 才正常）",
            alt
        );
        crate::kprintln!(
            "[pwm] 诊断：CR1={:#010X}（CEN=bit0 ARPE=bit7）CNT={} CCER使能掩码={:#X} PSC={} ARR={} CCR={}",
            ch.cr1(),
            ch.counter(),
            ch.enabled_channels(),
            ch.prescaler(),
            ch.period_raw(),
            ch.compare_raw()
        );
    }

    let steps: &[(u32, u16, &str)] = &[
        (50, 50, "50 Hz 5% → 1000 µs"),
        (50, 75, "50 Hz 7.5% → 1500 µs"),
        (50, 100, "50 Hz 10% → 2000 µs"),
        (400, 250, "400 Hz 25%"),
        (400, 500, "400 Hz 50%"),
        (400, 750, "400 Hz 75%"),
        (1_000, 500, "1 kHz 50%"),
        (20_000, 500, "20 kHz 50%"),
    ];

    // 无限轮播：PA3 始终有输出（§十 验收期间不能让示波器看到「突然没波」）。
    // 安全停止（emergency_stop）不在本演示里做——那由自动化测试 timer.pwm_close_releases
    // 与 selftest 的 safe_stop 路径验证，避免和「无输出」混淆。
    let mut round: u32 = 0;
    loop {
        round += 1;
        crate::kprintln!("[pwm] === 第 {} 轮开始（每档 {} ms）===", round, DWELL_MS);
        for (i, (freq, duty, label)) in steps.iter().enumerate() {
            crate::kprintln!(
                "[pwm] --- 第 {} 档/{}：{}（保持 {} ms）---",
                i + 1,
                steps.len(),
                label,
                DWELL_MS
            );
            // 同实例只有这一个通道，改频率不会撞到别的输出；仍走冲突检查路径。
        match ch.set_frequency_hz(*freq) {
            Ok(()) => {}
            Err(e) => {
                crate::kprintln!("[pwm] 改频率 {} Hz 失败: {:?}", freq, e);
                idle()
            }
        }
        if let Err(e) = ch.set_duty_cycle(*duty) {
            crate::kprintln!("[pwm] 设占空比 {}‰ 失败: {:?}", duty, e);
            idle()
        }
        let psc = ch.prescaler();
        let arr = ch.period_raw();
        let ccr = ch.compare_raw();
        let real = ch.duty_permille();
        crate::kprintln!(
            "[pwm] {} | 请求={} Hz 占空比={}‰ | PSC={} ARR={} CCR={} | 反算频率={} Hz | 读回占空比={}‰",
            label,
            freq,
            duty,
            psc,
            arr,
            ccr,
            ch.pwm_frequency_hz(),
            real
        );
            delay_ms(DWELL_MS);
        }
        crate::kprintln!("[pwm] 第 {} 轮结束，进入下一轮（PA3 持续输出）", round);
    }
}

fn idle() -> ! {
    loop {
        delay_ms(1_000);
    }
}
