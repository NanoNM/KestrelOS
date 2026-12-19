//! 中文文本。
//!
//! # 这个文件负责什么
//!
//! 只负责"字"：所有给人看的中文字面量、以及每条带占位符消息的排版方式。
//! 消息的**字段集合**在 `text/mod.rs` 定义，本文件不重复声明结构体——因此
//! 两种语言的字段永远一致，翻译时只需决定"哪些字段出现、按什么顺序、加什么修饰"。
//!
//! # 排版约定
//!
//! 本项目的中文日志用**东亚字符全角对齐**：标签后的冒号前后各留空格，靠增加
//! 空格数让值列对齐（终端里中文字符占两列）。改这些空格不影响语义，但会让
//! 上一次的验收输出无法逐字节 diff，改完必须重跑 [`crate::main`] 的基线核对。
//!
//! # 修复建议类文本为什么是常量而不是消息
//!
//! "可疑"分支下面的建议行没有占位符，用 `&'static str` 即可，省掉一层
//! `Display` 间接。有占位符的才需要结构体（原因见 `text/mod.rs` 模块文档）。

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
// 静态行与断言消息
// ---------------------------------------------------------------------------

pub(crate) mod strs {
    // 消息目录：某条静态文本只在某一种运行模式（演示/自测/某端口）里被引用是正常的，
    // 这里统一允许，不为未使用的译文产生噪声警告。
    #![allow(dead_code)]
    // ---- 版面 ----
    /// 快速失败的**语言无关**标记前缀（脚本/日志判定用，见 `src/lib.rs::fail_fast`）。
    pub(crate) const FAIL_FAST_PREFIX: &str = "FAIL-FAST:";

    /// 章节大标题的分隔线。
    pub(crate) const RULE_HEAVY: &str = "================================";
    /// 小节之间的分隔线。
    pub(crate) const RULE_LIGHT: &str = "--------------------------------";

    // ---- 里程碑标题 ----
    pub(crate) const TITLE: &str = "Kestrel RTOS";
    pub(crate) const M2_HOST_CLOCK_UNAVAILABLE: &str = "M2：本平台无宿主参考时钟，跳过时序数值对比（节拍源已启动）";
    pub(crate) const M5_TITLE: &str = "M5 固定优先级抢占调度";
    pub(crate) const M6_TITLE: &str = "M6 有界异步 IPC";
    pub(crate) const SELFTEST_TITLE: &str = "自测套件";
    pub(crate) const M5_READY_MASK: &str = "  就绪位图     : ";
    pub(crate) const PASS_LABEL: &str = "通过";
    pub(crate) const FAIL_LABEL: &str = "失败";
    pub(crate) const ALL_PASSED: &str = "自测结论：全部通过";
    pub(crate) const HAS_FAILURES: &str = "自测结论：存在失败项，见上方 [失败] 行";
    pub(crate) const PANIC: &str = "!! panic：固件停机";
    pub(crate) const M1_BOOT_OK: &str = "里程碑 M1：启动成功";
    pub(crate) const M2_CHECK_TITLE: &str = "M2 计时校验";
    pub(crate) const M3_SETUP_TITLE: &str = "M3 任务建立";
    pub(crate) const M3_SWITCHING: &str = "M3：正在切换到 PSP";
    pub(crate) const M3_TCB_MISSING: &str = "M3：TCB 缺失，状态未更新";
    pub(crate) const M3_TASK_RUNNING: &str = "M3：任务已运行（在 PSP 上）";
    pub(crate) const M3_PSP_STACK_OK: &str = "M3：PSP 栈正常（局部变量位于任务栈内）";
    pub(crate) const M3_PSP_STACK_SUSPECT: &str = "M3：PSP 栈可疑（局部变量不在任务栈内）";

    // ---- 诊断建议 ----
    pub(crate) const HINT_TICK_HZ_MERGED: &str =
        "      （定时器事件本身准时，但会被合并；详见 TARGET_TICK_HZ 的文档）";
    pub(crate) const HINT_RETEST_200HZ: &str =
        "    改用 TARGET_TICK_HZ = 200 复测，可区分是模拟器上限还是配置错误";
    pub(crate) const HINT_CHECK_CLOCK: &str = "    否则请检查时钟源 / 重装值 / 平台常量";
    pub(crate) const HINT_CHECK_PENDSV: &str =
        "    请检查 PENDSVSET 路径、优先级，以及 PendSV 处理函数是否真的运行";
    pub(crate) const HINT_CHECK_PSP_STACK: &str =
        "    请检查初始栈帧布局 / CONTROL.SPSEL / 传给 Task::new 的栈范围";

    // ---- 布尔值的文字形式 ----
    /// TCB 交叉核对一致。
    pub(crate) const VERDICT_SAME: &str = "一致";
    /// TCB 交叉核对不一致。
    pub(crate) const VERDICT_DIFFERENT: &str = "不一致";
    /// 栈底哨兵完好。
    pub(crate) const GUARD_OK: &str = "完好";
    /// 栈底哨兵被覆盖（栈溢出）。
    pub(crate) const GUARD_OVERFLOW: &str = "溢出";

    // ---- 任务状态名（由 main 把内核枚举映射到这些常量）----
    pub(crate) const STATE_DORMANT: &str = "休眠";
    pub(crate) const STATE_READY: &str = "就绪";
    pub(crate) const STATE_RUNNING: &str = "运行";
    pub(crate) const STATE_BLOCKED: &str = "阻塞";
    /// 状态字段内容无法识别（内存被破坏时的退化显示）。
    pub(crate) const STATE_UNKNOWN: &str = "未知";

    // ---- 断言与 panic 消息 ----
    //
    // 约束：`const fn` 里的断言只能用 `&'static str`（见 text/mod.rs 模块文档）。
    /// `reload_value`：核心时钟低于目标节拍频率。
    pub(crate) const ASSERT_CLOCK_TOO_LOW: &str = "核心时钟低于目标节拍频率";
    /// `reload_value`：重装值超出 24 位计数器。
    pub(crate) const ASSERT_RELOAD_TOO_BIG: &str = "重装值超出 SysTick 24 位计数器范围";
    /// `reload_value`：重装值必须至少为 1。
    pub(crate) const ASSERT_RELOAD_MIN: &str = "重装值必须至少为 1";
    /// 上下文与硬件帧起点的偏移不等于软件帧字数。
    pub(crate) const ASSERT_FRAME_DELTA: &str = "context 与硬件帧起点的偏移不是 32 字节";
    /// 任务注册顺序必须从 0 开始连续。
    pub(crate) const ASSERT_TASK_INDEX: &str = "任务注册下标必须从 0 开始连续";
    /// 核心外设被第二次取走。
    pub(crate) const ASSERT_PERIPHERALS_TAKEN: &str = "核心外设已被取走";
    /// 初始栈帧未按 8 字节对齐。
    pub(crate) const ASSERT_SP_ALIGN: &str = "初始栈帧未按 8 字节对齐";
    /// 栈帧没有紧贴栈顶。
    pub(crate) const ASSERT_FRAME_TOP: &str = "栈帧没有紧贴栈顶";
    /// 栈帧越过栈底。
    pub(crate) const ASSERT_FRAME_BOTTOM: &str = "栈帧越过栈底";
    /// 任务入口意外返回。
    pub(crate) const ASSERT_TASK_RETURNED: &str = "任务入口函数返回了，但任务必须是永不返回的";
    /// SVCall 拿到的初始栈指针为 0。
    pub(crate) const ASSERT_SVCALL_SP_ZERO: &str =
        "SVCall 拿到的初始栈指针为 0，start_first_task 未被正确调用";
    /// 任务栈范围为空。
    pub(crate) const ASSERT_STACK_RANGE_EMPTY: &str = "任务栈范围为空";
    /// 上下文句柄不在任务栈范围内。
    pub(crate) const ASSERT_CONTEXT_OUT_OF_STACK: &str = "上下文句柄不在任务栈范围内";
    /// 内核在端口钩子安装之前就想切换/进临界区。
    pub(crate) const ASSERT_PORT_NOT_INSTALLED: &str =
        "内核端口钩子未安装：platform::init 必须先调用 kernel::port::install";
    /// 等待者下标超出 32 位等待位图。
    pub(crate) const ASSERT_WAITER_INDEX: &str = "任务下标超出 32 位等待位图";
    /// 队列容量必须大于 0。
    pub(crate) const ASSERT_QUEUE_CAPACITY: &str = "队列容量必须大于 0";
    /// Mutex protocol assertion.
    pub(crate) const ASSERT_MUTEX_NOT_RECURSIVE: &str = "互斥锁非递归：同一任务不能重复加锁";
    /// K3：切换时发现任务栈底哨兵被破坏（栈溢出）→ fail_fast。
    pub(crate) const ASSERT_STACK_OVERFLOW: &str = "任务栈溢出：任务栈底哨兵被破坏（在上下文切换时检测到，见 docs/known-issues.md）";
    /// Mutex protocol assertion.
    /// K8：递归互斥锁的嵌套层数超过 MAX_MUTEX_NESTING。
    pub(crate) const ASSERT_MUTEX_NESTING_DEPTH: &str = "递归互斥锁嵌套层数超过上限（MAX_MUTEX_NESTING）";
    pub(crate) const ASSERT_MUTEX_UNLOCK_NOT_OWNER: &str = "只有互斥锁的持有者才能解锁";

    // ---- 负向测试（./run.sh --neg <case>，见 src/negative.rs）----
    pub(crate) const NEG_TITLE: &str = "负向测试：违反契约必须快速失败（release 同样生效）";
    pub(crate) const NEG_EXPECT_HINT: &str = "  预期：下面打印快速失败原因后立即停机；若违约未被检测到则打印 !!! 标记并以非零码退出";
    pub(crate) const NEG_NOT_DETECTED: &str = "!!! 未触发快速失败：违约被静默接受（回归，见 docs/known-issues.md KI-003 / KI-006）";
    pub(crate) const NEG_STEP_LOCKED: &str = "  第一次 try_lock 成功";
    // ---- M7：MPU / MemManage ----
    pub(crate) const MEMFAULT_DETECTED: &str = "MemManage：MPU 护栏拦截了越权访问（栈越界写/读/执行），内核已捕获并停机";
    pub(crate) const MEMFAULT_ADDR_LABEL: &str = "  出错地址 MMFAR:";
    pub(crate) const MEMFAULT_NO_ADDR: &str = "  出错地址不可用（CFSR.MMARVALID=0：栈压入失败或取指故障）";
    pub(crate) const MEMFAULT_CFSR_LABEL: &str = "  CFSR          :";
    // KI-034：UsageFault / BusFault / HardFault 诊断（arch/armv7m/fault.rs）
    pub(crate) const USAGE_FAULT_DETECTED: &str =
        "UsageFault：用法故障（未定义指令 / 非对齐访问 / 除零陷阱 / 非法状态等），内核已捕获并停机";
    pub(crate) const BUS_FAULT_DETECTED: &str =
        "BusFault：总线访问错误（取指 / 数据 / 栈压入或弹出失败），内核已捕获并停机";
    pub(crate) const HARDFAULT_DETECTED: &str =
        "HardFault：无法细分的故障（或由未处理的故障升级而来），内核已捕获并停机";
    pub(crate) const FAULT_CFSR_LABEL: &str = "  CFSR          :";
    pub(crate) const FAULT_HFSR_LABEL: &str = "  HFSR          :";
    pub(crate) const FAULT_DFSR_LABEL: &str = "  DFSR          :";
    pub(crate) const FAULT_MMFAR_LABEL: &str = "  MMFAR         :";
    pub(crate) const FAULT_MMFAR_INVALID: &str = "  MMFAR         : 不可用（CFSR.MMARVALID=0）";
    pub(crate) const FAULT_BFAR_INVALID: &str = "  BFAR          : 不可用（CFSR.BFARVALID=0）";
    pub(crate) const FAULT_BFAR_LABEL: &str = "  BFAR          :";
    // ---- M7：RISC-V PMP / access fault ----
    pub(crate) const PMPFAULT_DETECTED: &str = "PMP 护栏拦截了越权访问（条目已锁定且 R=W=X=0），内核已捕获并停机";
    pub(crate) const PMPFAULT_ADDR_LABEL: &str = "  出错地址 mtval:";
    pub(crate) const PMPFAULT_CAUSE_LABEL: &str = "  mcause        :";
    pub(crate) const NEG_MPU_NOT_ARMED: &str = "  !! MPU 未使能或护栏安装失败";
    pub(crate) const NEG_MPU_WROTE_THROUGH: &str = "  !! 越界写竟然成功返回：MPU 没有拦截（回归）";
}

// ---------------------------------------------------------------------------
// 带占位符消息的排版
// ---------------------------------------------------------------------------

pub(crate) mod write {
    use super::*;

    pub(crate) fn TickSourceStarted(m: &TickSourceStarted, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "里程碑 M2：节拍源已启动（{} Hz）", m.hz)
    }

    pub(crate) fn SampleTicks(m: &SampleTicks, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  经过节拍数   : {}", m.ticks)
    }

    pub(crate) fn HostNanos(m: &HostNanos, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  宿主纳秒数   : {}", m.ns)
    }

    pub(crate) fn Period(m: &Period, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  节拍周期     : {} ns（目标 {} ns）", m.period_ns, m.target_ns)
    }

    pub(crate) fn Deviation(m: &Deviation, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  偏差         : {}.{:02}%", m.whole, m.frac)
    }

    pub(crate) fn TotalTicks(m: &TotalTicks, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  累计节拍数   : {}", m.ticks)
    }

    pub(crate) fn PendsvCount(m: &PendsvCount, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  PendSV 次数  : {}", m.pendsv)
    }

    pub(crate) fn TimingOk(m: &TimingOk, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "M2：节拍时序正常（偏差 <= {}%）", m.percent)
    }

    pub(crate) fn TimingSuspect(m: &TimingSuspect, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "M2：节拍时序可疑（偏差 > {}%）", m.percent)
    }

    pub(crate) fn SuspectHintHz(m: &SuspectHintHz, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "    若 TARGET_TICK_HZ 为 {} Hz，这在 QEMU mps2-an386 上是预期现象",
            m.hz
        )
    }

    pub(crate) fn ReschedOk(m: &ReschedOk, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "M2：重调度路径正常（tick={}, pendsv={}）", m.tick, m.pendsv)
    }

    pub(crate) fn ReschedSuspect(m: &ReschedSuspect, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "M2：重调度路径可疑（tick={}, pendsv={}）", m.tick, m.pendsv)
    }

    pub(crate) fn StackRange(m: &StackRange, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  栈范围       : {:#010x}..{:#010x}（{} B）",
            m.lower, m.upper, m.bytes
        )
    }

    pub(crate) fn InitialSp(m: &InitialSp, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  初始 SP      : {:#010x}", m.sp)
    }

    pub(crate) fn Aligned8(m: &Aligned8, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  8 字节对齐   : {}", m.aligned)
    }

    pub(crate) fn FramePointers(m: &FramePointers, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  上下文/硬件帧: {:#010x} / {:#010x}（相差 {} B）",
            m.context,
            m.hw_sp,
            m.hw_sp.wrapping_sub(m.context)
        )
    }

    pub(crate) fn SignatureOk(m: &SignatureOk, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  R4–R11 特征值: {}", m.ok)
    }

    pub(crate) fn RestoreOk(m: &RestoreOk, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  R4–R11 已恢复: {}", m.ok)
    }

    pub(crate) fn TaskCount(m: &TaskCount, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  已注册任务数 : {}", m.count)
    }

    pub(crate) fn SwitchStats(m: &SwitchStats, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  切换统计     : pendsv = {}, 切换 = {}, 当前任务 = {}",
            m.pendsv, m.switches, m.current
        )
    }

    pub(crate) fn TcbInstalled(m: &TcbInstalled, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  TCB 已安装   : {}", m.installed)
    }

    pub(crate) fn TcbSummary(m: &TcbSummary, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  TCB          : id={} name={} state={} stack={} B",
            m.id, m.name, m.state, m.stack_bytes
        )
    }

    pub(crate) fn TcbCrosscheck(m: &TcbCrosscheck, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verdict = if m.same { strs::VERDICT_SAME } else { strs::VERDICT_DIFFERENT };
        write!(f, "  TCB 交叉核对 : {}", verdict)
    }

    pub(crate) fn MspBefore(m: &MspBefore, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  切换前 MSP   : {:#010x}", m.msp)
    }

    pub(crate) fn ThreadPsp(m: &ThreadPsp, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  线程使用 PSP : {}", m.on_psp)
    }

    pub(crate) fn Psp(m: &Psp, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  PSP          : {:#010x}", m.psp)
    }

    pub(crate) fn Msp(m: &Msp, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  MSP          : {:#010x}", m.msp)
    }

    pub(crate) fn LocalAddr(m: &LocalAddr, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  局部变量地址 : {:#010x}", m.addr)
    }

    pub(crate) fn LocalInStack(m: &LocalInStack, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  变量在栈内   : {}", m.inside)
    }

    pub(crate) fn StacksDistinct(m: &StacksDistinct, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  双栈已分离   : {}", m.distinct)
    }

    pub(crate) fn TaskReport(m: &TaskReport, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let guard = if m.guard_ok { strs::GUARD_OK } else { strs::GUARD_OVERFLOW };
        write!(
            f,
            "{}：tick = {}, 毫秒 = {}, pendsv = {}, 切换 = {}, psp = {:#010x}, 栈用量 = {}/{} 字, 哨兵 {}",
            m.task, m.tick, m.millis, m.pendsv, m.switches, m.psp, m.used_words, m.cap_words, guard
        )
    }

    pub(crate) fn ArchName(m: &ArchName, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "架构：{}", m.name)
    }

    pub(crate) fn TaskLine(m: &TaskLine, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  [{}] {} 优先级 {} 状态 {}",
            m.index, m.name, m.priority, m.state
        )
    }

    pub(crate) fn NegCaseLine(m: &NegCaseLine, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  用例         : {}", m.case)
    }

    pub(crate) fn NegMpuGuard(m: &NegMpuGuard, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  MPU 区域数={} 护栏已安装={}", m.regions, m.armed)
    }

    pub(crate) fn NegStep(m: &NegStep, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  {} : {}", m.label, m.ok)
    }

    pub(crate) fn SelftestResult(m: &SelftestResult, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verdict = if m.ok { strs::PASS_LABEL } else { strs::FAIL_LABEL };
        write!(f, "  [{}] {}", verdict, m.name)
    }

    pub(crate) fn SelftestSummary(m: &SelftestSummary, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  自测结果     : {}/{} 通过", m.passed, m.total)
    }

    pub(crate) fn RrCounts(m: &RrCounts, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  轮转观测     : A={} B={}，窗口内切换 {} 次",
            m.a, m.b, m.switches
        )
    }

    pub(crate) fn QueueStats(m: &QueueStats, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  队列统计     : 发送 {} / 接收 {} / 满 {}",
            m.sent, m.received, m.full
        )
    }

    pub(crate) fn TickChannelStats(m: &TickChannelStats, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  节拍通道     : 取出 {} / 丢弃 {}", m.got, m.drops)
    }

    pub(crate) fn DelayAccuracy(m: &DelayAccuracy, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  延时精度     : 实测 {} tick（期望 {}）", m.waited, m.expected)
    }

    pub(crate) fn IpcMessage(m: &IpcMessage, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "  IPC 消息     : 值 {}（累计发送 {} / 接收 {}）",
            m.value, m.sent, m.received
        )
    }
}
