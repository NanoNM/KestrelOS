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
