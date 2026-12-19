//! English text.
//!
//! Mirrors `zh.rs` item for item: every constant in `strs` and every function in
//! `write` must exist here too, otherwise the build fails. That is intentional —
//! a missing translation is a compile error, not a runtime `???`.
//!
//! Note that translations are free to reorder or reword placeholders (see
//! [`write::Period`] and [`write::TaskReport`]); the field set itself lives in
//! `text/mod.rs` and is shared by all languages.

use core::fmt;

use super::{
    Aligned8, ArchName, Deviation, DelayAccuracy, FramePointers, HostNanos, InitialSp, IpcMessage,
    LocalAddr, LocalInStack, Msp, MspBefore, NegCaseLine, NegMpuGuard, NegStep, PendsvCount, Period, Psp, QueueStats, ReschedOk,
    RrCounts,
    ReschedSuspect, RestoreOk, SampleTicks, SelftestResult, SelftestSummary, SignatureOk,
    StackRange, StacksDistinct, SuspectHintHz, SwitchStats, TaskCount, TaskLine, TaskReport,
    TcbCrosscheck, TcbInstalled, TcbSummary, ThreadPsp, TickChannelStats, TickSourceStarted,
    TimingOk, TimingSuspect, TotalTicks,
};

// ---------------------------------------------------------------------------
// Static lines and assertion messages
// ---------------------------------------------------------------------------

pub(crate) mod strs {
    // Message catalog: a static line used only by one run mode (demo/selftest/port) is normal.
    #![allow(dead_code)]
    // ---- layout ----
    /// 快速失败的**语言无关**标记前缀（脚本/日志判定用，见 `src/lib.rs::fail_fast`）。
    pub(crate) const FAIL_FAST_PREFIX: &str = "FAIL-FAST:";

    pub(crate) const RULE_HEAVY: &str = "================================";
    pub(crate) const RULE_LIGHT: &str = "--------------------------------";

    // ---- milestone titles ----
    pub(crate) const TITLE: &str = "Kestrel RTOS";
    pub(crate) const M2_HOST_CLOCK_UNAVAILABLE: &str = "M2: no host reference clock on this platform; numeric timing comparison skipped (tick source is running)";
    pub(crate) const M5_TITLE: &str = "M5 fixed-priority preemptive scheduling";
    pub(crate) const M6_TITLE: &str = "M6 bounded asynchronous IPC";
    pub(crate) const SELFTEST_TITLE: &str = "Self-test suite";
    pub(crate) const M5_READY_MASK: &str = "  ready mask    : ";
    pub(crate) const PASS_LABEL: &str = "PASS";
    pub(crate) const FAIL_LABEL: &str = "FAIL";
    pub(crate) const ALL_PASSED: &str = "Verdict: all checks passed";
    pub(crate) const HAS_FAILURES: &str = "Verdict: failures present (see [FAIL] lines)";
    pub(crate) const PANIC: &str = "!! panic: firmware halted";
    pub(crate) const M1_BOOT_OK: &str = "Milestone M1: BOOT OK";
    pub(crate) const M2_CHECK_TITLE: &str = "M2 timing check";
    pub(crate) const M3_SETUP_TITLE: &str = "M3 task setup";
    pub(crate) const M3_SWITCHING: &str = "M3: switching to PSP";
    pub(crate) const M3_TCB_MISSING: &str = "M3: TCB missing, state not updated";
    pub(crate) const M3_TASK_RUNNING: &str = "M3: task is running (on PSP)";
    pub(crate) const M3_PSP_STACK_OK: &str = "M3: PSP stack OK (local lives in task stack)";
    pub(crate) const M3_PSP_STACK_SUSPECT: &str = "M3: PSP stack SUSPECT (local outside task stack)";

    // ---- diagnostic hints ----
    pub(crate) const HINT_TICK_HZ_MERGED: &str =
        "      (timer events are on time but get coalesced; see TARGET_TICK_HZ docs)";
    pub(crate) const HINT_RETEST_200HZ: &str =
        "    retest with TARGET_TICK_HZ = 200 to tell emulator limits from a config error";
    pub(crate) const HINT_CHECK_CLOCK: &str = "    otherwise check clock source / reload / platform constants";
    pub(crate) const HINT_CHECK_PENDSV: &str =
        "    check the PENDSVSET path, priorities, and whether the PendSV handler really runs";
    pub(crate) const HINT_CHECK_PSP_STACK: &str =
        "    check the initial frame layout / CONTROL.SPSEL / the stack range passed to Task::new";

    // ---- boolean verdicts ----
    pub(crate) const VERDICT_SAME: &str = "yes";
    pub(crate) const VERDICT_DIFFERENT: &str = "NO";
    pub(crate) const GUARD_OK: &str = "intact";
    pub(crate) const GUARD_OVERFLOW: &str = "OVERFLOW";

    // ---- task state names ----
    pub(crate) const STATE_DORMANT: &str = "Dormant";
    pub(crate) const STATE_READY: &str = "Ready";
    pub(crate) const STATE_RUNNING: &str = "Running";
    pub(crate) const STATE_BLOCKED: &str = "Blocked";
    pub(crate) const STATE_UNKNOWN: &str = "Unknown";

    // ---- assertion / panic messages ----
    pub(crate) const ASSERT_CLOCK_TOO_LOW: &str = "core clock is below the target tick rate";
    pub(crate) const ASSERT_RELOAD_TOO_BIG: &str = "reload value exceeds the 24-bit SysTick counter";
    pub(crate) const ASSERT_RELOAD_MIN: &str = "reload value must be at least 1";
    pub(crate) const ASSERT_PERIPHERALS_TAKEN: &str = "core peripherals already taken";
    pub(crate) const ASSERT_SP_ALIGN: &str = "initial stack frame is not 8-byte aligned";
    pub(crate) const ASSERT_FRAME_TOP: &str = "stack frame is not flush with the top of the stack";
    pub(crate) const ASSERT_FRAME_BOTTOM: &str = "stack frame extends below the bottom of the stack";
    pub(crate) const ASSERT_FRAME_DELTA: &str =
        "context is not 32 bytes below the hardware frame start";
    pub(crate) const ASSERT_TASK_INDEX: &str =
        "task registration indices must be contiguous starting at 0";
    pub(crate) const ASSERT_TASK_RETURNED: &str =
        "task entry returned, but a task must never return";
    pub(crate) const ASSERT_SVCALL_SP_ZERO: &str =
        "SVCall received a zero initial stack pointer; start_first_task was not called correctly";
    pub(crate) const ASSERT_STACK_RANGE_EMPTY: &str = "task stack range is empty";
    pub(crate) const ASSERT_CONTEXT_OUT_OF_STACK: &str = "context handle is outside the task stack";
    pub(crate) const ASSERT_PORT_NOT_INSTALLED: &str =
        "kernel port hooks missing: platform::init must call kernel::port::install first";
    pub(crate) const ASSERT_WAITER_INDEX: &str = "task index outside 32-bit waiter bitmap";
    pub(crate) const ASSERT_QUEUE_CAPACITY: &str = "queue capacity must be greater than zero";
    /// Mutex protocol assertion.
    pub(crate) const ASSERT_MUTEX_NOT_RECURSIVE: &str = "mutex is not recursive: the owning task must not lock it twice";
    /// K3: task stack guard word was overwritten (stack overflow) → fail_fast.
    pub(crate) const ASSERT_STACK_OVERFLOW: &str = "task stack overflow: stack guard word corrupted (detected on context switch, see docs/known-issues.md)";
    /// Mutex protocol assertion.
    /// K8: recursive mutex nesting depth exceeded MAX_MUTEX_NESTING.
    pub(crate) const ASSERT_MUTEX_NESTING_DEPTH: &str = "recursive mutex nesting too deep (MAX_MUTEX_NESTING exceeded)";
    pub(crate) const ASSERT_MUTEX_UNLOCK_NOT_OWNER: &str = "only the owning task may unlock this mutex";

    // ---- negative tests (./run.sh --neg <case>, see src/negative.rs) ----
    pub(crate) const NEG_TITLE: &str = "Negative test: violating the contract must fail fast (release too)";
    pub(crate) const NEG_EXPECT_HINT: &str = "  Expect: the fail-fast reason is printed and the system halts; a !!! marker and non-zero exit mean the violation went undetected";
    pub(crate) const NEG_NOT_DETECTED: &str = "!!! fail-fast NOT triggered: the violation was silently accepted (regression, see docs/known-issues.md KI-003 / KI-006)";
    pub(crate) const NEG_STEP_LOCKED: &str = "first try_lock succeeded";
    // ---- M7: MPU / MemManage ----
    pub(crate) const MEMFAULT_DETECTED: &str = "MemManage: the MPU guard caught a forbidden access (stack overrun read/write/execute); the kernel caught it and halted";
    pub(crate) const MEMFAULT_ADDR_LABEL: &str = "  faulting address MMFAR:";
    pub(crate) const MEMFAULT_NO_ADDR: &str = "  faulting address unavailable (CFSR.MMARVALID=0: stacking error or instruction access violation)";
    pub(crate) const MEMFAULT_CFSR_LABEL: &str = "  CFSR                 :";
    // KI-034: UsageFault / BusFault / HardFault diagnostics (arch/armv7m/fault.rs)
    pub(crate) const USAGE_FAULT_DETECTED: &str =
        "UsageFault: usage fault (undefined instruction / unaligned access / divide-by-zero trap / invalid state); the kernel caught it and halted";
    pub(crate) const BUS_FAULT_DETECTED: &str =
        "BusFault: bus access error (instruction fetch / data / stacking or unstacking failure); the kernel caught it and halted";
    pub(crate) const HARDFAULT_DETECTED: &str =
        "HardFault: fault that cannot be classified (or escalated from an unhandled fault); the kernel caught it and halted";
    pub(crate) const FAULT_CFSR_LABEL: &str = "  CFSR                 :";
    pub(crate) const FAULT_HFSR_LABEL: &str = "  HFSR                 :";
    pub(crate) const FAULT_DFSR_LABEL: &str = "  DFSR                 :";
    pub(crate) const FAULT_MMFAR_LABEL: &str = "  MMFAR                :";
    pub(crate) const FAULT_MMFAR_INVALID: &str = "  MMFAR                : unavailable (CFSR.MMARVALID=0)";
    pub(crate) const FAULT_BFAR_INVALID: &str = "  BFAR                 : unavailable (CFSR.BFARVALID=0)";
    pub(crate) const FAULT_BFAR_LABEL: &str = "  BFAR                 :";
    // ---- M7: RISC-V PMP / access fault ----
    pub(crate) const PMPFAULT_DETECTED: &str = "PMP guard caught a forbidden access (locked entry with R=W=X=0); the kernel caught it and halted";
    pub(crate) const PMPFAULT_ADDR_LABEL: &str = "  faulting address mtval:";
    pub(crate) const PMPFAULT_CAUSE_LABEL: &str = "  mcause               :";
    pub(crate) const NEG_MPU_NOT_ARMED: &str = "  !! MPU not enabled or the guard could not be installed";
    pub(crate) const NEG_MPU_WROTE_THROUGH: &str = "  !! the out-of-bounds write returned: MPU did not trap it (regression)";
}

// ---------------------------------------------------------------------------
// Layout of messages with placeholders
// ---------------------------------------------------------------------------

pub(crate) mod write {
    use super::*;

    pub(crate) fn TickSourceStarted(m: &TickSourceStarted, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Milestone M2: TICK SOURCE STARTED ({} Hz)", m.hz)
    }

    pub(crate) fn SampleTicks(m: &SampleTicks, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  ticks elapsed : {}", m.ticks)
    }

    pub(crate) fn HostNanos(m: &HostNanos, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  host ns       : {}", m.ns)
    }

    pub(crate) fn Period(m: &Period, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  tick period   : {} ns (target {} ns)", m.period_ns, m.target_ns)
    }

    pub(crate) fn Deviation(m: &Deviation, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  deviation     : {}.{:02}%", m.whole, m.frac)
    }

    pub(crate) fn TotalTicks(m: &TotalTicks, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  total ticks   : {}", m.ticks)
    }

    pub(crate) fn PendsvCount(m: &PendsvCount, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  PendSV count  : {}", m.pendsv)
    }

    pub(crate) fn TimingOk(m: &TimingOk, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "M2: TICK TIMING OK (deviation <= {}%)", m.percent)
    }

    pub(crate) fn TimingSuspect(m: &TimingSuspect, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "M2: TICK TIMING SUSPECT (deviation > {}%)", m.percent)
    }

    pub(crate) fn SuspectHintHz(m: &SuspectHintHz, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "    with TARGET_TICK_HZ = {} Hz this is expected on QEMU mps2-an386",
            m.hz
        )
    }

    pub(crate) fn ReschedOk(m: &ReschedOk, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "M2: RESCHEDULE PATH OK (tick={}, pendsv={})", m.tick, m.pendsv)
    }

    pub(crate) fn ReschedSuspect(m: &ReschedSuspect, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "M2: RESCHEDULE PATH SUSPECT (tick={}, pendsv={})", m.tick, m.pendsv)
    }

    pub(crate) fn StackRange(m: &StackRange, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  stack range   : {:#010x}..{:#010x} ({} B)",
            m.lower, m.upper, m.bytes
        )
    }

    pub(crate) fn InitialSp(m: &InitialSp, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  initial SP    : {:#010x}", m.sp)
    }

    pub(crate) fn Aligned8(m: &Aligned8, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  aligned to 8  : {}", m.aligned)
    }

    pub(crate) fn FramePointers(m: &FramePointers, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  ctx/hw frame  : {:#010x} / {:#010x} ({} B apart)",
            m.context,
            m.hw_sp,
            m.hw_sp.wrapping_sub(m.context)
        )
    }

    pub(crate) fn SignatureOk(m: &SignatureOk, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  R4-R11 sig    : {}", m.ok)
    }

    pub(crate) fn RestoreOk(m: &RestoreOk, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  R4-R11 restored: {}", m.ok)
    }

    pub(crate) fn TaskCount(m: &TaskCount, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  tasks         : {}", m.count)
    }

    pub(crate) fn SwitchStats(m: &SwitchStats, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  switches      : pendsv = {}, switched = {}, current = {}",
            m.pendsv, m.switches, m.current
        )
    }

    pub(crate) fn TcbInstalled(m: &TcbInstalled, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  TCB installed : {}", m.installed)
    }

    pub(crate) fn TcbSummary(m: &TcbSummary, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  TCB           : id={} name={} state={} stack={} B",
            m.id, m.name, m.state, m.stack_bytes
        )
    }

    pub(crate) fn TcbCrosscheck(m: &TcbCrosscheck, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verdict = if m.same { strs::VERDICT_SAME } else { strs::VERDICT_DIFFERENT };
        write!(f, "  tcb crosscheck: {}", verdict)
    }

    pub(crate) fn MspBefore(m: &MspBefore, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  MSP before    : {:#010x}", m.msp)
    }

    pub(crate) fn ThreadPsp(m: &ThreadPsp, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  thread on PSP : {}", m.on_psp)
    }

    pub(crate) fn Psp(m: &Psp, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  PSP           : {:#010x}", m.psp)
    }

    pub(crate) fn Msp(m: &Msp, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  MSP           : {:#010x}", m.msp)
    }

    pub(crate) fn LocalAddr(m: &LocalAddr, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  local address : {:#010x}", m.addr)
    }

    pub(crate) fn LocalInStack(m: &LocalInStack, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  local in stack: {}", m.inside)
    }

    pub(crate) fn StacksDistinct(m: &StacksDistinct, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  distinct MSP  : {}", m.distinct)
    }

    pub(crate) fn TaskReport(m: &TaskReport, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let guard = if m.guard_ok { strs::GUARD_OK } else { strs::GUARD_OVERFLOW };
        write!(
            f,
            "{}: tick = {}, ms = {}, pendsv = {}, switched = {}, psp = {:#010x}, stack = {}/{} words, guard {}",
            m.task, m.tick, m.millis, m.pendsv, m.switches, m.psp, m.used_words, m.cap_words, guard
        )
    }

    pub(crate) fn ArchName(m: &ArchName, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Architecture: {}", m.name)
    }

    pub(crate) fn TaskLine(m: &TaskLine, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  [{}] {} priority {} state {}",
            m.index, m.name, m.priority, m.state
        )
    }

    pub(crate) fn NegCaseLine(m: &NegCaseLine, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  case         : {}", m.case)
    }

    pub(crate) fn NegMpuGuard(m: &NegMpuGuard, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  MPU regions={} guard armed={}", m.regions, m.armed)
    }

    pub(crate) fn NegStep(m: &NegStep, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  {} : {}", m.label, m.ok)
    }

    pub(crate) fn SelftestResult(m: &SelftestResult, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verdict = if m.ok { strs::PASS_LABEL } else { strs::FAIL_LABEL };
        write!(f, "  [{}] {}", verdict, m.name)
    }

    pub(crate) fn SelftestSummary(m: &SelftestSummary, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  selftest      : {}/{} passed", m.passed, m.total)
    }

    pub(crate) fn RrCounts(m: &RrCounts, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  round-robin   : A={} B={}, {} switches in window",
            m.a, m.b, m.switches
        )
    }

    pub(crate) fn QueueStats(m: &QueueStats, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  queue stats   : sent {} / received {} / full {}",
            m.sent, m.received, m.full
        )
    }

    pub(crate) fn TickChannelStats(m: &TickChannelStats, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  tick channel  : got {} / dropped {}", m.got, m.drops)
    }

    pub(crate) fn DelayAccuracy(m: &DelayAccuracy, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  delay accuracy: {} ticks (expected {})", m.waited, m.expected)
    }

    pub(crate) fn IpcMessage(m: &IpcMessage, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  IPC message   : value {} (sent {} / received {})",
            m.value, m.sent, m.received
        )
    }
}
