#![no_std]
//! Kestrel 内核库：架构无关的调度/IPC 核心 + 单一架构端口 + 单一平台适配。
//!
//! # 为什么是"库 + 多个固件入口"
//!
//! 同一个内核要在两个 ISA 上被验证（交接文档 §12 的可移植性目标）。若每个端口
//! 各自维护一份 `main.rs`，内核代码会被复制，验证就失去意义。所以：
//!
//! ```text
//! src/lib.rs                 ← 本文件：所有架构无关逻辑 + 单选端口
//! src/bin/arm.rs             ← Cortex-M4 固件入口（只做启动与调用）
//! src/bin/riscv.rs           ← RISC-V RV32 固件入口（同上）
//! ```
//!
//! 两个 bin 只负责"这个 CPU 怎么上电"，其余全部共用。**这是本项目最重要的
//! 可移植性证据**：同一份 `kernel`、同一份自测套件，在两个 ISA 上得到同样的结论。
//!
//! # 图层与依赖方向
//!
//! ```text
//! bin（入口）
//!   ↓
//! runtime（装配 / 生命周期）
//!   ↓
//! platform（时钟、控制台、板级事实）
//!   ↓
//! arch（单一 CPU 端口：上下文切换、临界区、定时器寄存器）
//!   ↓
//! kernel（任务、调度、时间、IPC —— 不含任何架构字眼）
//!   ↓
//! text（面向人的文本）
//! ```
//!
//! 单向依赖由 `./run.sh --check` 机械校验：`kernel/` 里不允许出现架构标识符。
//!
//! # 每次构建只链接一个端口
//!
//! `arch-*` 与 `platform-*` feature 在编译期单选（见 `Cargo.toml`）。绝不能同时
//! 打开两个架构：那会链接两张异常向量表和两份启动代码，症状是"链接失败"或
//! "启动进了另一个端口的复位向量"，属于最难定位的一类错误。

pub mod arch;
#[cfg(feature = "hal")]
pub mod hal;

/// 存储子系统（Task 4）：统一块设备抽象、文件系统引擎（LittleFS / FAT32）、NAND 管理、VFS。
/// 与 Kernel 独立：Kernel 不依赖本模块，本模块只使用内核已公开的同步/节拍能力。
#[cfg(feature = "storage")]
pub mod storage;

/// `critical-section` 适配（Task 3）：把生态 crate 用的临界区抽象接到本内核的关中断原语。
/// 打开 `cs-impl` feature 后生效（全进程唯一实现）。
#[cfg(feature = "cs-impl")]
pub mod critical;

// ---------------------------------------------------------------------------
// SKYWARD Mini 是 KestrelOS 的专用产品配置，不是独立内核分支。
#[cfg(all(
    feature = "skyward-mini",
    any(feature = "app", feature = "selftest", feature = "realtime", feature = "negative", feature = "iwdg-negative")
))]
compile_error!("skyward-mini 不能与 app/selftest/realtime/negative/iwdg-negative 运行模式同时启用");

#[cfg(all(
    feature = "skyward-mini",
    not(any(feature = "board-kestrel-f405", feature = "board-xh-h743"))
))]
compile_error!("skyward-mini 必须选择真实 Board：F405/F407 使用 board-kestrel-f405；H743 使用 board-xh-h743");

// Board feature 约束（M1.1）：一次构建只能选一个 Board；mock 板不能用于硬件；
// app 构建必须显式选 Board（错误信息直接指出该选哪个 feature）。
// ---------------------------------------------------------------------------
#[cfg(all(feature = "board-kestrel-f405", feature = "board-qemu-mock"))]
compile_error!(
    "Board feature 互斥：一个构建目标只能选择一个 Board —— `board-kestrel-f405` 与 `board-qemu-mock` 不能同时启用"
);

#[cfg(any(
    all(feature = "board-kestrel-f405", feature = "board-xh-h743"),
    all(feature = "board-qemu-mock", feature = "board-xh-h743")
))]
compile_error!(
    "Board feature 互斥：一个构建目标只能选择一个 Board —— `board-xh-h743` 不能与 `board-kestrel-f405` 或 `board-qemu-mock` 同时启用"
);

#[cfg(all(
    feature = "board-qemu-mock",
    any(
        feature = "platform-stm32f4",
        feature = "platform-stm32h743"
    )
))]
compile_error!(
    "`board-qemu-mock` 是仅仿真的 Mock Board，不能用于硬件平台构建（STM32F405/F407/H743）；实机请选对应的真实 Board（如 `board-kestrel-f405`），并确保用 `--no-default-features` 去掉默认的 mock 板"
);

#[cfg(all(
    feature = "app",
    not(any(
        feature = "board-kestrel-f405",
        feature = "board-qemu-mock",
        feature = "board-xh-h743"
    ))
))]
compile_error!(
    "应用固件（`app` feature）必须显式选择一个 Board：实机 F405/F407 用 `board-kestrel-f405`（`scripts/hw.sh --chip f405/f407 --app` 自动加）；QEMU（ARM/RISC-V）用 `board-qemu-mock`（`run.sh --app` 自动加）；H743 用 `board-xh-h743`（`scripts/hw.sh --chip h743 --app` 自动加）"
);

/// 板级硬件描述层（`boards/`，由 `board-*` feature 单选）。Board 只描述引脚/外设资源，
/// 不做寄存器操作；Application 通过它拿到 HAL 句柄。见 `docs/architecture/board-design.md`。
/// 选择规则（M1.1 起由上面的 `compile_error!` 强制）：一次构建恰好一个 Board；
/// `board-qemu-mock` 仅限 QEMU 平台；`app` 构建必须显式带一个 Board。
#[cfg(all(feature = "board-kestrel-f405", not(feature = "board-xh-h743")))]
#[path = "../boards/kestrel_f405/mod.rs"]
pub mod board;
// 多个 board feature 同时打开时上面的 compile_error! 已经报错；这里加 `not(...)` 只为避免
// 同时再冒出一个"重复定义 board 模块"的次生错误，让报错信息保持单一、明确。
#[cfg(all(
    feature = "board-xh-h743",
    not(any(feature = "board-kestrel-f405", feature = "board-qemu-mock"))
))]
#[path = "../boards/XHH743/mod.rs"]
pub mod board;
#[cfg(all(
    feature = "board-qemu-mock",
    not(any(feature = "board-kestrel-f405", feature = "board-xh-h743"))
))]
#[path = "../boards/qemu_mock/mod.rs"]
pub mod board;

/// 器件驱动层（`drivers/`）：只依赖 `hal::` trait 的芯片无关驱动。见 `docs/architecture/driver-design.md`。
#[cfg(feature = "hal")]
#[path = "../drivers/mod.rs"]
pub mod drivers;
pub mod kernel;
pub mod platform;
pub mod text;

pub mod console;
pub mod runtime;
#[cfg(feature = "selftest")]
pub mod selftest;

/// SEGGER RTT 调试传输（独立的协议实现，不属于平台层；见模块文档）。
/// 目前由 `platform-stm32h743` 与 STM32F4 家族选作控制台后端
/// （平台只声明 [`platform::ConsoleBackend::Rtt`]）。
#[cfg(any(feature = "platform-stm32h743", feature = "platform-stm32f4"))]
pub mod rtt;

/// IWDG 正/负向测试体系（阶段 C/D：正向喂狗留常规 selftest，负向做独立破坏性固件模式）。
/// 只在 STM32F405 上提供（其余平台没有 IWDG 驱动）。
#[cfg(all(any(feature = "selftest", feature = "iwdg-negative"), feature = "arch-armv7m", feature = "platform-stm32f405"))]
pub mod iwdg_test;

/// FreeRTOS 风格的任务编写门面（`task_create` / `delay_ms` / `start_scheduler`…）。
pub mod tasks;

/// 应用固件：来自仓库根目录的 **`applications/`**（`applications/mod.rs` 是入口，M1 起由
/// `user/` 迁移而来），仅在 `./run.sh --app`（`app` feature）时编译。应用只通过 Board/HAL/
/// `tasks` 门面访问硬件，不碰寄存器。
#[cfg(feature = "app")]
#[path = "../applications/mod.rs"]
pub mod application;

/// 负向测试固件（`./run.sh --neg <case>`）：只在启用 `negative` feature 时编译。
/// 见 `src/negative.rs` 与 `docs/known-issues.md`。
#[cfg(feature = "negative")]
pub mod negative;

#[cfg(not(any(feature = "selftest", feature = "skyward-mini", feature = "app", feature = "realtime", feature = "negative", feature = "iwdg-negative")))]
pub mod demo;

/// 实时性实测探针（`realtime` feature）：用硬件周期计数器量节拍周期、唤醒延迟、切换开销。
#[cfg(feature = "realtime")]
pub mod realtime;

/// 内核与端口之间唯一的"函数指针契约"落点：端口初始化时把调度切换钩子与
/// 临界区钩子注册进来（见 [`kernel::port`]）。
pub mod port {
    pub use crate::kernel::port::*;
}

/// 内核不变式被"调用方错误"违反时的**始终生效**快速失败（release 构建也生效）。
///
/// # 为什么必须存在这个逃生口（见 `docs/known-issues.md` KI-003 / KI-006）
///
/// 内核里大量不变量用的是 `debug_assert!`：它在 debug 构建里会 panic 并打印停机，
/// 但在 **release 构建里被整体编译掉**。对"不可能分支"这没问题；可对"调用方错误"，
/// 断言消失后错误会静默变成状态损坏 —— 例如互斥锁重复加锁：release 下 `try_lock`
/// 直接返回成功，任务解锁一次后锁已归别人，双方却都在临界区里（互斥被破坏且无报错）。
///
/// 这里的选择是：**宁可带着一行原因停机，也不带着损坏的不变式继续跑**。
/// 代价只在错误分支上：热路径多一条"不成立就不跳转"的分支，正常路径零额外工作。
///
/// 注意：这不是通用的错误处理机制，只用于"调用方违反 API 契约、继续跑必然损坏状态"
/// 的场合；可恢复的错误一律走返回值（`try_send`、`try_take`、`try_lock` 等）。
#[cold]
#[inline(never)]
pub fn fail_fast(msg: &str) -> ! {
    // ASCII 前缀是**语言无关**的机器可判标记：`./run.sh --neg <case>` 与任何日志
    // 脚本都用它判断"这里发生了快速失败"，不必匹配某一种语言的原因文本。
    crate::kprintln!("{} {}", crate::text::FAIL_FAST_PREFIX, msg);
    crate::console::halt()
}

// ---------------------------------------------------------------------------
// 打印宏
// ---------------------------------------------------------------------------

/// 格式化输出到当前平台的调试控制台（不换行）。
///
/// 与 `std` 的 `print!` 同形，但走 [`console`] 的固定缓冲，不分配内存。
/// 所有面向人的文本应当先经 [`text`] 变成消息类型，再交给本宏排版。
#[macro_export]
macro_rules! kprint {
    ($($arg:tt)*) => {
        $crate::console::_print(core::format_args!($($arg)*))
    };
}

/// 格式化输出到当前平台的调试控制台（追加换行）。
#[macro_export]
macro_rules! kprintln {
    () => {
        $crate::console::_println(core::format_args!(""))
    };
    ($($arg:tt)*) => {
        $crate::console::_println(core::format_args!($($arg)*))
    };
}

// ---------------------------------------------------------------------------
// panic
// ---------------------------------------------------------------------------

/// `no_std` 固件必须恰好有一个 panic handler。
///
/// 行为：先把 panic 消息打到控制台，再原地停机。为什么不是 `panic-halt`：
/// 一个静默的停机在 QEMU/真实板子上都等于"日志突然没了"，无法区分是调度死锁、
/// 硬件异常还是主动停机。打印一条带位置的痕迹，是把定位时间从小时降到分钟的最
/// 便宜手段。
#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    crate::kprintln!("{}", crate::text::PANIC);
    crate::kprintln!("{}", info);
    crate::console::halt()
}
