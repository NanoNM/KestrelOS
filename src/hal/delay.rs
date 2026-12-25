//! 平台无关的 HAL 阻塞延时（`DwtDelay`）：用 DWT 周期计数器忙等。
//!
//! 所有 Cortex-M 平台（F4 / H743）共用这一份实现：频率取 `platform::core_clock_hz()`
//! （= 当前 SYSCLK），没有写死任何频率；没有周期计数器时（QEMU）退化为按标称频率自旋。
//!
//! 芯片适配器把它重导出（`hal::stm32f4::DwtDelay` / `hal::stm32h743::DwtDelay`），
//! 避免每个芯片抄一遍同样的 30 行。

/// HAL 阻塞延时：DWT 周期计数器忙等（真实芯片）；无周期计数器时退化为自旋。
#[derive(Debug, Clone, Copy)]
pub struct DwtDelay;

impl DwtDelay {
    fn spin_ns(ns: u32) {
        let hz = crate::platform::core_clock_hz().max(1);
        // 每纳秒的周期数（用 u64 避免溢出）：cycles = ns * hz / 1e9。
        let want = ((ns as u64) * (hz as u64) / 1_000_000_000).max(1) as u32;
        if let Some(t0) = crate::platform::cycles() {
            while crate::platform::cycles().unwrap_or(t0).wrapping_sub(t0) < want {
                core::hint::spin_loop();
            }
        } else {
            // 没有周期计数器（QEMU）：用同样的自旋次数近似，仅保证"会被调用到"。
            let mut n = 0u32;
            while n < want {
                n += 1;
                core::hint::spin_loop();
            }
        }
    }
}

impl embedded_hal::delay::DelayNs for DwtDelay {
    fn delay_ns(&mut self, ns: u32) {
        Self::spin_ns(ns);
    }
}
