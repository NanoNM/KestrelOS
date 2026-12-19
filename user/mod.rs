//! # 用户应用代码目录（`user/`）—— 与内核源码 `src/` 分开
//!
//! 写自己的应用时，**只改这个目录**：
//!
//! - [`main()`]（在本文件末尾）：创建任务并调用 `start_scheduler()`，对应 FreeRTOS 的
//!   `main()` + `vTaskStartScheduler()`；
//! - 可以删掉 `mod example;` 与示例调用，换成你自己的任务；
//! - 也可以在本目录新增文件（例如 `user/led.rs`），在下面写 `mod led;` 引入。
//!
//! 编译/运行：`./run.sh --app`（ARM）或 `./run.sh --arch riscv --app`（RISC-V，同一份用户代码）。
//!
//! 注意：本目录的模块是 `kestrel` 库的一部分（由 `src/lib.rs` 的 `#[path = "../user/mod.rs"]`
//! 挂入，仅在 `app` feature 打开时编译），所以里面用 `crate::...` 引用内核 API；这不是独立的
//! crate 工程（见 `docs/app-writing-guide.md` §3 与 `docs/known-issues.md` KI-030）。
//!
//! 完整 API 对照表与硬边界：`docs/app-writing-guide.md`。

// 示例任务放在 user/example.rs；不需要就删掉这一行与 main() 里的 example::start()。
// mod example;
// 板载 LED 驱动（用户代码：自己声明引脚、自己操作 GPIO；平台只做引脚标号→地址映射）。
// mod led;
mod my_led;

use crate::tasks::*;

// `app` 与 `selftest` 是互斥的运行模式（同一固件只能选一个）。
#[cfg(feature = "selftest")]
compile_error!("app 与 selftest 是互斥的运行模式（同一固件只能选一个）");

/// 应用入口（对应 FreeRTOS 的 `main()` + `vTaskStartScheduler()`）。
pub fn main() -> ! {
    crate::kprintln!("================================================");
    crate::kprintln!("Kestrel 应用固件（FreeRTOS 风格 task_create API）");
    crate::kprintln!("用户代码目录：user/");
    crate::kprintln!("================================================");

    // ---- 在这里启动你自己的任务 ----
    // 例如：task_create(my_task, "my_task", 1024, arg, 3);
    let ok = my_led::start();

    if !ok {
        crate::kprintln!("!! 任务创建失败（栈池耗尽或参数非法）");
        crate::console::halt()
    }
    start_scheduler()
}
