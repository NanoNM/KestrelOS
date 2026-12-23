//! # 设备状态与健康度（M3-4-C，C5；**Driver 层**，芯片无关）
//!
//! # 为什么在 Driver 层而不是 HAL
//!
//! "设备"是 Driver 层的概念（HAL 只知道总线与事务，不知道器件）；因此设备状态机放在
//! `drivers/`。本模块只依赖 `core`，不出现 `platform::*`、寄存器、引脚、芯片名
//! （`run.sh --check` 的 `drivers/` 纯度检查覆盖它）。
//!
//! # 语义（最小、不含策略）
//!
//! - [`DeviceState`] 只有三个粗粒度状态：`Uninitialized` → `Ready` ⇄ `Faulted`；
//! - [`DeviceHealth`] 只记"成功次数 / 失败次数 / 当前状态"，**不做**自动重试、自动恢复、
//!   上报、统计窗口。重试/恢复策略属于驱动（显式 `recover()`）与调用方（应用任务）。
//! - 驱动的每个返回 `Result` 的硬件访问：成功调 [`DeviceHealth::note_ok`]，失败先
//!   [`DeviceHealth::note_err`] 再把错误**原样返回**（不得吞错，见 `driver-design.md` §4.3）。
//!
//! # 用法（驱动句柄内嵌）
//!
//! ```ignore
//! pub struct SomeDevice<D> { dev: D, health: DeviceHealth }
//!
//! pub fn read_raw(&mut self) -> Result<u16, D::Error> {
//!     match self.dev.read_register(0x3B) {
//!         Ok(v) => { self.health.note_ok(); Ok(v) }
//!         Err(e) => { self.health.note_err(); Err(e) }
//!     }
//! }
//! ```
//!
//! # 边界（如实）
//!
//! - 本模块不定义"设备 trait"、不提供设备注册表、不持有任何句柄/引用（M3-4-B 设计 §4.1：
//!   设备句柄 = 驱动自己的泛型 struct）。
//! - 计数是"自构造起"的累计值（`wrapping_add`，不溢出 panic）；不做清零窗口，诊断用。
//! - 单核：健康度由持有设备句柄的那个任务独占更新（句柄 `!Copy`），不需要原子/锁。

/// 设备生命周期状态（粗粒度，无中间态）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceState {
    /// 已构造但**没有**成功初始化过（或刚被 [`DeviceHealth::reset`] 重置）。
    Uninitialized,
    /// 最近一次硬件访问/初始化成功。
    Ready,
    /// 最近一次硬件访问失败（调用方决定：调用驱动的 `recover()`、换设备、停机）。
    Faulted,
}

impl DeviceState {
    /// 是否处于正常可用态（`Ready`）。
    pub fn is_ready(self) -> bool {
        matches!(self, DeviceState::Ready)
    }
    /// 是否处于故障态（`Faulted`）。
    pub fn is_faulted(self) -> bool {
        matches!(self, DeviceState::Faulted)
    }
}

/// 设备健康度：状态 + 累计成功/失败次数（驱动句柄内嵌，只读暴露给应用）。
#[derive(Debug, Clone, Copy)]
pub struct DeviceHealth {
    state: DeviceState,
    ok: u32,
    err: u32,
}

impl DeviceHealth {
    /// 新建：`Uninitialized`、计数全 0（`const`，可用于驱动句柄的 `new`）。
    pub const fn new() -> Self {
        Self {
            state: DeviceState::Uninitialized,
            ok: 0,
            err: 0,
        }
    }

    /// 当前状态。
    pub fn state(&self) -> DeviceState {
        self.state
    }

    /// 累计成功次数。
    pub fn ok_count(&self) -> u32 {
        self.ok
    }

    /// 累计失败次数。
    pub fn err_count(&self) -> u32 {
        self.err
    }

    /// 一次硬件访问成功：成功计数 +1，状态 → `Ready`。
    pub fn note_ok(&mut self) {
        self.ok = self.ok.wrapping_add(1);
        self.state = DeviceState::Ready;
    }

    /// 一次硬件访问失败：失败计数 +1，状态 → `Faulted`（错误本身由调用方返回，不吞掉）。
    pub fn note_err(&mut self) {
        self.err = self.err.wrapping_add(1);
        self.state = DeviceState::Faulted;
    }

    /// 初始化/恢复成功（语义等同 `note_ok`，但用于表达"从 `Uninitialized`/`Faulted` 进入就绪"）。
    pub fn mark_ready(&mut self) {
        self.note_ok();
    }

    /// 重置回构造时的状态（`Uninitialized`、计数清零）——例如设备被重新打开时。
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

impl Default for DeviceHealth {
    fn default() -> Self {
        Self::new()
    }
}
