//! CPU 级原语：空闲、中断屏蔽/恢复、请求切换，以及陷阱/定时器的初始化。
//!
//! # 为什么这些函数放在 `cpu` 子模块
//!
//! 与 Cortex-M 端口同名：`platform::current::init` 把 [`irq_save`] /
//! [`irq_restore`] / [`request_switch`] 注册进 `kernel::port`，`runtime` 的空闲
//! 任务调用 [`idle`]。内核只持有函数指针，从不引用本模块。
//!
//! # 本模块碰的硬件
//!
//! | 对象 | 是什么 | 谁在用 |
//! | --- | --- | --- |
//! | `mstatus.MIE` | 机器模式全局中断开关（bit 3） | [`irq_save`] / [`irq_restore`] / [`request_switch`] |
//! | `mtvec` | 陷阱入口地址（direct 模式） | [`init_trap_vector`] |
//! | `mie.MTIE` | 机器定时器中断使能（bit 7） | [`enable_timer_interrupt`] |
//! | CLINT `mtime`/`mtimecmp` | QEMU virt 的机器定时器（MMIO） | [`init_timer`] / [`rearm_timer`] |
//!
//! CLINT 的**地址**不是架构事实而是平台事实：由 `platform::init` 以参数传入
//! ([`init_timer`])，本模块不硬编码 `0x0200_0000`。频率与重装间隔同理：平台算好
//! "一个 tick 等于多少个 `mtime` 计数"，架构层只负责按值装填与重装。

use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// `mstatus.MIE`（机器模式中断使能，bit 3）。
const MSTATUS_MIE: u32 = 1 << 3;
/// `mie.MTIE`（机器定时器中断使能，bit 7）。
const MIE_MTIE: u32 = 1 << 7;

/// 在 `MIE = 0` 的上下文里被请求、尚未提交给调度器的切换。
///
/// 见 [`super::switch`] 模块文档："为什么 `request_switch()` 要用 `ecall`"。
/// 只由 [`request_switch`] 置位；由陷阱处理器在返回前取走并清零
/// （[`take_switch_pending`]）。
static SWITCH_PENDING: AtomicBool = AtomicBool::new(false);

// ---------------------------------------------------------------------------
// 端口契约：空闲与临界区
// ---------------------------------------------------------------------------

/// 处理器空闲：等下一个中断到来（`wfi`）。
///
/// 空闲任务只在没有其他就绪任务时运行。`wfi` 在中断挂起时会立刻返回，因此
/// 不会丢事件；用忙等代替只会浪费仿真/真实 CPU 的功耗。
#[inline]
pub fn idle() {
    // SAFETY: `wfi` 是纯 CPU 指令，不涉及内存；中断到来（或被挂起）时返回。
    unsafe {
        asm!("wfi", options(nomem, nostack));
    }
}

/// 关中断（清 `mstatus.MIE`）并返回之前的状态令牌。
///
/// 令牌是旧 `mstatus` 的 `MIE` 位（`0` 或 `8`）。为什么不是整个 `mstatus`：
/// [`irq_restore`] 只应恢复中断开关，不应把 `MPP`/`MPIE` 等由硬件维护的字段
/// 写回旧值 —— 尤其在陷阱上下文里调用时（`port::critical` 在
/// `sched::on_tick` 内部也会用它），那些字段正在描述"这次陷阱从哪来"。
///
/// `csrrci` 原子地"读旧值并清位"，比"先读再写"少一条指令、也少一个窗口。
#[inline]
pub fn irq_save() -> u32 {
    let prev: u32;
    // SAFETY: 读写 mstatus 是纯 CPU 状态操作。不写 `nomem`：临界区边界必须是
    // 编译器的内存屏障，不能让访存被挪到关中断之前或开中断之后。
    unsafe {
        asm!("csrrci {0}, mstatus, 8", out(reg) prev, options(nostack));
    }
    prev & MSTATUS_MIE
}

/// 按令牌恢复 `mstatus.MIE`。必须与 [`irq_save`] 成对，可嵌套。
///
/// `token == 0` 表示"进入临界区之前中断本来就是关的"（典型：陷阱上下文里），
/// 此时保持关闭；`token != 0` 才重新打开。令牌化而不是无条件开中断，是嵌套
/// 临界区正确性的前提（见 `kernel::port::critical` 的文档）。
#[inline]
pub fn irq_restore(token: u32) {
    // SAFETY: 只改 mstatus.MIE 这一位。不写 `nomem`，理由同 `irq_save`。
    unsafe {
        if token & MSTATUS_MIE != 0 {
            asm!("csrsi mstatus, 8", options(nostack));
        } else {
            asm!("csrci mstatus, 8", options(nostack));
        }
    }
}

// ---------------------------------------------------------------------------
// 端口契约：请求重新调度
// ---------------------------------------------------------------------------

/// 请求一次重新调度。端口注册给 `kernel::port` 的切换钩子。
///
/// # 两种上下文，两条路径
///
/// | 调用时的 `mstatus.MIE` | 处境 | 动作 |
/// | --- | --- | --- |
/// | `1` | 任务上下文、中断打开 | 执行 `ecall`：同步陷入 [`super::switch::trap_entry`]，在那里完成保存/决策/切换；本任务被重新调度回来时从 `ecall` 的下一条指令继续 |
/// | `0` | 陷阱上下文（定时器处理中），或被人为关中断 | 不能 `ecall`（会嵌套陷阱，见下），只置 [`SWITCH_PENDING`] 并返回；由当前陷阱返回前的决策（或下一次定时器中断）统一处理 |
///
/// # 为什么 `MIE = 0` 时绝不能 `ecall`
///
/// `ecall` 是一条**同步异常**：无论 `MIE` 是多少，它都会立刻陷入。若此时正在
/// 定时器陷阱处理函数里，栈上已经压着一张未恢复的帧、`mstatus` 也已被硬件
/// 改写成"来自陷阱"的值（`MPIE` 记录的是进入定时器陷阱前的 MIE）。第二次
/// 陷入会：
///
/// 1. 在同一个栈上再压一张帧，`mscratch` 被第二次覆盖；
/// 2. 把 `mstatus.MPIE` 覆盖成 `0`（因为第一次陷入后 MIE=0）—— 于是第二次
///    `mret` 返回定时器处理函数时中断仍是关的，定时器"再也不响"；
/// 3. 即使勉强返回，第二次的 `mret` 也只能回到第一次处理函数内部的 `ecall`
///    之后，而不是回到任务 —— 切换并没有真正发生，却被计入切换统计。
///
/// 置挂起标志则把决定推迟到"当前陷阱已经处理完、准备 `mret`"的那个唯一安全
/// 点上，由 [`super::switch::rust_trap_handler`] 统一做一次切换决策。
///
/// # 内存序
///
/// 置位用 `Release`、取走用 `AcqRel`：陷阱处理器在 `swap` 之后读到内核数据
/// （被唤醒任务的状态）时，能看到请求方在置位之前写入的内容。
#[inline]
pub fn request_switch() {
    let mstatus: u32;
    // SAFETY: 读 mstatus 是纯 CPU 状态读。不写 `nomem`：这是调度边界，编译器
    // 不得把访存挪过它。
    unsafe {
        asm!("csrr {0}, mstatus", out(reg) mstatus, options(nostack));
    }
    if mstatus & MSTATUS_MIE == 0 {
        SWITCH_PENDING.store(true, Ordering::Release);
        return;
    }
    // SAFETY: `ecall` 陷入机器模式陷阱（mcause = 11），由 [`super::switch`]
    // 保存/恢复全部寄存器后返回下一条指令；对编译器而言相当于一次保留所有
    // 寄存器的调用，因此不需要声明 clobber。
    unsafe {
        asm!("ecall", options(nostack));
    }
}

/// 端口是否有一个在 `MIE = 0` 上下文里挂起、尚未提交的切换请求（诊断用）。
#[inline]
pub fn switch_pending() -> bool {
    SWITCH_PENDING.load(Ordering::Acquire)
}

/// 取走并清零挂起标志。只由陷阱处理器在返回前调用。
#[inline]
pub(crate) fn take_switch_pending() -> bool {
    SWITCH_PENDING.swap(false, Ordering::AcqRel)
}

// ---------------------------------------------------------------------------
// 初始化：陷阱向量、定时器、中断使能
// ---------------------------------------------------------------------------

/// 把 `mtvec` 指向陷阱入口 [`super::switch::trap_entry`]（direct 模式）。
///
/// # direct 模式为什么要求 4 字节对齐
///
/// `mtvec` 的低 2 位是 MODE 字段（0 = direct，1 = vectored）；BASE 字段是
/// 地址的高位，硬件要求 BASE 4 字节对齐。本目标带 `+c` 压缩指令扩展，普通
/// 函数默认只保证 2 字节对齐，所以 `trap_entry` 里显式写了 `.p2align 2`，
/// 这里再用 `debug_assert` 把"对齐"变成开发期可检查的事实。
///
/// 必须在打开任何中断（`mie.MTIE` / `mstatus.MIE`）之前调用。
pub fn init_trap_vector() {
    let addr = super::switch::trap_entry as *const () as usize;
    debug_assert_eq!(addr & 0b11, 0, "mtvec 入口未按 4 字节对齐");
    debug_assert!(addr <= u32::MAX as usize, "RV32 地址必须装得进 32 位");
    // SAFETY: 写 mtvec 是纯 CPU 状态操作。此时中断尚未使能。
    unsafe {
        asm!("csrw mtvec, {0}", in(reg) addr as u32, options(nostack));
    }
}

/// 使能机器定时器中断（`mie.MTIE = 1`）。
///
/// 只打开中断源，不改变 `mstatus.MIE`：真正的全局放行由
/// [`enable_global_interrupts`] 在平台初始化末尾完成。
pub fn enable_timer_interrupt() {
    // SAFETY: 读写 mie 是纯 CPU 状态操作。`csrs` 只置位、不影响其它中断源。
    unsafe {
        asm!("csrs mie, {0}", in(reg) MIE_MTIE, options(nostack));
    }
}

/// 打开机器模式全局中断（`mstatus.MIE = 1`）。
pub fn enable_global_interrupts() {
    // SAFETY: `csrsi mstatus, 8` 只置 MIE 位。
    unsafe {
        asm!("csrsi mstatus, 8", options(nostack));
    }
}

// ---------------------------------------------------------------------------
// 机器定时器（CLINT 的 mtime / mtimecmp）
// ---------------------------------------------------------------------------

/// CLINT `mtime` 的 MMIO 地址（由 [`init_timer`] 注入）。
static MTIME_ADDR: AtomicUsize = AtomicUsize::new(0);
/// CLINT 本 hart 的 `mtimecmp` 的 MMIO 地址（由 [`init_timer`] 注入）。
static MTIMECMP_ADDR: AtomicUsize = AtomicUsize::new(0);
/// 一个系统 tick 对应多少个 `mtime` 计数（= timebase / TARGET_TICK_HZ）。
static TICK_INTERVAL: AtomicU32 = AtomicU32::new(0);

/// 校验并记录定时器参数，并把**第一个**比较点设为 `mtime + interval`。
///
/// # 参数
///
/// - `mtime_addr`：64 位 `mtime` 的 MMIO 地址（小端：低字在前）；
/// - `mtimecmp_addr`：64 位 `mtimecmp` 的 MMIO 地址（小端：低字在前）；
/// - `interval_ticks`：一个 tick 的 `mtime` 计数增量，必须非零且装得进 `u32`。
///
/// 这些是平台事实（QEMU virt：`mtime` 在 `0x0200_BFF8`，hart0 的 `mtimecmp`
/// 在 `0x0200_4000`，timebase 10 MHz），由平台层传入而不是写死在这里。
///
/// # 为什么 `mtimecmp` 要"先写高字为全 1，再写低字，最后写高字"
///
/// `mtimecmp` 是 64 位寄存器，而 RV32 一次只能写 32 位。若先写低字、再写高字，
/// 中间那段时间里 `mtimecmp` 是"旧高字 + 新低字"的组合值 —— 当旧高字比新高字
/// 大时，这个中间值可能远小于 `mtime`，于是 `MTIP` 立刻被置起，产生一次伪中断。
/// 先把高字写成 `0xFFFF_FFFF` 使中间值变成一个极大的数，再写低字，最后写真正
/// 的高字，整个序列里 `mtimecmp` 只会从"极大"平滑落到目标值，不会提前触发。
/// （这与 ARM 的 `SysTick` 重装是两种完全不同的"定时器陷阱"，写在这里免得
/// 后来者用"先低后高"的直觉把它改坏。）
pub fn init_timer(mtime_addr: usize, mtimecmp_addr: usize, interval_ticks: u32) {
    debug_assert!(interval_ticks != 0, "tick 间隔不能为 0");
    debug_assert_eq!(mtime_addr & 3, 0, "mtime 地址须 8 字节对齐");
    debug_assert_eq!(mtimecmp_addr & 3, 0, "mtimecmp 地址须 8 字节对齐");
    MTIME_ADDR.store(mtime_addr, Ordering::Relaxed);
    MTIMECMP_ADDR.store(mtimecmp_addr, Ordering::Relaxed);
    TICK_INTERVAL.store(interval_ticks, Ordering::Relaxed);
    let now = read_mtime();
    write_mtimecmp(now.wrapping_add(interval_ticks as u64));
}

/// 重新装填 `mtimecmp`：把下一个比较点推到未来，从而清掉 `mip.MTIP`。
///
/// 由定时器陷阱处理器在**第一件事**调用（见 [`super::switch`] 里
/// `on_timer_trap` 的说明：`MTIP` 是电平而不是可清标志）。
///
/// # 基准为什么是"当前 `mtimecmp` + interval"而不是"`mtime` + interval"
///
/// 用比较点自增可以保持长期节拍周期不漂移（每次装填不引入"从处理函数里读
/// `mtime` 的延迟"）。但若中断被长时间屏蔽（例如一大段临界区）导致比较点已经
/// 落在过去，自增只会让它仍然 ≤ `mtime` —— `MTIP` 不会清掉，立刻再次陷入。
/// 所以当 `next <= now` 时丢弃积压的节拍、直接从 `now + interval` 重新开始：
/// 这一拍算一次 tick，错过的不补（内核 tick 计数是"被交付的节拍数"，不是
/// 墙面时间）。这与 Cortex-M 上 SysTick 的 pending 位只能记一次、来不及处理
/// 的节拍会被合并是同一类语义。
pub(crate) fn rearm_timer() {
    let interval = TICK_INTERVAL.load(Ordering::Relaxed) as u64;
    let cmp_base = MTIMECMP_ADDR.load(Ordering::Relaxed) as *const u32;
    // SAFETY: `cmp_base` 是平台注入的 CLINT mtimecmp 地址（有效的 MMIO）。
    // 只有陷阱处理器写它，读回的是我们自己上次写入的值。
    let current = unsafe {
        let lo = cmp_base.read_volatile() as u64;
        let hi = cmp_base.add(1).read_volatile() as u64;
        (hi << 32) | lo
    };
    let now = read_mtime();
    let mut next = current.wrapping_add(interval);
    if next <= now {
        next = now.wrapping_add(interval);
    }
    write_mtimecmp(next);
}

/// 读 64 位 `mtime`（回绕安全：RV32 上一次只能读 32 位）。
///
/// 读高字 → 读低字 → 再读高字；两次高字一致才认为读到的是一次完整快照。
/// 否则说明读低字的前后低 32 位发生了进位（每约 429.5 秒一次，10 MHz 下），
/// 重读即可。`mtime` 是只读的单调计数，重读没有副作用。
fn read_mtime() -> u64 {
    let base = MTIME_ADDR.load(Ordering::Relaxed) as *const u32;
    loop {
        // SAFETY: `base` 是平台注入的 CLINT mtime 地址（有效的 MMIO）。
        unsafe {
            let hi = base.add(1).read_volatile();
            let lo = base.read_volatile();
            let hi2 = base.add(1).read_volatile();
            if hi == hi2 {
                return ((hi as u64) << 32) | lo as u64;
            }
        }
    }
}

/// 写 64 位 `mtimecmp`（顺序见 [`init_timer`] 的文档：高全 1 → 低 → 高）。
fn write_mtimecmp(value: u64) {
    let base = MTIMECMP_ADDR.load(Ordering::Relaxed) as *mut u32;
    // SAFETY: `base` 是平台注入的 CLINT mtimecmp 地址（有效的 MMIO）。
    unsafe {
        base.add(1).write_volatile(u32::MAX);
        base.write_volatile(value as u32);
        base.add(1).write_volatile((value >> 32) as u32);
    }
}
