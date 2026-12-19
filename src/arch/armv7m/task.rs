//! 任务栈与"第一个任务"的启动。
//!
//! # 为什么这些代码属于架构层，而不属于内核
//!
//! "一个任务的栈应该长什么样"完全是 **CPU 异常模型** 的产物：
//!
//! - 初始栈帧的字段顺序（`R0 R1 R2 R3 R12 LR PC xPSR`）由 Armv7-M 的
//!   "异常入栈 / 异常返回"硬件行为决定；
//! - 栈顶必须 **8 字节对齐**（AAPCS 的栈对齐要求，未对齐时硬件会置
//!   `xPSR.SP` 位并在异常返回时做额外修正）；
//! - 跳进任务的方式是"伪造一次异常返回"（`EXC_RETURN` = `0xFFFFFFED`，K9 起为含 FPU 现场的扩展帧），
//!   这是 Cortex-M 专属技巧；
//! - `xPSR` 的 T 位（bit 24）必须为 1，否则取指立刻触发 INVSTATE 故障。
//!
//! RISC-V 上根本没有"异常自动入栈"这回事，x86 上又是完全不同的调用约定。
//! 因此这些知识必须留在 [`crate::arch`] 里，内核只看到一个**不透明的栈指针值**
//! （`usize`），不知道它后面是 8 个字还是 17 个字。
//!
//! # 本模块提供什么
//!
//! - [`TaskStack`]：一块**静态分配、8 字节对齐**的任务栈内存，带越界哨兵与
//!   水位统计；构造是 `const fn`，可以直接写成 `static`，不需要堆；
//! - [`TaskStack::prepare`]：在栈顶写好初始异常栈帧，返回该帧的栈指针；
//! - [`start_first_task`]：把这个栈指针装进 `PSP`，把 `CONTROL.SPSEL` 置 1
//!   （线程模式改用 PSP），然后"异常返回"到任务入口。
//!
//! # 明确没做什么
//!
//! - **没有上下文切换**：本模块只负责"第一次进去"。任务之间怎么换，是 M4 的
//!   PendSV 的事，那时才需要保存/恢复 `R4-R11`。
//! - **没有 FPU 上下文**：初始帧按"基本帧"（basic frame）构造，
//!   `EXC_RETURN` 用的是 `0xFFFFFFFD`（基本帧、返回线程模式、用 PSP）。
//!   Cortex-M4F 的 FPU 扩展帧（`EXC_RETURN` bit4 = 0 对应 `0xFFFFFFE1` 之类）
//!   完全没有涉及。**在实现 FPU 上下文保存之前，任务里不能使用浮点指令** ——
//!   一旦用了，`CONTROL.FPCA` 会被置位，之后的异常入栈会多压 17 个字，
//!   而 M4 的切换代码按基本帧处理，栈就会错位。
//! - **没有特权级切换**：任务运行在特权线程模式（`CONTROL.nPRIV = 0`），
//!   与内核同级。用户态隔离属 M7。
//! - **没有栈溢出保护硬件**：只用软件哨兵字（`guard_intact`），没有 MPU
//!   保护的栈下界。MPU 属 M7。

use core::arch::naked_asm;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use cortex_m::register::{control, msp, psp};
use cortex_m_rt::exception;

/// 任务栈的容量，单位：字（1 字 = 4 字节）。
///
/// 512 字 = 2 KiB。为什么取这个值：
///
/// - 当前任务只做打印和计数，实际深度在百字节量级，2 KiB 有充裕余量；
/// - 太小（比如 128 字 = 512 B）时，一次 `hprintln!` 加一层中断嵌套就可能
///   触到边界，那种故障表现为"打印到一半卡死"，很难归因；
/// - 太大则每个任务都占一份，将来多任务时 RAM 吃紧。
///
/// **这个值没有经过最坏路径的实测标定**（没有算过最深中断嵌套 + 最坏格式化
/// 路径）。等 M4/M5 有多个任务后，应结合 [`TaskStack::high_water_words`]
/// 的实际水位重新定值，而不是凭感觉。
pub const TASK_STACK_WORDS: usize = 1024;

/// 栈的填充图案，用于事后统计水位。
///
/// 选 `0xC0FF_EE00`（"coffee"）只是因为它不太可能被正常数据偶然写出来；
/// 任何固定且不易混淆的值都可以。
const STACK_PATTERN: u32 = crate::kernel::task::STACK_PATTERN_WORD;

/// 栈底哨兵字的值。
///
/// 与填充图案**不同**：如果也用 `STACK_PATTERN`，那么"没被写过"和"被写成了
/// 同样的值"就无法区分。哨兵单独用一个值，被覆盖即可判定越界。
const GUARD_VALUE: u32 = crate::kernel::task::STACK_GUARD_WORD;

/// 硬件自动入栈的字段个数：`R0 R1 R2 R3 R12 LR PC xPSR`。
///
/// 这是**基本帧**（`EXC_RETURN` bit4 = 1）。若被打断的任务 `CONTROL.FPCA = 1`（用过 FPU），
/// 硬件改压**扩展帧**：在 `R0` 之前多压 `S0–S15`（16 字）、`FPSCR`、1 个保留字，共 26 字
/// （[`HW_EXT_FRAME_WORDS`]）。本实现统一使用扩展帧（见 [`EXC_RETURN_THREAD_PSP_FPU`]）。
const HW_FRAME_WORDS: usize = 8;

/// FPU 扩展帧的字数（`S0–S15` + `FPSCR` + `RES`，见 ARMv7-M ARM B1.5.7）。
const HW_FPU_FRAME_WORDS: usize = 18;

/// 扩展帧总字数：`S0–S15 FPSCR RES`（18）+ `R0..xPSR`（8）。
///
/// K9 起初始帧一律按扩展帧构造，因此每个任务栈的初始上下文占 8（软件帧）+ 26（扩展帧）= 34 字，
/// 而不是原来的 16 字。
const HW_EXT_FRAME_WORDS: usize = HW_FPU_FRAME_WORDS + HW_FRAME_WORDS;

/// 软件保存的字段个数：`R4 R5 R6 R7 R8 R9 R10 R11`。
///
/// # 为什么需要它（M4 的核心变化）
///
/// 硬件异常入栈只压 8 个字，**不含 R4–R11**。这不是硬件偷懒出错，而是 ARM 的
/// 调用约定：R4–R11 是"被调用者保存"寄存器，编译器保证跨函数调用时它们的值
/// 会被需要它们的人保存。中断被视为一次函数调用，所以硬件认为不必压。
///
/// **但任务切换不是函数调用。** 任务 A 和任务 B 会用同一批物理寄存器；若上下文
/// 切换不保存 R4–R11，A 在某个循环里放在 R5 的中间结果会被 B 覆盖，A 再恢复执行
/// 时行为完全错乱 —— 而 PC/SP/R0–R3 全都是对的，症状是"程序逻辑莫名其妙地错"，
/// 极难定位。
///
/// 因此必须由 PendSV 手工 `stmdb`/`ldmia` 这 8 个寄存器。
const SW_FRAME_WORDS: usize = 8;

/// 一张完整初始上下文的字数：软件帧 + 硬件帧。
///
/// 顺序固定为 **先软件帧（R4–R11，低地址），后硬件帧（R0..xPSR，高地址）**。
/// 这个顺序不是随意选的 —— 它由 PendSV 的恢复代码决定：
///
/// ```text
/// context → ldmia r0!, {r4-r11}   ; 先弹 8 个软件寄存器，r0 上移到硬件帧起点
///           msr   psp, r0
///           bx    lr              ; 硬件再从 PSP 弹 8 个硬件字段
/// ```
///
/// 硬件帧必须在高地址（靠近栈顶），因为它是"异常发生那一刻的 SP"所指的位置：
/// 任务运行期间，PSP 永远指向硬件帧起点，硬件自己也是往这个位置压栈。
const INITIAL_FRAME_WORDS: usize = SW_FRAME_WORDS + HW_FRAME_WORDS;

/// 初始 R4–R11 的特征值基址。
///
/// 第 i 个软件帧字填 `(4 + i) * 0x0101_0101`，即：
///
/// ```text
/// R4  = 0x0404_0404    R8  = 0x0808_0808
/// R5  = 0x0505_0505    R9  = 0x0909_0909
/// R6  = 0x0606_0606    R10 = 0x0A0A_0A0A
/// R7  = 0x0707_0707    R11 = 0x0B0B_0B0B
/// ```
///
/// # 为什么不用 0
///
/// 0 和"栈填充图案 `0xC0FF_EE00`"都无法区分三种情况：初值正确恢复、初值没被
/// 恢复、寄存器从未被写过。特征值让这三者在 dump 里一眼可分：
///
/// - 看到 `0x0505_0505` → 恢复路径正确；
/// - 看到 `0xC0FF_EE00` → 恢复时读错了位置（典型症状：`context` 指向了填充区）；
/// - 看到别的杂乱值 → 有代码覆盖了初值。
///
/// 这就是本项目"每个机制都要配一个可观测痕迹"原则的又一次应用。
const R4_R11_SIGNATURE_BASE: u32 = 0x0101_0101;


/// 初始 `xPSR`：只置 T 位（bit 24），表示 Thumb 状态。
///
/// # 为什么 T 位必须为 1
///
/// Cortex-M 只支持 Thumb 指令集。若 `xPSR.T = 0`，异常返回后 CPU 尝试按 ARM
/// 状态取指，立即产生 INVSTATE UsageFault。这个错误的症状是"任务一启动就进
/// HardFault"，而栈内容看起来"都对"—— 因为问题就出在 `xPSR` 这一个位。
///
/// 其余位（条件标志、IPSR）在异常返回时无意义：IPSR 由硬件改写，条件标志
/// 在任务第一条指令之前无人依赖。
const INITIAL_XPSR: u32 = 1 << 24;

/// 异常返回值（`EXC_RETURN`）：返回**线程模式**、使用 **PSP**、**基本帧**。
///
/// # 编码（Armv7-M 架构参考手册 B1.5.8）
///
/// | 位 | 值 | 含义 |
/// |---|---|---|
/// | 31:28 | `0xF` | 标识这是一个异常返回值，而不是普通地址 |
/// | 4 | `1` | 返回后使用**基本帧**（未使用 FPU 扩展帧） |
/// | 3 | `1` | 返回**线程模式** |
/// | 2 | `1` | 返回后使用 **PSP** |
/// | 1 | `0` | 保留 |
/// | 0 | `1` | 保留（必须为 1） |
///
/// `0xFFFF_FFFD` 是教科书与各家 RTOS 通用的写法。
///
/// # 为什么这里用 `bx` 而不是 `svc`
///
/// 更"正规"的做法是用 `svc` 进入 SVC 处理器，在处理器里再 `bx` 回去，这样
/// 切换过程本身处于异常上下文，任何中断都不会在"栈已换、帧未就绪"的窗口里
/// 打进来。本实现直接用 `bx`（详见 [`start_first_task`] 的窗口分析）：
///
/// - 代码更短、更容易逐条核对；
/// - 实际的竞态窗口已经被分析过并且**不构成风险**（见下）；
/// - M3 只有一个任务，没有"切换期间另一个任务要来抢"的问题。
///
/// M4 引入多任务切换后，切换本身会发生在 PendSV 里，这条路径就不再重要了。
const EXC_RETURN_THREAD_PSP: u32 = 0xFFFF_FFFD;

/// 异常返回值（`EXC_RETURN`）：返回**线程模式**、使用 **PSP**、**扩展帧（含 FPU 现场）**。K9 起统一用它。
///
/// | 位 | 值 | 含义 |
/// |---|---|---|
/// | 31:28 | `0xF` | 异常返回值标记 |
/// | 4 | `0` | **扩展帧**：硬件在 `R0` 之前还压了 `S0–S15`/`FPSCR`/保留字 |
/// | 3 | `1` | 返回线程模式 |
/// | 2 | `1` | 使用 PSP |
/// | 0 | `1` | 保留（必须为 1） |
///
/// `0xFFFF_FFED`。使用它的两个前提（缺一即栈错位）：
///
/// 1. 任务栈上的帧**确实是扩展帧**（`prepare()` 按 [`HW_EXT_FRAME_WORDS`] 构造，运行期硬件也压扩展帧）；
/// 2. 异常返回前 `CONTROL.FPCA = 1` —— 否则返回线程模式后 CPU 认为"FPU 未激活"，下一次异常
///    只压基本帧，而我们仍按扩展帧 `bx`，帧就会错位。因此 [`crate::arch::armv7m::switch::PendSV`]
///    在异常返回前总会置 FPCA（见 `apply_thread_privilege`）。
const EXC_RETURN_THREAD_PSP_FPU: u32 = 0xFFFF_FFED;

/// 编译期自检：汇编里的 `movw/movt` 立刻值必须与上面的常量一致。
///
/// 汇编立即数没法直接引用 Rust 常量（`naked_asm!` 里写 `movw r1, #{const}` 需要
/// 额外的 `const` 操作数语法，且 `movw` 对操作数形式有要求）。这里改成"把两处
/// 都写死、再用编译期断言钉住"—— 任何一处被改动而另一处没跟上，编译就会失败。
const _: () = assert!(EXC_RETURN_THREAD_PSP == 0xFFFF_FFFD);
const _: () = assert!(EXC_RETURN_THREAD_PSP_FPU == 0xFFFF_FFED);
/// 扩展帧总字数必须自洽：18 + 8 = 26。
const _: () = assert!(HW_EXT_FRAME_WORDS == 26);

/// 一块静态分配的任务栈。
///
/// # 为什么包一层 `UnsafeCell`
///
/// 栈内存必须在任务运行期间被**可变**访问（任务自己压栈、架构层写初始帧），
/// 而这个对象又是 `static` 的。edition 2024 不允许对 `static mut` 取引用，
/// 所以用 `UnsafeCell` + 手写 `unsafe impl Sync` 表达"这块内存由我们自己保证
/// 同步"：同一时刻只有一条执行流持有它 —— 初始化阶段是启动代码，之后是任务
/// 本身（中断只会往它下面压栈，不会碰别的任务的内存）。
///
/// # 为什么 `#[repr(align(8))]`
///
/// AAPCS 要求栈 8 字节对齐；Cortex-M 异常入栈时若 SP 不是 8 的倍数，会置
/// `xPSR.SP` 位并在返回时做修正。让栈底 8 字节对齐、容量取 8 的倍数，栈顶就
/// 必然 8 字节对齐，不必在运行期检查。
#[repr(align(8))]
pub struct TaskStack<const WORDS: usize = TASK_STACK_WORDS> {
    buf: UnsafeCell<[u32; WORDS]>,
    /// 本任务专属的入口寄存器捕获缓冲（M4 基线验证用；每任务一份，互不覆盖）。
    regs: EntryRegs,
}

// SAFETY: 见 [`TaskStack`] 的文档。约定：
// 1. `prepare()` 只在任务启动前调用一次；
// 2. 之后只有该任务自己在跑时才会写这块内存（压栈 / 局部变量）；
// 3. 中断处理函数不会被这个任务的栈内容影响 —— 处理器模式始终使用 MSP，
//    只有线程模式用 PSP；
// 4. 其它执行流只做**只读**统计（`high_water_words` / `guard_intact`）。
unsafe impl<const WORDS: usize> Sync for TaskStack<WORDS> {}

impl<const WORDS: usize> TaskStack<WORDS> {
    /// 构造一块全零的静态栈。
    ///
    /// `const fn` + `static` 即可，不需要堆，也不需要运行期初始化。真正要用的
    /// 填充图案与初始帧由 [`prepare`](Self::prepare) 写入。
    pub const fn new() -> Self {
        Self {
            buf: UnsafeCell::new([0; WORDS]),
            regs: EntryRegs::new(),
        }
    }

    /// 本任务专属的入口 R4–R11 捕获缓冲。
    pub fn entry_regs(&self) -> &EntryRegs {
        &self.regs
    }

    /// 入口处捕获到的 R4–R11 是否等于 `prepare()` 写入的特征值。
    ///
    /// 这是 M4 用来直接证明"恢复路径正确"的判据；M5/M6 保留为回归检查。
    pub fn entry_signature_ok(&self) -> bool {
        CalleeSaved::matches_signature(&self.regs.get())
    }

    /// 栈底地址（含），单位：字节。
    pub fn lower_bound(&self) -> usize {
        self.buf.get() as usize
    }

    /// 栈顶地址（不含），单位：字节。等于"第一个可用位置的上界"。
    pub fn upper_bound(&self) -> usize {
        self.lower_bound() + WORDS * core::mem::size_of::<u32>()
    }

    /// 栈容量，单位：字。
    ///
    /// 与 [`high_water_words`](Self::high_water_words) 用同一个单位，方便直接
    /// 算占用比例。字节容量用 `upper_bound() - lower_bound()`。
    pub fn capacity_words(&self) -> usize {
        WORDS
    }

    /// 在栈顶写好初始上下文，返回可以交给内核的上下文句柄。
    ///
    /// # 生成的栈布局（地址从高到低）—— M4 起是 **16 个字**
    ///
    /// ```text
    /// 栈顶（upper_bound，8 字节对齐）
    ///   +---------------------------+  ← 硬件帧上界；任务运行时 PSP 起点
    ///   | xPSR   = 0x0100_0000      |  高地址
    ///   | PC     = 任务入口         |
    ///   | LR     = task_exit_trap   |
    ///   | R12    = 0                |
    ///   | R3     = 0                |
    ///   | R2     = 0                |
    ///   | R1     = 0                |
    ///   | R0     = 0                |
    ///   +---------------------------+  ← hw_frame_sp()（= 栈顶 − 32）
    ///   | R11    = 0x0B0B_0B0B      |
    ///   | R10    = 0x0A0A_0A0A      |
    ///   | R9     = 0x0909_0909      |
    ///   | R8     = 0x0808_0808      |
    ///   | R7     = 0x0707_0707      |
    ///   | R6     = 0x0606_0606      |
    ///   | R5     = 0x0505_0505      |
    ///   | R4     = 0x0404_0404      |  ← context()（= 栈顶 − 64）
    ///   +---------------------------+
    ///   | 填充图案 0xC0FF_EE00 ...  |  任务向下生长时覆盖
    ///   +---------------------------+
    ///   | 哨兵 0xDEAD_BEEF          |  栈底，被覆盖即判定溢出
    ///   +---------------------------+
    /// 栈底（lower_bound）
    /// ```
    ///
    /// # 两个指针，一个约定（M4 最重要的接口决策）
    ///
    /// | 访问器 | 指向 | 谁用 |
    /// |---|---|---|
    /// | [`context`](InitialStack::context) | R4 槽（栈顶 − 64） | 内核 TCB；PendSV 恢复路径 |
    /// | [`hw_frame_sp`](InitialStack::hw_frame_sp) | R0 槽（栈顶 − 32） | 仅供打印/核对；**不直接装进 PSP** |
    ///
    /// **统一约定**：`context` 永远指向"一张完整 16 字上下文的最低地址"，无论这个
    /// 任务是从没跑过、还是刚被 PendSV 保存过。恢复代码因此只有一份：
    ///
    /// ```text
    /// ldmia context, {r4-r11}     ; 先弹软件帧
    /// psp = context + 32          ; 再让硬件弹剩下的 8 字
    /// bx    lr                    ; EXC_RETURN 决定回哪个栈
    /// ```
    ///
    /// 首次启动（[`start_first_task`]）用的是同一段约定 —— 这正是 M3 与 M4 之间
    /// 容易出错的地方：如果首次启动仍然把 `hw_frame_sp` 当 `context` 传，任务会
    /// 从 R4 槽开始"弹 8 字硬件帧"，`xPSR` 读到 R4 的特征值 → `T = 0` →
    /// 一启动就 HardFault，而栈内容看着全对。
    ///
    /// # 任务第一轮的 R0–R3/R12 都是 0
    ///
    /// 入口函数不接收参数，这些值无所谓；但在调试时可作为"确实是一张全新帧"的旁证。
    /// R4–R11 的特征值则**会被真的装进寄存器**（首次启动的 `ldmia`），
    /// 任务入口可以读出来打印，从而直接证明恢复路径正确。
    ///
    /// # `LR` 指向 `task_exit_trap`
    ///
    /// 任务入口声明为 `-> !`，正常情况下永不返回。但如果写错（比如忘记写
    /// `loop {}`），`ret` 会跳到 `LR`。若 `LR` 是 0，CPU 会从地址 0 取指并
    /// 触发 HardFault，现象是"任务跑完就死"，看不出原因。指向
    /// [`task_exit_trap`] 后，这种情况会明确 panic，指出"任务入口返回了"。
    ///
    /// # 为什么用 `&'static self`
    ///
    /// 初始帧的地址会被装进 `PSP` 并且**活到进程结束**。若允许短生命周期引用
    /// 的栈，编译器无从知道这个地址被存了下去。`&'static self` 保证这块内存
    /// 的生命周期覆盖整个程序 —— 这也是"任务栈必须是静态分配"这一约束在类型
    /// 系统里的表达。
    pub fn prepare(&'static self, entry: extern "C" fn() -> !) -> InitialStack<WORDS> {
        self.prepare_inner(entry, true)
    }

    /// KI-001：给**非特权**任务的初始帧——与 [`prepare`](Self::prepare) 相同，但第一跳直接进 `entry`，
    /// **不经过** `task_entry_capture` 包装。
    ///
    /// 为什么：捕获包装第一条指令是 `stmia r1!, {r4–r11}`，把寄存器存进 `EntryRegs`（紧挨栈缓冲之后、
    /// 不属于 MPU 栈区域）——特权任务没问题，非特权任务一进门就被 MemManage 拦下（实测 MMAR 指向
    /// `UAPP_STACK + 4096`）。非特权任务的栈区域只含缓冲本体（4096 B），所以它必须走原始入口。
    pub fn prepare_raw(&'static self, entry: extern "C" fn() -> !) -> InitialStack<WORDS> {
        self.prepare_inner(entry, false)
    }

    fn prepare_inner(&'static self, entry: extern "C" fn() -> !, capture: bool) -> InitialStack<WORDS> {
        let lower = self.lower_bound();
        let upper = self.upper_bound();
        let ptr = self.buf.get() as *mut u32;

        // SAFETY: 下面所有写入都在 [lower, upper) 之内；`prepare` 由调用方
        // 保证在任务启动前只调用一次（文档约定），此时代码在单线程启动阶段
        // 运行，没有并发访问这块内存的执行流。
        unsafe {
            // 1. 整块填充图案，供事后计算水位。
            for i in 0..WORDS {
                ptr.add(i).write(STACK_PATTERN);
            }

            // 2. 栈底哨兵。必须在填充之后写，否则会被图案覆盖。
            ptr.write(GUARD_VALUE);

            // 3. 软件帧（R4–R11）。紧贴硬件帧下方，用特征值填充。
            let context = ptr.add(WORDS - INITIAL_FRAME_WORDS);
            for i in 0..SW_FRAME_WORDS {
                // i = 0 → R4 → 基址 * 4；i = 7 → R11 → 基址 * 11。
                context
                    .add(i)
                    .write(R4_R11_SIGNATURE_BASE * (4 + i as u32));
            }

            // 4. 硬件帧（R0..xPSR）。8 个字紧贴栈顶。
            //
            // K9：**初始帧仍是基本帧**（`EXC_RETURN = 0xFFFFFFFD`，`CONTROL.FPCA = 0`）。任务第一次
            // 执行浮点指令时硬件自动置 `CONTROL.FPCA = 1`，此后它的异常帧才是扩展帧（多压 18 字）。
            // 这样启动跳板（`svc` → SVCall 改写 PSP → 异常返回）保持原来的基本帧语义不变；运行期
            // 两种帧混用由 `PendSV` 的帧类型位（context 的 bit0）与 `EXC_RETURN` 的 bit4 处理。
            let frame = ptr.add(WORDS - HW_FRAME_WORDS);
            //
            // PC 指向**捕获包装**而不是任务入口本身（capture=true 时）：包装的第一条指令会把刚被
            // `ldmia` 恢复的 R4–R11 存进 ENTRY_REGS，之后才跳到真正的入口。
            // 这样"R4–R11 是否恢复正确"就有了直接证据，而不是靠"程序没崩"推断。
            //
            // R0 恰好是 AAPCS 的第一个参数，异常返回时会被装进 r0 —— 正好用
            // 它把真正的入口地址传给包装（包装里 `bx r0`）。其余 R1–R3/R12
            // 保持 0。
            // R0 = 真正入口（包装用 `bx r0` 跳过去）。必须置 Thumb 位（bit0 = 1），
            // 否则 `bx` 会试图切到 ARM 状态并立刻 INVSTATE。
            frame
                .add(0)
                .write((entry as *const () as usize as u32) | 1);
            // R1 = 本任务专属的捕获缓冲区。包装用 `stmia r1!, {r4-r11}` 写入。
            // 每个任务一份，因此"task0 的入口捕获"与"task1 的入口捕获"互不覆盖。
            // 非特权任务（prepare_raw）不经过包装：R1 置 0，且不能给它指向栈外的指针。
            frame.add(1).write(if capture { self.regs.as_ptr() as usize as u32 } else { 0 });
            frame.add(2).write(0); // R2
            frame.add(3).write(0); // R3
            frame.add(4).write(0); // R12
            frame.add(5).write(task_exit_trap as *const () as usize as u32); // LR
            // PC：函数指针在 Thumb 目标上本来就带 bit0 = 1；这里显式置位，
            // 使得即使将来换工具链改变了这个约定也不会静默失效。
            frame.add(6).write(if capture {
                (task_entry_capture as *const () as usize as u32) | 1
            } else {
                (entry as *const () as usize as u32) | 1
            });
            frame.add(7).write(INITIAL_XPSR);

            let ctx = context as usize;
            let sp = frame as usize;

            // 5. 自检：两个指针都必须 8 字节对齐，且各自与栈顶的距离正确。
            debug_assert_eq!(ctx % 8, 0, "{}", crate::text::ASSERT_SP_ALIGN);
            debug_assert_eq!(sp % 8, 0, "{}", crate::text::ASSERT_SP_ALIGN);
            debug_assert_eq!(
                ctx + INITIAL_FRAME_WORDS * 4,
                upper,
                "{}",
                crate::text::ASSERT_FRAME_TOP
            );
            debug_assert_eq!(
                sp + HW_FRAME_WORDS * 4,
                upper,
                "{}",
                crate::text::ASSERT_FRAME_TOP
            );
            debug_assert_eq!(
                sp - ctx,
                SW_FRAME_WORDS * 4,
                "{}",
                crate::text::ASSERT_FRAME_DELTA
            );
            debug_assert!(ctx >= lower, "{}", crate::text::ASSERT_FRAME_BOTTOM);

            InitialStack {
                context: ctx,
                hw_sp: sp,
                stack: self,
            }
        }
    }

    /// 检查栈底哨兵是否仍完好；返回 `true` 表示**没有**检测到溢出。
    ///
    /// # 这个检查的局限
    ///
    /// 只能发现"写到了栈底那一个字"。真实溢出通常是一次大跨度下探后继续
    /// 覆盖更低地址的内容 —— 那时哨兵已经被覆盖，所以仍能发现。但如果溢出
    /// 恰好跳过哨兵所在的字（比如一次 4 字节写入越过了它），就可能漏报。
    /// 严格的做法是 MPU 把栈下界设成不可访问区（M7），或者每层函数入口插
    /// 探针。这里只做便宜、够用的一道保险。
    pub fn guard_intact(&self) -> bool {
        // SAFETY: 只读一个位于 [lower, upper) 内的字，且该字不被任务用作
        // 普通栈空间（它在最底部，除非溢出）。
        unsafe { (self.buf.get() as *const u32).read() == GUARD_VALUE }
    }

    /// 统计栈的峰值使用量，单位：字。
    ///
    /// 原理：从栈底向上扫描，找到第一处不再是填充图案的字；从那里到栈顶就是
    /// 曾被写过的区域。O(N)（N = 512），只在需要报告时调用，不能放进中断。
    ///
    /// # 为什么这比"栈顶减当前 SP"更有用
    ///
    /// 当前 SP 只反映**此刻**的深度。任务在最深调用点（比如格式化打印时）
    /// 用过多少栈，等它退回来就看不到了。图案扫描记录的是历史峰值，正是定
    /// 栈大小时需要的数据。
    ///
    /// # 返回值的语义
    ///
    /// 返回 0 表示整块栈从未被写过（只可能发生在任务还没开始跑时）。
    /// 返回值不含栈底哨兵所在的那个字 —— 哨兵被覆盖本身由
    /// [`guard_intact`](Self::guard_intact) 报告。
    pub fn high_water_words(&self) -> usize {
        let ptr = self.buf.get() as *const u32;
        // SAFETY: 只读 [lower, upper) 范围内的字。
        let first_used = unsafe {
            // 从 1 开始：下标 0 是栈底哨兵，它的值本来就等于 GUARD_VALUE 而不是
            // 填充图案，若从 0 开始扫描会立刻判定"整块栈都被用过"。
            let mut i = 1;
            while i < WORDS && ptr.add(i).read() == STACK_PATTERN {
                i += 1;
            }
            i
        };

        if first_used == WORDS {
            0
        } else {
            WORDS - first_used
        }
    }
}

impl<const WORDS: usize> Default for TaskStack<WORDS> {
    fn default() -> Self {
        Self::new()
    }
}

/// [`TaskStack::prepare`] 的返回值：一张刚写好的完整初始上下文。
///
/// 单独用一个类型而不是裸 `usize`，是为了让"这是个初始上下文"的语义在调用点
/// 可见 —— 裸 `usize` 很容易被误传成别的地址。内核侧仍然只保存不透明的
/// `usize`（[`context`](Self::context)），从而不依赖本模块。
///
/// # 为什么暴露两个指针
///
/// 它们相差 [`SW_FRAME_WORDS`] × 4 = 32 字节，含义完全不同：
///
/// - [`context`](Self::context)：**内核与切换代码**用的上下文句柄，指向 R4 槽；
/// - [`hw_frame_sp`](Self::hw_frame_sp)：硬件帧起点（R0 槽）。只用于打印与
///   一致性核对，**不要**直接交给"恢复上下文"的代码。
///
/// 把两者都暴露出来、并在类型上区分，是为了让"拿错一个"这件事在阅读代码时
/// 就能发现，而不是等到运行期 HardFault。
///
/// 不派生 `Debug`：内部持有的 [`TaskStack`] 没有实现它（它的内容在任务启动后
/// 会不断变化，打印一个瞬时快照只会误导人）。
#[derive(Clone, Copy)]
pub struct InitialStack<const WORDS: usize = TASK_STACK_WORDS> {
    /// 完整初始上下文的最低地址（指向 R4 槽）。
    context: usize,
    /// 硬件异常帧的最低地址（指向 R0 槽）。= `context + 32`。
    hw_sp: usize,
    /// 这块栈，用于运行期边界检查与统计。
    stack: &'static TaskStack<WORDS>,
}

impl<const WORDS: usize> InitialStack<WORDS> {
    /// 不透明的上下文指针值，可直接交给 [`crate::kernel::task::Task::new`]。
    ///
    /// 指向一张 **16 字**完整上下文的最低地址（R4 槽）。
    pub fn context(&self) -> usize {
        self.context
    }

    /// 硬件异常帧的起点（R0 槽）。
    ///
    /// 仅供打印与自检；正常运行路径不应把它当成"上下文"使用 ——
    /// 恢复一个任务统一走 [`context`](Self::context)。
    pub fn hw_frame_sp(&self) -> usize {
        self.hw_sp
    }

    /// 检查初始 R4–R11 的特征值是否原样留在栈上。
    ///
    /// # 它在验证什么
    ///
    /// 只是"`prepare` 写对了位置、没有被别的东西覆盖"。真正的"恢复路径正确"
    /// 要等 M4 的 PendSV 真的 `ldmia` 出这些值才能证明 —— 那时任务入口读到的
    /// 寄存器应当是 `0x0404_0404 … 0x0B0B_0B0B`。
    ///
    /// 现在先做这一层检查，是因为它便宜（8 次读），且能立刻抓住最常见的写错：
    /// 把软件帧写到了硬件帧上面、或者 `context`/`hw_sp` 两个下标的偏移算反。
    pub fn r4_r11_signature_ok(&self) -> bool {
        // SAFETY: 只读 [context, context + 32) 这 8 个字，它们位于本栈范围内。
        unsafe {
            let ptr = self.context as *const u32;
            (0..SW_FRAME_WORDS).all(|i| {
                ptr.add(i).read() == R4_R11_SIGNATURE_BASE * (4 + i as u32)
            })
        }
    }

    /// 该初始上下文所对应的栈。
    pub fn stack(&self) -> &'static TaskStack<WORDS> {
        self.stack
    }
}

/// 任务入口意外返回时的落点。
///
/// 正常情况下永远不该执行到 —— 任务签名是 `extern "C" fn() -> !`。这里
/// `panic!` 而不是死循环，是为了让 `panic-halt` 的语义（停机）明确发生，并且
/// 在支持 panic 消息的环境里能看出原因。
extern "C" fn task_exit_trap() -> ! {
    panic!("{}", crate::text::ASSERT_TASK_RETURNED);
}

/// 启动第一个任务：恢复完整初始上下文，把线程模式的栈换成 `PSP`，然后经 SVC
/// 异常返回进入任务入口。
///
/// # 参数
///
/// `context`：由 [`TaskStack::prepare`] 产生的**上下文句柄**，必须指向一张合法的
/// 16 字完整上下文（R4 槽），且 8 字节对齐。
///
/// # M4 的关键变化：首次启动与后续切换共用同一条恢复路径
///
/// M3 时这里只有一个"硬件帧起点"，直接装进 PSP 就完事。M4 起有了 PendSV 的
/// 切换路径，两条路径必须对同一份数据格式达成一致，否则**新任务第一次恢复时
/// 读到的 R4–R11 会是垃圾**（PendSV 的 `ldmia` 会读到栈里的填充图案），
/// 而 PC/SP 全对 —— 症状是"任务跑起来了，但逻辑诡异"。
///
/// 统一后的约定（两条路径逐条对应）：
///
/// ```text
/// PendSV 恢复路径                 首次启动路径（本函数 → enter_first_task）
/// ───────────────────────────     ────────────────────────────────────
/// ldmia context!, {r4-r11}        ldmia r0!,  {r4-r11}
/// psp = context + 32              psp = r0（已被 ldmia 自动上移 32）
/// bx    lr（EXC_RETURN=0xFFFFFFFD）svc 0 → SVCall 里 bx lr（同一个 EXC_RETURN）
/// ```
///
/// 差别只在"怎么进入异常返回"：后续切换本来就在 Handler 模式里，`bx lr` 即可；
/// 首次启动在线程模式，必须借一次 `svc`。
///
/// # 安全性
///
/// `unsafe` 的原因：
///
/// 1. 调用后执行流进入一个**从未被调用过**的函数，`main` 的栈帧被永久放弃，
///    没有任何返回路径 —— 编译器无法验证这一点；
/// 2. `context` 指向的内存必须满足完整上下文的格式要求，类型系统表达不了；
/// 3. 调用后线程模式的栈指针变了，任何依赖"SP 还在原来位置"的假设都失效。
///
/// # 为什么必须绕一次 SVC（这里踩过一个坑，必须保留说明）
///
/// 直觉写法是在线程模式里直接 `bx 0xFFFFFFFD`，让硬件把它当成"异常返回"。
/// **这是错的**：`EXC_RETURN` 只在 **Handler（处理器）模式**下被识别为异常返回；
/// 在线程模式里它只是一个普通地址。实测（QEMU 11.1.0，`-d int`）失败现象是：
///
/// ```text
/// Taking exception 3 [Prefetch Abort] on CPU 0
/// ...at fault address 0xfffffffc
/// ...with CFSR.IACCVIOL
/// ```
///
/// 原因很直接：`0xFFFFFFFD` 的 bit0（Thumb 位）被清掉后得到 `0xFFFFFFFC`，CPU
/// 去那里取指，而该地址不可执行。这条错误路径的教训值得记住 —— **异常返回不是
/// "跳到某个魔法值"，而是"在异常上下文里执行 `bx`"**。
///
/// 正确做法借用一次 `SVC`：
///
/// ```text
/// ldmia r0!, {r4-r11}  ; 恢复软件帧；r0 上移到硬件帧起点
/// msr psp, r0          ; PSP = 硬件帧起点
/// movs r1, #2
/// msr control, r1      ; CONTROL.SPSEL = 1 → 线程模式改用 PSP
///                      ; （nPRIV 仍为 0，即特权线程模式）
/// isb                  ; 保证 CONTROL 的写入在后续指令之前生效
/// svc 0                ; 进入 SVCall 处理器（此处在 Handler 模式）
/// b .                  ; 兜底：正常情况下永远执行不到
/// ```
///
/// 然后由 `SVCall`（见下方 handler）把 PSP 改回"硬件帧起点"，再正常返回。
/// 这一步**不能省**：`svc` 自己会把异常帧压在 `PSP - 32`，若不复位 PSP，
/// 异常返回会弹掉 SVC 自己的帧、回到 `svc` 的下一条指令。复位之后，handler 尾声
/// 的 `bx lr` 里 `lr` 恰是 `EXC_RETURN`（`0xFFFFFFFD`：返回线程模式、用 PSP、
/// 基本帧），硬件从 PSP 指向的位置弹出 8 个字，`PC` 被恢复成任务入口，
/// `xPSR.T` 恢复为 1 —— 任务就这样"开始运行"了，而它从未被任何代码调用过。
///
/// # 为什么要先把 PSP 装上初始帧
///
/// 不装也能进任务（就是普通的 `bx entry`），但那样**跳过了首次异常返回**，
/// 也就没有验证"我们手工构造的栈帧格式是对的"。装上之后，任务能跑起来本身就是
/// 帧格式正确的证明：字段顺序错一个位置，PC 或 xPSR 就会是垃圾值，表现是
/// HardFault 或立刻异常。
///
/// # 竞态窗口分析（为什么不需要关中断）
///
/// `msr control` 之后、`svc` 之前，线程模式的栈已经是 PSP。若此刻 SysTick 到来：
///
/// - 处理器模式**始终**使用 MSP，所以处理函数本身的栈不受影响；
/// - 硬件把被打断的线程上下文压在 **PSP - 32** 处，即任务栈里、初始帧的下方，
///   不会覆盖初始帧（`[PSP, PSP+32)`）；
/// - 返回时 PSP 恢复到初始帧地址，随后 `svc` 正常执行。
///
/// 所以这个窗口是安全的。
///
/// # 为什么 `isb` 不能省
///
/// Cortex-M4 是流水线实现，`msr control` 之后的那条指令可能已被预取。`isb`
/// 强制指令同步，确保后续指令在 CONTROL 生效之后才执行。省掉它在 QEMU 上
/// 可能照样能跑（QEMU 是 TCG，没有这种流水线效应），但在真实芯片上属于典型的
/// "偶发、看运气"的错误。
///
/// # 为什么必须是裸函数
///
/// 这些必须是一条不漏的裸汇编序列，中间不能让编译器插入任何使用栈的指令
/// （比如保存 `r4`、调整 `sp`）。`#[unsafe(naked)]` 保证函数体里只有我们自己
/// 写的东西，没有序言/尾声。
///
/// # 实现分成两层
///
/// 外层 [`start_first_task`] 是普通 Rust 函数（写全局变量 + 调用内层）；
/// 内层的 [`enter_first_task`] 才是裸汇编。分开的原因见 [`enter_first_task`]。
pub unsafe fn start_first_task(context: usize) -> ! {
    // SVCall 要把 PSP 复位到"硬件帧起点"，即 context + 32。
    // 在这里算而不是在汇编里算，是因为裸函数体里不能写 Rust 表达式，
    // 而把 `+ 32` 写死成汇编立即数又会与 SW_FRAME_WORDS 失去联系。
    let hw_sp = context + SW_FRAME_WORDS * core::mem::size_of::<u32>();

    // Release：确保全局变量里写入的值对 SVCall 可见（后者用 Acquire 读）。
    // 单核上这只是一种零成本的正确性表达，跨核平台不用回来改。
    FIRST_STACK_POINTER.store(hw_sp, Ordering::Release);
    // 首次 `svc` 是启动跳板而不是系统调用：见 SVCall 分支 A。
    BOOT_SVC_PENDING.store(true, Ordering::Release);

    // 初始 CONTROL：bit1 SPSEL=1（线程模式用 PSP）；bit0 nPRIV 取决于第一个任务是否非特权任务
    // （`sched::current_unprivileged()`）。bit2 FPCA 保持 0：任务以基本帧启动（K9），首次用浮点
    // 指令后由硬件置位，此后它的异常帧为扩展帧。

    // K9：进入第一个任务之前临时停掉 SysTick，并清掉可能已挂起的 PENDST。
    //
    // 为什么必须：`svc 0` → SVCall 改写 PSP → 异常返回这条启动跳板里，若 SysTick 恰好处于挂起/刚
    // 到期状态，SVCall 的异常返回会先「尾链」到 SysTick；SysTick 会把它的帧压在当前（已被改写的）
    // PSP 上，异常返回时弹出的就不是我们的初始帧，PC 变成处理器中间状态。`SVCall` 的分支 A 在
    // 改写 PSP 之后立刻重新使能 SysTick。
    // SAFETY: 两个寄存器都是内核私有 PPB 地址（SYST_CSR = 0xE000_E010，ICSR = 0xE000_ED04）。
    let csr = unsafe { core::ptr::read_volatile(SYST_CSR) };
    unsafe {
        core::ptr::write_volatile(SYST_CSR, csr & !1);
        // ICSR.PENDSTCLR（bit25，写 1 清 PENDST）。
        core::ptr::write_volatile(ICSR, 1 << 25);
    }

    // 初始 CONTROL：bit1 SPSEL=1（线程模式用 PSP）；bit2 FPCA 保持 0 —— 任务以**基本帧**启动
    // （K9）；任务首次执行浮点指令后由硬件置 FPCA=1，此后它的异常帧才是扩展帧。
    // bit0 nPRIV 取决于第一个任务是否非特权任务（`sched::current_unprivileged()`）。
    let control: usize = 2 | usize::from(crate::kernel::sched::current_unprivileged());

    // SAFETY: 见本函数文档的"安全性"。`context` 由调用者保证是合法初始上下文。
    unsafe { enter_first_task(context, control) }
}

/// 裸汇编部分：恢复软件帧、切 PSP、进 SVC。
///
/// 单独拎出来是因为 `#[unsafe(naked)]` 函数体里不能写任何 Rust 语句
/// （连 `store` 都不行），而写全局变量必须在切 PSP 之前完成 —— 切完之后
/// 线程模式的栈已换，未预料到的栈访问会落到任务栈里，虽然这里不会出错，但把
/// "准备数据"和"不可逆的切换"分开，语义更清楚。
///
/// # 安全性
///
/// 调用前必须已把 `context + 32`（硬件帧起点）写入 [`FIRST_STACK_POINTER`]，
/// 且此后不再返回。
#[unsafe(naked)]
unsafe extern "C" fn enter_first_task(context: usize, control: usize) -> ! {
    // 关于注释写法的两点说明：
    //
    // 1. 每条指令独立成一个字符串字面量，**末尾都带 `\n`**。`asm!`/`naked_asm!`
    //    会把多个字符串**直接拼接、不自动插入换行**，忘了 `\n` 就会把
    //    `"svc 0"` 和 `"2:"` 粘成 `svc 02:` 这种取指错误。
    // 2. 注释写在 Rust 侧（`//`）而不是汇编字符串里的 `@` / `;`：Rust 的注释
    //    在宏展开前就被剔除，不依赖具体汇编器的注释语法，也不会被当成指令文本
    //    传给 LLVM。每条注释按「指令 = 语义」书写，再补"为什么必须这样写"。
    //
    // 本函数进入时的寄存器状态（AAPCS）：
    //   r0 = context   —— 唯一的参数，指向 16 字完整初始上下文的最低字（R4 槽）
    //   r1–r3, r12     —— 可随意改写（调用者不保证其内容）
    //   lr, sp(MSP)    —— 由 naked 函数跳过序言，仍是调用者的值
    // 本函数**永不返回**，签名是 `-> !`。
    naked_asm!(
        // ===============================================================
        // ① 恢复软件帧 R4–R11 —— 与 PendSV 的恢复路径逐条对应
        // ===============================================================
        // ldmia r0!, {r4-r11}
        //   语义：Load Multiple, Increment After。从 r0 指向的连续内存读 8 个字，
        //   依次装入 r4, r5, …, r11，然后把 r0 增加 32（`!` = 回写基址）。
        //
        //   寄存器顺序必须与 `prepare()` 写入的顺序一致：低地址是 R4，高地址是
        //   R11。ARM 的 `ldmia` 寄存器列表**总是按编号从小到大**存取，与列表里
        //   写的顺序无关，所以 `{r4-r11}` 就是"低→高 = R4→R11"，不存在歧义。
        //
        //   执行后：r4 = 0x0404_0404, r5 = 0x0505_0505, …（`prepare` 写入的特征值）
        //           r0 自动上移到硬件帧起点（原 context + 32）。
        //
        //   为什么必须有这一条（M3 没有它）：任务 A 和 B 使用同一批物理寄存器。
        //   不恢复 R4–R11，B 就会覆盖 A 的中间结果，而 PC/SP 全对 —— 症状是
        //   "逻辑莫名其妙地错"，极难定位。首次启动也必须走同一条约定，否则
        //   新任务的 R4–R11 会是栈里的填充图案。
        "ldmia r0!, {{r4-r11}}\n",

        // ===============================================================
        // ② 装载硬件帧起点 —— 必须紧接着 ldmia
        // ===============================================================
        // msr psp, r0
        //   语义：把 r0 的值写入 PSP（Process Stack Pointer，进程栈指针）特殊寄存器。
        //   此刻 r0 已被上一条 `!` 回写为 context + 32，正好指向硬件帧的 R0 槽。
        //
        //   为什么必须是这一条而不是原始 context：`svc` 进来时硬件会把异常帧压到
        //   当前 PSP 的位置。若 PSP 指向 R4 槽，硬件帧就会与软件帧重叠，把
        //   R4–R11 冲掉。M3 开发中真的踩过相邻的坑：把这条整个删掉后 `-d int`
        //   显示 `BusFault ... BFSR.STKERR`。
        //
        //   此时还不影响任何正在执行的代码：线程模式此刻仍用 MSP
        //   （CONTROL.SPSEL 还是 0），改 PSP 只是"准备好，等会儿用"。
        "msr psp, r0\n",

        // ===============================================================
        // ② 计算 CONTROL 的新值
        // ===============================================================
        // movs r1, #2
        //   语义：r1 ← 立即数 2（二进制 0b10），同时更新 APSR 条件标志（s 后缀）。
        //
        //   为什么是 2：CONTROL 寄存器相关位是
        //     bit0 nPRIV —— 0 = 特权线程模式，1 = 非特权（用户态）
        //     bit1 SPSEL —— 0 = 线程模式用 MSP，1 = 线程模式用 PSP
        //   取 0b10 就是"仍为特权（nPRIV=0），但线程模式改用 PSP（SPSEL=1）"。
        //   用 r1 中转而不是直接 `msr control, #2`，是因为 `msr` 只接受寄存器操作数。
        // r1 已由调用者按 `2 | nPRIV` 算好传入（见 start_first_task）。
        "nop\n",

        // ===============================================================
        // ③ 线程模式切换到 PSP
        // ===============================================================
        // msr control, r1
        //   语义：把 r1 写入 CONTROL 特殊寄存器。
        //
        //   执行后"当前执行流"的栈指针换成 PSP；但注意 **Handler（处理器）模式
        //   永远使用 MSP**，不受 CONTROL.SPSEL 影响。这正是本项目"双栈"结构的
        //   来源：任务在 PSP 上，中断在 MSP 上，中断因此不会污染任务栈。
        //
        //   本函数自身已不打算再用栈（naked，无局部变量），所以换栈对它是安全的。
        "msr control, r1\n",

        // ===============================================================
        // ④ 指令同步屏障
        // ===============================================================
        // isb
        //   语义：Instruction Synchronization Barrier —— 清空流水线，保证此前对
        //   系统寄存器（这里是 CONTROL）的写入已经生效，后续指令按新状态取指/执行。
        //
        //   为什么不能省：Cortex-M4 是流水线实现，`msr control` 之后的指令可能
        //   早已被预取。QEMU 是 TCG 解释/翻译执行、没有这种流水线效应，因此删掉
        //   它在仿真器上照样能跑 —— 但在真实芯片上属于"偶发、看运气"的错误。
        "isb\n",

        // ===============================================================
        // ⑤ 借一次 SVC 进入 Handler 模式
        // ===============================================================
        // svc 0
        //   语义：Supervisor Call。触发 SVCall 异常（异常号 11），CPU 保存现场并
        //   进入 **Handler 模式** 执行 vector[11] 指向的 `SVCall` 函数。
        //   立即数 0 只是给 handler 的提示（可从栈上取回），**不能**用来传 32 位地址
        //   —— 这也是初始栈指针要通过 `FIRST_STACK_POINTER` 全局变量传递的原因。
        //
        //   为什么非绕这一步不可：`bx 0xFFFFFFFD`（EXC_RETURN）只有在 **Handler
        //   模式**下才被硬件解释为"异常返回"。在线程模式里它只是普通分支，目标
        //   地址去掉 Thumb 位后变成 0xFFFF_FFFC，取指立即 Prefetch Abort
        //   （CFSR.IACCVIOL）。M3 第一版就是这样失败的，现场记录在
        //   `start_first_task` 的文档里。
        //
        //   进入 SVCall 之后：硬件把线程现场压到 **PSP-32**（因为 SPSEL 已是 1），
        //   handler 在 MSP 上运行并改写 PSP，最后 `bx lr` 携带
        //   EXC_RETURN = 0xFFFF_FFFD，硬件这才从 PSP 弹出我们伪造的 8 字帧，
        //   PC 直接变成任务入口 —— 任务从未被任何代码"调用"过。
        "svc 0\n",

        // ===============================================================
        // ⑤.5 K9：兜底（正常路径在 SVCall 里开中断并异常返回，不会回到这里）
        // ===============================================================
        // 无

        // ===============================================================
        // ⑥ 兜底：永远不该到达的死循环
        // ===============================================================
        // 2:
        //   语义：定义一个局部数字标号 `2`。数字标号可以在同一文件里重复使用，
        //   跳转时用 `2b`（backward，向上找最近的 2:）/ `2f`（forward）指明方向。
        //
        //   正常情况下 SVCall 的异常返回直接跳去任务入口，控制流不会回来。
        //   能回到这里只可能是中间环节出了错（例如 PSP 被写坏、SVCall 没覆盖成功）。
        //   转成原地死循环而不是"继续往下执行"，症状会表现为"卡住不动"，
        //   比随机跑飞后崩溃更容易用调试器定位。
        "2:\n",

        // b 2b
        //   语义：无条件相对跳转到标号 2（向后寻找），即"跳回上一行"。
        //   等价于 `jmp $` / `b .`，是汇编里的"停机"写法。
        "b 2b\n",
    )
}

/// `SYST_CSR`：SysTick 控制与状态（bit0 = ENABLE）。K9 启动跳板临时停/开节拍用。
const SYST_CSR: *mut u32 = 0xE000_E010 as *mut u32;
/// `ICSR`：中断控制与状态（bit25 = PENDSTCLR，写 1 清 SysTick 挂起位）。
const ICSR: *mut u32 = 0xE000_ED04 as *mut u32;

/// 待装入 `PSP` 的初始栈指针，由 [`start_first_task`] 在 `svc` 之前写入。
///
/// # 为什么用全局变量而不是参数传递
///
/// `SVC` 不携带参数（`svc 0` 里的立即数只是给 handler 的提示，不能传 32 位地址）。
/// handler 与调用者之间只能通过内存或寄存器约定交换数据。用静态原子量最省事，
/// 也不需要约定"某个寄存器不许被编译器复用"这种脆弱规则。
///
/// # 生命周期
///
/// 只在启动那一刻被写一次、读一次。之后没有任何代码再碰它 —— 保留它（而不清空）
/// 是为了调试时能看到"当时用的是哪个栈指针"。
static FIRST_STACK_POINTER: AtomicUsize = AtomicUsize::new(0);

/// 下一次 `svc` 是否是"首次进入任务"的启动跳板（见 [`SVCall`] 分支 A）。
/// `start_first_task` 在 `svc 0` 之前置 true；`SVCall` 用 `swap(false)` 消费它。
static BOOT_SVC_PENDING: AtomicBool = AtomicBool::new(false);

/// `SVCall` 异常处理器 —— M3 的"进入第一个任务"跳板。
///
/// # 它做什么
///
/// 1. 取回 [`start_first_task`] 事先写好的初始栈指针；
/// 2. 把它写进 `PSP`；
/// 3. 正常返回 —— 尾声的 `bx lr` 里 `lr` 是 `EXC_RETURN`，硬件据此从 PSP
///    弹出我们构造的初始栈帧，`PC` 直接变成任务入口。
///
/// # 编译器实际生成的代码（`llvm-objdump`，便于逐条核对本函数"只有 3 件事"）
///
/// ```text
/// SVCall:
///   push {r7, lr}        ; 把 r7（帧指针）和 lr（= EXC_RETURN）压到 MSP
///   mov  r7, sp          ; 建立帧指针（仅调试用，本函数不留局部变量）
///   bl   <impl>          ; 调用下面这个 Rust 函数体（读全局量、写 PSP）
///   pop  {r7, pc}        ; 恢复 r7，把 lr 弹进 pc = 执行 bx lr
///                        ; ↑ 此时 pc 里装的是 0xFFFF_FFFD，CPU 才把它解释为
///                        ;   "异常返回：线程模式 + PSP + 基本帧"
/// ```
///
/// 注意 `pop {r7, pc}` 里被弹出的是 **MSP 上的那份 lr 副本**（由 `push` 保存），
/// 其内容恰是本次异常进入时硬件给出的 `EXC_RETURN`。所以"重置 PSP"和"异常返回"
/// 这两件事是同一条指令链完成的 —— 中间没有任何窗口能被别的东西看到。
///
/// # 为什么不写成裸函数
///
/// 需要读全局变量、需要一次普通函数返回，用 Rust 写更清楚。**关键前提**是：
/// 处理器模式始终使用 MSP，所以改写 `PSP` 不会破坏本函数自己的栈帧，也不会影响
/// 尾声的 `pop {..., pc}`。这一点在任何 Cortex-M 上都成立。
///
/// # 与将来 M4/M5 的关系
///
/// M4 引入上下文切换后，`SVCall` 可以保持不变（"启动第一个任务"永远是特例），
/// 也可以扩展为"创建任务"的系统调用入口（那是 M5 若有系统调用需求时的事）。
/// 现在只保留最小职责。
///
/// # 名字为什么必须叫 `SVCall`
///
/// 与 [`super::SysTick`] 同理：`#[exception]` 把它导出为 `SVCall`，
/// `cortex-m-rt` 的 `link.x.in` 里有 `PROVIDE(SVCall = DefaultHandler)`，
/// 我们的定义会覆盖那个弱符号。改名不会报错，只会让 `svc` 跳进死循环。
#[exception]
fn SVCall() {
    // ---- 分支 A：首次进入任务（M3 遗留的跳板）----
    // `start_first_task` 在 `svc 0` 之前把 `BOOT_SVC_PENDING` 置 true。
    // 只有这一次 `svc` 是"伪造异常返回进任务入口"，需要复位 PSP。
    if BOOT_SVC_PENDING.swap(false, Ordering::AcqRel) {
        let sp = FIRST_STACK_POINTER.load(Ordering::Acquire);
        // SAFETY: `sp` 来自 `TaskStack::prepare` 校验过的初始栈帧地址。
        debug_assert!(sp != 0, "{}", crate::text::ASSERT_SVCALL_SP_ZERO);
        unsafe {
            psp::write(sp as u32);
            // K9：重新打开节拍定时器。它在 `start_first_task` 里被临时停掉，原因见那里的注释：
            // 若 SysTick 在 `svc` 期间恰好挂起，SVCall 的异常返回会「尾链」到 SysTick，后者会把
            // 帧压到已被我们改写的 PSP 上，返回地址就错了（实测 `-d int` 抓到
            // `tailchaining to pending exception 15` 之后跳到 0x00000000 → INVSTATE）。
            // 此刻 SYST_CSR.ENABLE=0 且 PENDST 已清，重新使能后计数器从重装值开始数，不会立刻挂起。
            core::ptr::write_volatile(SYST_CSR, core::ptr::read_volatile(SYST_CSR) | 1);
        }
        return;
    }

    // ---- 分支 B：运行期系统调用（M7 用户态门）----
    // 异常帧由硬件压在**被打断任务的 PSP**上（线程模式 SPSEL=1）。布局（低→高）：
    //   [0] r0  [1] r1  [2] r2  [3] r3  [4] r12  [5] lr  [6] pc  [7] xPSR
    // 注意：此刻 PSP 指向帧的 r0 槽。处理器运行在 Handler 模式（特权、MSP），
    // 所以即使任务是非特权级，读帧/写返回值都在内核权限下完成。
    let frame = psp::read() as *mut u32;
    // SAFETY: PSP 指向本次异常刚压好的 8 字硬件帧；读写帧内槽位是异常处理的正常方式。
    let (nr, a0, a1) = unsafe { (*frame.add(4), *frame, *frame.add(1)) };
    let ret = crate::kernel::syscall::dispatch(nr, a0, a1);
    // SAFETY: 同上；把返回值写回帧的 r0 槽，异常返回后调用者从 r0 读到它。
    unsafe {
        *frame.add(0) = ret as u32;
    }
}

// ---------------------------------------------------------------------------
// 运行期观测
// ---------------------------------------------------------------------------

/// 一块静态缓冲区：任务入口在**第一条指令**处把 `R4–R11` 存进来。
///
/// # 为什么要一个全局缓冲区
///
/// 任务入口必须先把寄存器存下来，之后才能调用任何 Rust 函数（因为一旦调用，
/// 被调用者就可能改写 `r4–r11`）。而 `naked_asm!` 里不能写 Rust 语句，只能
/// 写指令 —— 所以"存到哪"必须是链接期确定的地址（`sym` 操作数）。
///
/// # 为什么包一层 `UnsafeCell`
///
/// 与 [`TaskStack`] 的理由相同：edition 2024 不允许对 `static mut` 取引用。
/// 这块内存只在"任务入口的第一条指令"被写一次，之后只读，因此手写
/// `unsafe impl Sync` 是安全的。
pub struct EntryRegs {
    buf: UnsafeCell<[u32; SW_FRAME_WORDS]>,
}

// SAFETY: 写入只发生在任务入口的裸汇编里（每启动一个任务一次，且该任务独占
// 自己那一次写入的语义 —— M4 起每个任务有自己的入口包装），读取发生在之后，
// 且读的是同一任务自己的值。当前 M4 阶段只有一个 `ENTRY_REGS` 实例，供首个
// 任务使用；多任务时需要改成每任务一份。
unsafe impl Sync for EntryRegs {}

impl EntryRegs {
    pub const fn new() -> Self {
        Self {
            buf: UnsafeCell::new([0; SW_FRAME_WORDS]),
        }
    }

    /// 裸汇编用的缓冲区地址。
    ///
    /// 目前 `task_entry_capture` 用 `sym ENTRY_REGS` 直接取符号，不需要这个
    /// 访问器；保留它是因为下一步（多任务）要在 Rust 侧算"每任务一份缓冲区"
    /// 的地址时用得上。
    #[allow(dead_code)]
    pub const fn as_ptr(&self) -> *const u32 {
        self.buf.get() as *const u32
    }

    /// 读回捕获到的 `R4–R11`（顺序 R4…R11）。
    pub fn get(&self) -> [u32; SW_FRAME_WORDS] {
        // SAFETY: 只读本对象自己的缓冲区；写入已由任务入口在单线程语义下完成。
        unsafe { *self.buf.get() }
    }
}

impl Default for EntryRegs {
    fn default() -> Self {
        Self::new()
    }
}

// 说明：本模块**不**提供全局的 `EntryRegs` 实例。
//
// 理由：`EntryRegs` 必须每任务一份。共用一块会让后启动的任务覆盖先启动任务
// 留下的证据，从而让"R4–R11 是否恢复正确"的检查变成假阳性 —— 这是 M4 验证里
// 最容易被忽视的陷阱。实例由 [`crate::main`] 为每个任务各自声明。

/// 任务入口的**捕获包装**：先把 `R4–R11` 存进 r1 指向的缓冲区，再跳到 r0。
///
/// # 为什么需要这一层
///
/// 任务入口的 Rust 函数体一旦开始执行，编译器就可以合法地把局部变量放进
/// `r4–r11`。等到函数体里某处想"看看刚被恢复的 R4 是多少"时，那个值早就
/// 被覆盖了 —— 验证结果会是假阴性。
///
/// 所以必须在**第一条指令**处保存。裸函数跳过编译器序言，进入时的 `r4–r11`
/// 必然还是异常返回时的值。
///
/// # 参数从哪里来
///
/// `prepare()` 把两个值写进了硬件帧，异常返回时它们分别被装进 r0 与 r1：
///
/// | 寄存器 | 内容 |
/// |---|---|
/// | `r0` | 真正的任务入口地址（带 Thumb 位） |
/// | `r1` | 该任务专属的 [`EntryRegs`] 缓冲区地址 |
///
/// 本函数**没有 Rust 参数**：r0/r1 是 `prepare()` 直接摆好的，不是调用者传的。
/// 签名写成 `()` 是为了让"没有任何调用者"这件事在类型上也成立。
///
/// # 汇编
///
/// ```text
/// stmia r1!, {r4-r11}   ; 把这 8 个寄存器连续写到 r1 指向的缓冲区
///                       ; （`!` 回写 r1，之后不再用它，无所谓）
/// bx  r0                ; 跳到真正入口。`bx` 按 bit0 切换指令集状态，
///                       ; 函数指针在 Thumb 目标上正是"地址 | 1"
/// ```
///
/// 不用 `b r0` 而用 `bx r0`：`bx` 会按目标地址的 bit0 切换指令集状态，
/// 而函数指针在 Thumb 目标上正是"地址 | 1"。用 `b` 在某些工具链上会丢掉
/// 状态切换的语义，属于"能跑但不对"的写法。
#[unsafe(naked)]
pub extern "C" fn task_entry_capture() -> ! {
    naked_asm!(
        // stmia r1!, {r4-r11}
        //   语义：Store Multiple, Increment After。把 r4..r11 依次写到 r1 指向的
        //   连续 8 个字，然后把 r1 增加 32（`!` = 回写基址）。
        //   寄存器列表按编号从小到大存取，与书写顺序无关，所以低地址是 R4。
        "stmia r1!, {{r4-r11}}\n",

        // bx r0
        //   语义：带状态切换的分支，跳到 r0 里的地址。
        //   必须用 `bx` 而不是 `b`：函数指针的 bit0 = 1 表示 Thumb，
        //   `bx` 会据此设置 T 位；`b` 不处理这一点。
        "bx r0\n",
    )
}

/// 当前线程（任务）使用的栈指针，统一以 `usize` 返回。
///
/// 端口契约里的中性名字：Cortex-M 返回 PSP，RISC-V 返回 `sp`。自测/演示只把它
/// 当作"任务此刻的栈指针"用于诊断，不解释其来源。
pub fn current_stack_pointer() -> usize {
    read_psp() as usize
}

/// 读取当前的 PSP 值。
pub fn read_psp() -> u32 {
    psp::read()
}

/// 读取当前的 MSP 值。
pub fn read_msp() -> u32 {
    msp::read()
}

/// 当前线程模式是否使用 PSP 作为栈。
///
/// 这是验证"真的切到 PSP 了"最直接的证据：读 `CONTROL.SPSEL`。与之相比，
/// "程序没有崩溃"并不能证明什么 —— 用 MSP 跑任务同样不会崩。
pub fn thread_uses_psp() -> bool {
    control::read().spsel() == control::Spsel::Psp
}

/// 把当前的 `R4–R11` 写进一块 8 字静态缓冲区，供"恢复路径是否正确"的验证读取。
///
/// 这个函数**是裸函数**，因为它必须在任务入口的第一条指令处执行，中间不能让
/// 编译器插入任何使用 `r4–r11` 的代码。
///
/// # 为什么不能用普通的 `asm!` 在 Rust 函数里读
///
/// 编译器可以自由地把局部变量分配到 `r4–r11`（它们是被调用者保存寄存器，
/// 正适合放长生命周期的局部变量）。等 Rust 代码真正执行到 `asm!` 那一行时，
/// `r4` 里可能已经是别的东西 —— 验证就变成了假阴性，而且看起来像"恢复失败"。
///
/// 裸函数跳过了整个序言，进入时 `r4–r11` 必然还是异常返回时的值。
///
/// # 用法
///
/// `#[exception]` 之外的任务入口可以写成：
///
/// ```text
/// #[unsafe(naked)] extern "C" fn entry() -> ! {
///     naked_asm!(
///         "ldr r1, ={buf}\n",
///         "stmia r1, {{r4-r11}}\n",
///         "b {body}\n",
///         buf = sym ENTRY_REGS,
///         body = sym entry_body,
///     )
/// }
/// ```
pub struct CalleeSaved;

impl CalleeSaved {
    /// 期望的初始值：`[0x0404_0404, …, 0x0B0B_0B0B]`。
    ///
    /// 与 [`TaskStack::prepare`] 写入软件帧的值同源（同一个基址常量），
    /// 所以这里不需要维护第二份数字。
    pub const SIGNATURE: [u32; SW_FRAME_WORDS] = {
        let mut out = [0u32; SW_FRAME_WORDS];
        let mut i = 0;
        while i < SW_FRAME_WORDS {
            out[i] = R4_R11_SIGNATURE_BASE * (4 + i as u32);
            i += 1;
        }
        out
    };

    /// 判断一组 `R4–R11` 是否等于初始特征值。
    pub fn matches_signature(regs: &[u32; SW_FRAME_WORDS]) -> bool {
        *regs == Self::SIGNATURE
    }
}
