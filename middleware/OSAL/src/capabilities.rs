//! 适配器的能力声明。
//!
//! 指南 §4.2 要求"可选能力必须明确声明；不支持的能力不得伪装成已支持"。本模块是
//! 这条要求的落地：适配器必须通过 [`CapabilityOps::capabilities`] 描述自己支持什么，
//! 并且该声明必须与运行时行为一致（[`crate::conformance::audit`] 做机械检查）。
//!
//! # 判定规则
//!
//! 1. 声明了某标志 ⇒ 对应接口必须**可用**（失败只能是参数/资源/超时类原因，
//!    不能返回 [`crate::OsalError::NotSupported`]）；
//! 2. 没声明 ⇒ 对应接口**必须**返回 [`crate::OsalError::NotSupported`]；
//! 3. [`Capabilities::MANDATORY`] 必须全部声明；缺失属于适配器缺陷，不是"移植差异"；
//! 4. 能力声明在运行期不变（创建后恒定的常量），不随当前任务/上下文改变。

/// 能力标志集合（bit set）。
///
/// 每个常量是一个单比特标志；集合运算用 [`Capabilities::union`] /
/// [`Capabilities::contains`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Capabilities(u32);

impl Capabilities {
    /// 空集合。
    pub const NONE: Self = Self(0);

    // ---- 必须分组（MANDATORY）----

    /// 任务创建：`TaskOps::task_create`。
    pub const TASK: Self = Self(1 << 0);

    /// 可用的单调时钟：`TimeOps::now` 返回单调不减的时间戳。
    pub const TIME_MONOTONIC: Self = Self(1 << 1);

    /// 可阻塞的延时：`TimeOps::delay` / `TimeOps::delay_until`（任务上下文）。
    pub const TIME_DELAY: Self = Self(1 << 2);

    /// 临界区与上下文判别：`CriticalOps::critical` / `CriticalOps::in_isr`。
    pub const CRITICAL: Self = Self(1 << 3);

    /// 诊断日志输出：`DiagnosticsOps::log`。
    pub const DIAG_LOG: Self = Self(1 << 4);

    // ---- 可选分组 ----

    /// 删除/终止其它任务：`TaskOps::task_delete`。
    pub const TASK_EXTERNAL_DELETE: Self = Self(1 << 5);

    /// 运行期修改任务优先级：`TaskOps::task_set_priority`。
    pub const TASK_PRIORITY_SET: Self = Self(1 << 6);

    /// 互斥锁（含 `mutex_lock`/`mutex_unlock`）。
    pub const MUTEX: Self = Self(1 << 7);

    /// 互斥锁带优先级继承（防止优先级反转的 OS 保护机制）。
    ///
    /// 声明为不支持时，Middleware **不得**依赖优先级继承来保证时序。
    pub const MUTEX_PRIORITY_INHERITANCE: Self = Self(1 << 8);

    /// 计数信号量。
    pub const SEMAPHORE: Self = Self(1 << 9);

    /// 事件组（位掩码等待）。
    pub const EVENT: Self = Self(1 << 10);

    /// 消息队列（含阻塞收发）。
    pub const IPC: Self = Self(1 << 11);

    /// 队列可在 ISR 中做非阻塞发送/接收（阻塞类调用永远禁止在 ISR 使用）。
    pub const IPC_FROM_ISR: Self = Self(1 << 12);

    /// 队列支持"关闭"语义（唤醒全部等待者，后续操作返回 `Closed`）。
    pub const IPC_CLOSE: Self = Self(1 << 13);

    /// 动态内存分配：`MemoryOps::alloc` / `MemoryOps::free`。
    pub const MEMORY: Self = Self(1 << 14);

    /// 任务枚举与每任务状态快照：`DiagnosticsOps::tasks` / `task_info`。
    pub const DIAG_TASKS: Self = Self(1 << 15);

    /// 解析 OS 内部任务（空闲任务、系统守护任务）的名称与状态。
    ///
    /// 只在不支持 `DIAG_TASKS` 时有意义：若 OS 暴露了内部任务，卫生监控（M5）能发现
    /// "系统守护任务没在跑"这类故障。
    pub const DIAG_INTERNAL_TASKS: Self = Self(1 << 16);

    /// 目标平台支持 64 位原子操作（`core::sync::atomic::AtomicU64` 在该目标上是真原子）。
    ///
    /// 注意：这是 **目标平台属性**，不是适配器的实现选择；适配器必须如实上报，
    /// 因为 32 位 MCU 上 `AtomicU64` 可能退化为非原子或不存在。OSAL 自身不依赖 64 位原子。
    pub const ATOMIC_U64: Self = Self(1 << 17);

    /// 上下文判别可信：`CriticalOps::in_isr` 能真正区分中断/任务上下文。
    ///
    /// 未声明时必须恒返回 `false`（"不知道"不能冒充"不在中断里"），Middleware 也就
    /// **不得**依赖 `in_isr` 来判断该走阻塞还是非阻塞路径。KestrelOS 的 ARM 端口注册了
    /// 判别钩子（可信），RISC-V 端口当前未注册（不可信）——见 `design.md` §7.2。
    pub const ISR_CONTEXT_DETECT: Self = Self(1 << 18);

    /// 必须声明的能力集合。
    ///
    /// 理由：中东层的任一模块（消息总线/工作队列/参数/健康监控）都至少需要任务、
    /// 单调时间、延时、临界区和日志输出；缺其中任何一项，OSAL 契约无法提供
    /// "可预测的最小可用集合"。
    pub const MANDATORY: Self = Self(
        Self::TASK.0 | Self::TIME_MONOTONIC.0 | Self::TIME_DELAY.0 | Self::CRITICAL.0 | Self::DIAG_LOG.0,
    );

    /// 由原始位图构造（适配器/测试用）。
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// 原始位图。
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// 并集。
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// 是否包含 `flag` 中的**全部**标志。
    pub const fn contains(self, flag: Self) -> bool {
        self.0 & flag.0 == flag.0
    }

    /// 是否包含 `flag` 中的**任一**标志。
    pub const fn intersects(self, flag: Self) -> bool {
        self.0 & flag.0 != 0
    }

    /// `required` 中缺失的标志（缺失为空表示已满足）。
    pub const fn missing(self, required: Self) -> Self {
        Self(required.0 & !self.0)
    }

    /// 是否为空集合。
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl core::ops::BitOr for Capabilities {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

impl core::ops::BitOrAssign for Capabilities {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// 适配器能力声明接口。
///
/// 所有 OSAL 能力接口的 trait 都各不相同，但**每个适配器都必须实现本 trait**——
/// 它是"这个适配器到底支持什么"的唯一权威回答。
pub trait CapabilityOps {
    /// 返回本适配器支持的能力集合；必须恒定，且与各接口的运行时行为一致。
    fn capabilities(&self) -> Capabilities;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_operations() {
        let caps = Capabilities::TASK | Capabilities::MUTEX;
        assert!(caps.contains(Capabilities::TASK));
        assert!(caps.contains(Capabilities::TASK | Capabilities::MUTEX));
        assert!(!caps.contains(Capabilities::TASK | Capabilities::SEMAPHORE));
        assert!(caps.intersects(Capabilities::MUTEX | Capabilities::EVENT));
        assert!(!caps.intersects(Capabilities::EVENT));
        assert!(Capabilities::NONE.is_empty());
        assert!(!caps.is_empty());
    }

    #[test]
    fn missing_reports_required_gap() {
        let caps = Capabilities::TASK | Capabilities::TIME_MONOTONIC;
        let missing = caps.missing(Capabilities::MANDATORY);
        assert!(!missing.contains(Capabilities::TASK));
        assert!(missing.contains(Capabilities::CRITICAL));
        assert_eq!(
            missing.bits(),
            Capabilities::MANDATORY.bits() & !caps.bits()
        );
        assert!(Capabilities::MANDATORY.missing(Capabilities::MANDATORY).is_empty());
    }

    #[test]
    fn mandatory_set_matches_documented_members() {
        let expected = Capabilities::TASK
            | Capabilities::TIME_MONOTONIC
            | Capabilities::TIME_DELAY
            | Capabilities::CRITICAL
            | Capabilities::DIAG_LOG;
        assert_eq!(Capabilities::MANDATORY, expected);
    }

    #[test]
    fn all_flags_are_distinct_bits() {
        let flags = [
            Capabilities::TASK,
            Capabilities::TIME_MONOTONIC,
            Capabilities::TIME_DELAY,
            Capabilities::CRITICAL,
            Capabilities::DIAG_LOG,
            Capabilities::TASK_EXTERNAL_DELETE,
            Capabilities::TASK_PRIORITY_SET,
            Capabilities::MUTEX,
            Capabilities::MUTEX_PRIORITY_INHERITANCE,
            Capabilities::SEMAPHORE,
            Capabilities::EVENT,
            Capabilities::IPC,
            Capabilities::IPC_FROM_ISR,
            Capabilities::IPC_CLOSE,
            Capabilities::MEMORY,
            Capabilities::DIAG_TASKS,
            Capabilities::DIAG_INTERNAL_TASKS,
            Capabilities::ATOMIC_U64,
            Capabilities::ISR_CONTEXT_DETECT,
        ];
        let mut seen = 0u32;
        for f in flags {
            assert_eq!(f.bits().count_ones(), 1, "{:?}", f);
            assert_eq!(seen & f.bits(), 0, "duplicate bit for {:?}", f);
            seen |= f.bits();
        }
    }
}
