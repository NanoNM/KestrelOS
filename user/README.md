# user/ —— 用户应用代码目录

和内核源码 `src/` 分开：**写应用只改这个目录**，不改 `src/`。

| 文件 | 作用 |
| --- | --- |
| `mod.rs` | 应用入口 `pub fn main() -> !`：创建任务并 `start_scheduler()`（对应 FreeRTOS `main()`+`vTaskStartScheduler()`） |
| `example.rs` | 自带示例：`producer`(3) / `consumer`(2) / `heartbeat`(1) 三个任务，用 `static Queue<4,2>` 通信；不需要就删 |
| `my_led.rs` | **当前默认应用（用 HAL 门面重写）**：`blinker1`(PB12, 500 ms) / `blinker2`(PB13, 200 ms) / `button_watch`(PD8 上拉输入，按下翻转闪烁使能)；任务逻辑只依赖 `embedded-hal` 1.0 的 `OutputPin + StatefulOutputPin` / `InputPin` trait（`crate::hal`），实机用 `hal::stm32f4::GpioPin`，QEMU 用 `hal::mock::MockPin`，未启用 `hal` 的构建（RISC-V `--app`）退回 `platform::gpio`。换板子只改文件顶部三个 `Pin::new(...)` |
| `led.rs` | 板载 LED（**用户代码**）：文件顶部用户声明 `LED_PIN = Pin::new(Port::C,13)`、`LED_ACTIVE_LOW = true`，用 `gpio.rs` 的工具初始化并点亮/熄灭；换板子只改这两行声明 |

## 自己定义引脚、写自己的任务

**只改 `user/` 目录**（新增 `.rs` 文件 → 在 `mod.rs` 顶部 `mod 文件名;` → 在 `main()` 里 `task_create(...)`），
不用改内核 `src/`、平台层或 `Cargo.toml`。两步：

1. **声明引脚**：`const MY_PIN: Pin = Pin::new(Port::B, 5);`（`Port::A..=Port::K`，引脚号 `0..=15`）。
   然后调用**平台层**的 GPIO 驱动：`crate::platform::gpio::init_output(MY_PIN)` 或
   `init_input(MY_PIN, Pull::Up)`，再用 `write(MY_PIN, true/false)`、`toggle(MY_PIN)`、`read(MY_PIN)`。
   QEMU 没有 GPIO，这些调用自动空操作。寄存器操作全部在平台层（`src/platform/gpio.rs`），用户代码不写地址。
2. **写任务**（也可以用 HAL trait：`use crate::hal::{OutputPin, StatefulOutputPin, InputPin, DelayNs};`，参考 `my_led.rs` 的 `blink_loop<P: OutputPin + StatefulOutputPin>` / `button_loop<P: InputPin>` 泛型任务循环）：`extern "C" fn my_task(param: *mut u8) -> ! { loop { … delay_ms(500); } }`，永不返回；
   在 `main()` 里 `task_create(my_task, "my_task", 512, 参数, 优先级)`，最后 `start_scheduler()`。
   应用最多 6 个任务、每任务整块 4 KiB 静态栈、优先级 0..=255（越大越高）、不要用浮点。

逐步实战文档（含可复制完整示例、实测输出、验收标准与排错表）：**`docs/writing-a-task.md`**；API 对照与硬边界：`docs/app-writing-guide.md` §3–§6。

## 写自己的任务

1. 在 `mod.rs` 末尾的 `main()` 里加一行 `task_create(任务函数, "名字", 1024, 参数, 优先级);`；
2. 任务函数写成 `extern "C" fn 名字(param: *mut u8) -> !`（必须永不返回），可以用
   `delay_ms / delay_ticks / task_yield / ticks / tick_hz / task_count` 以及 `crate::kernel::{ipc, sync, sched, time}`；
3. 也可以在本目录新增文件，在 `mod.rs` 顶部用 `mod xxx;` 引入（`led.rs` 就是现成例子）；
4. 运行：

```bash
./run.sh --app --timeout 3              # ARM Cortex-M4 / QEMU mps2-an386
./run.sh --arch riscv --app --timeout 3 # RISC-V RV32 / QEMU virt（同一份用户代码）
```

机制：`src/lib.rs` 用 `#[path = "../user/mod.rs"] pub mod application;` 在 `app` feature 下把本目录挂进
`kestrel` 库（所以里面用 `crate::...`）；`user/` 不是独立 crate，也不需要改 `Cargo.toml`。

完整 API 对照表、硬边界（静态栈池 6×4 KiB、无任务删除/堆/动态加载）与常见错误：`docs/app-writing-guide.md`。
