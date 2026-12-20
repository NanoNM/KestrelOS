# KestrelOS 当前状态（唯一当前状态入口）

> 维护规则：本页只放**当前**状态与后续任务大纲；历史数字与过程记录留在
> `docs/known-issues.md` §3、`docs/kernel-completion-plan.md`、各端口日志与 `docs/evidence/`（只追加不改写）。
> 每完成一项：更新本页对应行 + 在路线图 §8 追加一行。未经真实证据验证的能力写 `NOT VERIFIED`。
> 最近更新：2026-12-20（按外部技术分析报告调整任务大纲；只改文档，未执行任何任务）。

## 1. 定位（一句话）

实验 / 学习 / 研究级、面向单核 MCU 的 `no_std` 静态内存 RTOS 内核（Rust），目标演进为 STM32F407/H743
飞控底座；**不是**适航/量产级飞控，未完成外设驱动、Watchdog、WCET 与飞行验证前不得用于无系留实飞。

## 2. 当前测试基线（每条结果绑定：日期 / 构建 / 平台 / 命令 / 日志）

| 平台 | 构建 | 结果 | 日期 | 证据 |
| --- | --- | --- | --- | --- |
| STM32F407（Cortex-M4F，HSI 16 MHz） | release | **40/40** 通过 | 2026-12-20 | `docs/evidence/f407-release-selftest-40-2026-12-20.log` |
| STM32F407 | debug（`opt-level=1`） | **40/40** 通过；`tick_load max=5128 < 16000 overruns=0` | 2026-12-20 | `docs/evidence/f407-debug-selftest-40-2026-12-20.log` |
| STM32F407 | `--neg usage-fault` | 通过（`CFSR=0x00010000`；停机后 SWD 仍可读） | 2026-12-20 | `docs/evidence/f407-neg-usage-fault-2026-12-20.log` |
| STM32H743（Cortex-M7，HSI 64 MHz） | release | 37/37 通过（**当时**断言数；T38–T40 实机 `NOT VERIFIED`） | 2026-12-20 | `docs/evidence/h743-*.log`、`docs/stm32h743-port-log.md` §5.2 |
| STM32H743 | debug、`--neg usage-fault` | `NOT VERIFIED`（待换板复测；KI-031 仍 🟨） | — | — |
| QEMU `mps2-an386` | debug / release / 英文 | 40/40（仅功能证据，无周期计数器） | 2026-12-20 | `./run.sh --check --selftest` 等 |
| QEMU `virt`（RISC-V RV32IMAC） | debug / release | 32/32（第二 ISA 回归，不新增功能） | 2026-12-20 | `./run.sh --arch riscv --selftest` |
| QEMU ARM 负向 | 6 条（recursive / unlock-not-owner / mpu-guard / unpriv / stack-overflow / usage-fault）；RISC-V 2 条 | 通过 | 2026-12-20 | `./run.sh --check --neg <case>` |

- 测试纪律（2026-12-20 用户指示）：**每个自测项目跑一次即可**（改完相关代码跑一次对应回归，实机同样一次），不做重复连跑/压测。
- 工作约定：**系统为硬件设计**——只有可能影响硬件设备的错误才算「有效错误」并优先修复；**虚拟机偶发错误归档**（如 KI-035，仅记录不列为第一要务，实机/debug 也出现时再升级）。
- 测试数字出现分歧时以 `docs/evidence/` 原始日志 + 日期 + commit 为准；历史文档中的旧数字是历史值。

## 3. 后续任务大纲（按外部技术分析报告调整；**先不改内核功能，向飞控底座推进**）

原则：不再横向加架构/内核特性；以 **STM32F407/H743 实机为主线**，沿「时钟 → 驱动 → 输入输出 → 安全/时序证据 → 应用」推进；
RISC-V 只做共享内核回归（32/32），不加新功能。内核遗留项（KI-001 余项、KI-002 死锁检测/天花板、K15 再优化等）**降为按需**：
只有外设链路/飞控阶段真实需要时才做。

| 优先级 | 任务 | 内容与验收（实机证据为准） | 状态 |
| --- | --- | --- | --- |
| P0 | 保住硬件基线可信 | F407 40/40 release/debug + `--neg usage-fault` 证据已在库；H743 接回后 `./hw.sh --chip h743 --selftest`（期望 40/40）→ `--debug --selftest` → `--neg usage-fault`，结果写进端口日志（KI-031 可转 🟩）；SWD 异常按 `docs/stm32f407-port-log.md` §8 恢复，不误判为内核错误 | 进行中（H743 待换板） |
| P1 | M9 时钟系统（F407 HSE/PLL/Flash 等待周期） | 确认板载 HSE 晶振；配 168 MHz + `FLASH_ACR` 5 WS + 预取；`CORE_CLOCK_HZ=168_000_000`、1 kHz SysTick；用 DWT/SysTick 实测频率与抖动（不是外推），更新 `docs/realtime-measurements-f407.md`；H743 时钟校准同理后续补 | 未开始（下一步） |
| P2 | M10 最小外设驱动框架：SPI → DMA → IMU | 先 SPI 基础收发，再 DMA 完成通知/错误/超时；接入一款明确型号 IMU（需用户确认型号/接线）；驱动错误与 DMA 超时纳入测试 | 未开始 |
| P3 | M11 输入/输出链路：PWM → RC 输入 →（后续）DShot | PWM 定时器输出；RC 输入捕获或串行接收；DShot 等基础定时器+DMA 稳定后再做 | 未开始 |
| P4 | M12 实时性证据 + M13 安全 | 外部中断延迟、最长关中断、最长临界区、高负载最坏切换/唤醒延迟、栈水位、H743 实测；Watchdog、failsafe、参数存储、故障记录 | 未开始 |
| P5 | M14 飞控应用层 | 姿态估算、PID、控制分配、模式管理、遥测日志；先仿真/台架 → 无桨 → 受控系留 | 未开始 |
| — | 归档 / 按需 | KI-035（QEMU 偶发）归档不修；KI-001 保护域余项、KI-002/KI-004/KI-012/KI-013/KI-014、K15 再减负：仅当飞控链路需要时再做 | 归档/按需 |

## 4. 开放缺陷（权威登记见 `docs/known-issues.md`）

- 硬件相关有效错误：KI-031 🟨（H743 debug 待复测）、KI-008 🟨（H743 外设/时钟未做）；KI-001 🟥（保护域不完整，当前不阻断驱动路线）、KI-024 🟥（特权故障仍整机停机）等见登记册 §1。
- 归档（非有效错误 / 非第一要务）：KI-035 🗄（QEMU ARM release 偶发自测失败：tickless 临界区竞态、`task_cpu_time` 判据竞态、护栏读回未定；不影响硬件）。

## 5. 如何验证一次（不重复跑）

```bash
./run.sh --check --selftest        # ARM QEMU 40/40 + 内核纯度
./run.sh --release --selftest      # 可选：改动涉及时
./run.sh --arch riscv --selftest   # 共享内核改动后 32/32
./run.sh --check --neg <case>      # 违约路径（涉及锁/MPU/故障时）
./hw.sh --selftest --speed 1000 --timeout 25            # F407 release 实机（H743 加 --chip h743）
./hw.sh --debug --selftest --speed 1000 --timeout 25    # F407 debug 实机
```
