//! 负向测试（negative tests）：验证"违反 API 契约时内核会**快速失败并给出原因**"。
//!
//! # 为什么需要一套独立的固件
//!
//! `fail_fast`（`src/lib.rs`）打印原因后**停机**，这是终态：一旦触发，本次启动就再也
//! 不会有输出。所以这类"必须死"的用例不可能放进 `src/selftest.rs` 里跑（那里要求
//! 20 条断言全过并正常退出）。做法是**一个用例一次启动**：编译期选一个用例
//! （feature `neg-*`），固件触发它，期望日志里出现指定文本、并且**不会**出现
//! `NEG_NOT_DETECTED`。
//!
//! # 判定协议（`run.sh --neg <case>` 自动执行）
//!
//! ```text
//! 期望：日志含用例期望文本 且 不含 "!!! 未触发"  ⇒ 通过（退出码 0）
//! 失败：日志出现 "!!! 未触发"（说明违反了契约却没停机）或缺少期望文本
//! ```
//!
//! 恢复成 `debug_assert` 一类的旧写法时，"未触发"分支就变得可达：用例走到
//! `detected_failure()` 并打印 `!!! 未触发`，`run.sh` 立刻判失败。**这就是回归护栏**：
//! 它挡住的正是 `docs/known-issues.md` KI-003 / KI-006 描述的"release 下断言消失"。
//!
//! # 复用意图
//!
//! M7 保护域（MPU/PMP）的负向测试——"越界写应当触发 MemManage 并由内核捕获"——
//! 需要完全相同的骨架：单次触发、期望一段文本、事后判日志。新增用例只需在这里
//! 增加一个 `NegCase` 变体。
//!
//! # 用例选择
//!
//! feature（`Cargo.toml`）：
//!
//! | feature | 用例 | 期望文本 |
//! | --- | --- | --- |
//! | `neg-recursive` | 同一任务重复 `try_lock` | 互斥锁非递归 |
//! | `neg-unlock-not-owner` | 非持有者 `unlock` | 只有互斥锁的持有者 |
//!
//! 选 0 个或 ≥2 个都是编译期错误（`compile_error!`），避免"跑了一个空壳还显示通过"。

#![allow(unreachable_code)]

use crate::kernel::sync::Mutex;

/// 用例编号：由 feature 在编译期决定。
#[derive(Clone, Copy)]
pub enum NegCase {
    /// 非递归互斥锁被同一任务重复加锁。
    RecursiveLock,
    /// 非持有者解锁。
    UnlockNotOwner,
    /// M7（仅 ARMv7-M）：对 MPU 护栏区越界写，必须被 MemManage 捕获。
    #[cfg(feature = "neg-mpu-guard")]
    MpuGuard,
    /// M7（仅 ARMv7-M）：把线程降到非特权级（`CONTROL.nPRIV=1`）后读内核 RAM，必须被 MemManage 拦截。
    #[cfg(feature = "neg-unpriv")]
    UnprivProbe,
    /// K3：任务故意破坏自己的栈底哨兵后阻塞（触发切换）→ 换出时的运行时栈溢出检测必须 fail_fast。
    #[cfg(feature = "neg-stack-overflow")]
    StackOverflow,
    /// KI-034（仅 ARMv7-M）：执行未定义指令触发 UsageFault → `arch::armv7m::fault::UsageFault`
    /// 必须打印 `FAIL-FAST:` + 故障寄存器后停机（过去会升级成 HardFault 静默自旋）。
    #[cfg(feature = "neg-usage-fault")]
    UsageFault,
}

#[cfg(all(
    feature = "neg-recursive"
))]
pub const CASE: NegCase = NegCase::RecursiveLock;
#[cfg(all(
    feature = "neg-unlock-not-owner",
    not(feature = "neg-recursive")
))]
pub const CASE: NegCase = NegCase::UnlockNotOwner;
#[cfg(all(
    feature = "neg-mpu-guard",
    not(feature = "neg-recursive"),
    not(feature = "neg-unlock-not-owner")
))]
pub const CASE: NegCase = NegCase::MpuGuard;
#[cfg(all(
    feature = "neg-unpriv",
    not(feature = "neg-recursive"),
    not(feature = "neg-unlock-not-owner"),
    not(feature = "neg-mpu-guard")
))]
pub const CASE: NegCase = NegCase::UnprivProbe;
#[cfg(all(
    feature = "neg-stack-overflow",
    not(feature = "neg-recursive"),
    not(feature = "neg-unlock-not-owner"),
    not(feature = "neg-mpu-guard"),
    not(feature = "neg-unpriv")
))]
pub const CASE: NegCase = NegCase::StackOverflow;
#[cfg(all(
    feature = "neg-usage-fault",
    not(feature = "neg-recursive"),
    not(feature = "neg-unlock-not-owner"),
    not(feature = "neg-mpu-guard"),
    not(feature = "neg-unpriv"),
    not(feature = "neg-stack-overflow")
))]
pub const CASE: NegCase = NegCase::UsageFault;

#[cfg(all(
    not(feature = "neg-recursive"),
    not(feature = "neg-unlock-not-owner"),
    not(feature = "neg-mpu-guard"),
    not(feature = "neg-unpriv"),
    not(feature = "neg-stack-overflow"),
    not(feature = "neg-usage-fault")
))]
compile_error!(
    "负向测试需要恰好一个用例 feature：neg-recursive / neg-unlock-not-owner / neg-mpu-guard / neg-unpriv / neg-stack-overflow / neg-usage-fault（见 src/negative.rs）"
);
#[cfg(any(
    all(feature = "neg-recursive", feature = "neg-unlock-not-owner"),
    all(feature = "neg-recursive", feature = "neg-mpu-guard"),
    all(feature = "neg-recursive", feature = "neg-unpriv"),
    all(feature = "neg-recursive", feature = "neg-stack-overflow"),
    all(feature = "neg-recursive", feature = "neg-usage-fault"),
    all(feature = "neg-unlock-not-owner", feature = "neg-mpu-guard"),
    all(feature = "neg-unlock-not-owner", feature = "neg-unpriv"),
    all(feature = "neg-unlock-not-owner", feature = "neg-stack-overflow"),
    all(feature = "neg-unlock-not-owner", feature = "neg-usage-fault"),
    all(feature = "neg-mpu-guard", feature = "neg-unpriv"),
    all(feature = "neg-mpu-guard", feature = "neg-stack-overflow"),
    all(feature = "neg-mpu-guard", feature = "neg-usage-fault"),
    all(feature = "neg-unpriv", feature = "neg-stack-overflow"),
    all(feature = "neg-unpriv", feature = "neg-usage-fault"),
    all(feature = "neg-stack-overflow", feature = "neg-usage-fault")
))]
compile_error!("负向测试一次只能选一个用例 feature（见 src/negative.rs）");

/// 非特权模式探针是 Cortex-M 专属（RISC-V 端口全程 M 模式，尚无 U 模式任务）。
#[cfg(all(feature = "neg-unpriv", not(feature = "arch-armv7m")))]
compile_error!("neg-unpriv 只在 Cortex-M 端口（arch-armv7m）可用；RISC-V U 模式尚未实现（KI-001）");
/// KI-034 的 UsageFault 诊断处理器只在 ARMv7-M 端口存在。
#[cfg(all(feature = "neg-usage-fault", not(feature = "arch-armv7m")))]
compile_error!("neg-usage-fault 只在 Cortex-M 端口（arch-armv7m）可用（KI-034）");

/// 用例名（用于日志，`run.sh` 也会核对）。
pub fn case_name(case: NegCase) -> &'static str {
    match case {
        NegCase::RecursiveLock => "recursive-lock",
        NegCase::UnlockNotOwner => "unlock-not-owner",
        #[cfg(feature = "neg-mpu-guard")]
        NegCase::MpuGuard => "mpu-guard",
        #[cfg(feature = "neg-unpriv")]
        NegCase::UnprivProbe => "unpriv-probe",
        #[cfg(feature = "neg-stack-overflow")]
        NegCase::StackOverflow => "stack-overflow",
        #[cfg(feature = "neg-usage-fault")]
        NegCase::UsageFault => "usage-fault",
    }
}

/// 期望在日志里出现的"快速失败原因"。
pub fn expected_text(case: NegCase) -> &'static str {
    match case {
        NegCase::RecursiveLock => crate::text::ASSERT_MUTEX_NOT_RECURSIVE,
        NegCase::UnlockNotOwner => crate::text::ASSERT_MUTEX_UNLOCK_NOT_OWNER,
        #[cfg(feature = "neg-mpu-guard")]
        NegCase::MpuGuard => crate::text::MEMFAULT_DETECTED,
        #[cfg(feature = "neg-unpriv")]
        NegCase::UnprivProbe => crate::text::MEMFAULT_DETECTED,
        #[cfg(feature = "neg-stack-overflow")]
        NegCase::StackOverflow => crate::text::ASSERT_STACK_OVERFLOW,
        #[cfg(feature = "neg-usage-fault")]
        NegCase::UsageFault => crate::text::USAGE_FAULT_DETECTED,
    }
}

static NEG_MUTEX: Mutex = Mutex::new();

/// 护栏大小：MPU 允许的最小区域（32 字节）。
#[cfg(feature = "neg-mpu-guard")]
const GUARD_BYTES: usize = 32;

/// 被护栏保护的栈：4 KiB，按自身大小对齐，便于"栈底 - 32"正好对齐到 32 字节护栏。
/// 用 `UnsafeCell` 是必要的：不可变的零初始化静态量会被 LLVM 提进 `.rodata`
/// （落在 FLASH 区），那样它就不是"RAM 里的任务栈"，护栏演示也失去代表性。
/// 有了内部可变性，它才真正位于 `.bss`（**RAM** `0x2000_xxxx`）。
#[cfg(all(feature = "neg-mpu-guard", feature = "arch-armv7m"))]
#[repr(align(4096))]
struct GuardedStack(core::cell::UnsafeCell<[u32; 1024]>);
#[cfg(all(feature = "neg-mpu-guard", feature = "arch-armv7m"))]
// SAFETY: 本负向固件单线程使用它；只取地址并故意越界写到护栏区，从不经此类型并发访问。
unsafe impl Sync for GuardedStack {}
#[cfg(all(feature = "neg-mpu-guard", feature = "arch-armv7m"))]
static GUARDED_STACK: GuardedStack = GuardedStack(core::cell::UnsafeCell::new([0; 1024]));

/// K3 测试任务：破坏自己的栈底哨兵，然后请求一次重调度（让调度器把它换出）。
///
/// 覆盖两条切换路径，保证双 ISA 都能测到：
/// - Cortex-M：`yield_now()` 置就绪位并挂起 PendSV → `pendsv_switch` → `on_context_saved`；
/// - RISC-V：`yield_now()` 走 `request_switch()`（`ecall`）→ `decide_switch` → `on_context_saved`。
///
/// 若还能从 `yield_now()` 返回（哨兵检查没生效），打印 `NEG_NOT_DETECTED` 并以非零码结束，
/// `run.sh` 据此判失败。
#[cfg(feature = "neg-stack-overflow")]
extern "C" fn stack_overflow_task(_param: *mut u8) -> ! {
    if let Some(t) = crate::kernel::sched::current_task() {
        // 模拟真实溢出写到了栈的最低一个字（特权任务，MPU 不拦）。
        // SAFETY: 地址来自本任务 TCB 的栈底界，是该任务自己的静态栈内存。
        unsafe {
            (t.stack_lower() as *mut u32).write_volatile(0x4141_4141);
        }
    }
    crate::kernel::sched::yield_now(); // 请求重调度 → 本任务被换出 → 检查哨兵
    // 走到这里说明切换时的哨兵检查没有触发 fail_fast。
    crate::kprintln!("{}", crate::text::NEG_NOT_DETECTED);
    crate::console::exit(3)
}

/// 负向测试固件入口：打印横幅 → 触发一次违约 → 期望停机。
///
/// 正常情况下 `fail_fast` 永不返回；下面的 `detected_failure()` 只有在内核
/// "没有快速失败"（即契约检查被编译掉）时才会执行。
pub fn start() -> ! {
    // 必须先初始化平台：它注册临界区/切换钩子并启动节拍源（`port::critical` 依赖它们）。
    crate::platform::current::init();
    crate::kprintln!("{}", crate::text::NEG_TITLE);
    crate::kprintln!("{}", crate::text::NegCaseLine { case: case_name(CASE) });
    crate::kprintln!("{}", crate::text::NEG_EXPECT_HINT);

    match CASE {
        #[cfg(feature = "neg-stack-overflow")]
        NegCase::StackOverflow => {
            // K3：创建测试任务（来自 tasks 静态栈池）并启动调度器。任务破坏自己的栈哨兵后阻塞 →
            // 换出时 `on_context_saved` 检查失败 → fail_fast 停机（打印 ASSERT_STACK_OVERFLOW）。
            let ok = crate::tasks::task_create(
                stack_overflow_task,
                "stack_overflow",
                512,
                core::ptr::null_mut(),
                5,
            );
            crate::kprintln!("  [neg] stack_overflow task created={}", ok);
            if ok {
                crate::tasks::start_scheduler()
            }
            crate::kprintln!("{}", crate::text::NEG_NOT_DETECTED);
            crate::console::exit(3)
        }
        #[cfg(feature = "neg-usage-fault")]
        NegCase::UsageFault => {
            // KI-034：执行一条架构定义的"永久未定义"指令（UDF #0）→ 必须进 UsageFault。
            // 处理器打印 FAIL-FAST: + CFSR/HFSR… 后停机；若处理器缺失，这会是 cortex-m-rt 的
            // HardFault_ 静默自旋（日志没有 FAIL-FAST，run.sh 判失败）。
            crate::kprintln!("  [neg] usage-fault trigger=udf#0");
            // SAFETY: 故意触发用法故障；不期望返回。
            #[cfg(feature = "arch-armv7m")]
            unsafe {
                core::arch::asm!("udf #0", options(noreturn));
            }
        }
        NegCase::RecursiveLock => {
            // 第一次加锁成功；第二次是违约（非递归锁）→ 必须 fail_fast 停机。
            let first = NEG_MUTEX.try_lock();
            crate::kprintln!(
                "{}",
                crate::text::NegStep { label: crate::text::NEG_STEP_LOCKED, ok: first }
            );
            let _ = NEG_MUTEX.try_lock();
        }
        NegCase::UnlockNotOwner => {
            // 当前任务从未持有这把锁，却调用 unlock → 必须 fail_fast 停机。
            // （无需另建任务：未持有者解锁同样是"非持有者解锁"这条不变式的违反。）
            NEG_MUTEX.unlock();
        }
        #[cfg(feature = "neg-unpriv")]
        NegCase::UnprivProbe => {
            // M7 探针：硬件是否真的按 `CONTROL.nPRIV` 降权，并拒绝非特权访问未授权 RAM。
            //
            // 区域规划（ARM 的 8 个区域里用 3 个）：
            //   区域 1：Flash 0x0000_0000 + 4 MiB，AP=0b110（特权/非特权均只读）、可执行
            //           —— 降权后仍能取指执行本固件，把"取指被拒"与"数据被拒"分开；
            //   区域 2：一块 4 KiB 对齐的静态栈，AP=0b011（两侧都可读写）、不可执行
            //           —— 非特权线程发生异常时硬件要把帧压到 MPU 上（线程模式 SPSEL=0
            //           用 MSP），栈区域必须可写，否则故障会变成 MSTKERR（栈压入失败），
            //           证据就不干净了；
            //   其余 RAM 不被任何区域覆盖：`PRIVDEFENA` 只对**特权**生效，非特权访问
            //   落到默认映射上即被拒 → 期望 DACCVIOL + MMARVALID，MMFAR = PRIV_DATA。
            //
            // 顺序很重要：所有打印与区域配置都在**降权之前**完成；降权后不再访问控制台。
            #[cfg(feature = "arch-armv7m")]
            {
                use crate::arch::armv7m::mpu;
                let flash_ok = mpu::set_region(1, 0x0000_0000, 4 * 1024 * 1024, 0b110, true);
                let stack_base = UNPRIV_STACK.0.get() as usize;
                let stack_ok = mpu::set_region(2, stack_base, 4096, 0b011, false);
                crate::kprintln!(
                    "{}",
                    crate::text::NegMpuGuard {
                        regions: mpu::region_count(),
                        armed: flash_ok && stack_ok
                    }
                );
                if !(flash_ok && stack_ok) {
                    crate::kprintln!("{}", crate::text::NEG_MPU_NOT_ARMED);
                    detected_failure()
                }
                let target = PRIV_DATA.0.get() as usize;
                let stack_top = stack_base + 4096;
                // SAFETY: 进入裸汇编后不再返回；它只做"切 MSP → 置 nPRIV → 越权读"。
                unsafe { run_unprivileged(stack_top as u32, target as u32) }
            }
            #[cfg(not(feature = "arch-armv7m"))]
            {
                crate::negative::unpriv_failure_spin()
            }
        }
        #[cfg(feature = "neg-mpu-guard")]
        NegCase::MpuGuard => {
            // ---- ARM：MPU 护栏在 GUARDED_STACK 栈底下方 32 字节 ----
            // 向该地址写入 = "栈向下越界写"的确定性模拟。硬件必须触发 MemManage，
            // 由 `arch::armv7m::mpu::MemoryManagement` 打印 FAIL-FAST 并停机。
            #[cfg(feature = "arch-armv7m")]
            {
                let base = GUARDED_STACK.0.get() as usize;
                let guard = base - GUARD_BYTES;
                let armed = crate::arch::armv7m::mpu::arm_no_access_guard(guard, GUARD_BYTES);
                crate::kprintln!(
                    "{}",
                    crate::text::NegMpuGuard {
                        regions: crate::arch::armv7m::mpu::region_count(),
                        armed
                    }
                );
                if armed {
                    // 模拟栈越界写：目标是栈底以下 4 字节，落在护栏区 [base-32, base) 内。
                    // SAFETY: 故意越界的写；期望被 MPU 拦截。若 MPU 未生效，该地址落在
                    // GUARDED_STACK 之前的填充/其他静态量上，本负向固件不依赖它们。
                    unsafe {
                        core::ptr::write_volatile((guard + 4) as *mut u32, 0xDEAD_BEEF);
                    }
                } else {
                    // 护栏都没装上：让后面的输出走 detected_failure() 报回归。
                    crate::kprintln!("{}", crate::text::NEG_MPU_NOT_ARMED);
                }
                crate::kprintln!("{}", crate::text::NEG_MPU_WROTE_THROUGH);
            }
            #[cfg(feature = "arch-riscv32")]
            {
                use crate::arch::riscv32::pmp;
                let regions = pmp::entry_count();
                let slot = GUARD_SLOT.0.get() as usize;
                let armed = pmp::arm_no_access_guard(slot, GUARD_BYTES);
                crate::kprintln!("{}", crate::text::NegMpuGuard { regions, armed });
                if armed {
                    // SAFETY: 故意向被无访问 PMP 条目覆盖的槽写入；期望 store access fault。
                    unsafe {
                        core::ptr::write_volatile((slot + 4) as *mut u32, 0xDEAD_BEEF);
                    }
                } else {
                    crate::kprintln!("{}", crate::text::NEG_MPU_NOT_ARMED);
                }
                crate::kprintln!("{}", crate::text::NEG_MPU_WROTE_THROUGH);
            }
        }
    }

    // 走到这里说明违约检测**不存在**（例如断言被 release 编译掉）。
    detected_failure()
}

/// RISC-V 护栏槽：32 字节独立静态量（放在 `.bss`，地址在已映射的 RAM 内）。
/// 用 `UnsafeCell` 保证不被优化成只读常量。
#[cfg(all(feature = "neg-mpu-guard", feature = "arch-riscv32"))]
#[repr(align(64))]
struct GuardSlot(core::cell::UnsafeCell<[u32; 8]>);
#[cfg(all(feature = "neg-mpu-guard", feature = "arch-riscv32"))]
// SAFETY: 负向固件单线程；只取地址并故意写入一次。
unsafe impl Sync for GuardSlot {}
#[cfg(all(feature = "neg-mpu-guard", feature = "arch-riscv32"))]
static GUARD_SLOT: GuardSlot = GuardSlot(core::cell::UnsafeCell::new([0; 8]));

/// 非特权探针的目标数据：必须落在 RAM。用 `UnsafeCell` 防止被放进 `.rodata`（Flash 区
/// 在本探针里被设为"非特权可读"，那样就测不到拒绝访问了）。
#[cfg(all(feature = "neg-unpriv", feature = "arch-armv7m"))]
struct PrivData(core::cell::UnsafeCell<u32>);
#[cfg(all(feature = "neg-unpriv", feature = "arch-armv7m"))]
// SAFETY: 只读访问，单线程。
unsafe impl Sync for PrivData {}
#[cfg(all(feature = "neg-unpriv", feature = "arch-armv7m"))]
static PRIV_DATA: PrivData = PrivData(core::cell::UnsafeCell::new(0x5A5A_5A5A));

/// 非特权线程的专用栈（4 KiB，按 4 KiB 对齐）：整段被区域 2 覆盖为可读写，
/// 这样降权后的异常压帧不会变成 MSTKERR。
#[cfg(all(feature = "neg-unpriv", feature = "arch-armv7m"))]
#[repr(align(4096))]
struct UnprivStack(core::cell::UnsafeCell<[u32; 1024]>);
#[cfg(all(feature = "neg-unpriv", feature = "arch-armv7m"))]
// SAFETY: 单线程；只取地址把它交给 MSP。
unsafe impl Sync for UnprivStack {}
#[cfg(all(feature = "neg-unpriv", feature = "arch-armv7m"))]
static UNPRIV_STACK: UnprivStack = UnprivStack(core::cell::UnsafeCell::new([0; 1024]));

/// 裸汇编：切到专用栈 → 把线程模式降到非特权级 → 读一个未授权地址。
///
/// # 为什么必须是裸汇编而不是普通 Rust
///
/// 在普通函数里写 `msr msp, ...` 之后，编译器仍按"SP 没变"来访问自己的局部变量与
/// 溢出槽（sp 相对偏移），于是降权后的一个溢出写会落到新栈上界之外，故障地址变成
/// 栈上某个溢出槽（实测 MMFAR=新栈顶+0xb4），证据就不再是"读了内核 RAM"。
/// 裸汇编没有任何局部变量，寄存器里的 `target` 就是唯一的访存地址，
/// 所以 `MMFAR` 会精确等于我们要读的那个地址。
///
/// 汇编逐条（ARMv7-M）：
///
/// ```text
/// msr msp, r0     ; ① 线程模式 SPSEL=0，栈即 MSP；栈顶落在区域 2 内（可读写）
/// isb
/// mrs r2, control ; ② CONTROL.nPRIV = bit0；SPSEL = bit1 保持 0
/// orr r2, r2, #1  ;    置 nPRIV=1（此后 CPU 不再允许访问未授权地址）
/// msr control, r2
/// isb             ;    保证降权在后续取指/访存前生效
/// ldr r3, [r1]    ; ③ 故意读未授权 RAM：必须触发 MemManage（DACCVIOL，MMFAR=r1）
/// 1: b 1b         ;    若没触发故障：静默自旋（非特权代码无权打印），由 run.sh 判失败
/// ```
///
/// 参数：`stack` = 新 MSP（栈顶），`target` = 要读的地址。
#[cfg(all(feature = "neg-unpriv", feature = "arch-armv7m"))]
#[unsafe(naked)]
unsafe extern "C" fn run_unprivileged(stack: u32, target: u32) -> ! {
    core::arch::naked_asm!(
        "msr msp, r0",
        "isb",
        "mrs r2, control",
        "orr r2, r2, #1",
        "msr control, r2",
        "isb",
        "ldr r3, [r1]",
        "1:",
        "b 1b",
    )
}

/// 非特权探针失败时的静默停机：非特权代码无权访问控制台，所以只能自旋，
/// 由 `run.sh --neg unpriv` 以"日志缺少 FAIL-FAST"判定失败。
#[cold]
#[inline(never)]
pub fn unpriv_failure_spin() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

/// 违约没有被检测到：打印醒目标记并让 QEMU 以非零码退出。
#[cold]
#[inline(never)]
fn detected_failure() -> ! {
    // ASCII 标记 `NEG_NOT_DETECTED` 在前（语言无关，run.sh 用它判定回归），随后是本地化说明。
    crate::kprintln!("NEG_NOT_DETECTED {}", crate::text::NEG_NOT_DETECTED);
    crate::console::exit(7)
}
