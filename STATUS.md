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

<!-- STATUS:AUTOGEN:BEGIN -->
- 状态生成时间：2026-12-20 22:40 (Asia/Shanghai)
- 分支：`main`
- Commit（区块生成时的 HEAD 快照）：`fa6ecad`（`fa6ecad8f08df05ed6abdd5949216d5ca281db72`）；之后的 docs-only 提交不改变被测源码 commit（见 §1）
- 版本：`0.1.0`（无 git tag；正式发布时在 `CHANGELOG.md` 建条目并打 tag）
- 权威入口：`STATUS.md`（本文件）
- 最近测试结果（来自 `docs/evidence/results.jsonl`，机器记录，仅供参照；§3–§6 为人工整理的行）：
    - f407 / release / selftest：40/40（commit 3ceb818，2026-12-20，日志 `docs/evidence/f407-release-selftest-40-2026-12-20.log`）
    - f407 / debug / selftest：40/40（commit 3ceb818，2026-12-20，日志 `docs/evidence/f407-debug-selftest-40-2026-12-20.log`）
    - f407 / release / neg:usage-fault：FAIL-FAST ok (usage-fault)（commit 3ceb818，2026-12-20，日志 `docs/evidence/f407-neg-usage-fault-2026-12-20.log`）
    - f407 / release / app：ran（commit 3ceb818，2026-12-20，日志 `docs/evidence/f407-app-2026-12-20.log`）
    - h743 / release / selftest：40/40（commit cc26aef，2026-12-20，日志 `docs/evidence/h743-release-selftest-40-2026-12-20.log`）
    - qemu-arm / debug / selftest：40/40（commit 0b84370，2026-12-20，日志 `-`）
    - h743 / debug / selftest：40/40（commit cc26aef，2026-12-20，日志 `docs/evidence/h743-debug-selftest-40-2026-12-20.log`）
    - h743 / release / neg：FAIL-FAST ok (usage-fault)（commit cc26aef，2026-12-20，日志 `docs/evidence/h743-neg-usage-fault-2026-12-20.log`）
    - h743 / release / realtime：completed（commit cc26aef，2026-12-20，日志 `docs/evidence/h743-realtime-2026-12-20.log`）
    - f405 / release / selftest：46/46（commit 9c23243，2026-12-20，日志 `docs/evidence/f405-release-selftest-46-dma-2026-12-20.log`）
    - f405 / release / realtime：completed（commit d5ef104，2026-12-20，日志 `docs/evidence/f405-realtime-168mhz-after-tickless-fix-2026-12-20.log`）
    - qemu-riscv / debug / selftest：32/32（commit d41508f，2026-12-20，日志 `-`）
<!-- STATUS:AUTOGEN:END -->

## 1. 当前版本、分支、Commit

| 项 | 值 |
| --- | --- |
| 项目版本（Cargo.toml `version`） | `0.1.0`（未发布正式版本；无 git tag，`CHANGELOG.md` 的 `[Unreleased]` 累积） |
| 分支 | `main` |
| 当前 Commit（SSOT 整理提交） | `137f92e`（`137f92e020ddd3dd9f810bdd7c1c3de6932f25df`）；被测源码见下一行 |
| 被测源码（最新一轮测试对应的 commit） | `3ceb818`（F407 实机 40/40、负向 usage-fault）；其后的 `7d33ba2`…`137f92e` 均为 docs-only（ARM QEMU 40/40、RISC-V 32/32 在该期间实跑，源码等价） |
| 远端 | `https://github.com/NanoNM/KestrelOS.git` `main` |

## 2. 项目开发阶段

- 定位：**实验 / 学习 / 研究级**、面向单核 MCU 的 `no_std` 静态内存 RTOS 内核（Rust）；目标演进为 **STM32F407/H743 飞控底座**，不是适航/量产级飞控。
- 当前阶段：**内核基础已完成 → 转向硬件底座**：P0 硬件基线（F407 已证；**H743 于 2026-12-20 17:08–17:09 补齐 release/debug 40/40、负向、实时性**）→ **下一步 P1 M9 时钟（需 F407 接回）→ P2 M10 HAL 抽象层 + SPI/I2C/UART**。
- **当前最高优先级：阶段 1「硬件基础设施」**（2026-12-20 用户清单，路线图 §8.5 H1–H11）：时钟树（HSE/HSI/PLL/AHB/APB）→ 超时回退 → SysTick/DWT 校准 → GPIO → NVIC → UART → SPI → I2C → DMA → IWDG → 复位原因检测；**当前接入的板子为 STM32F405**（F407/H743 已拆除）。
- **暂停/暂缓**：RISC-V 新功能（只做 32/32 回归）；**飞控相关功能（PWM/DShot/RC/IMU 业务/姿态解算，M11/M14）暂缓**；内核保护域余项/死锁检测/天花板等降为按需；KI-035（QEMU 偶发）归档不修。
- 路线图与阶段清单：[development-roadmap.md](docs/development-roadmap.md)。

## 3. ARM QEMU 测试状态（mps2-an386，Cortex-M4，仅功能证据，无周期计数器）

| 构建 | 结果 | commit | 日期 | 命令 / 证据 |
| --- | --- | --- | --- | --- |
| debug（默认） | ✅ **40/40** + 内核纯度检查 OK | adb1cda（共享 F4 平台重构后）／更早 3ceb818 | 2026-12-20 18:4x | `./run.sh --check --selftest` |
| release | ✅ **40/40** | 3ceb818 | 2026-12-20 | `./run.sh --release --selftest` |
| debug 英文（`--lang en`） | ✅ all checks passed（usage-fault 负向亦过） | 3ceb818 | 2026-12-20 | `./run.sh --lang en --selftest` |
| 负向 6 条（recursive / unlock-not-owner / mpu-guard / unpriv / stack-overflow / usage-fault） | ✅ 全过 | 3ceb818 | 2026-12-20 | `./run.sh --check --neg <case>` |
| QEMU release 偶发（KI-035） | 🗄 归档：压测 40 次中 2 次失败（38/40、39/40），不影响硬件；**不修** | 3ceb818 | 2026-12-20 | `docs/evidence/qemu-arm-release-flake-2026-12-20.log` |

## 4. RISC-V QEMU 测试状态（virt，RV32IMAC，第二 ISA 回归；不新增功能）

| 构建 | 结果 | commit | 日期 | 命令 |
| --- | --- | --- | --- | --- |
| debug | ✅ **32/32** | 3ceb818 | 2026-12-20 | `./run.sh --arch riscv --selftest` |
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
| release 自测（HSE 8 MHz → PLL **168 MHz**，含 H1–H9 断言） | ✅ **46/46** 通过（`m7.clock_tree_hse_pll`、`m7.gpio_alt_and_nvic`、`m7.uart_loopback` 均 ok）；`[diag] uart … sent=4 recv=4 got=0x55,0xaa,0x5a,0xa5 ok=true`、`[diag] spi … sent=4 ok=true`、`[diag] i2c … probe_3c=NoAck ok=true`、`[diag] dma in_sram=true copy_ok=true equal=true ndtr=0 en_off=true dma1_rejected=true cr=0x00025690 ok=true`新断言 `m7.clock_tree_hse_pll`：`src=HsePll sysclk=168000000 h=168000000 p1=42000000 p2=84000000 hserdy=true pllrdy=true sws_pll=true latency=5 cr=0x03037f83 pllcfgr=0x07405408 cfgr=0x0000940a acr=0x00000705 fallback_ok=true restored=true calib_total=672006 calib_avg=168001 nominal=168000 dev_permille=0 ok=true`；`tick_load max=4460 < budget=168000 overruns=0` | a499db9（+ 时钟源码提交） | 2026-12-20 19:00 | `docs/evidence/f405-release-selftest-41-clock-2026-12-20.log` |
| 实时性（DWT，168 MHz，空载，单次） | 节拍间隔 n=200：min 167938 / avg 167973 / max 167975 周期，spread **37 cy（220 ns）**；drift 1000 拍 **+1015 / +2945 / +1015 ppm**（HSE 8 MHz 晶振容差，相对 CPU 时钟）；`ipc_wake` avg 2270 cy（13.5 µs）；`yield_round_trip` avg 1888 cy（11.2 µs）；单次切换估计 avg 944 cy（5.6 µs） | a499db9 | 2026-12-20 19:01 | `docs/evidence/f405-realtime-168mhz-2026-12-20.log` |
| release 自测（HSI 16 MHz 基线，时钟改动前） | ✅ 40/40（历史） | adb1cda | 2026-12-20 18:47 | `docs/evidence/f405-release-selftest-40-2026-12-20.log` |
| 平台支持 | ✅ `platform-stm32f405`（`scripts/hw.sh --chip f405`，probe-rs 芯片名 `STM32F405RG`；Flash 1024 KiB / RAM 128 KiB / CCM 64 KiB） | — | 2026-12-20 | `src/platform/stm32f4.rs`、`src/platform/stm32f405.rs`、`link/stm32f405/memory.x` |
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
| debug 自测 / `--neg` / `--app` | `NOT VERIFIED` | — | — | H4–H11 推进时各跑一次 |
| 外设（GPIO 复用/NVIC/UART/SPI/I2C/DMA/IWDG/复位原因） | `NOT VERIFIED`（H4–H11 未实现） | — | — | 路线图 §8.5 |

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
| 故障诊断处理器 K14 / KI-034（Usage/Bus/HardFault → FAIL-FAST） | ✅ QEMU + F407 实机（H743 `NOT VERIFIED`） | `docs/evidence/f407-neg-usage-fault-2026-12-20.log` |
| 终止任意其它任务 + 空闲任务保护 KI-032 | ✅ QEMU + F407 实机 | `api.task_terminate_other`（ARM） |
| 每任务栈底护栏 K12（ARM） | ✅ QEMU + F407/H743 实机 | `m7.per_task_stack_guard`；KI-016 🟨（按任务显式开启） |
| MPU 内存属性修正 KI-033（TEX=Normal） | ✅ H743 + F407 实机 | H743 release 由 HardFault 停滞 → 37/37 |
| 非特权应用创建 API + 每任务数据区（K17，KI-001 切片） | 🟨 部分（整体保护域未完成） | `m7.unprivileged_app_api`；KI-001 仍 🟥 |
| 真实芯片端口 F407（RTT 控制台、DWT、链接布局） | ✅ | `docs/stm32f407-port-log.md` |
| 真实芯片端口 H743（release/debug 40/40、负向、实时性均已实机验证） | ✅ | `docs/hardware-validation.md` §3、`docs/evidence/h743-*-2026-12-20.log` |
| 架构解耦纯度检查（`src/kernel/` 无架构/平台符号） | ✅ | `./run.sh --check` |

## 9. 正在开发模块

| 模块 | 状态 | 说明 |
| --- | --- | --- |
| **阶段 1 · H10 IWDG** | 下一步（H1–H9 已完成实机验证；环回自收与 I2C write/read 待器件/接线） | 随后 H11 复位原因 |
| P1 / M9 时钟系统（F407 HSE 8 MHz → PLL → 168 MHz） | **设计已定，未开始实现** | 参数：PLLM=8、PLLN=336、PLLP=2、PLLQ=7；FLASH 5 WS；AHB 168 / APB1 42 / APB2 84 MHz；`realtime` DWT 实测验收 |
| P2 / M10 HAL 抽象层 + SPI / I2C / UART | **方案已定（选型 A），未开始实现** | `embedded-hal` 1.0 trait + F407 寄存器实现 + QEMU mock；不采用厂商 HAL crate；计划见路线图 M10 |

## 10. 已知阻塞问题（硬件/有效错误优先）

| 阻塞 | 影响 | 需要什么 | 参考 |
| --- | --- | --- | --- |
| ~~H743 待复测~~ → **已解除**（2026-12-20 17:08–17:09 实机完成 release/debug 40/40、负向、实时性） | — | — | `docs/hardware-validation.md` §3 |
| ~~当前板 F405 无平台支持~~ → **已解除**：`platform-stm32f405` 已加，release 实机 **40/40**（2026-12-20 18:47）。F407 已拆除 → M9/HAL 的 F407 实机验收暂缓 | 需确认 **F405 板载 HSE 频率**（PLL/UART 波特率依据；默认按 8 MHz 假设未启用）与精确型号丝印 | 用户确认后做 H1 时钟树（HSE→PLL→168 MHz） | 路线图 §8.5、`docs/hardware-validation.md` §3.5 |
| HAL 外设引脚/实例未确认 | SPI/I2C/UART 无法写死平台映射与实机自检 | 用户确认引脚/实例/回环方式 | STATUS 历史讨论、路线图 M10 |
| 无其他硬件相关有效错误 | — | — | KI-035 为 QEMU 偶发，**归档**不修 |

开放缺陷的权威登记（含非阻塞项）：[known-issues.md](docs/known-issues.md) §1。

## 11. 下一阶段目标（按路线图 §8.5 硬件基础设施阶段 1）

1. ~~H1 时钟树~~、~~H2 超时回退~~、~~H3 SysTick/DWT 校准~~、~~H4 GPIO 复用~~、~~H5 NVIC~~、~~H6 UART（配置/发送）~~、~~H7 SPI（发送通路）~~、~~H8 I2C（配置 + 无器件 NoAck 路径）~~、~~H9 DMA（内存到内存）~~ → ✅ **已完成并 F405 实机验证**（F405 release **46/46**，2026-12-20 22:39）。
2. **H10 IWDG**（LSI 起振、`KR=0xCCCC` 启动、`RLR`/`PR` 重载、`KR=0xAAAA` 喂狗、超时复位 → 复位原因可见 IWDGRSTF）→ **H11 复位原因**（`RCC_CSR` 各标志 + `RMVF` 清除；软复位/IWDG 复位实机验证）。每项 F405 实机一次；QEMU 只在共享代码改动时跑一次（用户指示）。
3. 可选补测（需外部器件/接线）：PA9–PA10 重新短接 → `hw.sh --uart-loopback` 恢复 `m7.uart_loopback`；PA7–PA6 短接 → `hw.sh --spi-loopback` 判 `m7.spi_loopback`；I2C 接从设备 → `write/read`；USART/SPI + DMA 外设方向。
4. 待接回：F407（M9 实机验收）、H743（`--app`、25 MHz HSE/PLL）暂缓。

## 12. 最近一次状态更新时间

- **2026-12-20 22:39 (Asia/Shanghai)**（第四十一轮：阶段 1 **H9 DMA** 完成——`src/platform/stm32f4/dma.rs`（DMA1/2 流配置、MEM2MEM 仅 DMA2）；F405 release **46/46**（`m7.dma_mem2mem`：8 字拷贝相等、NDTR=0、EN=0、DMA1 拒绝 MEM2MEM；缓冲在 SRAM——CCM 不可 DMA）。同时发现断电重插后 PA9–PA10 短接失效（`recv=0`）→ H6 断言拆为 `m7.uart_config`（始终）与 `m7.uart_loopback`（feature `uart-loopback-wired`，`hw.sh --uart-loopback`）。QEMU 仅编译检查。）。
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
