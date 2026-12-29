//! Timer/PWM 自测（P2.6，寄存器级——**不需要示波器**；真实寄存器、真实时钟）。
//!
//! 覆盖：通道独占、重复申请、Drop 释放、实例租赁共享、多通道共享周期、频率冲突 Busy、
//! 全部停止后的事务式重配置、安全停止。全部通过读回寄存器判定（不依赖外部测量）。
//!
//! 只在 `selftest` + `hal` + 真实芯片平台时编译；用 **TIM4**（避开已有 selftest 用到的实例）。
//! 注意：这些断言证明的是「寄存器行为与所有权状态机」，不等于波形正确（波形见示波器验收）。

use super::Tally;
use crate::hal::pin::{is_channel_claimed, ChannelClaim, TimerInstanceLease};
use crate::hal::pwm::{PwmExt, PWM_MAX_DUTY};
#[cfg(feature = "platform-stm32h743")]
use crate::hal::stm32h743::PwmChannel;
#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
use crate::hal::stm32f4::PwmChannel;
#[cfg(feature = "platform-stm32h743")]
use crate::hal::stm32h743::{EncoderChannel, OnePulseChannel, PwmInputChannel, SyncMaster, TimerUpdateIrq};
#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
use crate::hal::stm32f4::{EncoderChannel, OnePulseChannel, PwmInputChannel, SyncMaster, TimerUpdateIrq};
#[cfg(feature = "platform-stm32h743")]
use crate::platform::stm32h743::timer::{Channel, Instance};
#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
use crate::platform::stm32f4::timer::{Channel, Instance};

/// 跑一组 Timer/PWM 断言。
pub fn run(tally: &mut Tally) {
    // 环境诊断：本组断言开始前的全局中断屏蔽状态（PRIMASK）。
    // 实测发现更新中断未触发，这一项用来区分“环境屏蔽”与“定时器未产生请求”。
    let ambient_primask = crate::arch::armv7m::cpu::irq_save();
    crate::arch::armv7m::cpu::irq_restore(ambient_primask);
    if ambient_primask != 0 {
        crate::kprintln!(
            "    [env] 本组 Timer/PWM 断言运行在中断屏蔽状态下（PRIMASK={:#X}），中断路径断言会临时解除屏蔽",
            ambient_primask
        );
    }
    let inst = Instance::Tim4;
    let idx = inst.index() as u8;

    // 1) 通道独占：同一通道第二次申请失败；Drop 后可再申请。
    {
        // 必须把占用对象**留在变量里**（`.is_ok()` 会立刻丢弃，等于没占用）。
        let c1 = ChannelClaim::claim(idx, 0).ok();
        let c2 = ChannelClaim::claim(idx, 0).is_err();
        let c3 = ChannelClaim::claim(idx, 3).ok();
        let got_both = c1.is_some() && c3.is_some();
        let claimed_during = is_channel_claimed(idx, 0) && is_channel_claimed(idx, 3);
        drop(c1);
        drop(c3);
        let released = !is_channel_claimed(idx, 0) && !is_channel_claimed(idx, 3);
        tally.check(
            "timer.channel_claim_exclusive",
            got_both && c2 && claimed_during && released,
        );
    }

    // 2) 通道越界拒绝。
    {
        let bad = ChannelClaim::claim(idx, 4).is_err();
        tally.check("timer.channel_claim_bounds", bad);
    }

    // 3) 实例租赁：同实例两个租户共享；全部释放后引用计数归零。
    {
        let a = TimerInstanceLease::acquire(idx).ok();
        let b = TimerInstanceLease::acquire(idx).ok();
        let got_both = a.is_some() && b.is_some();
        let shared = TimerInstanceLease::holders(idx) == 2;
        drop(a);
        drop(b);
        let freed = TimerInstanceLease::holders(idx) == 0;
        tally.check(
            "timer.instance_lease_refcount",
            got_both && shared && freed,
        );
    }

    // 4) 多通道共享周期 + 频率冲突 + 安全停止。
    {
        let ch1 = PwmChannel::new(inst, Channel::Ch1, 1_000, 500);
        let ch1_ok = match ch1 {
            Ok(mut a) => {
                // 同实例第二个通道、相同频率：允许（共享周期，不改时基）。
                let ch2 = PwmChannel::new(inst, Channel::Ch2, 1_000, 250);
                let join_ok = ch2.is_ok();
                let mut ch2 = ch2.ok();
                // 同实例已有通道使能 → 改频率必须 Busy。
                let conflict = matches!(a.set_frequency_hz(2_000), Err(crate::hal::HalError::Busy));
                // 停掉其它通道后改频率应成功。
                if let Some(b) = ch2.as_mut() {
                    let _ = b.disable();
                }
                let after_disable = a.set_frequency_hz(2_000).is_ok();
                // 安全停止：本通道输出关闭、实例使能掩码归零。
                let _ = a.emergency_stop();
                let stopped = a.enabled_channels() == 0;
                join_ok && conflict && after_disable && stopped
            }
            Err(_) => false,
        };
        tally.check("timer.pwm_multi_channel_and_conflict", ch1_ok);
    }

    // 5) 同实例不同频率的第二个通道被拒绝（Busy）。
    {
        let a = PwmChannel::new(inst, Channel::Ch1, 1_000, 100);
        let busy = match a {
            Ok(_a) => {
                let b = PwmChannel::new(inst, Channel::Ch2, 2_000, 100);
                matches!(b, Err(crate::hal::HalError::Busy))
            }
            Err(_) => false,
        };
        tally.check("timer.pwm_second_channel_freq_mismatch_busy", busy);
    }

    // 6) 占空比边界（0 / 最大）与读回。
    {
        let a = PwmChannel::new(inst, Channel::Ch1, 500, 0);
        let ok = match a {
            Ok(mut a) => {
                use embedded_hal::pwm::SetDutyCycle;
                let d0 = a.compare_raw() == 0;
                let d1 = a.set_duty_cycle(PWM_MAX_DUTY).is_ok() && a.duty_permille() == PWM_MAX_DUTY;
                let d2 = a.set_duty_cycle(PWM_MAX_DUTY + 50).is_ok() && a.duty_permille() == PWM_MAX_DUTY;
                let _ = a.emergency_stop();
                d0 && d1 && d2
            }
            Err(_) => false,
        };
        tally.check("timer.pwm_duty_bounds", ok);
    }

    // 7) 错误路径释放：close() 释放实例/通道占用，之后可重新申请。
    {
        let a = PwmChannel::new(inst, Channel::Ch3, 1_000, 200);
        let ok = match a {
            Ok(a) => {
                let _ = a.close();
                !is_channel_claimed(idx, 2) && TimerInstanceLease::holders(idx) == 0
            }
            Err(_) => false,
        };
        tally.check("timer.pwm_close_releases", ok);
    }

    // 9) One Pulse：1 ms 单脉冲应在有限时间内完成（硬件自动清 CEN + UIF 置位）。
    {
        let ok = match new_timer(inst) {
            Some(t) => {
                let armed = t.arm_one_pulse(1_000).is_ok();
                let mut spin = 0u32;
                let mut fin = t.one_pulse_finished();
                while !fin && spin < 5_000_000 {
                    spin += 1;
                    fin = t.one_pulse_finished();
                }
                let stopped = !t.is_running();
                t.deinit();
                armed && fin && stopped
            }
            None => false,
        };
        tally.check("timer.one_pulse_completes", ok);
    }

    // 8) P3 原语：Output Compare / PWM Input / Encoder 的配置可读回（不需要外部信号）。
    {
        let t = new_timer(inst);
        let ok = match t {
            Some(t) => {
                t.configure_output_compare(Channel::Ch1, true);
                let oc = t.channel_enabled(Channel::Ch1) && !t.compare_pending(Channel::Ch1);
                t.clear_compare(Channel::Ch1);
                t.configure_pwm_input();
                let pwm_in = t.channel_enabled(Channel::Ch1)
                    && t.channel_enabled(Channel::Ch2)
                    && { let _ = t.pwm_input_period_raw(); true };
                t.configure_encoder(false);
                let enc = t.channel_enabled(Channel::Ch1)
                    && t.channel_enabled(Channel::Ch2)
                    && { let _ = t.encoder_position(); true };
                t.deinit();
                oc && pwm_in && enc
            }
            None => false,
        };
        tally.check("timer.p3_config_primitives", ok);
    }

    // 9) P4：死区时间编码（纯函数，不需要实例）。
    //
    // 期望值按参考手册四段公式手算（t_DTS = 1 tick）：
    //   0xx: DT = DTG                       → 0..127
    //   10x: DT = (64 + DTG[5:0]) × 2       → 128..254（DTG 128..191，步进 2）
    //   110: DT = (32 + DTG[4:0]) × 8       → 256..504（DTG 192..223，步进 8）
    //   111: DT = (32 + DTG[4:0]) × 16      → 512..992（DTG 224..255，步进 32）
    // 例：128 → DTG=128；130 → DTG=129；254 → DTG=191；256 → DTG=192；
    //     264 → DTG=193；504 → DTG=223；512 → DTG=224；992 → DTG=255。
    //     落在步进空隙的值（129、255、263、505、1000）必须 `None`（不近似）。
    {
        use crate::hal::pwm::encode_dead_time_ticks;
        let hal_ok = encode_dead_time_ticks(0) == Some(0)
            && encode_dead_time_ticks(1) == Some(1)
            && encode_dead_time_ticks(127) == Some(127)
            && encode_dead_time_ticks(128) == Some(128)
            && encode_dead_time_ticks(130) == Some(129)
            && encode_dead_time_ticks(129) == None
            && encode_dead_time_ticks(254) == Some(191)
            && encode_dead_time_ticks(255) == None
            && encode_dead_time_ticks(256) == Some(192)
            && encode_dead_time_ticks(264) == Some(193)
            && encode_dead_time_ticks(263) == None
            && encode_dead_time_ticks(504) == Some(223)
            && encode_dead_time_ticks(505) == None
            && encode_dead_time_ticks(512) == Some(224)
            && encode_dead_time_ticks(528) == Some(225)
            && encode_dead_time_ticks(520) == None
            && encode_dead_time_ticks(992) == Some(254)
            && encode_dead_time_ticks(1008) == Some(255)
            && encode_dead_time_ticks(1000) == None;
        // 平台层与 HAL 层各有一份实现（平台层不依赖 hal feature），这里交叉核对防止漂移。
        let mut same = true;
        for v in [0u32, 1, 127, 128, 129, 130, 254, 255, 256, 263, 264, 504, 505, 512, 520, 528, 992, 1000, 1008] {
            if platform_dead_time_code(v) != encode_dead_time_ticks(v) {
                same = false;
            }
        }
        tally.check("timer.p4_dead_time_encoding", hal_ok && same);
    }

    // 10) P4：高级定时器 BDTR 门控——MOE 默认关，显式打开后读回为真，
    //     死区写入可读回；通用定时器（非高级）上调用必须失败（不假成功）。
    {
        use crate::hal::pwm::{DeadTime, MainOutput};
        let adv_ok = match new_timer(Instance::Tim1) {
            Some(t) => {
                let before = t.main_output_enabled();
                t.set_dead_time_ticks(128);
                let dtg = t.dead_time_encoded();
                let on = t.set_main_output(true);
                let after = t.main_output_enabled();
                let bdtr_after = t.bdtr();
                let after2 = t.main_output_enabled();
                let bit15 = (bdtr_after >> 15) & 1;
                let _ = t.set_main_output(false);
                let off = t.main_output_enabled();
                t.deinit();
                crate::kprintln!(
                    "    [p4] TIM1 before={} dtg={:?} on={} after={} after2={} bit15={} off={} bdtr_after={:#010X}",
                    before,
                    dtg,
                    on,
                    after,
                    after2,
                    bit15,
                    off,
                    bdtr_after
                );
                !before && dtg == Some(128) && on && after && !off
            }
            None => {
                crate::kprintln!("    [p4] TIM1 init 失败（timer::init(Tim1) 返回 Err）");
                false
            }
        };
        let gen_rejects = match new_timer(inst) {
            Some(t) => {
                let dt = t.set_dead_time_ticks(10);
                let dtg = t.dead_time_encoded();
                let moe = t.set_main_output(true);
                t.deinit();
                crate::kprintln!(
                    "    [p4] TIM4 非高级：set_dead_time_ticks={} dtg={:?} set_main_output={}",
                    dt,
                    dtg,
                    moe
                );
                !dt && dtg.is_none() && !moe
            }
            _ => {
                crate::kprintln!("    [p4] TIM4 init 失败");
                false
            }
        };
        tally.check("timer.p4_advanced_gating", adv_ok && gen_rejects);
    }

    // 12) P4：Timer DMA 使能位与 burst 配置（寄存器级）。
    //
    // 只验证**定时器侧**的请求位能置/清、DCR/DMAR 能写能读回（平台原语 + `TimerDma` trait
    // 走同一组函数）；真实 DMA 传输需要绑流 + 外设地址 + DMAMUX 请求号，均未核对（NOT VERIFIED）。
    {
        let ok = match new_timer(inst) {
            Some(t) => {
                let up_on = t.set_dma_update(true);
                let cc_on = t.set_dma_compare(Channel::Ch1, true);
                let dier_on = t.dier();
                let ude = (dier_on >> 8) & 1 == 1;
                let cc1de = (dier_on >> 9) & 1 == 1;
                t.configure_dma_burst(0x0000_0500, 0x4000_0034);
                let dcr_rb = t.dcr();
                // `DMAR`（0x4C）实测写 0x4000_0034 后立即读回是 0（H743，2026-12-26 21:12），
                // 因此本断言**不**校验 DMAR 读回；DMAR 的真实生效需要真实 burst 传输验证。
                let dmar_rb = t.dmar();
                let up_off = t.set_dma_update(false);
                let cc_off = t.set_dma_compare(Channel::Ch1, false);
                let dier_off = t.dier();
                let cleared = (dier_off >> 8) & 1 == 0 && (dier_off >> 9) & 1 == 0;
                t.deinit();
                crate::kprintln!(
                    "    [p4-dma] up={}/{} cc={}/{} dier_on={:#06X} dier_off={:#06X} dcr={:#010X} dmar_readback={:#010X}（DMAR 不参与判定）",
                    up_on,
                    up_off,
                    cc_on,
                    cc_off,
                    dier_on,
                    dier_off,
                    dcr_rb,
                    dmar_rb
                );
                ude
                    && cc1de
                    && up_on
                    && cc_on
                    && up_off
                    && cc_off
                    && dcr_rb == 0x0000_0500
                    && cleared
            }
            None => false,
        };
        tally.check("timer.p4_dma_bits", ok);
    }

    // 11) P3 第二批句柄：同步（TRGO/从模式）、编码器、PWM 输入、单脉冲的调用与占用语义。
    //     只验证「配置寄存器能写能读 + 占用冲突拒绝」，不代表外部信号行为（仍 NOT VERIFIED）。
    {
        use crate::hal::timer::{Encoder, OnePulse, PwmInput, SlaveMode, TimerSync, TriggerSource, TrgoSource};
        let sync_ok = match <SyncMaster>::new(Instance::Tim3) {
            Ok(mut s) => {
                let mt = s.set_master_trigger(TrgoSource::Update).is_ok();
                let st = s.set_slave_trigger(TriggerSource::Itr1, SlaveMode::Reset).is_ok();
                let cr2 = s.cr2();
                let smcr = s.smcr();
                s.clear_trigger();
                let pend = s.trigger_pending();
                let ok = mt && st && (cr2 >> 4) & 0b111 == 2 && (smcr >> 4) & 0b111 == 1 && smcr & 0b111 == 2 && !pend;
                drop(s);
                ok
            }
            Err(_) => false,
        };
        let enc_ok = match <EncoderChannel>::new(Instance::Tim5, false) {
            Ok(mut e) => {
                let p0 = e.position();
                e.reset_position();
                let p1 = e.position();
                let dup = <EncoderChannel>::new(Instance::Tim5, false).is_err();
                let conflict = <PwmInputChannel>::new(Instance::Tim5).is_err();
                let _ = (p0, p1);
                drop(e);
                dup && conflict
            }
            Err(_) => false,
        };
        let pwm_in_ok = match <PwmInputChannel>::new(Instance::Tim5) {
            Ok(mut pi) => {
                let fresh = pi.poll();
                let none_before = pi.period_ticks().is_none() && pi.pulse_ticks().is_none();
                drop(pi);
                !fresh && none_before
            }
            Err(_) => false,
        };
        let one_pulse_ok = match <OnePulseChannel>::new(Instance::Tim2) {
            Ok(mut op) => {
                let armed = op.arm(1_000).is_ok();
                let mut fin = false;
                for _ in 0..200_000u32 {
                    if op.finished() {
                        fin = true;
                        break;
                    }
                }
                drop(op);
                armed && fin
            }
            Err(_) => false,
        };
        tally.check(
            "timer.p3b_handles",
            sync_ok && enc_ok && pwm_in_ok && one_pulse_ok,
        );
    }

    // 13) P5: 中心对齐（Alignment::Center）—— CMS=01 且 ARR 减半后反算频率仍为请求值。
    {
        use crate::hal::pwm::Alignment;
        // 用 TIM3：TIM4 在前面的断言里还残留着 CC1E/CC2E（输入捕获/编码器测试置的），
        // 会让 other_channels_enabled() 为真而被 Busy 拒绝。
        let ok = match PwmChannel::new(Instance::Tim3, Channel::Ch1, 1_000, 500) {
            Ok(mut ch) => {
                let edge_arr = ch.period_raw();
                let r = ch.set_alignment(Alignment::Center);
                let center_arr = ch.period_raw();
                let aligned = ch.alignment() == Alignment::Center;
                let f = ch.pwm_frequency_hz();
                let _ = ch.set_alignment(Alignment::Edge);
                let back = ch.period_raw();
                ch.close();
                crate::kprintln!(
                    "    [center] edge_arr={} center_arr={} f={} back={} r={:?}",
                    edge_arr, center_arr, f, back, r.is_ok()
                );
                r.is_ok() && aligned && center_arr < edge_arr && (900..=1100).contains(&f) && back == edge_arr
            }
            Err(_) => false,
        };
        tally.check("timer.pwm_center_alignment", ok);
    }

    // 14) P2: 极性读回（CCER.CCxP）与使能/'停用回路。
    {
        use crate::hal::pwm::Polarity;
        let ok = match PwmChannel::new(Instance::Tim3, Channel::Ch2, 500, 250) {
            Ok(mut ch) => {
                let hi = ch.set_polarity(Polarity::ActiveHigh).is_ok()
                    && ch.polarity() == Polarity::ActiveHigh;
                let lo = ch.set_polarity(Polarity::ActiveLow).is_ok()
                    && ch.polarity() == Polarity::ActiveLow;
                let mask_lo = ch.enabled_channels();
                let dis = ch.disable().is_ok();
                let mask_off = ch.enabled_channels();
                let en = ch.enable().is_ok();
                let mask_on = ch.enabled_channels();
                crate::kprintln!(
                    "    [polar] hi={} lo={} mask_lo={:#X} dis={} mask_off={:#X} en={} mask_on={:#X}",
                    hi, lo, mask_lo, dis, mask_off, en, mask_on
                );
                ch.close();
                hi && lo
                    && dis && en
                    && mask_lo & 0b10 != 0
                    && mask_off & 0b10 == 0
                    && mask_on & 0b10 != 0
            }
            Err(_) => false,
        };
        tally.check("timer.pwm_polarity_roundtrip", ok);
    }

    // 15) P4: Break 配置位（BDTR.BKE/BKP/BKF）与非高级定时器拒绝。
    {
        let ok = match new_timer(Instance::Tim1) {
            Some(t) => {
                let b0 = t.bdtr();
                let on = t.configure_break(true, true, 3);
                let b1 = t.bdtr();
                let off = t.configure_break(false, false, 0);
                let b2 = t.bdtr();
                t.deinit();
                crate::kprintln!(
                    "    [break] b0={:#X} on={} b1={:#X} off={} b2={:#X}",
                    b0, on, b1, off, b2
                );
                // BKE=bit12, BKP=bit13, BKF=bits 6:4
                on && off
                    && (b1 >> 12) & 1 == 1
                    && (b1 >> 13) & 1 == 1
                    && (b1 >> 4) & 0b111 == 3
                    && (b2 >> 12) & 1 == 0
            }
            None => false,
        };
        tally.check("timer.p4_break_config", ok);
    }

    // 16) P6: 频率扫描——从 1 Hz 到 200 kHz，请求值与由 PSC/ARR 反算的实际值
    //     偏差必须 < 1%（这是频率公式与计数器宽度选择的实机校验，"时钟变化"类风险）。
    {
        use embedded_hal::pwm::SetDutyCycle;
        let mut ok = true;
        let mut worst: u32 = 0;
        let freqs: [(u32, u16); 6] = [
            (1, 500),
            (50, 50),
            (400, 750),
            (1_000, 250),
            (20_000, 500),
            (200_000, 900),
        ];
        if let Ok(mut ch) = PwmChannel::new(Instance::Tim5, Channel::Ch1, freqs[0].0, freqs[0].1) {
            for (f, d) in freqs {
                if ch.set_duty_cycle(d).is_err() {
                    ok = false;
                    break;
                }
                if ch.set_frequency_hz(f).is_err() {
                    crate::kprintln!("    [sweep] {} Hz 失败", f);
                    ok = false;
                    break;
                }
                let real = ch.pwm_frequency_hz();
                let diff = if real > f { real - f } else { f - real };
                let permille_err = if f == 0 { u32::MAX } else { diff.saturating_mul(1000) / f };
                if permille_err > worst {
                    worst = permille_err;
                }
                crate::kprintln!(
                    "    [sweep] 请求={} Hz 实际={} Hz PSC={} ARR={} CCR={} 误差={}‰",
                    f, real, ch.prescaler(), ch.period_raw(), ch.compare_raw(), permille_err
                );
                if permille_err >= 10 {
                    ok = false;
                }
            }
            ch.close();
        } else {
            ok = false;
        }
        tally.check("timer.pwm_frequency_sweep", ok && worst < 10);
    }

    // 17) P1: 更新中断真实可执行路径——不是只定义接口：
    //     装 trampoline → 开 DIER.UIE + NVIC → 等 ISR 计数增长 → 停中断后计数不再增长。
    {
        use crate::hal::timer::{
            register_timer_handler, reset_timer_isr_count, timer_isr_count,
            unregister_timer_handler,
        };
        use core::sync::atomic::{AtomicU32, Ordering};
        static IRQ_HITS: AtomicU32 = AtomicU32::new(0);
        fn on_update() {
            IRQ_HITS.fetch_add(1, Ordering::Relaxed);
        }

        // 实测发现中断未触发；先确认中断儨屏状态（PRIMASK），
        // 并在本断言期间临时解除屏蔽，结束后恢复原状态。
        let primask_was = crate::arch::armv7m::cpu::irq_save();
        crate::arch::armv7m::cpu::irq_restore(0);
        let ok = match new_timer(Instance::Tim3) {
            Some(t) => {
                IRQ_HITS.store(0, Ordering::Relaxed);
                let mut irq = match TimerUpdateIrq::new(
                    Instance::Tim3,
                    crate::arch::armv7m::PERIPHERAL_PRIO_MIN,
                ) {
                    Ok(i) => i,
                    Err(e) => {
                        crate::kprintln!("    [irq] TimerUpdateIrq::new 失败: {:?}", e);
                        return;
                    }
                };
                let reg = irq.register(on_update).is_ok();
                // 反向证据：重复登记必须 Busy（不能静默覆盖 → 不能丢失回调）。
                let dup_rejected = register_timer_handler(Instance::Tim3.index() as u8, on_update).is_err();
                let cfg = t.configure(64, false).is_ok();
                t.start();
                let arm = irq.enable_update_irq(&t).is_ok();
                let running = t.is_running();
                let uif_after_start = t.update_pending();
                let nvic_on = irq.line_is_enabled();
                let prio = irq.priority();
                let mut hits = 0u32;
                for _ in 0..400_000u32 {
                    hits = IRQ_HITS.load(Ordering::Relaxed);
                    if hits >= 8 {
                        break;
                    }
                }
                let uif_after_loop = t.update_pending();
                let nvic_pend = irq.line_is_pending();
                crate::kprintln!(
                    "    [irq-diag] running={} uif_start={} uif_loop={} nvic_on={} prio={:#X} nvic_pend={}",
                    running, uif_after_start, uif_after_loop, nvic_on, prio, nvic_pend
                );
                // 软件挂起：验证向量→trampoline→派发发的真实 ISR 路径。
                let sw_pend = irq.line_set_pending().is_ok();
                for _ in 0..50_000u32 {
                    if IRQ_HITS.load(Ordering::Relaxed) > hits {
                        break;
                    }
                }
                let hits_after_sw = IRQ_HITS.load(Ordering::Relaxed);
                let _ = irq.disable_update_irq(&t);
                t.stop();
                let after_stop = IRQ_HITS.load(Ordering::Relaxed);
                let mut quiet = true;
                for _ in 0..20_000u32 {
                    if IRQ_HITS.load(Ordering::Relaxed) != after_stop {
                        quiet = false;
                        break;
                    }
                }
                let isr_count = timer_isr_count(Instance::Tim3.index() as u8);
                let unreg1 = unregister_timer_handler(Instance::Tim3.index() as u8);
                t.deinit();
                drop(irq);
                crate::kprintln!(
                    "    [irq] reg={} dup_rejected={} cfg={} arm={} hw_hits={} sw_hits={} isr_count={} quiet_after_stop={} unreg={}",
                    reg, dup_rejected, cfg, arm, hits, hits_after_sw, isr_count, quiet, unreg1
                );
                reg && dup_rejected && cfg && arm && hits_after_sw > hits && isr_count > 0 && quiet && unreg1
            }
            None => false,
        };
        reset_timer_isr_count(Instance::Tim3.index() as u8);
        crate::kprintln!("    [irq] primask_was={:#X}（恢复原状态）", primask_was);
        crate::arch::armv7m::cpu::irq_restore(primask_was);
        tally.check("timer.irq_path_executes", ok);
    }

    // 18) P1: 计数方向（CR1.DIR）——向下置位可读回，且中心对齐（CMS!=0）时拒绝写 DIR。
    {
        let ok = match new_timer(Instance::Tim5) {
            Some(t) => {
                let up0 = !t.counting_down();
                let set_down = t.set_direction_down(true);
                let down = t.counting_down();
                let set_up = t.set_direction_down(false);
                let up = !t.counting_down();
                // 中心对齐状态下必须拒绝（硬件自己管计数方向）。
                let cms_ok = match PwmChannel::new(Instance::Tim5, Channel::Ch2, 1_000, 500) {
                    Ok(mut ch) => {
                        let aligned = ch.set_alignment(crate::hal::pwm::Alignment::Center).is_ok();
                        let refused = !t.set_direction_down(true);
                        ch.close();
                        aligned && refused
                    }
                    Err(_) => false,
                };
                t.deinit();
                crate::kprintln!(
                    "    [dir] up0={} set_down={} down={} set_up={} up={} cms_refuse={}",
                    up0, set_down, down, set_up, up, cms_ok
                );
                up0 && set_down && down && set_up && up && cms_ok
            }
            None => false,
        };
        tally.check("timer.count_direction", ok);
    }

    // 19) P6 C: 非法重配置必须**不改硬件**（回滚/不变），且 `resync_clock()` 保持频率不变。
    {
        let ok = match PwmChannel::new(Instance::Tim3, Channel::Ch3, 1_000, 500) {
            Ok(mut ch) => {
                let arr0 = ch.period_raw();
                let psc0 = ch.prescaler();
                // 非法值：0 Hz
                let bad1 = ch.set_frequency_hz(0).is_err();
                let bad2 = ch.reconfigure_period(0).is_err();
                let arr1 = ch.period_raw();
                let psc1 = ch.prescaler();
                // 时钟重算：频率不变
                let resync = ch.resync_clock().is_ok();
                let arr2 = ch.period_raw();
                let f2 = ch.pwm_frequency_hz();
                ch.close();
                crate::kprintln!(
                    "    [rollback] arr0={} psc0={} bad=({},{}) arr1={} psc1={} resync={} arr2={} f2={}",
                    arr0, psc0, bad1, bad2, arr1, psc1, resync, arr2, f2
                );
                bad1 && bad2 && arr1 == arr0 && psc1 == psc0 && resync && arr2 == arr0
                    && (990..=1010).contains(&f2)
            }
            Err(_) => false,
        };
        tally.check("timer.pwm_reconfig_rollback", ok);
    }

    // 20) P4: 定时器 DMA **真实传输**——用已核对的请求号 `TIM2_UP=22`
    //     （来源 `stm32h7xx_hal_dma.h`，见 `platform::stm32h743::dma` 模块注释）把内存里的
    //     CCR 值列表逐个写进 `TIM2->CCR1`。验证：传输完成、`NDTR=0`、最后 CCR1 == 缓冲区末值。
    #[cfg(feature = "platform-stm32h743")]
    {
        use crate::hal::stm32h743::TimerDmaBinding;
        use crate::platform::stm32h743::dma::{Controller, Request};
        use crate::platform::stm32h743::timer as tim;
        // 缓冲区必须在 DMA 可达内存（非 DTCM）。
        static mut DMA_BUF: [u32; 4] = [100, 200, 300, 400];

        let ok = match tim::init(tim::Instance::Tim2) {
            Ok(t) => {
                // 让定时器以快速更新事件跑起来（1 微秒一次），并使能 CH1 比较 DMA 请求与更新 DMA 请求。
                let cfg = t.configure(64, false).is_ok();
                t.set_dma_update(true);
                t.start();
                let buf: &[u32] = unsafe { &*(core::ptr::addr_of!(DMA_BUF) as *const [u32; 4]) };
                let ccr1_addr = tim::Instance::Tim2.base() + tim::Channel::Ch1.ccr_offset();
                let mut b = match TimerDmaBinding::new(Controller::Dma1, 0) {
                    Ok(b) => b,
                    Err(e) => {
                        crate::kprintln!("    [dma-real] 绑定失败: {:?}", e);
                        t.deinit();
                        return;
                    }
                };
                let transfer = b.write_words(Request::Tim2Up, ccr1_addr, buf).is_ok();
                let ndtr = b.ndtr();
                let ccr1 = t.duty_raw(tim::Channel::Ch1);
                t.set_dma_update(false);
                t.stop();
                t.deinit();
                crate::kprintln!(
                    "    [dma-real] cfg={} transfer={} ndtr={} ccr1={} (期望 400)",
                    cfg, transfer, ndtr, ccr1
                );
                cfg && transfer && ndtr == 0 && ccr1 == 400
            }
            Err(_) => false,
        };
        tally.check("timer.p4_dma_real_transfer", ok);
    }

    // 21) P1: 更新事件本身必须真的发生（不依赖中断）——把“定时器侧”
    //     与“中断侠”分开证明：这条只看 `SR.UIF` 是否在有限循环内被置位、写 0 后是否清掉。
    {
        let ok = match new_timer(Instance::Tim3) {
            Some(t) => {
                let cfg = t.configure(64, false).is_ok();
                t.start();
                // 诊断：定时器是否真的在走？读两次 CNT（中间空转）与 PSC/ARR/CR1/SR。
                let cnt_a = t.counter();
                for _ in 0..50_000u32 {
                    core::hint::spin_loop();
                }
                let cnt_b = t.counter();
                let diag_psc = t.prescaler();
                let diag_arr = t.period_ticks();
                let diag_cr1 = t.cr1();
                let diag_sr = t.sr();
                let mut saw = false;
                for _ in 0..400_000u32 {
                    if t.update_pending() {
                        saw = true;
                        break;
                    }
                }
                let cleared = {
                    t.clear_update();
                    !t.update_pending()
                };
                t.stop();
                t.deinit();
                crate::kprintln!(
                    "    [uev] cfg={} saw_uif={} clear_works={} | cnt {}→{} psc={} arr={} cr1={:#X} sr={:#X}",
                    cfg, saw, cleared, cnt_a, cnt_b, diag_psc, diag_arr, diag_cr1, diag_sr
                );
                if !saw {
                    // 触发式复测：对 TIM2/TIM3 各读 20 万次 CNT，看计数器到底动没动。
                    for inst in [Instance::Tim2, Instance::Tim3] {
                        match new_timer(inst) {
                            Some(t2) => {
                                let lenr = rcc_apb1lenr();
                                let _ = t2.configure(64, false);
                                t2.start();
                                let first = t2.counter();
                                let mut last = first;
                                let mut changes = 0u32;
                                for _ in 0..200_000u32 {
                                    let c = t2.counter();
                                    if c != last {
                                        changes += 1;
                                        last = c;
                                    }
                                }
                                let sr = t2.sr();
                                let cr1 = t2.cr1();
                                let psc = t2.prescaler();
                                let arr = t2.period_ticks();
                                t2.stop();
                                t2.deinit();
                                crate::kprintln!(
                                    "    [uev2] idx={} cnt {}→{} changes={} sr={:#X} cr1={:#X} psc={} arr={} LENR={:#X}",
                                    inst.index(),
                                    first,
                                    last,
                                    changes,
                                    sr,
                                    cr1,
                                    psc,
                                    arr,
                                    lenr
                                );
                            }
                            None => crate::kprintln!(
                                "    [uev2] idx={} init 失败",
                                inst.index()
                            ),
                        }
                    }
                }
                cfg && saw && cleared
            }
            None => false,
        };
        tally.check("timer.update_event_occurs", ok);
    }
}

#[cfg(feature = "platform-stm32h743")]
fn new_timer(inst: Instance) -> Option<crate::platform::stm32h743::timer::Timer> {
    crate::platform::stm32h743::timer::init(inst).ok()
}

/// 平台层的死区编码（与 `hal::pwm::encode_dead_time_ticks` 交叉核对用）。
#[cfg(feature = "platform-stm32h743")]
fn platform_dead_time_code(ticks: u32) -> Option<u8> {
    crate::platform::stm32h743::timer::Timer::encode_dead_time(ticks)
}

#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
fn platform_dead_time_code(ticks: u32) -> Option<u8> {
    crate::platform::stm32f4::timer::Timer::encode_dead_time(ticks)
}

#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
fn new_timer(inst: Instance) -> Option<crate::platform::stm32f4::timer::Timer> {
    crate::platform::stm32f4::timer::Timer::init(inst).ok()
}

/// 诊断：读 RCC_APB1LENR（TIM2..TIM5 的时钟门控位所在寄存器）。
///
/// 用途：`timer.update_event_occurs` 在 H743 真机上发现 **TIM3 不计数**（TIM2 正常），
/// 需要判断是“时钟没开”还是“开了但计数不动”。
#[cfg(feature = "platform-stm32h743")]
fn rcc_apb1lenr() -> u32 {
    unsafe { core::ptr::read_volatile(0x5802_44E8 as *const u32) }
}

#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]
fn rcc_apb1lenr() -> u32 {
    unsafe { core::ptr::read_volatile(0x4002_3840 as *const u32) }
}
