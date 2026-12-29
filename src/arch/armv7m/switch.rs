//! PendSV 上下文切换 —— M4 的核心。
//!
//! # 这个模块做什么
//!
//! 把"CPU 此刻的寄存器状态"存进当前任务的栈里，把"另一个任务的栈里存着的
//! 寄存器状态"装回 CPU。其余一切（决定切给谁）交给内核，本模块只负责"切"。
//!
//! # 一张完整上下文在栈上的布局（16 字）
//!
//! ```text
//! 低地址  context →  R4
//!                    R5
//!                    R6
//!                    R7        ← `stmdb r0!, {r4-r11}` 写这 8 个字
//!                    R8
//!                    R9
//!                    R10
//!                    R11
//!                    R0
//!                    R1
//!                    R2
//!                    R3        ← 硬件异常入栈写这 8 个字
//!                    R12
//!                    LR
//!                    PC
//! 高地址             xPSR
//! ```
//!
//! 硬件压的是上面那 8 个（"被调用者保存"约定之外的），软件补的是下面那 8 个
//! （R4–R11）。恢复顺序必须**先软件后硬件**：先 `ldmia` 把 PSP 上移到硬件帧
//! 起点，再让 `bx lr` 的异常返回弹掉剩下的 8 个字。
//!
//! # 为什么 EXC_RETURN 的 bit2 要检查
//!
//! 任务启动**之前**，线程模式用的是 MSP（`CONTROL.SPSEL = 0`），此时 PSP 是
//! 未初始化的（复位值是 0）。这个阶段 SysTick 已经在跑，每 tick 都会置
//! `PENDSVSET`，于是 PendSV 会真的进入 —— 如果此时还去 `mrs r0, psp` 然后
//! `stmdb r0!, {r4-r11}`，就会往地址 0 附近写 32 字节，直接踩坏内存。
//!
//! 所以入口必须先判断"被打断的上下文用的是哪个栈"：
//!
//! | `EXC_RETURN` | bit2 | 被打断者用的栈 | 处理 |
//! |---|---|---|---|
//! | `0xFFFFFFFD` | 1 | PSP | 正常保存/恢复 |
//! | `0xFFFFFFF9` | 0 | MSP | **跳过切换**，只计数 |
//! | `0xFFFFFFF1` | 0 | MSP（返回 Handler） | 同上 |
//!
//! 判断用 `tst lr, #4` + `beq`，两条指令。
//!
//! # 为什么 `push {r3, lr}` 里要带一个 r3
//!
//! 只为**凑齐 8 字节**。AAPCS 要求调用点 SP 8 字节对齐；`push {lr}` 只压 4
//! 字节，会让 `bl` 之后被调用的 Rust 函数看到未对齐的栈，在带 SIMD/浮点的
//! 架构上会直接崩，在 Cortex-M 上则可能触发 `UsageFault.STKALIGN`（若后续
//! 异常入栈时 SP 不对齐）。压偶数个寄存器是最便宜的修法。
//!
//! # 与内核的边界
//!
//! 本模块**不知道**就绪队列、优先级、时间片。它只调用
//! [`crate::kernel::sched`] 的两个动作：记下旧 PSP、取回新 PSP。

use core::arch::naked_asm;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::kernel;

/// PendSV 异常真正被 CPU 执行的次数（含"未切换"的早期调用）。
///
/// 保留 M2 时代的语义：它与 tick 计数应当同步增长。分开统计
/// [`CONTEXT_SWITCHES`] 是为了区分"异常进来了"与"真的换了任务"。
static PENDSV_ENTERED: AtomicU32 = AtomicU32::new(0);

/// 真正发生了上下文切换的次数。
static CONTEXT_SWITCHES: AtomicU32 = AtomicU32::new(0);

/// K9：以**扩展帧**（含 FPU 现场）保存上下文的次数。每次换出一个 FPU 已激活的任务 +1；
/// 是"硬件 FPU 上下文路径真的被走到"的直接证据（自测断言用）。
static FPU_FRAME_SAVES: AtomicU32 = AtomicU32::new(0);

/// 以扩展帧（FPU 现场）保存上下文的次数（K9 诊断/自测）。
#[inline]
pub fn fpu_frame_saves() -> u32 {
    FPU_FRAME_SAVES.load(Ordering::Relaxed)
}

/// 读取 PendSV 已执行次数。
#[inline]
pub fn entered_count() -> u32 {
    PENDSV_ENTERED.load(Ordering::Relaxed)
}

/// 读取上下文切换次数。
#[inline]
pub fn switch_count() -> u32 {
    CONTEXT_SWITCHES.load(Ordering::Relaxed)
}

/// PendSV 入口 —— 裸汇编，必须自己保存/恢复 R4–R11。
///
/// # 为什么是 `#[unsafe(no_mangle)]` 而不是 `#[exception]`
///
/// `#[exception]` 生成的包装会 `push {r7, lr}` / `pop {r7, pc}`，等于让编译器
/// 在前后插入了它自己的序言/尾声，`lr`（`EXC_RETURN`）在其中会被覆盖成普通
/// 返回地址 —— 那样 `bx lr` 就回不到线程模式了。
///
/// 链接层面：`cortex-m-rt` 的 `link.x` 写的是
/// `PROVIDE(PendSV = DefaultHandler)`，`PROVIDE` 只在本符号**未定义**时才生效。
/// 我们提供了一个强符号 `PendSV`，因此会覆盖那个弱定义。这一点在 M4 落地时
/// 用 `llvm-nm`/`llvm-objdump` 实测确认过（见 `docs/logs/m4-log/03-pendsv-single.md`）。
///
/// # 汇编逐条
///
/// 见函数体内注释。
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn PendSV() {
    naked_asm!(
        // ===============================================================
        // ① 读出被打断任务的栈指针
        // ===============================================================
        // mrs r0, psp
        //   语义：r0 ← PSP（进程栈指针）。
        //   此刻 PSP 仍是被打断线程的值：硬件在异常入口把 8 字帧压到 PSP-32，
        //   并把 PSP 也减了 32，所以 r0 指向硬件帧的 R0 槽。
        "mrs r0, psp\n",

        // isb
        //   语义：指令同步屏障，保证 PSP 的读取在后续访存之前完成。
        //   读系统寄存器后紧跟写内存的序列，加一条 isb 是保守做法。
        "isb\n",

        // ===============================================================
        // ② 判断被打断者用哪个栈
        // ===============================================================
        // tst lr, #4
        //   语义：按位与非（只置标志不改寄存器）。lr 里是 EXC_RETURN。
        //   bit2 = 1 → 返回线程模式且用 PSP；= 0 → 用 MSP。
        "tst lr, #4\n",

        // beq 2f
        //   语义：若上一条比较结果为"相等"（即 Z=1，也就是 bit2 = 0），
        //   向前跳到标号 2。`2f` = forward，向下找最近的 `2:`。
        //   这条分支覆盖"任务还没启动"和"PendSV 嵌套在别的异常里"两种情况。
        "beq 2f\n",

        // ===============================================================
        // ③ 保存软件帧 R4–R11
        // ===============================================================
        // stmdb r0!, {r4-r11}
        //   语义：Store Multiple, Decrement Before。把 r0 先减 32，再把
        //   r4..r11 依次写到 [r0, r0+32)（`!` = 回写基址）。
        //   执行后 r0 指向这张完整上下文的最低字（= R4），也就是说 r0 就是
        //   这个任务的**新 context**，可以直接交给内核记账。
        "stmdb r0!, {{r4-r11}}\n",

        // ===============================================================
        // ③.5 K9：若被打断者 FPU 激活（扩展帧），再保存 S16–S31，并把帧类型编进 r0 的 bit0
        // ===============================================================
        // tst lr, #0x10
        //   语义：EXC_RETURN 的 bit4 = 1 表示**基本帧**（被打断者 FPCA=0、没用 FPU），= 0 表示
        //   **扩展帧**（FPCA=1：硬件已把 S0–S15/FPSCR/保留字 18 字压进它的栈帧）。
        "tst lr, #0x10\n",
        // bne 4f
        //   基本帧 → 跳过（r0 的 bit0 保持 0；r0 此时是 8 字节对齐的上下文指针，bit0 必为 0）。
        "bne 4f\n",
        // vstmdb r0!, {d8-d15}
        //   扩展帧 → 再压 8 个双字寄存器（= S16–S31，64 字节）。它们按 AAPCS 是**被调用者保存**的，
        //   硬件异常压栈只负责 S0–S15/FPSCR；若软件不存，A 任务放在 s16–s31 里的长寿命浮点值会被
        //   B 任务覆盖（函数调用约定认为异常处理不会碰它们）。`!` 回写：r0 减 64 指向 S16 槽。
        "vstmdb r0!, {{d8-d15}}\n",
        // orr r0, r0, #1
        //   扩展帧 → 置 bit0。内核把这个值原样存进 TCB；以后切回该任务时，恢复路径据此选择
        //   EXC_RETURN（bit4）与要多弹的软件帧（S16–S31）。
        "orr r0, r0, #1\n",
        "4:\n",

        // ===============================================================
        // ④ 调用 Rust 决策函数
        // ===============================================================
        // push {r3, lr}
        //   语义：把 r3 与 lr 压到 **MSP**（Handler 模式恒用 MSP）。
        //   为什么要存 lr：`bl` 会把 lr 覆盖成返回地址，而 lr 里原本是
        //   EXC_RETURN —— 丢了就在结尾无法正确异常返回。
        //   为什么要带 r3：只为凑成 8 字节，保持 AAPCS 的栈对齐（见模块文档）。
        "push {{r3, lr}}\n",

        // bl {switch}
        //   语义：带链接分支到 Rust 函数 `pendsv_switch(psp: u32) -> u32`。
        //   参数走 r0（当前任务的 context），返回值也走 r0（下一个任务的 context）。
        //   `{switch}` 用 `sym` 操作数绑定，由编译器填入符号，不依赖手写字符串
        //   与 Rust 名字同步。
        "bl {switch}\n",

        // pop {r3, lr}
        //   语义：从 MSP 恢复 r3 与 EXC_RETURN。顺序与 push 相反（栈是后进先出）。
        "pop {{r3, lr}}\n",

        // ===============================================================
        // ⑤ 恢复新任务的软件帧（K9：r0 的 bit0 = 目标任务的帧类型）
        // ===============================================================
        // mov r1, r0 / ands r1, r1, #1
        //   语义：r1 ← 帧类型标志（1 = 扩展帧含 FPU 现场，0 = 基本帧）。
        "mov r1, r0\n",
        "ands r1, r1, #1\n",
        // bic r0, r0, #1
        //   语义：清掉标志位，r0 回到真正的上下文指针。
        "bic r0, r0, #1\n",
        // cbz r1, 5f
        //   基本帧（r1==0）→ 没有 S16–S31 软件帧，直接去恢复 R4–R11。
        "cbz r1, 5f\n",
        // vldmia r0!, {d8-d15}
        //   扩展帧（r1==1）→ 先恢复 S16–S31（与保存时 vstmdb 对称：它在软件帧的最低地址）。
        "vldmia r0!, {{d8-d15}}\n",
        "5:\n",
        // ldmia r0!, {r4-r11}
        //   语义：从 r0 指向的 8 个字装入 r4..r11，再把 r0 增加 32（`!`）。
        //   执行后 r0 指向新任务的硬件帧起点。
        "ldmia r0!, {{r4-r11}}\n",

        // msr psp, r0
        //   语义：PSP ← 新任务的硬件帧起点。
        //   紧接着的 `bx lr` 会让硬件从这个位置弹出硬件帧，于是 CPU 的寄存器状态整体变成新任务的。
        "msr psp, r0\n",

        // ---- 按目标任务保存的帧类型构造 EXC_RETURN ----
        // movw lr, #0xFFFD ; movt lr, #0xFFFF
        //   默认按**基本帧**返回：0xFFFF_FFFD（返回线程模式、用 PSP、bit4=1）。
        "movw lr, #0xFFFD\n",
        "movt lr, #0xFFFF\n",
        // cbz r1, 3f
        //   基本帧（r1==0）→ 直接去 `bx lr`。
        "cbz r1, 3f\n",
        // movw lr, #0xFFED ; movt lr, #0xFFFF
        //   扩展帧（r1==1）→ 0xFFFF_FFED（bit4=0）：硬件将弹出 S0–S15、FPSCR、保留字与
        //   R0..xPSR 共 26 字，并把 CONTROL.FPCA 置 1。**必须在 `bx lr` 之前**改好 lr：
        //   原来 push 进来的那份 lr 是"被打断者"的 EXC_RETURN，属于旧任务，不能拿来返回新任务。
        "movw lr, #0xFFED\n",
        "movt lr, #0xFFFF\n",
        // b 3f
        //   语义：跳到统一的 `bx lr`。
        "b 3f\n",

        // ===============================================================
        // ⑥ 不切换的分支（被打断者用的是 MSP）
        // ===============================================================
        // 2:
        //   语义：定义局部标号 2，供上面 `beq 2f` 跳转。
        "2:\n",

        // push {r3, lr} / bl {note} / pop {r3, lr}
        //   语义：只调用一个计数函数，让 M2 的"tick ≈ pendsv"判据在任务启动
        //   之前依然成立；**不动 PSP、不保存寄存器**。
        "push {{r3, lr}}\n",
        "bl {note}\n",
        "pop {{r3, lr}}\n",

        // ===============================================================
        // ⑦ 统一的异常返回
        // ===============================================================
        // 3:
        //   语义：两条路径汇合点。
        "3:\n",

        // bx lr
        //   语义：lr = EXC_RETURN，CPU 据此判定"返回线程模式、用 PSP/MS P、
        //   基本帧"，并自动弹出 8 字硬件帧。**这是整个切换的最后一环**，
        //   少了它前面全部白做。
        "bx lr\n",

        switch = sym pendsv_switch,
        note = sym pendsv_count_only,
    )
}

/// PendSV 的 Rust 决策部分：记下旧任务的 PSP，取回下一个任务的 PSP。
///
/// # 为什么这个函数不能是 `-> !`
///
/// 它必须**返回**到上面的裸汇编，由汇编完成真正的寄存器恢复。把"决策"与
/// "切"分开，是为了让内核逻辑用普通 Rust 写、可测，只有 6 条汇编不可测。
///
/// # 参数与返回值
///
/// - 入参 `psp`：被抢占任务刚保存完 R4–R11 之后的 context（指向 R4 槽）；
/// - 返回：下一个任务的 context，同样是"指向完整 16 字上下文最低字"的地址。
///
/// 两个值沿用同一种格式，正是 M4 里最容易出错的一致性点：格式不一致时，
/// 恢复出来的 R4–R11 会是栈里的填充图案，而 PC/SP 全对。
#[unsafe(no_mangle)]
extern "C" fn pendsv_switch(psp: u32) -> u32 {
    PENDSV_ENTERED.fetch_add(1, Ordering::Relaxed);

    // M5 起调度器会返回"无需切换"（返回同一个上下文）：例如节拍到来时当前任务
    // 仍是最高优先级就绪任务，或时间片到期但没有同优先级竞争者。此时不能把
    // 它算作一次真实切换 —— 否则"切换次数"这个验收判据会变成噪声。
    // K9：`psp` 的 bit0 是"被打断者帧类型"标志（asm ③.5 段编码），内核把它原样存进 TCB；
    // 返回值同样带目标任务的标志位，由 asm ⑤ 段解码成 EXC_RETURN。内核不解释这个位。
    if psp & 1 != 0 {
        FPU_FRAME_SAVES.fetch_add(1, Ordering::Relaxed);
    }
    let next = kernel::sched::on_context_saved(psp as usize) as u32;
    if next != psp {
        CONTEXT_SWITCHES.fetch_add(1, Ordering::Relaxed);
    }
    #[cfg(feature = "rt-profile")]
    let prof_priv = crate::kernel::rtprof::stamp();
    apply_thread_privilege();
    #[cfg(feature = "rt-profile")]
    crate::kernel::rtprof::record_since(crate::kernel::rtprof::SEG_CTX_PRIV, prof_priv);
    next
}

/// 在异常返回之前，按**下一个任务**的属性设置线程模式的特权级（`CONTROL.nPRIV`）。
///
/// # 为什么在 PendSV 里、用 Handler 模式写 CONTROL
///
/// `CONTROL.nPRIV` 决定的是**线程模式**的特权级；在 Handler 模式写它不会影响当前
/// 正在执行的处理器代码，而是在 `bx lr`（异常返回 `0xFFFF_FFFD`）回到线程模式时
/// 生效。因此这是唯一正确的时机：此时 `on_context_saved` 已把 `CURRENT` 更新为
/// 下一个任务，查询 `sched::current_unprivileged()` 得到的就是即将恢复的任务。
///
/// 只改 bit0：bit1（SPSEL）必须保持 1（任务用 PSP）；其它位不动。
/// 需要 `isb`：保证写 CONTROL 后取指按新特权级进行（真实芯片上必需，QEMU 上不可少写）。
#[inline]
fn apply_thread_privilege() {
    let unprivileged = kernel::sched::current_unprivileged();
    // RT-02.4：没有非特权任务、没有护栏、也没有任何动态区域被占用时，**整段 MPU 维护跳过**
    // （状态本来就是"全部关闭"）。这是绝大多数系统状态（全部特权任务）。
    if unprivileged
        || kernel::sched::guards_in_use()
        || crate::arch::armv7m::mpu::dyn_regions_armed()
    {
        // K12：每任务栈底护栏。只有被显式打开护栏的任务才占用 MPU 区域 0；未打开的任务运行期间
        // 撤掉该区域的使能位（不影响其它区域/PRIVDEFENA 的默认映射）。
        // 只在"确有任务启用了护栏"时才接管区域 0；否则完全不碰它（负向测试 `mpu-guard` 会手工装区域 0）。
        if kernel::sched::guards_in_use() {
            match kernel::sched::current_stack_bounds() {
                Some((lower, _)) if kernel::sched::current_guarded() => {
                    let _ = crate::arch::armv7m::mpu::arm_task_stack_guard(lower);
                }
                _ => {
                    let _ = crate::arch::armv7m::mpu::clear_region(
                        crate::arch::armv7m::mpu::GUARD_REGION,
                    );
                }
            }
        }
        // KI-001：非特权应用任务的每任务内存区域。**只在当前任务是非特权任务时**才动区域 4/5；
        // 特权任务运行期间把它们撤掉（区域 4/5 平时保持禁用，不影响手装区域 1–3 的自测与负向用例）。
        {
            use crate::arch::armv7m::mpu;
            if unprivileged {
                let stack_ok = match kernel::sched::current_stack_bounds() {
                    Some((lo, hi)) => {
                        mpu::arm_region_for(mpu::USER_STACK_REGION, lo, hi, 0b011, false)
                    }
                    None => false,
                };
                if !stack_ok {
                    let _ = mpu::clear_region(mpu::USER_STACK_REGION);
                }
                let data_ok = match kernel::sched::current_data_region() {
                    Some((lo, hi)) => {
                        mpu::arm_region_for(mpu::USER_DATA_REGION, lo, hi, 0b011, false)
                    }
                    None => false,
                };
                if !data_ok {
                    let _ = mpu::clear_region(mpu::USER_DATA_REGION);
                }
            } else {
                let _ = mpu::clear_region(mpu::USER_STACK_REGION);
                let _ = mpu::clear_region(mpu::USER_DATA_REGION);
            }
        }
    }
    // SAFETY: 读-改-写 CONTROL 的 bit0（特权级）是标准做法；只在 Handler 模式执行。
    // 注意 bit1（SPSEL）必须保持 1：任务用 PSP。
    //
    // RT-02.4：**不再每拍强制把 `CONTROL.FPCA` 置 1**。
    //
    // 原实现（K9）为了让"异常帧类型"始终可预测，把 FPCA 无条件置 1：结果是每个任务、每次
    // 进入异常都压**扩展帧**（26 字 vs 8 字），PendSV 也每次 `vstmdb/vldmia {d8-d15}`——
    // 对**根本不用 FPU** 的任务纯属白付（实测 `ctx_switch_priv` 的 `msr control`+`isb`
    // 每次切换都要走，是最长切换路径的一部分）。
    //
    // 现在交给硬件按需决定（`FPCCR.ASPEN=1` 仍由 `enable_fpu()` 保持）：
    // - 任务执行浮点指令时硬件自动置 FPCA=1 → 下次异常进入压扩展帧、`EXC_RETURN.bit4=0`；
    // - 不用浮点的任务 FPCA=0 → 基本帧（8 字）。
    // 上下文保存/恢复路径本来就按"被换出任务的帧类型"决定存不存 S16–S31、恢复时用哪个
    // EXC_RETURN（`psp` 的 bit0），因此两种帧混用是既有设计已经支持的。
    // 不变量：**FPCA 只由硬件与 EXC_RETURN 决定，内核不再改写**。
    unsafe {
        let mut ctrl: u32;
        core::arch::asm!("mrs {}, control", out(reg) ctrl, options(nomem, nostack));
        let want = (ctrl & !1) | u32::from(unprivileged);
        if want != ctrl {
            core::arch::asm!("msr control, {}", in(reg) want, options(nomem, nostack));
            core::arch::asm!("isb", options(nomem, nostack));
        }
    }
}

/// 未发生切换的 PendSV（被打断者用 MSP）：只计数。
///
/// 存在的意义：让 M2 的"重调度链路"判据在任务启动之前仍然有效 ——
/// 那段时间里每个 tick 都会进 PendSV，但还不存在可以切换的任务。
#[unsafe(no_mangle)]
extern "C" fn pendsv_count_only() {
    PENDSV_ENTERED.fetch_add(1, Ordering::Relaxed);
}
