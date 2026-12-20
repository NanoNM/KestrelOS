//! RISC-V PMP（Physical Memory Protection）—— M7 保护域在 RISC-V 侧的最小切片。
//!
//! # 与 Cortex-M 的 MPU 的根本差别（务必读懂，否则会以为"没生效"）
//!
//! 本端口全程运行在**机器模式（M）**。RISC-V 特权手册规定：PMP 检查主要作用于
//! S/U 模式；M 模式访问**默认绕过**未锁定条目。只有把条目的 **`L`（lock）位置 1**
//! 之后，M 模式对该区域的访问才受 `R/W/X` 约束，越权触发 access fault。
//! 也就是说：
//!
//! - 护栏条目必须 `L=1`，而且**锁定后直到复位都不能再修改/清除**（WARL 行为：
//!   对锁定条目的 `pmpcfg`/`pmpaddr` 写入被忽略）；
//! - 因此 RISC-V 侧不存在 `disarm_guard()` —— 护栏是"一次性、到复位为止"的；
//! - 本轮只做**负向测试用**的单条目护栏，**没有**按任务切换区域（那需要非 M 模式
//!   任务或 `MPRV` 访问切换，属完整保护域，见 `docs/known-issues.md` KI-001）。
//!
//! # 实测事实（2026-12-18，QEMU 11.1.0 `virt` / RV32）
//!
//! - `pmpaddr0` 写入 `0x2000_0000` 后读回一致（寄存器可写可读）→ PMP 存在；
//! - 本模块的 `arm_no_access_guard` + `neg-mpu-guard` 负向实测：对护栏区域的存储
//!   触发 `mcause = 7`（store/AMO access fault）、`mtval = 出错地址`，
//!   内核打印 `FAIL-FAST: …PMP…` 后停机。证据见 `docs/logs/m7-protection-log.md` §2/§8。
//!
//! # 编码速查
//!
//! - `pmpaddr` 存地址位 `[33:2]`。NAPOT 区域大小 `N = 2^n` 字节时，低 `n-2` 位全 1：
//!   32 B → `n=5` → `pmpaddr = (base >> 2) | 0b111`；基址必须按 `N` 对齐。
//! - `pmpcfg` 每个条目 1 字节：`L=bit7`、`A=bits[4:3]`（`0b11` = NAPOT）、`X=bit2`、
//!   `W=bit1`、`R=bit0`。无访问 + 锁定 + NAPOT = `0x80 | 0x18 = 0x98`。
//! - RV32 的 `pmpcfg0` 管条目 0–3（字节 0 = 条目 0 … 字节 3 = 条目 3）。
//!
//! # 为什么护栏用条目 3（而不是 0）
//!
//! `pmpcfg0` 在 RV32 上一定存在（条目 0–3 是规范要求的最小实现档位之一），
//! 选最高字节可保留条目 0–2 给将来"按特权/按任务"的规划；并且只读改写字节 3，
//! 不触碰其它条目的配置。

use core::sync::atomic::{AtomicBool, Ordering};

/// 护栏使用的 PMP 条目号（位于 `pmpcfg0` 的最高字节）。
pub const GUARD_ENTRY: u32 = 3;

/// 是否已经安装过护栏。**`L` 位锁定后直到复位不可清除**，所以这是单调的。
static ARMED: AtomicBool = AtomicBool::new(false);

#[inline]
fn wr_pmpaddr(index: u32, value: usize) {
    // SAFETY: 写 pmpaddrN 是 CSR 写；index 由本模块常量决定。
    unsafe {
        match index {
            0 => core::arch::asm!("csrw pmpaddr0, {}", in(reg) value, options(nomem, nostack)),
            1 => core::arch::asm!("csrw pmpaddr1, {}", in(reg) value, options(nomem, nostack)),
            2 => core::arch::asm!("csrw pmpaddr2, {}", in(reg) value, options(nomem, nostack)),
            _ => core::arch::asm!("csrw pmpaddr3, {}", in(reg) value, options(nomem, nostack)),
        }
    }
}

/// 探测可用的 PMP 条目数（QEMU virt 实测 16）。
///
/// 做法：向 `pmpaddr15` 写全 1 后读回；若读回非 0 说明条目 15 存在，返回 16，
/// 否则返回 0（视为无 PMP）。探测后恢复为 0。**只在诊断/负向固件里调用**，
/// 因为整组 `pmpaddr15` 的写入会覆盖该条目（当前所有条目均为关闭状态）。
pub fn entry_count() -> u32 {
    let probe: usize = usize::MAX;
    let back: usize;
    // SAFETY: CSR 读写；此时所有 PMP 条目关闭（cfg=0），修改 pmpaddr15 不影响访存。
    unsafe {
        core::arch::asm!("csrw pmpaddr15, {}", in(reg) probe, options(nomem, nostack));
        core::arch::asm!("csrr {}, pmpaddr15", out(reg) back, options(nomem, nostack));
        core::arch::asm!("csrw pmpaddr15, zero", options(nomem, nostack));
    }
    if back != 0 { 16 } else { 0 }
}

/// 在 `[base, base + bytes)` 上安装"无访问 + 锁定"的 NAPOT 护栏。
///
/// 成功返回 `true`。只支持 `bytes` 是 ≥ 32 的 2 的幂、且 `base` 按 `bytes` 对齐。
/// 护栏一旦装上直到复位不可撤除（`L=1`）；重复调用返回 `false`（已有护栏）。
///
/// 装在 `GUARD_ENTRY`（3）上：只读改写 `pmpcfg0` 的字节 3，不触碰其它条目。
pub fn arm_no_access_guard(base: usize, bytes: usize) -> bool {
    if ARMED.load(Ordering::Acquire) {
        return false;
    }
    if bytes < 32 || !bytes.is_power_of_two() || base & (bytes - 1) != 0 {
        return false;
    }
    let n = bytes.trailing_zeros(); // 32 → 5
    // NAPOT：低 (n-2) 位全 1，高位是 base>>2。
    let low_ones = (1usize << (n - 2)) - 1;
    let pmpaddr = (base >> 2) | low_ones;
    let cfg_byte: usize = 0x80 | (0b11 << 3); // L=1, A=NAPOT, R=W=X=0

    let mut cfg0: usize;
    // SAFETY: CSR 读写。pmpcfg0 只有条目 3 的字节被修改。
    unsafe {
        core::arch::asm!("csrr {}, pmpcfg0", out(reg) cfg0, options(nomem, nostack));
    }
    cfg0 = (cfg0 & !(0xFFusize << 24)) | (cfg_byte << 24);
    wr_pmpaddr(GUARD_ENTRY, pmpaddr);
    // 先写地址寄存器，再写配置（置 L 的写入必须是该条目的最后一次修改）。
    // SAFETY: CSR 写；随后一条 fence 保证新配置对后续访存生效。
    unsafe {
        core::arch::asm!("csrw pmpcfg0, {}", in(reg) cfg0, options(nomem, nostack));
        core::arch::asm!("fence", options(nomem, nostack));
    }
    ARMED.store(true, Ordering::Release);
    true
}

/// 护栏是否已安装（`L` 位锁定，单调）。
pub fn is_armed() -> bool {
    ARMED.load(Ordering::Acquire)
}
