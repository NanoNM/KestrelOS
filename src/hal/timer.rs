//! M2-06：平台无关的**硬件定时器**抽象（HAL）。
//!
//! # 硬件 Timer 与系统 Tick 的区别（必须分清）
//!
//! | | 系统 tick（SysTick） | 内核软件定时器（`kernel::timer`） | 本模块的硬件 Timer |
//! | --- | --- | --- | --- |
//! | 谁拥有 | 架构端口；调度节拍 | 内核；由 tick 驱动 | 应用经 HAL 占用的 TIMx 实例 |
//! | 用途 | 调度/超时/延时 | 相对 tick 的到期记账（回调在守护任务） | 独立于调度的硬件计数与更新事件 |
//! | 分辨率 | 1 ms 节拍 | 1 tick | 1 µs（由平台按时钟读回换算） |
//! | 回调上下文 | — | 守护任务 | ISR（`fn()` handler；只做有界操作） |
//! | 生命周期 | 启动即存在 | `static`，`start/stop` | `claim/close`；占用实例与 IRQ，Drop 归还 |
//!
//! 三者互不替代：本模块**不**修改调度节拍、不接入内核时间管理；内核的 `time::ticks` 与
//! `kernel::timer::Timer` 行为不变。
//!
//! # 能力
//!
//! - 单次（one-shot）与周期（periodic）定时；`start_oneshot(ticks)` / `start_periodic(ticks)`；
//! - 更新中断由 [`Timer`] 实现自行计数（`fires()`）；可选用户回调（在 ISR 内执行，禁止阻塞）；
//! - 计数分辨率 `resolution_hz()`（平台实现为 1_000_000 → 1 tick = 1 µs）；`counter()` 读回当前计数。
//! - 为 PWM/Capture/Compare 预留：traits 只描述时基；通道/CCR 属于后续扩展（**当前未实现**）。

use super::HalError;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// 定时器错误类型。
pub trait ErrorType {
    /// 错误类型。
    type Error;
}

/// 平台无关的硬件定时器接口。
pub trait Timer: ErrorType {
    /// 计数分辨率（Hz）= 每秒多少个 `ticks`。STM32F4 实现为 `1_000_000`（1 µs / tick）。
    fn resolution_hz(&self) -> u32;

    /// 以单次模式启动：从 0 计到 `ticks` 后停止并产生更新事件（`fires()` +1）。
    /// `ticks == 0` 或超过实例上限 → `Err(Config)`。
    fn start_oneshot(&mut self, ticks: u32) -> Result<(), Self::Error>;

    /// 以周期模式启动：每 `ticks` 个计数产生一次更新事件并自动重装。
    fn start_periodic(&mut self, ticks: u32) -> Result<(), Self::Error>;

    /// 停止计数（保持配置）。
    fn stop(&mut self);

    /// 是否正在计数。
    fn is_running(&self) -> bool;

    /// 已发生的更新事件次数（中断使能时由 ISR 递增；诊断/自测用）。
    fn fires(&self) -> u32;

    /// 当前计数值（tick）。
    fn counter(&self) -> u32;
}

/// 便于错误类型统一的常量检查：`ticks` 为 0 一律视为 `HalError::Config`。
pub fn validate_ticks(ticks: u32) -> Result<(), HalError> {
    if ticks == 0 {
        Err(HalError::Config)
    } else {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// P3 能力接口（独立 trait，不塞进上面的 Timer；**当前尚无 HAL 句柄实现**，
// 只有平台原语：`platform::*::timer::{configure_input_capture, configure_output_compare,
// configure_pwm_input, configure_encoder}`。这些 trait 是给 P3 HAL 句柄与上层用的契约。
// ---------------------------------------------------------------------------

/// 两路输入的信号边沿（输入捕获/编码器/外触发用）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    /// 上升沿。
    Rising,
    /// 下降沿。
    Falling,
}

/// 输出比较模式（最小集合）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompareMode {
    /// 比较匹配时把输出置为有效电平（`OCxM=001`）。
    ActiveOnMatch,
    /// 比较匹配时翻转输出（`OCxM=011`）。
    Toggle,
}

/// 输入捕获：边沿捕获到 `CCRx`，可查询最新值与捕获计数。
pub trait InputCapture: ErrorType {
    /// 最近一次捕获的计数值（`None` = 还没捕获到）。
    fn last_capture(&self) -> Option<u32>;
    /// 捕获事件次数（ISR/轮询累计）。
    fn capture_count(&self) -> u32;
    /// 溢出（更新事件）次数。
    fn overflow_count(&self) -> u32;
    /// 清统计与标志。
    fn reset_stats(&mut self);
}

/// 输出比较。
pub trait OutputCompare: ErrorType {
    /// 设置比较值（`CCRx`）。
    fn set_compare(&mut self, ccr: u32);
    /// 读回比较值。
    fn compare(&self) -> u32;
    /// 比较匹配事件次数。
    fn match_count(&self) -> u32;
}

/// 正交编码器。
pub trait Encoder: ErrorType {
    /// 当前位置（`CNT`）。
    fn position(&self) -> u32;
    /// 清零位置。
    fn reset_position(&mut self);
}

/// PWM 输入测量（TI1 双通道 + 复位模式）。
pub trait PwmInput: ErrorType {
    /// 最近一次测到的周期（计数单位）。
    fn period_ticks(&self) -> Option<u32>;
    /// 最近一次测到的高电平宽度（计数单位）。
    fn pulse_ticks(&self) -> Option<u32>;
}

/// 主模式触发输出源（`CR2.MMS`，位 6:4）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrgoSource {
    /// `MMS=000`：复位。
    Reset,
    /// `MMS=001`：使能（CEN 上升沿）。
    Enable,
    /// `MMS=010`：更新事件。
    Update,
    /// `MMS=011`：比较脉冲。
    ComparePulse,
    /// `MMS=100`：OC1REF。
    CompareOc1Ref,
    /// `MMS=101`：OC2REF。
    CompareOc2Ref,
    /// `MMS=110`：OC3REF。
    CompareOc3Ref,
    /// `MMS=111`：OC4REF。
    CompareOc4Ref,
}

impl TrgoSource {
    /// 寄存器字段值（`CR2.MMS`）。
    pub const fn mms(self) -> u32 {
        match self {
            TrgoSource::Reset => 0,
            TrgoSource::Enable => 1,
            TrgoSource::Update => 2,
            TrgoSource::ComparePulse => 3,
            TrgoSource::CompareOc1Ref => 4,
            TrgoSource::CompareOc2Ref => 5,
            TrgoSource::CompareOc3Ref => 6,
            TrgoSource::CompareOc4Ref => 7,
        }
    }
}

/// 从模式触发输入源（`SMCR.TS`，位 6:4）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TriggerSource {
    /// 内部触发 0（`ITR0`）。
    Itr0,
    /// 内部触发 1（`ITR1`）。
    Itr1,
    /// 内部触发 2（`ITR2`）。
    Itr2,
    /// 内部触发 3（`ITR3`）。
    Itr3,
    /// `TI1F_ED`（TI1 边沿检测）。
    Ti1Edge,
    /// `TI1FP1`。
    Ti1Fp1,
    /// `TI2FP2`。
    Ti2Fp2,
}

impl TriggerSource {
    /// 寄存器字段值（`SMCR.TS`）。
    pub const fn ts(self) -> u32 {
        match self {
            TriggerSource::Itr0 => 0,
            TriggerSource::Itr1 => 1,
            TriggerSource::Itr2 => 2,
            TriggerSource::Itr3 => 3,
            TriggerSource::Ti1Edge => 4,
            TriggerSource::Ti1Fp1 => 5,
            TriggerSource::Ti2Fp2 => 6,
        }
    }
}

/// 从模式（`SMCR.SMS`，位 2:0）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlaveMode {
    /// `SMS=000`：关从模式。
    Disabled,
    /// `SMS=001`：编码器模式 1。
    Encoder1,
    /// `SMS=010`：复位模式。
    Reset,
    /// `SMS=011`：门控模式。
    Gated,
    /// `SMS=100`：触发模式。
    Trigger,
    /// `SMS=101`：外部时钟模式 1。
    ExternalClock,
}

impl SlaveMode {
    /// 寄存器字段值（`SMCR.SMS`）。
    pub const fn sms(self) -> u32 {
        match self {
            SlaveMode::Disabled => 0,
            SlaveMode::Encoder1 => 1,
            SlaveMode::Reset => 2,
            SlaveMode::Gated => 3,
            SlaveMode::Trigger => 4,
            SlaveMode::ExternalClock => 5,
        }
    }
}

/// Timer 同步（主模式触发输出 + 从模式触发输入）。独立小 trait，不并入其它契约。
pub trait TimerSync: ErrorType {
    /// 选主模式触发输出源（写 `CR2.MMS`）。
    fn set_master_trigger(&mut self, src: TrgoSource) -> Result<(), Self::Error>;
    /// 选从模式触发源与从模式（写 `SMCR`）。
    fn set_slave_trigger(
        &mut self,
        ts: TriggerSource,
        mode: SlaveMode,
    ) -> Result<(), Self::Error>;
    /// 触发标志 `SR.TIF` 是否置位。
    fn trigger_pending(&self) -> bool;
    /// 清触发标志 `SR.TIF`。
    fn clear_trigger(&mut self);
}

/// Timer DMA 请求绑定（更新事件 / 通道比较事件 / DMA burst）。
///
/// 只负责**使能定时器侧的 DMA 请求位**与 burst 配置；DMA 流（`Stream`）由调用方自己
/// 申请与配置。请求编号（DMAMUX/H7 或 CHSEL/F4）与「哪个流接哪个定时器」的映射
/// **不由本模块推断**——那需要按芯片手册逐表核对，本仓库目前只对 TIM2 有已核对的常量。
pub trait TimerDma: ErrorType {
    /// 使能/关闭「更新事件」DMA 请求（`DIER.UDE`）。
    fn set_update_dma(&mut self, enable: bool) -> Result<(), Self::Error>;
    /// 使能/关闭本通道的比较事件 DMA 请求（`DIER.CCxDE`）。
    fn set_compare_dma(&mut self, enable: bool) -> Result<(), Self::Error>;
    /// 配置 DMA burst（`DCR`/`DMAR`）；不做任何外设地址推断。
    fn configure_dma_burst(&mut self, dcr: u32, dmar: u32) -> Result<(), Self::Error>;
    /// `DIER` 读回（诊断）。
    fn dma_request_bits(&self) -> u32;
}

/// 单脉冲（One Pulse）：`OPM=1`，一次更新事件后自动停。
pub trait OnePulse: ErrorType {
    /// 配置并武装一次单脉冲（计数 `ticks` 后停止并产生更新事件）。
    fn arm(&mut self, ticks: u32) -> Result<(), Self::Error>;
    /// 是否已经完成（计数器已停且更新事件发生过）。
    fn finished(&self) -> bool;
}

/// 捕获/比较事件的**轮询计数**（无中断时的最小统计）。
#[derive(Clone, Copy, Default, Debug)]
pub struct CaptureCounters {
    last: Option<u32>,
    captures: u32,
    overflows: u32,
}

impl CaptureCounters {
    /// 记录一次捕获。
    pub fn note_capture(&mut self, value: u32) {
        self.last = Some(value);
        self.captures = self.captures.wrapping_add(1);
    }

    /// 记录一次溢出（轮询实现里未使用，保留给中断接线后的实现）。
    pub fn note_overflow(&mut self) {
        self.overflows = self.overflows.wrapping_add(1);
    }

    /// 最近一次捕获值。
    pub fn last(&self) -> Option<u32> {
        self.last
    }

    /// 捕获次数。
    pub fn capture_count(&self) -> u32 {
        self.captures
    }

    /// 溢出次数。
    pub fn overflow_count(&self) -> u32 {
        self.overflows
    }

    /// 清零统计。
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

// ---------------------------------------------------------------------
// 定时器中断派发表（P1：中断必须有**真实可执行**的处理路径）
//
// 平台中断向量里装的是实现层的固定 trampoline（每实例一个），
// trampoline 调 [`dispatch_timer_irq`]：清 `SR.UIF` → 累计计数 → 调登记的 handler。
// 登记表按实例索引（TIM1..TIM8 对应 0..7，与 `PeripheralKind::Timer` 同一编号）。
// ---------------------------------------------------------------------

/// 实例最大个数（TIM1..TIM8）。
pub const TIMER_IRQ_SLOTS: usize = 8;

static TIMER_ISR_COUNT: [AtomicU32; TIMER_IRQ_SLOTS] = [const { AtomicU32::new(0) }; TIMER_IRQ_SLOTS];
static TIMER_ISR_HANDLER: [AtomicUsize; TIMER_IRQ_SLOTS] = [const { AtomicUsize::new(0) }; TIMER_IRQ_SLOTS];

/// 为实例 `inst_idx` 登记一个中断回调（重复登记 → `Err(HalError::Busy)`）。
pub fn register_timer_handler(inst_idx: u8, handler: fn()) -> Result<(), HalError> {
    let i = inst_idx as usize;
    if i >= TIMER_IRQ_SLOTS {
        return Err(HalError::Config);
    }
    let h = handler as usize;
    if TIMER_ISR_HANDLER[i]
        .compare_exchange(0, h, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err(HalError::Busy);
    }
    Ok(())
}

/// 卸掉实例 `inst_idx` 的中断回调；返回是否真的卸了。
pub fn unregister_timer_handler(inst_idx: u8) -> bool {
    let i = inst_idx as usize;
    if i >= TIMER_IRQ_SLOTS {
        return false;
    }
    TIMER_ISR_HANDLER[i].swap(0, Ordering::AcqRel) != 0
}

/// 该实例是否已有回调。
pub fn timer_handler_registered(inst_idx: u8) -> bool {
    let i = inst_idx as usize;
    i < TIMER_IRQ_SLOTS && TIMER_ISR_HANDLER[i].load(Ordering::Acquire) != 0
}

/// 该实例的 ISR 进入次数（断言用：“中断真的跑了几次”）。
pub fn timer_isr_count(inst_idx: u8) -> u32 {
    let i = inst_idx as usize;
    if i >= TIMER_IRQ_SLOTS {
        return 0;
    }
    TIMER_ISR_COUNT[i].load(Ordering::Acquire)
}

/// 清零该实例的 ISR 计数。
pub fn reset_timer_isr_count(inst_idx: u8) {
    let i = inst_idx as usize;
    if i < TIMER_IRQ_SLOTS {
        TIMER_ISR_COUNT[i].store(0, Ordering::Release);
    }
}

/// 在 ISR 上下文调用：累计计数并调登记的 handler。
///
/// 清 `SR.UIF` 由 trampoline 负责（它拿得到具体实例的寄存器地址），
/// 这里只做派发，保证可以被多个平台复用。
pub fn dispatch_timer_irq(inst_idx: u8) {
    let i = inst_idx as usize;
    if i >= TIMER_IRQ_SLOTS {
        return;
    }
    TIMER_ISR_COUNT[i].fetch_add(1, Ordering::AcqRel);
    let raw = TIMER_ISR_HANDLER[i].load(Ordering::Acquire);
    if raw != 0 {
        // SAFETY: 只有 `register_timer_handler` 会写入非零值，且写入的是 `fn()` 指针。
        let h: fn() = unsafe { core::mem::transmute::<usize, fn()>(raw) };
        h();
    }
}
