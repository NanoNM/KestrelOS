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
| P1 | M9 时钟系统（F407 HSE/PLL/Flash 等待周期） | 板载晶振（2026-12-20 用户确认）：**8 MHz = HSE（主时钟源）**，**32.768 kHz = LSE（RTC 低速晶振，不用于系统时钟）**；F407 用 **8 MHz HSE → PLL → 168 MHz**（PLLM=8、PLLN=336、PLLP=2、PLLQ=7；AHB/1=168、APB1/4=42、APB2/2=84 MHz）+ `FLASH_ACR` 5 WS + 预取；配 168 MHz + `FLASH_ACR` 5 WS + 预取；`CORE_CLOCK_HZ=168_000_000`、1 kHz SysTick；用 DWT/SysTick 实测频率与抖动（不是外推），更新 `docs/realtime-measurements-f407.md`；H743 时钟校准同理后续补（H743 的 HSE 晶振频率待单独确认）。LSE/RTC：M9 首切片不启用，若 M13 参数存储/时间戳需要 RTC 再单独立项（LSE 32.768 kHz、`RCC_BDCR`） | 未开始（下一步） |
| P2 | M10：**HAL 抽象层（选型 A 已定案）+ SPI / I2C / UART 三者实现**（§6） | `src/hal/` 门面（embedded-hal 1.0 trait）+ F407 寄存器实现 + QEMU mock；阻塞 + 中断/DMA 路径；同一份代码 QEMU 自测断言 + F407 实机一次；**飞控相关（PWM/RC/IMU 业务）本轮先不实现** | 未开始（**下一步**） |
| P3 | M11 输入/输出链路：PWM → RC → DShot | **暂缓**（用户 2026-12-20：飞控相关先不实现）；等 HAL + SPI/I2C/UART + 时钟稳定后再启动；届时 PWM 用 `pwm::SetDutyCycle`、RC 用 `serial`/`InputPin` | 暂缓 |
| P4 | M12 实时性证据 + M13 安全 | 外部中断延迟、最长关中断、最长临界区、高负载最坏切换/唤醒延迟、栈水位、H743 实测；Watchdog、failsafe、参数存储、故障记录 | 未开始 |
| P5 | M14 飞控应用层 | **暂缓**（飞控相关先不实现）；HAL/时钟/实时性证据就绪后再做姿态估算、PID、控制分配、模式管理、遥测 | 暂缓 |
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

## 6. HAL 抽象层：方案（2026-12-20 用户**已定案选型 A**；尚未实现）

目标：让外设驱动（SPI/DMA/IMU/PWM/RC）写一次、在 F407/H743 复用、在 QEMU 用 mock 跑通逻辑；用户代码只依赖 trait，不碰寄存器。

**分层（不破坏现有边界）**

```text
user/ 应用代码            ── 只用 HAL trait（Pin/SpiBus/I2c/Delay/Dma…）
src/drivers/*             ── 芯片无关驱动（如 IMU），泛型 over HAL trait
src/hal/  （新）          ── trait 门面 + 错误类型 + mock；**不得出现芯片名/寄存器地址**
src/platform/stm32f407|h743 ── HAL trait 的寄存器级实现（复用现有 platform::gpio/resolve 思路）
src/platform/qemu_*       ── HAL 的仿真实现 / 空实现（QEMU 无 SPI，用 mock 设备）
src/kernel/、src/arch/    ── 保持不变：内核不依赖 HAL，`run.sh --check` 纯度检查扩展到 src/hal/
```

- **选型（用户 2026-12-20 定案：A）**：
  - **A. `embedded-hal` 1.0 trait 作为接口词汇 + 自研平台实现**（**已定案采用**）：只加一个 `embedded-hal = "1.0"` 依赖（`no_std`、零成本 trait），实现 `digital::OutputPin/InputPin`、`spi::SpiBus/SpiDevice`、`i2c::I2c`、`delay::DelayNs`、`pwm::SetDutyCycle`；好处是可直接复用生态里的 IMU 驱动 crate，且不引入厂商 HAL 的启动/中断/所有权模型。DMA 无对应 trait → 自定义 `hal::Dma` trait。
  - B. 厂商 HAL crate（**不采用**）（`stm32f4xx-hal` 等）：寄存器与时钟/RCC 代劳，但依赖树大、管脚类型系统与平台层重复、与现有 `cortex-m-rt` 启动/向量表/RTT 控制台可能冲突，且 F407 与 H743 是两套 API；只建议**可选**用 `stm32f4xx-pac`/`stm32h7xx-pac` 换寄存器定义，不整体接管。
  - C. 纯自研 trait（**不单独采用**，只作为 A 的内部实现细节）：零依赖、贴合现状，但失去生态驱动兼容。可作为 A 的内部实现细节，不必二选一。
- **外设范围（用户 2026-12-20 指示）**：**SPI、I2C、UART 都要实现**（三者都进 HAL 门面 + F407 实机实现 + QEMU mock）；**飞控相关（PWM/DShot/RC 输入/DShot/IMU 业务、PID/姿态解算等）本轮先不实现**——先只做"可用的通用外设 HAL"，等 HAL + 时钟稳定后再回去接飞控（M11/M14 暂缓，P3/P5 降后）。
  - 具体 trait 清单：`digital::{InputPin, OutputPin}`、`spi::{SpiBus<u8>, SpiDevice<u8>}`、`i2c::I2c<SevenBitAddress>`、`serial::{Read<u8>, Write<u8>}`（UART）、`delay::DelayNs`；`ErrorType/ErrorKind` 用 `embedded-hal` 1.0 定义；DMA 与中断注册走自定义 `hal::{Dma, Irq}` trait（`embedded-hal` 无对应）。
  - F407 实机映射：SPI1/SPI2（PA5/PA6/PA7、PB13/PB14/PB15 示例，片选走 `OutputPin`）、I2C1/I2C2（PB6/PB7、PB10/PB11）、USART1/USART2（PA9/PA10、PA2/PA3）——引脚以板子实际接线为准，用户确认后写死到平台 `resolve` 映射。
  - QEMU：无这些外设 → 提供 mock 实现（SPI/I2C/UART 各一个回环或脚本化假设备），让**同一份驱动代码**在 QEMU 自测里有断言、在 F407 上实机跑一次。
- **边界**：HAL 实现属特权代码（驱动任务/内核态）；**不经 HAL 直接向非特权任务暴露外设**（KI-001 保护域未完整）。异步/中断由 `hal` 自己的阻塞 trait + 平台中断注册抽象承担，不引入 async 执行器。
- **落地顺序（每步一次对应回归，不重复连跑）**：
  1. 加 `embedded-hal` 依赖 + `src/hal/mod.rs` 门面与 `run.sh --check` 对 `src/hal/` 的纯度检查；
  2. GPIO 适配：`platform::gpio` 实现 `OutputPin/InputPin`（旧 API 保留）；`DelayNs` 用 DWT/SysTick；
  3. 时钟（M9 的 RCC/PLL/Flash WS）作为平台内部实现，HAL 只暴露频率查询；
  4. F407 `SpiBus<u8>` 阻塞实现 + HAL mock 设备（QEMU selftest 跑驱动逻辑）+ 实机环回/WHO_AM_I 一次；
  5. DMA 自定义 trait + SPI+DMA，再接 IMU 驱动（`src/drivers/`，泛型 over `SpiDevice`）；
  6. H743 复用同一 trait 实现；PWM/RC 走 `SetDutyCycle`/`InputPin`。
- **验收**：同一份驱动代码在 QEMU mock（自测断言）+ F407 实机（一次，日志入 `docs/evidence/`）通过；`src/hal/` 无芯片名（纯度检查）；`src/kernel/` 不引用 HAL。
