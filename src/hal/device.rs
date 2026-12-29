//! M1-6：统一设备错误 / 健康状态与重初始化策略。
//!
//! # 为什么需要它
//!
//! 在它之前，各驱动各自为政：I2C 有 `recover()`、SPI 无超时恢复、DPS310 有 `Error` 状态。
//! 任务书 M1-6 要求「设备掉线检测与重初始化、统一设备错误/健康状态」。本模块提供**一个**
//! 可静态放置的健康状态机，任何驱动都往里报「成功 / 失败（统一用 [`HalError`]）」，
//! 由它给出「是否该重初始化」和统计。
//!
//! # 状态机
//!
//! ```text
//!            连续错误达到阈值
//!   Online ───────────────────▶ Degraded ──(继续错)──▶ Offline
//!     ▲                            │                       │
//!     └────────── 成功 ─────────────┴────── 成功 ─────────┘
//! ```
//!
//! - **Online**：最近一次操作成功（或还没有失败）。`should_recover() == false`。
//! - **Degraded**：出现连续错误但未到 `offline_threshold`；`should_recover() == true`
//!   （调用方可以试一次重初始化，失败继续算错）。
//! - **Offline**：连续错误 ≥ `offline_threshold`（默认 3）——判定「掉线」，
//!   `should_recover() == true`；此后只有一次**成功的重初始化**（[`note_recovered`]）
//!   才回到 Online。
//!
//! 另外单独统计 `timeouts`（[`HalError::Timeout`] 计数），因为超时通常意味着总线卡死 /
//! 设备失联，与协议错误要区分对待。
//!
//! # 约束
//!
//! - 静态内存、无堆、无锁（原子量累加），可在任务/ISR 上报；
//! - `const fn new(...)` 可写 `static DEV: DeviceMonitor = DeviceMonitor::new("w25n", 3);`；
//! - 不分配任何资源，也不直接操作硬件：**重初始化动作由调用方（驱动）执行**。

use core::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use crate::hal::HalError;

/// 设备健康状态。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeviceState {
    /// 正常：最近一次操作成功。
    Online,
    /// 降级：有连续错误但未达掉线阈值。
    Degraded,
    /// 离线：连续错误达到阈值（判定掉线，需要重初始化）。
    Offline,
}

impl DeviceState {
    /// 数值编码（原子存储用）。
    fn code(self) -> u8 {
        match self {
            DeviceState::Online => 0,
            DeviceState::Degraded => 1,
            DeviceState::Offline => 2,
        }
    }
    fn from_code(v: u8) -> Self {
        match v {
            0 => DeviceState::Online,
            1 => DeviceState::Degraded,
            _ => DeviceState::Offline,
        }
    }
    /// 状态名（日志用）。
    pub fn name(self) -> &'static str {
        match self {
            DeviceState::Online => "Online",
            DeviceState::Degraded => "Degraded",
            DeviceState::Offline => "Offline",
        }
    }
}

/// 设备健康统计快照（诊断/报告用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceStats {
    /// 设备名。
    pub name: &'static str,
    /// 当前状态。
    pub state: DeviceState,
    /// 成功次数。
    pub ok_count: u32,
    /// 失败次数（所有 [`HalError`] 合计）。
    pub error_count: u32,
    /// 其中超时次数。
    pub timeout_count: u32,
    /// 连续错误次数（当前）。
    pub consecutive_errors: u32,
    /// 触发过的重初始化次数（[`DeviceMonitor::note_recovered`] 被调用次数）。
    pub recover_attempts: u32,
    /// 重初始化成功次数。
    pub recover_ok: u32,
}

/// 单设备健康监控器（静态放置，一设备一个）。
pub struct DeviceMonitor {
    name: &'static str,
    /// 连续错误达到这个数就判 Offline。
    offline_threshold: u32,
    state: AtomicU8,
    ok_count: AtomicU32,
    error_count: AtomicU32,
    timeout_count: AtomicU32,
    consecutive_errors: AtomicU32,
    recover_attempts: AtomicU32,
    recover_ok: AtomicU32,
}

impl DeviceMonitor {
    /// 常量构造。`offline_threshold` = 连续错误达到多少次判 Offline（0 按 1 处理）。
    pub const fn new(name: &'static str, offline_threshold: u32) -> Self {
        Self {
            name,
            offline_threshold,
            state: AtomicU8::new(0),
            ok_count: AtomicU32::new(0),
            error_count: AtomicU32::new(0),
            timeout_count: AtomicU32::new(0),
            consecutive_errors: AtomicU32::new(0),
            recover_attempts: AtomicU32::new(0),
            recover_ok: AtomicU32::new(0),
        }
    }

    /// 设备名。
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// 当前健康状态。
    pub fn state(&self) -> DeviceState {
        DeviceState::from_code(self.state.load(Ordering::Acquire))
    }

    /// 报一次**成功**：连续错误清零；状态回到 Online。
    pub fn note_ok(&self) {
        self.ok_count.fetch_add(1, Ordering::Relaxed);
        self.consecutive_errors.store(0, Ordering::Relaxed);
        self.state.store(DeviceState::Online.code(), Ordering::Release);
    }

    /// 报一次**失败**（统一用 [`HalError`]）：累计错误、连续错误 +1；
    /// 连续错误达到 `offline_threshold` → Offline，否则 → Degraded。
    pub fn note_error(&self, err: HalError) {
        self.error_count.fetch_add(1, Ordering::Relaxed);
        if err == HalError::Timeout {
            self.timeout_count.fetch_add(1, Ordering::Relaxed);
        }
        let c = self.consecutive_errors.fetch_add(1, Ordering::Relaxed) + 1;
        let threshold = self.offline_threshold.max(1);
        let new_state = if c >= threshold {
            DeviceState::Offline
        } else {
            DeviceState::Degraded
        };
        self.state.store(new_state.code(), Ordering::Release);
    }

    /// 现在是否应该尝试重初始化（Degraded / Offline 都算需要）。
    pub fn should_recover(&self) -> bool {
        self.state() != DeviceState::Online
    }

    /// 报一次**重初始化尝试**的结果：`ok == true` → 回到 Online 并清连续错误；
    /// `ok == false` → 保持/转为 Offline（继续算掉线）。
    pub fn note_recovered(&self, ok: bool) {
        self.recover_attempts.fetch_add(1, Ordering::Relaxed);
        if ok {
            self.recover_ok.fetch_add(1, Ordering::Relaxed);
            self.consecutive_errors.store(0, Ordering::Relaxed);
            self.state.store(DeviceState::Online.code(), Ordering::Release);
        } else {
            self.state.store(DeviceState::Offline.code(), Ordering::Release);
        }
    }

    /// 统计快照。
    pub fn stats(&self) -> DeviceStats {
        DeviceStats {
            name: self.name,
            state: self.state(),
            ok_count: self.ok_count.load(Ordering::Relaxed),
            error_count: self.error_count.load(Ordering::Relaxed),
            timeout_count: self.timeout_count.load(Ordering::Relaxed),
            consecutive_errors: self.consecutive_errors.load(Ordering::Relaxed),
            recover_attempts: self.recover_attempts.load(Ordering::Relaxed),
            recover_ok: self.recover_ok.load(Ordering::Relaxed),
        }
    }
}
