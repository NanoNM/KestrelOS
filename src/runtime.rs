//! 固件运行时：装配平台、做上电自检、启动调度器。
//!
//! 这个模块是两个 ISA 共用的"主程序"。固件入口（`src/bin/*.rs`）只负责把 CPU
//! 带到 Rust 代码里，然后调用 [`boot`]；从那里开始的一切 —— 包括之后运行的是
//! 演示还是自测套件 —— 对两个架构完全相同。
//!
//! # 启动顺序（不可颠倒）
//!
//! 1. 打印启动横幅（此时还没有任何中断依赖）；
//! 2. [`crate::platform::current::init`]：注册内核对端口的钩子（请求切换/临界区），
//!    配置并启动节拍定时器；
//! 3. M2 上电自检：在两个真实时间点之间数 tick，与宿主参考时钟（若平台提供）
//!    比对，抓"时钟源/重装值配错"这类 25 倍量级的错误；
//! 4. 由 `selftest` 或 `demo` 准备静态任务并调用 [`start_scheduler`]；
//!    从这一刻起 `boot` 永不返回，CPU 永远在某个任务的上下文里。

use crate::arch::{TaskStack, current as arch};
use crate::kernel::task::Task;
use crate::kernel::{sched, time};
use crate::text::*;

/// 计时自检的采样窗口（tick）。
#[cfg(not(feature = "skyward-mini"))]
const SAMPLE_TICKS: u32 = 200;

/// 允许的相对偏差，单位万分之一（200 bp = 2%）。
#[cfg(not(feature = "skyward-mini"))]
const MAX_DEVIATION_BP: u32 = 200;

/// 启动固件：初始化平台、做上电自检、进入所选运行模式。永不返回。
pub fn boot() -> ! {
    crate::kprintln!("{}", RULE_HEAVY);
    crate::kprintln!("{}", TITLE);
    crate::kprintln!("{}", ArchName { name: crate::platform::ARCH_DESCRIPTION });
    crate::kprintln!("{}", M1_BOOT_OK);
    crate::kprintln!("{}", RULE_HEAVY);

    // 平台初始化：注册钩子、配置优先级、启动节拍源。
    //
    // ARCH-PORT-001 S1（P-01）：时钟/节拍的事实源是 **Board 的 `CLOCK`**（编译期常量，不需要
    // `Board::claim`），因此这里在`Board::claim()` 之前就能把它传给平台 —— 初始化顺序不变。
    // 没有 Board 的构建（selftest / realtime / negative / demo）用平台 `DEFAULT_CLOCK`
    // （取值与改造前的平台常量一致）。
    crate::platform::current::init_with(&boot_clock());
    // M2-09：安装"任务退出资源回收"钩子（在启动任何任务之前；它只登记函数指针，
    // 不依赖调度器）。未启用 HAL 的构建不做任何事。
    #[cfg(feature = "hal")]
    {
        crate::hal::reclaim::install();
    }
    crate::kprintln!("{}", TickSourceStarted { hz: time::ticks_per_second() });

    #[cfg(not(feature = "skyward-mini"))]
    timing_check();

    // 运行模式互斥：app > selftest > realtime > demo。
    //
    // 板级初始化（M1.2）：只有应用固件需要板级资源。顺序固定为
    //   运行时静态 → Platform 芯片初始化（上面已做）→ Board 唯一获取 → Application。
    // `Board::claim()` 全局只成功一次并返回 move-only 的 `Board`；Runtime 把它按值传给
    // Application，由 Application 拆分并分配给各任务（任务不再自行获取 Board）。
    #[cfg(feature = "iwdg-negative")]
    {
        crate::iwdg_test::negative_main()
    }
    #[cfg(all(not(feature = "iwdg-negative"), feature = "app"))]
    {
        match crate::board::Board::claim() {
            Ok(board) => crate::application::main(board),
            Err(_) => {
                crate::kprintln!("!! Board 已被获取（Board::claim 只允许成功一次）");
                crate::console::halt()
            }
        }
    }
    #[cfg(all(
        not(feature = "iwdg-negative"),
        not(feature = "app"),
        feature = "selftest"
    ))]
    {
        // M1-4 故障注入（仅专用构建，见 `Cargo.toml` 的 `m1-fault-inject-*`）：
        // 刻意触发一个不可恢复的故障，用于验证「故障处理器打印 + 现场记录」路径。
        // 这两个开关会克制后续 selftest：因为故障会停机（`console::halt`）。
        #[cfg(feature = "m1-fault-inject-bus")]
        {
            crate::kprintln!("[m1-fault-inject] 触发 BusFault：读未映射地址 0x6000_0000");
            // SAFETY: 故意访问未映射地址；预期结果是 BusFault → FAIL-FAST + 停机。
            unsafe {
                let p = 0x6000_0000 as *const u32;
                let v = core::ptr::read_volatile(p);
                crate::kprintln!("!! 未触发 BusFault（读回 {:#x}）", v);
            }
            crate::console::halt()
        }
        #[cfg(all(feature = "m1-fault-inject-usage", not(feature = "m1-fault-inject-bus")))]
        {
            crate::kprintln!("[m1-fault-inject] 触发 UsageFault：执行永久未定义指令 UDF");
            // SAFETY: 故意执行未定义指令；预期 UsageFault(UNDEFINSTR) → FAIL-FAST + 停机。
            unsafe {
                core::arch::asm!(".short 0xde00", options(noreturn));
            }
        }
        #[cfg(feature = "m1-fault-inject-hard")]
        {
            crate::kprintln!("[m1-fault-inject] 触发 HardFault：先关掉 USGFAULTENA，再执行 UDF（故障升级）");
            // 关 SHCSR.USGFAULTENA（bit18）→ UDF 不能被 UsageFault 处理器接住 → 升级为 HardFault
            // （HFSR.FORCED=1）。用来看 HardFault 处理器的打印与「压栈 PC」记录是否可用。
            const SHCSR: *mut u32 = 0xE000_ED24 as *mut u32;
            // SAFETY: SHCSR 是 System Handler Control and State Register（内核私有）。
            unsafe {
                let v = core::ptr::read_volatile(SHCSR);
                core::ptr::write_volatile(SHCSR, v & !(1 << 18));
                core::arch::asm!(".short 0xde00", options(noreturn));
            }
        }
        #[cfg(not(any(feature = "m1-fault-inject-bus", feature = "m1-fault-inject-usage")))]
        crate::selftest::start()
    }
    #[cfg(all(
        not(feature = "iwdg-negative"),
        not(feature = "app"),
        not(feature = "selftest"),
        feature = "realtime"
    ))]
    {
        crate::realtime::start()
    }
    #[cfg(all(
        not(feature = "iwdg-negative"),
        not(feature = "app"),
        not(feature = "selftest"),
        not(feature = "realtime"),
        feature = "skyward-mini"
    ))]
    {
        // SKYWARD Mini：只启动内核调度器。Flight 作为上层应用在此配置之上接入。
        crate::tasks::start_scheduler()
    }
    #[cfg(all(
        not(feature = "iwdg-negative"),
        not(feature = "app"),
        not(feature = "selftest"),
        not(feature = "realtime"),
        not(feature = "skyward-mini")
    ))]
    {
        crate::demo::start()
    }
}

/// 本次构建的时钟声明（ARCH-PORT-001 S1）。
///
/// - 有 Board 的构建：`board::CLOCK`（**唯一时钟事实源**，`boards/<board>/config.rs` 声明）；
/// - 无 Board 的构建（selftest / realtime / negative / demo）：平台 `DEFAULT_CLOCK`
///   （取值与改造前的平台常量一致）。
///
/// `pub(crate)`：自测（`selftest::check_h7_clock`）要按**同一个声明**校验实测时钟树，
/// 否则板级声明与平台默认值不同时会误判（且恢复也可能落到另一档频率上）。
pub(crate) fn boot_clock() -> crate::platform::config::ClockSpec {
    // RT-02.7 排查期开关：`h743-clk64` 强制 H743 构建用平台默认的 64 MHz（HSE→PLL1）时钟。
    // 用途：板上 `boards/XHH743/config.rs` 的 `CLOCK` 被改成 400 MHz 做提频试验时，
    // 仍要能跑"64 MHz 结构优化基线"的测量与回归 —— 不改用户改过的板级文件，只在构建层覆盖。
    #[cfg(feature = "h743-clk64")]
    {
        return crate::platform::current::DEFAULT_CLOCK;
    }
    #[cfg(not(feature = "h743-clk64"))]
    {
        #[cfg(any(
            feature = "board-kestrel-f405",
            feature = "board-qemu-mock",
            feature = "board-xh-h743"
        ))]
        {
            crate::board::CLOCK
        }
        #[cfg(not(any(
            feature = "board-kestrel-f405",
            feature = "board-qemu-mock",
            feature = "board-xh-h743"
        )))]
        {
            crate::platform::current::DEFAULT_CLOCK
        }
    }
}

/// M2 回归自检：tick 周期是否与平台声明的频率一致。
///
/// 只有平台提供宿主参考时钟时才做数值比对（ARM 半主机 `SYS_ELAPSED`）。
/// RISC-V QEMU `virt` 没有可用的同类接口，于是**明确跳过**而不是伪造通过。
#[cfg(not(feature = "skyward-mini"))]
fn timing_check() {
    let Some(t0_ns) = crate::platform::host_nanoseconds() else {
        crate::kprintln!("{}", M2_HOST_CLOCK_UNAVAILABLE);
        return;
    };
    let t0_ticks = time::ticks();
    // 忙等而不是 wfi：测的是定时器本身的真实周期，不让睡眠推迟观测。
    while time::elapsed_ticks(t0_ticks) < SAMPLE_TICKS {
        core::hint::spin_loop();
    }
    let t1_ns = crate::platform::host_nanoseconds().unwrap_or(t0_ns);
    let elapsed_ticks = time::elapsed_ticks(t0_ticks);
    let elapsed_ns = t1_ns.wrapping_sub(t0_ns);

    crate::kprintln!("{}", RULE_LIGHT);
    crate::kprintln!("{}", M2_CHECK_TITLE);
    crate::kprintln!("{}", SampleTicks { ticks: elapsed_ticks });
    crate::kprintln!("{}", HostNanos { ns: elapsed_ns });

    let period_ns = if elapsed_ticks == 0 {
        0
    } else {
        elapsed_ns / elapsed_ticks as u64
    };
    let target_ns = 1_000_000_000u64 / time::ticks_per_second().max(1) as u64;
    crate::kprintln!("{}", Period { period_ns, target_ns: target_ns as u32 });

    let deviation_bp = if elapsed_ticks == 0 {
        u32::MAX
    } else {
        let diff = period_ns.abs_diff(target_ns);
        ((diff * 10_000) / target_ns) as u32
    };
    crate::kprintln!("{}", Deviation { whole: deviation_bp / 100, frac: deviation_bp % 100 });

    let total_ticks = time::ticks();
    let pendsv = arch::switch::entered_count();
    crate::kprintln!("{}", TotalTicks { ticks: total_ticks });
    crate::kprintln!("{}", PendsvCount { pendsv });

    if deviation_bp <= MAX_DEVIATION_BP {
        crate::kprintln!("{}", TimingOk { percent: MAX_DEVIATION_BP / 100 });
    } else {
        crate::kprintln!("{}", TimingSuspect { percent: MAX_DEVIATION_BP / 100 });
        crate::kprintln!("{}", SuspectHintHz { hz: time::ticks_per_second() });
        crate::kprintln!("{}", HINT_TICK_HZ_MERGED);
        crate::kprintln!("{}", HINT_RETEST_200HZ);
        crate::kprintln!("{}", HINT_CHECK_CLOCK);
    }

    // 中断入口计数与 tick 的差距来自"置位型请求"的合并：下界 tick-1、上界 tick+1。
    let lower = total_ticks.saturating_sub(1);
    let upper = total_ticks.saturating_add(1);
    if total_ticks > 0 && pendsv >= lower && pendsv <= upper {
        crate::kprintln!("{}", ReschedOk { tick: total_ticks, pendsv });
    } else {
        crate::kprintln!("{}", ReschedSuspect { tick: total_ticks, pendsv });
        crate::kprintln!("{}", HINT_CHECK_PENDSV);
    }
}

/// 把一块静态栈 + 一个入口 + 一个固定优先级注册成就绪任务。
///
/// 返回 `false` 表示任务表已满/槽位被占用（结构性错误，调用方应在启动日志里
/// 体现出来，而不是静默继续）。
pub fn spawn<const WORDS: usize>(
    index: usize,
    name: &'static str,
    priority: u8,
    stack: &'static TaskStack<WORDS>,
    entry: extern "C" fn() -> !,
) -> bool {
    let initial = stack.prepare(entry);
    let task = Task::new(
        index as u16,
        name,
        priority,
        initial.context(),
        stack.lower_bound(),
        stack.upper_bound(),
    );
    sched::register(index, task)
}

/// 空闲任务的入口：没有其他就绪任务时执行 `wfi`，等待下一个中断。
///
/// 空闲任务优先级恒为 0，永远就绪 —— 它保证就绪位图不会为空，调度器总有人可跑。
pub extern "C" fn idle_entry() -> ! {
    loop {
        // K10 tickless：能重编程就把节拍定时器改成"下一个截止时刻再响"，然后 `wfi`；
        // 醒来后补记被跨过的拍数（端口不支持时 `prepare()` 返回 `None`，退化为逐拍节拍）。
        let programmed = crate::kernel::tickless::prepare();
        arch::cpu::idle();
        if let Some(n) = programmed {
            crate::kernel::tickless::resume(n);
        }
    }
}

/// 选定最高优先级就绪任务并进入调度；永不返回。
///
/// # Safety
///
/// 由 [`spawn`] 注册的每个上下文都必须指向对应端口的合法初始帧；`start_first`
/// 只会选中已注册任务中的一个。
pub fn start_scheduler() -> ! {
    let (index, context) = sched::start_first();
    debug_assert!(context != 0, "{}", ASSERT_FRAME_BOTTOM);
    let _ = index;
    // SAFETY: 见函数文档；`context` 来自端口 `prepare` 产生的合法初始上下文。
    unsafe { arch::task::start_first_task(context) }
}
