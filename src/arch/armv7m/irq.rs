//! M2-05：ARMv7-M 外部中断分发器与 **IRQ handler 注册表**（arch 层）。
//!
//! # 为什么在 arch 层
//!
//! 外部中断向量是 CPU/启动文件的事实（`.vector_table.interrupts`），因此由 arch 端口提供
//! 向量表项与分发器；平台/HAL 只通过 [`register`]/[`unregister`] 安装自己的 handler。
//! 本模块**不依赖 HAL/Board/平台**（`./run.sh --check` 的 arch 规则检查它不出现 `hal::`）。
//!
//! # 机制
//!
//! - `cortex-m-rt` 以 `device` feature 编译时不再内建 `__INTERRUPTS`（240 项、全部
//!   `DefaultHandler`）。本仓库提供自己的 `__INTERRUPTS`：240 项全部指向 [`dispatch`]。
//! - [`dispatch`] 读 `SCB.ICSR.VECTACTIVE`（当前活动异常号）：外部中断 `n` → `16 + n`。
//!   在固定槽位表 [`HANDLERS`] 里查到已注册的 `fn()` 就调用；未注册则转 `DefaultHandler`
//!   （保持 cortex-m-rt 的"未处理外部中断停机"语义，绝不静默吞掉）。
//! - 注册是独占的：同一 IRQ 线第二次 `register` 返回 `AlreadyRegistered`；只有登记的
//!   同一个 handler 才能 `unregister`。运行期占用登记（[`crate::hal::irq::Claim`]）与这里
//!   的 handler 槽位是两件事：`Claim` 保证"这条线只有一个所有者"，注册表保证"向量里
//!   到底调什么"。HAL 的 `IrqLine` 把两者绑在一起（安装 handler 才能安全使能）。
//!
//! # 边界（如实）
//!
//! - handler 类型是 `fn()`：无参数、无捕获、无上下文指针。ISR 共享状态请用 `static` 的
//!   原子量或 SPSC 环形缓冲（`hal::serial::RingBuffer`）。
//! - 本模块不设置中断优先级、不使能/禁用 NVIC 线（由 HAL `IrqLine` 经 `nvic` 负责）。
//! - ISR 内禁止阻塞/加锁（`hal::lock::BusLock` 在 ISR 中会 fail_fast）。[`in_isr`] 给出
//!   上下文判别；本模块自身不做调用检查（`fn()` 无法在类型层区分上下文）。
//! - 分发器对每个外部中断只增加常数开销（读 ICSR + 查表 + 间接调用）；嵌套/尾链/优先级
//!   仍由 NVIC 按 IRQ 号处理。系统异常（SysTick/PendSV/SVC…）不走这里。

use core::sync::atomic::{AtomicUsize, Ordering};

/// 外部中断线数量上限（ARMv7-M：IRQ 0..=239）。
pub const MAX_EXTERNAL_IRQS: usize = 240;

/// 外部中断 handler：无参数、无捕获的普通函数（在 ISR 上下文执行）。
pub type Handler = fn();

/// 注册失败原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegisterError {
    /// IRQ 号 ≥ [`MAX_EXTERNAL_IRQS`]。
    Invalid,
    /// 该线已经注册了 handler（先 `unregister` 才能换）。
    AlreadyRegistered,
}

static HANDLERS: [AtomicUsize; MAX_EXTERNAL_IRQS] =
    [const { AtomicUsize::new(0) }; MAX_EXTERNAL_IRQS];

/// `SCB_ICSR`（`0xE000ED04`）：bit8:0 = VECTACTIVE。
const SCB_ICSR: usize = 0xE000_ED04;

#[inline]
fn vect_active() -> u16 {
    // SAFETY: ICSR 是内核系统控制寄存器（只读字段 VECTACTIVE），任何特权上下文可读。
    (unsafe { core::ptr::read_volatile(SCB_ICSR as *const u32) } & 0x1FF) as u16
}

/// 当前是否运行在中断/异常上下文（`IPSR != 0`）。
///
/// 任务（线程模式）返回 `false`；任何异常 handler（含 SysTick 与外部分发）返回 `true`。
#[inline]
pub fn in_isr() -> bool {
    vect_active() != 0
}

/// 为外部中断 `irq`（0..=239）注册 `handler`。已被注册 → `Err(AlreadyRegistered)`；越界 → `Err(Invalid)`。
pub fn register(irq: u16, handler: Handler) -> Result<(), RegisterError> {
    let idx = irq as usize;
    if idx >= MAX_EXTERNAL_IRQS {
        return Err(RegisterError::Invalid);
    }
    let ptr = handler as usize;
    // 0 不是合法函数地址；防御性拒绝（正常 fn() 指针非零）。
    if ptr == 0 {
        return Err(RegisterError::Invalid);
    }
    HANDLERS[idx]
        .compare_exchange(0, ptr, Ordering::AcqRel, Ordering::Acquire)
        .map(|_| ())
        .map_err(|_| RegisterError::AlreadyRegistered)
}

/// 注销 `irq` 上的 handler：仅当当前登记的正是 `handler` 时清除并返回 `true`。
pub fn unregister(irq: u16, handler: Handler) -> bool {
    let idx = irq as usize;
    if idx >= MAX_EXTERNAL_IRQS {
        return false;
    }
    HANDLERS[idx]
        .compare_exchange(handler as usize, 0, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

/// 强制清除 `irq` 的 handler（回收/回收站路径用：句柄已随任务终止而失效，无法再提供 handler 值）。
/// 返回被清除的 handler。
pub fn take_handler(irq: u16) -> Option<Handler> {
    let idx = irq as usize;
    if idx >= MAX_EXTERNAL_IRQS {
        return None;
    }
    let ptr = HANDLERS[idx].swap(0, Ordering::AcqRel);
    if ptr == 0 {
        None
    } else {
        // SAFETY: 非零值只可能来自 `register` 存入的 `Handler`（fn()）。
        Some(unsafe { core::mem::transmute::<usize, Handler>(ptr) })
    }
}

/// 该 IRQ 线是否已注册 handler。
pub fn is_registered(irq: u16) -> bool {
    (irq as usize) < MAX_EXTERNAL_IRQS && HANDLERS[irq as usize].load(Ordering::Acquire) != 0
}

/// 取该 IRQ 线已注册的 handler（诊断/断言用）。
pub fn registered(irq: u16) -> Option<Handler> {
    let idx = irq as usize;
    if idx >= MAX_EXTERNAL_IRQS {
        return None;
    }
    let ptr = HANDLERS[idx].load(Ordering::Acquire);
    if ptr == 0 {
        None
    } else {
        // SAFETY: 同 `take_handler`。
        Some(unsafe { core::mem::transmute::<usize, Handler>(ptr) })
    }
}

/// 已注册 handler 的数量（诊断用）。
pub fn registered_count() -> u32 {
    let mut n = 0u32;
    for slot in HANDLERS.iter() {
        if slot.load(Ordering::Relaxed) != 0 {
            n += 1;
        }
    }
    n
}

/// 外部中断统一入口（240 个向量的公共目标）。
///
/// SAFETY（ABI）：由异常向量调用；进入时硬件已压栈。只做有界查表与一次间接调用。
#[inline(never)]
unsafe extern "C" fn kestrel_irq_dispatch() {
    let vect = vect_active();
    if vect >= 16 {
        let irq = (vect - 16) as usize;
        if irq < MAX_EXTERNAL_IRQS {
            let ptr = HANDLERS[irq].load(Ordering::Acquire);
            if ptr != 0 {
                // SAFETY: 地址只来自 `register` 存入的 `Handler`（fn()），签名一致。
                let handler: Handler = unsafe { core::mem::transmute::<usize, Handler>(ptr) };
                handler();
                return;
            }
        }
    }
    // 未注册（或异常号不可识别）：保持 cortex-m-rt 的默认行为（DefaultHandler 停机循环），
    // 而不是静默返回——静默返回会让"忘了注册就使能"表现为偶发丢中断。
    //
    // 诊断（2026-12-27）：`DefaultHandler` 是**静默死循环**，现场只表现为「日志停在某一行、
    // 没有结论、多次 attach 取不到结论行」，很难判断根因。这里在停机前把活动向量号打出来，
    // 让「某条 NVIC 线被使能却没装 handler」变成可观测事件（F407/F405 实机排障用）。
    crate::kprintln!(
        "  [irq] !! 未注册的外部中断 vect_active={} irq={} → DefaultHandler 停机",
        vect,
        vect.saturating_sub(16) as usize
    );
    unsafe extern "C" {
        fn DefaultHandler();
    }
    // SAFETY: 由 cortex-m-rt 的链接脚本 `PROVIDE(DefaultHandler = DefaultHandler_)` 提供。
    unsafe {
        DefaultHandler();
    }
}

/// 本仓库提供的设备中断向量区（240 项，全部指向 [`kestrel_irq_dispatch`]）。
///
/// 链接脚本 `KEEP(*(.vector_table.interrupts))` 把它接在 16 个系统异常向量之后。
/// `cortex-m-rt` 必须以 `features = ["device"]` 编译，否则会与它内建的默认表重复定义。
#[unsafe(link_section = ".vector_table.interrupts")]
#[unsafe(no_mangle)]
pub static __INTERRUPTS: [unsafe extern "C" fn(); MAX_EXTERNAL_IRQS] =
    [kestrel_irq_dispatch; MAX_EXTERNAL_IRQS];
