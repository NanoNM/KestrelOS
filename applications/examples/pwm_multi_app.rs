//! TIM2 多通道 PWM 演示（P5）：PA0/PA1/PA3 = TIM2_CH1/CH2/CH4（均 AF1）。
//!
//! 演示三个硬性约束：
//! 1. **同实例多通道共享周期**：三通道建完后 `PSC`/`ARR` 只有一套（打印读回证明相同）；
//! 2. **改频率前检查其它通道**：三通道都在输出时调 `set_frequency_hz` 必须得到
//!    `Err(HalError::Busy)`，**不会**静默改掉别人的周期（设计书 §5.3）；
//! 3. **只停自己再重配**：把其它通道逐个 `emergency_stop()` 之后，剩下的通道才能改频率
//!    （事务式重配置，§5.4），改完再把输出恢复。
//!
//! 只驱动引脚，不做任何测量：波形数值需示波器（负责人）确认，本固件不产出测量结论。
//! 注意：PA0/PA1 的物理接线**未验证**（本板历史只确认过 PA3 有输出），因此本演示的
//! 多通道行为 = `COMPILE PASS · NOT VERIFIED（波形）`。

use super::DeviceSlot;
use crate::board::{PwmResource, PwmPa3Resource};
use crate::hal::pwm::PwmExt;
use crate::tasks::*;

/// 三通道资源槽（PA0/PA1/PA3）。
static SLOT_PA0: DeviceSlot<PwmResource> = DeviceSlot::new();
/// PA1。
static SLOT_PA1: DeviceSlot<PwmResource> = DeviceSlot::new();
/// PA3。
static SLOT_PA3: DeviceSlot<PwmPa3Resource> = DeviceSlot::new();

/// 启动任务。
pub fn start(pa0: PwmResource, pa1: PwmResource, pa3: PwmPa3Resource) -> bool {
    if !SLOT_PA0.put(pa0) || !SLOT_PA1.put(pa1) || !SLOT_PA3.put(pa3) {
        crate::kprintln!("[pwm-multi] 资源槽重复分配");
        return false;
    }
    // 栈上限 1024 字（`task_create` 明确拒绝更大的请求）；这里取上限。
    task_create(pwm_multi_task, "pwm-multi", 1024, core::ptr::null_mut(), 2)
}

#[unsafe(no_mangle)]
extern "C" fn pwm_multi_task(_param: *mut u8) -> ! {
    let (Some(pa0), Some(pa1), Some(pa3)) = (SLOT_PA0.take(), SLOT_PA1.take(), SLOT_PA3.take())
    else {
        crate::kprintln!("[pwm-multi] 资源未分配");
        return idle();
    };

    // 三通道同一频率 1 kHz；第一个通道建时基，后两个只配自己的通道。
    let mut c1 = match pa0.into_channel(1_000, 100) {
        Ok(c) => c,
        Err(e) => {
            crate::kprintln!("[pwm-multi] PA0 初始化失败: {:?}", e);
            return idle();
        }
    };
    let mut c2 = match pa1.into_channel(1_000, 300) {
        Ok(c) => c,
        Err(e) => {
            crate::kprintln!("[pwm-multi] PA1 初始化失败（同实例频率一致才行）: {:?}", e);
            return idle();
        }
    };
    let mut c3 = match pa3.into_channel(1_000, 500) {
        Ok(c) => c,
        Err(e) => {
            crate::kprintln!("[pwm-multi] PA3 初始化失败: {:?}", e);
            return idle();
        }
    };

    crate::kprintln!(
        "[pwm-multi] 三通道就绪：PA0=CH1 10%、PA1=CH2 30%、PA3=CH4 50%，请勿把三路同时当同一信号看"
    );
    crate::kprintln!(
        "[pwm-multi] 共享时基读回：PSC={} ARR={}（三通道读到同一组值 = 共享周期）",
        c1.prescaler(),
        c1.period_raw()
    );
    crate::kprintln!(
        "[pwm-multi] 通道读回：CCR1={}（CH1） CCR2={}（CH2） CCR4={}（CH4）",
        c1.compare_raw(),
        c2.compare_raw(),
        c3.compare_raw()
    );

    // 约束 2：其它通道仍使能时改频率必须 Busy（不静默影响别人）。
    match c1.set_frequency_hz(2_000) {
        Ok(()) => crate::kprintln!(
            "[pwm-multi] !! 错误：有其它通道使能时 set_frequency_hz 竟返回 Ok —— 违反 §5.3"
        ),
        Err(e) => crate::kprintln!(
            "[pwm-multi] 有其它通道使能时改频率 = {:?}（期望 Busy，符合 §5.3）",
            e
        ),
    }
    // 未停其它通道时的事务式重配置也必须 Busy。
    match c1.reconfigure_period(2_000) {
        Ok(()) => crate::kprintln!(
            "[pwm-multi] !! 错误：三通道仍使能时 reconfigure_period 返回 Ok —— 违反 §5.4"
        ),
        Err(e) => crate::kprintln!(
            "[pwm-multi] 三通道仍使能时 reconfigure_period = {:?}（期望 Busy）",
            e
        ),
    }

    // 约束 3：只停自己以外还不够——设计书要求「该实例所有通道都停」才能重配周期。
    let _ = c2.emergency_stop();
    let _ = c3.emergency_stop();
    crate::kprintln!(
        "[pwm-multi] 已停 CH2/CH4，CH1 仍使能？enabled_mask={:#X}",
        c1.enabled_channels()
    );
    let _ = c1.emergency_stop();
    match c1.reconfigure_period(2_000) {
        Ok(()) => crate::kprintln!("[pwm-multi] 全部停止后 reconfigure_period(2000) = Ok"),
        Err(e) => crate::kprintln!("[pwm-multi] reconfigure_period(2000) 意外失败: {:?}", e),
    }
    // 恢复输出：先只开 CH1，再开 CH2/CH4（它们的通道配置未动，复用同一时基）。
    let _ = c1.enable();
    let _ = c2.enable();
    let _ = c3.enable();
    crate::kprintln!(
        "[pwm-multi] 已全部恢复（新周期）：PSC={} ARR={} 反算频率={} Hz，enabled_mask={:#X}",
        c1.prescaler(),
        c1.period_raw(),
        c1.pwm_frequency_hz(),
        c1.enabled_channels()
    );

    loop {
        delay_ms(5_000);
        crate::kprintln!(
            "[pwm-multi] 心跳：频率={} Hz，CCR={}/{}/{}，enabled_mask={:#X}",
            c1.pwm_frequency_hz(),
            c1.compare_raw(),
            c2.compare_raw(),
            c3.compare_raw(),
            c1.enabled_channels()
        );
    }
}

fn idle() -> ! {
    loop {
        delay_ms(1_000);
    }
}
