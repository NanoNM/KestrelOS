//! QEMU `virt` 平台适配（RISC-V RV32IMAC，机器模式，单 hart）。
//!
//! # 这是什么"板子"
//!
//! QEMU 的 `virt` 通用 RISC-V 虚拟机，`-M virt -bios none -kernel <elf>` 直接
//! 从 RAM 基址开始执行我们的镜像（没有 OpenSBI、没有 S-mode 固件）。它**不是**
//! 任何真实 RISC-V 芯片的板级模型：内存映射、定时器地址、timebase、串口全来自
//! QEMU 的 `hw/riscv/virt.c`。在这里跑通只说明"RV32 机器模式的通用机制正确"，
//! 不能说明任何真实硬件已完成适配。
//!
//! # 本文件放什么
//!
//! 只放"这台机器的事实"和"把事实告诉谁"：
//!
//! - 内存/外设地址与 timebase 频率（每个都带出处）；
//! - 目标 tick 频率与由此算出的定时器间隔（[`TIMER_INTERVAL_TICKS`]）；
//! - [`init`]：注册内核钩子 → 注入 tick 频率 → 配置陷阱向量 → 装填定时器 →
//!   使能 `mie.MTIE` 与 `mstatus.MIE`；
//! - [`host_nanoseconds`]：本平台没有宿主参考时钟，诚实地返回 `None`。
//!
//! 不放任何调度策略、不放陷阱入口（在 `arch::riscv32::switch`）。寄存器操作
//! 全部在 `arch::riscv32::cpu` 里，本文件只按值传参。
//!
//! # 地址事实（来源：QEMU 11.1.0 `hw/riscv/virt.c` / `include/hw/riscv/virt.h`）
//!
//! | 对象 | 地址 | 说明 |
//! | --- | --- | --- |
//! | DRAM | `0x8000_0000` 起 | `-bios none -kernel` 把镜像装到此处并从 `0x8000_0000` 开始执行 |
//! | CLINT | `0x0200_0000` | `mtime` 在 `+0xBFF8`，hart0 的 `mtimecmp` 在 `+0x4000`（每 hart 8 字节） |
//! | UART0 | `0x1000_0000` | 16550A，见 `arch::riscv32::console` |
//! | syscon (test finisher) | `0x0010_0000` | 写 `0x5555` 成功退出 / `0x3333` 失败；`console::exit` 已使用 |
//! | timebase | 10 MHz | `VIRT_CLINT_TIMEBASE_FREQ` = `10000000`，与 CPU 主频无关 |
//!
//! # 为什么 timebase 是 10 MHz 而不是"CPU 频率"
//!
//! CLINT 的 `mtime` 由 QEMU 的虚拟时钟驱动，固定 10 MHz（`VIRT_CLINT_TIMEBASE_FREQ`）。
//! 它**不是** `-cpu` 的时钟频率，也不随 TCG 的指令吞吐变化 —— QEMU 按
//! "虚拟纳秒 / 100"推进 `mtime`。所以这里算 tick 间隔用的是 timebase，而不是
//! 某个"主频"。Cortex-M 端口的 SysTick 用的是 25 MHz 核心时钟，两者是完全不同
//! 的定时器模型：一个是**递增到比较点**的 64 位计数器，一个是**递减到 0 重装**
//! 的 24 位计数器。把 Cortex-M 的 reload 公式照搬过来会得到一个毫秒级都不对的
//! 节拍，而这正是 `platform`/`arch` 分层要挡住的那类错误。
//!
//! # 已知的仿真器行为（实测记录见 `docs/riscv-port-log.md`）
//!
//! QEMU 的 `mtime` 由宿主事件循环推进，`wfi` 会让 vCPU 线程睡到下一个定时器
//! 事件。空闲任务用 `wfi`，所以 CPU 空闲时 QEMU 不会空转；系统 tick 仍按
//! 10 MHz timebase 的虚拟时间推进。自测里所有"tick 数"判据（延时 5..=6 tick、
//! 阻塞超时 3..=4 tick 等）都依赖"每一拍都真的被交付"：本端口在每次定时器
//! 陷阱里把 `mtimecmp` 推进一个完整间隔（[`crate::arch::riscv32::cpu`] 的
//! `rearm_timer`），不做补偿、不丢拍（除非中断被屏蔽超过一个 tick 周期）。
//! 200 Hz（间隔 50 000 个 `mtime` 计数 = 5 ms）远大于 QEMU 单次陷阱处理的
//! 开销，实测逐拍交付。

use crate::arch::riscv32::cpu;
use crate::kernel::time;

// ---------------------------------------------------------------------------
// 平台事实
// ---------------------------------------------------------------------------

/// 平台显示名（启动横幅用）。
/// 核心时钟频率：QEMU `virt` 模型没有可对时的真实主频（定时基准是 10 MHz 的 `mtime`），
/// 这里给出模型占位值；[`cycles`] 返回 `None`，不在本平台做周期级测量。
pub const CORE_CLOCK_HZ: u32 = 1_000_000_000;

/// 当前实际核心时钟（Hz）：本平台没有运行时时钟切换 → 等于 [`CORE_CLOCK_HZ`]。
#[inline]
pub fn core_clock_hz() -> u32 {
    CORE_CLOCK_HZ
}

/// CPU 周期计数器：本平台不提供（QEMU 下周期计数不可靠）→ `None`。
pub fn cycles() -> Option<u32> {
    None
}

/// 控制台后端：本平台选用 `16550 UART 轮询写`（纯抽象选择；实现在 `console.rs` / 对应架构端口）。
pub const CONSOLE: crate::platform::ConsoleBackend = crate::platform::ConsoleBackend::Uart;

pub const ARCH_DESCRIPTION: &str = "RISC-V RV32IMAC / QEMU virt (M-mode)";

/// 代码区基址（RISC-V 目前没有非特权任务；保留同名常量维持平台接口一致）。
pub const FLASH_MPU_BASE: usize = 0x8000_0000;
/// 代码区 MPU/PMP 覆盖大小（同上，仅占位）。
pub const FLASH_MPU_BYTES: usize = 4 * 1024 * 1024;

/// 引脚标号解析：QEMU 仿真平台没有 GPIO 外设，任何引脚都解析不到
/// → 永远返回 `None`。用户代码（例 `user/led.rs`）据此自动跳过寄存器操作。
pub fn resolve(_pin: crate::platform::Pin) -> Option<crate::platform::PinMap> {
    None
}

/// DRAM 基址。镜像被加载到这里并从 `_start` 开始执行。
pub const RAM_BASE: usize = 0x8000_0000;

/// 链接脚本使用的 RAM 长度（16 MiB）。QEMU `virt` 默认 128 MiB，我们只用开头
/// 一小段：8 个 4 KiB 任务栈 + 引导栈 + 代码/数据远小于 16 MiB。
pub const RAM_LENGTH: usize = 16 * 1024 * 1024;

/// CLINT 基址（QEMU virt）。
pub const CLINT_BASE: usize = 0x0200_0000;

/// `mtime`（64 位只读递增计数器）的 MMIO 地址：CLINT + `0xBFF8`。
pub const MTIME_ADDR: usize = CLINT_BASE + 0xBFF8;

/// hart0 的 `mtimecmp`（64 位比较寄存器）的 MMIO 地址：CLINT + `0x4000`。
///
/// 每个 hart 占 8 字节：hart *n* 的在 `CLINT_BASE + 0x4000 + 8 * n`。本端口只
/// 用 hart0。
pub const MTIMECMP0_ADDR: usize = CLINT_BASE + 0x4000;

/// CLINT 时基频率：10 MHz（QEMU `VIRT_CLINT_TIMEBASE_FREQ`）。
///
/// 仅对 QEMU virt 成立。真实芯片/板子的 `mtime` 频率来自设备树
/// `riscv,timebase-frequency` 或 SoC 手册，必须重新核实。
pub const TIMEBASE_HZ: u64 = 10_000_000;

/// 目标系统节拍频率：200 Hz（1 tick = 5 ms）。
///
/// 这是**平台的设计选择**，不是硬件事实：内核通过
/// `time::set_ticks_per_second` 获得换算基准，不硬编码它。取 200 的理由与
/// Cortex-M 端口一致 —— 对 QEMU 的定时器交付速率留足余量（每拍 50 000 个
/// `mtime` 计数，陷阱处理只占很小一部分），延时/超时精度 5 ms 对演示与自测
/// 判据足够。真实硬件上可以提高到 1 kHz 或更高，只需改这个常量并重新实测。
pub const TARGET_TICK_HZ: u32 = 200;

/// 一个系统 tick 对应的 `mtime` 计数增量：`TIMEBASE_HZ / TARGET_TICK_HZ`
/// = `10_000_000 / 200` = `50_000`。
pub const TIMER_INTERVAL_TICKS: u32 = (TIMEBASE_HZ / TARGET_TICK_HZ as u64) as u32;

// 编译期核对：timebase 必须能被 tick 频率整除（否则长期会漂移），且间隔要装得进
// `u32`、非零。改 [`TARGET_TICK_HZ`] 时这里会先拦住不合法的取值。
const _: () = assert!(TIMEBASE_HZ % TARGET_TICK_HZ as u64 == 0);
const _: () = assert!(TIMER_INTERVAL_TICKS != 0);
const _: () = assert!(TIMER_INTERVAL_TICKS <= u32::MAX / 2);

/// UART0 基址（转发自 `arch::riscv32::console`；出处见该模块文档）。
pub use crate::arch::riscv32::console::{UART0_BASE, UART_LSR, UART_THR};

// ---------------------------------------------------------------------------
// 初始化
// ---------------------------------------------------------------------------

/// 平台初始化：注册端口钩子、注入 tick 频率、启动节拍定时器。永不返回、不阻塞。
///
/// # 顺序（不可颠倒）
///
/// 1. **先**把三个函数指针注册进 `kernel::port`：`request_switch`、`irq_save`、
///    `irq_restore`。定时器一旦使能就会进入内核调度记账，需要请求切换时内核会
///    调用这些钩子 —— 未安装时请求只会触发 debug 断言并被丢弃；
/// 2. `time::set_ticks_per_second(200)`：内核据此把 tick 换算成毫秒（不硬编码）；
/// 3. `mtvec ← trap_entry`：必须先于任何中断使能，否则第一个定时器中断会跳到
///    复位值（未定义）上去取指；
/// 4. `init_timer(...)`：记录 CLINT 地址与间隔，并把第一个比较点设为
///    `mtime + 50_000`；
/// 5. `mie.MTIE = 1`：使能机器定时器中断源；
/// 6. `mstatus.MIE = 1`：全局放行。从这一刻起 tick 开始交付。
///
/// 调用时运行在引导栈（`_start` 设置的 `_stack_top`）上、机器模式、中断关闭。
/// 平台默认时钟声明（无 Board 的构建）。
///
/// ARCH-PORT-001 S1：本平台核心时钟与 CLINT 时基（10 MHz）由 QEMU 模型固定，因此
/// `hse_hz`/`sysclk_hz` 不参与配置；只消费 `tick_hz`（并校验其整除 10 MHz 时基）。
pub const DEFAULT_CLOCK: crate::platform::config::ClockSpec = crate::platform::config::ClockSpec {
    hse_hz: 0,
    sysclk_hz: 0,
    tick_hz: TARGET_TICK_HZ,
};

/// 平台初始化（旧入口，等价于 `init_with(&DEFAULT_CLOCK)`）。
pub fn init() {
    init_with(&DEFAULT_CLOCK)
}

/// 平台初始化：注册端口钩子、注入 tick 频率、启动节拍定时器。不阻塞。
///
/// ARCH-PORT-001 S1：接受板级 [`ClockSpec`]，只使用 `tick_hz`（`hse_hz`/`sysclk_hz` 被忽略，
/// 因为 QEMU virt 的时基由模型固定为 10 MHz）；tick 必须整除时基，否则明确报错停机。
///
/// 调用时运行在引导栈（`_start` 设置的 `_stack_top`）上、机器模式、中断关闭。
pub fn init_with(spec: &crate::platform::config::ClockSpec) {
    // 1. 内核 ↔ 端口的函数指针契约。
    crate::kernel::port::install(
        cpu::request_switch,
        cpu::irq_save,
        cpu::irq_restore,
    );

    // 板级 tick 必须整除 CLINT 时基（10 MHz）且间隔装得进 u32；
    // 否则明确报错停机（不静默用错节拍）。
    let tick = spec.tick_hz;
    let interval = if tick != 0 && TIMEBASE_HZ % tick as u64 == 0 {
        (TIMEBASE_HZ / tick as u64) as u32
    } else {
        0
    };
    if spec.validate().is_err() || interval == 0 || interval > u32::MAX / 2 {
        crate::kprintln!(
            "!! 时钟配置不被 QEMU virt (RISC-V) 平台支持（tick_hz={}）：tick 必须整除 10 MHz 时基",
            tick
        );
        crate::console::halt()
    }

    // 2. 时间语义的换算基准（平台注入，内核不硬编码）。
    time::set_ticks_per_second(tick);

    // 3. 陷阱向量：direct 模式，指向 arch 层的 trap_entry。
    cpu::init_trap_vector();

    // 4. 机器定时器：地址与间隔由本平台给出，架构层只按值装填。
    cpu::init_timer(MTIME_ADDR, MTIMECMP0_ADDR, interval);

    // 5/6. 先开中断源、再开全局中断。
    cpu::enable_timer_interrupt();
    cpu::enable_global_interrupts();
}

// ---------------------------------------------------------------------------
// 宿主参考时钟
// ---------------------------------------------------------------------------

/// 宿主参考时钟：本平台**没有**可用的同类接口，返回 `None`。
///
/// # 为什么不像 Cortex-M 那样做数值比对
///
/// Cortex-M 端口能拿到宿主纳秒数是因为 QEMU 的 ARM 半主机实现了 `SYS_ELAPSED`。
/// RISC-V 的 `virt` 机器没有什么等价的"读宿主时钟"指令：`rdtime` 读的就是被
/// 测对象 `mtime` 自己（拿它和 tick 对比是同义反复，什么也验证不了），而
/// `-bios none` 下也没有 SBI/固件调用可用。
///
/// 所以这里诚实地返回 `None`：`runtime::timing_check` 会打印
/// "本平台无宿主参考时钟，跳过时序数值对比"并继续，**不会**把没测到的东西
/// 报告成通过。tick 是否被逐拍交付，由自测套件里那些"延时 N tick 实际经过
/// N..=N+1 tick"的判据间接验证。
pub fn host_nanoseconds() -> Option<u64> {
    None
}
