<p align="center">
  <img src="KestrelOS.png" alt="KestrelOS logo" width="420">
</p>

<h1 align="center">KestrelOS</h1>

<p align="center">
  从零编写的 Rust <code>no_std</code> 实时操作系统内核<br>
  单核 · 静态内存 · 固定优先级抢占 · 有界异步 IPC · 同一份内核跑 Cortex-M 与 RISC-V
</p>

<p align="center">
  <img alt="Language: Rust" src="https://img.shields.io/badge/language-Rust-orange">
  <img alt="no_std" src="https://img.shields.io/badge/no__std-yes-blue">
  <img alt="Targets" src="https://img.shields.io/badge/targets-thumbv7em%20%7C%20riscv32imac-informational">
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-STM32F407%20%7C%20STM32H743%20%7C%20QEMU-informational">
  <img alt="License: AGPL-3.0-only" src="https://img.shields.io/badge/license-AGPL--3.0--only-red">
</p>

---

## 简介

KestrelOS 是一个从零写起的 Rust `no_std` 实时内核：**固定优先级抢占调度、有界异步 IPC、
带优先级继承的互斥锁（可选递归 + 限时等待）、计数信号量、任务通知、静态任务栈、MPU/PMP 硬件护栏**。它从第一天起就按
"**同一份通用内核 + 多个独立架构/平台端口**"设计，并且只信任**可复现的实测输出**：
每个里程碑都有 QEMU 自测日志，真实芯片上用 J-Link + probe-rs 烧录、RTT 抓日志、DWT 周期计数器量时间。

> **当前状态（测试基线、完成度、阶段、阻塞、下一阶段）只在 [`STATUS.md`](STATUS.md) 维护** —— 本 README 不再重复测试数量；
> 每条结果绑定日期/commit/构建/平台/命令/日志，未验证项标 `NOT VERIFIED`。
> 测试方法与记录规则见 [`docs/testing.md`](docs/testing.md)，实机证据索引见 [`docs/hardware-validation.md`](docs/hardware-validation.md)，
> 未来计划见 [`docs/development-roadmap.md`](docs/development-roadmap.md)，缺陷见 [`docs/known-issues.md`](docs/known-issues.md)，版本变更见 [`CHANGELOG.md`](CHANGELOG.md)。
> 硬实时是目标而非已证明结论：已测部分见 [实时性实测](#实时性实测f407-release)，未测部分见 `docs/realtime.md` §3。

> **作者与贡献**：本项目绝大部分代码、测试与文档由 AI 编程代理 **dsh4.1f** 编写；人类作者负责提出需求、决定方向、审阅并验收每一次改动。

## 平台支持（结果见 STATUS.md）

| 平台 | Cargo feature | 自测 | 演示 / 应用固件 | 实时性 |
| --- | --- | --- | --- | --- |
| QEMU `mps2-an386`（Cortex-M4，默认） | `platform-qemu-mps2-an386` | ✅ 有证据（仅功能证据：无周期计数器） | ✅ `./run.sh --app` | 仅功能证据 |
| QEMU `virt`（RISC-V RV32IMAC） | `platform-qemu-virt-riscv32` | ✅ 有证据（第二 ISA 回归） | ✅ 同一份用户代码 | — |
| **STM32F407**（Cortex-M4F，512K Flash / 128K SRAM / 64K CCM） | `platform-stm32f407` | ✅ release + debug 有实机证据 | ✅ RTT 日志 | ✅ 第一批实测（见下表） |
| **STM32H743**（Cortex-M7，1024K Flash / 512K AXI SRAM） | `platform-stm32h743` | 🟨 release 有实机证据；debug / 负向 `NOT VERIFIED` | ✅ RTT 日志 | — |

具体数字、commit、证据路径：见 [`STATUS.md`](STATUS.md) §3–§6。负向用例清单：`recursive`、`unlock-not-owner`、`mpu-guard`（ARM MPU / RISC-V PMP）、`unpriv`（仅 ARM）、`stack-overflow`（K3，双 ISA）、`usage-fault`（仅 ARM）。

## 快速开始

**依赖**：macOS / Linux、Rust **stable**（本项目统一用 `cargo +stable`，实测 1.99.1）、目标
`thumbv7em-none-eabihf`（ARM，硬件浮点；K9 起）与 `riscv32imac-unknown-none-elf`、QEMU（`qemu-system-arm` / `qemu-system-riscv32`，实测 11.1.0）。
实机另需 SEGGER J-Link 与 `probe-rs`（实测 0.32.0）。

### QEMU（无需硬件）

```bash
# 写自己的任务：改 applications/ 目录（applications/mod.rs 是入口；引脚从 boards/ 的 Board 资源取），然后运行
./run.sh --app --timeout 3        # 应用固件：Board(mock) + HAL + task_create；ARM / RISC-V 同一份应用代码

# Cortex-M4 / QEMU mps2-an386
./run.sh --check --selftest       # 内核纯度检查 + 构建自测固件 + 运行；退出码 0 = 自测全过（计数见 STATUS.md）
./run.sh --timeout 4              # 常驻演示：优先级调度 + 节拍事件通道 + 异步日志服务
./run.sh --release --selftest     # release 自测
./run.sh --lang en --selftest     # 英文文本（默认中文）

# 交叉验证：RISC-V RV32IMAC / QEMU virt（同一份内核、同一套自测源码）
./run.sh --arch riscv --selftest  # RISC-V 自测全过
./run.sh --arch riscv --app --timeout 3

# 负向测试
./run.sh --neg recursive          # 递归加锁必须 FAIL-FAST 停机
./run.sh --neg unlock-not-owner   # 非持有者解锁必须停机
./run.sh --neg mpu-guard          # 硬件护栏越权访问（ARM MPU / RISC-V PMP）
./run.sh --neg unpriv             # ARM 非特权线程模式硬件实证（CONTROL.nPRIV=1）
./run.sh --neg stack-overflow      # K3：任务踩坏栈底哨兵 → 切换时检测到并 FAIL-FAST

./run.sh --realtime               # 实时性探针：QEMU 无周期计数器 → 打印说明后退出（不伪造数据）
./run.sh --help
```

### 真实芯片（J-Link + probe-rs）

```bash
./scripts/hw.sh --app                     # 默认 STM32F407（release）：编译 applications/（board-kestrel-f405）→ 烧录 → 复位 → 抓约 3 s RTT 日志
./scripts/hw.sh --selftest                # release 自测：等结论行并判定通过/失败（脚本不写死数字；当前结果只看 STATUS.md）；--debug 加 `--debug` 也能跑完（K13）
./scripts/hw.sh --realtime                # 实时性探针（DWT CYCCNT），打印 [RT] 统计行
./scripts/hw.sh --timeout 4               # 演示固件
./scripts/hw.sh --chip h743 --app         # 换 STM32H743（芯片名 STM32H743ZI；F407 是 STM32F407VE）
./scripts/hw.sh --help                    # 全部选项：--debug / --verify / --log FILE / --no-build / --build-only / --speed kHz
```

`scripts/hw.sh` 流程（根 `hw.sh` 为兼容垫片）：`cargo +stable build --no-default-features --features platform-stm32<chip>[,app|selftest|realtime]`
→ `probe-rs reset` → `download`（失败自动复位重试一次）→ 可选 `verify` → `reset` → `attach` 抓 RTT → 日志打印与判定。

## 已实现能力

### 内核（`src/kernel/`，不含任何架构/平台标识符）

- **调度**：固定优先级抢占（`u32` 就绪位图，`MAX_TASKS = 19`）、同优先级时间片轮转（默认 2 tick）、
  阻塞/唤醒、延时/超时、`delay_until`；切换只在异常/陷阱边界发生。
- **IPC**：有界异步 `Queue<CAP, WORDS>`：`try_send / try_receive`、阻塞发送/接收、`Timeout::{Immediate, Ticks(n), Forever}`、
  `close`、ISR 安全、优先级唤醒，以及内核自带的节拍事件通道；满时返回 `Full` 不覆盖，丢弃有计数。
- **同步**：计数信号量 `Semaphore`；**带优先级继承**的非递归互斥锁 `Mutex`（有效优先级传播 / 定向移交 / 解除后恢复基础优先级 /
  链式继承 A→B→C）。
- **失败即停**：调用方违约（递归加锁、非持有者解锁等）走始终生效的 `fail_fast`，打印 `FAIL-FAST:` 并停机。
- **运行时栈溢出检测**（K3）：每次任务被换出时检查栈底哨兵，被踩坏即 `fail_fast`（`--neg stack-overflow` 双 ISA 验证）。
- **运行时统计**（K11）：`tasks::task_stats(index)` / `tasks::task_find(name)` 返回状态、基础/有效优先级、栈高水位、栈容量、栈基址、哨兵完好、被换出次数、**累计 CPU 时间**（`cpu_ticks`，按节拍记给当时正在运行的任务）；`tasks::cpu_ticks(index)` O(1) 入口。
- **每任务栈底护栏**（K12 部分，ARM）：`tasks::task_enable_stack_guard(index)` 打开后，该任务运行期间 MPU 区域 0 被 PendSV 编程为 `[栈底向下对齐 32 B − 32, 对齐点)` 的无访问区，栈向下越界即触发 MemManage；切出后撤掉。未启用护栏的任务不触碰区域 0（负向 `mpu-guard` 手工区域 0 不受影响）。
- **tickless idle**（K10，ARM SysTick）：空闲（无就绪任务）时把 SysTick 重编程为"下一个截止时刻才响"（阻塞任务超时 / 软件定时器取最近者，单次上限 32 拍），中断入口按批量补记 `ticks()` 并照常发布节拍事件；被提前唤醒时由端口读 `CVR` 补记已过拍数。RISC-V 端口未注册钩子 → 自动退化为逐拍节拍。
- **硬件 FPU 上下文**（K9，ARM）：目标切到 `thumbv7em-none-eabihf`，启动时置 `CPACR` 打开 CP10/CP11、`FPCCR` 只清 `LSPEN`（急切换、保留 `ASPEN` 自动置 FPCA）；`PendSV` 按 `EXC_RETURN` bit4 区分基本帧/扩展帧（帧类型随 context 的 bit0 存进 TCB），扩展帧额外 `vstmdb/vldmia {d8-d15}` 保存 S16–S31，恢复时按帧类型重建 `EXC_RETURN`。两个同优先级浮点任务逐位正确（自测 `api.fpu_context_saved_on_switch`，ARM 专属）。RISC-V RV32IMAC 无 FPU，不涉及。
- **软件定时器**（K6）：静态 `kernel::timer::Timer`（`new(period_ticks, reload)` / `start` / `stop` / `reset` / `set_callback`），节拍中断里 O(8) 原子扫描到期 → 任务通知唤醒守护任务 `tasks::timer_service_start(prio, stack)` → 回调在守护任务上下文执行（可调用阻塞 API）。
- **递归互斥锁与限时加锁**（K8）：`sync::RecursiveMutex`（同一任务可重复加锁，按层数解锁，上限 8 层）与 `Mutex::lock_timeout(Timeout)` / `RecursiveMutex::lock_timeout(Timeout)`（超时返回 `Err(Timeout)`、被定向移交优先于超时判定、不残留继承提升）。
- **任务通知**（K7）：`tasks::notify_give / notify_take`（计数型）与 `tasks::notify_bits / notify_wait_bits`（位掩码型）——直接把通知投递到目标任务，无需先建同步对象；先投递后等待也能收到。
- **任务删除与槽位/栈池复用**（K5）：`tasks::task_delete_self()`（`vTaskDelete(NULL)` 对应物）——内核代已退出任务释放仍持有的互斥锁（等待者获得定向移交），退役其 TCB；下一次 `task_create` 复用同一槽位与同一块栈，不泄漏（自测 `api.task_delete_reuse` 双 ISA 验证）。
- **静态内存**：任务、栈、TCB、队列全部编译期确定，无堆、无分配失败路径。

### 保护域（M7）

- **ARM MPU**（QEMU M4 / F407 8 区域，H743 16 区域；`PRIVDEFENA`）+ MemManage：栈底无访问护栏、非特权任务只读 Flash 区域、
  **非特权任务 + SVC 系统调用门**（`SYS_YIELD / EXIT / REPORT / WRITE / LOCK / UNLOCK / SEM_TAKE / SEM_GIVE / Q_SEND / Q_RECV`）；
  违规的非特权任务被**终止并释放其持有的锁**，调度器继续；特权故障仍停机。
- **RISC-V PMP**（16 条 NAPOT 锁定条目）无访问护栏 + access fault 分类（`mcause`/`mtval`）。
- **每任务栈底护栏**（K12 部分）：`tasks::task_enable_stack_guard(index)` 打开后，该任务运行期间 MPU 区域 0 被编程为它自己的栈底 32 B 无访问区（切出即撤）。
- 余项（通用非特权应用创建 API、每任务数据/只读区域、RISC-V U 模式等）见 `docs/known-issues.md` KI-001。

### 任务编写（FreeRTOS 风格，改 `applications/`；硬件资源从 `boards/` 的 Board 取）

```rust
use crate::tasks::*;

extern "C" fn my_task(param: *mut u8) -> ! {        // 必须永不返回
    loop {
        crate::kprintln!("tick={}", ticks());
        delay_ms(500);                               // 对应 vTaskDelay(pdMS_TO_TICKS(500))
    }
}

pub fn start() -> bool {                             // 在 applications/mod.rs 的 main(board) 里调用
    task_create(my_task, "my_task", 512, core::ptr::null_mut(), 3)
}
```

- API：`task_create(entry, name, stack_words, param, priority)`、`delay_ms / delay_ticks / ms_to_ticks / task_yield /
  ticks / tick_hz / task_count / current_state_tag / start_scheduler`（自动补 idle）、
  `delay_until / delay_periodic`（周期任务不漂移）、`set_self_priority`（运行时改优先级，立即生效抢占）、
  `task_delete_self`（自删除，槽位/栈块复用）、`task_terminate`（终止任意其它任务，KI-032）、`task_create_unprivileged`（非特权应用任务 + 每任务栈/数据 MPU 区域，KI-001）、`notify_give/notify_take/notify_bits/notify_wait_bits`（任务通知）、
  `timer_service_start + kernel::timer::Timer`（软件定时器）、`task_stats/task_find/cpu_ticks`（运行时统计）、
  `task_enable_stack_guard`（每任务栈底护栏，ARM）。
- 引脚：用户代码只写抽象标号 `Pin::new(Port::X, n)`，由平台 `resolve()` 翻译成寄存器地址，
  `platform::gpio`（`init_output / init_input / write / toggle / read / read_output`）完成寄存器操作。
- 一步步的实战文档（含可复制示例、实测输出、验收标准、排错表）：**`docs/writing-a-task.md`**。

### 真实芯片端口

| | STM32F407 | STM32H743 |
| --- | --- | --- |
| 内核 / 时钟 | Cortex-M4F，HSI 16 MHz（未切 PLL） | Cortex-M7，HSI 64 MHz（未切 PLL） |
| 存储 | Flash 512K @0x08000000；SRAM 128K @0x20000000；CCM 64K 放启动栈与 RTT 缓冲 | Flash 1024K；AXI SRAM 512K |
| 控制台 | SEGGER RTT（独立模块 `src/rtt.rs`，8 KiB 上行环形缓冲） | 同左 |
| GPIO | GPIOA…GPIOI（AHB1） | GPIOA…GPIOK（AHB4） |
| 节拍 | 1 kHz（`reload = 15999`） | 1 kHz（`reload = 63999`） |
| 端口日志 | `docs/stm32f407-port-log.md` | `docs/stm32h743-port-log.md` |

平台层只保存**硬件事实与抽象**（时钟常量、`resolve` 引脚映射、GPIO 驱动、控制台后端类型 `ConsoleBackend`）；
RTT 协议、控制台分发各自独立；LED/按键等板级引脚声明在 `boards/kestrel_f405/pins.rs`（Board 层），示例应用在 `applications/examples/`（Application 层；当前唯一示例是仅 F405 的 `baro_logger.rs`，LED 示例 `my_led.rs` 已于 2026-12-24 删除）。

### 实时性实测（F407 release）

工具：`src/realtime.rs` 探针（./scripts/hw.sh --realtime`）+ DWT `CYCCNT`，空载单周期任务负载，1 kHz 节拍，release 构建。

| 指标 | 实测 |
| --- | --- |
| 节拍唤醒间隔抖动（n=200） | avg 15980 周期（998.75 µs），**spread 12 周期 = 750 ns** |
| 节拍漂移（3×1000 拍） | **+1 ~ +2 ppm**（相对 CPU 时钟；无软件丢拍） |
| IPC 唤醒 + 抢占（`try_send` → 高优先级阻塞接收者恢复） | avg **110.6 µs**（1770 周期），max 139.7 µs |
| 同优先级 `task_yield` 往返（两次切换） | avg **90.1 µs**（1441 周期）；单次切换估计 ≈45 µs，最坏 ≈59.6 µs |
| debug 构建对照 | 节拍循环 1.137 ms（> 标称 1 ms）、IPC 唤醒 1.66 ms——debug 数字不能代表实时性 |

完整原始日志、方法与边界：**`docs/realtime-measurements-f407.md`**、`docs/realtime.md`。
**未测**：外部中断延迟、最长关中断/临界区、WCET、拥挤负载最坏值、H743 实时性、HSI 绝对时钟误差。

## 硬边界与已知问题

- **静态内存，栈按尺寸取块**（K4）：应用任务的栈来自静态栈池 `APP_TASK_POOL = 7` 块，三个尺寸类——小 256 字（1 KiB）×2、中 512 字（2 KiB）×2、大 1024 字（4 KiB）×3；`task_create(stack_words)` 按"够用的最小类"分配（向上取整），该类占满时向上借用更大的类，三类全满才返回 `false`；
  `MAX_TASKS = 19`（含自动 idle）；任务删除只支持删除**自己**（`task_delete_self`，槽位/栈块可复用；删除其它任务未提供）；无堆、无动态加载。
- **FPU**（K9）：ARM 目标为 `thumbv7em-none-eabihf`，任务可用单精度硬件浮点，FPU 上下文随切换保存/恢复（S0–S15/FPSCR 由硬件扩展帧、S16–S31 由 PendSV 软件保存）；RISC-V RV32IMAC 无 FPU。`thumbv7em-none-eabi` 软浮点目标不再使用。
- **互斥锁**：`sync::Mutex` 非递归（重复加锁 `fail_fast`）但可 `lock_timeout(Timeout)`；`sync::RecursiveMutex` 可递归（上限 8 层）。**仍无**死锁检测/优先级天花板（KI-002 剩余部分）。
- **保护域**（KI-001）：每任务**栈底护栏**已可按任务开启（K12 部分）；仍无通用非特权应用创建 API、每任务数据/只读区域、RISC-V U 模式/PMP 按任务区域。
- 信号量 `give` 饱和静默、无关闭语义（KI-012）等其余边界见登记册。
- **实机 debug 自测停滞**（KI-031：根因=debug 构建每拍内核开销超 1 ms 周期，K13 已缓解；当前各平台结果见 `STATUS.md`）。
- 完整登记册（带 goto 锚点与状态标记）：**`docs/known-issues.md`**。

## 路线图

- **已完成**：M1 裸机启动/控制台 → M2 节拍 → M3/M4 任务与上下文切换 → M5 抢占调度 → M6 有界 IPC →
  M7 同步原语与硬件保护域 → STM32H743 / STM32F407 实机端口 → 实时性第一批实测 → **M8 FPU 上下文（= 内核 K9，ARM QEMU 与 F407 实机均已验证）**；
  内核机制 K1–K11（见 `docs/kernel-completion-plan.md`）。
- **待实现（无人机飞控方向，M9–M14）**：**`docs/development-roadmap.md`**（原 `flight-controller-roadmap.md`，旧路径留指针）
  （M9 HSE+PLL 168 MHz → M10 SPI+DMA IMU 驱动 → M11 PWM/DShot + RC 输入 → M12 实时性证据补全 →
  M13 看门狗/failsafe/参数存储 → M14 飞控应用）。每阶段带验收标准与进度日志，逐项推进。

## 项目结构

```text
src/
├── hal/                 HAL 门面（embedded-hal 1.0 + 自研 serial/dma/irq + CsSpiDevice）+ stm32f4 Adapter + mock
├── arch/armv7m/         Cortex-M 端口：异常向量、PendSV 切换、任务栈、MPU、SVCall 系统调用门、DWT 周期计数器
├── arch/riscv32/        RISC-V 端口：启动、陷阱帧、PMP、UART 控制台
├── kernel/              与架构/平台无关的内核：sched、time、task、ipc、sync、timer、tickless、port、syscall
├── platform/            平台层：stm32f407 / stm32h743 / qemu_mps2_an386 / qemu_virt_riscv32
│                        + mod.rs（Port/Pin/PinMap/resolve、ConsoleBackend、cycles）+ gpio.rs（GPIO 驱动）
├── rtt.rs               SEGGER RTT 协议（独立模块）
├── console.rs           控制台格式化与后端分发（半主机 / RTT / UART）
├── realtime.rs          实时性实测探针（realtime feature）
├── runtime.rs           启动、自检、调度器启动
├── tasks.rs             FreeRTOS 风格任务 API
├── selftest.rs          自测断言（计数见 STATUS.md）  negative.rs  负向测试固件       demo.rs  常驻演示
└── text/                中英文文本
applications/            应用层：mod.rs（入口，main(board)）+ examples/baro_logger.rs（唯一示例，仅 F405；原 my_led.rs 已删除）
boards/                  Board 层：kestrel_f405（真实 F405 板引脚/外设/能力声明，Board::take/led_output）+ qemu_mock（仅仿真）
drivers/                 Driver 层：official/jedec_id.rs（只依赖 hal trait 的示例驱动；mock 验证，实机数据 NOT VERIFIED）
src/hal/                 HAL：embedded-hal 1.0 门面 + 自研 serial/dma/irq + CsSpiDevice 组合层 + stm32f4 Adapter + mock
docs/architecture/       架构规范、模块边界、Board/Platform/Driver/应用设计、当前架构调查、备份记录
docs/                    架构、端口日志、实测记录、缺陷登记册、路线图
link/                    链接脚本（stm32f407 / stm32h743 / qemu_mps2_an386）
run.sh                   QEMU 入口（构建 + 运行 + 判定）
hw.sh                    实机入口（构建 + 烧录 + 复位 + RTT 日志 + 判定）
```

## 文档地图

| 文档 | 内容 |
| --- | --- |
| **`docs/architecture/architecture-spec.md`** | **架构规范（M1）**：目标分层（Application→Board/Driver→HAL→Platform→Hardware）、各层职责、M1 落地矩阵、机械检查 |
| `docs/architecture/{current-architecture,module-boundaries,board-design,platform-design,driver-design,application-development,resource-ownership,m1-2-resource-audit,m1-2-ownership-design,multicore-constraints,backup-record}.md` | 当前架构调查与迁移对照、模块边界、Board/Platform/Driver/应用开发指南、资源所有权审查（M1.1 快照）、M1.2 资源所有权审计/设计、多核约束（仅约束）、原始项目备份记录 |
| **`docs/writing-a-task.md`** | 实战写任务（示例仍以旧 `user/` 路径书写；路径已迁到 `applications/`，见 `docs/architecture/application-development.md`） |
| `docs/app-writing-guide.md` | FreeRTOS 风格 API 对照表、GPIO 写法、硬边界、示例 |
| **`docs/known-issues.md`** | **缺陷与设计风险登记册（🟥 OPEN / 🟨 MITIGATED / 🟩 FIXED，goto 锚点 + 修复方案）——改代码前先读** |
| `docs/architecture.md` | 架构、图层、调度不变量、同步原语、端口契约、状态矩阵 |
| `docs/stm32f407-port-log.md` | STM32F407 实机端口：硬件身份、链接布局（CCM 放启动栈与 RTT 缓冲）、KI-031 取证、SWD 恢复（§8）、全量复测（§9）、工具现象 |
| **`docs/ki-031-reproduction.md`** | **KI-031 复现与取证**：F407 debug 自测停滞的可重复步骤、SWD 原始读数、与 release 的对照、修复方向 |
| `docs/evidence/` | 原始日志（实机 RTT：F407 全量复测 release/debug、负向、应用固件；H743 各时点 release 自测与修 KI-033 前的 HardFault 停滞日志；QEMU 偶发摘录；`results.jsonl` 机器记录） |
| **`docs/kernel-completion-plan.md`** | **内核补全计划（K1–K12）**：把内核机制补齐到 1.0 的清单、验收标准与进度日志（K1–K11 已完成；K12 部分：每任务栈底护栏已落地，通用非特权任务创建 API / RISC-V PMP 按任务区域未做） |
| `docs/stm32h743-port-log.md` | STM32H743 实机端口：硬件/工具链事实、RTT、链接布局、LED 与 GPIO 分工、已验证与未验证清单 |
| `docs/realtime-measurements-f407.md` | F407 实机实时性实测：方法、原始 RTT 日志、release/debug 对照、边界 |
| `docs/realtime.md` | 实时性结构保证、已观测证据、待测指标 |
| **`docs/development-roadmap.md`**（原 `flight-controller-roadmap.md`，旧路径留指针） | **长期路线图：无人机飞控方向（M8–M14；M8 FPU 已完成，M9–M14 待做），带验收标准与进度日志** |
| `docs/ipc.md` | 有界异步 IPC 的精确语义、阻塞协议、ISR 规则 |
| `docs/porting-guide.md` | 新增 ISA 端口 / 芯片平台的契约、检查清单、故障速查 |
| `docs/riscv-port-log.md` | RISC-V 端口实现、陷阱帧、实测输出、限制 |
| `docs/logs/m5-m6-log.md` | M5 调度器与 M6 IPC 实施记录与 QEMU 实测输出 |
| `docs/logs/m7-sync-log.md` | M7 同步原语（信号量 + 优先级继承互斥锁）实施、缺陷修复与双 ISA 实测 |
| `docs/logs/m7-protection-log.md` | M7 保护域第一切片：MPU/PMP 探测原始证据、栈护栏、负向测试矩阵 |
| `docs/how-rtos-works.md` | 面向新人的原理通读 |
| `KestrelOS_handover.md` | 需求、历史、约束、各轮进展与最新路线（§18） |
| `docs/context-checkpoint.md` | 后续接手用的上下文检查点 |

## 设计原则

1. **依赖单向**：`bin → runtime → platform → arch → kernel → text`；`kernel/` 不出现任何架构/平台标识符
   （`./run.sh --check` 机械验证）。内核通过 `kernel::port` 的函数指针请求切换与关中断。
2. **静态内存、无堆**：任务、栈、TCB、队列全部编译期确定；无分配失败路径。
3. **切换只在异常/陷阱边界发生**；临界区内请求切换会被延迟到最外层恢复中断之后。
4. **数据不静默丢失**：队列满返回 `Full` 不覆盖；节拍事件满时丢弃并计数；日志满丢弃计数。
5. **每次只增加一类能力，结论必须有可复现输出**；未验证的不写成已支持。

## 许可

本项目采用 **GNU Affero General Public License v3.0（SPDX：`AGPL-3.0-only`）** —— 这是常见开源协议中**约束最强**的一类（强 copyleft + 网络条款）：

- 你可以自由使用、修改、再分发，但**分发衍生作品必须以相同协议开源**，并保留版权与许可声明；
- **网络服务条款**：即使你只是把修改后的版本部署成网络服务供他人使用，也必须向使用者提供完整对应源码；
- 不允许附加额外限制；软件按"原样"提供，**不附带任何担保**。

许可证全文见 [`LICENSE`](LICENSE)（仓库根目录；`Cargo.toml` 中 `license = "AGPL-3.0-only"`）。
如需用于闭源/商业产品，请联系作者另行获取授权。

### 为什么在极早期就选用最严格的协议

项目目前处在**极早期**阶段（内核语义还在补齐，真实芯片只验证了两块板，飞控方向还在路线图 M8–M14），
选择 AGPL-3.0-only 是刻意的决定，而不是随手选一个：

1. **早期留出最大的主动权**：协议只会越换越难（任何一次放宽都需要所有贡献者同意）。起步就用最严格的
   协议，将来若想放宽（如改成 MIT/Apache-2.0、或对特定用途单独授权）是单方面可以做的事；反过来，
   先用宽松协议再收紧，需要重新追齐每一位贡献者的授权，实际上做不到。
2. **避免早期成果被闭源分叉"抽干"**：现在改动频繁、API 还会变，此时如果有人把代码拿去做闭源产品并
   持续改进不回流，项目会失去最有价值的反馈。强 copyleft + 网络条款让改进必须回到开源侧。
3. **安全与飞控方向需要可追溯性**：路线图指向真实无人机飞控（看门狗、failsafe、参数存储、实时性证据），
   这类用途要求"实际运行的代码可被审计"。AGPL 的网络条款保证对外提供的服务/固件对应的源码可获取，
   也让"这版固件到底是什么代码"具备可核对的义务。
4. **早期没有商业顾虑，晚改成本高**：现在没有依赖方、没有下游承诺，是唯一定协议成本的时机；等有用户和
   下游产品后再谈协议，会牵涉兼容性与信任成本。
5. **与 AI 大量参与开发的现实匹配**：本项目绝大部分代码由 AI 代理编写、由人类验收，权属与责任需要
   简单明确的边界；AGPL 的"无担保 + 必须保留声明 + 衍生同协议"是这种开发方式下最清晰的默认约定。

> 一句话：**协议从严开始，是保留未来选择权的最便宜做法。** 若后续项目成熟、需要更宽松的生态策略，
> 再单独评估是否放宽（届时需要写清迁移方案与贡献者授权情况）。
