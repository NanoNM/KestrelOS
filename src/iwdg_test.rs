//! IWDG 正/负向测试体系（阶段 C/D）：把"正常喂狗"与"停喂→硬件复位→复位原因校验"拆成两套独立流程。
//!
//! # 为什么要把它们拆开（任务书 §1/§9）
//!
//! 旧实现把两件事塞进一个 `check_iwdg()`：先喂狗若干次，然后**停止喂狗让芯片复位**，靠"下一次启动"
//! 的 `boot=after_reset` 分支补一条断言。后果是：常规 selftest 每次都会触发一次破坏性复位、
//! 预期复位与断言混在同一条结果里、复位前后的衔接依赖日志拼读，取证脚本也无法区分"预期复位"与
//! "调试器掉线"（KI-037 的现场之一）。
//!
//! 本模块把语义拆成三个独立部分：
//!
//! | 部分 | 何时运行 | 说明 |
//! | --- | --- | --- |
//! | 正向 [`run_positive`] | 常规 selftest 的**最后一条断言** `m7.iwdg_feed` | 启动 IWDG → 在安全窗口内周期喂狗 → 校验"没有发生意外复位"（靠跨复位标记 + 复位标志位） |
//! | 喂狗保活 [`keepalive`] | 正向测试通过、结论打印之后 | IWDG **一旦启动就只能靠复位停止**，所以 selftest 不能"停机走人"，必须继续喂狗 |
//! | 负向 [`negative_main`]（feature `iwdg-negative`） | **独立固件模式**，不进常规 selftest | Phase 1：写标记 → 启动 IWDG → 停止喂狗 → 等**真实硬件复位**；Phase 2：复位原因必须是 IWDG 且标记有效 |
//!
//! # 跨复位状态（阶段 B 设计）
//!
//! 标记放在 `.uninit`（cortex-m-rt 的 `link.x` 收集 `*(.uninit)`，**NOLOAD、启动不清零**）。
//! 不能用普通全局变量：`.bss` 每次启动清零、`.data` 每次启动重灌初值。
//! 结构含 `magic + version + test_id + phase + sequence + checksum`（FNV-1a）：
//! 冷上电的随机 RAM 内容、以及旧格式残留都不会被当成有效测试记录。
//!
//! # 硬约束（不得绕过）
//!
//! - 负向测试**必须**由 IWDG 硬件复位完成：不调 `software_reset()`、不 panic/fail_fast、不造异常。
//! - Phase 2 **同时**要求"标记有效"与"`RCC_CSR.IWDGRSTF` 置位"；只有标记没有复位标志 → 判失败，
//!   不从标记推断复位原因。
//! - 复位原因在**清标志之前**读取并记录，随后才 `clear_reset_flags()`。

use core::cell::UnsafeCell;
use core::ptr::{read_volatile, write_volatile};

use crate::platform::stm32f4::iwdg;

/// 标记魔数：ASCII "IWDG"，便于日志里肉眼辨认。
const MAGIC: u32 = 0x4957_4447;
/// 标记结构版本（旧 selftest 的裸魔数格式不再被接受）。
const VERSION: u16 = 2;
/// 标记字数：magic / version+test_id / phase / sequence / reserved / checksum。
const WORDS: usize = 6;

/// 测试编号：正向喂狗。
pub const TEST_FEED: u16 = 1;
/// 测试编号：负向（停喂 → 硬件复位）。
pub const TEST_NEG: u16 = 2;

/// 阶段：空闲（无进行中的测试）。
pub const PHASE_IDLE: u32 = 0;
/// 阶段：已武装（测试正在进行；若此时启动发现它是"已武装"，说明上次运行期间发生了复位）。
pub const PHASE_ARMED: u32 = 1;

/// 跨复位标记本体（`.uninit`：不初始化、启动不清零）。
struct MarkerCell(UnsafeCell<[u32; WORDS]>);

// SAFETY: 只有本模块读写；访问一律用 volatile，且只在单线程测试流程里进行（无中断/多任务并发）。
unsafe impl Sync for MarkerCell {}

#[cfg_attr(
    any(feature = "platform-stm32f405", feature = "platform-stm32f407"),
    unsafe(link_section = ".uninit")
)]
static MARKER: MarkerCell = MarkerCell(UnsafeCell::new([0; WORDS]));

/// 一次读到的有效标记。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Marker {
    /// 测试编号（[`TEST_FEED`]/[`TEST_NEG`]）。
    pub test_id: u16,
    /// 阶段（[`PHASE_IDLE`]/[`PHASE_ARMED`]）。
    pub phase: u32,
    /// 轮次序号（每次武装自增；用于区分不同测试运行）。
    pub sequence: u32,
}

impl Marker {
    /// 是否为"负向测试 Phase 1 已武装"（Phase 2 的判据之一）。
    pub fn is_negative_armed(self) -> bool {
        self.test_id == TEST_NEG && self.phase == PHASE_ARMED
    }
    /// 是否为"正向测试已武装"（启动时看到它说明上次正向测试期间发生过复位）。
    pub fn is_feed_armed(self) -> bool {
        self.test_id == TEST_FEED && self.phase == PHASE_ARMED
    }
}

fn base() -> *mut u32 {
    MARKER.0.get() as *mut u32
}

/// FNV-1a（32 位）：对前 `WORDS-1` 个字的目标机字节序字节做校验。
fn checksum(words: &[u32; WORDS]) -> u32 {
    let mut h: u32 = 0x811C_9DC5;
    for w in words.iter().take(WORDS - 1) {
        for b in w.to_le_bytes() {
            h ^= b as u32;
            h = h.wrapping_mul(0x0100_0193);
        }
    }
    h
}

/// 读标记；无效（魔数/版本/校验不符）返回 `None`。
pub fn read() -> Option<Marker> {
    // SAFETY: `.uninit` 里本模块独占的 6 个字；volatile 读避免被优化成常量。
    let mut words = [0u32; WORDS];
    unsafe {
        for (i, w) in words.iter_mut().enumerate() {
            *w = read_volatile(base().add(i));
        }
    }
    if words[0] != MAGIC {
        return None;
    }
    let version = (words[1] >> 16) as u16;
    let test_id = (words[1] & 0xFFFF) as u16;
    if version != VERSION || checksum(&words) != words[WORDS - 1] {
        return None;
    }
    Some(Marker {
        test_id,
        phase: words[2],
        sequence: words[3],
    })
}

/// 写入标记并读回校验；返回是否写入成功（读回一致）。
pub fn write(test_id: u16, phase: u32) -> bool {
    let seq = read().map(|m| m.sequence.wrapping_add(1)).unwrap_or(1);
    let mut words = [0u32; WORDS];
    words[0] = MAGIC;
    words[1] = ((VERSION as u32) << 16) | (test_id as u32);
    words[2] = phase;
    words[3] = seq;
    words[4] = 0;
    words[5] = 0;
    words[WORDS - 1] = checksum(&words);
    // SAFETY: 同上；先写字段、最后写校验和（"校验有效"蕴含前 5 字段已落盘）。
    unsafe {
        for (i, &w) in words.iter().enumerate() {
            write_volatile(base().add(i), w);
        }
    }
    matches!(read(), Some(m) if m.test_id == test_id && m.phase == phase && m.sequence == seq)
}

/// 清空标记（写 0 并读回确认）。
pub fn clear() -> bool {
    // SAFETY: 同上。
    unsafe {
        for i in 0..WORDS {
            write_volatile(base().add(i), 0);
        }
    }
    read().is_none()
}

// ---------------------------------------------------------------------------
// 正向：正常喂狗（常规 selftest 的最后一条断言）
// ---------------------------------------------------------------------------

/// 正向测试结果（供 selftest 打印诊断并判定）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PositiveResult {
    /// 启动 IWDG 是否成功（寄存器同步未超时）。
    pub started: bool,
    /// 预估超时（ms，按 LSI 32 kHz 典型值）。
    pub expect_timeout_ms: u32,
    /// 实际喂狗次数。
    pub feeds: u32,
    /// 喂狗期间存活时长（ms，DWT 实测）。
    pub survived_ms: u32,
    /// 启动时发现"上一次正向测试仍处于已武装" → 说明上次喂狗期间发生过复位（意外复位）。
    pub unexpected_reset: bool,
    /// 启动后读到的复位标志（用于诊断；正向测试开始时清过一次）。
    pub reset_flags: u32,
    /// 整个窗口内没有出现新的复位标志（`reset_flags() == 0`）。
    pub no_new_reset_flags: bool,
    /// 标记写入/读回/清除是否都成功。
    pub marker_ok: bool,
    /// 正在运行的 IWDG 参数读回（RLR/PR/SR）。
    pub rlr_readback: u32,
    pub pr_readback: u32,
    pub sr_readback: u32,
}

/// IWDG 是否已被本模块启动（启动后不能软件停止，用于决定"结论后要不要喂狗保活"）。
static mut RUNNING: bool = false;

/// IWDG 当前是否处于启动状态（只能由复位停止）。
pub fn is_running() -> bool {
    // SAFETY: 单线程测试流程写；读为普通读。
    unsafe { RUNNING }
}

/// 正向测试：启动 IWDG → 在安全窗口内周期喂狗 → 校验没有意外复位。
///
/// 设计要点：
/// - 窗口 5 次 × ≈40 ms ≈200 ms > 超时 ≈101 ms（若 `reload()` 不生效，早就被复位了）；
/// - 开始时 `clear_reset_flags()`，窗口结束时要求 `reset_flags() == 0`（没有新的复位标志）；
/// - 启动时若发现"上一次正向标记仍已武装" → `unexpected_reset = true`，并且**本次不再启动 IWDG**
///   （避免又复位一次、让 selftest 能正常打印失败结论）。
pub fn run_positive() -> PositiveResult {
    let mut r = PositiveResult {
        started: false,
        expect_timeout_ms: 0,
        feeds: 0,
        survived_ms: 0,
        unexpected_reset: false,
        reset_flags: iwdg::reset_flags(),
        no_new_reset_flags: false,
        marker_ok: false,
        rlr_readback: 0,
        pr_readback: 0,
        sr_readback: 0,
    };

    // 上一次正向测试期间发生过复位？
    if let Some(m) = read()
        && m.is_feed_armed()
    {
        r.unexpected_reset = true;
        r.marker_ok = clear();
        return r;
    }

    // 清掉历史复位标志，之后的标志只可能来自本次窗口。
    let _ = iwdg::clear_reset_flags();
    // 武装标记（写入 + 读回）；写不进去就不启动 IWDG（没有跨复位证据可用）。
    if !write(TEST_FEED, PHASE_ARMED) {
        return r;
    }
    r.marker_ok = true;

    let pr = iwdg::Prescaler::Div32;
    let rlr = 100u16;
    r.expect_timeout_ms = iwdg::timeout_ms(pr, rlr);
    r.started = iwdg::start(pr, rlr).is_ok();
    if !r.started {
        let _ = clear();
        return r;
    }
    // SAFETY: 单线程测试流程写。
    unsafe {
        RUNNING = true;
    }
    r.rlr_readback = iwdg::reload_value();
    r.pr_readback = iwdg::prescaler_code();
    r.sr_readback = iwdg::status();

    // 喂狗 5 次、每次忙等 ≈40 ms（DWT 168 MHz → 6_720_000 周期）。
    let c0 = crate::arch::armv7m::cpu::cycles();
    let mut guard = 0u32;
    'feed: loop {
        iwdg::reload();
        r.feeds = r.feeds.wrapping_add(1);
        let d0 = crate::arch::armv7m::cpu::cycles();
        while crate::arch::armv7m::cpu::cycles().wrapping_sub(d0) < 6_720_000 {
            guard = guard.wrapping_add(1);
            if guard > 50_000_000 {
                // 周期计数器异常（不该发生）：跳出，后面的判据会失败。
                break 'feed;
            }
            core::hint::spin_loop();
        }
        if r.feeds >= 5 {
            break;
        }
    }
    r.survived_ms = crate::arch::armv7m::cpu::cycles().wrapping_sub(c0) / 168_000;

    // 窗口内没有新的复位标志（能走到这里本身就说明没有复位过）。
    r.reset_flags = iwdg::reset_flags();
    r.no_new_reset_flags = r.reset_flags == 0;
    // 标记回到 IDLE（保留 test_id 便于诊断）。
    r.marker_ok = write(TEST_FEED, PHASE_IDLE) && r.marker_ok;
    r
}

/// 正向测试的判据（selftest 用）。
pub fn positive_ok(r: &PositiveResult) -> bool {
    r.started
        && r.feeds >= 5
        && r.survived_ms >= 150
        && !r.unexpected_reset
        && r.no_new_reset_flags
        && r.marker_ok
        && r.rlr_readback == 100
        && r.pr_readback == iwdg::Prescaler::Div32.code()
}

/// 喂狗保活：结论打印之后调用（IWDG 已启动且不能停止）。
///
/// 每 ≈40 ms `reload()` 一次，永不返回；若停止喂狗，芯片会被 IWDG 复位——这正是"保活"的意义。
pub fn keepalive() -> ! {
    loop {
        iwdg::reload();
        let d0 = crate::arch::armv7m::cpu::cycles();
        while crate::arch::armv7m::cpu::cycles().wrapping_sub(d0) < 6_720_000 {
            core::hint::spin_loop();
        }
    }
}

// ---------------------------------------------------------------------------
// 负向：停喂 → 真实硬件复位 → 复位原因校验（独立固件模式）
// ---------------------------------------------------------------------------

/// 负向测试 Phase 2 的结果（可打印成一行机器可判结论）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NegativeVerify {
    /// 复位前写入的标记（有效时给出）。
    pub marker: Option<Marker>,
    /// `RCC_CSR` 复位标志（清标志之前读）。
    pub reset_flags: u32,
    /// 原始 `RCC_CSR`（含 RMVF 等位）。
    pub raw_csr: u32,
    /// 复位原因（按平台优先级解析）。
    pub cause: iwdg::ResetCause,
    /// `IWDGRSTF` 是否置位。
    pub iwdg_flag: bool,
    /// 标记是否有效且为"负向/已武装"。
    pub marker_ok: bool,
    /// 清标记是否成功。
    pub cleared: bool,
    /// 清复位标志后读回是否为 0。
    pub flags_cleared: bool,
}

impl NegativeVerify {
    /// 通过条件（任务书 §7：**标记有效 ∧ IWDG 复位标志**，二者缺一即失败）。
    pub fn passed(&self) -> bool {
        self.marker_ok
            && self.iwdg_flag
            && self.cause == iwdg::ResetCause::IndependentWatchdog
            && self.cleared
            && self.flags_cleared
    }

    /// 失败原因（机器可判文本，写进结论行）。
    pub fn fail_reason(&self) -> &'static str {
        if !self.marker_ok {
            "marker-invalid"
        } else if !self.iwdg_flag {
            "no-iwdg-reset-flag"
        } else if self.cause != iwdg::ResetCause::IndependentWatchdog {
            "wrong-reset-cause"
        } else if !self.flags_cleared {
            "reset-flags-not-cleared"
        } else {
            "marker-not-cleared"
        }
    }
}

/// Phase 2：复位后校验（读复位原因 → 校验标记 → 清理）。
pub fn verify_after_reset() -> NegativeVerify {
    let marker = read();
    let reset_flags = iwdg::reset_flags();
    let raw_csr = iwdg::raw_csr();
    let cause = iwdg::reset_cause();
    let iwdg_flag = reset_flags & iwdg::CSR_IWDGRSTF != 0;
    let marker_ok = matches!(marker, Some(m) if m.is_negative_armed());
    let cleared = clear();
    let flags_cleared = iwdg::clear_reset_flags() && iwdg::reset_flags() == 0;
    NegativeVerify {
        marker,
        reset_flags,
        raw_csr,
        cause,
        iwdg_flag,
        marker_ok,
        cleared,
        flags_cleared,
    }
}

/// Phase 1：武装标记 → 启动 IWDG → 停止喂狗 → 自旋等硬件复位（不返回）。
///
/// 不调用 `software_reset()`、不 panic/fail_fast、不造异常：唯一可能的复位源就是 IWDG。
///
/// 可观察性：启动 IWDG 之前先打印 `IWDG_NEG_PHASE1_WRITE` 并等 ≈2 s —— 让取证脚本有机会
/// attach 上来看到 Phase 1（IWDG 一旦启动，约 101 ms 后芯片就复位了，打印时序来不及）。
pub fn arm_and_wait() -> ! {
    let _ = iwdg::clear_reset_flags();
    let marked = write(TEST_NEG, PHASE_ARMED);
    crate::kprintln!(
        "IWDG_NEG_PHASE1_WRITE marked={} seq={} → 2 s 后启动 IWDG 并停止喂狗（破坏性）",
        marked,
        read().map(|m| m.sequence).unwrap_or(0)
    );
    busy_ms(2000);
    let pr = iwdg::Prescaler::Div32;
    let rlr = 100u16;
    let expect_ms = iwdg::timeout_ms(pr, rlr);
    let started = marked && iwdg::start(pr, rlr).is_ok();
    crate::kprintln!(
        "IWDG_NEG_PHASE1_ARMED marked={} started={} expect_timeout_ms~{} rlr_rb={} pr_rb={} sr={:#06x} cause_before={:?} flags_before={:#010x} → 停止喂狗，等待 IWDG 硬件复位",
        marked,
        started,
        expect_ms,
        iwdg::reload_value(),
        iwdg::prescaler_code(),
        iwdg::status(),
        iwdg::reset_cause(),
        iwdg::reset_flags()
    );
    if !started {
        // 没能武装/启动：不进入自旋等待（否则会一直挂着），直接以 FAIL 结束，保留证据。
        crate::kprintln!("IWDG_NEG_RESULT: FAIL(arm-failed)");
        loop {
            busy_ms(1000);
            crate::kprintln!("IWDG_NEG_RESULT: FAIL(arm-failed)");
        }
    }
    // 停止喂狗：从这里开始不再 reload，等 IWDG 硬件超时复位。
    loop {
        core::hint::spin_loop();
    }
}

/// 忙等约 `ms` 毫秒（用平台周期计数器；无时钟信息时退化为固定自旋）。
fn busy_ms(ms: u32) {
    let per_ms = (crate::platform::stm32f4::core_clock_hz() / 1000).max(1);
    let target = per_ms.wrapping_mul(ms.max(1));
    let d0 = crate::arch::armv7m::cpu::cycles();
    let mut guard = 0u32;
    while crate::arch::armv7m::cpu::cycles().wrapping_sub(d0) < target {
        guard = guard.wrapping_add(1);
        if guard > 200_000_000 {
            return;
        }
        core::hint::spin_loop();
    }
}

/// 负向测试固件入口（feature `iwdg-negative`）：按标记决定跑 Phase 1 还是 Phase 2。
///
/// Phase 2 打印结论后**不立即停机**，而是每 ≈1 s 重复打印同一行结论：IWDG 复位后固件在几毫秒内
/// 就会跑完 Phase 2，而调试器重新 attach 需要更久 —— 结论行必须"留在那里"才能被取证脚本采集到。
pub fn negative_main() -> ! {
    crate::kprintln!("IWDG-NEG: 破坏性测试（会主动触发 IWDG 硬件复位）；标记段 .uninit");
    match read() {
        Some(m) if m.is_negative_armed() => {
            let v = verify_after_reset();
            let verdict = if v.passed() {
                "PASS"
            } else {
                "FAIL"
            };
            crate::kprintln!(
                "IWDG_NEG_PHASE2 seq={} reset_flags={:#010x} raw_csr={:#010x} cause={:?} iwdg_flag={} marker_ok={} cleared={} flags_cleared={}",
                m.sequence,
                v.reset_flags,
                v.raw_csr,
                v.cause,
                v.iwdg_flag,
                v.marker_ok,
                v.cleared,
                v.flags_cleared
            );
            if v.passed() {
                crate::kprintln!("IWDG_NEG_RESULT: PASS");
            } else {
                crate::kprintln!("IWDG_NEG_RESULT: FAIL({})", v.fail_reason());
            }
            // 心跳重复结论行（见本函数文档）：便于复位后重新 attach 的取证脚本采集。
            loop {
                busy_ms(1000);
                if v.passed() {
                    crate::kprintln!("IWDG_NEG_RESULT: PASS");
                } else {
                    crate::kprintln!("IWDG_NEG_RESULT: FAIL({})", v.fail_reason());
                }
            }
        }
        _ => arm_and_wait(),
    }
}
