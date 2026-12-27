//! TIM1 互补 PWM + 死区 + MOE 门控演示（P5，高级定时器）。
//!
//! 引脚：PA8 = TIM1_CH1（AF1，主输出）、PA7 = TIM1_CH1N（AF1，互补输出）——依据 H743 数据手册
//! AF 表第 89 页逐列核对（见 `platform/stm32h743/pinmux.rs::af_for_tim` / `af_for_tim_complementary`）。
//!
//! 演示（全部打寄存器读回，**不做测量**）：
//! 1. 建通道后 **MOE 仍为 0**（设计书 §P2.5 禁止无条件开主输出）；
//! 2. 打开互补（`CCxE` + `CCxNE`）并设死区（`BDTR.DTG`）；
//! 3. 显式 `set_main_output(true)` 才让 `MOE=1`，打印 `BDTR` 读回；
//! 4. 读回 `CCER`（`CC1E/CC1NE`）与 `PSC/ARR/CCR`。
//!
//! 注意：PA8/PA7 未接示波器 → 波形 `NOT VERIFIED`；Break 引脚未接线（本演示不开 BKE）。

use super::DeviceSlot;
use crate::board::PwmAdvResource;
use crate::hal::pwm::{Complementary, DeadTime, MainOutput, PwmExt};
use crate::tasks::*;

static ADV_SLOT: DeviceSlot<PwmAdvResource> = DeviceSlot::new();

/// 启动任务。
pub fn start(res: PwmAdvResource) -> bool {
    if !ADV_SLOT.put(res) {
        crate::kprintln!("[pwm-adv] 资源槽重复分配");
        return false;
    }
    task_create(pwm_adv_task, "pwm-adv", 1024, core::ptr::null_mut(), 2)
}

#[unsafe(no_mangle)]
extern "C" fn pwm_adv_task(_param: *mut u8) -> ! {
    let Some(res) = ADV_SLOT.take() else {
        crate::kprintln!("[pwm-adv] 资源未分配");
        return idle();
    };
    let (mut ch, comp_claim) = match res.into_channel(20_000, 500) {
        Ok(v) => v,
        Err(e) => {
            crate::kprintln!("[pwm-adv] 初始化失败: {:?}", e);
            return idle();
        }
    };

    crate::kprintln!("[pwm-adv] TIM1_CH1(PA8)/CH1N(PA7) 已建，20 kHz / 50%");
    crate::kprintln!(
        "[pwm-adv] 初始 MOE={}（应为 false：configure_pwm 不开主输出）CCER使能掩码={:#X}",
        ch.main_output_enabled(),
        ch.enabled_channels()
    );
    crate::kprintln!(
        "[pwm-adv] 时基 PSC={} ARR={} CCR={} 反算频率={} Hz",
        ch.prescaler(),
        ch.period_raw(),
        ch.compare_raw(),
        ch.pwm_frequency_hz()
    );

    // 互补输出 + 死区。
    match ch.enable_complementary(false, false) {
        Ok(()) => crate::kprintln!(
            "[pwm-adv] 互补已使能：CCxE 掩码={:#X}，CCxNE 读回={}",
            ch.enabled_channels(),
            ch.complementary_enabled()
        ),
        Err(e) => crate::kprintln!("[pwm-adv] 互补使能失败: {:?}", e),
    }
    match ch.set_dead_time_ticks(128) {
        Ok(()) => crate::kprintln!(
            "[pwm-adv] 死区写入 128 ticks → BDTR.DTG 读回={:?}",
            ch.dead_time_encoded()
        ),
        Err(e) => crate::kprintln!("[pwm-adv] 死区写入失败: {:?}", e),
    }
    // 越界死区必须被拒绝（不近似）。
    match ch.set_dead_time_ticks(129) {
        Ok(()) => crate::kprintln!("[pwm-adv] !! 错误：不可编码的死区 129 竟返回 Ok"),
        Err(e) => crate::kprintln!("[pwm-adv] 死区 129（步进空隙）= {:?}（期望 Config）", e),
    }

    // 显式开主输出。
    match ch.set_main_output(true) {
        Ok(()) => crate::kprintln!(
            "[pwm-adv] 主输出已开：MOE={}（BDTR.MOE=bit15）",
            ch.main_output_enabled()
        ),
        Err(e) => crate::kprintln!("[pwm-adv] 主输出打开失败: {:?}", e),
    }

    // 保持互补引脚占用到任务结束（防止别处再配 PA7）。
    let _comp = comp_claim;

    loop {
        delay_ms(5_000);
        crate::kprintln!(
            "[pwm-adv] 心跳：MOE={} 互补={} DTG={:?} enabled_mask={:#X} 频率={} Hz",
            ch.main_output_enabled(),
            ch.complementary_enabled(),
            ch.dead_time_encoded(),
            ch.enabled_channels(),
            ch.pwm_frequency_hz()
        );
    }
}

fn idle() -> ! {
    loop {
        delay_ms(1_000);
    }
}
