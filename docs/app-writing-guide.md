# 应用代码编写指南（FreeRTOS 风格）

> **架构重构 M1（2026-12-22）迁移说明（先读）**
> - 应用源码目录是 **`applications/`**：入口是 `applications/mod.rs`。原默认示例 `applications/examples/my_led.rs`（LED/按键，从 **Board** 取资源）**已于 2026-12-24 删除**；当前唯一仓内示例是 `applications/examples/baro_logger.rs`（仅 F405，DPS310 采样）；另有未挂载的 `applications/examples/example.rs`。
> - 入口签名现在是 `pub fn main(board: Board) -> !`（`Board` 由 `runtime::boot()` 在平台初始化后传入；示例里各任务用 `Board::take()` 取同一份板级资源）。
> - **新应用推荐写法**：引脚来自 Board（`boards/kestrel_f405/pins.rs`），GPIO 操作用 HAL trait（`board.led_output(board.leds.led1)` 得到 `GpioPin`，再 `OutputPin::set_high/toggle` 等），不要直接写 `Pin::new(...)` 或调 `platform::gpio::*`。本文下方仍保留旧 `platform::gpio` 写法（旧 API 未被删除、继续兼容，供既有代码与 H743/QEMU 无 HAL 构建参考），新代码请对照 [`architecture/application-development.md`](architecture/application-development.md) 与 `applications/examples/baro_logger.rs`（原 `my_led.rs` 已删除）。
> - 分层规范与各层职责见 [`architecture/architecture-spec.md`](architecture/architecture-spec.md) / [`architecture/board-design.md`](architecture/board-design.md)。

> 目标：让"写任务"像 FreeRTOS 一样简单 —— 只写任务函数 + 一次创建调用。
> 现状与边界以本文件为准；缺陷与已知风险见 `docs/known-issues.md`（KI-030 记录本模块的边界）。

## 1. 三步写完一个应用

编辑 **`applications/`** 目录（与内核源码 `src/` 分开）：入口是 `applications/mod.rs` 的 `main()`，文件尾部 `pub fn main() -> !`；自带的三个示例任务在 `applications/examples/example.rs`，可直接改成你自己的或删掉。然后运行 `./run.sh --app`：

```rust
use crate::kernel::ipc::{Queue, Timeout};
use crate::tasks::*;                       // task_create / delay_ms / ticks / start_scheduler …

static APP_QUEUE: Queue<4, 2> = Queue::new();

extern "C" fn producer(param: *mut u8) -> ! {
    let mut seq = param as u32;             // param 就是创建时传进来的 void*
    loop {
        let _ = APP_QUEUE.try_send(&[seq, ticks()]);
        seq = seq.wrapping_add(1);
        delay_ms(200);                      // 相当于 vTaskDelay(pdMS_TO_TICKS(200))
    }
}

extern "C" fn consumer(_param: *mut u8) -> ! {
    let mut msg = [0u32; 2];
    loop {
        if APP_QUEUE.receive(&mut msg, Timeout::Forever).is_ok() {
            crate::kprintln!("seq={} tick={}", msg[0], msg[1]);
        }
    }
}

pub fn main() -> ! {
    // 对应 xTaskCreate(producer, "producer", 1024, (void*)1000, 3, NULL)
    task_create(producer, "producer", 1024, 1000usize as *mut u8, 3);
    task_create(consumer, "consumer", 1024, core::ptr::null_mut(), 2);
    start_scheduler()                       // 相当于 vTaskStartScheduler()，永不返回
}
```

`applications/` 目录结构：

```text
applications/
├── README.md     本目录说明（写任务三步走）
├── mod.rs        应用入口 main()：mod example; + 创建任务 + start_scheduler()
└── example.rs    示例三任务（producer/consumer/heartbeat）
```

新增文件（例如 `applications/examples/led.rs`）后在 `applications/mod.rs` 顶部写 `mod led;` 即可。`src/lib.rs` 以
`#[path = "../applications/mod.rs"] pub mod application;`（仅 `app` feature）把本目录挂进 `kestrel` 库 —— 所以用户代码用
`crate::...` 引用内核 API，**不是独立 crate**，也不需要在 `Cargo.toml` 增加 `[[bin]]`。内核 `src/` 不需要为写应用而改动。

仓库里自带的示例（生产者/消费者/心跳三任务，`applications/examples/example.rs`）就是上面这段的完整版本，可直接跑：

```bash
./run.sh --app --timeout 3            # ARM Cortex-M4 / QEMU mps2-an386
./run.sh --arch riscv --app --timeout 3   # RISC-V RV32 / QEMU virt（同一份应用代码）
```

实测输出（ARM，2026-12-18）：

```text
用户代码目录：applications/
示例任务创建结果: producer=true consumer=true heartbeat=true；已注册 3 个任务（start_scheduler 会自动补 idle）
[consumer@202] msg seq=1000 sent_at_tick=202 (name ptr=0xcbec)
[heartbeat] id=1 tick=203 hz=200 tasks=4 state=RUNNING
...
```

RISC-V 同一份代码同样运行（`架构：RISC-V RV32IMAC / QEMU virt (M-mode)`、`tasks=4`）。

## 2. API 对照表

| FreeRTOS | Kestrel (`kestrel::tasks`) | 说明 |
| --- | --- | --- |
| `xTaskCreate(fn, name, depth, param, prio, handle)` | `task_create(entry, name, stack_words, param, priority) -> bool` | 参数顺序一致；返回是否成功；`handle` 省略 |
| `void f(void *pvParameters)` | `extern "C" fn(*mut u8) -> !` | 必须永不返回 |
| `vTaskDelay(n)` | `delay_ticks(n)` | 睡 n 个节拍 |
| `vTaskDelay(pdMS_TO_TICKS(ms))` | `delay_ms(ms)` / `ms_to_ticks(ms)` | 按当前节拍频率换算（200 Hz → 1 tick = 5 ms） |
| `taskYIELD()` | `task_yield()` | 同优先级轮转 |
| `xTaskGetTickCount()` | `ticks()` | 累计节拍 |
| `vTaskStartScheduler()` | `start_scheduler()` | 自动补一个 idle 任务（优先级 0）后启动，永不返回 |
| `xTimerCreate` / `xTimerStart` / `xTimerStop` / `xTimerReset` | `Timer::new(period_ticks, reload)` / `start()` / `stop()` / `reset()` / `set_callback(cb, param)` | 软件定时器（K6）：`static MY_TIMER: Timer = Timer::new(5, true);`；先 `tasks::timer_service_start(prio, stack_words)` 起守护任务；回调在守护任务上下文执行（可阻塞，但不要在回调里停守护任务自己） |
| `vTaskNotifyGive(h)` / `ulTaskNotifyTake(clear, ticks)` | `notify_give(idx)` / `notify_take(clear_on_exit, timeout)` | 任务通知·计数型（K7）：直接投递到目标任务的通知计数，不需先建信号量 |
| `xTaskNotify(h, v, eSetBits)` / `xTaskNotifyWait(clear, wait, ticks)` | `notify_bits(idx, bits)` / `notify_wait_bits(clear_mask, wait_mask, timeout)` | 任务通知·位掩码型（K7）；`notify_set(idx, value)` 为 `eSetValue` |
| `vTaskDelete(NULL)` | `task_delete_self()` | 删除自己，永不返回（K5）：内核代释放仍持有的（已登记的）互斥锁，槽位与栈块在下一次 `task_create` 时复用 |
| `configTICK_RATE_HZ` | `tick_hz()` | 当前 200 Hz（QEMU 限制，见 KI-015） |
| `vTaskGetRunTimeStats` / `uxTaskGetSystemState` | `task_stats(index)` / `cpu_ticks(index)` / `task_count()` / `current_state_tag()` / `current_is_running()` | 诊断：状态、优先级、栈高水位/容量、栈底哨兵、被换出次数、累计 CPU 时间（tick，按节拍归属，K11） |

IPC / 同步对象的写法（与内核既有 API 一致，都是 `static` + 无堆）：

```rust
static Q: Queue<4, 2> = Queue::new();          // 容量 4 条、每条 2 字
static SEM: Semaphore = Semaphore::new(0);     // 计数信号量
static M: Mutex = Mutex::new();                // 带优先级继承的互斥锁（可 lock_timeout）
static REC: RecursiveMutex = RecursiveMutex::new(); // 递归互斥锁（同一任务可重复加锁）

let _ = Q.try_send(&[1, 2]);                   // 非阻塞；满则丢弃并计数
let _ = Q.send(&[1, 2], Timeout::Ticks(10));   // 阻塞发送，带超时
let mut m = [0u32; 2];
let _ = Q.receive(&mut m, Timeout::Forever);   // 阻塞接收
let _ = SEM.take(Timeout::Forever);            // 等一个计数
let _ = SEM.give();                            // 给一个计数
M.lock(); /* 临界区 */ M.unlock();             // 互斥（支持优先级继承）
let ok = M.lock_timeout(Timeout::Ticks(5));  // 限时加锁（K8）：Err(Timeout) 时不持有锁
REC.lock(); REC.lock(); REC.unlock(); REC.unlock();  // 递归锁（K8）：RecursiveMutex，N 层需 N 次解锁
let n = notify_take(true, Timeout::Ticks(10));       // 任务通知（K7）：计数型取走
let bits = notify_wait_bits(0xFFFF_FFFF, 0b0011, Timeout::Forever); // 位掩码等待并清位
```

## 3. 自己定义引脚（GPIO）——只改 `applications/`，不动内核与平台

**规则**：用户代码里只写**抽象引脚标号** `Pin::new(Port::X, n)`（例如 `Pin::new(Port::C, 13)` 就是 PC13），
由平台函数 `platform::resolve(pin)` 把它翻译成具体寄存器地址与位号（`PinMap`）。用户代码**不写任何寄存器地址**，
也**不需要改 `src/` 或 `Cargo.toml`**。

| 平台 | 可用引脚标号 | `resolve` 结果 |
| --- | --- | --- |
| STM32F407 实机 | `Port::A`…`Port::I`（PA…PI），引脚号 `0..=15` | `Some(PinMap)`（`RCC_AHB1ENR=0x40023830` 位 `1<<端口序号`；GPIOx 基址 `0x40020000+序号*0x400`） |
| STM32H743 实机 | `Port::A`…`Port::K`（PA…PK），引脚号 `0..=15` | `Some(PinMap)`：`moder / otyper / pupdr / idr / odr / bsrr / rcc_en / rcc_en_mask / pin` |
| QEMU ARM / RISC-V | 无 GPIO | `None`（用户代码自动空操作，同一份代码可编译可运行） |

寄存器级操作**由平台层负责**：[`src/platform/gpio.rs`](../src/platform/gpio.rs) 是平台提供的 GPIO 驱动，
用户代码只声明引脚并调用它（用户目录里不出现任何寄存器地址，也不直接读写 volatile 寄存器）：

| 函数（`crate::platform::gpio`） | 作用 |
| --- | --- |
| `init_output(pin) -> bool` | 配置为推挽输出（MODER=01、OTYPER=0、PUPDR=00），打开端口时钟；返回 `false` = 平台无此脚 |
| `init_input(pin, Pull::Up/Down/None) -> bool` | 配置为输入并设置上下拉 |
| `write(pin, high: bool)` | 输出高/低（写 BSRR，单周期） |
| `toggle(pin)` | 翻转输出电平 |
| `read(pin) -> Option<bool>` | 读引脚实际电平（IDR；QEMU 返回 `None`） |
| `read_output(pin) -> Option<bool>` | 读输出锁存值（ODR） |

写引脚时只用这几行；`applications/examples/led.rs` 是最小的真实例子（声明 PC13 + 调用上面 3 个函数）。

### 3.1 完整示例：自己声明两个引脚并各写一个任务

新建 `applications/my_app.rs`：

```rust
//! 用户自己的应用：一个引脚闪灯 + 一个引脚读按键。
use crate::platform::gpio;                    // 平台提供的 GPIO 驱动
use crate::platform::{Pin, Port};
use crate::tasks::*;                          // task_create / delay_ms / ticks / start_scheduler …

// ---- 自己声明引脚（只改这两行就能换脚；不知道接线的脚请对照板子原理图选）----
const LED_YELLOW: Pin = Pin::new(Port::B, 5);  // 例：PB5 接一颗高电平点亮的 LED
const BUTTON: Pin = Pin::new(Port::A, 0);      // 例：PA0 接按键，另一端到 GND（内部上拉，按下为低）

// ---- 任务 1：每 500 ms 翻转一次 LED ----
extern "C" fn blinker(_param: *mut u8) -> ! {  // 必须是 extern "C" fn(*mut u8) -> !，永不返回
    gpio::init_output(LED_YELLOW);
    loop {
        gpio::toggle(LED_YELLOW);
        delay_ms(500);
    }
}

// ---- 任务 2：轮询按键，按下就打印 ----
extern "C" fn button_watch(_param: *mut u8) -> ! {
    gpio::init_input(BUTTON, gpio::Pull::Up);
    loop {
        if gpio::read(BUTTON) == Some(false) {  // 读到低电平 = 按下（QEMU 上 read 返回 None）
            crate::kprintln!("[button] pressed at tick={}", ticks());
            delay_ms(200);                      // 简单消抖 / 防连发
        }
        delay_ms(10);
    }
}

/// 创建本文件的任务；返回 false 说明栈池或任务表满了。
pub fn start() -> bool {
    let ok1 = task_create(blinker, "blinker", 512, core::ptr::null_mut(), 2);
    let ok2 = task_create(button_watch, "button", 512, core::ptr::null_mut(), 3);
    ok1 && ok2
}
```

然后在 `applications/mod.rs` 里挂上它（只改用户目录）：

```rust
mod my_app;           // 在文件顶部，和 mod led; 并列

// 在 main() 里，led::init(); led::on(); 之后：
let ok = my_app::start();   // 也可以保留 example::start()，换掉即可；不要就删掉 mod example;
if !ok { crate::kprintln!("!! 任务创建失败"); crate::console::halt() }
start_scheduler()           // 永不返回；自动补 idle 任务
```

运行（不用改任何内核/平台源码，也不用改 `run.sh` 的调用方式）：

```bash
./run.sh --app --timeout 3                                              # QEMU ARM（引脚空操作，看日志）
./run.sh --arch riscv --app --timeout 3                                 # QEMU RISC-V（同一份用户代码）
cargo +stable build --release --no-default-features --features platform-stm32f407,app   # F407 实机（Cortex-M4F，HSI 16 MHz）
cargo +stable build --release --no-default-features --features platform-stm32h743,app   # H743 实机
# F407 的 probe-rs 芯片名是 STM32F407VE（其余命令同上）：download / reset / attach --protocol swd
# 实机烧录（详见 docs/stm32h743-port-log.md §3）：
#   probe-rs download --chip STM32H743ZI --protocol swd target/thumbv7em-none-eabi/release/KestrelOS
#   probe-rs reset    --chip STM32H743ZI
#   probe-rs attach --chip STM32H743ZI --protocol swd target/thumbv7em-none-eabi/release/KestrelOS
```

### 3.2 自己写任务时必须遵守的规则

| 规则 | 说明 |
| --- | --- |
| 签名 `extern "C" fn 名字(param: *mut u8) -> !` | 必须**永不返回**（`loop {}`）；返回会进陷阱 panic。`param` 就是 `task_create` 的第 4 个参数（整数传 `n as *mut u8`；静态数据传 `&X as *const _ as *mut u8`） |
| `task_create(entry, name, stack_words, param, priority)` | `stack_words` 取 `1..=1024`，按**够用的最小尺寸类**分配：≤256 → 256 字（1 KiB，2 块）、≤512 → 512 字（2 KiB，2 块）、否则 1024 字（4 KiB，3 块）；应用最多 **7** 个任务（`tasks::APP_TASK_POOL`，某类用尽即 `task_create` 返回 `false`）；总任务数上限 19（含 idle） |
| 优先级 `0..=255` | 数值越大越高；同优先级才时间片轮转 |
| 延时用 `delay_ms / delay_ticks`，让出用 `task_yield` | 不要忙等 `ticks()`，那会占满 CPU；节拍频率 `tick_hz()`（QEMU 200 Hz → 5 ms 量化；H743 1000 Hz → 1 ms） |
| 打印用 `crate::kprintln!(...)` | 只在任务上下文用；**不要**在中断处理里打印。单行输出占约 256 B 栈缓冲，任务栈 4 KiB 足够 |
| 不要用浮点 | 内核不保存 FPU 上下文（KI-007） |
| 无堆、无 `malloc`；结束任务是 `task_delete_self()` | 共享数据一律 `static`（`Queue<CAP, WORDS>`、`Semaphore`、`Mutex` 见 §2）；删除自己后槽位与栈块会被后续 `task_create` 复用（K5），但删除**其它**任务尚不提供 |
| 别占用调试脚 | SWD 用 PA13(SWDIO)/PA14(SWCLK)、复位 NRST；调试期间把它们改成普通 GPIO 会让 J-Link 掉线。已知用户板 PC13 接 LED（`applications/examples/led.rs` 占用） |
| 只有实机平台有 GPIO | STM32F407：`Port::A`…`Port::I`；STM32H743：`Port::A`…`Port::K`。QEMU 平台 `resolve` 返回 `None`，所有 `platform::gpio::*` 自动空操作；同一份用户代码三边都能编译运行 |
| GPIO 归平台管理 | 寄存器级操作在 `src/platform/gpio.rs` + 各平台 `resolve` 映射里；用户代码不写地址、不写 volatile |

## 4. 硬边界（务必按这个口径描述能力）

1. **静态栈池、三种尺寸类**（K4）：应用任务的栈来自内核静态池 `tasks::APP_TASK_POOL = 7` 块——
   小 `SMALL_STACK_WORDS = 256` 字（1 KiB）×2、中 `MEDIUM_STACK_WORDS = 512` 字（2 KiB）×2、
   大 `LARGE_STACK_WORDS = 1024` 字（4 KiB）×3。`stack_words` 必须 `1..=1024`（否则返回 `false`），
   分配时**向上取整到够用的最小类**（200 → 拿到 256 字；400 → 512 字；700 → 1024 字）；该类占满时
   **向上借用更大的类**（大块装小块永远安全），三类全满时 `task_create` 才返回 `false`。
2. **只能删除自己**：`tasks::task_delete_self()`（`vTaskDelete(NULL)` 对应物，K5）把当前任务
   置为 Dormant 并退役其 TCB，内核代它释放仍持有的（已登记进 `sync` 锁表的）互斥锁，等待者
   获得定向移交；它占的槽位与栈块在下一次 `task_create` 时被复用。删除**其它**任务
   （`vTaskDelete(handle)`）尚未提供——被远程删除的任务若不处于运行态，其等待对象里的
   等待位没有统一回收路径。任务函数仍必须 `-> !`：正常结束方式是最后调用
   `task_delete_self()`（意外返回会进 `task_exit_trap` panic）。
3. **单核、无堆、无动态加载**：没有 `malloc`，也没有 ELF 加载器；改 `applications/` 里的应用代码要重新编译（`./run.sh --app` 会做）。
4. **优先级是 0..=255 的数值**（越大越高），没有 `configMAX_PRIORITIES` 概念；
   同优先级才时间片轮转。
5. **任务默认以特权线程模式运行**。非特权（用户态）任务目前只有 `src/selftest.rs` 的
   `unpriv_entry` 手工建模（ARM 专属，经 `svc` 只能用 10 个系统调用），见 KI-001。
6. **没有 FreeRTOS 的事件组、队列集**（任务通知见 K7、软件定时器见 K6，均已提供）；IPC 是本项目的
   `Queue<CAP, WORDS>`（有界、异步、带超时与 ISR 安全）。
7. **没有 C 头文件级别的二进制兼容**：这是 Rust 风格的等价门面，不是 FreeRTOS 移植层。
8. **验证范围**：功能自测在 QEMU（mps2-an386 / virt）上全部通过；STM32H743 与 STM32F407 实机上演示固件与应用固件
   已实测；**STM32F407 的 release 与 debug 自测均 38/38（2026-12-20 实机复测；K13 的 `opt-level=1` 解掉 debug 停滞；此后新增 KI-032 断言，ARM 现为 39 条，实机待复位后复测）**、STM32H743 release 37/37（debug 待换板复测）；时钟未用外部仪器校准（KI-008）。

## 5. 任务表容量

`sched::MAX_TASKS = 19`（u32 就绪位图上限 32）。示例固件用 3 个应用任务 + 1 个 idle = 4；
自测固件注册 18 个静态任务（RISC-V 16 个）并用 `task_create` 动态创建任务；K5 起自删除/被终止的任务槽位会被后续 `task_create` 复用（ARM 实测复用被终止任务 `unpriv_bad` 的槽位 17）。

## 6. 常见错误

| 现象 | 原因 / 处理 |
| --- | --- |
| `task_create` 返回 `false` | 栈池 7 块（小 2 / 中 2 / 大 3）全被**存活**任务占满、任务表满（19，且无已退役槽位可复用）、或 `stack_words` 为 0/超 1024。任务退出用 `task_delete_self()` 后栈块会在下一次创建时归还 |
| 任务结束后想再建一个却失败 | 先确认它用了 `task_delete_self()`（而非死循环）；删除后槽位/栈块才会被回收复用 |
| 打印出现 `!! panic` 后停机 | 任务函数返回了（必须 `-> !`）或调用了会 `fail_fast` 的 MISUSE（见 KI-003/028） |
| 任务不运行 | 忘了 `start_scheduler()`；或优先级被更高的忙任务长期占用 |
| 队列消息丢失 | `try_send` 满时会丢弃（符合设计），要么增大容量、要么用阻塞 `send` |
| 时间不准 | 节拍 200 Hz → 5 ms 量化：`delay_ms(200)` 实际 200–205 ms（KI-015） |
