//! # Applications（`applications/`）—— 应用入口与官方示例
//!
//! 架构重构 M1 起，应用代码从 `user/` 迁到这里；2026-12-24 起默认示例
//! `examples/my_led.rs`（LED 闪烁 + 按键）已**删除**（需要时从 git 历史 `09c8ab6` 及更早取回，
//! 或照 `docs/app-writing-guide.md` 重新写一个 GPIO 示例）。
//! 写应用时**只改这个目录**（或按 `docs/architecture/application-development.md` 将来独立成 crate）：
//!
//! - [`main()`]（本文件末尾）：接收 Runtime 准备好的**唯一**板级资源 `Board`，`board.split()` 拆成
//!   move-only 资源并交给示例应用分配，然后创建任务并 `start_scheduler()`；对应 FreeRTOS 的
//!   `main()` + `vTaskStartScheduler()`；
//! - 示例应用用手写完的各任务只通过 [`DeviceSlot`]（实现已拆到 `applications/slot.rs`）一次性交接自己那一个设备句柄，不自行获取 Board；
//! - `examples/baro_logger.rs`（**仅 F405 板**，M3-4-D）：DPS310 气压计周期采样示例——从 Board 的
//!   器件表取地址、消费 I2C1 资源、`SharedI2c` + `SharedSlot` 建共享总线、显式 `init()`、周期
//!   `sample()` 并处理错误；`./scripts/hw.sh --chip f405 --app` 的 RTT 日志就是它的输出。
//! - `examples/example.rs`：队列生产者/消费者/心跳示例（默认未挂载，按需 `mod` 引入）。
//!
//! 编译/运行：`./run.sh --app`（QEMU ARM，mock board）、`./run.sh --arch riscv --app`（QEMU RISC-V，
//! mock board）、`./scripts/hw.sh --chip f405 --app`（F405 实机，`boards/kestrel_f405`）。
//!
//! 注意：本目录与 `boards/`、`drivers/` 一样是 `kestrel` 库的一部分（由 `src/lib.rs` 的
//! `#[path = "../applications/mod.rs"]` 挂入，仅在 `app` feature 打开时编译），所以用 `crate::...`
//! 引用内核/HAL/Board API；目前仍不是独立 crate（见 `docs/architecture/application-development.md`）。

#[cfg(feature = "board-kestrel-f405")]
#[path = "examples/baro_logger.rs"]
mod baro_logger;

/// F405 板 PWM 演示（TIM3 四通道 PC6..PC9）：`app` + `app-pwm` + `board-kestrel-f405`。
#[cfg(all(feature = "board-kestrel-f405", feature = "app-pwm"))]
#[path = "examples/pwm_f4_app.rs"]
mod pwm_f4_app;
// #[path = "examples/example.rs"]
// mod example;

#[cfg(feature = "board-xh-h743")]
#[path = "examples/xhh7app.rs"]
mod xhh7app;

#[cfg(all(feature = "board-xh-h743", feature = "app-imu1"))]
#[path = "examples/icm426xx.rs"]
mod icm426xx;

/// W25N01GV（SPI3）实机读写演示：`app` + `app-nand` + `board-xh-h743` + `storage-nand`。
#[cfg(all(feature = "board-xh-h743", feature = "app-nand"))]
#[path = "examples/nand_file_app.rs"]
mod nand_file_app;

/// PA3 PWM 输出演示（示波器验收用）：`app` + `app-pwm` + `board-xh-h743`。
#[cfg(all(feature = "board-xh-h743", feature = "app-pwm"))]
#[path = "examples/pwm_pa3_app.rs"]
mod pwm_pa3_app;
#[cfg(all(feature = "board-xh-h743", feature = "app-pwm-multi"))]
#[path = "examples/pwm_multi_app.rs"]
mod pwm_multi_app;
#[cfg(all(feature = "board-xh-h743", feature = "app-pwm-adv"))]
#[path = "examples/pwm_adv_app.rs"]
mod pwm_adv_app;
#[cfg(all(feature = "board-xh-h743", feature = "app-timer-ic"))]
#[path = "examples/timer_ic_app.rs"]
mod timer_ic_app;
#[cfg(all(feature = "board-xh-h743", feature = "app-timer-encoder"))]
#[path = "examples/timer_encoder_app.rs"]
mod timer_encoder_app;
#[cfg(all(feature = "board-xh-h743", feature = "app-timer-onepulse"))]
#[path = "examples/timer_onepulse_app.rs"]
mod timer_onepulse_app;

use crate::board::Board;
use crate::tasks::*;

/// 应用层的一次性设备句柄交接槽（实现见 `applications/slot.rs`）。
mod slot;
pub use slot::DeviceSlot;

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
    crate::kprintln!("应用目录：applications/   板级：{}", board.name());
    crate::kprintln!("================================================");

    // Runtime 注入的唯一 Board：Application 负责拆分并分配设备资源（M1.2）。
    //
    // M3-4-D：先读 Board 的**器件连接事实**表（只读、'static），再消费 Board 资源。
    // 表里 `driver == "dps310"` 的条目给出 7 位地址（0x76）；没有任何条目就跳过气压计任务。
    #[cfg(feature = "board-kestrel-f405")]
    let baro_addr: Option<u8> = {
        let mut found = None;
        for spec in board.devices() {
            if spec.driver == "dps310" {
                if let crate::board::DeviceLink::I2c { addr7, .. } = spec.link {
                    found = Some(addr7);
                    break;
                }
            }
        }
        found
    };

    // XH-H743：板级器件表里 `driver == "bmp388"` 的条目给出 7 位地址（0x76）。
    #[cfg(all(
        feature = "board-xh-h743",
        not(any(feature = "app-nand", feature = "app-pwm", feature = "app-pwm-multi", feature = "app-pwm-adv", feature = "app-timer-ic", feature = "app-timer-encoder", feature = "app-timer-onepulse"))
    ))]
    let baro_addr: Option<u8> = {
        let mut found = None;
        for spec in board.devices() {
            if spec.driver == "bmp388" {
                if let crate::board::DeviceLink::I2c { addr7, .. } = spec.link {
                    found = Some(addr7);
                    break;
                }
            }
        }
        found
    };

    let resources = board.split();
    #[cfg(all(feature = "board-kestrel-f405", not(feature = "app-pwm")))]
    let crate::board::BoardResources { i2c1, .. } = resources;
    #[cfg(all(feature = "board-kestrel-f405", feature = "app-pwm"))]
    let crate::board::BoardResources {
        i2c1,
        pwm_pc6,
        pwm_pc7,
        pwm_pc8,
        pwm_pc9,
        ..
    } = resources;
    // XH-H743（board-xh-h743）：最小路径只做 I2C1，起一个 BMP388 任务（`examples/xhh7app.rs`）。
    #[cfg(feature = "board-xh-h743")]
    let crate::board::BoardResources {
        i2c1,
        spi1,
        spi3,
        spi4,
        pwm_pa3,
        pwm_pa0,
        pwm_pa1,
        pwm_pa2,
        pwm_adv_tim1,
        timer_ic,
        timer_encoder,
        timer_onepulse,
    } = resources;
    #[cfg(all(feature = "board-xh-h743", feature = "app-timer-ic"))]
    {
        let _ = (i2c1, spi3);
        if !timer_ic_app::start(timer_ic) {
            crate::kprintln!("!! timer_ic_app 任务创建失败");
            crate::console::halt()
        }
    }
    #[cfg(all(feature = "board-xh-h743", feature = "app-timer-encoder"))]
    {
        let _ = (i2c1, spi3);
        if !timer_encoder_app::start(timer_encoder) {
            crate::kprintln!("!! timer_encoder_app 任务创建失败");
            crate::console::halt()
        }
    }
    #[cfg(all(feature = "board-xh-h743", feature = "app-timer-onepulse"))]
    {
        let _ = (i2c1, spi3);
        if !timer_onepulse_app::start(timer_onepulse) {
            crate::kprintln!("!! timer_onepulse_app 任务创建失败");
            crate::console::halt()
        }
    }
    #[cfg(all(feature = "board-xh-h743", feature = "app-pwm"))]
    {
        let _ = (i2c1, spi3);
        if !pwm_pa3_app::start(pwm_pa3) {
            crate::kprintln!("!! pwm_pa3_app 任务创建失败");
            crate::console::halt()
        }
    }
    #[cfg(all(feature = "board-xh-h743", feature = "app-pwm", feature = "app-pwm-multi"))]
    compile_error!("同一固件只能选一个 PWM 演示（app-pwm 与 app-pwm-multi 互斥）");
    #[cfg(all(feature = "board-xh-h743", feature = "app-pwm-multi"))]
    {
        let _ = (i2c1, spi3);
        if !pwm_multi_app::start(pwm_pa0, pwm_pa1, pwm_pa3) {
            crate::kprintln!("!! pwm_multi_app 任务创建失败");
            crate::console::halt()
        }
    }
    #[cfg(all(feature = "board-xh-h743", not(any(feature = "app-nand", feature = "app-pwm", feature = "app-pwm-multi", feature = "app-pwm-adv", feature = "app-timer-ic", feature = "app-timer-encoder", feature = "app-timer-onepulse"))))]
    match baro_addr {
        Some(addr7) => {
            if !xhh7app::start(i2c1, addr7) {
                crate::kprintln!("!! xhh7app 任务创建失败");
                crate::console::halt()
            }
        }
        None => crate::kprintln!("[app] Board 器件表里没有 bmp388 条目，跳过气压计任务"),
    }

    #[cfg(all(feature = "board-xh-h743", feature = "app-imu1"))]
    {
        if !icm426xx::start(spi1, spi4) {
            crate::kprintln!("!! ICM42688 任务创建失败");
            crate::console::halt()
        }
    }

    // W25N01GV 演示：只用 SPI3（PC10/PC11/PB2 + 片选 PA15），I2C1 保持未消费。
    #[cfg(all(feature = "board-xh-h743", feature = "app-nand"))]
    {
        let _ = i2c1;
        if !nand_file_app::start(spi3) {
            crate::kprintln!("!! nand_file_app 任务创建失败");
            crate::console::halt()
        }
    }
    #[cfg(all(feature = "board-xh-h743", not(feature = "app-nand")))]
    let _ = spi3;
    #[cfg(all(feature = "board-xh-h743", not(any(feature = "app-pwm", feature = "app-pwm-multi"))))]
    let _ = (pwm_pa3, pwm_pa0, pwm_pa1, pwm_pa2);
    #[cfg(all(feature = "board-xh-h743", feature = "app-pwm-adv"))]
    {
        let _ = (i2c1, spi3);
        if !pwm_adv_app::start(pwm_adv_tim1) {
            crate::kprintln!("!! pwm_adv_app 任务创建失败");
            crate::console::halt()
        }
    }
    #[cfg(all(feature = "board-xh-h743", not(feature = "app-pwm-adv")))]
    let _ = pwm_adv_tim1;
    #[cfg(all(feature = "board-xh-h743", not(any(feature = "app-timer-ic", feature = "app-timer-encoder", feature = "app-timer-onepulse"))))]
    let _ = (timer_ic, timer_encoder, timer_onepulse);
    #[cfg(all(feature = "board-xh-h743", feature = "app-pwm", not(feature = "app-pwm-multi")))]
    let _ = (pwm_pa0, pwm_pa1, pwm_pa2);
    // 两个 Board 以外的构建（QEMU mock 等）：资源拆分后保持未使用，
    // 不初始化任何外设（不占引脚、不写寄存器）。
    #[cfg(not(any(feature = "board-kestrel-f405", feature = "board-xh-h743")))]
    let _ = resources;

    // M3-4-D：F405 板上起一个气压计任务（I2C1 资源 + Board 器件表里的地址）。
    #[cfg(all(feature = "board-kestrel-f405", feature = "app-pwm"))]
    {
        let _ = (i2c1, baro_addr);
        if !pwm_f4_app::start(pwm_pc6, pwm_pc7, pwm_pc8, pwm_pc9) {
            crate::kprintln!("!! pwm_f4_app 任务创建失败");
            crate::console::halt()
        }
    }
    #[cfg(all(feature = "board-kestrel-f405", not(feature = "app-pwm")))]
    match baro_addr {
        Some(addr7) => {
            if !baro_logger::start(i2c1, addr7) {
                crate::kprintln!("!! 气压计任务创建失败");
                crate::console::halt()
            }
        }
        None => crate::kprintln!("[app] Board 器件表里没有 dps310 条目，跳过气压计任务"),
    }
    start_scheduler()
}
