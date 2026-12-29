//! STM32F4 HAL 的 P3 能力句柄（`CaptureChannel` / `CompareChannel`）。
//!
//! 2026-12-26 P3：把平台原语（`configure_input_capture`/`configure_output_compare`/
//! `capture_pending`/`clear_capture`/`compare_pending`/`clear_compare`）包装成实现
//! [`crate::hal::timer::InputCapture`] 与 [`crate::hal::timer::OutputCompare`] 的句柄。
//!
//! # 能力与限制（如实）
//!
//! - 句柄占用**实例（共享租约）**与该**通道（独占）**；与 PWM 通道共用同一套 `ChannelClaim`。
//! - 只有**轮询**接口（`poll()`），没有中断接线：`overflow_count` 恒为 0（更新事件未使能）。
//! - 边沿/滤波：只有上升/下降沿（`CCMR.CCxS=01`，`ICxF=0` 无滤波）。
//! - **未实机验证**：没有接外部信号，只有寄存器配置路径的证据。

use crate::hal::pin::{ChannelClaim, TimerInstanceLease};
use crate::hal::timer::{CaptureCounters, CompareMode, Edge, ErrorType, InputCapture, OutputCompare};
use crate::hal::HalError;
use crate::platform::stm32f4::timer::{self, Channel};

/// 输入捕获通道句柄（`!Copy`，占用实例 + 通道）。
pub struct CaptureChannel {
    timer: timer::Timer,
    inst: timer::Instance,
    channel: Channel,
    edge: Edge,
    _lease: TimerInstanceLease,
    _claim: ChannelClaim,
    counters: CaptureCounters,
}

impl CaptureChannel {
    /// 占用实例（共享）与该通道（独占），并把通道配成输入捕获（`edge` 边沿）。
    pub fn new(inst: timer::Instance, channel: Channel, edge: Edge) -> Result<Self, HalError> {
        let idx = inst.index() as u8;
        let lease = TimerInstanceLease::acquire(idx)?;
        let claim = ChannelClaim::claim(idx, super::pwm::channel_index(channel))?;
        let timer = if TimerInstanceLease::holders(idx) == 1 {
            timer::Timer::init(inst).map_err(|_| HalError::Config)?
        } else {
            timer::Timer::attach(inst)
        };
        timer.configure_input_capture(channel, edge == Edge::Rising);
        Ok(Self {
            timer,
            inst,
            channel,
            edge,
            _lease: lease,
            _claim: claim,
            counters: CaptureCounters::default(),
        })
    }

    /// 实例。
    pub fn instance(&self) -> timer::Instance {
        self.inst
    }

    /// 通道。
    pub fn channel(&self) -> Channel {
        self.channel
    }

    /// 边沿。
    pub fn edge(&self) -> Edge {
        self.edge
    }

    /// 轮询一次：有捕获标志则读 `CCRx`、清标志、计数 +1。
    pub fn poll(&mut self) -> Option<u32> {
        if !self.timer.capture_pending(self.channel) {
            return None;
        }
        let v = self.timer.capture_raw(self.channel);
        self.timer.clear_capture(self.channel);
        self.counters.note_capture(v);
        Some(v)
    }

    /// 读回该通道 `CCRx`（诊断）。
    pub fn capture_raw(&self) -> u32 {
        self.timer.capture_raw(self.channel)
    }
}

impl ErrorType for CaptureChannel {
    type Error = HalError;
}

impl InputCapture for CaptureChannel {
    fn last_capture(&self) -> Option<u32> {
        self.counters.last()
    }
    fn capture_count(&self) -> u32 {
        self.counters.capture_count()
    }
    fn overflow_count(&self) -> u32 {
        self.counters.overflow_count()
    }
    fn reset_stats(&mut self) {
        self.counters.reset();
        self.timer.clear_capture(self.channel);
    }
}

/// 输出比较通道句柄（`!Copy`，占用实例 + 通道）。
pub struct CompareChannel {
    timer: timer::Timer,
    inst: timer::Instance,
    channel: Channel,
    mode: CompareMode,
    _lease: TimerInstanceLease,
    _claim: ChannelClaim,
    captures: CaptureCounters,
}

impl CompareChannel {
    /// 占用实例（共享）与该通道（独占），并配成输出比较（`mode`）。
    pub fn new(
        inst: timer::Instance,
        channel: Channel,
        mode: CompareMode,
    ) -> Result<Self, HalError> {
        let idx = inst.index() as u8;
        let lease = TimerInstanceLease::acquire(idx)?;
        let claim = ChannelClaim::claim(idx, super::pwm::channel_index(channel))?;
        let timer = if TimerInstanceLease::holders(idx) == 1 {
            timer::Timer::init(inst).map_err(|_| HalError::Config)?
        } else {
            timer::Timer::attach(inst)
        };
        timer.configure_output_compare(channel, mode == CompareMode::ActiveOnMatch);
        Ok(Self {
            timer,
            inst,
            channel,
            mode,
            _lease: lease,
            _claim: claim,
            captures: CaptureCounters::default(),
        })
    }

    /// 实例。
    pub fn instance(&self) -> timer::Instance {
        self.inst
    }

    /// 通道。
    pub fn channel(&self) -> Channel {
        self.channel
    }

    /// 模式。
    pub fn mode(&self) -> CompareMode {
        self.mode
    }

    /// 轮询一次比较匹配事件（有标志则清标志并计数 +1）。
    pub fn poll(&mut self) -> bool {
        if !self.timer.compare_pending(self.channel) {
            return false;
        }
        self.timer.clear_compare(self.channel);
        self.captures.note_capture(self.timer.capture_raw(self.channel));
        true
    }
}

impl ErrorType for CompareChannel {
    type Error = HalError;
}

impl OutputCompare for CompareChannel {
    fn set_compare(&mut self, ccr: u32) {
        self.timer.set_duty_raw(self.channel, ccr);
    }
    fn compare(&self) -> u32 {
        self.timer.capture_raw(self.channel)
    }
    fn match_count(&self) -> u32 {
        self.captures.capture_count()
    }
}
