#![no_std]

//! KestrelOS 的 OSAL Adapter（`Middleware → OSAL → KestrelOS Adapter → Kernel`）。
//!
//! # 依赖方向（无环）
//!
//! ```text
//! Middleware ──▶ kestrel-osal（契约）◀── kestrelos-adapter（本 crate）──▶ kestrel（OS lib）
//! ```
//!
//! - Kernel/OS 不依赖 OSAL，也不依赖本 crate；
//! - 本 crate 同时依赖 `kestrel-osal` 与 `kestrel`（根 package 的 lib），是唯一"两边都认识"的
//!   一层；因为根 package 不再反向依赖本 crate，所以没有循环依赖；
//! - 本 crate 是**独立 lib**：模块没有 `#[path]` 挂载，直接以 `kestrelos_adapter::*` 使用。
//!
//! # 用法（在装配/固件 crate 里）
//!
//! ```ignore
//! use kestrelos_adapter::adapter;
//!
//! fn run<O: kestrel_osal::Osal>(osal: &O) { /* middleware core */ }
//!
//! fn boot() {
//!     // Kernel/端口初始化完成后（port 的临界区钩子已安装）：
//!     let osal = adapter::adapter(); // &'static KestrelAdapter（唯一实例）
//!     run(osal);
//! }
//! ```
//!
//! 装配 crate 的 `Cargo.toml` 需同时依赖 `kestrel`（OS）与本 crate，例如：
//!
//! ```toml
//! [dependencies]
//! kestrel = { package = "KestrelOS", path = "../..", default-features = false }
//! kestrelos-adapter = { path = "../../middleware/Kestrelos-adapter", default-features = false }
//! ```
//!
//! # 模块
//!
//! | 模块 | 内容 |
//! | --- | --- |
//! | [`adapter`] | 唯一 `KestrelAdapter` 实例、能力声明、`CriticalOps`、`conformance_audit()` |
//! | [`resources`] | 句柄表（槽位 + generation）与静态内核对象池、临界区保护 |
//! | [`task`] | `TaskOps`（含入口跳板、内核下标反查） |
//! | [`time`] | `TimeOps`（u64 微秒扩展、回绕吸收、超时换算） |
//! | [`sync`] | `SyncOps`（Mutex / Semaphore / Event） |
//! | [`ipc`] | `IpcOps`（静态类型槽队列、首字长度编码、容量档位） |
//! | [`memory`] | `MemoryOps`（不声明 MEMORY；`alloc` 恒 `NotSupported` 并计数） |
//! | [`diagnostics`] | `DiagnosticsOps`（日志、系统统计、任务枚举） |
//!
//! 设计文档：`middleware/Kestrelos-adapter/guide.md`；契约与逐项映射计划：
//! `middleware/OSAL/design.md` §6/§7。

pub mod adapter;
pub mod diagnostics;
pub mod ipc;
pub mod memory;
pub mod resources;
pub mod sync;
pub mod task;
pub mod time;

pub use adapter::{ADAPTER, CAPABILITIES, KestrelAdapter, adapter};

/// 编译期证明：`KestrelAdapter` 同时实现了**全部** OSAL 子 trait（因而自动是 [`kestrel_osal::Osal`]）。
///
/// 这是"当前 OSAL 所有 Trait 均有实现"的机械证据：只要漏掉任何一个子 trait（或某个方法
/// 签名不再匹配契约），本文件就编译不过。
#[allow(dead_code)]
fn assert_implements_osal<O: kestrel_osal::Osal>(_osal: &O) {}

#[allow(dead_code)]
fn assert_kestrel_adapter_is_osal() {
    assert_implements_osal(&ADAPTER);
}
