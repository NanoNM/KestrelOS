//! 面向人的文本（i18n）。
//!
//! # 这个模块解决什么
//!
//! 固件里所有"给人看的字"——半主机日志、`assert!`/`panic!` 的消息——都集中在
//! 这里，按语言分文件存放。业务代码只引用 [`TaskReport`] 这样的**消息类型**，
//! 从不直接写字面量。这样做有三个直接好处：
//!
//! 1. 换语言不需要去翻 `main.rs`，也不会漏掉埋在 `arch`/`kernel` 里的断言消息；
//! 2. 消息字段与格式串的对应关系由编译器检查（见下方"为什么不是 gettext 风格"）；
//! 3. 同一句话在多个地方出现时（例如 `thread on PSP` 在启动阶段和任务里各打一次），
//!    只有一份定义，不会改一处漏一处。
//!
//! # 为什么是编译期选语言，而不是运行期查找表
//!
//! 这是 `no_std` 裸机固件，没有文件系统、没有堆、没有 `alloc`。Gettext 那套
//! `.mo` 文件 + 运行时 `HashMap` 查找在这里都不成立。因此语言由 **Cargo feature**
//! 在编译期决定，哪一种是默认语言由 `Cargo.toml` 的 `default` 决定：
//!
//! ```text
//! # 若 Cargo.toml 里 default = []（即默认中文）
//! cargo +stable build                       # 中文
//! cargo +stable build --features lang-en    # 英文
//!
//! # 若 Cargo.toml 里 default = ["lang-en"]（即默认英文）
//! cargo +stable build                                        # 英文
//! cargo +stable build --no-default-features --features lang-zh  # 中文
//! ```
//!
//! 关键点：**切到非默认语言必须带 `--no-default-features`**，否则默认语言的 feature
//! 仍会启用，两个 feature 同时为真 → 本文件顶部的 `compile_error!` 触发。
//! 这是有意的：宁可编译失败，也不让人误以为选了某种语言、实际是另一种。
//!
//! 未选中的语言连字符串常量都不会进二进制（模块根本不被编译）。
//!
//! # 结构
//!
//! ```text
//! text/
//! ├── mod.rs   # 语言选择 + 消息类型（字段集合的唯一来源）+ Display 转发
//! ├── zh.rs    # 中文：静态常量 + 每个消息的格式化实现
//! └── en.rs    # 英文：同上
//! ```
//!
//! **字段集合只在 `mod.rs` 定义一次**，两种语言共用同一个结构体。语言文件只负责
//! "怎么排版这段文字"（[`lang::write`] 里的函数），因此：
//!
//! - 英文可以调换参数顺序、加冠词、改变量词，不需要改调用点；
//! - 语言文件漏实现某条消息 → 编译失败（`Display` 直接引用该函数）；
//! - 语言文件里格式串与字段不匹配 → 编译失败（`write!` 会检查命名捕获）。
//!
//! # 为什么不是 gettext 风格（`tr!("...")` 返回 `&str`）
//!
//! 因为大部分日志带占位符（`{}`/`{:#010x}`），而 `&str` 无法携带参数。
//! 若用 `format_args!`，它无法从函数返回（临时值生命周期），在 `no_std` 里也
//! 没有 `String` 可以先格式化再返回。所以只能让消息对象**自己**实现
//! [`core::fmt::Display`]，在真正打印时才格式化——这条路径不分配内存。
//!
//! 零占位符的静态行（分隔线、标题、修复建议）没有这个问题，直接是 `&'static str`，
//! 放在语言文件的 `strs` 子模块里。
//!
//! # 断言消息为什么是裸字符串常量
//!
//! `const fn` 里（[`crate::platform::qemu_mps2_an386::reload_value`]）的 `assert!`
//! 要求消息在常量求值期可得。实测（rustc 1.99.1）：
//!
//! - `assert!(cond, "{}", CONST_STR)` → 可用，E0080 报错信息就是该字符串；
//! - `assert!(cond, "{}", MyDisplayStruct)` → **不可用**，报
//!   "argument to `panic!()` in a const context must have type `&str`"。
//!
//! 所以这类消息只能是 `&'static str` 常量，由各语言在 `strs` 里提供同名项。
//!
//! # 分层位置
//!
//! 本模块是**叶子层**：不依赖 `kernel`/`arch`/`platform`/`main` 中的任何东西，
//! 只依赖 `core::fmt`。因此它可以被最底层的 `kernel` 引用，而不破坏
//! "依赖只能单向"的约束（见 [`crate::kernel`] 的模块文档）。
//!
//! 反过来说，本模块**不得**出现任何架构、平台或业务类型：消息字段只允许
//! 基本整数、`bool`、`&'static str`。像"任务状态"这类内核类型由调用方先转成
//! `&'static str` 再传入（见 `main::state_debug`），这样 `text` 无需认识它们。
//!
//! # 新增一条消息
//!
//! 1. 在 [`mod@self`] 底部用 `message!` 声明结构体（字段是唯一来源）；
//! 2. 在 `zh.rs`、`en.rs` 的 `write` 模块里各实现一个同名函数；
//! 3. 调用点写 `hprintln!("{}", text::Foo { ... })`。
//!
//! 忘了第 2 步会编译失败，这是故意的。
//!
//! # 新增一种语言
//!
//! 复制 `zh.rs` 为 `xx.rs`，在 `Cargo.toml` 加 `xx = []`，在本文件把语言选择
//! 改成匹配该 feature。**不要**用 `#[cfg]` 在语言文件内部做分支——一个语言文件
//! 必须自洽。

#![allow(non_snake_case)] // `write` 里的函数名与消息类型同名，便于定位

// ---------------------------------------------------------------------------
// 语言选择
// ---------------------------------------------------------------------------

#[cfg(all(feature = "lang-zh", feature = "lang-en"))]
compile_error!("lang-zh 与 lang-en 互斥：默认语言由 Cargo.toml 的 default 决定，切到另一种语言要加 --no-default-features");

#[cfg(feature = "lang-en")]
pub(crate) mod en;
#[cfg(feature = "lang-en")]
pub(crate) use self::en as lang;

#[cfg(not(feature = "lang-en"))]
pub(crate) mod zh;
#[cfg(not(feature = "lang-en"))]
pub(crate) use self::zh as lang;

/// 无占位符的静态行与错误消息，来自当前语言。
pub(crate) use lang::strs::*;

// ---------------------------------------------------------------------------
// 消息类型
// ---------------------------------------------------------------------------

/// 声明一条带占位符的消息。
///
/// 生成：
///
/// - 一个字段全 `pub` 的结构体（字段集合是跨语言唯一来源）；
/// - `const fn new(..)`，便于在 `hprintln!` 参数位置直接构造；
/// - `Display`，把排版工作转交给当前语言的 `write::<同名函数>`。
///
/// 这里用结构体而不是 `format_args!`：后者无法从函数返回，也无法存进变量，
/// 而 `no_std` 里没有 `String` 可以承接格式化结果（见模块文档）。
macro_rules! message {
    ($(#[$meta:meta])* $name:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy)]
        pub struct $name {
            $(pub $field: $ty,)*
        }

        impl $name {
            /// 构造该消息。
            #[allow(dead_code)] // 个别消息只在某一种里程碑路径上用到。
            pub const fn new($($field: $ty),*) -> Self {
                Self { $($field,)* }
            }
        }

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                $crate::text::lang::write::$name(self, f)
            }
        }
    };
}

message!(
    /// 里程碑 M2 标题行，带节拍频率。
    TickSourceStarted { hz: u32 }
);
message!(
    /// 计时采样窗口内经过的节拍数。
    SampleTicks { ticks: u32 }
);
message!(
    /// 采样窗口对应的宿主纳秒数。
    HostNanos { ns: u64 }
);
message!(
    /// 实测节拍周期与目标周期。
    Period { period_ns: u64, target_ns: u32 }
);
message!(
    /// 相对偏差，拆成整数与两位小数两段，避免浮点。
    Deviation { whole: u32, frac: u32 }
);
message!(
    /// 从开机起算的累计节拍数。
    TotalTicks { ticks: u32 }
);
message!(
    /// PendSV 累计进入次数。
    PendsvCount { pendsv: u32 }
);
message!(
    /// 计时判定为正常。
    TimingOk { percent: u32 }
);
message!(
    /// 计时判定为可疑。
    TimingSuspect { percent: u32 }
);
message!(
    /// 可疑分支的提示：当前频率下的现象说明。
    SuspectHintHz { hz: u32 }
);
message!(
    /// 重调度链路判定为正常。
    ReschedOk { tick: u32, pendsv: u32 }
);
message!(
    /// 重调度链路判定为可疑。
    ReschedSuspect { tick: u32, pendsv: u32 }
);
message!(
    /// 任务栈地址范围与容量。
    StackRange { lower: usize, upper: usize, bytes: usize }
);
message!(
    /// 初始栈指针。
    InitialSp { sp: usize }
);
message!(
    /// 完整初始上下文的两个指针：context（R4 槽）与硬件帧起点（R0 槽）。
    ///
    /// 两者相差 32 字节。分开打印是为了让"首次启动该用哪个"这件事在日志里可见。
    FramePointers { context: usize, hw_sp: usize }
);
message!(
    /// 初始 R4–R11 特征值是否原样留在栈上。
    SignatureOk { ok: bool }
);
message!(
    /// 已注册到调度器的任务数。
    TaskCount { count: usize }
);
message!(
    /// 切换统计：PendSV 进入次数、真实切换次数、当前任务下标。
    SwitchStats { pendsv: u32, switches: u32, current: usize }
);
message!(
    /// 任务入口处的 R4–R11 是否等于初始特征值（证明恢复路径正确）。
    RestoreOk { ok: bool }
);
message!(
    /// 初始栈指针是否 8 字节对齐。
    Aligned8 { aligned: bool }
);
message!(
    /// TCB 是否安装成功。
    TcbInstalled { installed: bool }
);
message!(
    /// TCB 摘要。`state` 由调用方预先转成静态字符串（`text` 不认识内核类型）。
    TcbSummary { id: u16, name: &'static str, state: &'static str, stack_bytes: usize }
);
message!(
    /// TCB 与架构层报告的栈范围/上下文是否一致。
    TcbCrosscheck { same: bool }
);
message!(
    /// 切换到任务之前的 MSP。
    MspBefore { msp: usize }
);
message!(
    /// 线程模式当前是否使用 PSP。
    ThreadPsp { on_psp: bool }
);
message!(
    /// 当前 PSP 值。
    Psp { psp: usize }
);
message!(
    /// 当前 MSP 值。
    Msp { msp: usize }
);
message!(
    /// 任务局部变量地址。
    LocalAddr { addr: usize }
);
message!(
    /// 局部变量是否落在任务栈内。
    LocalInStack { inside: bool }
);
message!(
    /// 任务栈与主栈是否已物理分离。
    StacksDistinct { distinct: bool }
);
message!(
    /// 架构/平台显示名（由平台层提供的字符串事实）。
    ArchName { name: &'static str }
);
message!(
    /// 调度器中的一条任务摘要。
    TaskLine { index: usize, name: &'static str, priority: u8, state: &'static str }
);
message!(
    /// 自测套件的一条用例结果。
    SelftestResult { name: &'static str, ok: bool }
);
message!(
    /// 负向测试：当前用例名。
    NegCaseLine { case: &'static str }
);
message!(
    /// 负向测试：违约之前的正常步骤（标签 + 布尔结果）。
    NegStep { label: &'static str, ok: bool }
);
message!(
    /// 负向测试（M7）：MPU 护栏安装结果，带硬件报告的区域数。
    NegMpuGuard { regions: u32, armed: bool }
);
message!(
    /// 自测套件总结果。
    SelftestSummary { passed: u32, total: u32 }
);
message!(
    /// 队列统计：累计发送/接收/满事件。
    QueueStats { sent: u32, received: u32, full: u32 }
);
message!(
    /// 节拍事件通道统计：成功取出多少条、丢弃多少条。
    TickChannelStats { got: u32, drops: u32 }
);
message!(
    /// 同优先级轮转观测：两个任务的计数值与窗口内切换次数。
    RrCounts { a: u32, b: u32, switches: u32 }
);
message!(
    /// 延时精度：实际等待 tick 数与期望值。
    DelayAccuracy { waited: u32, expected: u32 }
);
message!(
    /// IPC 演示：一条消息的值，用于验证内容完整。
    IpcMessage { value: u32, sent: u32, received: u32 }
);
message!(
    /// 任务的周期性运行报告。
    TaskReport {
        tick: u32,
        millis: u32,
        pendsv: u32,
        psp: usize,
        used_words: usize,
        cap_words: usize,
        guard_ok: bool,
        switches: u32,
        task: &'static str,
    }
);
