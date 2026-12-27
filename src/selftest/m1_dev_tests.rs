//! Flight Readiness M1-6：设备与驱动生命周期（健康状态机）。
//!
//! `m1.device_health_state_machine`：`hal::device::DeviceMonitor` 的状态迁移与统计——
//! Online →（连续错误）→ Degraded →（达到阈值）→ Offline →（重初始化成功）→ Online；
//! 超时单独计数；`should_recover()` 的时机。用统一的 `HalError` 报错。
//!
//! **未覆盖（NOT VERIFIED）**：真实设备的掉线与重初始化（H743 上只有 SPI3 NAND 通路，
//! 其「拔掉/插回」需要人工操作）；H743 I2C `recover()`；统一设备错误类型在各驱动里的
//! 全面接入（目前只提供 API 与状态机，驱动侧只做了少量接入）。

use super::Tally;
use crate::hal::device::{DeviceMonitor, DeviceState};
use crate::hal::HalError;

fn check_state_machine(tally: &mut Tally) {
    // 静态放置（与产品用法一致）。
    static DEV: DeviceMonitor = DeviceMonitor::new("m1_dev", 3);
    let s0 = DEV.stats();
    let s0_ok = s0.state == DeviceState::Online && !DEV.should_recover() && s0.error_count == 0;

    // 1) 成功 → Online。
    DEV.note_ok();
    DEV.note_ok();
    let online = DEV.state() == DeviceState::Online && !DEV.should_recover();

    // 2) 连续 2 次错误 → Degraded（未达阈值 3），需要恢复。
    DEV.note_error(HalError::NoAck);
    let d1 = DEV.state() == DeviceState::Degraded && DEV.should_recover();
    DEV.note_error(HalError::Timeout);
    let d2 = DEV.state() == DeviceState::Degraded;

    // 3) 第 3 次连续错误 → Offline。
    DEV.note_error(HalError::Bus);
    let offline = DEV.state() == DeviceState::Offline && DEV.should_recover();

    // 4) 重初始化失败 → 保持 Offline。
    DEV.note_recovered(false);
    let still_offline = DEV.state() == DeviceState::Offline;

    // 5) 重初始化成功 → Online（连续错误清零），不再需要恢复。
    DEV.note_recovered(true);
    let back = DEV.state() == DeviceState::Online && !DEV.should_recover();

    // 6) 一次成功操作也清连续错误。
    DEV.note_error(HalError::Timeout);
    let degraded_again = DEV.state() == DeviceState::Degraded;
    DEV.note_ok();
    let cleared = DEV.state() == DeviceState::Online;

    let s = DEV.stats();
    crate::kprintln!(
        "    [m1-dev] state_machine: online={} deg1={} deg2={} offline={} still_offline={} back_online={} degraded_again={} cleared={} stats(ok={} err={} timeout={} consec={} recover={}/{})",
        online, d1, d2, offline, still_offline, back, degraded_again, cleared,
        s.ok_count, s.error_count, s.timeout_count, s.consecutive_errors, s.recover_ok, s.recover_attempts
    );
    let ok = s0_ok
        && online
        && d1
        && d2
        && offline
        && still_offline
        && back
        && degraded_again
        && cleared
        && s.ok_count == 3
        && s.error_count == 4
        && s.timeout_count == 2
        && s.consecutive_errors == 0
        && s.recover_attempts == 2
        && s.recover_ok == 1;
    tally.check("m1.device_health_state_machine", ok);
}

/// M1-1 长窗口收尾：确认 Cache 在窗口内是开的、写回并关闭后是关的（后续 selftest 回到无 Cache 基准）。
#[cfg(feature = "platform-stm32h743")]
fn close_dcache_window(tally: &mut Tally) {
    use crate::platform::stm32h743::cache;
    let (ic_in, dc_in) = cache::cache_state();
    cache::clean_invalidate_all();
    cache::disable_icache_dcache();
    let (ic_out, dc_out) = cache::cache_state();
    crate::kprintln!(
        "    [cache] 长窗口收尾: icache {}->{} dcache {}->{}",
        ic_in, ic_out, dc_in, dc_out
    );
    tally.check("m1.h743_dcache_long_window", dc_in && ic_in && !dc_out && !ic_out);
}

/// 跑 M1-6 断言。
pub fn run(tally: &mut Tally) {
    check_state_machine(tally);
    #[cfg(feature = "platform-stm32h743")]
    close_dcache_window(tally);
}
