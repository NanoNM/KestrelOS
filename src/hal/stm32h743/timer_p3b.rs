//! STM32H743 HAL 的 P3 第二批句柄（`EncoderChannel` / `PwmInputChannel` /
//! `OnePulseChannel` / `SyncMaster`）。
//!
//! 2026-12-26 P3：把平台原语（`configure_encoder`/`encoder_position`/
//! `configure_pwm_input`/`pwm_input_period_raw`/`pwm_input_pulse_raw`/
//! `arm_one_pulse`/`one_pulse_finished`/`set_master_trgo`/`set_slave_sync`/
//! `trigger_pending`/`clear_trigger`）包装成实现 [`crate::hal::timer`] 里
//! `Encoder` / `PwmInput` / `OnePulse` / `TimerSync` 契约的句柄。
//!
//! # 能力与限制（如实）
//!
//! - 全部**只做寄存器配置与读回**，没有接外部信号：`NOT VERIFIED`（无波形/计数证据）。
//! - 编码器：只支持 `SMS=001`（编码器模式 1，只在 TI1 边沿计数；**不支持 4 倍频** `SMS=011`）。
//!   位置读 `CNT`，其环绕上限由 `init` 写入的 `ARR` 决定，**不是** 16/32 位满量程环绕。
//! - PWM 输入：用 `TIMx_CH1`（周期）与 `TIMx_CH2`（高电平）两路，需两脚接线。
//! - OnePulse：只停止计数并置 `UIF`，**不驱动引脚**（未把任何通道配成输出）。
//! - 同步：只写 `CR2.MMS` / `SMCR.TS|SMS`；`ITR0..ITR3` 与实例的对应关系**未按手册核对**，
//!   由调用方负责选对（本模块不做映射推断）。
//! - 这三类句柄**独占整个实例**（`PeripheralClaim::Timer`），不与 PWM 的共享租约混用；
//!   冲突统一返回 [`HalError::Busy`]。

use crate::hal::pin::{ChannelClaim, PeripheralClaim, PeripheralKind};
use crate::hal::timer::{
    Encoder, ErrorType, OnePulse, PwmInput, SlaveMode, TimerSync, TriggerSource, TrgoSource,
};
use crate::hal::HalError;
use crate::platform::stm32h743::timer::{self, Channel};

/// 占用「实例独占 + 指定通道集合」的公共辅助：失败时就地回滚（靠 Drop 自动释放）。
fn exclusive_pair(inst: timer::Instance) -> Result<(PeripheralClaim, ChannelClaim, ChannelClaim), HalError> {
    let idx = inst.index() as u8;
    let periph = PeripheralClaim::claim(PeripheralKind::Timer, idx).map_err(|_| HalError::Busy)?;
    let c1 = ChannelClaim::claim(idx, 0).map_err(|_| HalError::Busy)?;
    let c2 = ChannelClaim::claim(idx, 1).map_err(|_| HalError::Busy)?;
    Ok((periph, c1, c2))
}

/// 正交编码器句柄（占用实例独占 + 通道 1、2）。
pub struct EncoderChannel {
    timer: timer::Timer,
    inst: timer::Instance,
    invert: bool,
    _periph: PeripheralClaim,
    _claim: ChannelClaim,
    _claim2: ChannelClaim,
}

impl EncoderChannel {
    /// 占用实例（独占）与通道 1/2，并配成编码器模式 1。
    pub fn new(inst: timer::Instance, invert: bool) -> Result<Self, HalError> {
        let (periph, c1, c2) = exclusive_pair(inst)?;
        let timer = timer::init(inst).map_err(|_| HalError::Config)?;
        timer.configure_encoder(invert);
        Ok(Self {
            timer,
            inst,
            invert,
            _periph: periph,
            _claim: c1,
            _claim2: c2,
        })
    }

    /// 实例。
    pub fn instance(&self) -> timer::Instance {
        self.inst
    }

    /// 是否反相计数。
    pub fn inverted(&self) -> bool {
        self.invert
    }
}

impl ErrorType for EncoderChannel {
    type Error = HalError;
}

impl Encoder for EncoderChannel {
    fn position(&self) -> u32 {
        self.timer.encoder_position()
    }
    fn reset_position(&mut self) {
        self.timer.reset_counter();
    }
}

/// PWM 输入测量句柄（占用实例独占 + 通道 1、2）。
///
/// `period_ticks`/`pulse_ticks` 在**还没同时抓到周期与脉宽时返回 `None`**，
/// 避免把 `CCRx` 的复位初值（0）当成测量结果。
pub struct PwmInputChannel {
    timer: timer::Timer,
    inst: timer::Instance,
    _periph: PeripheralClaim,
    _claim: ChannelClaim,
    _claim2: ChannelClaim,
    saw_period: bool,
    saw_pulse: bool,
    period: u32,
    pulse: u32,
}

impl PwmInputChannel {
    /// 占用实例（独占）与通道 1/2，并配成 PWM 输入（复位模式）。
    pub fn new(inst: timer::Instance) -> Result<Self, HalError> {
        let (periph, c1, c2) = exclusive_pair(inst)?;
        let timer = timer::init(inst).map_err(|_| HalError::Config)?;
        timer.configure_pwm_input();
        Ok(Self {
            timer,
            inst,
            _periph: periph,
            _claim: c1,
            _claim2: c2,
            saw_period: false,
            saw_pulse: false,
            period: 0,
            pulse: 0,
        })
    }

    /// 实例。
    pub fn instance(&self) -> timer::Instance {
        self.inst
    }

    /// 轮询并刷新测量值；返回是否刷新到一对可用的（周期, 脉宽）。
    pub fn poll(&mut self) -> bool {
        let mut fresh = false;
        if self.timer.capture_pending(Channel::Ch1) {
            self.timer.clear_capture(Channel::Ch1);
            self.period = self.timer.pwm_input_period_raw();
            self.saw_period = true;
            fresh = true;
        }
        if self.timer.capture_pending(Channel::Ch2) {
            self.timer.clear_capture(Channel::Ch2);
            self.pulse = self.timer.pwm_input_pulse_raw();
            self.saw_pulse = true;
            fresh = true;
        }
        fresh && self.saw_period && self.saw_pulse
    }
}

impl ErrorType for PwmInputChannel {
    type Error = HalError;
}

impl PwmInput for PwmInputChannel {
    fn period_ticks(&self) -> Option<u32> {
        if self.saw_period && self.saw_pulse {
            Some(self.period)
        } else {
            None
        }
    }
    fn pulse_ticks(&self) -> Option<u32> {
        if self.saw_period && self.saw_pulse {
            Some(self.pulse)
        } else {
            None
        }
    }
}

/// 单脉冲句柄（占用实例独占 + 通道 1）。
///
/// 注意：**不驱动引脚**（没配 `CCMR` 输出模式与 `CCER.CCxE`）。用途是「按时基产生一次
/// 更新事件」；要引脚波形须配合 PWM 通道。
pub struct OnePulseChannel {
    timer: timer::Timer,
    inst: timer::Instance,
    _periph: PeripheralClaim,
    _claim: ChannelClaim,
}

impl OnePulseChannel {
    /// 占用实例（独占）与通道 1。
    pub fn new(inst: timer::Instance) -> Result<Self, HalError> {
        let idx = inst.index() as u8;
        let periph = PeripheralClaim::claim(PeripheralKind::Timer, idx).map_err(|_| HalError::Busy)?;
        let c1 = ChannelClaim::claim(idx, 0).map_err(|_| HalError::Busy)?;
        let timer = timer::init(inst).map_err(|_| HalError::Config)?;
        Ok(Self {
            timer,
            inst,
            _periph: periph,
            _claim: c1,
        })
    }

    /// 实例。
    pub fn instance(&self) -> timer::Instance {
        self.inst
    }
}

impl ErrorType for OnePulseChannel {
    type Error = HalError;
}

impl OnePulse for OnePulseChannel {
    fn arm(&mut self, ticks: u32) -> Result<(), HalError> {
        self.timer.arm_one_pulse(ticks).map_err(|_| HalError::Config)
    }
    fn finished(&self) -> bool {
        self.timer.one_pulse_finished()
    }
}

/// 同步控制句柄：对**已存在的**实例做共享租约挂接，用来配 TRGO / 从模式。
///
/// 它不改时基（`PSC`/`ARR`），因此可与 PWM 通道共存于同一实例。
pub struct SyncMaster {
    timer: timer::Timer,
    inst: timer::Instance,
    _lease: crate::hal::pin::TimerInstanceLease,
}

impl SyncMaster {
    /// 挂接一个实例（共享租约；本句柄是第一个持有者时先 `init`）。
    pub fn new(inst: timer::Instance) -> Result<Self, HalError> {
        let idx = inst.index() as u8;
        let lease = crate::hal::pin::TimerInstanceLease::acquire(idx)?;
        let timer = if crate::hal::pin::TimerInstanceLease::holders(idx) == 1 {
            timer::init(inst).map_err(|_| HalError::Config)?
        } else {
            timer::Timer::attach(inst)
        };
        Ok(Self {
            timer,
            inst,
            _lease: lease,
        })
    }


    /// `CR2` 读回（诊断）。
    pub fn cr2(&self) -> u32 {
        self.timer.cr2()
    }

    /// `SMCR` 读回（诊断）。
    pub fn smcr(&self) -> u32 {
        self.timer.smcr()
    }

    /// 实例。
    pub fn instance(&self) -> timer::Instance {
        self.inst
    }
}

impl ErrorType for SyncMaster {
    type Error = HalError;
}

impl TimerSync for SyncMaster {
    fn set_master_trigger(&mut self, src: TrgoSource) -> Result<(), HalError> {
        self.timer.set_master_trgo(src.mms());
        Ok(())
    }
    fn set_slave_trigger(
        &mut self,
        ts: TriggerSource,
        mode: SlaveMode,
    ) -> Result<(), HalError> {
        self.timer.set_slave_sync(ts.ts(), mode.sms());
        Ok(())
    }
    fn trigger_pending(&self) -> bool {
        self.timer.trigger_pending()
    }
    fn clear_trigger(&mut self) {
        self.timer.clear_trigger();
    }
}

// 2026-12-26 21:37 实机发现：这三个句柄的 Drop 只释放占用登记，没清 `CCER`，
// 于是同一实例后续再建 PWM 通道时 `other_channels_enabled()` 误判为真 → 改频率被 `Busy` 拒绝。
// 这里在 Drop 里调 `safe_stop()`（清全部 `CCxE`、停 `CEN`、高级定时器清 `MOE`）。
impl Drop for EncoderChannel {
    fn drop(&mut self) {
        self.timer.safe_stop();
    }
}

impl Drop for PwmInputChannel {
    fn drop(&mut self) {
        self.timer.safe_stop();
    }
}

impl Drop for OnePulseChannel {
    fn drop(&mut self) {
        self.timer.safe_stop();
    }
}

// 2026-12-27 实机发现（H743，`timer.update_event_occurs` FAILED）：`SyncMaster` 没有 Drop，
// `SMCR`（从模式）与 `CR2.MMS`（TRGO）留在硬件里。**从模式一旦不是 0，计数器就只按触发输入
// 走**——同一实例后来被 `new_timer()`/`init()` 拿去计时时 `CEN=1` 但 `CNT` 永远是 0、`UIF`
// 永远不置位（实测：TIM3 `cnt 0→0 changes=0 sr=0x0 cr1=0x5`，同刻 TIM2 `changes=35125`）。
// 因此 Drop 里把 SMCR 与 CR2 的 MMS 清回 0，再安全停一次。
impl Drop for SyncMaster {
    fn drop(&mut self) {
        // 顺序：先停计数（RM0433 要求 `CEN=1` 时不要改 `SMS`），再清从模式与 TRGO。
        self.timer.safe_stop();
        self.timer.set_slave_sync(0, 0);
        self.timer.set_master_trgo(0);
    }
}
