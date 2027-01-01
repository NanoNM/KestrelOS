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
//! 4. 能力声明在运行期不变（创建后恒定的常量），不随当前任务/上下文改变；
//! 5. **依赖闭合**：声明某能力必须同时声明它在 [`Capabilities::DEPENDENCIES`] 里的
//!    前置能力（例：`IPC_CLOSE` 需要 `IPC`、`MUTEX_PRIORITY_INHERITANCE` 需要 `MUTEX`）；
//!    违规由 [`Capabilities::dependency_violations`] 报告，并由
//!    [`crate::conformance::audit`] 逐次检查。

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
    ///
    /// 依赖 [`Capabilities::IPC`]；与 [`Capabilities::IPC_DELETE`] 互不蕴含。
    pub const IPC_CLOSE: Self = Self(1 << 13);

    /// 队列支持"删除"语义（`IpcOps::queue_delete` 释放适配器对象）。
    ///
    /// 依赖 [`Capabilities::IPC`]；与 [`Capabilities::IPC_CLOSE`] 互不蕴含：关闭只是
    /// 让队列不再传递消息（句柄仍有效），删除是回收对象（句柄随之失效）。
    /// 静态分配队列的 OS（如 KestrelOS）只能关闭、不能删除 ⇒ 只声明 `IPC_CLOSE`。
    pub const IPC_DELETE: Self = Self(1 << 19);

    /// 动态内存分配：`MemoryOps::alloc` / `MemoryOps::free`。
    pub const MEMORY: Self = Self(1 << 14);

    /// 任务枚举与每任务状态快照：`DiagnosticsOps::tasks` / `task_info`。
    pub const DIAG_TASKS: Self = Self(1 << 15);

    /// 解析 OS 内部任务（空闲任务、系统守护任务）的名称与状态。
    ///
    /// 这是 [`Capabilities::DIAG_TASKS`] 的**加强能力**（依赖 `DIAG_TASKS`）：在已能枚举
    /// 任务的基础上，进一步把 OS 内部任务也暴露出来，使卫生监控（M5）能发现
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

    /// 能力依赖表：`(能力, 前置能力)`——声明前者必须同时声明后者。
    ///
    /// 这是**唯一**的依赖来源：规范（`design.md` §6.1/§6.2）、审计
    /// （[`crate::conformance::audit`]）与适配器都只认这张表，不再另行维护。
    ///
    /// 注意：`IPC_FROM_ISR` 不依赖 `ISR_CONTEXT_DETECT`——"队列有 ISR 安全的非阻塞路径"
    /// 与"能判别当前是否在 ISR"是两件事（例：KestrelOS RISC-V 端口没有判别钩子，
    /// 但内核确实有 ISR 安全的 `try_send`）。二者只是建议一致，不是硬依赖。
    pub const DEPENDENCIES: &'static [(Self, Self)] = &[
        (Self::IPC_CLOSE, Self::IPC),
        (Self::IPC_FROM_ISR, Self::IPC),
        (Self::IPC_DELETE, Self::IPC),
        (Self::MUTEX_PRIORITY_INHERITANCE, Self::MUTEX),
        (Self::DIAG_INTERNAL_TASKS, Self::DIAG_TASKS),
        (Self::TASK_PRIORITY_SET, Self::TASK),
        (Self::TASK_EXTERNAL_DELETE, Self::TASK),
    ];

    /// 返回"已声明但缺少前置能力"的标志集合；空集合表示依赖闭合。
    ///
    /// 适配器开发者可用它自检；[`crate::conformance::audit`] 也用它做机械检查。
    pub fn dependency_violations(self) -> Self {
        let mut violations = 0u32;
        for &(capability, required) in Self::DEPENDENCIES {
            if self.contains(capability) && !self.contains(required) {
                violations |= capability.0;
            }
        }
        Self(violations)
    }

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
        let mut seen = 0u32;
        for &f in ALL_FLAGS {
            assert_eq!(f.bits().count_ones(), 1, "{:?}", f);
            assert_eq!(seen & f.bits(), 0, "duplicate bit for {:?}", f);
            seen |= f.bits();
        }
        // 新增能力却忘记加进 ALL_FLAGS 时这里会红：MANDATORY 与依赖表里的标志都必须被覆盖。
        let covered = all_known_flags();
        assert!(covered.contains(Capabilities::MANDATORY));
        for &(capability, required) in Capabilities::DEPENDENCIES {
            assert!(
                covered.contains(capability),
                "DEPENDENCIES capability missing from ALL_FLAGS: {capability:?}"
            );
            assert!(
                covered.contains(required),
                "DEPENDENCIES prerequisite missing from ALL_FLAGS: {required:?}"
            );
        }
    }

    /// 依赖表必须与规范（`design.md` §6.1）完全一致。
    #[test]
    fn dependency_table_matches_documented_relations() {
        let expected = [
            (Capabilities::IPC_CLOSE, Capabilities::IPC),
            (Capabilities::IPC_FROM_ISR, Capabilities::IPC),
            (Capabilities::IPC_DELETE, Capabilities::IPC),
            (Capabilities::MUTEX_PRIORITY_INHERITANCE, Capabilities::MUTEX),
            (Capabilities::DIAG_INTERNAL_TASKS, Capabilities::DIAG_TASKS),
            (Capabilities::TASK_PRIORITY_SET, Capabilities::TASK),
            (Capabilities::TASK_EXTERNAL_DELETE, Capabilities::TASK),
        ];
        assert_eq!(Capabilities::DEPENDENCIES, &expected);
    }

    /// 每条依赖都能**独立**检出：构造只声明该能力（不带任何其它能力）的集合，
    /// 避免依赖 `MANDATORY` 里的 `TASK` 让 `TASK_*` 两条关系假通过。
    ///
    /// 自依赖（`cap == required`）也会被这里的第一条断言抓住：此时前置已满足，
    /// `violations` 为空。依赖表是否只引用已知标志由 `all_flags_are_distinct_bits`
    /// 的覆盖核对守住（每个表内标志都必须出现在 `ALL_FLAGS` 中）。
    #[test]
    fn each_dependency_is_detected_independently() {
        for &(capability, required) in Capabilities::DEPENDENCIES {
            // 只声明这一个能力 ⇒ 它的前置能力必然缺失。
            let only_capability = Capabilities::from_bits(capability.bits());
            let violations = only_capability.dependency_violations();
            assert!(
                violations.contains(capability),
                "missing prerequisite not reported for {capability:?} (requires {required:?})"
            );
            assert_eq!(violations, only_capability);

            // 补上前置能力后，该条依赖不再报违规。
            let satisfied = only_capability | required;
            assert!(
                !satisfied.dependency_violations().contains(capability),
                "still reported after satisfying {required:?}"
            );
        }
    }

    /// 依赖闭合的集合不产生违规。
    #[test]
    fn dependency_closed_sets_report_no_violations() {
        assert!(Capabilities::NONE.dependency_violations().is_empty());
        assert!(Capabilities::MANDATORY.dependency_violations().is_empty());

        // 全部已知标志一起声明必然是闭合集（否则依赖表里出现了自己未覆盖的前置能力）。
        assert!(all_known_flags().dependency_violations().is_empty());

        // 只加 IPC 而没有 IPC_CLOSE/IPC_FROM_ISR/IPC_DELETE 也仍然闭合。
        let ipc_only = Capabilities::MANDATORY | Capabilities::IPC;
        assert!(ipc_only.dependency_violations().is_empty());
    }

    // ---- 测试辅助 ----

    /// 所有已定义的能力标志（**唯一清单**：唯一性检查、`MANDATORY` 与依赖表交叉核对都用它）。
    const ALL_FLAGS: &[Capabilities] = &[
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
        Capabilities::IPC_DELETE,
        Capabilities::MEMORY,
        Capabilities::DIAG_TASKS,
        Capabilities::DIAG_INTERNAL_TASKS,
        Capabilities::ATOMIC_U64,
        Capabilities::ISR_CONTEXT_DETECT,
    ];

    /// 所有已知标志的并集。
    fn all_known_flags() -> Capabilities {
        let mut all = Capabilities::NONE;
        for &flag in ALL_FLAGS {
            all = all | flag;
        }
        all
    }
}
