# KestrelOS

<p align="center">
  <img src="KestrelOS.png" alt="KestrelOS logo" width="420">
</p>

<h1 align="center">KestrelOS</h1>

<p align="center">
  从零编写的 Rust <code>no_std</code> 实时操作系统内核<br>
  单核 · 静态内存 · 固定优先级抢占 · 有界异步 IPC · Cortex-M / RISC-V<br>
  <b>当前版本：v1.0.0「KestrelOS-SKYWARD 红隼RTOS-1.0-天际」</b>
</p>

<p align="center">
  <img alt="Release: v1.0.0 SKYWARD" src="https://img.shields.io/badge/release-v1.0.0%20%C2%B7%20SKYWARD-blueviolet">
  <img alt="Language: Rust" src="https://img.shields.io/badge/language-Rust-orange">
  <img alt="no_std" src="https://img.shields.io/badge/no__std-yes-blue">
  <img alt="Targets" src="https://img.shields.io/badge/targets-thumbv7em%20%7C%20riscv32imac-informational">
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-STM32F407%20%7C%20STM32H743%20%7C%20QEMU-informational">
  <img alt="License: AGPL-3.0-only" src="https://img.shields.io/badge/license-AGPL--3.0--only-red">
</p>

---

## 简介

KestrelOS 是一个从零编写的 Rust `no_std` 实时操作系统内核，面向资源受限的嵌入式设备，尤其是无人机飞控等实时控制场景。

> **当前版本：`1.0.0` —— 「KestrelOS-SKYWARD 红隼RTOS-1.0-天际」**（2026-12-28，tag `v1.0-skyward`，分支 `KestrelOS1.0-SKYWARD`）。首个正式发布版本：双 ISA 内核、分层 HAL / Platform / Board / Driver、存储子系统、Flight Readiness M1 与 RT-02.4 实时性专项优化。变更见 [`CHANGELOG.md`](CHANGELOG.md) 的 `[1.0.0]`，验收快照见 [`STATUS.md`](STATUS.md)。

内核提供：

- 固定优先级抢占调度、同优先级时间片轮转。
- 有界异步 IPC、任务通知、计数信号量。
- 带优先级继承的互斥锁、递归互斥锁和限时等待。
- 静态任务、栈、TCB 和队列内存管理。
- 软件定时器、tickless idle、运行时任务统计。
- ARM MPU / RISC-V PMP 硬件保护机制。
- ARM Cortex-M FPU 上下文保存与恢复。

项目采用统一内核、多架构端口和分层硬件抽象设计。目标是让同一份内核代码能够运行在 Cortex-M 和 RISC-V 平台上，同时让应用开发者尽量不接触芯片寄存器细节。

**项目状态、测试数量、当前阶段和阻塞项统一维护在 [`STATUS.md`](STATUS.md)。**

每条验证结果应绑定日期、commit、构建配置、硬件平台、执行命令和原始日志。未验证能力明确标记为 `NOT VERIFIED`。

- 测试方法：[docs/testing.md](docs/testing.md)
- 实机证据：[docs/hardware-validation.md](docs/hardware-validation.md)
- 已知问题：[docs/known-issues.md](docs/known-issues.md)
- 开发路线：[docs/development-roadmap.md](docs/development-roadmap.md)
- 版本记录：[CHANGELOG.md](CHANGELOG.md)

> 硬实时是项目目标，不代表所有实时指标已经得到证明。已测数据及其边界见本文实时性章节和 `docs/realtime.md`。

> **作者与贡献：** 项目绝大部分代码、测试和文档由 AI 编程代理 dsh4.1f 编写；人类作者负责提出需求、决定技术方向、审阅和验收改动。

## 平台支持

| 平台 | 架构 | Cargo feature | 当前验证范围 |
| --- | --- | --- | --- |
| QEMU mps2-an386 | Cortex-M4 | `platform-qemu-mps2-an386` | 内核功能、自测、应用运行 |
| QEMU virt | RISC-V RV32IMAC | `platform-qemu-virt-riscv32` | 第二 ISA 内核回归、应用运行 |
| STM32F407 | Cortex-M4F | `platform-stm32f407` | release/debug 实机自测、RTT、DWT 实时性探针（最近一次实机 109/109，12-27；M1 / RT-02.4 新增断言未在 F407 实机复测） |
| STM32H743 | Cortex-M7 | `platform-stm32h743` | release 实机：默认 selftest **94/94**、`m1-selftest` **122/122**、`m1-soak` **123/123**、`rt-profile` **120/120**；I2C1 + BMP388、SPI3 + W25N01GV NAND、SPI3 DMA（轮询/中断 + D-Cache 一致性）、MPU Non-Cacheable、TIM PWM / 输入捕获 / 编码器 / 单脉冲、IWDG1 健康门控、HSE→PLL1 64 MHz 已实机验证；USART / EXTI / ADC / RTC 等已实现并编译通过（实机状态见 `docs/evidence/`，多数 `NOT VERIFIED`） |

真实芯片验证使用 SEGGER J-Link、probe-rs 和 RTT。

当前已完成的硬件验证包括：

- **STM32F407：** 内核、调度和实时性实机验证（历史数据；M1 / RT-02.4 阶段板未接线，新增断言仅编译）。
- **STM32F405：** HAL 相关自测及板级资源验证。
- **STM32H743IIT6：** 启动、系统节拍、I2C1 + BMP388 连续采样、SPI3 + W25N01GV NAND 读写、SPI3 DMA（轮询/中断）与 MPU Non-Cacheable、TIM PWM / 输入捕获 / 编码器 / 单脉冲、IWDG1 健康门控喂狗、RT-02.4 实时性测量。

F407 的 DPS310 测试需要对应传感器实际连接；未连接传感器时的无应答不能作为驱动功能通过的证据。各平台的具体测试结论以 `STATUS.md` 和实机证据日志为准。

### KestrelOS 1.0.0 发布说明（SKYWARD，2026-12-28）

- **发布**：`1.0.0` —— 「KestrelOS-SKYWARD 红隼RTOS-1.0-天际」，tag `v1.0-skyward`，分支
  `KestrelOS1.0-SKYWARD`。`Cargo.toml` / `Cargo.lock` 版本号 `0.1.0` → `1.0.0`；变更记录收编在
  [`CHANGELOG.md`](CHANGELOG.md) 的 `[1.0.0] - 2026-12-28`。
- **验收快照（H743 实机 @ `85eb8d8`，64 MHz，无 Cache）**：默认 selftest **94/94**、`m1-selftest`
  **122/122**、`m1-soak` **123/123**（75 s，`err_permille=0`）、`rt-profile` **120/120**；
  QEMU ARM **68/68**、QEMU RISC-V **36/36**；F407 / F405 编译通过、实机 `NOT VERIFIED`（板未接线）。
- **实时性（RT-02.4）**：SysTick ISR 最长 **44 µs**、最长关中断 **13 µs**、1 kHz 抖动 **±3 µs**、
  Tickless **0‰**；新增独立基准：纯 ISR→任务唤醒 **56 µs**、请求 API 往返 **130–167 µs**。记录见
  [`docs/architecture/rt-02-optimization.md`](docs/architecture/rt-02-optimization.md)、
  [`rt-02.4-audit.md`](docs/architecture/rt-02.4-audit.md)。
- **Flight Readiness M1**：DMA/Cache 一致性（`dma_buffer` + MPU Non-Cacheable）、高精度时间
  `kernel::hires` + tickless 相位修复、故障现场记录与 Bus/Usage/Hard 注入、`kernel::health` 心跳 +
  IWDG1、栈告警 / 水位与 `mem-report.py`、`hal::device` 设备生命周期、TIMER-PWM 收尾。见
  [`docs/architecture/flight-readiness-m1-completion.md`](docs/architecture/flight-readiness-m1-completion.md)、
  [`timer-pwm-final-evidence.md`](docs/architecture/timer-pwm-final-evidence.md)。
- **存储实机**：W25N01GV SPI NAND 在 H743 SPI3 上完成 ID / 擦 / 写 / 读回校验（**单文件记录**演示，
  不是通用文件系统）；`src/storage/` 提供 SPI NOR + LittleFS、TF/SD + FAT32、NAND FTL + SEC-DED ECC +
  坏块 / 磨损均衡、参数存储、统一 VFS。
- **验收口径**：1.0 以**代码实现 + 目标编译（含 release）+ 静态检查**为基线；`COMPILE PASS` **不等于**
  硬件验证通过，未上机的能力一律标 `NOT VERIFIED`。
- **内核**：完全自研（调度 / 时间 / 同步 / IPC / 资源回收 / 栈护栏 / 保护域切片），双 ISA（ARMv7-M、
  RV32IMAC）。逐项定级见 [`docs/architecture/kernel-1.0-report.md`](docs/architecture/kernel-1.0-report.md)。
- **串口**：自建 `Read/Write` trait 已删除，三个实现统一走 `embedded-io`
  （见 [`docs/architecture/embedded-io-report.md`](docs/architecture/embedded-io-report.md)）。
- **存储**：独立 `src/storage/`。架构见
  [`docs/architecture/storage-design.md`](docs/architecture/storage-design.md)，用法见
  [`docs/architecture/vfs-usage.md`](docs/architecture/vfs-usage.md)。
- **支持矩阵与审计**：[`docs/architecture/support-matrix.md`](docs/architecture/support-matrix.md)、
  [`docs/architecture/audit.md`](docs/architecture/audit.md)。
- **独立接入**：`examples/standalone-app/` 是一个独立 Cargo 应用，只依赖 `kestrel` 的公开 API。

## 快速开始

### SKYWARD Mini（最小系统）

保留 Kernel / Arch / Platform / HAL / Board / Drivers，不编译 demo、自测和应用示例。构建命令、运行方式与边界见 [SKYWARD Mini 架构说明](docs/architecture/skyward-mini.md)。实机可执行 `./scripts/hw.sh --chip h743 --mini` 或 `--chip f407 --mini`。


### 环境依赖

- macOS / Linux
- Rust stable（统一使用 `cargo +stable`）
- ARM 目标：`thumbv7em-none-eabihf`
- RISC-V 目标：`riscv32imac-unknown-none-elf`
- QEMU：`qemu-system-arm`、`qemu-system-riscv32`
- 实机调试：SEGGER J-Link、probe-rs

### QEMU 仿真

```bash
# Cortex-M4：内核检查和自测
./run.sh --check --selftest

# 常驻演示
./run.sh --timeout 4

# 应用固件
./run.sh --app --timeout 3

# Release 自测
./run.sh --release --selftest

# RISC-V RV32IMAC
./run.sh --arch riscv --selftest

# RISC-V 应用
./run.sh --arch riscv --app --timeout 3

# 负向测试
./run.sh --neg recursive
./run.sh --neg unlock-not-owner
./run.sh --neg mpu-guard
./run.sh --neg unpriv
./run.sh --neg stack-overflow

# 实时性探针
./run.sh --realtime

# 帮助
./run.sh --help
```

QEMU 主要用于内核功能和跨 ISA 回归。QEMU 不具备真实芯片的全部外设及周期计数条件，不能替代实机实时性验证。

### 真实芯片

```bash
# STM32F407 应用固件
./scripts/hw.sh --chip f407 --app

# STM32F407 自测
./scripts/hw.sh --chip f407 --selftest

# STM32F407 实时性探针
./scripts/hw.sh --chip f407 --realtime

# STM32H743 应用固件
./scripts/hw.sh --chip h743 --app

# STM32H743 自测
./scripts/hw.sh --chip h743 --selftest

# 延长 RTT 日志采集时间
./scripts/hw.sh --chip h743 --app --timeout 10

# 查看帮助
./scripts/hw.sh --help
```

实机脚本负责构建、烧录、复位、RTT 日志采集和结果判定。`--timeout` 控制主机侧日志采集时间，不改变固件内部任务的运行周期。

## 系统架构

KestrelOS 采用分层设计：

```text
Application
    │
    ├── Board
    ├── Driver
    │
    ▼
   HAL
    │
    ▼
 Platform
    │
    ▼
 Hardware

Architecture
    │
    ▼
  Kernel
```

各层职责：

| 层 | 职责 |
| --- | --- |
| Kernel | 调度、任务、IPC、同步、定时器等通用内核机制 |
| Architecture | CPU 启动、异常/陷阱、上下文切换、硬件保护机制 |
| Platform | 芯片寄存器、时钟、GPIO、外设控制及平台实现 |
| HAL | 稳定的外设抽象接口和统一使用语义 |
| Driver | 传感器及其他外设驱动，尽量依赖通用 HAL 接口 |
| Board | 具体开发板的引脚、外设实例、设备和能力映射 |
| Application | 业务任务、设备组合和应用逻辑 |

### 设计目标

- 应用层不直接操作芯片寄存器。
- Board 负责板级硬件资源映射，不承担通用外设驱动实现。
- Platform 负责芯片寄存器和底层硬件行为。
- HAL 对上提供稳定、统一的外设接口。
- Driver 尽量与具体芯片和操作系统解耦。
- Kernel 不依赖具体架构或芯片平台。

普通应用开发流程：

1. 选择目标 Board。
2. 获取 Board 提供的硬件资源。
3. 选择或接入对应 Driver。
4. 编写应用任务并启动。

应用开发者原则上不需要修改 Kernel、HAL 或 Platform。

## 内核能力

### 调度与任务

- 固定优先级抢占调度。
- 同优先级时间片轮转。
- 阻塞、唤醒、延时和超时。
- `delay_until`、周期任务接口。
- 任务动态创建和自删除。
- 静态栈池和任务槽位复用。
- 任务运行状态、栈高水位和 CPU 时间统计。

### IPC 与同步

- 有界异步 `Queue<CAP, WORDS>`。
- 阻塞和非阻塞发送、接收。
- ISR 安全接口。
- 队列满时返回 `Full`，不覆盖旧数据。
- 计数信号量。
- 带优先级继承的互斥锁。
- 递归互斥锁和限时加锁。
- 计数型和位掩码型任务通知。

### 定时器与低功耗

- 静态软件定时器。
- 定时器守护任务。
- ARM SysTick tickless idle。
- 无任务等待时按最近截止时间安排下一次节拍。
- RISC-V 未实现对应钩子时退化为逐拍节拍。

### 内存与保护

- 任务、栈、TCB、队列采用静态内存。
- 不依赖堆分配。
- 任务栈底哨兵检查。
- ARM MPU 硬件访问保护。
- RISC-V PMP 硬件访问保护。
- ARM 非特权任务和 SVC 系统调用门。

保护域仍有未完成部分，例如通用非特权应用创建接口、每任务数据区域和 RISC-V U 模式支持。具体边界见 `docs/known-issues.md`。

### ARM FPU 上下文

ARM Cortex-M4F / Cortex-M7 使用硬件 FPU 时，内核负责在任务切换过程中保存和恢复浮点上下文。

- 根据 `EXC_RETURN` 判断基本帧和扩展帧。
- 保存和恢复 S16–S31。
- 保留硬件自动维护的浮点扩展帧。
- RISC-V RV32IMAC 当前不涉及 FPU 上下文。

## HAL、Board 与驱动

HAL 是应用和驱动使用硬件资源的统一入口。

当前架构包含：

- 基于 `embedded-hal 1.0` 的通用接口。
- GPIO、I2C、SPI、UART 等外设抽象。
- 串口、DMA、中断等扩展接口。
- STM32F4 平台适配。
- Mock 实现，用于不依赖真实硬件的接口验证。

Board 层描述实际开发板资源，例如：

- GPIO 引脚和有效电平。
- UART / I2C / SPI 外设实例。
- 板载传感器和外设地址。
- 板级能力与资源所有权。

Driver 层负责具体芯片的初始化、配置、数据读取和状态管理。驱动应优先依赖 HAL trait，而不是直接依赖某一颗 MCU 的寄存器实现。

当前已有的传感器接入验证包括：

- F405 板载 DPS310。
- H743 外接 BMP388，I2C1，地址 `0x76`。

H743 BMP388 已完成真实芯片识别和连续温度、气压采样验证。驱动支持范围及其他传感器的验证状态以对应驱动文档和 `STATUS.md` 为准。

## 真实芯片端口

| 项目 | STM32F407 | STM32H743 |
| --- | --- | --- |
| CPU | Cortex-M4F | Cortex-M7 |
| 芯片验证型号 | STM32F407VE | STM32H743IIT6 |
| 系统时钟 | HSE 8 MHz → PLL 168 MHz（默认） | HSE 8 MHz → PLL1 64 MHz（默认；HSE 失败有界回退 HSI 64 MHz） |
| 节拍 | 1 kHz | 1 kHz |
| 控制台 | SEGGER RTT | SEGGER RTT |
| GPIO | GPIOA–GPIOI | GPIOA–GPIOK |
| 平台目录 | `src/platform/stm32f4/` | `src/platform/stm32h743/` |

平台时钟和外设能力应以实际初始化代码、芯片参考手册和实机证据为准，不应将尚未启用的 PLL、Cache 或外设能力描述为已完成。

> **H7 400 MHz（VOS0）未实现**：`boards/XHH743/config.rs` 的 `CLOCK` 当前为 400 MHz 试验值，实机会回退到 64 MHz；
> 1.0.0 的实测 / 回归统一用 `h743-clk64` feature 覆盖到 64 MHz（不改板级文件）。详见 `docs/architecture/rt-02-optimization.md`。

端口实现记录：

- [STM32F407 端口记录](docs/stm32f407-port-log.md)
- [STM32H743 端口记录](docs/stm32h743-port-log.md)
- [移植指南](docs/porting-guide.md)

## 实时性实测

### STM32H743（RT-02.4，2026-12-28，64 MHz，无 Cache，release）

> 口径：取**非 `rt-profile`** 的 `m1-selftest` 构建（打点构建只做分段归因）；静默窗口由采样任务在稳态
> 退出前自读，排除 `task_create` / `task_delete_self` 两段非稳态路径；阈值按 `cycles_per_second` 换算。
> 证据：[`docs/evidence/h743-rt02-m1selftest-122of122-20261228-1837.log`](docs/evidence/h743-rt02-m1selftest-122of122-20261228-1837.log)；
> 方法与边界：[`docs/architecture/rt-02-optimization.md`](docs/architecture/rt-02-optimization.md) §9。

| 指标 | 实测 | 目标 |
| --- | --- | --- |
| SysTick ISR 最长（静默窗口） | **44 µs**（2831 cycles） | < 50 µs ✅ |
| 最长关中断（静默窗口） | **13 µs**（850 cycles） | < 15 µs ✅ |
| 1 kHz Tick 抖动（n=300） | **±3 µs**（221 cycles） | ±5 µs ✅ |
| Tickless 误差（75 s soak） | **0‰**（`err_permille=0`，`non_monotonic=0`） | ≤5‰ ✅ |
| 纯 ISR→任务唤醒延迟（n=200，新基准） | **56 µs**（3587 / 3594 / 4688 cycles） | — |
| 请求 API 往返（n=200，新基准） | **130 / 133 / 167 µs**（min / avg / max） | — |

同轮其他实测：`m1-rt` 关中断 max **10 µs** / avg 4 µs；高优先级响应 max **50 µs**；
10 kHz ISR 压力 `hits=2004 takes=2004 lost=0`；优先级反转等锁 495 µs；`tick_load` last / max 2807 / 3343 cycles。

### STM32F407（历史数据）

STM32F407 release 构建曾使用 DWT `CYCCNT` 做过第一批实时性测量（较早构建；M1 / RT-02.4 阶段板未接线，未复测）：

| 指标 | 实测 |
| --- | --- |
| 节拍唤醒间隔抖动（n=200） | spread 12 周期，约 750 ns |
| 节拍漂移（3×1000 拍） | +1 至 +2 ppm（相对 CPU 时钟） |
| IPC 唤醒与抢占 | 平均约 110.6 µs |
| 同优先级 `task_yield` 往返 | 平均约 90.1 µs |

这些数据来自特定硬件、构建和负载条件，不代表系统在所有负载下的最坏执行时间。

尚未完整测量的项目包括：

- 完整 WCET（现有的是静默 / 稳态窗口的实测最大值，不是证明的上界）。
- 高负载下的最坏调度延迟（10 kHz ISR 压力下唤醒延迟在 4.3k–7.9k cycles 之间波动，见 RT-02.4 文档）。
- 外设引脚 → NVIC 的硬件传播延迟（已测「软件挂 NVIC」与「TIM3 更新中断」→ 任务的延迟）。
- F407 / F405 的当前版本实测（本轮未接板）。
- 小时级长期运行（已做 75 s soak；更长时间未做）。

详细方法和原始日志见：

- [F407 实时性测量](docs/realtime-measurements-f407.md)
- [实时性分析与边界](docs/realtime.md)
- [RT-02 / RT-02.4 优化记录](docs/architecture/rt-02-optimization.md)

## 硬边界与已知问题

KestrelOS 当前仍是持续开发中的 RTOS，不应将未实现或未验证的功能视为已具备。

主要边界：

- 单核内核，不提供 SMP。
- 静态内存，不提供通用堆分配。
- 任务栈由静态栈池按尺寸分配。
- 当前任务删除接口主要支持任务自删除。
- 互斥锁尚无完整死锁检测和优先级天花板协议。
- 通用非特权应用创建和 RISC-V U 模式仍有待完善。
- 部分外设、驱动和平台组合尚未完成实机验证（H7 的 USART / EXTI / ADC / RTC 等仍为 `NOT VERIFIED`）。
- **H7 400 MHz（VOS0）未实现**：板级 `CLOCK` 设为 400 MHz 时回退 64 MHz；1.0.0 的实测口径为 64 MHz。
- **任务销毁 `exit_current` 关中断约 62 µs**（回收全表扫描），不在 RT-02.4 的验收窗口内。
- **D-Cache 默认不开**：需要逐驱动核对 DMA 一致性；M1 已提供 Non-Cacheable 区域与 `dma_buffer` 基础设施。

完整缺陷、风险、缓解措施和修复计划见 [`docs/known-issues.md`](docs/known-issues.md)。

## 开发路线

当前工作围绕 RTOS 内核完善、硬件平台扩展和无人机飞控应用展开。

### 已完成的主要工作

- 裸机启动、控制台和系统节拍。
- Cortex-M 任务上下文切换与抢占调度。
- RISC-V RV32IMAC 内核端口。
- 有界 IPC、同步原语和任务通知。
- ARM MPU / RISC-V PMP 第一阶段保护机制。
- ARM FPU 上下文切换。
- STM32F407、STM32H743 实机端口。
- HAL / Board / Platform / Driver / Application 分层架构迁移。
- H743 I2C1 与 BMP388 实机接入验证。
- 存储子系统（SPI NOR + LittleFS、TF/SD + FAT32、NAND FTL + SEC-DED、参数存储、VFS）与 W25N01GV SPI NAND 实机读写。
- Flight Readiness M1：DMA/Cache 一致性、高精度时间、故障处理、IWDG、设备生命周期、TIMER-PWM。
- RT-02 / RT-02.4 实时性专项：SysTick ISR 最长 44 µs、最长关中断 13 µs、1 kHz 抖动 ±3 µs、Tickless 0‰。
- 1.0.0 发布（tag `v1.0-skyward`，分支 `KestrelOS1.0-SKYWARD`）。

### 后续方向

面向无人机飞控的后续阶段：

- H7 400 MHz（VOS0）提频与时钟配置收尾（RT-02.7）。
- 实时性余项：`exit_current` 关中断、高优先级响应口径、D-Cache 一致性。
- SPI、DMA 与 IMU 驱动（含外设方向 DMA 扩展）。
- PWM / DShot 与遥控输入。
- 实时性证据补全（完整 WCET、小时级 soak、F407 / F405 接板复测）。
- 看门狗、failsafe 与参数存储。
- 飞控应用层。

具体阶段、验收条件和进度以 [`docs/development-roadmap.md`](docs/development-roadmap.md) 为准。

## 项目结构

```text
src/
├── arch/                  CPU 架构端口
│   ├── armv7m/            Cortex-M：启动、异常、PendSV、MPU、fault
│   └── riscv32/           RV32IMAC：启动、陷阱、PMP
├── kernel/                通用内核（sched / task / ipc / sync / timer / tickless / tickstat / hires / health / rtprof / port / syscall ...）
├── hal/                   HAL 接口与平台适配
├── platform/              芯片与仿真平台实现
│   ├── stm32f4/            F405 / F407
│   ├── stm32h743/          H743
│   ├── qemu_mps2_an386.rs
│   └── qemu_virt_riscv32.rs
├── storage/               存储子系统（块设备 / LittleFS / FAT32 / NAND FTL / VFS / 参数）
├── selftest/              自测断言（内核 / m1 / rt02 / timer_pwm / m1_fault 等）
├── critical.rs            critical-section 实现
├── rtt.rs                 RTT 协议
├── console.rs             控制台分发
├── runtime.rs             启动与运行时
├── tasks.rs               任务 API
└── selftest.rs             内核自测入口

boards/                    Board 层
drivers/                   Driver 层
applications/              应用层与官方示例
examples/                  独立 Cargo 示例（standalone-app）
docs/                      架构、测试、端口、路线图和证据（docs/evidence/ 为实机/仿真日志）
link/                      链接脚本
scripts/                   实机 / 测量脚本（hw.sh、rt02-measure.sh、mem-report.py、status.sh 等）
run.sh                     QEMU 入口
hw.sh                      实机入口
```

## 文档地图

| 文档 | 内容 |
| --- | --- |
| `STATUS.md` | 当前状态、测试基线和完成度 |
| `docs/architecture/architecture-spec.md` | 系统分层架构规范 |
| `docs/architecture/current-architecture.md` | 当前架构调查 |
| `docs/architecture/module-boundaries.md` | 模块职责与边界 |
| `docs/architecture/board-design.md` | Board 设计 |
| `docs/architecture/platform-design.md` | Platform 设计 |
| `docs/architecture/driver-design.md` | Driver 设计 |
| `docs/architecture/application-development.md` | 应用开发指南 |
| `docs/architecture/resource-ownership.md` | 硬件资源所有权 |
| `docs/testing.md` | 测试方法和记录规则 |
| `docs/hardware-validation.md` | 实机验证证据索引 |
| `docs/known-issues.md` | 缺陷与设计风险 |
| `docs/development-roadmap.md` | 长期开发路线 |
| `docs/porting-guide.md` | 新架构和芯片平台移植 |
| `docs/realtime.md` | 实时性保证与测量边界 |
| `docs/ipc.md` | IPC 语义和使用规则 |
| `docs/how-rtos-works.md` | RTOS 原理说明 |
| `KestrelOS_handover.md` | 项目交接与历史上下文 |
| `docs/architecture/rt-02-optimization.md` | RT-02 / RT-02.4 实时性优化记录与验收（§9–§14） |
| `docs/architecture/rt-02.4-audit.md` | RT-02.4 并发审计与不变式 I1–I7 |
| `docs/architecture/rt-02-profile.md` | RT-02 第一阶段分段剖析报告 |
| `docs/architecture/flight-readiness-m1-completion.md` | Flight Readiness M1 完成报告与未完成项 |
| `docs/architecture/timer-pwm-final-evidence.md` | TIMER-PWM 最终证据索引 |
| `docs/architecture/support-matrix.md` | 1.0 统一支持矩阵 |
| `CHANGELOG.md` | 正式版本变更记录（当前 `[1.0.0]`） |

## 设计原则

1. **依赖单向：** 通用内核不依赖具体芯片和架构。
2. **静态内存：** 核心运行机制不依赖堆分配。
3. **边界清晰：** 应用、Board、Driver、HAL、Platform 各司其职。
4. **资源明确：** 外设资源有明确的所有权和生命周期。
5. **数据不静默丢失：** 有界队列满时返回错误，不覆盖旧数据。
6. **实测优先：** 未验证的能力不写成已支持。
7. **逐步演进：** 每次增加一类能力，并提供可复现的验收证据。

## 许可

本项目采用 **GNU Affero General Public License v3.0 only**。

SPDX 标识：`AGPL-3.0-only`

许可全文见根目录 [`LICENSE`](LICENSE)。

如需在闭源或其他特殊授权条件下使用，请联系作者讨论单独授权。