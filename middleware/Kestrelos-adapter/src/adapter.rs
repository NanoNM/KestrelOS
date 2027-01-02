//! 唯一的 `KestrelAdapter` 实例与能力声明。
//!
//! # 初始化（guide.md §6）
//!
//! 1. Kernel/端口初始化完成（`port::install` 装好临界区与切换钩子）；
//! 2. 启动流程调用 [`adapter()`] 取得 `&'static KestrelAdapter`（编译期常量，无需运行期
//!    初始化步骤，也**没有**注册/切换机制）；
//! 3. 把该引用按 `O: kestrel_osal::Osal` 交给 Middleware。
//!
//! 单一实例由类型与静态量保证：本模块只暴露 [`ADAPTER`] 这一个实例，不存在多实例、
//! 动态注册或运行时切换 OS 的接口。
//!
//! # 能力声明（见 `middleware/OSAL/design.md` §6/§7.10）
//!
//! 已声明：MANDATORY（TASK、TIME_MONOTONIC、TIME_DELAY、CRITICAL、DIAG_LOG）+
//! TASK_EXTERNAL_DELETE、TASK_PRIORITY_SET、MUTEX、MUTEX_PRIORITY_INHERITANCE、
//! SEMAPHORE、EVENT、IPC、IPC_FROM_ISR、IPC_CLOSE、DIAG_TASKS、DIAG_INTERNAL_TASKS，
//! 以及目标平台属性 ATOMIC_U64（按 `target_has_atomic = "64"` 如实上报）。
//!
//! 不声明：MEMORY（无堆）、IPC_DELETE（内核队列只能关闭不能删除）、
//! ISR_CONTEXT_DETECT（同一份 Adapter 要在 RISC-V 上跑，而该端口未注册上下文判别钩子；
//! 不声明 ⇒ [`CriticalOps::in_isr`] 按契约恒返回 `false`，Adapter 内部的
//! `WrongContext` 判定仍使用内核钩子，见 `resources::in_isr`）。

use kestrel_osal::{
    Capabilities, CapabilityOps, CriticalOps,
};

use kestrel::kernel::port;

/// 本适配器支持的能力集合（运行期恒定）。
const fn compute_capabilities() -> Capabilities {
    let caps = Capabilities::MANDATORY
        .union(Capabilities::TASK_EXTERNAL_DELETE)
        .union(Capabilities::TASK_PRIORITY_SET)
        .union(Capabilities::MUTEX)
        .union(Capabilities::MUTEX_PRIORITY_INHERITANCE)
        .union(Capabilities::SEMAPHORE)
        .union(Capabilities::EVENT)
        .union(Capabilities::IPC)
        .union(Capabilities::IPC_FROM_ISR)
        .union(Capabilities::IPC_CLOSE)
        .union(Capabilities::DIAG_TASKS)
        .union(Capabilities::DIAG_INTERNAL_TASKS);
    if cfg!(target_has_atomic = "64") {
        caps.union(Capabilities::ATOMIC_U64)
    } else {
        caps
    }
}

/// 能力声明（常量）。
pub const CAPABILITIES: Capabilities = compute_capabilities();

/// 编译期自检：能力集合必须覆盖强制集、满足依赖闭合，且**不**声明 MEMORY /
/// IPC_DELETE / ISR_CONTEXT_DETECT（见模块文档）。这里不调用 `dependency_violations`
/// （它不是 `const fn`），而是直接遍历契约的 `DEPENDENCIES` 表做同样的判定。
const _: () = {
    let caps = CAPABILITIES;
    assert!(caps.missing(Capabilities::MANDATORY).is_empty());
    assert!(!caps.contains(Capabilities::MEMORY));
    assert!(!caps.contains(Capabilities::IPC_DELETE));
    assert!(!caps.contains(Capabilities::ISR_CONTEXT_DETECT));
    let mut i = 0;
    while i < Capabilities::DEPENDENCIES.len() {
        let (capability, required) = Capabilities::DEPENDENCIES[i];
        assert!(!caps.contains(capability) || caps.contains(required));
        i += 1;
    }
};

/// KestrelOS 的 OSAL 适配器（零大小类型：所有状态都在 `resources` 的静态池里）。
#[derive(Debug, Clone, Copy)]
pub struct KestrelAdapter;

/// 唯一的静态实例。
pub static ADAPTER: KestrelAdapter = KestrelAdapter;

impl KestrelAdapter {
    /// 构造（与 [`ADAPTER`] 等价；不产生第二个状态实例，因为状态全在静态池）。
    pub const fn new() -> Self {
        Self
    }
}

/// 取得唯一 Adapter 实例的引用（启动流程/中间件通过它使用 OSAL）。
pub fn adapter() -> &'static KestrelAdapter {
    &ADAPTER
}

/// 对唯一实例执行 OSAL 一致性审计（`kestrel_osal::conformance::audit`）。
///
/// 可在启动自检/自测任务中调用；**必须在任务上下文**（ISR 中审计会自行报告
/// `context: audit must run in a task context` 失败）。本函数只读，不创建/删除对象。
pub fn conformance_audit() -> kestrel_osal::conformance::Report {
    kestrel_osal::conformance::audit(&ADAPTER)
}

impl CapabilityOps for KestrelAdapter {
    fn capabilities(&self) -> Capabilities {
        CAPABILITIES
    }
}

impl CriticalOps for KestrelAdapter {
    fn critical<R, F: FnOnce() -> R>(&self, f: F) -> R {
        // 1:1 映射内核临界区（含嵌套计数与"最外层退出时提交延迟切换"的不变式）。
        port::critical(f)
    }

    fn in_isr(&self) -> bool {
        // ISR_CONTEXT_DETECT 未声明：按契约必须恒返回 false（"不知道"不能冒充"不在中断里"）。
        // Adapter 内部的 WrongContext 判定不受此影响（用内核端口钩子）。
        false
    }
}
