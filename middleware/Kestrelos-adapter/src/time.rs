//! OSAL `TimeOps` 的 KestrelOS 映射。
//!
//! | OSAL | Kernel |
//! | --- | --- |
//! | `now` | `kernel::time::ticks` 的 64 位扩展（吸收 u32 回绕）+（可用时）`hires` 亚节拍微秒 |
//! | `resolution` | `hires::available()` → 1 µs；否则 1 节拍（`1e9 / tick_hz` ns） |
//! | `delay` | `Timeout::Finite(d).to_ticks(hz)` → `sched::delay` |
//! | `delay_until` | 绝对 tick 截止：`sched::delay_until(ticks_now + to_ticks(剩余))` |
//!
//! # 时间原点的处理
//!
//! `now()` 返回"自内核节拍启动以来的微秒数"，**由 Adapter 自己保证单调不减**：
//! 内核的节拍计数是 `u32`（1 kHz 下约 49.7 天回绕），`hires::micros()` 也只覆盖 u32
//! 节拍范围。Adapter 在临界区里检测回绕并维护高位字，得到一个永久的 `u64` 微秒计；
//! 任何异常（读取值倒退）都记入 `time_monotonic_violations` 并钳住不回退，绝不把回绕
//! 泄漏给 Middleware。

use core::time::Duration;

use kestrel_osal::{Instant, OsalError, TimeOps, Timeout};

use kestrel::kernel::time::ticks_per_second;
use kestrel::kernel::{hires, time};

use super::adapter::KestrelAdapter;
use super::resources::{SyncCell, in_isr};

#[derive(Clone, Copy)]
struct TimeState {
    /// 上一次观察到的 u32 节拍值。
    last_ticks: u32,
    /// 节拍回绕次数（高位字）。
    high: u32,
    /// 上一次返回的微秒值（单调钳制用）。
    last_micros: u64,
    /// 观测到的单调性违反次数。
    violations: u32,
}

static STATE: SyncCell<TimeState> = SyncCell::new(TimeState {
    last_ticks: 0,
    high: 0,
    last_micros: 0,
    violations: 0,
});

/// 把 `duration` 换算成内核节拍数（向上取整，正时长至少 1 拍）。
pub(crate) fn ticks_for(duration: Duration) -> Result<u32, OsalError> {
    let hz = ticks_per_second();
    let d = Timeout::Finite(duration);
    match d.to_ticks(hz)? {
        Some(n) => Ok(n),
        // `Finite` 不会走到 `None`；保守地按 1 拍处理。
        None => Ok(1),
    }
}

/// OSAL 超时 → 内核等待策略（向上取整到节拍；`NoWait`/`Forever` 原样映射）。
pub(crate) fn kernel_timeout(timeout: Timeout) -> Result<kestrel::kernel::ipc::Timeout, OsalError> {
    use kestrel::kernel::ipc::Timeout as KernelTimeout;
    match timeout.normalized() {
        Timeout::NoWait => Ok(KernelTimeout::Immediate),
        Timeout::Forever => Ok(KernelTimeout::Forever),
        Timeout::Finite(d) => Ok(KernelTimeout::Ticks(ticks_for(d)?.max(1))),
    }
}

/// 当前微秒数（恒单调不减，任意上下文可调用）。
fn now_micros() -> u64 {
    STATE.with(|st| {
        let t = time::ticks();
        if t < st.last_ticks {
            st.high = st.high.wrapping_add(1);
        }
        st.last_ticks = t;
        let extended = ((st.high as u64) << 32) | t as u64;
        let hz = ticks_per_second() as u64;
        let mut micros = if hz == 0 {
            0
        } else {
            ((extended as u128 * 1_000_000) / hz as u128) as u64
        };
        if hires::available() {
            micros = micros.saturating_add(hires::since_tick_micros() as u64);
        }
        if micros < st.last_micros {
            st.violations = st.violations.saturating_add(1);
            micros = st.last_micros;
        }
        st.last_micros = micros;
        micros
    })
}

/// 观测到的"时间戳倒退"次数（诊断用）。
pub(crate) fn monotonic_violations() -> u32 {
    STATE.with(|st| st.violations)
}

/// 清零"时间戳倒退"计数（`reset_stats` 用）。
pub(crate) fn reset_monotonic_violations() {
    STATE.with(|st| st.violations = 0);
}

impl TimeOps for KestrelAdapter {
    fn now(&self) -> Instant {
        Instant::from_micros(now_micros())
    }

    fn resolution(&self) -> Duration {
        if hires::available() {
            Duration::from_micros(1)
        } else {
            let hz = ticks_per_second().max(1) as u32;
            Duration::from_nanos((1_000_000_000u64 / hz as u64).max(1))
        }
    }

    fn delay(&self, duration: Duration) -> Result<(), OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        if duration.is_zero() {
            return Ok(());
        }
        let n = ticks_for(duration)?;
        kestrel::kernel::sched::delay(n.max(1));
        Ok(())
    }

    fn delay_until(&self, deadline: Instant) -> Result<(), OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        let now = Instant::from_micros(now_micros());
        if deadline.micros() <= now.micros() {
            return Ok(());
        }
        let remaining = Duration::from_micros(deadline.micros() - now.micros());
        let n = ticks_for(remaining)?;
        let target = time::ticks().wrapping_add(n.max(1));
        // 不套 adapter 临界区：内核 `delay_until` 内部会阻塞并要求切换。
        kestrel::kernel::sched::delay_until(target);
        Ok(())
    }
}
