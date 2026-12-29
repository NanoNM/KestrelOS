//! F405 板 PWM 演示（TIMER-PWM-FINAL-001 P5）：TIM3_CH1..CH4 = PC6/PC7/PC8/PC9（均 AF2）。
//!
//! 与 XH-H743 的 `app-pwm` / `app-pwm-multi` / `app-pwm-adv` 同样的契约演示，只是这套资源在
//! **F405** 板上：引脚与 AF 来自 ST 数据手册 DS8626 Rev 12 Table 9（`pinmux::af_for_tim`），
//! 通过 Board 资源接口（`pwm_pc6..pwm_pc9`）获取通道，不触碰任何寄存器。
//!
//! 演示内容（全部是**寄存器读回/API 语义**，不是波形测量）：
//! 1. 同实例多通道共享周期（TIM3 四通道共用 PSC/ARR）；
//! 2. 其它通道仍使能时改频率/重配周期必须 `Err(Busy)`（设计书 §5.3 / §5.4）；
//! 3. 频率档 50 / 400 / 1k / 20k Hz 与占空比 0/25/50/75/100% 的边界设置与读回；
//! 4. 中心对齐（`set_alignment(Center)`）对 ARR/CCR 的换算与反算频率。
//!
//! **证据状态**：F405 板**没有 Timer 实机日志**（无第二块板/探针），因此本演示 =
//! `COMPILE PASS · NOT VERIFIED（波形与实机行为）`。需要波形时请项目负责人用示波器确认
//! PC6..PC9。

use super::DeviceSlot;
use crate::board::PwmResource;
use crate::hal::pwm::PwmExt;
use crate::tasks::*;
use embedded_hal::pwm::SetDutyCycle;

/// TIM3_CH1 资源槽（PC6）。
static SLOT_CH1: DeviceSlot<PwmResource> = DeviceSlot::new();
/// TIM3_CH2 资源槽（PC7）。
static SLOT_CH2: DeviceSlot<PwmResource> = DeviceSlot::new();
/// TIM3_CH3 资源槽（PC8）。
static SLOT_CH3: DeviceSlot<PwmResource> = DeviceSlot::new();
/// TIM3_CH4 资源槽（PC9）。
static SLOT_CH4: DeviceSlot<PwmResource> = DeviceSlot::new();

/// 启动任务。
pub fn start(ch1: PwmResource, ch2: PwmResource, ch3: PwmResource, ch4: PwmResource) -> bool {
    if !SLOT_CH1.put(ch1) || !SLOT_CH2.put(ch2) || !SLOT_CH3.put(ch3) || !SLOT_CH4.put(ch4) {
        crate::kprintln!("[pwm-f4] 资源槽重复分配");
        return false;
    }
    // 栈上限 1024 字（`task_create` 拒绝更大的请求）。
    task_create(pwm_f4_task, "pwm-f4", 1024, core::ptr::null_mut(), 2)
}

#[unsafe(no_mangle)]
extern "C" fn pwm_f4_task(_param: *mut u8) -> ! {
    let (Some(r1), Some(r2), Some(r3), Some(r4)) =
        (SLOT_CH1.take(), SLOT_CH2.take(), SLOT_CH3.take(), SLOT_CH4.take())
    else {
        crate::kprintln!("[pwm-f4] 资源未分配");
        return idle();
    };

    crate::kprintln!(
        "[pwm-f4] 资源：PC6=TIM3_CH1 AF{} / PC7=CH2 AF{} / PC8=CH3 AF{} / PC9=CH4 AF{}",
        r1.af(),
        r2.af(),
        r3.af(),
        r4.af()
    );

    // 1 kHz 建时基，四通道一起（同实例共享周期；第一个建时基，其余只配自己的通道）。
    let mut c1 = match r1.into_channel(1_000, 250) {
        Ok(c) => c,
        Err(e) => {
            crate::kprintln!("[pwm-f4] CH1 初始化失败: {:?}", e);
            return idle();
        }
    };
    let mut c2 = match r2.into_channel(1_000, 500) {
        Ok(c) => c,
        Err(e) => {
            crate::kprintln!("[pwm-f4] CH2 初始化失败（同实例必须同频）: {:?}", e);
            return idle();
        }
    };
    let mut c3 = match r3.into_channel(1_000, 750) {
        Ok(c) => c,
        Err(e) => {
            crate::kprintln!("[pwm-f4] CH3 初始化失败: {:?}", e);
            return idle();
        }
    };
    let mut c4 = match r4.into_channel(1_000, 0) {
        Ok(c) => c,
        Err(e) => {
            crate::kprintln!("[pwm-f4] CH4 初始化失败: {:?}", e);
            return idle();
        }
    };

    crate::kprintln!(
        "[pwm-f4] 四通道就绪：CH1=25% CH2=50% CH3=75% CH4=0%（PC6/PC7/PC8/PC9）"
    );
    crate::kprintln!(
        "[pwm-f4] 共享时基读回：PSC={} ARR={} 反算={} Hz",
        c1.prescaler(),
        c1.period_raw(),
        c1.pwm_frequency_hz()
    );
    crate::kprintln!(
        "[pwm-f4] 通道读回：CCR1={} CCR2={} CCR3={} CCR4={} enabled_mask={:#X}",
        c1.compare_raw(),
        c2.compare_raw(),
        c3.compare_raw(),
        c4.compare_raw(),
        c1.enabled_channels()
    );

    // 约束：其它通道仍使能 → 改频/重配周期都必须 Busy。
    match c1.set_frequency_hz(2_000) {
        Ok(()) => crate::kprintln!("[pwm-f4] !! 错误：有通道使能时 set_frequency_hz 返回 Ok —— 违反 §5.3"),
        Err(e) => crate::kprintln!("[pwm-f4] 有通道使能时改频率 = {:?}（期望 Busy）", e),
    }
    match c1.reconfigure_period(2_000) {
        Ok(()) => crate::kprintln!("[pwm-f4] !! 错误：四通道使能时 reconfigure_period 返回 Ok —— 违反 §5.4"),
        Err(e) => crate::kprintln!("[pwm-f4] 四通道使能时重配周期 = {:?}（期望 Busy）", e),
    }

    // 占空比边界 0 / 25 / 50 / 75 / 100%（读回，不测波形）。
    crate::kprintln!("[pwm-f4] 占空比边界（1 kHz，CH1）：");
    for permille in [0u16, 250, 500, 750, 1_000] {
        match c1.set_duty_cycle(permille) {
            Ok(()) => crate::kprintln!(
                "[pwm-f4]   {}‰ → CCR={}（读回 {}‰）",
                permille,
                c1.compare_raw(),
                c1.duty_permille()
            ),
            Err(e) => crate::kprintln!("[pwm-f4]   {}‰ → 意外失败 {:?}", permille, e),
        }
    }

    // 频率档 50 / 400 / 1k / 20k（先把四个通道都停掉才允许重配周期）。
    crate::kprintln!("[pwm-f4] 频率档（先停全部通道再重配周期）：");
    for hz in [50u32, 400, 1_000, 20_000] {
        let _ = c1.emergency_stop();
        let _ = c2.emergency_stop();
        let _ = c3.emergency_stop();
        let _ = c4.emergency_stop();
        match c1.reconfigure_period(hz) {
            Ok(()) => {
                let _ = c1.enable();
                let _ = c2.enable();
                let _ = c3.enable();
                let _ = c4.enable();
                crate::kprintln!(
                    "[pwm-f4]   {} Hz → PSC={} ARR={} 反算={} Hz CCR1={}",
                    hz,
                    c1.prescaler(),
                    c1.period_raw(),
                    c1.pwm_frequency_hz(),
                    c1.compare_raw()
                );
            }
            Err(e) => crate::kprintln!("[pwm-f4]   {} Hz → 失败 {:?}", hz, e),
        }
    }

    // 中心对齐：全停 → Center → 读回（ARR 减半、频率保持）。
    let _ = c1.emergency_stop();
    let _ = c2.emergency_stop();
    let _ = c3.emergency_stop();
    let _ = c4.emergency_stop();
    match c1.set_alignment(crate::hal::pwm::Alignment::Center) {
        Ok(()) => crate::kprintln!(
            "[pwm-f4] 中心对齐：PSC={} ARR={} 反算={} Hz CR1={:#X}",
            c1.prescaler(),
            c1.period_raw(),
            c1.pwm_frequency_hz(),
            c1.cr1()
        ),
        Err(e) => crate::kprintln!("[pwm-f4] 中心对齐失败: {:?}", e),
    }
    let _ = c1.set_alignment(crate::hal::pwm::Alignment::Edge);
    let _ = (c1.enable(), c2.enable(), c3.enable(), c4.enable());

    loop {
        delay_ms(5_000);
        crate::kprintln!(
            "[pwm-f4] 心跳：频率={} Hz CCR={}/{}/{}/{} enabled_mask={:#X}",
            c1.pwm_frequency_hz(),
            c1.compare_raw(),
            c2.compare_raw(),
            c3.compare_raw(),
            c4.compare_raw(),
            c1.enabled_channels()
        );
    }
}

fn idle() -> ! {
    loop {
        delay_ms(1_000);
    }
}
