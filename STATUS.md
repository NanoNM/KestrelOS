# KestrelOS 状态（SSOT —— Single Source of Truth）

> **本文件是唯一的当前状态入口。** 测试基线、完成度、开发阶段、阻塞与下一阶段目标只在这里维护；
> README / 路线图 / known-issues / testing / hardware-validation / 端口日志 / 脚本注释一律**引用本文件**，
> 不再各自维护当前测试数量或完成状态。

**特别规定（每次更新必须遵守）**

1. 没有测试证据的项目一律标 `NOT VERIFIED`。
2. 历史测试不能冒充当前测试：历史数字只留在 `docs/known-issues.md` §3、端口日志、`docs/evidence/`（且标注「当时」）。
3. QEMU 结果不能冒充实机结果：ARM QEMU / RISC-V QEMU / F407 / H743 分列。
4. 每条测试数量必须绑定具体 commit（见下表 `commit` 列；`commit` 指被测源码版本，其后 docs-only 提交不改变结果）。
5. 不允许在多个文档中分别维护同一份测试统计。
6. 工作约定（用户 2026-12-20）：**系统为硬件设计**——只有可能影响硬件设备的错误才算「有效错误」并优先修复；
   **虚拟机（QEMU）偶发错误可归档**、非修复第一要务；**每个自测项目跑一次即可**；尽量节省 token。
7. 本文件顶部的 `STATUS:AUTOGEN` 区块由 `scripts/status.sh --write` 生成（第二步自动化）；其余字段人工维护，改动时改 §12 时间。
8. **AI 开发任务工作流（用户 2026-12-22 约定，每个任务照此执行）**：① 先读 `STATUS.md` → ② 确认当前 HEAD（`git rev-parse HEAD` / `git status` / `git ls-remote origin main`）→ ③ 阅读相关实现与测试 → ④ **只修改一个明确的功能范围**（不顺手扩项）→ ⑤ 跑对应平台的构建与测试（每项一次；QEMU 仅在共享代码改动时复跑）→ ⑥ 有实机条件时提供实机证据（日志入 `docs/evidence/`，probe 不在时写 `NOT VERIFIED`）→ ⑦ 更新 `STATUS.md`、路线图与交接文档（`docs/development-roadmap.md`、`docs/context-checkpoint.md`、`KestrelOS_handover.md`、`CHANGELOG.md`，必要时 `docs/hardware-validation.md`）→ ⑧ 检查工作区与远端提交（`./scripts/status.sh --check`、`git status` 干净、已 push、`git ls-remote` 与本地一致）。

<!-- STATUS:AUTOGEN:BEGIN -->
- 状态生成时间：2026-12-22 12:07 (Asia/Shanghai)
- 分支：`refactor/architecture-m1`
- Commit（区块生成时的 HEAD 快照）：`ff06335`（`ff06335b087909d5a039fcbd547d2da80be9410e`）；之后的 docs-only 提交不改变被测源码 commit（见 §1）
- 版本：`0.1.0`（无 git tag；正式发布时在 `CHANGELOG.md` 建条目并打 tag）
- 权威入口：`STATUS.md`（本文件）
- 最近测试结果（来自 `docs/evidence/results.jsonl`，机器记录，仅供参照；§3–§6 为人工整理的行）：
    - f407 / release / selftest：40/40（commit 3ceb818，2026-12-20，日志 `docs/evidence/f407-release-selftest-40-2026-12-20.log`）
    - f407 / debug / selftest：40/40（commit 3ceb818，2026-12-20，日志 `docs/evidence/f407-debug-selftest-40-2026-12-20.log`）
    - f407 / release / neg:usage-fault：FAIL-FAST ok (usage-fault)（commit 3ceb818，2026-12-20，日志 `docs/evidence/f407-neg-usage-fault-2026-12-20.log`）
    - f407 / release / app：ran（commit 3ceb818，2026-12-20，日志 `docs/evidence/f407-app-2026-12-20.log`）
    - h743 / release / selftest：40/40（commit cc26aef，2026-12-20，日志 `docs/evidence/h743-release-selftest-40-2026-12-20.log`）
    - qemu-arm / debug / selftest：41/41（commit ff06335，2026-12-22，日志 `-`）
    - h743 / debug / selftest：40/40（commit cc26aef，2026-12-20，日志 `docs/evidence/h743-debug-selftest-40-2026-12-20.log`）
    - h743 / release / neg：FAIL-FAST ok (usage-fault)（commit cc26aef，2026-12-20，日志 `docs/evidence/h743-neg-usage-fault-2026-12-20.log`）
    - h743 / release / realtime：completed（commit cc26aef，2026-12-20，日志 `docs/evidence/h743-realtime-2026-12-20.log`）
    - f405 / release / selftest：49/49（commit ff06335，2026-12-22，日志 `docs/evidence/f405-release-selftest-49-board-m1_1-2026-12-22.log`）
    - f405 / release / realtime：completed（commit d5ef104，2026-12-20，日志 `docs/evidence/f405-realtime-168mhz-after-tickless-fix-2026-12-20.log`）
    - qemu-riscv / debug / selftest：32/32（commit ff06335，2026-12-22，日志 `-`）
    - f405 / release / app：ran（commit ff06335，2026-12-22，日志 `docs/evidence/f405-app-board-my-led-m1_1-2026-12-22.log`）
<!-- STATUS:AUTOGEN:END -->

## 1. 当前版本、分支、Commit

| 项 | 值 |
| --- | --- |
| 项目版本（Cargo.toml `version`） | `0.1.0`（未发布正式版本；无 git tag，`CHANGELOG.md` 的 `[Unreleased]` 累积） |
| 分支 | `refactor/architecture-m1`（由 `main@938445f` 切出；**未合并 main**；M1.1 收尾后普通 fast-forward 推送到 `origin/refactor/architecture-m1`） |
| 当前 Commit | 以本文件顶部 AUTOGEN 区块的「Commit（区块生成时的 HEAD 快照）」为准；被测源码见下一行 |
| 被测源码（最新一轮测试对应的 commit） | `ff06335`（M1.1 Board feature 强制 + 自测条件编译源码提交）：F405 实机 release 49/49（含 `board_driver` 段）、F405 `--app` 运行、QEMU ARM 41/41、RISC-V 32/32 均在该源码上通过（见 §3/§4/§5.1；`results.jsonl` 中 `ff06335` 行） |
| 远端 | `https://github.com/NanoNM/KestrelOS.git`；工作分支 `refactor/architecture-m1`（M1.1 收尾后已推送，见 `KestrelOS_handover.md`）；`main` 未推送、未合并（远端 `main` 仍为 `adeda0a69aef…`） |

## 2. 项目开发阶段

- 定位：**实验 / 学习 / 研究级**、面向单核 MCU 的 `no_std` 静态内存 RTOS 内核（Rust）；目标演进为 **STM32F407/H743 飞控底座**，不是适航/量产级飞控。
- 当前阶段：**内核基础已完成 → 转向硬件底座**：P0 硬件基线（F407 已证；**H743 于 2026-12-20 17:08–17:09 补齐 release/debug 40/40、负向、实时性**）→ **下一步 P1 M9 时钟（需 F407 接回）→ P2 M10 HAL 抽象层 + SPI/I2C/UART**。
- **当前最高优先级：阶段 1「硬件基础设施」**（2026-12-20 用户清单，路线图 §8.5 H1–H11）：时钟树（HSE/HSI/PLL/AHB/APB）→ 超时回退 → SysTick/DWT 校准 → GPIO → NVIC → UART → SPI → I2C → DMA → IWDG → 复位原因检测；**当前接入的板子为 STM32F405**（F407/H743 已拆除）。
- **暂停/暂缓**：RISC-V 新功能（只做 32/32 回归）；**飞控相关功能（PWM/DShot/RC/IMU 业务/姿态解算，M11/M14）暂缓**；内核保护域余项/死锁检测/天花板等降为按需；KI-035（QEMU 偶发）归档不修。
- **架构重构 M1.1（2026-12-22，收尾）**：Board feature 互斥/合法性强制（`src/lib.rs` `compile_error!`）、H743 `--app` 明确拒绝、证据口径统一、资源所有权**审查**（[resource-ownership.md](docs/architecture/resource-ownership.md)，未实现框架）、多核架构**约束**（[multicore-constraints.md](docs/architecture/multicore-constraints.md)，未实现 SMP）；详见 §12 第四十九轮。
- 路线图与阶段清单：[development-roadmap.md](docs/development-roadmap.md)。

## 3. ARM QEMU 测试状态（mps2-an386，Cortex-M4，仅功能证据，无周期计数器）

| 构建 | 结果 | commit | 日期 | 命令 / 证据 |
| --- | --- | --- | --- | --- |
| debug（默认，含 `hal`/`board-qemu-mock`） | ✅ **41/41**（`hal.mock_traits` 内 `board_driver` 段：Board 资源 `board=true(qemu-mock (simulation only…))` + Driver `drv=true(js=Ok(JedecId { manufacturer: 0, memory_type: 0, capacity: 0 }); mock bus, NOT a real device)`（**mock 回环，不是真实器件**）；三项纯度检查 OK（kernel / HAL / Board·Driver·App） | ff06335（+ M1.1 源码提交） | 2026-12-22 12:05 | `./run.sh --check --selftest`（此前 `cbf396c` 41/41 已标 superseded） |
| release | ✅ **40/40**（HAL 接入前的基线，历史；加 `hal` 后未重跑 release） | 3ceb818 | 2026-12-20 | `./run.sh --release --selftest` |
| debug 英文（`--lang en`） | ✅ all checks passed（usage-fault 负向亦过） | 3ceb818 | 2026-12-20 | `./run.sh --lang en --selftest` |
| 负向 6 条（recursive / unlock-not-owner / mpu-guard / unpriv / stack-overflow / usage-fault） | ✅ 全过 | 3ceb818 | 2026-12-20 | `./run.sh --check --neg <case>` |
| QEMU release 偶发（KI-035） | 🗄 归档：压测 40 次中 2 次失败（38/40、39/40），不影响硬件；**不修** | 3ceb818 | 2026-12-20 | `docs/evidence/qemu-arm-release-flake-2026-12-20.log` |

## 4. RISC-V QEMU 测试状态（virt，RV32IMAC，第二 ISA 回归；不新增功能）

| 构建 | 结果 | commit | 日期 | 命令 |
| --- | --- | --- | --- | --- |
| debug | ✅ **32/32**（RISC-V 自测用 `--no-default-features`、不启用 `hal`/Board，保持 32 条不变；`--app` 显式走 `hal,board-qemu-mock` 为 mock 引脚） | ff06335（+ M1.1 源码提交） | 2026-12-22 12:06 | `./run.sh --arch riscv --selftest`（此前 `cbf396c` 32/32 已标 superseded） |
| release | ✅ **32/32** | 3ceb818 | 2026-12-20 | `./run.sh --arch riscv --release --selftest` |
| 负向（mpu-guard / stack-overflow） | ✅ 全过 | 3ceb818 | 2026-12-20 | `./run.sh --arch riscv --check --neg <case>` |

> T38/T39/T40（tickless 计量/终止其它任务/非特权应用 API）为 ARM 专属断言；RISC-V 不启用。明细见 `docs/known-issues.md` 与证据目录。

## 5. STM32F407 实机状态（F407，Cortex-M4F，HSI 16 MHz；J-Link + probe-rs 0.32.0 + RTT）

| 项 | 结果 | commit | 日期 | 证据 |
| --- | --- | --- | --- | --- |
| release 自测 | ✅ **40/40** | 3ceb818（含 fault.rs 文案小修） | 2026-12-20 04:11 | `docs/evidence/f407-release-selftest-40-2026-12-20.log` |
| debug 自测（`opt-level=1`） | ✅ **40/40**；`tick_load measured=true samples=150 last=2165 max=5128 budget=16000 overruns=0 ok=true` | 3ceb818（04:07 运行早于 fault.rs 文案小修，行为等价） | 2026-12-20 04:07 | `docs/evidence/f407-debug-selftest-40-2026-12-20.log` |
| 负向 `--neg usage-fault` | ✅ 实机通过：`FAIL-FAST: UsageFault…`、`CFSR=0x00010000`、`HFSR=0x0`、`MMFAR/BFAR 不可用（VALID=0）`；停机后 SWD 仍可读（`ICSR=0x0400F806`，调试器感知忙等生效） | 3ceb818 | 2026-12-20 04:09 | `docs/evidence/f407-neg-usage-fault-2026-12-20.log` |
| `--app` 应用固件 | ✅ 烧录并运行（日志仅横幅：`user/` 的 `my_led` 无打印，属用户代码） | 3ceb818 | 2026-12-20 | `docs/evidence/f407-app-2026-12-20.log` |
| 实时性（DWT，空载） | ✅ 节拍抖动 12 周期（750 ns）；IPC 唤醒 avg 110.6 µs / max 139.7 µs；单次切换 ≈45 µs | 较早 commit（M8 前测量） | 2026-12-19 | `docs/realtime-measurements-f407.md` |
| 外设（SPI/I2C/UART/LSE/RTC/看门狗/低功耗） | `NOT VERIFIED`（未实现） | — | — | 计划见路线图 M10 |
| 时钟（HSE 8 MHz → PLL 168 MHz） | `NOT VERIFIED`（仍 HSI 16 MHz；晶振已确认：8 MHz HSE + 32.768 kHz LSE） | — | — | 路线图 M9 |

- 边界：F407 上 `UserStack1024`/自测 `UAPP_STACK` 放 CCM（不受 MPU 检查），因此 F407 的 T40 只证明**数据区**（SRAM，区域 5）受控；栈隔离由 QEMU/H743 证明。
- 端口日志：[stm32f407-port-log.md](docs/stm32f407-port-log.md)（含 §8 SWD `WAIT` 恢复手册、§9 全量复测）。

### 5.1 STM32F405（**当前接入板**，2026-12-20 18:26 起；与 F407 共享 `stm32f4` 平台实现）

| 项 | 结果 | commit | 日期 | 证据 |
| --- | --- | --- | --- | --- |
| release 自测（HSE 8 MHz → PLL **168 MHz**，含 H1–H11 + HAL 门面（含 `SpiDevice`）+ Board/Driver 分层断言） | ✅ **49/49** 通过（M1.1 复跑：`src/selftest.rs` Board 段按 `board-*` 条件编译、diag 注明 mock bus）；`[diag] board_driver board=true(kestrel-f405 (STM32F405RG, 8 MHz HSE -> PLL 168 MHz, RTT console)) drv=true(js=Ok(JedecId { manufacturer: 0, memory_type: 0, capacity: 0 }); mock bus, NOT a real device) ok=true`（**JEDEC 值来自 `MockSpiBus` 回环，不是真实器件验证；真实器件数据 `NOT VERIFIED`**）；`[diag] hal_mock spi=true spidev=true i2c=true uart=true gpio=true delay=true dma_irq=true delay_ns=2250000 ok=true`；`[diag] delay=true(dt=168041)`；`m7.clock_tree_hse_pll`、`m7.gpio_alt_and_nvic`、`m7.dma_mem2mem`、`m7.iwdg_reset_and_cause`、`m7.hal_stm32f4` 均 ok；`m7.uart_config`：`brr=729 eff=115226 cr1=0x200c sent=4 recv=0 wired=false ok=true`；`m7.spi_config`：`cr1=0x035c br=3 clock_hz=5250000 sent=4 idle_ok=true no_errors=true wired=false ok=true`；`m7.i2c_bus_probe`：`timing_ok=true ccr=210 trise=43 probe_3c=NoAck sr1=0x0000 sr2=0x0000 ok=true`；`m7.dma_mem2mem`：`copy_ok=true equal=true ndtr=0 en_off=true dma1_rejected=true cr=0x00025690 ok=true`；`m7.iwdg_reset_and_cause`：`boot=after_reset cause=IndependentWatchdog csr_flags=0x34000000 cause_ok=true flags_after=0x00000000 flags_cleared=true ok=true`；`[diag] tick_load measured=true samples=82 last=2276 max=5192 budget=168000 overruns=0 ok=true`（H10/H11：一次自测 = 两次启动，第一次喂狗存活后放它超时复位，第二次校验复位原因） | ff06335（+ M1.1 源码提交） | 2026-12-22 12:07 | `docs/evidence/f405-release-selftest-49-board-m1_1-2026-12-22.log`（此前 `cbf396c` 的 49/49 记录 `docs/evidence/f405-release-selftest-49-board-2026-12-22.log` 已标 superseded；原 `-50-board-` 文件名口径错误已修） |
| **阶段 2 · HAL 门面（选型 A）** | ✅ **已实机验证（F405 release 49/49，2026-12-21 02:13）**：`src/hal/`（`mod.rs` 门面与统一错误 `HalError`；`mock.rs` 平台无关 mock；`stm32f4.rs` 平台绑定；自研 `serial`/`dma`/`irq` trait，因为 `embedded-hal` 1.0 已无 serial 模块、也没有 DMA/IRQ trait）。依赖 `embedded-hal = "1.0.0"`（feature `hal`，在默认 feature 与 `scripts/hw.sh` 的实机构建里）。实机断言 `m7.hal_stm32f4`：`[diag] hal_stm32f4 gpio=true serial=true spi=true i2c=true delay=true(dt=168029) dma=true nvic=true ok=true`——经 trait：PB0 输出读回/翻转、PB1 上拉输入、USART1 写 4 字节+flush+BRR=729+未短接读超时映射、SPI1（/16，5.25 MHz）全双工 4 字节+寄存器读回、I2C1 `ccr=210` 且无器件 trait `write(0x3C)` → `Err(NoAck)`、`DwtDelay::delay_ms(1)` 实测 168029 周期（标称 168000）、DMA2 4 字拷贝、NVIC IRQ37 读回（禁用态挂起→清除→使能→读回→禁用）。`hal.mock_traits`（mock 平台无关）在 QEMU ARM 与 F405 实机均通过。**2026-12-22 02:15 增补 `SpiDevice`（`src/hal/spi.rs::CsSpiDevice`：总线 + `OutputPin` 片选 + `DelayNs`；实机 `hal::stm32f4::spi_device(bus, PA4)`）并复验 F405 release 49/49：`spidev=true` 两处诊断均为 true；日志 `docs/evidence/f405-release-selftest-49-spidev-2026-12-22.log`** | 9c18547（+ HAL `SpiDevice` 源码提交） | 2026-12-22 02:15 | `docs/evidence/f405-release-selftest-49-hal-2026-12-21.log`（首验）、`docs/evidence/f405-release-selftest-49-spidev-2026-12-22.log`（含 SpiDevice） |
| 实时性（DWT，168 MHz，空载，单次） | 节拍间隔 n=200：min 167938 / avg 167973 / max 167975 周期，spread **37 cy（220 ns）**；drift 1000 拍 **+1015 / +2945 / +1015 ppm**（HSE 8 MHz 晶振容差，相对 CPU 时钟）；`ipc_wake` avg 2270 cy（13.5 µs）；`yield_round_trip` avg 1888 cy（11.2 µs）；单次切换估计 avg 944 cy（5.6 µs） | a499db9 | 2026-12-20 19:01 | `docs/evidence/f405-realtime-168mhz-2026-12-20.log` |
| release 自测（HSI 16 MHz 基线，时钟改动前） | ✅ 40/40（历史） | adb1cda | 2026-12-20 18:47 | `docs/evidence/f405-release-selftest-40-2026-12-20.log` |
| 平台支持 | ✅ `platform-stm32f405`（`scripts/hw.sh --chip f405`，probe-rs 芯片名 `STM32F405RG`；Flash 1024 KiB / RAM 128 KiB / CCM 64 KiB） | — | 2026-12-20 | `src/platform/stm32f4.rs`、`src/platform/stm32f405.rs`、`link/stm32f405/memory.x` |
| 应用固件 `--app`（`applications/examples/my_led.rs`，**Board + HAL**，架构重构 M1 迁移） | ✅ 已实机烧录运行（`ran`；M1.1 复跑，板级日志：`应用目录：applications/   板级：kestrel-f405 (STM32F405RG, 8 MHz HSE -> PLL 168 MHz, RTT console)`）：原 `user/my_led.rs` 迁移；引脚改取 Board 资源（`board.led_output(board.leds.led1/led2)`、`board.button_input(board.button)` → `hal::stm32f4::GpioPin`），任务名 `blinker1`/`blinker2`/`button_watch`、栈 512、优先级 3、LED 500/200 ms、按键 200 ms 消抖 + 10 ms 扫描与打印**均未改**；QEMU ARM / RISC-V `--app` 走 `board-qemu-mock`（mock 引脚）；应用纯度检查：无 `platform::stm32`/volatile/`Pin::new`。LED 闪烁/按键属肉眼现象，自动化只证"烧录并运行" | ff06335（+ M1.1 源码提交） | 2026-12-22 12:07 | `docs/evidence/f405-app-board-my-led-m1_1-2026-12-22.log`（此前 `cbf396c` 的 `docs/evidence/f405-app-board-my-led-2026-12-22.log` 已标 superseded，日志保留） |
| **H11** 硬件复位原因检测（`RCC_CSR`） | ✅ 部分实机验证：`src/platform/stm32f4/iwdg.rs` 内 `ResetCause::{IndependentWatchdog,WindowWatchdog,Software,LowPower,BrownOut,Pin,PowerOn,Unknown}`、`reset_flags()`（`RCC_CSR & 0xFE00_0000`）、`reset_cause()`（优先级 IWDG>WWDG>SFT>LPWR>BOR>PIN>POR）、`clear_reset_flags()`、`raw_csr()`、`software_reset()`（`AIRCR=0x05FA_0004`）。IWDG 超时复位后实测 `reset_cause()==IndependentWatchdog`、`RCC_CSR.IWDGRSTF` 置位、`csr_flags=0x34000000`（累积 PIN\|SFT\|IWDG）；`clear_reset_flags()` 后读回 `0x00000000`。**实测发现：STM32F4 的 `RMVF` 在 bit24（`0x0100_0000`）而不是常见文档的 bit2**——候选位 2/8/16 写入后 `RCC_CSR` 仍为 `0x3E000000`，写 bit24 才清零。`software_reset()` 软复位 **NOT VERIFIED**（未烧录验证）；按键复位仅见 PINRSTF 标志位置位 | 94d0404（+ H10/H11 源码提交） | 2026-12-20 22:48 | `docs/evidence/f405-release-selftest-47-iwdg-2026-12-20.log`（含 H10/H11 的 47 条断言，HAL 接入前基线） |
| **H10** 独立看门狗 IWDG（LSI 32 kHz） | ✅ 已实机验证（`src/platform/stm32f4/iwdg.rs`：`Prescaler::{Div4..Div256}`、`LSI_HZ=32_000`、`timeout_ms(pr,reload)`、`start(pr,reload)`（`KR=0xCCCC`→`0x5555` 解锁→PR/RLR→等 `SR.PVU/RVU`→`KR=0xAAAA`）、`reload()`、`status()/reload_value()/prescaler_code()`）；断言 `m7.iwdg_reset_and_cause`：`Div32/RLR=100` 超时约 101 ms，实测启动后 `RLR/PR/SR` 读回一致、喂狗 5 次每次约 40 ms **存活约 200 ms > 超时**（`reload()` 有效），停止喂狗后自旋 → 芯片被 IWDG 复位 → 第二次启动读到 `cause=IndependentWatchdog`（跨复位标记放在 `.uninit` 段） | 94d0404（+ H10/H11 源码提交） | 2026-12-20 22:48 | `docs/evidence/f405-release-selftest-47-iwdg-2026-12-20.log`（含 H10/H11 的 47 条断言，HAL 接入前基线） |
| **H9** DMA 驱动（DMA1/DMA2 流与通道，轮询） | ✅ 已实机验证（内存到内存，不依赖外设）：新 `src/platform/stm32f4/dma.rs`（`Controller::{Dma1,Dma2}`、`Stream::new(ctrl,0..=7)`、`configure(dir,pinc,minc,items,par,m0ar,channel)`、`enable/disable/clear_flags/flags/wait_done`、`mem_copy_words`（仅 DMA2 支持 MEM2MEM：DIR=10、PINC/MINC、32 位、PL 高））；断言 `m7.dma_mem2mem`：`[diag] dma in_sram=true copy_ok=true equal=true ndtr=0 en_off=true dma1_rejected=true cr=0x00025690 par=0x2001b40c m0ar=0x2001b3ec ok=true`（8 字拷贝逐字相等、NDTR=0、EN=0、DMA1 请求 MEM2MEM 被拒）。缓冲在 SRAM（CCM 不可 DMA）；外设方向 DMA（USART/SPI+DMA）**尚未接入 → NOT VERIFIED** | d41508f（+ H9 源码提交） | 2026-12-20 22:39 | `docs/evidence/f405-release-selftest-46-dma-2026-12-20.log` |
| **H8** I2C 主机驱动（I2C1/2/3，100 kHz 标准 / 400 kHz 快速，轮询） | ✅ 已实机验证（**总线上无器件**，只验真实可达路径）：新 `src/platform/stm32f4/i2c.rs`（`Instance::{I2c1,I2c2,I2c3}`、`timing(pclk1,speed)`、`init`、`probe → Probe::{Ack,NoAck,Timeout,BusError}`、`write/read`、寄存器读回 `cr1/cr2/ccr/trise/sr1/sr2`）；断言 `m7.i2c_bus_probe`：`timing(42 MHz,100k)=(210,43)`、`timing(400k)=(35,13)`；读回 `CR1=0x0401(PE\|ACK) CR2=0x002A(FREQ=42) CCR=210 TRISE=43`；空闲电平 PB6/PB7 读回高（上拉生效）；`probe(0x3C)` → **`NoAck`**（START→地址→AF→清 AF+STOP）；结束后 `SR1=0 SR2=0`（BUSY/MSL 清零、无残留 AF/BERR/ARLO/OVR）。`write/read` 数据收发**未接器件 → NOT VERIFIED**（仅编译） | d41508f（+ H8 源码提交） | 2026-12-20 22:33 | `docs/evidence/f405-release-selftest-45-i2c-2026-12-20.log` |
| **H7** SPI 主机驱动（SPI1/2/3，8 位，轮询） | ✅ 已实机验证（发送通路/寄存器）：`[diag] spi cr1=0x035c br=3 clock_hz=5250000 (pclk2/16=5250000) sent=4 idle_ok=true no_errors=true sr=0x0002 wired=false ok=true`——CR1 读回 `MSTR\|SPE\|SSM\|SSI` 与 BR=3(/16)、SCK 5.25 MHz 与 pclk2/16 一致、4 字节发送均完成、BSY 归零、无 OVR/MODF/FRE。**自收（MOSI→MISO）未验证**：PA7/PA6 未短接（MISO 悬空读 0）；短接后 `hw.sh --spi-loopback` 会打开 feature `spi-loopback-wired` 追加 `m7.spi_loopback`（收到==发出）。注：STM32F4 的 BIDIMODE/BIDIOE 内部自环模式下接收端不装载 RDR（实测 sent=0），不可作为自环手段 | d41508f（+ H7 源码提交） | 2026-12-20 22:22 | `docs/evidence/f405-release-selftest-44-spi-2026-12-20.log` |
| **H6** UART 轮询驱动（USART1/2/3，8N1，BRR 由 PCLK 计算） | ✅ 已实机验证（配置/发送）：`m7.uart_config` —— `[diag] uart baud=115200 brr=729(expect 729) eff=115226 err_permille=0 cr1=0x200c sent=4 tc_ok=true no_errors=true ok=true`。**环回自收 `m7.uart_loopback` 现为 `NOT VERIFIED`**：2026-12-20 19:32 与 22:33 在 PA9–PA10 短接时曾 4/4 字节逐字节一致（日志 `f405-release-selftest-43-uart-*.log`、`…-45-i2c-*.log`），但断电重插后同一固件连续两次 `recv=0`（`sr=0x00c0`，线已不短接）→ 自收断言移到 feature **`uart-loopback-wired`**（`./scripts/hw.sh --chip f405 --selftest --uart-loopback`，需重新短接 PA9–PA10） | 2f7f67a（+H6 源码） | 2026-12-20 22:39 | `docs/evidence/f405-release-selftest-46-dma-2026-12-20.log` |
| **H4** GPIO 复用功能（AF0–AF15） | ✅ 已实机验证：`gpio::init_alt(pin, af, AltDrive, Pull)` + 诊断 `alt_config()/pull_config()`；断言读回 SPI1(PA5/6/7=AF5 推挽)、I2C1(PB6/7=AF4 开漏+上拉)、USART1(PA9/10=AF7 推挽) 配置正确，非法 AF(16) 被拒绝 | d5ef104（+ H4/H5 源码提交） | 2026-12-20 19:09 | `docs/evidence/f405-release-selftest-42-gpio-nvic-2026-12-20.log` |
| **H5** NVIC 中断管理 | ✅ 已实机验证：新 `src/arch/armv7m/nvic.rs`（`enable/disable/set_pending/clear_pending/is_enabled/is_pending/is_active/priority/set_priority`）；断言用 USART1 IRQ 37 读回：挂起→清挂起→使能→`set_priority(0x80)` 读回 0x80→禁用→恢复。另修 **KI-036**（tickless 批量唤醒后立即重装 SysTick，见 known-issues） | d5ef104 | 2026-12-20 19:09 | 同上 |
| 实时性（DWT，168 MHz，tickless 修复后复测） | tick 间隔 avg 167973 cy（-27）、spread 37 cy（220 ns）同前；drift 1000 拍 +1009/+2347/+1008 ppm；`ipc_wake` avg 2261 cy（13.46 µs）/ max 3057（18.2 µs）；单次切换估计 avg 926 cy（5.51 µs）/ max 1333（7.93 µs） | d5ef104 | 2026-12-20 19:1x | `docs/evidence/f405-realtime-168mhz-after-tickless-fix-2026-12-20.log` |
| **H1** 时钟树（HSI/HSE/PLL/AHB/APB） | ✅ 已实机验证（`src/platform/stm32f4/clock.rs`；HSE 8 MHz → PLLM=8/N=336/P=2/Q=7 → 168 MHz；AHB 168 / APB1 42 / APB2 84；FLASH 5 WS + 预取/缓存） | a499db9 | 2026-12-20 | 同上 |
| **H2** 初始化超时与回退 | ✅ 已实机验证：注入 0 超时 → `HseTimeout` → 回退 `HsiFallback` 16 MHz（`fallback_ok=true`）→ `clock::init()` 恢复 168 MHz（`restored=true`）；真实 HSE 起振 8 MHz 晶振正常（`hserdy=true`） | a499db9 | 2026-12-20 | 同上 |
| **H3** SysTick / DWT 校准 | ✅ 已实机验证：跨 4 拍边界 DWT 实测 168001 周期/拍（标称 168000，偏差 0‰）；`realtime` 独立复核 avg 167973 cy（-27 cy） | a499db9 | 2026-12-20 | 同上 + `f405-realtime-168mhz-2026-12-20.log` |
| debug 自测 / `--neg` / `--app` | `NOT VERIFIED`（F405 上尚未跑；F407/H743 上已各自验证，见 §5/§6） | — | — | `scripts/hw.sh --chip f405 --debug --selftest` 等各跑一次 |
| 阶段 1 外设（H1–H11） | ✅ 全部实现并 F405 release 实机验证；**仍 `NOT VERIFIED` 的边界**：`software_reset()` 软复位、I2C `write/read` 数据（无从器件）、UART/SPI 环回自收（需跳线）、USART/SPI+DMA 外设方向 | 94d0404（+ 源码） | 2026-12-20 | 路线图 §8.5 |

## 6. STM32H743 实机状态（H743IIT6，Cortex-M7，HSI 64 MHz）

| 项 | 结果 | commit | 日期 | 证据 |
| --- | --- | --- | --- | --- |
| release 自测 | ✅ **40/40**（`自测结果 40/40 通过`、`自测结论：全部通过`） | cc26aef | 2026-12-20 17:08 | `docs/evidence/h743-release-selftest-40-2026-12-20.log` |
| debug 自测（`opt-level=1`） | ✅ **40/40**；`tick_load measured=true samples=101 last=5875 max=10714 budget=64000 overruns=0 ok=true` | cc26aef | 2026-12-20 17:08 | `docs/evidence/h743-debug-selftest-40-2026-12-20.log` |
| 负向 `--neg usage-fault` | ✅ 实机通过：`FAIL-FAST: UsageFault…`、`CFSR=0x00010000`、`HFSR=0x0`、`MMFAR/BFAR 不可用（VALID=0）` | cc26aef | 2026-12-20 17:09 | `docs/evidence/h743-neg-usage-fault-2026-12-20.log` |
| 实时性（DWT，空载，HSI 64 MHz） | ✅ 首次实测：节拍间隔 min 63953 / avg 63975 / max 63986 周期，spread **33 周期（515 ns）**；1000 拍 drift **+7015～+7403 ppm**（相对 CPU 时钟；HSI ±1% 未校准）；`ipc_wake` avg 5811 周期（90.8 µs）/ max 7992（124.9 µs）；`yield_round_trip` avg 4347 周期（67.9 µs）；单次切换估计 avg 2173 周期（33.95 µs）/ max 3373（52.7 µs） | cc26aef | 2026-12-20 17:09 | `docs/evidence/h743-realtime-2026-12-20.log` |
| `--app` 应用固件 | `NOT VERIFIED`（本轮未跑） | — | — | — |
| 外设（SPI/I2C/UART/LSE/RTC/看门狗） | `NOT VERIFIED`（未实现） | — | — | 计划见路线图 M10 |
| 时钟（HSE） | `NOT VERIFIED`（仍 HSI 64 MHz；板载晶振已确认：**25 MHz HSE + 32.768 kHz LSE**，未切 PLL） | — | — | 路线图 M9 后续项 |

- 边界：H743 为 Cortex-M7（双精度 FPU；`eabihf` 目标下 `f64` 走软浮点库）；debug 自测通过说明 KI-031 的 `opt-level=1` 缓解在 M7 同样成立（`max=10714 < budget=64000`，预算按 64 MHz×1 ms 计）。
- 端口日志：`docs/history/` 未迁移前为 `docs/stm32h743-port-log.md`（含 §5.2 release 记录）；本轮证据见 `docs/hardware-validation.md` §3。

## 7. Debug / Release 测试状态

| 平台 | debug | release | 备注 |
| --- | --- | --- | --- |
| ARM QEMU | ✅ 40/40 | ✅ 40/40 | 无周期计数器 → `kernel.tick_load_measured` 记「不适用」通过 |
| RISC-V QEMU | ✅ 32/32 | ✅ 32/32 | — |
| STM32F407 实机 | ✅ 40/40（`opt-level=1`，K13） | ✅ 40/40 | debug 自测在 K13 前停滞（KI-031），现 F407 侧已验证 |
| STM32H743 实机 | ✅ 40/40（`opt-level=1`；`tick_load max=10714 < budget=64000 overruns=0`） | ✅ 40/40 | KI-031 → 🟩 FIXED（F407 + H743 均实机验证） |

## 8. 已完成模块（有测试证据）

| 模块 | 状态 | 证据摘要 |
| --- | --- | --- |
| 固定优先级抢占调度 + 同优先级轮转 + 阻塞/超时/唤醒 | ✅ ARM QEMU + F407 实机 + RISC-V 回归 | 自测 `sched.*`；`docs/kernel-completion-plan.md` K1–K3 |
| 静态 TCB/栈池（7 块三尺寸类）、创建/自删除/槽位复用 | ✅ | `api.*`（K4/K5） |
| 有界 IPC 队列、信号量、互斥锁（继承/定向移交/限时/递归） | ✅（死锁检测/天花板未做→按需） | `ipc.*`/`sync.*`（K8） |
| 软件定时器 K6、任务通知 K7 | ✅ | `api.software_timer`、`api.task_notification` |
| 每任务 CPU 时间统计 K11、节拍负载计量 K13 | ✅ | `api.task_cpu_time`、`kernel.tick_load_measured`（仅 ARM 有周期计数器） |
| tickless idle K10（ARM） | ✅ QEMU + F407 实机 | `api.tickless_idle` |
| FPU 上下文保存/恢复 K9（ARM） | ✅ QEMU + F407/H743 实机 | `api.fpu_context_saved_on_switch`；KI-007 已修 |
| 故障诊断处理器 K14 / KI-034（Usage/Bus/HardFault → FAIL-FAST） | ✅ QEMU + F407/H743 实机（`--neg usage-fault`，CFSR=0x00010000） | `docs/evidence/f407-neg-usage-fault-2026-12-20.log` |
| 终止任意其它任务 + 空闲任务保护 KI-032 | ✅ QEMU + F407/H743 实机 | `api.task_terminate_other`（ARM） |
| 每任务栈底护栏 K12（ARM） | ✅ QEMU + F407/H743 实机 | `m7.per_task_stack_guard`；KI-016 🟨（按任务显式开启） |
| MPU 内存属性修正 KI-033（TEX=Normal） | ✅ H743 + F407 实机 | H743 release 由 HardFault 停滞 → 37/37 |
| 非特权应用创建 API + 每任务数据区（K17，KI-001 切片） | 🟨 部分（整体保护域未完成） | `m7.unprivileged_app_api`；KI-001 仍 🟥 |
| 真实芯片端口 F407（RTT 控制台、DWT、链接布局） | ✅ | `docs/stm32f407-port-log.md` |
| 真实芯片端口 H743（release/debug 40/40、负向、实时性均已实机验证） | ✅ | `docs/hardware-validation.md` §3、`docs/evidence/h743-*-2026-12-20.log` |
| 用户应用 `user/my_led.rs`（HAL 写法示例：泛型 `blink_loop`/`button_loop` 只依赖 `hal` trait；实机 `GpioPin`，QEMU `MockPin`） | ✅ F405 实机烧录运行 + QEMU ARM/RISC-V app 构建通过 | `user/my_led.rs`、`docs/evidence/f405-app-hal-my-led-2026-12-21.log` |
| **Board 层（架构重构 M1）**：`boards/kestrel_f405/`（真实板：LED1 PB12/LED2 PB13/BUTTON PD8/USART1/SPI1/I2C1 实例与引脚/能力声明；`Board::take/led_output/button_input`）、`boards/qemu_mock/`（仅仿真） | ✅ F405 实机（`board_driver board=true(kestrel-f405…)`）+ QEMU ARM/RISC-V app（mock 板）；`boards/` 无寄存器访问（纯度检查） | `boards/**`、`Cargo.toml`（feature）、`src/lib.rs`、`scripts/hw.sh`、`run.sh` |
| **Driver 层最小切片（M1）**：`drivers/official/jedec_id.rs`（JEDEC ID，只依赖 `hal::SpiDevice`） | 🟨 仅 **mock 回环**验证（`hal.mock_traits` `board_driver drv=true`，QEMU ARM + F405 实机均跑；返回值 `Ok(JedecId { manufacturer: 0, memory_type: 0, capacity: 0 })` 来自 `MockSpiBus` 回环，**不是真实器件验证**）；**无真实 SPI Flash → 真实器件数据 `NOT VERIFIED`** | `drivers/**`、`docs/architecture/driver-design.md` |
| **Application 层迁移（M1）**：`applications/mod.rs` + `applications/examples/my_led.rs`（原 `user/`） | ✅ F405 实机烧录运行 + QEMU ARM/RISC-V app 运行（mock board）；应用不碰平台寄存器/裸引脚 | `applications/**`、`docs/evidence/f405-app-board-my-led-2026-12-22.log` |
| **架构文档/备份（M1）**：`docs/architecture/{backup-record,current-architecture,architecture-spec,module-boundaries,board-design,platform-design,driver-design,application-development}.md` | ✅ 备份 bundle+快照已验证；文档与代码一致（未落地项标 🕓/`NOT VERIFIED`） | `backup/`（git 忽略） |
| **Board feature 互斥/合法性强制（M1.1）**：`src/lib.rs` 三组 `compile_error!`（两 Board 同选 / `board-qemu-mock` + 任一硬件平台 / `app` 无 Board）；`Cargo.toml` 规则注释；`scripts/hw.sh --chip h743 --app` 提前拒绝（exit 2）；`src/selftest.rs` Board 段按 `board-*` 条件编译 | ✅ 编译矩阵 P1–P7 正例通过、N1–N8 负例按预期失败（`ff06335` 干净树） | `docs/evidence/m1-1-board-feature-matrix-2026-12-22.log`、`docs/architecture/architecture-spec.md` §7 |
| **Board 资源所有权审查（M1.1，只审查不实现）** | 🟨 **审查记录，问题未解决**：`Board`/`BoardPeripherals`/`HalPin` 皆 `Copy`，`Board::take()` 可重复调用；`led_output()` 重复调用会重置同一引脚电平；`Spi/I2c/Serial::init` 无占用标记可重入；`CsSpiDevice` 仅 move 独占 bus+cs（底层 `Spi` 仍 `Copy`）；DMA 仅 `DmaMem2Mem::new(0..=7)` 范围检查、无分配器；`Nvic` 为 unit 裸操作、无 handler 注册/占用；跨核资源访问仅给出 6 条安全边界意见 | `docs/architecture/resource-ownership.md`、`docs/architecture/board-design.md` §4.1 |
| **多核架构约束（M1.1，只加约束不实现 SMP）** | ✅ 文档规范：总则 C1–C7 + Scheduler/Task/Sync/IPC/Interrupt/Timer/Memory/Runtime 逐模块约束、评审检查单与 `static` 全局审计；**SMP 未实现**，核心模块现状普遍依赖单核全局状态（❌/🟨，见文档现状表），无跨核锁/IPI | `docs/architecture/multicore-constraints.md` |
| HAL `SpiDevice<u8>` + 软件片选（`src/hal/spi.rs::CsSpiDevice`：总线 + `OutputPin` 片选 + `DelayNs`，低/高有效，出错也释放 CS，`CsStats` 计数） | ✅ QEMU ARM（mock：`spidev=true`）+ F405 实机（`spi_device(bus, PA4)`，`spidev=true`） | `src/hal/spi.rs`、`src/hal/stm32f4.rs::spi_device`、`src/selftest.rs`（`check_hal_mock`/`check_hal_stm32f4` 的 spidev 段）；`docs/evidence/f405-release-selftest-49-spidev-2026-12-22.log` |
| HAL 门面（阶段 2，选型 A：`embedded-hal` 1.0 trait + 平台实现 + mock） | ✅ QEMU ARM `hal.mock_traits` + F405 实机 `m7.hal_stm32f4` 通过 | `src/hal/{mod,mock,serial,dma,irq,stm32f4}.rs`；`run.sh --check` 纯度检查；`docs/evidence/f405-release-selftest-49-hal-2026-12-21.log` |
| 阶段 1 硬件基础设施 H1–H11（F405：时钟树/超时回退/DWT 校准/GPIO AF/NVIC/UART/SPI/I2C/DMA/IWDG/复位原因） | ✅ 已实机验证（边界见 §5.1） | `src/platform/stm32f4/{clock,uart,spi,i2c,dma,iwdg}.rs`、`src/arch/armv7m/nvic.rs`；F405 release 逐项日志 `docs/evidence/f405-release-selftest-4*.log`、`docs/evidence/f405-release-selftest-47-iwdg-2026-12-20.log` |
| 架构解耦纯度检查（`src/kernel/` 无架构/平台符号） | ✅ | `./run.sh --check` |

## 9. 正在开发模块

| 模块 | 状态 | 说明 |
| --- | --- | --- |
| **阶段 1 · 硬件基础设施 H1–H11** | ✅ 阶段完成（F405 release 实机全部断言通过，2026-12-20 22:48） | 边界（`NOT VERIFIED`）：`software_reset()` 软复位、I2C `write/read` 数据、UART/SPI 环回自收（需跳线）、USART/SPI+DMA 外设方向 |
| **阶段 2 · HAL 补全** | `SpiDevice`（片选 `OutputPin` + `transaction`）已完成并双端验证；其余待做 | 待做：USART RXNE 中断 / DMA 方向收发、`src/drivers/` 芯片无关驱动、`user/` 外设自检示例、I2C 合并式 `write_read`（接从设备后）；接线类补测见 §11 |
| P1 / M9 时钟系统（HSE 8 MHz → PLL → 168 MHz） | ✅ 已实现并实机验证（见 §5.1 H1–H3；F405；F407/H743 待接回复测） | `src/platform/stm32f4/clock.rs` |
| P2 / M10 HAL 抽象层 + SPI / I2C / UART | **方案已定（选型 A），未开始实现** | `embedded-hal` 1.0 trait + 平台寄存器实现 + QEMU mock；不采用厂商 HAL crate；底层驱动（H4–H9）已就绪，HAL 只需封装为 trait |

## 10. 已知阻塞问题（硬件/有效错误优先）

| 阻塞 | 影响 | 需要什么 | 参考 |
| --- | --- | --- | --- |
| ~~H743 待复测~~ → **已解除**（2026-12-20 17:08–17:09 实机完成 release/debug 40/40、负向、实时性） | — | — | `docs/hardware-validation.md` §3 |
| ~~当前板 F405 无平台支持~~ → **已解除**：`platform-stm32f405` 已加，release 实机 **40/40**（2026-12-20 18:47）。F407 已拆除 → M9/HAL 的 F407 实机验收暂缓 | 需确认 **F405 板载 HSE 频率**（PLL/UART 波特率依据；默认按 8 MHz 假设未启用）与精确型号丝印 | 用户确认后做 H1 时钟树（HSE→PLL→168 MHz） | 路线图 §8.5、`docs/hardware-validation.md` §3.5 |
| HAL 外设引脚/实例未确认 | SPI/I2C/UART 无法写死平台映射与实机自检 | 用户确认引脚/实例/回环方式 | STATUS 历史讨论、路线图 M10 |
| 无其他硬件相关有效错误 | — | — | KI-035 为 QEMU 偶发，**归档**不修 |

开放缺陷的权威登记（含非阻塞项）：[known-issues.md](docs/known-issues.md) §1。

## 11. 下一阶段目标（按路线图 §8.5 硬件基础设施阶段 1）

阶段 1「硬件基础设施」**H1–H11 全部完成**（F405 release 实机全部断言通过，2026-12-20 22:48，`docs/evidence/f405-release-selftest-47-iwdg-2026-12-20.log`）：H1 时钟树、H2 超时回退、H3 DWT 校准、H4 GPIO 复用、H5 NVIC、H6 UART、H7 SPI、H8 I2C、H9 DMA、H10 IWDG（喂狗存活 ~200 ms > 超时 ~101 ms → 停止喂狗被真实复位）、H11 复位原因（`IndependentWatchdog`、`RCC_CSR.RMVF = bit24` 实测纠正）。

> **HAL 参考调研（2026-12-22）**：ChibiOS/HAL 与 FreeRTOS 生态对比 + 差距清单 G1–G12 + 决策点 Q1–Q6 见 [`docs/hal-landscape-chibios-freertos.md`](docs/hal-landscape-chibios-freertos.md)。**只读调研，未改代码**；下一步方向待项目负责人决策。

> **架构重构 M1（2026-12-22，分支 `refactor/architecture-m1`）**：备份 → Board 层（`boards/kestrel_f405` + 仅仿真的 `boards/qemu_mock`）→ Application 迁到 `applications/`（默认示例 `my_led` 经 Board 取 HAL 资源）→ Driver 最小切片（`drivers/official/jedec_id.rs`）→ 纯度检查扩展；证据：F405 release 实机 `docs/evidence/f405-release-selftest-49-board-2026-12-22.log`、`docs/evidence/f405-app-board-my-led-2026-12-22.log`，QEMU ARM 与 RISC-V 复跑。截至 M1 收尾为本地 6 个提交（`e29ab3b`）；M1.1 收尾后已随本分支推送到 `origin/refactor/architecture-m1`，**仍未合并 main、未建 PR**。
>
> **架构加固 M1.1（2026-12-22，分支 `refactor/architecture-m1`，收尾）**：① Board feature 强制（`src/lib.rs` 三组 `compile_error!`：一次构建只能选一个 Board、`board-qemu-mock` 仅限 QEMU 不得用于硬件平台、`app` 必须显式选 Board；`hw.sh --chip h743 --app` 提前拒绝；H743 `hal,selftest` 无 Board 时只标 `n/a`）；② 证据口径：F405 日志改名 `49-board`、`results.jsonl` 引用同步、删除的调试日志路径改 `-`、JEDEC mock 结果不冒充实机；③ 资源所有权**审查** `docs/architecture/resource-ownership.md`（未实现框架）；④ 多核**约束** `docs/architecture/multicore-constraints.md`（未实现 SMP）。验证：编译矩阵 `docs/evidence/m1-1-board-feature-matrix-2026-12-22.log`（P1–P7 正例 / N1–N8 负例）、QEMU ARM `./run.sh --check --selftest`、QEMU RISC-V `./run.sh --arch riscv --selftest`、F405 release 实机 `./scripts/hw.sh --chip f405 --selftest` 与 `--app`；结果绑定 `ff06335`（见 §3–§5.1）。

下一步（按优先级）：
1. ~~阶段 2 HAL 实机验证~~ → ✅ 已完成（2026-12-21 02:13，F405 release `49/49` 含 `hal.mock_traits` 与 `m7.hal_stm32f4`；日志 `docs/evidence/f405-release-selftest-49-hal-2026-12-21.log`）。
2. **HAL 补全**：~~`SpiDevice`（片选由 `OutputPin` 控制 + `transaction`）~~ ✅ 已完成（2026-12-22，`src/hal/spi.rs::CsSpiDevice` + `hal::stm32f4::spi_device`；QEMU ARM 与 F405 实机均 `spidev=true`）；余下：USART RXNE 中断 / DMA 方向收发；`src/drivers/` 芯片无关驱动（只依赖 `hal::` trait）；`user/` 外设自检示例（SPI 环回/读 ID、I2C 扫描、UART 回显）；IMU/飞控业务仍暂缓。I2C trait `transaction` 目前逐条执行（无 repeated START），接从设备后可补合并式 `write_read`。
3. **可选补测（需接线/器件）**：PA9–PA10 短接 → `--uart-loopback`；PA7–PA6 短接 → `--spi-loopback`；I2C 从设备 → `write/read`；`software_reset()` 软复位（`.uninit` 标记验证 `ResetCause::Software`）。
4. 待接回：F407（M9/HAL 实机验收）、H743（`--app`、25 MHz HSE/PLL）暂缓；F405 的 debug 自测 / `--neg` / `--app` 未跑。
5. 内核遗留（KI-001 🟥、KI-002/KI-004/KI-013、KI-016 默认未开启护栏）按需。

## 12. 最近一次状态更新时间

- **2026-12-22 12:10 (Asia/Shanghai)**（第四十九轮：**架构加固 M1.1（Architecture Hardening）收尾 —— Board feature 互斥/合法性强制、证据口径统一、资源所有权审查、多核约束；分支 `refactor/architecture-m1` 普通 fast-forward 推送**。被测源码 `ff06335`（在既有 6 个 M1 提交之上新增提交，旧 6 个 SHA 未改；未切 main、未改备份、未拆 Workspace、未建 PR/未合并）。① **Board feature 强制**：`src/lib.rs` 三组 `compile_error!`——两 Board 同选（`board-kestrel-f405`+`board-qemu-mock`）、`board-qemu-mock` 配任一硬件平台（`platform-stm32f405/407/h743`）、`app` 无任何 `board-*` 均编译失败并给出明确中文错误；`board` 模块的 qemu-mock cfg 加 `not(board-kestrel-f405)` 只为避免次生 E0428；`Cargo.toml` 注明默认 features 面向 QEMU ARM（mock 板）、硬件构建必须 `--no-default-features` + 真实 Board；`scripts/hw.sh` 对 `--chip h743 --app` 构建前拒绝（exit 2，H743 暂无已验证 Board，`--selftest/--neg/--realtime` 仍可用）；`src/selftest.rs::check_hal_mock` 的 Board 段按 `board-*` 条件编译（H743 `hal,selftest` 无 Board → `board=true(n/a (no board-* feature))`，顺带修掉该组合此前 E0433 找不到 `crate::board`），Driver mock 段保留且 diag 明确 `mock bus, NOT a real device`。② **编译矩阵**（干净树 `ff06335` 重跑，`docs/evidence/m1-1-board-feature-matrix-2026-12-22.log`）：正例全通过——P1 QEMU ARM `--features app`、P2 F405 selftest、P3 F405 app、P4 F407 selftest、P5 H743 `hal,selftest`（无 Board）、P6 RISC-V selftest（无 hal/Board）、P7 RISC-V app（`hal,board-qemu-mock`）；负例全部按预期失败——N1 F405+mock 同选、N2 mock 板+F405、N3 F405 app 无 Board、N4 F405 板配 QEMU ARM 平台、N5 默认 features + `board-kestrel-f405`、N6 H743 app（cargo 级）、N7 RISC-V app 无 Board/hal、N8 `hw.sh --chip h743 --app`（rc=2）。③ **测试证据口径**：`f405-release-selftest-50-board-2026-12-22.log`（旧名，已不存在）→ `docs/evidence/f405-release-selftest-49-board-2026-12-22.log`（实际 `自测结果 49/49`，日志内容未动）；`STATUS.md`/`docs/context-checkpoint.md`/`KestrelOS_handover.md`/`results.jsonl` 引用同步；`results.jsonl` 中指向已删除调试日志 `…-49-hal-diag-…` 的 2 条 superseded 记录 `log` 改 `-` 并注明原日志已删除；JEDEC `Ok(JedecId { 0, 0, 0 })` 明确为 `MockSpiBus` 回环、**不是真实器件验证**（真实器件 `NOT VERIFIED`）。审计其余 F405 release 日志文件名数字均与实际 `N/N` 一致；历史提交消息（`b5f1e25`）中旧 `50-board` 名不改历史、仅说明。④ **资源所有权审查**（`docs/architecture/resource-ownership.md`，只审查不实现）：`Board`/`BoardPeripherals`/`HalPin` 皆 `Copy` 且 `Board::take()` 可重复调用；`led_output()` 重复调用重置同一引脚电平；`Spi/I2c/Serial::init` 无占用标记可重入；`CsSpiDevice` 仅 move 独占 bus+cs、底层 `Spi` 仍 `Copy`；DMA 仅 `DmaMem2Mem::new(0..=7)` 范围检查、无分配器、仅 MEM2MEM；`Nvic` 为 unit 类型裸操作、无 handler 注册/占用；给出跨核资源访问安全边界 6 条；现状汇总表全部 ❌/🟨，后续 token/句柄令牌模式仅列为待授权建议。⑤ **多核架构约束**（`docs/architecture/multicore-constraints.md`，只加约束不实现 SMP）：总则 C1–C7（每核可实例化、不依赖隐式执行上下文、同步可扩展、不假设单一全局、中断可扩展、内存模型可说明、不提前实现 SMP）+ Scheduler/Task/Sync/IPC/Interrupt/Timer/Memory/Runtime 逐模块约束、评审检查单与 `static` 全局现状审计（`sched.rs` TASKS/READY/CURRENT/COUNT、`tasks.rs` 任务池/POOL_USED、`time.rs` 节拍计数、timer 槽表、`port.rs` 钩子与临界区深度、`tickstat`/`tickless`、console/rtt 全局缓冲等，均标 ❌/🟨 未抽象）。⑥ **文档接线**：`architecture-spec.md` 新增 §7 Board feature 选择规则（含 P/N 证据映射）；`module-boundaries.md`、`board-design.md` §4.1、`docs/architecture.md`、`README.md` 文档地图、`CHANGELOG.md`、`docs/development-roadmap.md` §8、`docs/architecture/application-development.md` 同步。⑦ **验证结果**（均绑定 `ff06335`，详见 §3/§4/§5.1 与 `results.jsonl`）：QEMU ARM `./run.sh --check --selftest` → 三项纯度检查 OK（kernel 无架构/平台依赖；arch/kernel 不依赖 HAL；drivers 只依赖 HAL、boards 无寄存器、applications 不碰平台/裸引脚）+ `41/41`（`board_driver board=true(qemu-mock…) drv=true(… mock bus, NOT a real device) ok=true`）；QEMU RISC-V `./run.sh --arch riscv --selftest` → `32/32`；F405 实机 `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 45` → release `49/49`（日志 `docs/evidence/f405-release-selftest-49-board-m1_1-2026-12-22.log`，含 `board=true(kestrel-f405…)` 与新 diag 文案）；F405 实机 `--app` → `ran`（日志 `docs/evidence/f405-app-board-my-led-m1_1-2026-12-22.log`，横幅 `应用目录：applications/   板级：kestrel-f405…`；LED 闪烁/按键属肉眼现象，自动化只证烧录并运行）；F407/H743 release 编译由矩阵 P4/P5 覆盖（H743 本轮未实机跑，`NOT VERIFIED`）；`./scripts/status.sh --check` 四项 OK；`rustfmt --edition 2024 --check` 对本次改动文件的新增行无差异（全仓 fmt 基线本就不干净：`src/lib.rs` 树 214 处、`src/selftest.rs` 树 68 处既有差异，未全仓格式化）。⑧ **提交与推送**：在 `e29ab3b` 之上分阶段新增提交（Board 强制 `ff06335`；证据矩阵/口径；文档；AUTOGEN 刷新），普通 fast-forward `git -c http.version=HTTP/1.1 push origin refactor/architecture-m1`，无 force；推送后 `git ls-remote origin refs/heads/refactor/architecture-m1` 与本地 HEAD 一致，`origin/main` 仍 `adeda0a69aef…`、本地 `main` 仍 `938445f`（未改、未合并）。**未完成/风险**：无资源管理框架（上述多项仍可重复获取/重入）；SMP 未实现、核心模块仍单核全局；H743 无 Board/HAL/`--app` 仍 `NOT VERIFIED`；JEDEC 无真实器件；默认 `cargo build` 仍是 QEMU ARM + mock 板（硬件构建必须 `--no-default-features` + 真实 Board）。）。
- **2026-12-22 04:40 (Asia/Shanghai)**（第四十八轮：**架构重构 M1（Architecture Refactoring M1）——备份 → 分支 → Board/HAL/Driver/Application 分层落地**。分支 `refactor/architecture-m1`（由 `main@938445f` 切出；当时**未 push、未合并 main**；M1.1 收尾时已随本分支推送，仍未合并 main）。① 备份：`backup/kestrelos-original-20261222-041756.bundle`（`--all HEAD`，`bundle verify` OK、克隆 HEAD/tree/77 提交与原始一致、fsck OK）与 `backup/kestrelos-original-20261222-041756/`（rsync 排除 backup/target；与原始逐字节校验一致、148 文件、git 状态干净）；记录 `docs/architecture/backup-record.md`；`.gitignore` 加 `/backup/`。② 调查：`docs/architecture/current-architecture.md`（各文件真实职责、代码级依赖统计、feature 全表、bin/链接关系、芯片耦合清单、迁移对照表、Workspace W1–W4 方案）。③ **Board 层**：`boards/kestrel_f405/{mod,pins,peripherals,config}.rs`（LED1 PB12/LED2 PB13 低有效、BUTTON PD8 上拉、USART1 PA9/10、SPI1 PA5/6/7+CS PA4、I2C1 PB6/7；`Board::take/led_output/button_input`；能力声明 `has_i2c_devices=false`，不虚构传感器）；`boards/qemu_mock/`（仅仿真，`HalPin=hal::mock::MockPin`，板名标注 `simulation only`）。新 feature `board-kestrel-f405`/`board-qemu-mock`（默认含后者）；`hw.sh` F405/F407 自动加 `board-kestrel-f405`；`run.sh` QEMU/RISC-V `--app` 自动加 `hal,board-qemu-mock`。④ **Application 迁移**：`user/{mod,my_led,example}.rs` → `applications/{mod.rs,examples/my_led.rs,examples/example.rs}`（`git mv`），`user/README.md` 留迁移说明；`application::main(board: Board)`，任务内 `Board::take()` + `board.led_output/button_input`；任务名/栈/优先级/LED 周期/按键消抖与打印**不变**；`src/lib.rs` `#[path="../applications/mod.rs"]`、`runtime::boot()` app 模式 `Board::take()` 后传入。⑤ **Driver 层**：`drivers/mod.rs`、`drivers/official/{mod,jedec_id}.rs`（只依赖 `hal::SpiDevice`；一次事务 `TransferInPlace([0x9F,0,0,0])` 读 JEDEC ID；**无真实 Flash → 实机数据 `NOT VERIFIED`**）。⑥ **纯度检查**：`run.sh --check` 新增 drivers 无平台/寄存器/芯片符号、boards 无寄存器访问、applications 无 `platform::stm32`/volatile/`Pin::new`；并修 `run.sh` 在 bash 3.2 `set -u` 下空 `BUILD_ARGS` 的 unbound 报错（`./run.sh --check` 无额外 feature 时命中）。⑦ **测试**：`cargo fmt --check` 仓库基线本就不干净（`src/text/*`、`src/lib.rs` 等大量既有差异，未整体格式化以免乱改无关模块；本次新增文件已 `rustfmt` 干净）；`./run.sh --check --selftest` → 纯度三项 OK、**ARM QEMU 41/41**（`[diag] board_driver board=true(qemu-mock…) drv=true(js=Ok(JedecId{0,0,0})) ok=true`、`hal_mock … spidev=true … ok=true`）；`./run.sh --arch riscv --selftest` → **32/32**（不启用 hal）；`./run.sh --app --timeout 3` 与 `./run.sh --arch riscv --app --timeout 3` → 运行到超时无崩溃（板级 `qemu-mock`）；F405/F407 编译（`platform-stm32f405/407,hal,board-kestrel-f405,selftest|app`）通过、H743 `platform-stm32h743,hal,selftest` 编译通过（无 Board）。**F405 实机**：release 自测 **49/49 全部通过**（`[diag] board_driver board=true(kestrel-f405 (STM32F405RG, 8 MHz HSE -> PLL 168 MHz, RTT console)) drv=true(js=Ok(JedecId{0,0,0})) ok=true`、`hal_stm32f4 … spidev=true … nvic=true ok=true`；日志 `docs/evidence/f405-release-selftest-49-board-2026-12-22.log`）；`--app` 烧录运行（日志 `docs/evidence/f405-app-board-my-led-2026-12-22.log`：`应用目录：applications/   板级：kestrel-f405 (STM32F405RG, …)`；LED 闪烁/按键为肉眼现象）。⑧ **未完成（如实）**：Cargo Workspace 拆分（单 crate 保留 + W1–W4 方案）、独立应用 Cargo 工程（阻塞原因与路径见 `docs/architecture/application-development.md` §5）、`kestrel::init() -> Result<Board, Error>` 完整统一 API（现为 `runtime::boot()` 固定阶段 + `Board::take()`）、H743 Board/HAL（无验证事实，不创建）、`drivers/user/`、`selftest.rs` 拆分。新增架构文档：`docs/architecture/{architecture-spec,module-boundaries,board-design,platform-design,driver-design,application-development}.md`；更新 README/`docs/architecture.md`/`docs/porting-guide.md`/`docs/app-writing-guide.md`/`docs/writing-a-task.md`/CHANGELOG/checkpoint/handover/roadmap）。
- 上一条：2026-12-22 03:55 第四十七轮
- **2026-12-22 03:55 (Asia/Shanghai)**（第四十七轮：**HAL 参考调研：ChibiOS/HAL 与 FreeRTOS 生态 → 差距清单（只读调研，无代码改动）**——新文档 `docs/hal-landscape-chibios-freertos.md`：① 实际抓取并核实 [ChibiOS `hal.h`（9.1.0）](https://raw.githubusercontent.com/ChibiOS/ChibiOS/master/os/hal/include/hal.h)、`hal_pal.h`、`hal_spi.h`、`hal_serial.h`、HAL 产品页：HAL 与内核同仓、`halInit()`、`halconf.h` 的 `HAL_USE_*` 默认 FALSE、`HAL_RET_*` 错误码、HAL API + LLD 两层、SPI v1/v2 LLD、`SerialDriver` 带 VMT/输入输出队列/状态机 `SD_UNINIT/SD_STOP/SD_READY`、阻塞/超时/异步 API 与 I-class 后缀、`sdIncomingDataI/sdRequestDataI`、PAL 的等待线程队列 + 回调双模式与 `_pal_isr_code`（`osalSysLockFromISR` + `osalThreadDequeueAllI`）、OSAL 解耦可选 RTOS；② 核实 FreeRTOS-Kernel 仓库只有内核源码/include/portable（README："kernel source/header files and kernel ports only"），`FreeRTOS/FreeRTOS` 的 `FreeRTOS/` 下只有 `Source/Demo/Test/License`，无 HAL；`FreeRTOS/FreeRTOS-Plus-IO` 仓库与 freertos.org 对应页面均 404 → **官方 FreeRTOS-Plus-IO 现状 NOT VERIFIED**；FreeRTOS 生态的外设抽象实为厂商 HAL（STM32Cube HAL 等）+ 中断边界契约（`...FromISR()`、`configMAX_SYSCALL_INTERRUPT_PRIORITY`、弱回调）——这些列为"背景常识、未抓取官方文档核实"。文档含对比总表（HAL 归属/分层/抽象手段/裁剪/生命周期/引脚板级/并发/中断 I/O/超时/错误/DMA/测试 mock/可移植性/异步/许可）、差距清单 G1–G12（重点：G1 `src/drivers/` 为空、G2 无中断驱动 I/O、G3 无调用方超时/异步、G4 `Copy` 句柄无并发保护、G5 无统一 init/生命周期、G6 无板级描述、G7 错误模型偏粗、G8 外设 DMA 未接入；G12 已有优点）、可借鉴/不照搬清单、决策点 Q1–Q6（下一项范围、HAL 是否可感知内核、`Copy` 句柄是否收紧、是否加 `src/board/`、错误模型是否细化、提交方式）。文档指针写入 STATUS §11、roadmap §8、checkpoint 第四十六轮、handover 顶部、CHANGELOG。**未改任何代码/测试/脚本**；按用户 2026-12-22 新规范（不得未经授权 push 主分支）本轮只做本地提交，**未 push**，待负责人决定 Q1–Q6 与是否推送。）。
- 上一条：2026-12-22 02:20 第四十六轮
- **2026-12-22 02:20 (Asia/Shanghai)**（第四十六轮：**HAL `SpiDevice<u8>` + 软件片选**——新 `src/hal/spi.rs`：`CsSpiDevice<B, CS, D>`（`B: SpiBus<u8>`、`CS: OutputPin<Error = B::Error>`、`D: DelayNs`），`new`（低有效）/`active_high`（高有效）；`transaction` = 选中 CS → 按序执行 `Read/Write/Transfer/TransferInPlace/DelayNs` → `flush` → 释放 CS；**出错也释放 CS 且总线错误优先**；`CsStats{transactions,cs_asserts,cs_deasserts}` 诊断计数。`hal::stm32f4::spi_device(bus, cs_pin) -> Option<SpiDeviceCs>`（`SpiDeviceCs = CsSpiDevice<Spi, GpioPin, DwtDelay>`，CS 初始高）。`MockPin` 错误类型统一为 `HalError` 并新增 8 次电平变化历史 `history()`（证明片选先低后高）。断言（扩展现有两项，计数仍 49）：`hal.mock_traits` 增加 `spidev` 段（`[Write, DelayNs(1500), Transfer, TransferInPlace]` → rx 正确、`MockDelay.total_ns=1500`、`flushes=1`、`last_write=[0x11,0x22]`、统计 1/1/1、历史 `[false,true]`；故障注入 → `Err(Bus)` 且历史 `[false,true,false,true]`、`cs_deasserts=2`；高有效历史 `[true,false]`）；`m7.hal_stm32f4` 增加 `spidev` 段（SPI1 + PA4 作 CS，`[Write(0x9F), DelayNs(2000), TransferInPlace]` → `Ok`、统计 1/1/1、事务后 PA4 ODR 读回高、`clock_hz==5_250_000`）。**实测**：F405 release `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 45` → **49/49 全部通过**（`[diag] hal_mock … spidev=true … ok=true`、`[diag] hal_stm32f4 gpio=true serial=true spi=true spidev=true i2c=true delay=true(dt=168024) dma=true nvic=true ok=true`；日志 `docs/evidence/f405-release-selftest-49-spidev-2026-12-22.log`）；QEMU ARM `./run.sh --check --selftest` 复跑 41/41（首次 40/41 为 `sched.delay_accuracy` late，KI-035 归档类，`hal.mock_traits` 通过）；RISC-V `./run.sh --arch riscv --selftest` 32/32（`hal` 不参与其构建）；`./run.sh --check` 的 HAL 纯度检查覆盖新文件 `src/hal/spi.rs`。另：按用户 2026-12-22 约定把「AI 开发任务工作流（8 步）」写入本文件特别规定第 8 条与 checkpoint 工作约定；STATUS §1 被测源码行更新为 `9c18547`；旧结果行（HAL 首验 49/49、上一轮 QEMU 41/41 与 RISC-V 32/32）标 superseded。）。
- 上一条：2026-12-21 02:25 第四十五轮：**`user/my_led.rs` 用 HAL 重写**——任务逻辑改为只依赖 `embedded-hal` 1.0 trait：`blink_loop<P: OutputPin + StatefulOutputPin>` 用 `toggle()`、`button_loop<P: InputPin>` 用 `is_low()`；引脚实现编译期选择：STM32F4 实机 `hal::stm32f4::GpioPin`（`GpioPin::output/input`），其它启用 `hal` 的平台 `hal::mock::MockPin`，未启用 `hal`（RISC-V `--app`）退回 `platform::gpio`；引脚声明 PB12/PB13/PD8 与任务名/优先级不变。验证：F405 `./scripts/hw.sh --chip f405 --app --speed 1000` 烧录并运行（`ran`，日志 `docs/evidence/f405-app-hal-my-led-2026-12-21.log`；LED 闪烁/按键属肉眼现象）；QEMU ARM `./run.sh --app --timeout 3`（HAL mock 路径）运行；三个 app 构建（F405 `platform-stm32f405,app,hal`、QEMU ARM `--features app`、RISC-V `arch-riscv32,platform-qemu-virt-riscv32,app`）均通过。文档：user/README、STATUS §5.1/§8/§12）。
- 上一条：2026-12-21 02:15 第四十四轮：**HAL 门面 F405 实机验证通过**——用户接回 J-Link 后 `probe-rs list` 列出 `1366:0101:000000123456`；首次 `probe-rs download` 报 `Target device did not respond`，`probe-rs reset --chip STM32F405RG` 后正常。`./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 45` → release **49/49 全部通过**（既有 47 + `hal.mock_traits` + `m7.hal_stm32f4`；`[diag] hal_stm32f4 gpio=true serial=true spi=true i2c=true delay=true(dt=168029) dma=true nvic=true ok=true`、`[diag] hal_mock … ok=true`、`[diag] iwdg boot=after_reset … ok=true`）。实机调试中修了两处**自测断言**（非驱动缺陷）：① `m7.hal_stm32f4` 的 NVIC 段原先"先 enable 再 set_pending"，IRQ 37 无注册 handler → 进入 cortex-m-rt `DefaultHandler` 自旋（固件停滞、日志断在 dma 后）；改为禁用态挂起/清除 → 使能读回 → 禁用，全程不出现"已使能且挂起"；② SPI 段把 `Config::mode0(3)`（`div_log2=3` → /8 → 10.5 MHz）当成 /16，改为 `mode0(4)`（与 H7 断言同配置）后 `clock_hz==5_250_000` 成立。日志 `docs/evidence/f405-release-selftest-49-hal-2026-12-21.log`；调试期 FAIL 行标 superseded；47/47 旧行标 superseded（其日志仍作 H10/H11 证据）。）。
- 上一条：2026-12-21 01:50 第四十三轮：**阶段 2 HAL 门面接入**——新增 `src/hal/`（`embedded-hal` 1.0 trait：`digital::{OutputPin,StatefulOutputPin,InputPin}`、`spi::SpiBus<u8>`、`i2c::I2c<SevenBitAddress>`、`delay::DelayNs`；1.0 无 serial/DMA/IRQ → 自研 `hal::serial::{Read,Write}`、`hal::dma::MemCopy`、`hal::irq::Controller`；统一错误 `HalError`）；`stm32f4.rs` 把 H4–H9 驱动包成 trait 实现（`GpioPin`/`Spi`/`I2c`/`Serial`/`DwtDelay`/`DmaMem2Mem`/`Nvic`），`mock.rs` 为平台无关 mock；新断言 `hal.mock_traits`（ARM QEMU 41/41 通过）与 `m7.hal_stm32f4`（F405/F407 实机，**NOT VERIFIED**：`probe-rs list` 报 `No debug probes were found`）；F405 release 固件编译链接通过；`run.sh --check` 增 HAL 纯度检查（kernel/arch 不得依赖 HAL；HAL 门面/mock 无寄存器/架构符号）；`scripts/hw.sh` 实机构建统一带 `hal` feature；RISC-V 回归 32/32 不变。）。
- 上一条：2026-12-20 23:1x 第四十二轮：阶段 1 **H10 IWDG + H11 复位原因**完成——`src/platform/stm32f4/iwdg.rs`；F405 release 新增断言 `m7.iwdg_reset_and_cause` 全通过（一次自测两次启动：`Div32/RLR=100` 约 101 ms 超时，喂狗 5 次每次 ~40 ms 存活 ~200 ms，停止喂狗后芯片被 IWDG 复位；复位后 `reset_cause()==IndependentWatchdog`、`RCC_CSR.IWDGRSTF` 置位、`csr_flags=0x34000000`；`clear_reset_flags()` 后 `flags_after=0x00000000`）。**实测纠正：STM32F4 `RCC_CSR.RMVF` 在 bit24（`0x0100_0000`）而非 bit2**。`software_reset()` 软复位未实机验证。**阶段 1 H1–H11 全部完成**；QEMU 仅编译检查）。
- 上一条：2026-12-20 22:39 第四十一轮：阶段 1 **H9 DMA** 完成——`src/platform/stm32f4/dma.rs`（DMA1/2 流配置、MEM2MEM 仅 DMA2）；F405 release **46/46**（`m7.dma_mem2mem`：8 字拷贝相等、NDTR=0、EN=0、DMA1 拒绝 MEM2MEM；缓冲在 SRAM——CCM 不可 DMA）。同时发现断电重插后 PA9–PA10 短接失效（`recv=0`）→ H6 断言拆为 `m7.uart_config`（始终）与 `m7.uart_loopback`（feature `uart-loopback-wired`，`hw.sh --uart-loopback`）。QEMU 仅编译检查。）。
- 上一条：2026-12-20 22:33 第四十轮：阶段 1 **H8 I2C** 完成——`src/platform/stm32f4/i2c.rs`（I2C1/2/3，100 kHz/400 kHz，`probe/write/read`）；F405 release **45/45**（`m7.i2c_bus_probe`：CCR=210/TRISE=43 读回一致、PB6/PB7 空闲高、`probe(0x3C)`→`NoAck`、结束后 SR1=0 SR2=0；`write/read` 数据收发无器件 → `NOT VERIFIED`）。用户指示：QEMU 不用频繁测、I2C 无设备。）。
- 上一条：2026-12-20 22:22 第三十九轮：J-Link 恢复后补跑 **H7 SPI 实机**：F405 release **44/44**（`[diag] spi cr1=0x035c br=3 clock_hz=5250000 (pclk2/16) sent=4 idle_ok=true no_errors=true ok=true`；发送通路/寄存器已验证，**自收需 PA7–PA6 短接**）；并修正断言拆分（`m7.spi_config` 无接线可判、`m7.spi_loopback` 需 feature `spi-loopback-wired`）。）。
- 上一条：2026-12-20 21:55 第三十八轮：**H7 SPI 代码完成**（`src/platform/stm32f4/spi.rs` + 断言 `m7.spi_loopback`，F405 release 构建通过、QEMU ARM 40/40、RISC-V 32/32）；**实机未验证**——用户 21:5x 告知断电后，`probe-rs list` 报 `No debug probes were found`（J-Link 未枚举），待 USB 重新接入后补跑。另修脚本健壮性：`run.sh`/`scripts/hw.sh`/`scripts/status.sh` 里 `$VAR` 紧跟中文全角字符时在 `LC_ALL=C` 环境下会被当成变量名的一部分（bash 3.2 → `unbound variable`），全部改为 `${VAR}`。）。
- 上一条：2026-12-20 19:32 第三十七轮：阶段 1 **H6 UART** 完成——`src/platform/stm32f4/uart.rs`（USART1/2/3 轮询 + RXNE 中断使能）；F405 release **43/43**（新断言 `m7.uart_loopback`：PA9/PA10 短接环回 115200 8N1 发 4 收 4 逐字节一致、BRR=729 读回一致、CR1=0x200C、TC 置位、无错误）。）。
- 上一条：2026-12-20 19:10 第三十六轮：阶段 1 H4 GPIO 复用 + H5 NVIC 完成，F405 release **42/42** 实机通过；并修 **KI-036**：tickless 批量到期后立即重装 SysTick，修复"唤醒后高优先级任务忙跑时节拍被拉长到 500 Hz"的时间变慢问题；`--realtime` 复测单次切换估计 5.51 µs）。
- 2026-12-20 19:01 第三十五轮：阶段 1 H1/H2/H3 —— F405 时钟树 HSE 8 MHz → PLL 168 MHz 实机验证通过（41/41，新增 `m7.clock_tree_hse_pll`）；H2 超时回退注入通过；H3 DWT 校准 168001/168000；`--realtime` 首次 168 MHz 数据）。
- 上一条：2026-12-20 18:47 第三十四轮（`platform-stm32f405` + HSI 基线 40/40）。
- 2026-12-20 17:09 (Asia/Shanghai)（第三十三轮：H743 实机 P0 复测完成——release 40/40、debug 40/40、`--neg usage-fault` 通过、`--realtime` 首次实测；KI-031 → 🟩 FIXED。仅文档更新，无内核代码改动）。
- 上一条：2026-12-20 16:35 第三十轮（SSOT 权威入口）；17:0x 第三十二轮（H743 接入与晶振事实）。

---

**文档职责（谁维护什么）**

| 文件 | 唯一职责 |
| --- | --- |
| `STATUS.md`（本文件） | 当前真实状态、测试基线（绑定 commit）、完成度、阶段、阻塞、下一阶段目标 |
| `README.md` | 项目介绍、快速开始、指向 STATUS 的入口（不再写测试数量/完成度） |
| `CHANGELOG.md` | 正式版本变更历史（`[Unreleased]` 累积；发布时打 tag） |
| `docs/development-roadmap.md` | 未来开发计划（M9–M14 / P0–P5 清单与验收）；**不存当前测试统计** |
| `docs/known-issues.md` | Bug / 风险 / 解决过程（KI 登记册）；当前基线引用 STATUS |
| `docs/testing.md` | 测试方法、命令、验收标准、记录与更新 STATUS 的规则 |
| `docs/hardware-validation.md` | F407/H743 实机证据索引（日期/commit/构建/命令/日志）与实机边界 |
| `docs/architecture.md` | 架构设计（写于 M6，当前状态以 STATUS 为准） |
| `docs/evidence/` | 原始日志（只追加，不改写） |
| `docs/stm32f407-port-log.md`、`docs/stm32h743-port-log.md`、`docs/riscv-port-log.md`、`docs/kernel-completion-plan.md`、`docs/context-checkpoint.md`、`KestrelOS_handover.md` | 过程记录 / 交接（历史值标注「当时」） |
| `scripts/hw.sh`（根 `hw.sh` 为兼容垫片）、`run.sh` | 实机 / QEMU 执行脚本（每次判定后自动 `scripts/status.sh --record`） |
| `scripts/status.sh`、`docs/evidence/results.jsonl`、`ci/github-actions.yml`（工作流模板，需 workflow scope 才能启用） | SSOT 自动化：`--check` 校验 / `--write` 重写 AUTOGEN / `--record` 机器记录；CI 跑 QEMU 双 ISA 各一次 + 状态检查 |

**如何更新本文件**：改代码并跑完一次对应回归后，只改 STATUS 对应行（结果、commit、日期、证据）+ §12 时间；再按需在 `CHANGELOG.md` `[Unreleased]`、`known-issues.md` §3、路线图 §8 追加记录。**第二步自动化已实现**（`docs/testing.md` §6）：`run.sh` / `scripts/hw.sh` 每次判定后自动 `scripts/status.sh --record` 追加到 `docs/evidence/results.jsonl` 并刷新本文件顶部 AUTOGEN；`./scripts/status.sh --check` 为 CI 门禁（校验快照新鲜度、当前文档不得写死测试数量、链接与证据存在、每条数字结果能在本文件找到）。
