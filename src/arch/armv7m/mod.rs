//! Cortex-M（Armv7-M / Armv7E-M）架构端口。
//!
//! # 当前实现范围
//!
//! 覆盖本项目 M2–M3 阶段真正需要、且能被验证的部分：
//!
//! 1. 系统节拍定时器（SysTick）的初始化；
//! 2. SysTick 与 PendSV 的异常入口；
//! 3. `request_reschedule()`：内核请求重新调度的唯一抽象；
//! 4. [`task`] 子模块：静态任务栈、初始上下文、切换到 PSP 启动第一个任务；
//! 5. [`switch`] 子模块：PendSV 上下文切换（保存/恢复 R4–R11，改写 PSP）。
//!
//! # 明确尚未实现（不要误以为已有）
//!
//! - **真实的上下文切换**（M4 起由 [`switch`] 提供）：PendSV 保存/恢复 R4–R11、
//!   改写 PSP。**多任务**目前只有 M4 的最小轮转，没有就绪队列与优先级。
//! - **浮点上下文**：Cortex-M4F / M7 的 FPU 扩展栈帧（lazy stacking、
//!   `EXC_RETURN` 的 bit4）完全没有处理。任务一旦使用浮点指令且发生切换，
//!   浮点寄存器就会互相污染。在实现之前，**不允许任务代码使用 FPU**。
//!   STM32H743（Cortex-M7）上还必须额外处理 I/D-Cache 与 TCM/AXI SRAM 的差异。
//! - **特权级隔离**：任务运行在特权线程模式，与内核同级。用户态隔离属 M7。
//! - **临界区原语**：`PRIMASK`/`BASEPRI` 封装还没做。
//!
//! # 与内核的边界
//!
//! 本模块**可以**依赖 [`crate::kernel`]（向下调用 `on_tick()`），
//! 但 [`crate::kernel`] **绝不能**依赖本模块。中断入口里不含任何调度策略，
//! 只做"通知内核时间前进"和"请求重调度"这两件机械动作。
//!
//! # 本模块里哪些"汇编"是手写的，哪些是编译器生成的
//!
//! 手写汇编有两处：[`task::enter_first_task`]（首次启动）与 [`switch::PendSV`]
//! （上下文切换），都是 `naked_asm!`，逐条注释分别在各自文件里。
//! 其余与本模块相关但**不在源码里**的汇编有三处，调试时需要对得上：
//!
//! ## 1. `#[exception]` 包装（编译器生成，每个异常入口都有）
//!
//! 以 `SysTick` 为例，`llvm-objdump` 看到的是：
//!
//! ```text
//! SysTick:
//!   push {r7, lr}   ; r7=帧指针、lr=EXC_RETURN 暂存到 MSP。此时硬件已把
//!                   ;   被打断线程的 R0-R3/R12/LR/PC/xPSR 压到 PSP 上
//!   mov  r7, sp     ; 建帧指针（调试友好；本函数无局部变量时也可省）
//!   bl   <impl>     ; 调 Rust 函数体：time::on_tick() + request_reschedule()
//!   pop  {r7, pc}   ; 恢复 r7；把 lr 弹进 pc = 执行 `bx lr`
//!                   ;   pc 里装的是 EXC_RETURN（如 0xFFFF_FFFD），
//!                   ;   硬件据此从 PSP 弹出 8 字帧并回到线程
//! ```
//!
//! 关键点：**R4–R11 不在这里保存**。若 Rust 函数体用到了它们，编译器只会把
//! 它们压到 MSP（Handler 栈）上，函数返回即恢复 —— 那不是"任务上下文"，
//! 任务上下文由 [`switch::PendSV`] 显式保存到**任务栈**。
//!
//! 注意 `PendSV` **不是**用 `#[exception]` 定义的（它会覆盖 `EXC_RETURN`），
//! 而是 `#[unsafe(no_mangle)]` + 裸汇编的强符号；它覆盖 `link.x` 的
//! `PROVIDE(PendSV = DefaultHandler)`。这一点已用 `llvm-nm` 实测确认。
//!
//! ## 2. 向量表（链接期拼装）
//!
//! `link.x` 把 `KEEP(*(.vector_table.exceptions))` 放在 FLASH 起始处，
//! 未覆盖的项由 `PROVIDE(X = DefaultHandler)` 兜底成死循环。所以
//! `#[exception]` 的函数名写错不会报错，只会让中断静默落入 `DefaultHandler`。
//!
//! ## 3. `Reset`（`cortex-m-rt` 的 `global_asm`）
//!
//! 见 [`crate::platform`] 的模块文档与项目交接文档。动作序列是：清 `.bss` →
//! 拷 `.data` →（仅 `-eabihf` 目标才有）开 FPU → `bl main` → `udf #0`。
//! 本项目目标三元组是 `thumbv7em-none-eabi`（无 `hf`），因此 CPACR 未被置位，
//! 任务里执行浮点指令会直接进入 `UsageFault` —— 这与"FPU 上下文未实现"的
//! 限制是一致的，而不是配置疏漏。

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use cortex_m::peripheral::{SCB, SYST};
use cortex_m_rt::exception;

use crate::kernel::time;

pub mod fault;
pub mod irq;
pub mod mpu;
pub mod nvic;
pub mod switch;
pub mod syscall;
pub mod task;

/// 读取 PendSV 已执行次数（M4 起由 [`switch`] 统计）。
///
/// 仅用于开发期验收观测，不属于内核公共 API。它与
/// [`switch::switch_count`] 的差别：前者含"任务启动前、被打断者用 MSP、
/// 因此没有切换"的那些进入；后者只统计真的换了任务的那些。
#[inline]
pub fn pendsv_entered_count() -> u32 {
    switch::entered_count()
}

/// 读取真正发生上下文切换的次数。
#[inline]
pub fn context_switch_count() -> u32 {
    switch::switch_count()
}

/// 配置 SysTick 为周期性系统节拍源，并打开它的中断。
///
/// # 参数
///
/// - `syst`：SysTick 外设。由平台层从 `Peripherals::take()` 取得后传入 —— 见下方
///   "为什么由外部传入"。
/// - `reload`：重装值。计数器从此值递减到 0 时产生一次事件，随后自动重装。
///   若希望周期为 N 个时钟，应传 `N - 1`。
///
/// # 为什么由外部传入外设，而不是在这里 `take()`
///
/// `cortex_m::peripheral::Peripherals::take()` 是"全局只能成功一次"的 API，
/// 第二次调用返回 `None`。如果每个初始化函数都自己 `take().unwrap()`，那么调用
/// 顺序一变就会在运行时 panic，而且是那种"改了个地方、别处崩了"的难查 bug。
///
/// 因此本项目规定：**`take()` 只在 [`crate::platform`] 的初始化入口发生一次**，
/// 之后把具体外设以参数形式往下传。这样所有权关系在类型系统里就能看出来。
///
/// # 时钟源的选择
///
/// 这里固定使用 **Core 时钟（`CLKSOURCE = 1`）**，即在 Cortex-M 上等于 CPU 时钟。
/// 对 QEMU `mps2-an386` 来说，核心时钟是 25 MHz（源码依据见
/// [`crate::platform::qemu_mps2_an386::CORE_CLOCK_HZ`]）。
///
/// SysTick 还有另一个可选源 `External`（`CLKSOURCE = 0`），在 QEMU MPS2 上是
/// 1 MHz 的参考时钟。**两个时钟频率相差 25 倍，reload 值绝不能混用**：用 Core 的
/// reload 配 External 源，得到的是 25 倍慢的节拍，反之则快 25 倍。若将来改用
/// External，必须同时换掉传进来的 `reload`，并且重新做一次计时验证。
///
/// # 初始化顺序
///
/// 严格按 ARM 文档要求的顺序，避免计数器从一个未定义状态开始跑：
///
/// 1. 选时钟源
/// 2. 写重装值
/// 3. 清当前值（复位后是未定义的）
/// 4. 使能计数器
/// 5. 使能中断
///
/// 先清当前值再使能，可以保证第一个 tick 是完整的一个周期，而不是从任意残余
/// 值开始的半个周期 —— 否则 tick 0 的时间戳会有一次亚毫秒级偏差。
///
/// # 前置条件
///
/// 调用前必须已经配置好 SysTick 的中断优先级（见 [`init_interrupt_priorities`]）。
/// 如果在使能中断之后才设优先级，第一拍可能以默认优先级（通常是 0，最高）
/// 抢先执行，与设计意图不符。
pub fn init_tick_timer(syst: &mut SYST, reload: u32) {
    // 1. 选择核心时钟作为 SysTick 的计数来源。
    syst.set_clock_source(cortex_m::peripheral::syst::SystClkSource::Core);

    // 2. 写重装值。调用方负责保证 reload <= 0x00FF_FFFF（24 位计数器上限），
    //    并且 reload >= 1。超出范围的值行为是实现定义的，这里不做运行时检查
    //    （no_std 中断路径上不值得为配置错误付出分支代价；用 debug 断言即可）。
    syst.set_reload(reload);

    // 3. 清当前值：复位后 CVR 是未定义的，必须先归零。
    syst.clear_current();

    // 4. 使能计数器：此时开始递减，但还不会产生中断。
    syst.enable_counter();

    // 5. 使能中断：从这一拍起，每次减到 0 都会触发 SysTick 异常。
    syst.enable_interrupt();

    // K10：记下"一拍 = 多少个核心时钟周期"，并把 tickless 的三个钩子注册给内核。
    // reload + 1 是计数器的完整周期（reload 是重装值，本身也被数一次）。
    cpu::TICK_PERIOD_CYCLES.store(reload.saturating_add(1), Ordering::Release);
    crate::kernel::port::install_tickless(
        cpu::tick_reprogram,
        cpu::tick_elapsed,
        cpu::tick_rearm,
    );
}

/// 配置 SysTick 与 PendSV 的中断优先级。
///
/// # 为什么两者都是最低优先级（0xFF）
///
/// 这是 Cortex-M RTOS 的标准做法，理由针对这两者各不相同：
///
/// **PendSV 必须最低**：PendSV 承担上下文切换。如果它有较高优先级，一个刚进入
/// 一半的切换流程可能被另一个中断打断；更糟的是，若该中断处理函数也让某个任务
/// 就绪，就会出现"切换未完成又请求切换"的嵌套。把它压到最低，PendSV 会等所有
/// 其他中断处理完之后才执行，天然形成"切换只在安全边界发生"的语义。
///
/// **SysTick 也应该低**：SysTick 处理函数会通知内核时间前进，并可能触发重调度。
/// 它不需要抢在任何外设中断前面；压到最低可以让高优先级的中断（例如串口收数据）
/// 优先得到响应，符合"硬实时外设优先"的直觉。
///
/// # 与 M3/M4 的关系
///
/// 现在还没有任务，这个设置暂时不影响行为。但在 M2 就按最终形态设好，是为了
/// **避免 M3 引入任务后忘记补这一步** —— 忘记的症状是"偶发的栈损坏或数据竞争"，
/// 极难定位。现在写对，成本为零。
///
/// # NVIC 优先级位宽
///
/// Cortex-M 实现的优先级寄存器位宽由芯片决定（常见 3~4 位），写入 `0xFF` 时
/// 硬件会忽略未实现的高位，效果仍是"最低优先级"。这里不需要读取
/// `NVIC_PRIO_BITS`，因为 0xFF 在任意位宽下都映射到最低。
///
/// # 安全性
///
/// `set_priority` 在 `cortex-m` crate 中是 `unsafe` 的，因为改变系统异常优先级
/// 可能破坏 SUSPENDED 语义等约束。本调用在初始化阶段、单线程、尚无中断使能的
/// 情况下执行，满足其安全前提。
/// 外设中断允许使用的最低优先级数值下界（M2-05 优先级策略）。
///
/// Cortex-M 的优先级数值越小越紧急；本内核把 `0x00..0x7F` 保留给内核/故障处理路径，
/// 外设中断只能使用 `0x80..=0xFF`。SysTick 与 PendSV 仍按既有策略设为最低 (`0xFF`)。
/// HAL `IrqLine::set_priority` 拒绝低于该下界的值；`install_handler` 在当前优先级更紧急时
/// 把它调到该下界，避免"复位默认优先级 0"的外设抢占保留优先级区间。
pub const PERIPHERAL_PRIO_MIN: u8 = 0x80;

/// 外设中断的默认优先级（安装 handler 时若当前值更紧急则写它）。
pub const PERIPHERAL_PRIO_DEFAULT: u8 = 0x80;

pub fn init_interrupt_priorities(scb: &mut SCB) {
    use cortex_m::peripheral::scb::SystemHandler;

    // SAFETY: 见函数文档 "安全性" 一节。初始化阶段单线程执行，此时 SysTick 中断
    // 尚未使能（init_tick_timer 在之后调用），不存在与优先级修改竞争的异常。
    unsafe {
        scb.set_priority(SystemHandler::SysTick, 0xFF);
        scb.set_priority(SystemHandler::PendSV, 0xFF);
    }

    // RT-02.3：把 NVIC 优先级分组**显式**写成 PRIGROUP = 0（全部实现位都是抢占优先级，
    // 没有子优先级），这样 BASEPRI 阈值与"数值越小越紧急"完全一致，不依赖复位默认值。
    // VECTKEY=0x05FA 才允许写 AIRCR，其它位按读改写保留。
    const AIRCR: *mut u32 = 0xE000_ED0C as *mut u32;
    // SAFETY: AIRCR 是内核私有 PPB 寄存器；初始化阶段单线程。
    unsafe {
        let cur = core::ptr::read_volatile(AIRCR);
        let want = (cur & !(0x7 << 8)) | (0x05FA << 16);
        core::ptr::write_volatile(AIRCR, want);
        let _ = core::ptr::read_volatile(AIRCR);
    }
    // 故障处理器（MemManage/BusFault/UsageFault）显式留在内核带 `0x00`：
    // 它们**高于** BASEPRI 阈值，因此能抢占临界区 —— 故障现场必须立刻记录，
    // 不能等一个长临界区结束（见 `cpu::irq_save` 的说明）。
    // （HardFault/NMI 优先级固定，不可写。）
    // SAFETY: 同上的初始化前提。
    unsafe {
        scb.set_priority(SystemHandler::MemoryManagement, 0x00);
        scb.set_priority(SystemHandler::BusFault, 0x00);
        scb.set_priority(SystemHandler::UsageFault, 0x00);
    }
}

/// 读回 `AIRCR.PRIGROUP`（RT-02.3 验收用：应为 0）。
#[inline]
pub fn priority_grouping() -> u32 {
    const AIRCR: *const u32 = 0xE000_ED0C as *const u32;
    // SAFETY: 只读内核私有 PPB 寄存器。
    unsafe { (core::ptr::read_volatile(AIRCR) >> 8) & 0x7 }
}

/// 读回某个系统异常（异常号 4..=15）的优先级（RT-02.3 验收用）。
///
/// 异常号：4=MemManage、5=BusFault、6=UsageFault、14=PendSV、15=SysTick。
/// 返回的是优先级寄存器里的 8 位字段（高位有效）。
pub fn exception_priority(exc: u8) -> u8 {
    // SHPR1..SHPR3 = 0xE000_ED18 / 1C / 20，异常 4..15 每项一个字节。
    if !(4..=15).contains(&exc) {
        return 0xFF;
    }
    let idx = (exc - 4) as u32;
    let word = 0xE000_ED18 + (idx / 4) * 4;
    // SAFETY: 只读内核私有 PPB 寄存器。
    let v = unsafe { core::ptr::read_volatile(word as *const u32) };
    ((v >> ((idx % 4) * 8)) & 0xFF) as u8
}

/// 请求一次重新调度。
///
/// # 这是内核对"请切换任务"的唯一抽象
///
/// 内核（以及将来的 IPC、同步原语）只会调用这个函数，**不会**知道 Cortex-M 上
/// 它被实现为设置 `ICSR.PENDSVSET`。其他架构上可能是：
///
/// - RISC-V：设置软件中断（`mip.SSIP`）或等待下一个定时器中断；
/// - x86：发送自中断 IPI 或设置调度标志在中断返回前检查；
/// - LoongArch / MIPS：各自的软中断机制。
///
/// 只要"请求"的语义一致（*挂起一次调度，等到安全边界再真正切换*），内核代码
/// 就是可复用的。
///
/// # 为什么用 PendSV 而不是立刻切换
///
/// 调用者可能在中断上下文里（例如 SysTick 处理函数）。如果在这里直接做上下文
/// 切换，会把"当前中断的返回路径"和"新任务的进入路径"搅在一起，异常栈帧与
/// `EXC_RETURN` 处理极易出错。挂起 PendSV 后，CPU 会在当前异常全部返回、
/// 只剩线程模式时再进入 PendSV，此时栈状态干净，切换逻辑简单得多。
///
/// # 可重入性
///
/// 重复调用是安全的：`PENDSVSET` 是置位型，多次置位只会导致一次 PendSV 执行。
/// 也就是说"请求 N 次、实际切换 1 次"是正常且期望的行为 —— 调度器只需要知道
/// "需要重新决策一次"。
///
/// # 当前阶段的真实效果
///
/// M2 的 PendSV 入口只递增计数，**不切换任何东西**。所以本函数的实际作用是
/// 证明这条链路通畅。真正的切换在 M4 引入。
#[inline]
pub fn request_reschedule() {
    SCB::set_pendsv();
}

/// SysTick 异常入口。
///
/// # 这个函数里应该有且只有两件事
///
/// 1. 告诉内核"时间前进了一个 tick"；
/// 2. 请求重新调度（将来由"是否出现了更高优先级就绪任务"决定要不要请求，
///    当前无条件请求，便于验证链路）。
///
/// **不要在这里写业务逻辑**：不要在中断里做浮点运算、不要调用可能阻塞的代码、
/// 不要在半主机/串口上打印（那会把一次毫秒中断拖到几十微秒以上，直接破坏实时性）。
///
/// # 上下文
///
/// - 运行在异常（Handler）模式下，**始终使用 MSP** —— 无论被打断的线程用的是
///   MSP 还是 PSP（M3 起任务线程用 PSP），处理器模式都用 MSP。这是 Cortex-M
///   的硬性规定，也是"中断不会污染任务栈"的依据；
/// - 硬件已自动把被打断线程的 `R0-R3, R12, LR, PC, xPSR` 压到**被打断的那个
///   栈**上（任务运行中用 PSP，所以压在任务栈里）；
/// - 本函数编译器生成的序言/尾声会保存它用到的 `R4-R11` 到 MSP，但这些寄存器
///   **不构成任务上下文的一部分** —— 真正的任务上下文保存要在 PendSV 里显式做
///   （M4）。
///
/// # 名字为什么必须叫 `SysTick`
///
/// `#[exception]` 宏会把这个函数以 `export_name = "SysTick"` 导出，与
/// `cortex-m-rt` 提供的向量表条目对齐。改名就不生效，且**不会报错** —— 那样中断
/// 会落到默认的死循环 handler 上，表现为"程序卡死在启动后"。排查时先确认
/// 这里的函数名没被改。
#[exception]
fn SysTick() {
    // K13：节拍负载计量（仅当平台启动了周期计数器；QEMU/RISC-V 自动跳过）。读一次 CYCCNT 很便宜，
    // 记账在函数末尾；它不改任何调度语义，只是把"这一拍内核花了多少周期"留给诊断读取。
    let tick_t0 = cpu::cycles_if_available();
    // RT-02：分段剖析的打点（仅 `rt-profile` 构建）。每个分段两层：`stamp()` 取起点 →
    // `record_since()` 在段尾记差值。返回值只是时间戳，不参与任何控制流。
    #[cfg(feature = "rt-profile")]
    let prof_tickless = crate::kernel::rtprof::stamp();
    // 0. K10 tickless：这次中断若是"批量到期"（空闲期间节拍定时器被重编程为 n 拍后到期），
    //    先补记 n-1 拍；下面常规的 `time::on_tick()` 再 +1 → 合计 n 拍。普通单拍节拍这里什么也不做。
    let bulk_due = crate::kernel::tickless::on_tick_isr();
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_TICK_TICKLESS, prof_tickless);
    if let Some(bulk) = bulk_due {
        if bulk > 1 {
            #[cfg(feature = "rt-profile")]
            let prof_bulk = crate::kernel::rtprof::stamp();
            // KI-036 修复：批量到期后**立刻**把 SysTick 恢复为常规逐拍（RVR = 一拍 - 1）。
            // 否则定时器要等到空闲任务下一次被调度执行 `tickless::resume()` 才重装：若批量唤醒后
            // 立即有高优先级任务长期占用 CPU（空闲任务一直得不到运行），节拍会一直按拉长的周期走
            // （实测 RVR=0x5207F → 336000 周期/拍 = 500 Hz 而不是 1 kHz），时间变慢。
            //
            // 顺序很重要（2026-12-28 M1 修复）：这行写 `CVR = 0` 会从此刻起重新计时，而
            // 「节拍边界 → 本行」之间已经消耗的硬件时间不会再计入 `ticks`。它原先放在
            // `publish_skipped()`（批量 32 拍时要发 31 个节拍事件）之后，实测每次漏掉约 151 µs，
            // 75 s soak 累计 456 ms（`err_permille=6`，tick 比硬件时钟慢）。现在放在补记之前，
            // 漏掉的部分只剩异常进入延迟（几十个周期）。
            cpu::tick_rearm();
            let first = time::ticks();
            crate::kernel::time::advance(bulk - 1);
            // 被跨过的拍仍要各发一个节拍事件（对外语义：每拍一个事件；队列满时照常丢弃计数）。
            crate::kernel::tickless::publish_skipped(first, bulk - 1);
            crate::kernel::tickless::note_credited(bulk);
            #[cfg(feature = "rt-profile")]
            crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_TICK_BULK, prof_bulk);
        }
    }
    // 0b. M1-2：高精度时钟的节拍快照。必须在 	ime::on_tick() 之前（使
    //     快照里的 tick 数与周期数对齐）。无周期计数器时 	ick_t0 为 None，自动跳过。
    if let Some(c) = tick_t0 {
        #[cfg(feature = "rt-profile")]
        let prof_hires = crate::kernel::rtprof::stamp();
        crate::kernel::hires::on_tick(c);
        #[cfg(feature = "rt-profile")]
        crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_TICK_HIRES, prof_hires);
    }
    // 1. 时间语义前进（并发布节拍事件到有界 IPC 通道）。
    time::on_tick();
    // 2. 调度记账：超时唤醒 / 同优先级时间片 / 更高优先级抢占。
    //    返回 true 表示"本次中断返回前需要重新调度"。
    #[cfg(feature = "rt-profile")]
    let prof_sched = crate::kernel::rtprof::stamp();
    let need = crate::kernel::sched::on_tick();
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_TICK_SCHED, prof_sched);
    // 调度器启动之前（M2 自检阶段），每个 tick 都无条件请求一次 PendSV：此时
    // PendSV 走"被打断者用 MSP、只计数不切换"的分支，M2 基线判据
    // `tick ≈ pendsv` 因此保持可观测。调度器启动之后只在真正需要时请求切换
    // （没有更高优先级就绪者、也没有同优先级时间片到期时，不做无谓的异常进出）。
    if need || !crate::kernel::sched::is_started() {
        request_reschedule();
    }
    // K13：记下本次节拍处理的耗时；超过一拍预算（TICK_PERIOD_CYCLES）计一次超周期。
    if let Some(t0) = tick_t0 {
        let used = cpu::cycles().wrapping_sub(t0);
        #[cfg(feature = "rt-profile")]
        crate::kernel::rtprof::record(crate::kernel::rtprof::SEG_TICK_TOTAL, used);
        #[cfg(feature = "rt-profile")]
        let prof_stat = crate::kernel::rtprof::stamp();
        crate::kernel::tickstat::record(used, cpu::tick_period_cycles());
        #[cfg(feature = "rt-profile")]
        crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_TICK_STAT, prof_stat);
    }
}

/// PendSV 入口 —— **M4 起已由 [`switch::PendSV`] 接管**。
///
/// 本文件**不再**定义 `PendSV`：同一个程序里只能有一个 `PendSV` 符号，
/// 它现在是 `switch::PendSV` 提供的强符号（`#[unsafe(no_mangle)]` + 裸汇编），
/// 覆盖 `link.x` 里的 `PROVIDE(PendSV = DefaultHandler)`。已用 `llvm-nm` 实测。
///
/// 历史说明（M2/M3）：这里曾经只有一个"递增计数"的占位 handler，用来证明
/// `request_reschedule() → PendSV 入口` 这条链路通。M4 把真正的工作搬到了
/// [`switch::PendSV`]。
///
/// 若将来需要调试点（例如在切换前后打印），不要在这里加 handler，而应在
/// [`switch`] 的汇编里插入 `bl` 到一个 Rust 函数 —— 那样才不会破坏
/// "不留编译器序言"这一前提。下面这个 `_` 引用只是让 rustdoc 的链接有落点。
#[allow(unused_imports)]
use switch::PendSV as _;


// ---------------------------------------------------------------------------
// 端口给内核/平台用的 CPU 原语（统一放在 `cpu` 子模块，两个 ISA 同名）
// ---------------------------------------------------------------------------

/// 当前端口的 CPU 级原语：空闲、中断屏蔽/恢复。
///
/// 这些是**端口契约**的一部分：`platform::current::init` 会把 [`irq_save`] /
/// [`irq_restore`] / [`super::request_reschedule`] 注册进 `kernel::port`。
/// 内核自身永远不直接引用它们。
pub mod cpu {
    use super::{AtomicBool, AtomicU32, Ordering};
    use cortex_m::peripheral::SCB;

    /// 处理器空闲：等下一个中断到来。
    ///
    /// 用 `wfi` 而不是忙等：空闲任务只在没有其他就绪任务时运行，让它睡到下一个
    /// 事件是省电且降低总线/仿真负载的正确做法。`wfi` 在中断挂起时会立刻返回，
    /// 因此不会丢事件。
    #[inline]
    pub fn idle() {
        cortex_m::asm::wfi();
    }

    /// 关中断并返回之前的状态令牌。
    ///
    /// 供 `kernel::port::install` 注册为临界区钩子。
    ///
    /// # RT-02：改用 `BASEPRI` 优先级屏蔽（不是全局 `PRIMASK`）
    ///
    /// 令牌是**进入之前的 `BASEPRI` 值**（0 = 之前没有屏蔽任何中断，非 0 = 之前已经屏蔽）。
    /// 进入时把 `BASEPRI` 写成 [`KERNEL_BASEPRI`]，即：屏蔽**优先级数值 ≥ 0x80** 的中断。
    ///
    /// 为什么用 BASEPRI 而不是 `cpsid i`（机制上**不是**等价替换，而是语义更宽的屏蔽）：
    ///
    /// - `PRIMASK=1` 把当前优先级提到 0，**所有**可配置优先级异常（含故障处理器）都被挡住；
    /// - `BASEPRI=0x80` 只挡住「不紧急于 0x80」的那些：SysTick(0xFF)、PendSV(0xFF) 与
    ///   全部外设中断（本内核规定外设只能用 `0x80..=0xFF`，见 [`super::PERIPHERAL_PRIO_MIN`]）
    ///   都被挡住，而**故障处理器（0x00，最紧急）仍可抢占临界区** —— 故障必须能立刻记录现场，
    ///   这正是我们想要的语义。
    ///
    /// 代价/约束（必须与 `init_interrupt_priorities`、HAL 的 IRQ 安装策略一起保证）：
    ///
    /// 1. **不得**把任何会访问内核共享数据的中断放到 `< 0x80`：它就能打断临界区；
    /// 2. 故障处理器不得假设"临界区里的内核数据结构是一致的"—— 它只做现场记录与停机/终止
    ///    当前任务，具体见 `arch::armv7m::fault`；
    /// 3. 嵌套临界区仍由 `kernel::port::critical` 的深度计数保证"只有最外层恢复 BASEPRI"；
    ///    直接调用本函数的代码拿到的令牌是算术值，可以原样写回（[`irq_restore`]）。
    ///
    /// M1-3：`m1-selftest` / `rt-profile` 构建下顺带记录「最长临界区」（最外层，见 [`irq_off_stats`]）。
    /// 默认构建不含这段计量，零开销。
    #[inline]
    pub fn irq_save() -> u32 {
        let was: u32;
        // SAFETY: 读 BASEPRI 是纯 CPU 状态读，无内存副作用；写 BASEPRI 只影响中断屏蔽。
        unsafe {
            core::arch::asm!("mrs {}, basepri", out(reg) was, options(nomem, nostack));
            core::arch::asm!("msr basepri, {}", in(reg) KERNEL_BASEPRI, options(nomem, nostack));
        }
        #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
        if was == 0 && CYCCNT_READY.load(Ordering::Relaxed) {
            // 最外层临界区：记下起点（之后 BASEPRI=0x80，直到 irq_restore(0) 才解除）。
            // **非原子**写：此刻中断已屏蔽，单核上不存在并发写者（见 `irq_restore` 的说明）。
            IRQ_OFF_START.store(cycles(), Ordering::Relaxed);
        }
        was
    }

    /// 按令牌恢复中断屏蔽状态。必须与 [`irq_save`] 成对，支持嵌套。
    ///
    /// M1-3：`m1-selftest` / `rt-profile` 构建下，若本次恢复解除屏蔽（token==0），把这一段的
    /// 临界区时长计入 [`irq_off_stats`]。
    #[inline]
    pub fn irq_restore(token: u32) {
        #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
        if token == 0 {
            let start = IRQ_OFF_START.load(Ordering::Relaxed);
            let used = cycles().wrapping_sub(start);
            // 非原子累加：此刻 BASEPRI 仍屏蔽着（下一行才恢复），单核上只有本执行流在写，
            // 读者（自测/诊断）在读之前会先关中断。这样每次最外层临界区退出的计量代价从
            // 4 条原子读改写降到 4 条普通存取 —— 否则"测量临界区时长"本身会占掉可观比例。
            unsafe {
                let s = IRQ_OFF_STATS.get();
                if used > (*s).0 {
                    (*s).0 = used;
                }
                (*s).1 = (*s).1.wrapping_add(used);
                (*s).2 = (*s).2.wrapping_add(1);
            }
            #[cfg(feature = "rt-profile")]
            crate::kernel::rtprof::record(crate::kernel::rtprof::SEG_CRITICAL, used);
            // RT-02.4 诊断：把"超长临界区"发生在**哪个上下文**记下来（任务下标 + IPSR + tick）。
            // 只记超过阈值（1500 周期 ≈ 23 µs，高于达标线 15 µs，正常系统不会触发）的那一次
            // （覆盖式，取最大），用来定位"哪段临界区把关中断拉长了"。
            // 阈值刻意放高：本块自身在 BASEPRI 仍屏蔽时执行（≈ 十几个周期），不能反过来污染
            // 正常路径的关中断时长。
            if used > 1500 && used >= LONG_CRIT_USED.load(Ordering::Relaxed) {
                let ipsr: u32;
                // SAFETY: 读 IPSR 是纯 CPU 状态读。
                unsafe {
                    core::arch::asm!("mrs {}, ipsr", out(reg) ipsr, options(nomem, nostack));
                }
                LONG_CRIT_USED.store(used, Ordering::Relaxed);
                LONG_CRIT_CTX.store(
                    (crate::kernel::sched::current_index() as u32) | (ipsr << 8),
                    Ordering::Relaxed,
                );
                LONG_CRIT_TICK.store(crate::kernel::time::ticks(), Ordering::Relaxed);
            }
        }
        // SAFETY: `token` 来自 `irq_save` 读到的旧 BASEPRI 值（0 或内核阈值）；
        // 写回它只是恢复进入临界区之前的中断屏蔽状态。
        unsafe {
            core::arch::asm!("msr basepri, {}", in(reg) token, options(nomem, nostack));
        }
    }

    /// 内核临界区使用的 `BASEPRI` 阈值：屏蔽优先级数值 **≥ 0x80** 的中断。
    ///
    /// 与 [`super::PERIPHERAL_PRIO_MIN`] 同值：外设中断只能用 `0x80..=0xFF`，因此临界区挡住
    /// 全部外设中断 + SysTick + PendSV；`0x00..0x7F` 是内核/故障带（只有故障处理器在用）。
    pub const KERNEL_BASEPRI: u32 = super::PERIPHERAL_PRIO_MIN as u32;

    /// 最长一次「关中断」的周期数、累计次数与总周期数（M1-3 实时性指标）。
    ///
    /// 返回值 `(max_cycles, samples, sum_cycles)`。仅在 `m1-selftest` / `rt-profile` 构建下有数据；
    /// 其它构建恒返回 `(0, 0, 0)`。含义：从最外层 `irq_save`（PRIMASK 0→1）到
    /// 对应 `irq_restore(0)`（1→0）之间的时间——这就是任何 ISR 会被推迟的上界。
    #[inline]
    pub fn irq_off_stats() -> (u32, u32, u32) {
        #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
        {
            // 读之前关中断：写者（`irq_restore`）在不屏蔽状态下不去写这几个字，但读取方
            // 可能被节拍中断自打 —— 已经屏蔽的状态下读就是一致的快照。
            let prev = irq_save();
            let (max, sum, samples) = unsafe {
                let s = IRQ_OFF_STATS.get();
                ((*s).0, (*s).1, (*s).2)
            };
            irq_restore(prev);
            (max, samples, sum)
        }
        #[cfg(not(any(feature = "m1-selftest", feature = "rt-profile")))]
        {
            (0, 0, 0)
        }
    }

    /// 清零 [`irq_off_stats`] 的计数（自测里在测量窗口开始前调用）。
    #[inline]
    pub fn irq_off_reset() {
        #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
        {
            let prev = irq_save();
            unsafe {
                let s = IRQ_OFF_STATS.get();
                (*s).0 = 0;
                (*s).1 = 0;
                (*s).2 = 0;
            }
            LONG_CRIT_USED.store(0, Ordering::Relaxed);
            LONG_CRIT_CTX.store(0, Ordering::Relaxed);
            LONG_CRIT_TICK.store(0, Ordering::Relaxed);
            irq_restore(prev);
        }
    }

    /// 当前关中断区段的起点周期数（`m1-selftest` / `rt-profile` 内部用）。
    #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
    static IRQ_OFF_START: AtomicU32 = AtomicU32::new(0);

    /// `(max_cycles, sum_cycles, samples)`：**非原子**的临界区计量累加器。
    ///
    /// 只在 `irq_restore(0)` 里、BASEPRI 仍屏蔽时写（单核、无并发写者），读取方先关中断。
    /// 详见 `irq_restore` 的注释：原子读改写太贵，会把"测量"本身算进临界区。
    #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
    struct IrqOffStats(core::cell::UnsafeCell<(u32, u32, u32)>);
    // SAFETY: 见上：写者只有一个且在屏蔽中断的区间内，读者也关中断。
    #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
    unsafe impl Sync for IrqOffStats {}

    #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
    impl IrqOffStats {
        /// 取内部可变引用。调用方必须已屏蔽中断（所有调用点都满足）。
        #[inline]
        fn get(&'static self) -> *mut (u32, u32, u32) {
            self.0.get()
        }
    }

    #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
    static IRQ_OFF_STATS: IrqOffStats = IrqOffStats(core::cell::UnsafeCell::new((0, 0, 0)));

    /// RT-02.4 诊断：最近一次"超长临界区"（> 2400 周期）的上下文。
    ///
    /// `(used_cycles, task_index | ipsr << 8, tick)`。只用于定位问题，不参与任何判定。
    #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
    static LONG_CRIT_USED: AtomicU32 = AtomicU32::new(0);
    #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
    static LONG_CRIT_CTX: AtomicU32 = AtomicU32::new(0);
    #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
    static LONG_CRIT_TICK: AtomicU32 = AtomicU32::new(0);

    /// 读 [`LONG_CRIT_*`] 诊断（`(used_cycles, task|ipsr<<8, tick)`）。
    #[inline]
    pub fn long_critical() -> (u32, u32, u32) {
        #[cfg(any(feature = "m1-selftest", feature = "rt-profile"))]
        {
            (
                LONG_CRIT_USED.load(Ordering::Relaxed),
                LONG_CRIT_CTX.load(Ordering::Relaxed),
                LONG_CRIT_TICK.load(Ordering::Relaxed),
            )
        }
        #[cfg(not(any(feature = "m1-selftest", feature = "rt-profile")))]
        {
            (0, 0, 0)
        }
    }

    /// 请求一次重新调度：挂起 PendSV，由它在异常返回边界完成切换。
    #[inline]
    pub fn request_switch() {
        SCB::set_pendsv();
    }

    // -----------------------------------------------------------------------
    // DWT 周期计数器（Cortex-M 内核自带；用于实测开销，不参与调度）
    // -----------------------------------------------------------------------

    /// `CPACR`（协处理器访问控制）：bit20–23 = CP10/CP11 的访问权限。
    const CPACR: *mut u32 = 0xE000_ED88 as *mut u32;
    /// `FPCCR`（浮点上下文控制）：bit31 = ASPEN、bit30 = LSPEN。
    const FPCCR: *mut u32 = 0xE000_EF34 as *mut u32;

    /// 打开硬件 FPU 并采用**急切换（eager）**浮点上下文策略（K9）。
    ///
    /// 三步：
    ///
    /// 1. `CPACR |= 0xF << 20`：把 CP10/CP11 在特权与用户态都设为"完全访问"。复位后它们是
    ///    禁止访问的，任何浮点指令（含编译器为 `f32/f64` 生成的 VADD/VMUL…）都会 UsageFault（NOCP）。
    /// 2. `FPCCR` **只清 `LSPEN`（bit30）**：关闭**惰性**压栈、保留 `ASPEN`（bit31 = 1）。
    ///
    ///    - `ASPEN` 必须保持 1：它才是"任务执行浮点指令时硬件自动置 `CONTROL.FPCA = 1`、
    ///      异常进入时自动压扩展帧"的开关。清掉它，浮点指令就不会置 FPCA，异常帧永远是基本帧
    ///      —— 实测：清掉 ASPEN 后自测的 `fpu_frame_saves` 恒为 0，FPU 现场根本没被保存。
    ///    - `LSPEN` 清 0：不用惰性压栈（惰性状态机 LSPACT/FPCAR 与手工搬运 S16–S31 叠加极易出错）。
    ///      急切换下，只要被打断的任务 `FPCA = 1`，硬件在异常进入时就把 S0–S15、FPSCR 一起压进
    ///      它的扩展帧；S16–S31（被调用者保存的 VFP 寄存器）由 `PendSV` 的 `vstmdb/vldmia` 保存，
    ///      见 `switch.rs`。
    /// 3. `DSB` + `ISB`：保证 CPACR 的写入对后续取指生效。
    ///
    /// 幂等，可在启动早期（`platform::init`）调用；不需要 FPU 的平台/构建不调用也没有副作用
    /// （只是任务里一旦用浮点会 UsageFault —— 这正是复位后的默认行为）。
    ///
    /// # Safety
    ///
    /// 必须在任何任务（以及任何可能生成浮点指令的代码）运行之前调用；写的是内核私有 PPB 寄存器。
    pub fn enable_fpu() {
        unsafe {
            let cpacr = core::ptr::read_volatile(CPACR);
            core::ptr::write_volatile(CPACR, cpacr | (0xF << 20));
            let fpccr = core::ptr::read_volatile(FPCCR);
            // 只清 LSPEN(30)：禁止惰性压栈；ASPEN(31) 必须保持 1（自动置 FPCA + 自动压扩展帧）。
            core::ptr::write_volatile(FPCCR, fpccr & !(1 << 30));
            core::arch::asm!("dsb", options(nostack, preserves_flags));
            core::arch::asm!("isb", options(nostack, preserves_flags));
        }
    }

    /// 读当前 `CONTROL` 寄存器（诊断/自测用：bit2 = FPCA，bit0 = nPRIV，bit1 = SPSEL）。
    #[inline]
    pub fn control() -> u32 {
        let v: u32;
        // SAFETY: 只读特殊寄存器。
        unsafe { core::arch::asm!("mrs {}, control", out(reg) v, options(nomem, nostack, preserves_flags)) };
        v
    }

    // ---- K10 tickless：SysTick 重编程（SysTick 寄存器块 0xE000_E010）----
    /// `SYST_CSR`：控制与状态（这里只用它做诊断；重编程通过 RVR/CVR 完成，ENABLE 保持不动）。
    const SYST_CSR_K10: *mut u32 = 0xE000_E010 as *mut u32;
    /// `SYST_RVR`：重装值（计数器数到 0 后从这里重装，周期 = RVR + 1 个时钟）。
    const SYST_RVR: *mut u32 = 0xE000_E014 as *mut u32;
    /// `SYST_CVR`：当前值（写任意值清零；读回的是剩余计数）。
    const SYST_CVR: *mut u32 = 0xE000_E018 as *mut u32;

    /// 一拍 = 多少个核心时钟周期（由 `init_tick_timer` 写入；0 = 尚未初始化）。
    pub(crate) static TICK_PERIOD_CYCLES: AtomicU32 = AtomicU32::new(0);

    /// 最近一次 [`tick_reprogram`] 保留的相位：距下一个节拍边界还剩多少周期（见该函数注释）。
    static TICKLESS_PHASE: AtomicU32 = AtomicU32::new(0);
    /// 最近一次 [`tick_reprogram`] 实际覆盖的拍数（诊断）。
    static TICKLESS_BULK_TICKS: AtomicU32 = AtomicU32::new(0);

    /// 最近一次 tickless 批量等待覆盖的拍数（诊断读取）。
    #[inline]
    pub fn tickless_last_bulk() -> u32 {
        TICKLESS_BULK_TICKS.load(Ordering::Relaxed)
    }

    /// K10 tickless：把 SysTick 改成"`ticks` 拍之后到期"，返回实际覆盖的拍数（0 = 拒绝）。
    ///
    /// 做法：`RVR = 覆盖周期数 - 1`，写 `CVR = 0` 让计数器立即从重装值开始递减。中断使能
    /// 保持原样（仍是每周期一次，只是这个周期被拉长了）。24 位计数器限制了单次最大拍数：
    /// 超过 `(2^24) / period` 的请求会被截断到该上限，返回值告诉调用方实际覆盖了多少拍。
    ///
    /// **相位保留（2026-12-28 M1 修复）**：`CVR = 0` 会把「距上一次节拍边界已经过去的
    /// 时间」抹掉——批量等待期间这段时间不计入 `ticks`，长期累积就是 tick 比硬件时钟慢
    /// （75 s soak 实测 `err_permille=10`，见 `docs/architecture/flight-readiness-m1-time.md`）。
    /// 因此这里先读 `CVR` 得到剩余周期数 `phase`，把覆盖周期数算成 `phase + (t-1)*period`：
    /// 这样中断正好落在「下一次边界起第 t 个边界」上，`ticks` 记 t 拍，与硬件时间一致。
    pub fn tick_reprogram(ticks: u32) -> u32 {
        let period = TICK_PERIOD_CYCLES.load(Ordering::Acquire);
        if period == 0 || ticks == 0 {
            return 0;
        }
        let max_reload = 0x00FF_FFFFu32;
        if period > max_reload + 1 {
            return 0;
        }
        let max_cycles = max_reload + 1;
        // 读当前剩余周期数。只有处在常规逐拍模式（`cvr < period`）时相位才有明确含义；
        // 若控制块还在一个被拉长的周期里（`cvr >= period`），退化为"从现在起整数拍"。
        let cvr = unsafe { core::ptr::read_volatile(SYST_CVR) } & 0x00FF_FFFF;
        let phase = if cvr < period { cvr } else { 0 };
        if phase >= max_cycles {
            return 0;
        }
        let t_max = (max_cycles - phase) / period + 1;
        let t = ticks.min(t_max);
        // 只接受 ≥2 拍的批量（`tickless::prepare` 本身也只对 ≥2 拍重编程）：t==1 时 RVR 会被
        // 写成 `phase-1` 并在下次重装时继续沿用，等于把节拍周期改错，因此直接拒绝。
        if t < 2 {
            return 0;
        }
        let total = phase + (t - 1) * period;
        if total == 0 || total > max_cycles {
            return 0;
        }
        // SAFETY: SysTick 是内核私有 PPB 寄存器；只在临界区外被 tickless::prepare（空闲任务上下文）调用，
        // 此时调度器没有别的可运行任务；写 RVR/CVR 是 Cortex-M 重编程 SysTick 的标准做法。
        unsafe {
            core::ptr::write_volatile(SYST_RVR, total - 1);
            core::ptr::write_volatile(SYST_CVR, 0);
        }
        TICKLESS_PHASE.store(phase, Ordering::Release);
        TICKLESS_BULK_TICKS.store(t, Ordering::Release);
        t
    }

    /// K10 tickless：自上次 [`tick_reprogram`]（或 [`tick_rearm`]）以来已经过去的拍数（向下取整）。
    ///
    /// 读 `CVR`（剩余计数）反推：覆盖周期数 = `RVR + 1 = phase + (t-1)*period`，第 k 个节拍
    /// 边界出现在 `phase + (k-1)*period` 个周期之后 → 已过的边界数 = `1 + (已过周期 - phase)/period`。
    /// 被提前唤醒时用它补记。
    pub fn tick_elapsed() -> u32 {
        let period = TICK_PERIOD_CYCLES.load(Ordering::Acquire);
        if period == 0 {
            return 0;
        }
        // SAFETY: 只读 SysTick 寄存器。
        let (rvr, cvr) = unsafe {
            (core::ptr::read_volatile(SYST_RVR), core::ptr::read_volatile(SYST_CVR))
        };
        let total = rvr as u64 + 1;
        let cur = (cvr & 0x00FF_FFFF) as u64;
        if cur >= total {
            return 0;
        }
        let elapsed_cycles = total - cur;
        let phase = TICKLESS_PHASE.load(Ordering::Acquire) as u64;
        if elapsed_cycles == 0 || elapsed_cycles < phase {
            return 0;
        }
        ((1 + (elapsed_cycles - phase) / period as u64) as u32).min(0xFFFF)
    }

    /// 按新的核心时钟重新对齐 SysTick 的"1 拍一中断"重装值，并同步 `TICK_PERIOD_CYCLES`。
    ///
    /// 用途：时钟树自测（`check_h7_clock`）在改过频率后恢复时钟时调用 —— 时钟树切换本身
    /// 不会改 SysTick 重装值，若只切时钟不重装，节拍周期会跟着错（例如 400 MHz 的
    /// `400000-1` 在 64 MHz 下变成 6.25 ms 一拍）。`reload` 是一拍的周期数 - 1。
    ///
    /// 只写 `RVR`/`CVR`，不动 `CSR`（保持 ENABLE/中断使能现状）。
    pub fn retune_tick_period(reload: u32) {
        let reload = reload & 0x00FF_FFFF;
        // SAFETY: SysTick 是内核私有 PPB 寄存器；调用方在任务上下文/临界区外调用。
        unsafe {
            core::ptr::write_volatile(SYST_RVR, reload);
            core::ptr::write_volatile(SYST_CVR, 0);
        }
        TICK_PERIOD_CYCLES.store(reload.saturating_add(1), Ordering::Release);
    }

    /// K10 tickless：恢复常规的"1 拍一中断"节拍（`RVR = period - 1`，计数器清零重启）。
    pub fn tick_rearm() {
        let period = TICK_PERIOD_CYCLES.load(Ordering::Acquire);
        if period == 0 {
            return;
        }
        // SAFETY: 同 `tick_reprogram`。`SYST_CSR_K10` 仅用于确认计数器仍使能（诊断）。
        unsafe {
            let _ = core::ptr::read_volatile(SYST_CSR_K10);
            core::ptr::write_volatile(SYST_RVR, period - 1);
            core::ptr::write_volatile(SYST_CVR, 0);
        }
    }

    /// `DEMCR`（调试异常与监控控制寄存器）：bit24 = `TRCENA`，打开 DWT 的时钟。
    const DEMCR: *mut u32 = 0xE000_EDFC as *mut u32;
    /// `DWT_CTRL`：bit0 = `CYCCNTENA`。
    const DWT_CTRL: *mut u32 = 0xE000_1000 as *mut u32;
    /// `DWT_CYCCNT`：32 位自由运行周期计数器（16 MHz 下约 268 s 回绕一次）。
    const DWT_CYCCNT: *const u32 = 0xE000_1004 as *const u32;

    /// 启动 DWT 周期计数器（先置 `DEMCR.TRCENA`，再置 `DWT_CTRL.CYCCNTENA`）。
    ///
    /// 只在真实芯片上由平台 `init()` 调用：QEMU 的 mps2-an386 没有实现该计数器
    /// （读回恒为 0），因此 QEMU 平台的 [`super::cpu::cycles`] 不会被用到。
    /// 这是纯测量设施：关掉它（不调用本函数）不影响任何调度/节拍行为。
    #[inline]
    pub fn enable_cycle_counter() {
        // SAFETY: 这两个是内核私有调试寄存器（PPB 区固定地址），只写控制位；
        // TRCENA 是访问 DWT 寄存器的前提，必须在写 DWT_CTRL 之前置位。
        unsafe {
            let demcr = core::ptr::read_volatile(DEMCR);
            core::ptr::write_volatile(DEMCR, demcr | (1 << 24));
            core::ptr::write_volatile(DWT_CTRL, core::ptr::read_volatile(DWT_CTRL) | 1);
        }
        CYCCNT_READY.store(true, Ordering::Release);
    }

    /// 读 `DWT_CYCCNT`：自计数器启动以来经过的 CPU 周期数（32 位、自然回绕）。
    /// 用它做差值（`wrapping_sub`）即可把任意代码段换算成周期/时间。
    #[inline]
    pub fn cycles() -> u32 {
        // SAFETY: 只读 PPB 调试寄存器，无副作用。
        unsafe { core::ptr::read_volatile(DWT_CYCCNT) }
    }

    /// 本核的周期计数器是否已由平台 `init()` 启动（[`enable_cycle_counter`]）。
    ///
    /// QEMU 的 mps2-an386 没有实现 DWT 计数器（读回恒 0），平台不会调用 `enable_cycle_counter`，
    /// 这里就是 `false` → 节拍负载计量（K13）自动退化：不记样本、不判超周期。
    static CYCCNT_READY: AtomicBool = AtomicBool::new(false);

    /// 有周期计数器时返回当前周期数，否则 `None`。供节拍入口做可选的耗时计量。
    #[inline]
    pub fn cycles_if_available() -> Option<u32> {
        if CYCCNT_READY.load(Ordering::Relaxed) {
            Some(cycles())
        } else {
            None
        }
    }

    /// 一拍对应的 CPU 周期数（`TICK_PERIOD_CYCLES`；0 = 节拍尚未初始化）。
    #[inline]
    pub fn tick_period_cycles() -> u32 {
        TICK_PERIOD_CYCLES.load(Ordering::Acquire)
    }

    /// `DHCSR`（调试停机控制与状态）：bit0 = `C_DEBUGEN`（调试器已使能调试）。
    const DHCSR: *const u32 = 0xE000_EDF0 as *const u32;

    /// 当前是否有调试器在调试本核（`DHCSR.C_DEBUGEN = 1`）。
    ///
    /// 用途：[`crate::console::halt`] 在**有调试器**时用忙等而不是 `wfi` 停机——这样 FAIL-FAST 之后
    /// 还能用 SWD 读寄存器/内存/重新烧录；没有调试器时才用省电的 `cpsid i + wfi`。
    #[inline]
    pub fn debugger_attached() -> bool {
        // SAFETY: DHCSR 是内核私有调试寄存器（只读访问无副作用）。
        unsafe { core::ptr::read_volatile(DHCSR) & 1 != 0 }
    }
}
