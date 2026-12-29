//! Cortex-M4 MPU（Memory Protection Unit）—— M7 保护域的第一块硬件基石。
//!
//! # 实测事实（不是假设）
//!
//! 2026-12-18 在 QEMU 11.1.0 `mps2-an386` / `-cpu cortex-m4` 上读 `MPU_TYPE`
//! （`0xE000_ED90`）得到 **`0x0000_0800` → `DREGION = 8` 个区域**，`CPUID = 0x410F_C240`。
//! 所以"QEMU 不实现 MPU"的常见说法在这个 machine 上**不成立**：可以写真实硬件隔离。
//! 证据与探针记录见 `docs/logs/m7-protection-log.md`。
//!
//! # 本轮做到哪一步（诚实边界）
//!
//! 本模块只做**栈护栏**这一最小切片，**不是**完整的任务隔离：
//!
//! - ✅ 打开 MPU（`PRIVDEFENA = 1`：特权模式未被区域覆盖的地址仍走默认内存映射，
//!   因此打开 MPU 对内核/驱动的既有访问是行为中性的）；
//! - ✅ 打开 `SHCSR.MEMFAULTENA`，让越权访问进入 **MemManage** 而不是升级为 HardFault；
//! - ✅ 提供 [`arm_no_access_guard`]：在指定地址放一个"任何特权级都不许读写执行"的区域；
//! - ✅ `MemoryManagement`（MemManage）handler：打印 `FAIL-FAST` 标记 + 原因 + `MMFAR` 后停机（不恢复）。
//! - ❌ **没有**把任务降到非特权级（`CONTROL.nPRIV`），**没有**按任务切换 MPU 区域，
//!   所以任务之间仍然可以互相读写 —— 那部分见 `docs/known-issues.md` KI-001（仍未关闭）。
//!
//! # 为什么护栏对特权任务也生效
//!
//! MPU 的区域匹配**先于** `PRIVDEFENA` 的默认映射：只要地址落在某个已使能区域内，
//! 访问权限就由该区域决定，与当前特权级无关（区域 AP=0b000 即无访问）。这正是
//! "栈溢出写"无论发生在任务（线程模式）还是内核（处理模式）都能被抓住的原因。
//!
//! 区域优先级：**编号越小优先级越高**。护栏占用区域 0（最高），将来若要做按任务的
//! 数据区，必须把护栏继续留在最小的编号上，否则会被背景区域覆盖而失效。
//!
//! # 寄存器速查（ARMv7-M 架构参考手册）
//!
//! | 寄存器 | 地址 | 用途 |
//! | --- | --- | --- |
//! | `MPU_TYPE` | `0xE000_ED90` | 只读：`DREGION = bits[15:8]` |
//! | `MPU_CTRL` | `0xE000_ED94` | bit0 ENABLE，bit1 HFNMIENA，bit2 PRIVDEFENA |
//! | `MPU_RNR` | `0xE000_ED98` | 选择区域号（0..DREGION-1） |
//! | `MPU_RBAR` | `0xE000_ED9C` | 基址（低 5 位由 VALID 位控制，写入时用位 4 置 VALID） |
//! | `MPU_RASR` | `0xE000_EDA0` | 大小 `SIZE=bits[5:1]`（`log2(bytes)-1`）、`AP=bits[26:24]`、`XN=bit28`、`ENABLE=bit0` |
//! | `SCB_SHCSR` | `0xE000_ED24` | bit16 MEMFAULTENA |
//! | `SCB_CFSR` | `0xE000_ED28` | bit7 MMARVALID：`MMFAR` 有效 |
//! | `SCB_MMFAR` | `0xE000_ED34` | MemManage 出错地址 |
//!
//! 写入 `RBAR` 时**不**使用 VALID 位（置 0），区域号由 `RNR` 给出 —— 这是最简单、
//! 也最容易读懂的方式。`RASR` 的 `SIZE` 字段编码是 `log2(字节数) - 1`：32 B → 4，
//! 4 KiB → 11。

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicU32, Ordering};

use cortex_m_rt::exception;

const MPU_TYPE: usize = 0xE000_ED90;
const MPU_CTRL: usize = 0xE000_ED94;
const MPU_RNR: usize = 0xE000_ED98;
const MPU_RBAR: usize = 0xE000_ED9C;
const MPU_RASR: usize = 0xE000_EDA0;
const SCB_SHCSR: usize = 0xE000_ED24;
const SCB_CFSR: usize = 0xE000_ED28;
const SCB_MMFAR: usize = 0xE000_ED34;

/// `MPU_CTRL.ENABLE`
const CTRL_ENABLE: u32 = 1 << 0;
/// `MPU_CTRL.PRIVDEFENA`：特权模式未被任何区域覆盖的地址使用默认映射。
const CTRL_PRIVDEFENA: u32 = 1 << 2;
/// `SCB_SHCSR.MEMFAULTENA`：使能 MemManage 异常（否则越权访问升级为 HardFault）。
const SHCSR_MEMFAULTENA: u32 = 1 << 16;
/// `SCB_SHCSR.USGFAULTENA`：使能 UsageFault（KI-034 起；否则未定义指令/非对齐访问等升级为 HardFault）。
const SHCSR_USGFAULTENA: u32 = 1 << 18;
/// `SCB_SHCSR.BUSFAULTENA`：使能 BusFault（KI-034 起；否则总线错误升级为 HardFault）。
const SHCSR_BUSFAULTENA: u32 = 1 << 17;

/// 栈护栏使用的区域号：固定为 0（最高优先级，不会被其它区域遮蔽）。
pub const GUARD_REGION: u32 = 0;

/// KI-001：非特权应用任务用的 Flash 只读可执行区域（由 `tasks::task_create_unprivileged` 一次性装上）。
pub const USER_FLASH_REGION: u32 = 1;
/// KI-001：非特权应用任务**当前任务**的栈区域（切线程时按 TCB 的栈界装/撤）。
pub const USER_STACK_REGION: u32 = 4;
/// KI-001：非特权应用任务**当前任务**的私有数据区（切线程时按 TCB 的 `data_region` 装/撤）。
pub const USER_DATA_REGION: u32 = 5;

/// M1-1：DMA 缓冲区用的 **Normal、不可缓存** 区域（Cortex-M7 的 MPU 有 16 个区域；
/// 0/1/4/5 已被栈护栏与非特权区域占用，这里取 6）。
///
/// 为什么需要它：Cortex-M7 的 D-Cache 与 DMA 之间必须显式维护（`clean`/`invalidate`）。
/// 把 DMA 缓冲区所在的那一段配成 **Non-Cacheable** 之后，硬件保证 CPU 与 DMA 看到同一份
/// 数据，驱动不必再为每次传输调 [`crate::platform::stm32h743::cache::clean_range`]；
/// 代价是这段内存的访问不走 Cache（对 DMA 缓冲区正是想要的行为）。
///
/// 注意：本仓库 [`set_region`] 的内存属性编码本来就是 `TEX=0b001, C=0, B=0`
/// （Normal、outer/inner 均不可缓存），因此"装一个普通区域"就已经是非可缓存区，
/// 不需要额外的属性位。
pub const DMA_NONCACHE_REGION: u32 = 6;

/// KI-001：把 `[lower, upper)` 向上取整成 MPU 合法区域（大小 = 不小于长度的最小 2 的幂，基址必须按该大小对齐）
/// 并装到区域 `index`。成功返回 `true`；长度非法或对齐不满足返回 `false`（区域保持原样）。
///
/// 为什么要求对齐：MPU 的区域大小必须是 2 的幂、基址必须按区域大小对齐。调用方用的
/// `UserStack1024`（`#[repr(align(4096))]`）与 `UserData256` 天然满足；随便一块 `TaskStack`
/// 不满足时会在这里被拒绝，而不是悄悄把相邻内存也开放给非特权代码。
pub fn arm_region_for(index: u32, lower: usize, upper: usize, ap: u32, executable: bool) -> bool {
    let len = upper.saturating_sub(lower);
    if len == 0 || lower == 0 {
        return false;
    }
    let size = len.next_power_of_two();
    if lower & (size - 1) != 0 {
        return false;
    }
    set_region(index, lower, size, ap, executable)
}

// ---- M7：违规任务的终止与诊断（KI-024）----
//
// 当 MemManage 来自一个**非特权任务**时，不再整机停机，而是终止该任务并把 CPU 交还
// 调度器（其余任务继续运行）。特权代码（含内核自身）的 MemManage 仍按原样打印并停机：
// 那说明内核/驱动有 bug，继续运行只会扩大损坏。
static TASK_FAULT_COUNT: AtomicU32 = AtomicU32::new(0);
static LAST_TASK_FAULT_ADDR: AtomicU32 = AtomicU32::new(0);

/// 已被终止（因 MemManage）的非特权任务次数。
pub fn task_fault_count() -> u32 {
    TASK_FAULT_COUNT.load(Ordering::Acquire)
}

/// 最近一次被终止任务的出错地址（`MMFAR`；`MMARVALID=0` 时记为 0）。
pub fn last_task_fault_addr() -> u32 {
    LAST_TASK_FAULT_ADDR.load(Ordering::Acquire)
}

#[inline]
fn rd(addr: usize) -> u32 {
    // SAFETY: 全部是 ARMv7-M 系统寄存器固定地址，读无副作用。
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn wr(addr: usize, value: u32) {
    // SAFETY: 同上，写的是本模块负责配置的 MPU/SCB 寄存器。
    unsafe { write_volatile(addr as *mut u32, value) }
}

/// 硬件报告的区域数（`MPU_TYPE.DREGION`）。0 表示该核没有 MPU。
#[inline]
pub fn region_count() -> u32 {
    rd(MPU_TYPE) >> 8 & 0xFF
}

/// 当前 `MPU_CTRL`（诊断/测试用）。
#[inline]
pub fn control() -> u32 {
    rd(MPU_CTRL)
}

/// 初始化 MPU：使能 MemManage，打开 MPU（带特权默认映射）。
///
/// # 顺序
///
/// 1. 先写 `SHCSR.MEMFAULTENA | USGFAULTENA | BUSFAULTENA`（KI-034 起三项全开）：越权进 MemManage、
///    用法故障进 UsageFault、总线错误进 BusFault，各自有专名与诊断输出，而不是升级成只能从 HFSR
///    反推的 HardFault（对应的处理器见 [`super::fault`]）；
/// 2. 再把 `MPU_CTRL` 置 `ENABLE | PRIVDEFENA`。
///
/// `HFNMIENA = 0`：NMI/HardFault 处理期间 MPU 被硬件旁路 —— 这样即使
/// 故障处理路径自身需要访问"不该访问"的地址也不会二次故障（本项目的故障
/// handler 只访问系统寄存器与栈上已有的数据，保持最保守的配置）。
///
/// `region_count() == 0` 时直接返回（没有 MPU 的核上不应写这些寄存器）。
pub fn init() {
    if region_count() == 0 {
        return;
    }
    let shcsr = rd(SCB_SHCSR) | SHCSR_MEMFAULTENA | SHCSR_USGFAULTENA | SHCSR_BUSFAULTENA;
    wr(SCB_SHCSR, shcsr);
    // 先禁用再配置其它位是 ARM 推荐流程；这里只需确保 ENABLE 与 PRIVDEFENA 置位。
    wr(MPU_CTRL, CTRL_ENABLE | CTRL_PRIVDEFENA);
    // 指令同步屏障：保证 MPU 配置对后续取指/访存立即生效。
    // SAFETY: 纯屏障指令，无内存副作用。
    unsafe { core::arch::asm!("dsb", "isb", options(nomem, nostack)) };
}

/// 设置区域 `index` 的基址/大小/权限。返回是否成功（参数非法或区域号越界 → `false`）。
///
/// - `base`：必须按 `bytes` 对齐（MPU 硬件要求）；
/// - `bytes`：2 的幂，范围 32 B ..= 4 GiB（`SIZE` 字段 `log2(bytes)-1` 取 4..=31）；
/// - `ap`：`RASR.AP` 三位（`0b000` 无访问、`0b011` 特权全权、`0b110` 只读…）；
/// - `executable`：`false` 时置 `XN`（禁止取指）。
///
/// 本函数只负责写区域寄存器，**不**修改 `MPU_CTRL`。
pub fn set_region(index: u32, base: usize, bytes: usize, ap: u32, executable: bool) -> bool {
    let regions = region_count();
    if index >= regions || regions == 0 {
        return false;
    }
    // bytes 必须是 2 的幂且 >= 32。
    if bytes < 32 || !bytes.is_power_of_two() {
        return false;
    }
    // 基址必须按区域大小对齐。
    if base & (bytes - 1) != 0 {
        return false;
    }
    let log2 = bytes.trailing_zeros(); // 32 → 5
    if log2 > 32 {
        return false;
    }
    let size_field = (log2 - 1) << 1; // bits[5:1]
    let xn = if executable { 0 } else { 1 << 28 };
    // 内存属性：TEX=0b001, C=0, B=0 → **Normal 内存、不可缓存**（ARMv7-M 属性表的经典组合）。
    //
    // 为什么不能留默认的 TEX=0/C=0/B=0：那编码的是 **Strongly-ordered**。Cortex-M7 对
    // Strongly-ordered/Device 内存里的非对齐访问会直接报 UsageFault(UNALIGNED)，而
    // `core::fmt` 在扫描格式串时确实会做非对齐的字读取（`ldr.w r1, [r2, #1]`）。实测后果：
    // STM32H743 上自测打印 `[diag] unpriv_bad …` 那一行时踩到 UNALIGNED → 因为内核只开了
    // `MEMFAULTENA`、没有 UsageFault/HardFault 处理器 → 升级成 HardFault → `HardFault_` 死循环，
    // 日志冻结（KI-031 / KI-033）。Cortex-M4（F407/QEMU）容忍这类访问，所以此前只在 M7 上暴露。
    let rasr = 1 /* ENABLE */
        | size_field
        | ((ap & 0b111) << 24)
        | (1 << 19) /* TEX = 0b001：Normal、不可缓存 */
        | xn;

    wr(MPU_RNR, index);
    // RT-02（P1-2）：**写前先读回**。上下文切换每次都要为栈/数据区装同样的区域，
    // 而"写了 RASR 就要 dsb+isb"—— 这两条屏障是切换路径上最贵的部分。值没变就什么都别写。
    // 语义完全不变：区域寄存器的最终内容与无条件写一致（写入是幂等的）。
    if rd(MPU_RBAR) as usize & !0x1Fu32 as usize == base && rd(MPU_RASR) == rasr {
        ARMED_MASK.store(ARMED_MASK.load(Ordering::Relaxed) | (1 << index), Ordering::Relaxed);
        return true;
    }
    wr(MPU_RBAR, base as u32);
    wr(MPU_RASR, rasr);
    ARMED_MASK.store(ARMED_MASK.load(Ordering::Relaxed) | (1 << index), Ordering::Relaxed);
    // 配置寄存器写入后需要屏障，保证后续访问看到新权限。
    // SAFETY: 纯屏障。
    unsafe { core::arch::asm!("dsb", "isb", options(nomem, nostack)) };
    true
}

/// 当前被占用的区域位图（bit i = 区域 i 的 `RASR.ENABLE` 为 1）。
///
/// RT-02.4：上下文切换每拍都要为"每任务动态区域"（0/4/5）决定装/撤。原来每次切换都要
/// 走 `clear_region(4)`、`clear_region(5)` 各读一次 `RASR`；用这个位图可以先做一次
/// 无锁判空：没有任何动态区域在用 → 整段 MPU 维护跳过（`ctx_switch_priv` 实测 ~600 周期
/// 的内容只剩 CONTROL 检查）。
///
/// 位图在 [`set_region`]/[`clear_region`] 里维护（两者是区域寄存器的唯一写者），
/// 普通读-算-写：调用方都在临界区/单线程上下文里。
static ARMED_MASK: AtomicU32 = AtomicU32::new(0);

/// 由"每任务"切换维护的区域（栈底护栏 0、非特权栈 4、非特权数据 5）。
pub const DYN_REGION_MASK: u32 =
    (1 << GUARD_REGION) | (1 << USER_STACK_REGION) | (1 << USER_DATA_REGION);

/// 当前是否有任何"每任务"区域处于使能状态（RT-02.4：切换路径的快判）。
#[inline]
pub fn dyn_regions_armed() -> bool {
    ARMED_MASK.load(Ordering::Relaxed) & DYN_REGION_MASK != 0
}

/// 读回区域 `index` 当前的 `(基址, RASR)`（自测用来证明"区域真的装对了"）。
///
/// 返回 `None` 表示该核没有 MPU 或区域号越界。`base` 已经掩掉 `RBAR` 的低 5 位控制位。
#[inline]
pub fn region_attr(index: u32) -> Option<(usize, u32)> {
    let regions = region_count();
    if regions == 0 || index >= regions {
        return None;
    }
    wr(MPU_RNR, index);
    Some((rd(MPU_RBAR) as usize & !0x1Fu32 as usize, rd(MPU_RASR)))
}

/// 关闭区域 `index`（清 `RASR.ENABLE`）。
pub fn clear_region(index: u32) -> bool {
    if region_count() == 0 || index >= region_count() {
        return false;
    }
    wr(MPU_RNR, index);
    // RT-02（P1-2）：已经关着就不要再写一次（写 RASR 要跟 dsb+isb，切换路径上很贵）。
    if rd(MPU_RASR) == 0 {
        ARMED_MASK.store(ARMED_MASK.load(Ordering::Relaxed) & !(1 << index), Ordering::Relaxed);
        return true;
    }
    // 写 RASR 前必须先用 RNR 选中区域；不改基址。
    wr(MPU_RASR, 0);
    ARMED_MASK.store(ARMED_MASK.load(Ordering::Relaxed) & !(1 << index), Ordering::Relaxed);
    // SAFETY: 纯屏障。
    unsafe { core::arch::asm!("dsb", "isb", options(nomem, nostack)) };
    true
}

/// 在 `[base, base + bytes)` 上安装"任何特权级都无访问权限"的护栏区域。
///
/// 成功返回 `true`。护栏固定占用 [`GUARD_REGION`]（最高优先级）。
///
/// # 典型用法：任务栈底护栏
///
/// 栈向低地址增长，越界写会落在栈底以下。把护栏放在 `[栈底 - 32, 栈底)`：
/// 任何对栈底以下 32 字节的读/写/取指都会触发 MemManage，而不会静默踩坏
/// 相邻的静态变量（那才是栈溢出最难查的后果）。
///
/// 注意：护栏只拦住**这 32 字节**，不是整个栈下界以外。栈再往下溢出超过 32 字节
/// 仍可能落在别的区域里 —— 这是 8 个区域的预算限制下的确定性选择，见模块文档。
pub fn arm_no_access_guard(base: usize, bytes: usize) -> bool {
    // AP = 0b000（无访问），XN = 1（不可执行），最小区域 32 字节。
    set_region(GUARD_REGION, base, bytes, 0b000, false)
}

/// K12：把**每任务栈底护栏**编程到 [`GUARD_REGION`]（区域 0）：覆盖 `[lower 向下对齐到 32 字节 - 32, 对齐点)`。
///
/// 为什么是"向下对齐后再低 32 字节"：MPU 区域基址必须按区域大小（32 B）对齐，而任务栈底只保证
/// 8 字节对齐；取 `aligned = lower & !31`，护栏 `[aligned-32, aligned)` 完整落在栈底之下，
/// 任何从这里向下越界的访问都会命中它（栈底以下第一个 32 字节块）。若 `aligned == 0`（不可能出现在
/// 正常 RAM）则拒绝。
pub fn arm_task_stack_guard(lower: usize) -> bool {
    let aligned = lower & !31;
    if aligned < 32 {
        return false;
    }
    set_region(GUARD_REGION, aligned - 32, 32, 0b000, false)
}

/// K12：读回区域 `index` 的 `(RBAR 基址, RASR)`（诊断/自测用；`RASR & 1 == 0` 表示未使能）。
pub fn region_config(index: u32) -> Option<(u32, u32)> {
    if region_count() == 0 || index >= region_count() {
        return None;
    }
    wr(MPU_RNR, index);
    Some((rd(MPU_RBAR), rd(MPU_RASR)))
}

/// 撤掉栈护栏（自测收尾用）。
pub fn disarm_guard() -> bool {
    clear_region(GUARD_REGION)
}

/// MemManage 故障处理：打印原因与出错地址，然后停机。
///
/// # 为什么在这里"停机"而不是恢复任务
///
/// 当前还没有"终止违规任务并把 CPU 交还调度器"的机制（那需要把任务的退出路径、
/// 锁/等待对象清理、以及非特权级切换一起设计）。在没有任何恢复语义之前，
/// **带着已损坏的栈/内存继续跑**是最危险的选择；因此本切片选择可诊断地停机：
/// 打印 `FAIL-FAST`（语言无关标记）+ 原因 + `MMFAR`，行为与内核的 `fail_fast` 一致。
///
/// 后续把它升级为"终止违规任务、调度器继续"时，唯一要改的是这里尾部：
/// 把 `halt()` 换成标记当前任务死亡并请求切换。
/// 函数名必须是 cortex-m-rt 的异常名 `MemoryManagement`（它导出符号
/// `MemoryManagement` 并与向量表对齐）；写成 `MemManage` 会编译报错。
/// `#[exception]` 生成的序言会把用到的寄存器压到 MSP，`MMFAR`/`CFSR` 在
/// handler 里读取不受影响。
#[exception]
fn MemoryManagement() {
    let cfsr = rd(SCB_CFSR);
    let mmar_valid = cfsr & (1 << 7) != 0;
    let mmfar = rd(SCB_MMFAR);

    // ---- 分支 1：非特权任务的违规访问 → 终止该任务，调度器继续（KI-024）----
    //
    // 为什么这样能切走：故障发生在**线程模式**（非特权任务用 PSP）。处理器带着任务的
    // 硬件异常帧进入本 handler；`sched::exit_current()` 把当前任务置 `Dormant` 并请求
    // 重调度（挂起重调度异常）。本函数直接 `return`，异常返回时挂起的重调度被**尾链**
    // 执行，它保存的正是这份异常帧所在的上下文，`on_context_saved` 看到 `Dormant`
    // 不把它放回就绪位图，于是选中下一个就绪任务恢复 —— 故障任务再也不会被调度。
    //
    // 内核对象清理（第三轮续 9）：终止前调用 `syscall::release_user_mutexes_for_current()`
    // 释放故障任务持有的用户态互斥锁（等待者会被定向移交唤醒）。仍不清理的部分见
    // `docs/known-issues.md` KI-024（如任务可能持有、但非特权任务尚无法获取的内核内部对象）。
    if crate::kernel::sched::current_unprivileged() {
        TASK_FAULT_COUNT.fetch_add(1, Ordering::AcqRel);
        LAST_TASK_FAULT_ADDR.store(if mmar_valid { mmfar } else { 0 }, Ordering::Release);
        // M1-4：把故障现场（类型 + CFSR + 错误地址 + 压栈 PC）记录下来。
        // 非特权任务走 PSP：硬件异常帧在 PSP 上，PC 在帧内偏移 24（r0,r1,r2,r3,r12,lr,pc,xpsr）。
        let psp = cortex_m::register::psp::read();
        // SAFETY: PSP 指向当前任务的硬件异常帧（仅读）。
        let pc = unsafe { (psp as *const u32).add(6).read_volatile() };
        crate::arch::armv7m::fault::record(
            crate::arch::armv7m::fault::KIND_MEM_TASK,
            cfsr,
            0,
            if mmar_valid { mmfar } else { 0 },
            0,
            pc,
        );
        // 终止前释放它持有的用户态互斥锁（有等待者则定向移交，避免永久阻塞）。
        let _released = crate::kernel::syscall::release_user_mutexes_for_current();
        crate::kernel::sched::exit_current();
        return;
    }

    // ---- 分支 2：特权代码违规 → 打印诊断并停机（原语义）----
    // 语言无关的机器判定标记 + 本地化原因。
    crate::kprintln!("{} {}", crate::text::FAIL_FAST_PREFIX, crate::text::MEMFAULT_DETECTED);
    if mmar_valid {
        crate::kprintln!("{} {:#010x}", crate::text::MEMFAULT_ADDR_LABEL, mmfar);
    } else {
        crate::kprintln!("{}", crate::text::MEMFAULT_NO_ADDR);
    }
    // 状态寄存器诊断：CFSR 的 MMFSR 低字节（IACCVIOL/DACCVIOL/MSTKERR/…）。
    crate::kprintln!("{} {:#010x}", crate::text::MEMFAULT_CFSR_LABEL, cfsr);
    crate::console::halt()
}
