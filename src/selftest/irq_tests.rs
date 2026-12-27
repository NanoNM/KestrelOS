//! ARMv7-M 外部中断「向量 → `kestrel_irq_dispatch` → `irq::HANDLERS` → handler」链路断言。
//!
//! 为什么单独写它：H743 上 `timer.irq_path_executes` 失败（ISR 计数为 0），需要区分
//! 「定时器没产生请求」与「向量/派发链路本身不通」。这里用 **软件挂起 NVIC 线** 的办法
//! 直接验证链路，不依赖任何外设，因此在 QEMU（mps2-an386, Cortex-M4）上就能跑。
//!
//! 注意：QEMU 的 NVIC 只实现了一部分外部中断号；本断言取 31 号（尽量避开 UART/定时器等
//! 常规占用号）。如果某平台把 31 号占用了，`irq::register` 会返回 `AlreadyRegistered`，
//! 断言会明确失败而不是悄悄通过。

use super::Tally;
use crate::arch::armv7m::irq;
use crate::arch::armv7m::nvic;
use core::sync::atomic::{AtomicU32, Ordering};

static HITS: AtomicU32 = AtomicU32::new(0);

fn test_handler() {
    HITS.fetch_add(1, Ordering::Relaxed);
}

/// 跑链路断言。
pub fn run(tally: &mut Tally) {
    let irq_no: u16 = 31;

    HITS.store(0, Ordering::Relaxed);
    let saved = crate::arch::armv7m::cpu::irq_save();
    crate::arch::armv7m::cpu::irq_restore(0); // 断言期间解除全局屏蔽

    let registered = irq::register(irq_no, test_handler).is_ok();
    nvic::set_priority(irq_no, crate::arch::armv7m::PERIPHERAL_PRIO_MIN);
    nvic::clear_pending(irq_no);
    nvic::enable(irq_no);
    nvic::set_pending(irq_no);

    let mut hits = 0u32;
    for _ in 0..200_000u32 {
        hits = HITS.load(Ordering::Relaxed);
        if hits > 0 {
            break;
        }
    }

    let is_pending_after = nvic::is_pending(irq_no);
    nvic::disable(irq_no);
    nvic::clear_pending(irq_no);
    let unregistered = irq::unregister(irq_no, test_handler);
    crate::arch::armv7m::cpu::irq_restore(saved);

    crate::kprintln!(
        "    [irq-path] irq={} registered={} hits={} pending_after={} unregistered={}",
        irq_no,
        registered,
        hits,
        is_pending_after,
        unregistered
    );
    tally.check(
        "arch.irq_dispatch_path",
        registered && hits > 0 && !is_pending_after && unregistered,
    );
}
