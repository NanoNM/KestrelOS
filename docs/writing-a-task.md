# 在 KestrelOS 上写一个任务（用户实战文档）

> **架构重构 M1（2026-12-22）路径变更提示**：应用源码已从 `user/` 迁到 `applications/`（入口 `applications/mod.rs`；原默认示例 `applications/examples/my_led.rs` 已于 2026-12-24 删除，当前示例为 `applications/examples/baro_logger.rs`，从 `boards/` 的 Board 取资源并经 HAL 操作）。本文所有示例仍按迁移前的 `user/` 路径书写（历史文本，未逐段重写）；命令不变（`./run.sh --app`、`./scripts/hw.sh --chip f405 --app`）。新写法以 `docs/architecture/application-development.md` 与 `docs/app-writing-guide.md` 顶部 M1 说明为准。

> 适用对象：拿到这块 **STM32H743 核心板**（或想先在 QEMU 上试）的开发者。
> 读完这份文档，你会知道**只改 `user/` 目录**如何：
> ① 声明自己要用的引脚 → ② 写任务函数 → ③ 创建并启动 → ④ 在 QEMU / 实机上运行与验收。
>
> 本文所有示例代码都实际放进 `user/` 编译并运行过（QEMU ARM、RISC-V、STM32H743 实机），
> 文末的"实测输出"是真实日志，不是示意。
> API 全景与硬边界另见 `docs/app-writing-guide.md`；实机烧录细节见 `docs/stm32h743-port-log.md`。

---

## 1. 先建立心智模型（30 秒）

```text
user/                   ← 你只改这里
├── mod.rs              ← 入口 main()：声明子模块、创建任务、start_scheduler()
├── led.rs              ← 自带的用户范例：声明 PC13 是 LED，调用平台驱动点灯
├── example.rs          ← 自带的三任务示例（producer/consumer/heartbeat），可删可改
└── my_app.rs           ← 你自己新建的任务文件（本文示例）

src/                    ← 内核与平台（写应用时不用动）
├── kernel/             ← 调度、时间、IPC、同步
├── platform/           ← 平台层：时钟/中断/控制台后端类型 + 引脚映射 resolve() + GPIO 驱动 gpio
└── rtt.rs、console.rs  ← 调试输出（RTT / 串口 / 半主机），由平台声明的后端类型选择
```

分工约定（用户明确要求，已落地）：

| 归谁 | 负责什么 |
| --- | --- |
| **用户代码 `user/`** | 声明引脚（哪根脚接了什么）、声明 LED 的极性、写任务逻辑、决定读/写时机 |
| **平台层 `src/platform/`** | 所有寄存器级操作：把 `Pin::new(Port::X, n)` 解析成地址（`resolve`）、`gpio` 驱动开时钟/配模式/写 BSRR/读 IDR；QEMU 上这些自动变成空操作 |
| **内核 `src/kernel/`** | 调度、节拍、阻塞唤醒、IPC、同步；完全不认识 GPIO/LED |

所以：**你不需要写任何寄存器地址，也不需要改 `src/`、`run.sh` 或 `Cargo.toml`。**

---

## 2. 四步写一个任务（只改 `user/`）

### 第 1 步：新建文件 `user/my_app.rs`（本文 §4 有完整可复制版本）

### 第 2 步：声明引脚（需要 GPIO 才写；只做计算/打印的任务可跳过）

```rust
use crate::platform::{Pin, Port};

const BOARD_LED: Pin = Pin::new(Port::C, 13); // PC13（这块板 LED 低电平点亮）
const BUTTON:   Pin = Pin::new(Port::A, 0);   // 例：PA0 接按键（请按你的板子原理图确认）
```

- 可用标号：**STM32F407** 为 `Port::A` … `Port::I`（PA…PI）；**STM32H743** 为 `Port::A` … `Port::K`（PA…PK）；引脚号都是 `0..=15`。
- 当前源码里的 `user/led.rs` 声明的是 `Port::C, 13`（原 H743 板的 LED）；若你换了 F407 板，按新板原理图改这两行即可，平台不用动。
- 已知事实只有一条：**这块 H743 核心板上 PC13 接一颗 LED，低电平点亮**。其它引脚接了什么，
  以你的板子原理图为准；不确定的脚别乱配成输出。
- 调试脚别占用：PA13(SWDIO)、PA14(SWCLK)、NRST —— 改成普通 GPIO 会让 J-Link 连不上。

### 第 3 步：写任务函数

```rust
extern "C" fn blink_task(_param: *mut u8) -> ! {   // 必须是 extern "C" fn(*mut u8) -> !
    let _ = gpio::init_output(BOARD_LED);          // 交给平台驱动配置成推挽输出
    loop {                                         // 必须永不返回
        gpio::write(BOARD_LED, false);             // 低电平 → 灯亮
        delay_ms(500);                             // 让出 CPU，睡 500 ms
        gpio::write(BOARD_LED, true);              // 高电平 → 灯灭
        delay_ms(500);
    }
}
```

要点：

- 签名固定为 `extern "C" fn(*mut u8) -> !`，**永不返回**（函数末尾不能自然结束，必须 `loop {}`）；
  意外返回会进陷阱并停机。
- 参数 `param` 就是 `task_create` 的第 4 个参数 `void*`：传整数用 `n as *mut u8`，传静态数据用
  `&STATIC as *const _ as *mut u8`，不需要就用 `core::ptr::null_mut()`。
- 周期性等待只用 `delay_ms / delay_ticks`（阻塞睡眠，让出 CPU）；**不要**用 `while ticks() < t {}` 忙等。
- 同优先级之间用 `task_yield()` 让出；不同优先级之间由调度器按优先级抢占。
- 打印用 `crate::kprintln!(...)`（只在任务上下文用，别在中断里打印）。

### 第 4 步：在 `user/mod.rs` 里挂上它，然后 `start_scheduler()`

```rust
// user/mod.rs 顶部：声明子模块（不需要 example 就把 mod example; 那一行和调用一起删掉）
mod led;
mod my_app;

// user/mod.rs 的 main() 里，led::init(); led::on(); 之后：
let ok = my_app::start();            // 你的 start() 内部调用 task_create
if !ok {
    crate::kprintln!("!! 任务创建失败（栈池耗尽或参数非法）");
    crate::console::halt()
}
start_scheduler()                    // 永不返回：启动调度器，自动补一个 idle 任务
```

`task_create` 的参数顺序与 FreeRTOS `xTaskCreate` 一致：

```rust
task_create(entry, name, stack_words, param, priority) -> bool
//          ^任务函数 ^名字  ^栈字数    ^void* ^优先级(0..=255,越大越高)
```

---

## 3. 运行与验收

### 3.1 在 QEMU 上先跑（最快，不用硬件）

```bash
cd /Users/wang/projs/KestrelOS
./run.sh --app --timeout 3               # ARM Cortex-M4 / QEMU mps2-an386
./run.sh --arch riscv --app --timeout 3  # RISC-V RV32 / QEMU virt（同一份用户代码）
```

QEMU 没有 GPIO：`platform::resolve` 返回 `None`，所有 `platform::gpio::*` 自动空操作
（`init_*` 返回 `false`、`read` 返回 `None`、`write` 什么都不做），任务照常运行、照常打印。
所以**引脚是否接对只能在实机上看**，QEMU 只能验证任务逻辑与 IPC。

### 3.2 在 STM32 实机上跑（J-Link + probe-rs）

**一条命令（推荐）**：在仓库根目录跑

```bash
./hw.sh --app                 # 默认 STM32F407（release）：编译 user/ → 烧录 → 复位 → 抓 RTT 日志（默认 3 s）
./hw.sh --app --chip h743     # STM32H743
./hw.sh --app --timeout 5     # 抓 5 s 日志；--log my.log 可另存
```

`hw.sh` 内部就是下面这几步的手工版（手工命令仍可用于排查）：

```bash
cd /Users/wang/projs/KestrelOS
cargo +stable build --release --no-default-features --features platform-stm32h743,app
ELF=target/thumbv7em-none-eabi/release/KestrelOS

probe-rs download --chip STM32H743ZI --protocol swd $ELF   # 烧录 + 校验
probe-rs reset    --chip STM32H743ZI                       # 复位并运行
probe-rs attach   --chip STM32H743ZI --protocol swd $ELF   # 抓 RTT 日志，Ctrl+C 结束
```

- `attach` 占用探针期间不能再执行 `read/download`（会报 USB `0xe00002c5`）；要读寄存器先结束 attach。
- F407 的芯片名是 `STM32F407VE`；H743 是 `STM32H743ZI`（`./hw.sh` 已按 `--chip` 选好）。
- 回读 GPIO 寄存器验证引脚状态（例：PC13 在 GPIOC，ODR bit13=1→高→灯灭，=0→低→灯亮）：

```bash
probe-rs read --chip STM32H743ZI --protocol swd b32 0x58020814 1   # GPIOC_ODR
# 0x00000000 → PC13 输出低（灯亮）；0x00002000 → PC13 输出高（灯灭）
```

### 3.3 验收标准（怎么算"任务写对了"）

| 检查项 | 通过标准 |
| --- | --- |
| 编译 | `--app` 构建成功且 **0 warning**（`user/` 里不要留未使用的函数/常量） |
| QEMU ARM | 启动日志出现 `我的任务创建: ...=true ... tasks=N`，周期性日志按预期间隔持续输出，无 panic/停机 |
| QEMU RISC-V | 同一份 `user/` 无需改动即可运行（只验证逻辑；GPIO 为空操作） |
| H743 实机 | RTT 日志正常输出你的任务日志；`tick_hz=1000`；GPIO 引脚效果与预期一致（如 LED 闪烁：反复读 ODR 能在 `0x00000000`/`0x00002000` 间切换） |
| 时间精度 | QEMU 200 Hz：`delay_ms(500)` 量化到 ±5 ms；H743 1000 Hz：±1 ms |

---

## 4. 完整示例：`user/my_app.rs`（复制即用，已实测）

四个任务演示四种最常见的写法：**自己声明引脚闪灯**、**生产者/消费者队列通信**、
**周期打印**、**读输入引脚**。

```rust
//! 示例应用：在 KestrelOS 上写自己的任务（复制这份文件改成你自己的即可）。

use crate::kernel::ipc::{Queue, Timeout};
use crate::platform::gpio;
use crate::platform::{Pin, Port};
use crate::tasks::*;

// ---- 1) 你自己声明的引脚（换脚只改这两行）----
const BOARD_LED: Pin = Pin::new(Port::C, 13);
const BUTTON: Pin = Pin::new(Port::A, 0);

// ---- 2) 任务间通信用的静态队列（容量 8 条、每条 2 个字）----
static EVENTS: Queue<8, 2> = Queue::new();

// ---- 3) 任务函数：必须 extern "C" fn(*mut u8) -> !，永不返回 ----
extern "C" fn blink_task(_param: *mut u8) -> ! {
    let _ = gpio::init_output(BOARD_LED);
    loop {
        gpio::write(BOARD_LED, false); // 低电平 → LED 亮（这块板 PC13 低电平点亮）
        delay_ms(500);
        gpio::write(BOARD_LED, true); // 高电平 → 灭
        delay_ms(500);
    }
}

extern "C" fn producer_task(_param: *mut u8) -> ! {
    let mut seq = 0u32;
    loop {
        let _ = EVENTS.try_send(&[seq, ticks()]);
        seq = seq.wrapping_add(1);
        delay_ms(200);
    }
}

extern "C" fn consumer_task(_param: *mut u8) -> ! {
    let mut msg = [0u32; 2];
    loop {
        if EVENTS.receive(&mut msg, Timeout::Forever).is_ok() {
            crate::kprintln!("[consumer] seq={} sent_at={} now={} hz={}", msg[0], msg[1], ticks(), tick_hz());
        }
    }
}

extern "C" fn button_task(_param: *mut u8) -> ! {
    let _ = gpio::init_input(BUTTON, gpio::Pull::Up);
    loop {
        if gpio::read(BUTTON) == Some(false) {
            crate::kprintln!("[button] 按下 tick={}", ticks());
            delay_ms(200);
        }
        delay_ms(10);
    }
}

// ---- 4) 创建任务并返回是否全部成功 ----
pub fn start() -> bool {
    let ok_n = task_create(blink_task, "blink", 512, core::ptr::null_mut(), 1);
    let ok_p = task_create(producer_task, "producer", 512, core::ptr::null_mut(), 3);
    let ok_c = task_create(consumer_task, "consumer", 512, core::ptr::null_mut(), 2);
    let ok_b = task_create(button_task, "button", 512, core::ptr::null_mut(), 4);
    crate::kprintln!(
        "我的任务创建: blink={} producer={} consumer={} button={} tasks={}",
        ok_n, ok_p, ok_c, ok_b, task_count()
    );
    ok_n && ok_p && ok_c && ok_b
}
```

对应的 `user/mod.rs`（替换掉示例调用）：

```rust
mod led;
mod my_app;          // 新增；不再需要 example 时把 mod example; 和 example::start() 一起删掉

use crate::tasks::*;

pub fn main() -> ! {
    // ……原有横幅与 led::init(); led::on(); 保持不变……
    let ok = my_app::start();
    if !ok { crate::console::halt() }
    start_scheduler()
}
```

### 实测输出（真实日志）

QEMU ARM（`./run.sh --app --timeout 3`）：

```text
Kestrel 应用固件（FreeRTOS 风格 task_create API）
我的任务创建: blink=true producer=true consumer=true button=true tasks=4
[consumer] seq=0 sent_at=208 now=210 hz=200
[consumer] seq=1 sent_at=250 now=250 hz=200
[consumer] seq=2 sent_at=290 now=290 hz=200
[consumer] seq=3 sent_at=330 now=330 hz=200
```

QEMU RISC-V（`./run.sh --arch riscv --app --timeout 3`，同一份用户代码）：

```text
我的任务创建: blink=true producer=true consumer=true button=true tasks=4
[consumer] seq=0 sent_at=7 now=7 hz=200
[consumer] seq=1 sent_at=47 now=47 hz=200
[consumer] seq=2 sent_at=87 now=87 hz=200
```

STM32H743 实机（release 固件，`probe-rs attach` 抓 RTT）：

```text
Kestrel 应用固件（FreeRTOS 风格 task_create API）
我的任务创建: blink=true producer=true consumer=true button=true tasks=4
[consumer] seq=0 sent_at=0 now=0 hz=1000
[consumer] seq=1 sent_at=200 now=200 hz=1000
[consumer] seq=2 sent_at=400 now=400 hz=1000
[consumer] seq=3 sent_at=600 now=600 hz=1000
```

实机读 `GPIOC_ODR`（`0x58020814`）多次采样：`00002000 → 00000000 → 00002000 …`
（bit13 在高低间切换 = `blink_task` 真的在闪灯）。

> 说明：`button_task` 在 QEMU 上 `read` 恒为 `None`，不会打印；在实机上 PA0 若悬空/未接按键，
> 内部上拉会让它读到高电平，也不会打印。接上按键（另一端到 GND）后按下会打印 `[button] 按下 tick=…`。

---

## 5. 引脚速查（平台驱动 `crate::platform::gpio`）

| 函数 | 作用 |
| --- | --- |
| `gpio::init_output(pin) -> bool` | 配成推挽输出（开端口时钟、MODER=01、OTYPER=0、PUPDR=00）；`false` = 平台没有这根脚（QEMU） |
| `gpio::init_input(pin, gpio::Pull::Up / Down / None) -> bool` | 配成数字输入并设内部上下拉 |
| `gpio::write(pin, high: bool)` | 输出高/低（写 BSRR，单周期、无读改写竞争） |
| `gpio::toggle(pin)` | 翻转输出电平 |
| `gpio::read(pin) -> Option<bool>` | 读引脚实际电平（IDR）；QEMU 返回 `None` |
| `gpio::read_output(pin) -> Option<bool>` | 读输出锁存值（ODR） |

- `pin` 都是你自己声明的 `const XXX: Pin = Pin::new(Port::X, n);` 常量。
- 平台不认识该引脚（QEMU，或端口/引脚号越界）时：`init_*` 返回 `false`、`write/toggle` 空操作、
  `read/read_output` 返回 `None`。**所以同一份代码不需要 `#[cfg]` 就能在仿真器与实机上都编译运行。**
- 电压/速度档位（OSPEEDR）、复用功能（AF）暂未提供驱动，需要时再扩展平台层。

---

## 6. 任务 API 速查

### 6.1 `crate::tasks`（FreeRTOS 风格门面）

| 函数 | 对应 FreeRTOS | 说明 |
| --- | --- | --- |
| `task_create(entry, name, stack_words, param, priority) -> bool` | `xTaskCreate` | 从静态栈池按尺寸类分配（K4）：≤256 → 1 KiB 块（2 块）、≤512 → 2 KiB 块（2 块）、否则 4 KiB 块（3 块）；取够用的最小类，该类满了向上借用更大的块 |
| `delay_ticks(n)` / `delay_ms(ms)` / `ms_to_ticks(ms)` | `vTaskDelay(pdMS_TO_TICKS(ms))` | 阻塞睡眠，让出 CPU |
| `task_yield()` | `taskYIELD()` | 同优先级轮转到下一个就绪任务 |
| `ticks()` / `tick_hz()` | `xTaskGetTickCount()` / `configTICK_RATE_HZ` | 节拍计数与频率（QEMU 200 Hz，H743 1000 Hz） |
| `task_count()` | `uxTaskGetNumberOfTasks` | 已注册任务数（含 idle） |
| `current_state_tag()` / `current_is_running()` | — | 诊断："RUNNING"/"READY"/"BLOCKED"/"DORMANT" |
| `start_scheduler() -> !` | `vTaskStartScheduler()` | 自动补 idle（优先级 0）后启动，永不返回 |

### 6.2 IPC 与同步（`crate::kernel::ipc` / `crate::kernel::sync`，`static` 定义、无堆）

```rust
use crate::kernel::ipc::{Queue, Timeout};
use crate::kernel::sync::{Mutex, Semaphore};

static Q: Queue<4, 2> = Queue::new();       // 容量 4 条、每条 2 个 u32
static SEM: Semaphore = Semaphore::new(0);  // 计数信号量
static M: Mutex = Mutex::new();             // 带优先级继承的互斥锁（非递归；可 M.lock_timeout(Timeout::Ticks(5)) 限时）
static REC: RecursiveMutex = RecursiveMutex::new(); // 递归互斥锁（同一任务可重复加锁，按层数解锁，K8）

let _ = Q.try_send(&[1, 2]);                // 非阻塞；满则丢弃（计入 full_events）
let _ = Q.send(&[1, 2], Timeout::Ticks(10));// 阻塞发送；Timeout::{Immediate, Ticks(n), Forever}
let mut m = [0u32; 2];
let _ = Q.receive(&mut m, Timeout::Forever); // 阻塞接收；队列关闭返回 Err(WaitError::Closed)
let _ = SEM.take(Timeout::Ticks(50));       // 等计数；超时返回 Err(WaitError::Timeout)
let _ = SEM.give();
M.lock(); /* 临界区：不要在这里 delay/打印太久 */ M.unlock();
```

经验法则：**跨任务共享的数据用 `static` 队列/信号量/互斥锁保护**，不要用普通 `static mut`；
同优先级靠时间片/`task_yield`，不同优先级靠抢占。

---

## 7. 写任务必须遵守的规则（硬边界）

| 规则 | 原因 / 后果 |
| --- | --- |
| 任务函数 `extern "C" fn(*mut u8) -> !` 永不返回 | 返回会进 `task_exit_trap` 停机 |
| 应用最多 **7** 个任务（`tasks::APP_TASK_POOL`），受尺寸类配额约束 | 小类（≤256 字）2 块、中类（≤512 字）2 块、大类（1024 字）3 块；先取够用最小类，空了向上借用更大的块；7 块全占满时 `task_create` 返回 `false`。总任务数上限 19（含 idle） |
| `stack_words` 必须在 `1..=1024` | 超限/为 0 直接返回 `false`；按"够用的最小尺寸类"分配（≤256 → 1 KiB、≤512 → 2 KiB、否则 4 KiB；该类满了向上借用更大的块），K4 |
| 优先级 `0..=255`，越大越高 | 同优先级才轮转；最高优先级的死循环任务会饿死所有低优先级任务 |
| 浮点（ARM） | K9 起可用：目标 `thumbv7em-none-eabihf`，FPU 上下文随切换保存/恢复（单精度硬件浮点；`f64` 走软浮点库）；浮点任务每个异常帧多 104 B 栈，别给它小栈块。RISC-V RV32IMAC 无 FPU（软浮点库） |
| 无堆、无 `malloc`；结束用 `task_delete_self()` | 共享数据一律 `static`；`task_delete_self()`（K5）删除自己后 TCB 退役、槽位与栈块由后续 `task_create` 复用。**删除其它任务**（`vTaskDelete(handle)`）未提供（KI-032） |
| 只在任务上下文打印 `crate::kprintln!` | 打印慢；中断里打印会破坏实时性 |
| 不要在 `Mutex` 已持有时再 `lock` 同一把 | 非递归 `Mutex` 会 `fail_fast` 停机（KI-003/KI-028）；要递归请用 `RecursiveMutex`（K8，上限 8 层） |
| 改 `user/` 后要重新编译 | 没有 ELF 加载器/动态加载；`./run.sh --app` 会自动重编 |
| 平台/内核行为有疑问先查 `docs/known-issues.md` | 已知缺陷与边界都登记在那里（KI-031：H743 实机自测套件未通过，但应用固件正常） |

---

## 8. 常见问题排查

| 现象 | 排查方向 |
| --- | --- |
| `task_create` 返回 `false` | 栈池 7 块全被存活任务占用；或 `stack_words` 为 0 / 超 1024；或总任务表满（19） |
| 启动后没有任何输出 | 忘了 `start_scheduler()`；或 `main()` 在创建任务前就 `halt()` 了；或任务函数一开始就 panic 停机 |
| 打印 `!! panic` 后停住 | 任务函数返回了（必须 `loop {}` 永不返回）；或触发了 `fail_fast`（递归加锁、解锁非持有者等） |
| 任务像是"不运行" | 更高优先级任务在忙等（用 `delay_*` 而不是 `while ticks()`）；或 `delay_ms` 之外没有让出点 |
| 实机上 LED 不亮 | 确认引脚声明正确（PC13）、`gpio::init_output` 调用了；用 `probe-rs read … 0x58020814 1` 看 ODR bit13；确认是 `platform-stm32h743,app` 固件且烧录成功 |
| 实机 attach 报 USB `0xe00002c5` | 上一个 `probe-rs` 进程还占着探针：结束 attach/等一秒再试；仍失败按 `docs/stm32h743-port-log.md` 处理 |
| 时间不准 | QEMU 节拍 200 Hz → `delay_ms(500)` 可能有 ±5 ms 量化；H743 为 1 ms 量化 |
| 队列消息丢失 | `try_send` 在满时按设计丢弃；改用阻塞 `send(msg, Timeout::…)` 或加大容量 |
| `user/` 编译告警 | 删掉不用的 `mod`/函数；示例的 `example.rs` 不用时连 `mod example;` 一起删 |

---

## 9. 本次文档配套验证记录（2026-12-19）

- 把 §4 的 `user/my_app.rs` 原样放进 `user/`、按 §2 第 4 步改 `user/mod.rs`：
  - QEMU ARM `--app`：构建 0 warning，输出见 §4"实测输出"；
  - QEMU RISC-V `--app`：同一份代码输出正常；
  - H743 release 构建 0 warning；烧录后 RTT 输出正常，`GPIOC_ODR` 在 `0x00002000`/`0` 间切换。
- 验证完毕后已把 `user/` 恢复为仓库默认内容（`mod.rs` + `led.rs` + `example.rs`），并重新烧回默认应用固件。
