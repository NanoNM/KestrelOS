//! 任务栈、陷阱帧与"第一个任务"的启动（RISC-V RV32 机器模式）。
//!
//! # 为什么这些代码属于架构层，而不属于内核
//!
//! "一个任务的栈上要保存什么"完全是 **CPU 陷阱模型** 的产物：
//!
//! - RISC-V 陷入机器模式时，**硬件不往栈上压任何东西**：它只把返回地址写进
//!   `mepc`、把中断原因写进 `mcause`，通用寄存器原封不动。因此"保存现场"
//!   必须由我们自己的一条条 `sw` 完成（见 [`super::switch`]）；
//! - 恢复现场的方式是 `mret`：它把 `mepc` 装进 PC、把 `mstatus.MPIE` 复制到
//!   `mstatus.MIE`、把特权级设为 `mstatus.MPP`。所以一张可恢复的上下文
//!   除了通用寄存器之外，还必须带上 `mepc` 与 `mstatus` 两个 CSR；
//! - RV32 的栈必须 **16 字节对齐**（RISC-V psABI），因此帧大小取 16 的倍数。
//!
//! 内核对这些一无所知：它只看到一个不透明的 `usize` 上下文句柄（一张陷阱帧
//! 的最低地址）。另一侧 Cortex-M 端口把它当成"指向 R4 槽的异常帧"，两边同名
//! 同义。
//!
//! # 本模块提供什么
//!
//! - [`TaskStack`]：静态分配、16 字节对齐的任务栈，带填充图案、栈底哨兵与
//!   水位统计；`const fn new()` 可直接写成 `static`，不需要堆；
//! - [`TrapFrame`]：一张**完整可恢复上下文**的字节布局（32 个通用寄存器槽 +
//!   `mepc` + `mstatus` + 对齐填充 = 36 字 = 144 字节），陷阱入口、切换恢复、
//!   初始帧三处共用这同一个布局；
//! - [`TaskStack::prepare`]：在栈顶写好一张初始陷阱帧并返回 [`InitialStack`]；
//! - [`start_first_task`]：把该帧恢复进寄存器并 `mret` 进入任务入口。
//!
//! # 与 Cortex-M 端口的对照（同名同义）
//!
//! | 概念 | Cortex-M (`armv7m`) | 本端口 (`riscv32`) |
//! | --- | --- | --- |
//! | 上下文句柄 | 16 字异常帧最低字（R4 槽） | 36 字陷阱帧最低字（`x0` 槽，未用） |
//! | 硬件自动保存 | 8 字硬件帧 | **无**（全部由软件保存） |
//! | 帧里的控制状态 | `xPSR` / `PC` / `LR` | `mstatus` / `mepc` / `ra` |
//! | 进入任务的方式 | 伪造异常返回（`EXC_RETURN`） | `csrw mepc/mstatus` + `mret` |
//! | 帧大小 | 64 字节 | 144 字节 |
//!
//! # 明确没做什么
//!
//! - **没有浮点/向量上下文**：本端口的目标是 RV32IMAC（无 F/D/V）。任务里
//!   使用浮点指令会因指令非法陷入陷阱并停机，而不是静默污染别的任务；
//! - **没有独立的中断栈**：陷阱帧与 Rust 陷阱处理函数都运行在**被打断任务
//!   自己的栈**上（Cortex-M 用 MSP 另有一叠）。因此每个任务的栈必须同时容纳
//!   自己的调用深度 + 一层陷阱帧 + 陷阱处理路径。见 [`TASK_STACK_WORDS`]；
//! - **没有特权级切换**：任务与内核都在机器模式（M-mode），没有 S/U 模式；
//! - **没有栈溢出保护硬件**：只有软件哨兵字（[`TaskStack::guard_intact`]），
//!   没有 PMP 保护的栈下界。

use core::cell::UnsafeCell;

/// 任务栈的容量，单位：字（1 字 = 4 字节）。
///
/// 1024 字 = 4 KiB。为什么比 Cortex-M 端口的 2 KiB 大一倍：
///
/// - RISC-V 没有独立的处理器栈：一次定时器陷阱会把 144 字节的陷阱帧压到
///   **被打断任务**的栈上，随后 `sched::on_tick` / `on_context_saved` 也在
///   同一叠栈上运行。Cortex-M 端口这部分开销落在 MSP 上，不占任务栈；
/// - 自测套件里编排者任务在最深处会同时持有格式化打印的 256 字节缓冲与一层
///   陷阱帧；
/// - 8 个静态任务 × 4 KiB = 32 KiB，对 QEMU virt 的 16 MiB 链接区不值一提。
///
/// 这个值同样**没有经过最坏路径的严格标定**；`high_water_words()` 的实测水位
/// 是将来重新定值的依据（演示固件每个周期都会打印它）。
pub const TASK_STACK_WORDS: usize = 1024;

/// 栈的填充图案，用于事后统计水位。
///
/// 选 `0xC0FF_EE00`（"coffee"）与 Cortex-M 端口保持同一个值：它不太可能被
/// 正常数据偶然写出来，两个端口的"已用栈"读数因此可以直观对比。
const STACK_PATTERN: u32 = crate::kernel::task::STACK_PATTERN_WORD;

/// 栈底哨兵字的值。与填充图案不同：被覆盖即可判定越界。
const GUARD_VALUE: u32 = crate::kernel::task::STACK_GUARD_WORD;

/// 陷阱帧的字数：32 个寄存器槽 + `mepc` + `mstatus` + 2 个对齐填充字。
///
/// 32 个寄存器槽里槽 0 对应 `x0`（恒为零，从不恢复，留槽只为让
/// "槽号 = 寄存器号"这一条规则没有例外）；槽 1..=31 对应 `x1..x31`。
/// 32 + 2 = 34 字不是 16 的倍数，因此再补 2 个填充字凑到 36 字 = 144 字节。
pub const TRAP_FRAME_WORDS: usize = 36;

/// 一张陷阱帧的字节数（144 = 9 × 16）。16 字节对齐是 RISC-V psABI 的栈对齐
/// 要求，也是 `prepare()` 把帧紧贴栈顶摆放的前提。
pub const TRAP_FRAME_BYTES: usize = TRAP_FRAME_WORDS * 4;

/// 槽位偏移（字节）：寄存器 `xN` 在帧内的位置 = `N * 4`。
///
/// 陷阱入口的 `sw xN, 4*N(sp)` 与恢复代码的 `lw xN, 4*N(t0)` 都按这条规则
/// 逐条写死（`naked_asm!` 里不能写 Rust 表达式），由下面的编译期断言把
/// [`TrapFrame`] 的结构体布局和这些数字钉在一起。
pub(crate) const REG_RA_OFFSET: usize = 4; // x1
pub(crate) const REG_SP_OFFSET: usize = 8; // x2（仅保存供诊断；恢复时 sp 由帧地址推出）
pub(crate) const REG_A0_OFFSET: usize = 40; // x10
pub(crate) const REG_T0_OFFSET: usize = 20; // x5
pub(crate) const MEPC_OFFSET: usize = 128;
pub(crate) const MSTATUS_OFFSET: usize = 132;

/// 一张完整可恢复的任务上下文（陷阱帧）。
///
/// # 布局（地址从低到高；`context` 指向最底部）
///
/// ```text
/// 偏移   槽位              内容
///   0    regs[0]  (x0)     未用（x0 恒为零，写什么都不恢复）
///   4    regs[1]  (ra)     返回地址
///   8    regs[2]  (sp)     陷入时的栈指针（仅供诊断；恢复时 sp = 帧地址 + 144）
///  12    regs[3]  (gp)     全局指针（本端口不依赖 gp 放松，原样保存/恢复）
///  16    regs[4]  (tp)     线程指针
///  20    regs[5]  (t0)     ┐
///  24    regs[6]  (t1)     │ 调用者保存寄存器
///  28    regs[7]  (t2)     ┘
///  32    regs[8]  (s0/fp)  ┐
///  36    regs[9]  (s1)     │
///  40    regs[10] (a0)     │
///  44    regs[11] (a1)     │
///  ...   ...              │ x8..x31 全部逐槽保存（这里画的是槽号 = 寄存器号）
/// 124    regs[31] (t6)     ┘
/// 128    mepc              陷入时的 PC（任务入口 / ecall 之后的下一条指令）
/// 132    mstatus           陷入时的 mstatus（含 MIE/MPIE/MPP）
/// 136    _pad[0]           对齐填充（无意义）
/// 140    _pad[1]           对齐填充（无意义）
/// ```
///
/// # 为什么连调用者保存寄存器也要保存
///
/// 上下文切换不是函数调用。任务 A 在 `t0`/`a0` 里放着中间值时被时钟打断，
/// 若恢复任务 B 时不还原这些寄存器，A 回来就会看到一个被 B 改过的值 ——
/// 而 PC/SP 全对，症状是"逻辑莫名其妙地错"。所以这里**保存全部 x1..x31**，
/// 不做调用者/被调用者区分：简单、可逐条核对，代价只是每次陷阱多几条 `sw`。
///
/// # 为什么 `mepc` / `mstatus` 要放进帧里
///
/// `mret` 不是"跳到 mepc 并开中断"这么简单：它还从 `mstatus.MPIE` 恢复
/// `MIE`、从 `MPP` 恢复特权级。任务 A 被切换走之后，这两个 CSR 会被任务 B
/// 的恢复路径覆盖，因此它们**必须**是每任务一份的状态，随帧保存、随帧恢复。
/// 这也是 RISC-V 与 Cortex-M 的一个本质差别：Cortex-M 把返回状态编码在
/// `EXC_RETURN`（在 `lr` 里）；RISC-V 放在 CSR 里。
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct TrapFrame {
    /// `regs[i]` = 寄存器 `x_i` 的槽（`regs[0]` 未用）。
    pub regs: [u32; 32],
    /// 陷入时的程序计数器。
    pub mepc: u32,
    /// 陷入时的机器状态寄存器。
    pub mstatus: u32,
    /// 对齐填充（把帧补齐到 144 字节）。
    pub _pad: [u32; 2],
}

// 编译期把结构体布局与汇编里写死的偏移钉在一起：任何一边改了而另一边没跟上，
// 构建立刻失败，而不是在运行期恢复出错位的寄存器。
const _: () = {
    assert!(core::mem::size_of::<TrapFrame>() == TRAP_FRAME_BYTES);
    assert!(core::mem::offset_of!(TrapFrame, regs) == 0);
    assert!(core::mem::offset_of!(TrapFrame, mepc) == MEPC_OFFSET);
    assert!(core::mem::offset_of!(TrapFrame, mstatus) == MSTATUS_OFFSET);
    assert!(MEPC_OFFSET == TRAP_FRAME_WORDS * 4 - 16);
    assert!(MSTATUS_OFFSET == TRAP_FRAME_WORDS * 4 - 12);
    assert!(REG_RA_OFFSET == 1 * 4);
    assert!(REG_SP_OFFSET == 2 * 4);
    assert!(REG_T0_OFFSET == 5 * 4);
    assert!(REG_A0_OFFSET == 10 * 4);
    assert!(TRAP_FRAME_BYTES % 16 == 0);
};

/// `mstatus.MPP = 0b11`（Machine）：`mret` 之后仍在机器模式。
const MSTATUS_MPP_MACHINE: u32 = 0b11 << 11;
/// `mstatus.MPIE = 1`：`mret` 时把 `MIE` 置 1（任务里开中断）。
const MSTATUS_MPIE: u32 = 1 << 7;

/// 初始 `mstatus`：MPP=Machine、MPIE=1、MIE=0。
///
/// # 为什么是 `0x1880`
///
/// ```text
/// bit 12:11  MPP  = 11  → mret 后回到机器模式
/// bit 7      MPIE = 1   → mret 后 MIE ← MPIE = 1（任务一启动就开中断）
/// bit 3      MIE  = 0   → mret 之前（以及帧恢复期间）不响应中断
/// ```
///
/// `MIE=0` 很重要：恢复路径正在逐条 `lw` 寄存器，此时若来一个中断，硬件会
/// 把任务再次打断并往同一个栈上压第二张帧 —— 而 `sp` 还没从帧里恢复好。
/// `mret` 是一条原子地把 `MPIE` 复制到 `MIE` 的指令，因此"开中断"与"跳到
/// 任务入口"之间没有窗口。
pub(crate) const INITIAL_MSTATUS: u32 = MSTATUS_MPP_MACHINE | MSTATUS_MPIE;

/// 初始 `s0`–`s11` 的特征值基址（仅诊断用）。
///
/// 与 Cortex-M 端口"R4–R11 填特征值"的思路一致：`prepare()` 把被调用者保存
/// 寄存器 `x8, x9, x18..x27` 填成 `寄存器号 × 0x0101_0101`，任务入口若把它们
/// 打印出来，一眼能看出恢复路径是否正确（`0x0808_0808` 对 → 正确；
/// `0xC0FF_EE00` → 恢复时读到了栈的填充区）。本端口的自测/Demo 不读这些值，
/// 它们只是留在栈帧里的可观测痕迹。
const CALLEE_SAVED_SIGNATURE_BASE: u32 = 0x0101_0101;

/// 一块静态分配的任务栈。
///
/// # 为什么包一层 `UnsafeCell`
///
/// 栈内存必须在任务运行期间被**可变**访问（任务自己压栈、陷阱入口写帧、
/// 架构层写初始帧），而这个对象又是 `static` 的。edition 2024 不允许对
/// `static mut` 取引用，所以用 `UnsafeCell` + 手写 `unsafe impl Sync` 表达
/// "这块内存的同步由端口自己保证"。
///
/// # 为什么 `#[repr(align(16))]`
///
/// RISC-V psABI 要求栈 16 字节对齐；让栈底 16 字节对齐、容量取 16 的倍数
/// （1024 字 = 4096 字节），栈顶就必然 16 字节对齐，不必在运行期检查。
#[repr(align(16))]
pub struct TaskStack<const WORDS: usize = TASK_STACK_WORDS> {
    buf: UnsafeCell<[u32; WORDS]>,
}

// SAFETY: 约定同 Cortex-M 端口：
// 1. `prepare()` 只在任务启动前调用一次（单线程启动阶段）；
// 2. 之后只有该任务自己在跑时才会写这块内存（压栈 / 陷阱帧 / 处理函数）；
// 3. 其它执行流只做只读统计（`high_water_words` / `guard_intact`）。
unsafe impl<const WORDS: usize> Sync for TaskStack<WORDS> {}

impl<const WORDS: usize> TaskStack<WORDS> {
    /// 构造一块全零的静态栈（`const fn`，可直接写成 `static`）。
    ///
    /// 真正要用的填充图案、栈底哨兵与初始帧由 [`prepare`](Self::prepare) 写入。
    pub const fn new() -> Self {
        Self {
            buf: UnsafeCell::new([0; WORDS]),
        }
    }

    /// 栈底地址（含），单位：字节。
    pub fn lower_bound(&self) -> usize {
        self.buf.get() as usize
    }

    /// 栈顶地址（不含），单位：字节。
    pub fn upper_bound(&self) -> usize {
        self.lower_bound() + WORDS * core::mem::size_of::<u32>()
    }

    /// 栈容量，单位：字（与 [`high_water_words`](Self::high_water_words) 同单位）。
    pub fn capacity_words(&self) -> usize {
        WORDS
    }

    /// 在栈顶写好一张初始陷阱帧，返回可以交给内核的上下文句柄。
    ///
    /// # 生成的栈布局（地址从高到低）
    ///
    /// ```text
    /// 栈顶（upper_bound，16 字节对齐）
    ///   +---------------------------+  ← sp 初值 = upper_bound
    ///   | 帧填充字（高位）...        |
    ///   | mstatus = 0x0000_1880     |  ← 帧内偏移 132
    ///   | mepc    = 任务入口        |  ← 帧内偏移 128
    ///   | t6..s2（初始 0）...        |
    ///   | s1 = 0x0909_0909          |  ← 特征值（仅诊断）
    ///   | s0 = 0x0808_0808          |  ← 特征值（仅诊断）
    ///   | t2..t0、gp、tp、sp、ra     |
    ///   | ra = task_exit_trap       |  ← 任务入口意外返回时的落点
    ///   | （x0 槽未用）              |
    ///   +---------------------------+  ← context()（= upper − 144）
    ///   | 填充图案 0xC0FF_EE00 ...  |  任务与陷阱处理向下生长时覆盖
    ///   +---------------------------+
    ///   | 哨兵 0xDEAD_BEEF          |  栈底，被覆盖即判定溢出
    ///   +---------------------------+
    /// 栈底（lower_bound）
    /// ```
    ///
    /// # 初始寄存器的取值
    ///
    /// | 槽 | 值 | 理由 |
    /// | --- | --- | --- |
    /// | `ra` (x1) | [`task_exit_trap`] | 任务入口声明为 `-> !`；若写错成会返回的函数，`ret` 会落到这里明确 panic，而不是跳到地址 0 触发一个难懂的取指异常 |
    /// | `sp` (x2) | `upper_bound` | 任务从自己的栈顶开始向下生长 |
    /// | `s0`,`s1`,`s2`–`s11` | `寄存器号 × 0x0101_0101` | 诊断特征值（见 [`CALLEE_SAVED_SIGNATURE_BASE`]） |
    /// | `mepc` | 任务入口地址 | `mret` 跳到这里 |
    /// | `mstatus` | `0x1880` | MPP=M、MPIE=1、MIE=0，见 [`INITIAL_MSTATUS`] |
    /// | 其余 | 0 | 入口函数不接收参数；0 是"全新帧"的旁证 |
    ///
    /// # 为什么用 `&'static self`
    ///
    /// 帧的地址会被装进任务的 `sp` 并活到固件结束。`&'static self` 让"任务栈
    /// 必须静态分配"这一约束在类型上成立。
    pub fn prepare(&'static self, entry: extern "C" fn() -> !) -> InitialStack<WORDS> {
        let lower = self.lower_bound();
        let upper = self.upper_bound();
        let ptr = self.buf.get() as *mut u32;
        // `add` 是 unsafe 的指针运算，单独提出来（下面整段写入都在 unsafe 块里）。
        let frame_addr = unsafe { ptr.add(WORDS - TRAP_FRAME_WORDS) } as usize;

        // SAFETY: 下面所有写入都落在 [lower, upper) 之内；调用方保证 `prepare`
        // 在任务启动前只调用一次，此时代码运行在单线程启动阶段，没有并发访问。
        unsafe {
            // 1. 整块填充图案（供事后计算水位）。
            for i in 0..WORDS {
                ptr.add(i).write(STACK_PATTERN);
            }
            // 2. 栈底哨兵。必须在填充之后写。
            ptr.write(GUARD_VALUE);

            // 3. 初始陷阱帧：整帧先清零，再填有意义的槽。
            let mut frame = TrapFrame {
                regs: [0; 32],
                mepc: entry as *const () as usize as u32,
                mstatus: INITIAL_MSTATUS,
                _pad: [0; 2],
            };
            // 被调用者保存寄存器的特征值（x8, x9, x18..=x27）。仅诊断用。
            for i in [8usize, 9, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27] {
                frame.regs[i] = CALLEE_SAVED_SIGNATURE_BASE * i as u32;
            }
            frame.regs[1] = task_exit_trap as *const () as usize as u32; // ra
            frame.regs[2] = upper as u32; // 初始 sp

            (frame_addr as *mut TrapFrame).write(frame);

            let ctx = frame_addr;
            // 4. 自检：帧必须 16 字节对齐、紧贴栈顶、且不越过栈底。
            debug_assert_eq!(ctx % 16, 0, "{}", crate::text::ASSERT_SP_ALIGN);
            debug_assert_eq!(ctx + TRAP_FRAME_BYTES, upper, "{}", crate::text::ASSERT_FRAME_TOP);
            debug_assert!(ctx >= lower, "{}", crate::text::ASSERT_FRAME_BOTTOM);

            InitialStack { context: ctx, stack: self }
        }
    }

    /// 检查栈底哨兵是否仍完好；`true` 表示**没有**检测到溢出。
    ///
    /// 局限与 Cortex-M 端口相同：只能发现"写到了栈底那一个字"。严格做法需要
    /// PMP 保护栈下界，本端口未实现。
    pub fn guard_intact(&self) -> bool {
        // SAFETY: 只读 [lower, upper) 内的栈底字（正常只有溢出才会写它）。
        unsafe { (self.buf.get() as *const u32).read() == GUARD_VALUE }
    }

    /// 统计栈的峰值使用量，单位：字。
    ///
    /// 从栈底向上扫描，找到第一处不再是填充图案的字；从那里到栈顶就是曾被
    /// 写过的区域（包含 `prepare` 写入的初始帧，以及每次陷阱压入的帧）。
    /// O(N)（N = 1024），只在报告时调用，**不能放进中断/陷阱路径**。
    ///
    /// 返回 0 表示整块栈从未被写过。返回值不含栈底哨兵那个字。
    pub fn high_water_words(&self) -> usize {
        let ptr = self.buf.get() as *const u32;
        // SAFETY: 只读 [lower, upper) 范围内的字。
        let first_used = unsafe {
            // 从 1 开始：下标 0 是栈底哨兵，它本来就等于 GUARD_VALUE 而不是
            // 填充图案，从 0 开始会立刻误判为"整块栈都被用过"。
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

/// [`TaskStack::prepare`] 的返回值：一张刚写好的初始上下文。
///
/// 单独用一个类型而不是裸 `usize`，是为了让"这是个初始上下文"的语义在调用点
/// 可见；内核侧仍然只保存不透明的 `usize`（[`context`](Self::context)）。
#[derive(Clone, Copy)]
pub struct InitialStack<const WORDS: usize = TASK_STACK_WORDS> {
    /// 陷阱帧的最低地址（`context`）。
    context: usize,
    /// 这块栈，用于边界核对与统计。
    stack: &'static TaskStack<WORDS>,
}

impl<const WORDS: usize> InitialStack<WORDS> {
    /// 不透明的上下文指针值，可直接交给 [`crate::kernel::task::Task::new`]。
    ///
    /// 指向一张 36 字（144 字节）陷阱帧的最低地址，落在
    /// `[stack.lower_bound(), stack.upper_bound()]` 之内（`Task::new` 的
    /// debug_assert 会核对）。
    pub fn context(&self) -> usize {
        self.context
    }

    /// 该初始上下文所对应的栈。
    pub fn stack(&self) -> &'static TaskStack<WORDS> {
        self.stack
    }
}

/// 任务入口意外返回时的落点（初始帧的 `ra`）。
///
/// 任务签名是 `extern "C" fn() -> !`，正常情况下永远不会执行到这里。若真的
/// 返回了，`ret` 跳到本函数并 `panic!`，由 panic handler 打印原因后停机 ——
/// 比跳到地址 0 触发一个看不出原因的取指异常好。
extern "C" fn task_exit_trap() -> ! {
    panic!("{}", crate::text::ASSERT_TASK_RETURNED);
}

/// 启动第一个任务：恢复初始陷阱帧并 `mret` 进入任务入口。永不返回。
///
/// # 参数
///
/// `context`：由 [`TaskStack::prepare`] 产生的上下文句柄（陷阱帧地址），必须
/// 16 字节对齐且帧内容合法。
///
/// # 它做的事
///
/// 与后续的每一次任务切换**共用同一条恢复路径**
/// （[`super::switch::restore_context`]）：
///
/// ```text
/// t0 = context
/// mepc    ← frame.mepc      （= 任务入口）
/// mstatus ← frame.mstatus   （= 0x1880：MPP=M、MPIE=1、MIE=0）
/// x1,x3..x31 ← frame.regs[1..31]（sp/a0/t0 最后单独处理）
/// sp = context + 144
/// a0 ← frame.regs[10]
/// t0 ← frame.regs[5]
/// mret                      （PC ← mepc，MIE ← MPIE = 1）
/// ```
///
/// 所以"任务第一次被调度"与"任务被抢占后恢复"走的是同一段代码、同一种帧
/// 格式 —— 格式若不一致，新任务第一次恢复就会出错，而不是等到第二次切换。
///
/// # Safety
///
/// 1. 调用后执行流进入一个从未被调用过的函数，启动路径的栈帧被永久放弃，
///    没有任何返回路径 —— 类型系统表达不了这一点；
/// 2. `context` 必须指向一张合法的陷阱帧（[`TaskStack::prepare`] 的产物）；
/// 3. 调用后 `sp` 换成任务栈，任何依赖"SP 还在原来的位置"的假设都失效。
pub unsafe fn start_first_task(context: usize) -> ! {
    // SAFETY: 见函数文档；`context` 是 `prepare` 写好的陷阱帧地址。
    unsafe { super::switch::restore_context(context as *const TrapFrame) }
}

/// 当前栈指针（`sp`）。
///
/// 端口契约里的中性名字：Cortex-M 端口返回 PSP，RISC-V 端口返回 `sp`。
/// 任务运行期间 `sp` 指向该任务自己的栈（陷阱帧之下）；自测/演示只把它当作
/// "任务此刻的栈指针"用于诊断，不解释其来源。
#[inline]
pub fn current_stack_pointer() -> usize {
    let sp: usize;
    // SAFETY: 读 sp 是纯寄存器读，不涉及内存。
    unsafe {
        core::arch::asm!("mv {}, sp", out(reg) sp, options(nomem, nostack, preserves_flags));
    }
    sp
}

/// 让 `naked_asm!` 的符号引用参与编译期检查：`restore_context` 在
/// [`super::switch`] 里定义，这里只确保本模块对它的引用名字拼写正确。
#[allow(unused_imports)]
use super::switch::restore_context as _;
