//! QEMU `mps2-an386` 平台适配。
//!
//! # 这是什么板子
//!
//! ARM MPS2（Microcontroller Prototyping System 2）的 FPGA 镜像，对应应用笔记
//! AN386 描述的 Cortex-M4 配置。QEMU 把它作为"通用 Cortex-M4"模型提供，
//! 适合开发与 Cortex-M 架构本身相关的东西（异常、上下文切换、SysTick）。
//!
//! **它不是 STM32F405 的板级模型。** 内存映射、时钟树、外设地址、启动流程都
//! 不一样。在这里跑通只能说明"Cortex-M4 通用机制正确"，不能说明 STM32 适配
//! 已完成（见交接文档 §11、§12.7 的支持状态表）。
//!
//! # 本文件放什么
//!
//! 只放"这台机器的事实"和"把事实告诉谁"：
//!
//! - 时钟频率常量（每个都带源码出处）；
//! - 目标 tick 频率与由此算出的重装值；
//! - 平台初始化过程（一次性取得外设、注入参数、配置优先级、启动定时器）；
//! - 开发期时间自检用的半主机调用。
//!
//! 不放任何调度策略、不放与具体硬件无关的通用逻辑 —— 那些属于内核。

use cortex_m::asm::semihosting_syscall;
use cortex_m::peripheral::Peripherals;

use crate::arch::armv7m;
use crate::kernel::time;
use crate::text;

// ---------------------------------------------------------------------------
// 时钟事实
// ---------------------------------------------------------------------------

/// QEMU `mps2-an386` 的 Cortex-M4 核心时钟，单位 Hz。
///
/// # 来源（已核实，不是猜的）
///
/// QEMU v11.1.0 源码 `hw/arm/mps2.c`：
///
/// ```c
/// /* Main SYSCLK frequency in Hz */
/// #define SYSCLK_FRQ 25000000
///     ...
///     mms->sysclk = clock_new(OBJECT(machine), "SYSCLK");
///     clock_set_hz(mms->sysclk, SYSCLK_FRQ);
///     ...
///     qdev_connect_clock_in(armv7m, "cpuclk", mms->sysclk);
/// ```
///
/// `cpuclk` 就是 Cortex-M 核心时钟，也是 SysTick 在 `CLKSOURCE = 1`（Core）
/// 时的计数来源。
///
/// # 适用范围（重要）
///
/// **仅对 QEMU MPS2 AN386 模型成立。** 真实芯片上这个值来自时钟树：
///
/// - STM32F405：SysTick 用 HCLK，常见配置 168 MHz，但取决于 RCC 配置；
/// - STM32H743：SysTick 用 CPU 时钟（Cortex-M7），可达 400+ MHz，且 H7 的
///   时钟树比 F4 复杂得多；
/// - 雅特力各系列：各不相同。
///
/// 移植到任何真实板子时必须**重新核实**，绝不能沿用这个常量。沿用后的症状不是
/// 崩溃，而是所有时间相关的量按比例偏大或偏小 —— 那种要靠测量才能发现的错误。
pub const CORE_CLOCK_HZ: u32 = 25_000_000;

/// 当前实际核心时钟（Hz）：本平台没有运行时时钟切换 → 等于 [`CORE_CLOCK_HZ`]。
#[inline]
pub fn core_clock_hz() -> u32 {
    CORE_CLOCK_HZ
}

/// 目标系统节拍频率，单位 Hz（即 1 ms 一个 tick）。
///
/// # 这是设计目标，不是硬件事实
///
/// 1 kHz 是 RTOS 常见的默认选择：1 ms 的调度粒度对多数控制类应用够用，而中断
/// 开销（约 1~2 µs）占 CPU 时间的比例仍然很低（25 MHz 下约 0.005%）。
///
/// 这个值可以按需调整：
///
/// - 降低到 100 Hz：中断更少，但延时/超时精度降到 10 ms；
/// - 提高到 10 kHz：精度提高，但中断开销上升，且 SysTick 的 24 位计数器在
///   较低主频下可能装不下一个周期（例如 1 MHz 时钟下 10 kHz 需要 100 个计数，
///   没问题；但 32 kHz 时钟下就装不下）。
///
/// 改这个值只需要重新审阅 [`reload_value`] 的边界检查，无需改动内核 ——
/// 内核通过 [`time::set_ticks_per_second`] 获得换算基准。
///
/// # 已实测的限制：本 QEMU 机型无法在 1 kHz 下逐拍交付（重要）
///
/// 这是本机型的**仿真限制**，不是本项目的配置错误。实测数据（QEMU 11.1.0，
/// macOS x86_64，只有 TCG 加速可用）：
///
/// 1. 用 `-trace enable=systick_timer_tick` 从外部观察定时器事件：4 秒内
///    3999 次事件 / 3.997 s = **1000.1 Hz**。这说明 25 MHz 核心时钟与
///    reload = 24999 都是正确的。
/// 2. 但在客户机记下 1000 个 tick 的同一段时间里，定时器实际发生了 **1624**
///    次事件。也就是说约 38% 的事件没有各自变成一次 SysTick 异常：SysTick 的
///    pending 位只有一位，客户机来不及处理时事件会合并，客户机数到的 tick 因此
///    偏少，表现为"周期偏长"。
/// 3. 频率扫描（同一份代码，只改本常量，每次跑 4 秒）：
///
///    | 目标频率 | 定时器事件率 | 客户机实测偏差 |
///    |---------|-------------|--------------|
///    | 100 Hz  | 97.2 /s     | 0.22%        |
///    | 200 Hz  | 195.0 /s    | 0.07%        |
///    | 500 Hz  | 487.1 /s    | 2.34%        |
///    | 1000 Hz | 975.0 /s    | 约 50%       |
///
/// 结论：**≤ 200 Hz 时 QEMU 能逐拍交付，1 kHz 时不能。** 因此当前常量取
/// **200 Hz**，M2 自检会打印 `节拍时序正常`；若把本常量改回 1_000，自检会打印
/// `M2: TICK TIMING SUSPECT` —— 那是本机型上的预期结果，不是回归（交接文档
/// M2 小节记录了两种输出的原文）。
///
/// 为什么 1 kHz 仍是"设计目标"而不是永久放弃：真实芯片上定时器中断由硬件直接
/// 送达内核，没有主机事件循环这一层，不存在这种交付损失。QEMU 上取 200 只是让
/// **验收判据能在仿真器上通过**；把 200 当成产品参数反而会让真实硬件的调度粒度
/// 无谓地变粗。**该常量在当前构建里表达的是"仿真器能验证的值"，设计意图仍是
/// 1 kHz（乃至更高）。**
pub const TARGET_TICK_HZ: u32 = 200;

/// SysTick 重装值：计数器从此值递减到 0 时产生一次事件。
///
/// # 计算
///
/// ```text
/// 重装值 = 核心时钟 / 目标节拍频率 − 1
///        = 25_000_000 / 200 − 1
///        = 124_999
/// ```
///
/// 减 1 是因为计数器"从 reload 递减到 0"共经历 reload + 1 个时钟周期。
///
/// > 历史注记：本常量曾为 `TARGET_TICK_HZ = 1_000`（reload = 24_999）。因 QEMU
/// > 在 1 kHz 下无法逐拍交付（见 [`TARGET_TICK_HZ`] 的实测数据），当前值取 200。
/// > **修改 [`TARGET_TICK_HZ`] 时必须同步更新这里算出的数字**，否则下一位读者
/// > 会以为配置错了。
///
/// # 边界检查（编译期完成）
///
/// SysTick 的计数器是 **24 位**，最大重装值 `0x00FF_FFFF` = 16_777_215。
/// 当前值 124_999 远低于上限，安全。
///
/// 但如果将来把 [`TARGET_TICK_HZ`] 降得太低、或者平台核心时钟太高，就可能溢出。
/// 这里的 `assert!` 在 `const fn` 中求值，**编译期**就会失败，不会等到运行时
/// 才发现节拍不对。同时检查 `reload >= 1`：若核心时钟低于目标节拍频率，除法
/// 结果会是 0，减 1 后回绕成天文数字，必须拦住。
///
/// 溢出时的解法（三选一，都需重新验证计时）：
/// 1. 降低 [`TARGET_TICK_HZ`]；
/// 2. 改用 SysTick 的 8 分频参考时钟（`CLKSOURCE = 0` 时部分实现可配分频）；
/// 3. 换用芯片的通用定时器（TIMx），它通常是 16/32 位，但需要平台自己实现
///    中断路由与初始化 —— 届时 tick 源不再属于 `arch::armv7m`，而是平台层。
pub const fn reload_value() -> u32 {
    assert!(CORE_CLOCK_HZ >= TARGET_TICK_HZ, "{}", text::ASSERT_CLOCK_TOO_LOW);
    let reload = CORE_CLOCK_HZ / TARGET_TICK_HZ - 1;
    assert!(reload <= 0x00FF_FFFF, "{}", text::ASSERT_RELOAD_TOO_BIG);
    assert!(reload >= 1, "{}", text::ASSERT_RELOAD_MIN);
    reload
}

// ---------------------------------------------------------------------------
// 平台初始化
// ---------------------------------------------------------------------------

/// 平台默认时钟声明（无 Board 的构建）。
///
/// ARCH-PORT-001 S1：本平台核心时钟固定 25 MHz（QEMU 模型），因此 `hse_hz`/`sysclk_hz`
/// 不参与配置；只消费 `tick_hz`（作为节拍频率并校验其整除 25 MHz）。
pub const DEFAULT_CLOCK: crate::platform::config::ClockSpec = crate::platform::config::ClockSpec {
    hse_hz: 0,
    sysclk_hz: 0,
    tick_hz: TARGET_TICK_HZ,
};

/// 平台初始化（旧入口，等价于 `init_with(&DEFAULT_CLOCK)`）。
pub fn init() {
    init_with(&DEFAULT_CLOCK)
}

/// 平台初始化：安装内核钩子 → 设节拍频率 → 打开 MPU/FPU → 配中断优先级 → 启动 SysTick。
///
/// 初始化 QEMU `mps2-an386` 平台：节拍（按板级 `tick_hz`）、中断优先级、SysTick。
///
/// # 调用顺序（不可颠倒）
///
/// 1. 取得 Cortex-M 核心外设（只能成功一次）；
/// 2. 把节拍频率注入内核 —— 必须在 `on_tick()` 可能被调用之前完成，否则
///    `millis()` 会按"未配置"返回 0；
/// 3. 配置 SysTick/PendSV 优先级 —— 必须在使能 SysTick 中断之前完成；
/// 4. 配置并启动 SysTick —— 从这一刻起中断开始周期性发生。
///
/// # 关于 `Peripherals::take().unwrap()`
///
/// `take()` 全局只能成功一次，第二次返回 `None`。本项目规定只在这里取一次，
/// 之后以参数形式传给架构层，避免多处 `unwrap()` 埋下运行时 panic。
///
/// 这里确实用了 `unwrap()`：如果它返回 `None`，说明有第二处代码也取了核心外设，
/// 那是启动流程的结构性错误，没有任何合理的运行期补救手段。`panic-halt` 会让
/// 固件停在原地 —— 比继续跑一个配置错乱的系统要好。
///
/// # 返回后放弃外设所有权是安全的
///
/// 函数结束时 `Peripherals` 结构体会被 drop，但 `SYST`/`SCB` 只是零大小的寄存器
/// 访问代理，drop 不会写任何寄存器，也不会关闭已配置的定时器。中断会继续按
/// 配置触发。
/// ARCH-PORT-001 S1：接受板级 [`ClockSpec`]（只使用 `tick_hz`；`hse_hz`/`sysclk_hz` 被忽略，
/// 因为 QEMU mps2-an386 的核心时钟由模型固定为 25 MHz）。tick 必须整除核心时钟。
pub fn init_with(spec: &crate::platform::config::ClockSpec) {
    let mut cp: Peripherals = Peripherals::take().expect(text::ASSERT_PERIPHERALS_TAKEN);

    // 先安装内核对端口的函数指针契约（请求切换 + 临界区），再启动任何中断。
    // 顺序很重要：SysTick 一旦使能就会进入内核调度记账，而调度器可能在需要时
    // 请求切换 —— 钩子未安装时该请求只会触发 debug 断言并被丢弃。
    crate::kernel::port::install(
        armv7m::cpu::request_switch,
        armv7m::cpu::irq_save,
        armv7m::cpu::irq_restore,
    );
    // M2-05：与 STM32F4 平台一致的上下文判别钩子（QEMU ARM 同属 ARMv7-M）。
    crate::kernel::port::install_in_isr(armv7m::irq::in_isr);

    // 板级时钟声明必须给出能被 25 MHz 整除的 tick；否则明确报错停机（不静默用错节拍）。
    if spec.validate().is_err() || spec.tick_hz == 0 || CORE_CLOCK_HZ % spec.tick_hz != 0 {
        crate::kprintln!(
            "!! 时钟配置不被 QEMU mps2-an386 平台支持（tick_hz={}）：tick 必须整除 25 MHz",
            spec.tick_hz
        );
        crate::console::halt()
    }

    // 先注入换算基准：内核据此把 tick 换算成毫秒。
    // 内核不硬编码 1000，因为节拍频率是平台/板选择（见 TARGET_TICK_HZ 文档）。
    time::set_ticks_per_second(spec.tick_hz);

    // M7 切片：打开 MPU（PRIVDEFENA）与 MemManage。实测 MPU_TYPE=0x800（8 个区域）。
    // 打开后对既有特权访问行为中性（未被区域覆盖的地址走默认映射），护栏由
    // `arch::armv7m::mpu::arm_no_access_guard` 按需安装（负向测试 / 将来按任务安装）。
    // 放在节拍源启动之前：保证从第一拍起任何越权都进入 MemManage。
    // K9：打开硬件 FPU（CPACR）+ 急切换浮点上下文策略（FPCCR 清 ASPEN/LSPEN）。
    armv7m::cpu::enable_fpu();
    armv7m::mpu::init();

    // 优先级先于使能：见 arch::armv7m::init_interrupt_priorities 的说明。
    armv7m::init_interrupt_priorities(&mut cp.SCB);

    // 启动节拍。reload 由本平台按自己的时钟算出，架构层只负责按值配置，
    // 不知道 25 MHz 这件事 —— 这正是分层的目的。
    armv7m::init_tick_timer(&mut cp.SYST, (CORE_CLOCK_HZ / spec.tick_hz).saturating_sub(1));
}

// ---------------------------------------------------------------------------
// 开发期时间自检（半主机）
// ---------------------------------------------------------------------------

/// 半主机调用号：`SYS_ELAPSED`。
///
/// 定义于 ARM 半主机规范；`cortex-m-semihosting` 的 `nr` 模块虽定义了同名常量，
/// 但没有为它提供安全封装，所以这里直接用数值并注明出处。
const SYS_ELAPSED: u32 = 0x30;

/// 读取 QEMU 宿主的单调时钟，单位纳秒（完整 64 位）。
///
/// # 这个值是什么
///
/// `SYS_ELAPSED` 由 QEMU 实现为"从模拟开始到现在的宿主单调时间"。它不是目标机
/// 的时间源，而是**外部旁观者视角的参考时钟** —— 这正是自检需要的东西：拿它和
/// 我们自己数的 tick 对比，就能判断 SysTick 的实际周期对不对。
///
/// # 32 位半主机 ABI（这里曾经踩过的坑，必须保留说明）
///
/// ARM 半主机规范在 32 位目标上**不是**用寄存器返回结果，而是：
///
/// - `r0` = 调用号（`SYS_ELAPSED` = 0x30）；
/// - `r1` = **参数块指针**，指向一块调用方提供的内存；
/// - 结果 64 位纳秒被写入该内存：偏移 0 是低 32 位，偏移 4 是高 32 位；
/// - 函数返回后 `r0` 变成**状态码**（0 = 成功），结果不在 r0 里。
///
/// 对应 QEMU v11.1.0 `semihosting/arm-compat-semi.c`：
///
/// ```c
/// nr   = common_semi_arg(cs, 0) & 0xffffffffU;
/// args = common_semi_arg(cs, 1);          /* r1 是参数块指针 */
/// ...
/// case TARGET_SYS_ELAPSED:
///     elapsed = get_clock() - clock_start;
///     if (SET_ARG(0, (uint32_t) elapsed) ||
///         SET_ARG(1, (uint32_t) (elapsed >> 32))) { goto do_fault; }
///     common_semi_set_ret(cs, 0);         /* r0 被状态码覆盖 */
/// ```
///
/// 教训：早期版本调用 `semihosting_syscall(SYS_ELAPSED, 0)`，即把 `r1` 传成 0，
/// QEMU 于是试图往地址 0 写结果，返回值读到的永远是状态码 0。**症状是"时间恒为
/// 0"，而不是报错** —— 这类错误只能靠读实现源码定位，不能靠猜。
///
/// # 为什么用它而不用别的
///
/// - `SYS_TICKFREQ`（0x31）在 QEMU 里直接硬编码返回 1e9，"频率已知"不等于
///   "读数可信"；
/// - `SYS_CLOCK`（0x10）映射宿主 `clock()`，分辨率约 10 ms，200 ms 窗口下
///   量化误差超过 5%，不可用；
/// - DWT 的 `CYCCNT` 在 QEMU `mps2-an386` 上未实现，读出来是 0。
///
/// # 精度与语义
///
/// - 单位纳秒，但精度受宿主调度影响，实际抖动在毫秒量级；
/// - 是"宿主墙钟时间"，QEMU 以近似实时速度执行客户机，所以 200 ms 的客户机
///   窗口应对应约 200 ms 的宿主时间 —— 这正是可用来交叉验证的前提；
/// - 64 位纳秒约 584 年才回绕，本项目的使用场景无需考虑回绕（但仍建议用
///   `wrapping_sub` 求差，成本为零）。
///
/// # 为什么放在平台层
///
/// 半主机是**开发期调试手段**，依赖 `qemu-system-arm` 的
/// `-semihosting-config enable=on,target=native`。真实板子上没有这个机制
/// （需要调试器配合），所以它不能出现在架构层或内核里。将来换到真实硬件时，
/// 这个函数应被 UART 输出或 DWT 周期计数器替代，而内核代码一行都不用改。
///
/// # 安全性
///
/// `semihosting_syscall` 是 `unsafe` 的：它执行 `BKPT #0xAB` 指令，若没有
/// 半主机支持会触发异常（在 QEMU 未开启半主机时会变成 HardFault 或死循环）。
/// 本项目所有 QEMU 运行命令都带 `-semihosting-config enable=on`，且已有的
/// `hprintln!` 依赖同一机制，因此这里的前提与 M1 相同。
///
/// 另外，内联汇编不声明内存副作用，所以编译器不会重排对 `block` 的读取 ——
/// 没有 `nomem`/`readonly` 选项的 `asm!` 被视为可能读写内存。
pub fn now_ns_host() -> u64 {
    // 参数块：两个 u32，低 32 位在前。QEMU 把 64 位纳秒写进这里。
    // 放在栈上是安全的：半主机调用是同步的，返回时数据已经写好。
    let mut block = [0u32; 2];

    // SAFETY: 见上方"安全性"一节。r1 指向的 block 在调用期间有效且可写，
    // 这正是 32 位半主机 ABI 对参数块的要求。
    unsafe {
        semihosting_syscall(SYS_ELAPSED, block.as_mut_ptr() as u32);
    }

    // 拼回 64 位：block[0] 是低半，block[1] 是高半。
    ((block[1] as u64) << 32) | block[0] as u64
}


// ---------------------------------------------------------------------------
// 平台身份（给启动横幅与文档用）
// ---------------------------------------------------------------------------

/// 平台/架构的显示名。文本层不认识平台，由调用方传入这条平台事实。
/// CPU 周期计数器：QEMU `mps2-an386` 没有实现 DWT `CYCCNT`（读回恒为 0），
/// 因此不提供周期计数（实时性实测只在真实芯片上做，见 `docs/realtime.md`）。
pub fn cycles() -> Option<u32> {
    None
}

/// 控制台后端：本平台选用 `ARM 半主机`（纯抽象选择；实现在 `console.rs` / 对应架构端口）。
pub const CONSOLE: crate::platform::ConsoleBackend = crate::platform::ConsoleBackend::Semihosting;

pub const ARCH_DESCRIPTION: &str = "ARM Cortex-M4 / QEMU mps2-an386";

/// 代码所在存储器的 MPU 区域基址/大小（供自测给非特权任务开"只读可执行"区域用）。
/// QEMU mps2-an386 的代码从 0x0000_0000 起；实机 STM32H743 是 0x0800_0000。
pub const FLASH_MPU_BASE: usize = 0x0000_0000;
/// 覆盖整个代码区的 MPU 区域大小（4 MiB，按 2 的幂对齐）。
pub const FLASH_MPU_BYTES: usize = 4 * 1024 * 1024;

/// 引脚标号解析：QEMU 仿真平台没有 GPIO 外设，任何引脚都解析不到
/// → 永远返回 `None`。用户代码（例 `user/led.rs`）据此自动跳过寄存器操作。
pub fn resolve(_pin: crate::platform::Pin) -> Option<crate::platform::PinMap> {
    None
}


/// [`host_nanoseconds`] 使用的包装：本平台提供宿主参考时钟。
pub fn host_nanoseconds() -> Option<u64> {
    Some(now_ns_host())
}
