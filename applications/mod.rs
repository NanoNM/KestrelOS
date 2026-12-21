//! # Applications（`applications/`）—— 应用入口与官方示例
//!
//! 架构重构 M1 起，应用代码从 `user/` 迁到这里（原 `user/my_led.rs` → `applications/examples/my_led.rs`）。
//! 写应用时**只改这个目录**（或按 `docs/architecture/application-development.md` 将来独立成 crate）：
//!
//! - [`main()`]（本文件末尾）：接收 Runtime 准备好的板级资源 `Board`，创建任务并
//!   `start_scheduler()`；对应 FreeRTOS 的 `main()` + `vTaskStartScheduler()`；
//! - `examples/my_led.rs`：默认示例（LED1/LED2 闪烁 + 按键切换），**引脚从 Board 取**，不再写死；
//! - `examples/example.rs`：队列生产者/消费者/心跳示例（默认未挂载，按需 `mod` 引入）。
//!
//! 编译/运行：`./run.sh --app`（QEMU ARM，mock board）、`./run.sh --arch riscv --app`（QEMU RISC-V，
//! mock board）、`./scripts/hw.sh --chip f405 --app`（F405 实机，`boards/kestrel_f405`）。
//!
//! 注意：本目录与 `boards/`、`drivers/` 一样是 `kestrel` 库的一部分（由 `src/lib.rs` 的
//! `#[path = "../applications/mod.rs"]` 挂入，仅在 `app` feature 打开时编译），所以用 `crate::...`
//! 引用内核/HAL/Board API；目前仍不是独立 crate（见 `docs/architecture/application-development.md`）。

#[path = "examples/my_led.rs"]
mod my_led;
// #[path = "examples/example.rs"]
// mod example;

use crate::board::Board;
use crate::tasks::*;

// `app` 与 `selftest` 是互斥的运行模式（同一固件只能选一个）。
#[cfg(feature = "selftest")]
compile_error!("app 与 selftest 是互斥的运行模式（同一固件只能选一个）");

/// 应用入口（对应 FreeRTOS 的 `main()` + `vTaskStartScheduler()`）。
///
/// `board` 由 [`crate::runtime::boot`] 在平台初始化之后提供（板级资源描述；初始化顺序见
/// `docs/architecture/application-development.md`：内核/运行时静态 → Platform 芯片初始化 →
/// Board 资源 → Driver/设备初始化（在各任务内）→ Application）。
pub fn main(board: Board) -> ! {
    crate::kprintln!("================================================");
    crate::kprintln!("Kestrel 应用固件（FreeRTOS 风格 task_create API）");
    crate::kprintln!("应用目录：applications/   板级：{}", board.name);
    crate::kprintln!("================================================");

    let ok = my_led::start();

    if !ok {
        crate::kprintln!("!! 任务创建失败（栈池耗尽或参数非法）");
        crate::console::halt()
    }
    start_scheduler()
}
