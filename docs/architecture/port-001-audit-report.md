# KestrelOS MCU 移植复杂度审查报告（ARCH-PORT-001 · Phase 1）

> 日期：2026-12-25 ｜ 任务书：ARCH-PORT-001（Phase 1 — Offline Architecture Audit）
> 分支：`refactor/architecture-m1` ｜ 审查时 HEAD：`23e688e`（只读审查，**本任务不修改任何代码**）
> 硬件条件：**当前没有连接开发板**（下载器待更换）→ 本报告不包含任何实机结论；所有能力状态只用
> 「源码实现 / 编译验证 / 静态检查 / QEMU ARM 自测（非实机）/ 未实机验证」表示。
> 配套交付物见 §11（10 份文档的落点）。

---

## 0. 结论摘要（先看这一节）

1. **内核与通用 Driver 已经是"跨 MCU 可复用"的**：`src/kernel/`（16 文件 6 030 行）与 `src/arch/`
   只依赖端口契约，不出现 `hal::`/`platform::` 具体芯片符号（`./run.sh --check` 的纯度检查通过）；
   DPS310 驱动只 `use crate::hal::{DelayNs, I2cOperation, I2cTarget}` 与
   `crate::drivers::device::{DeviceHealth, DeviceState}`（`drivers/official/dps310/mod.rs:60-61`），
   **不依赖任何 STM32 类型/寄存器**，换 MCU 只需新 MCU 的 HAL I2C 适配器实现
   `embedded_hal::i2c::I2c<Error = HalError>`，驱动零改动。
2. **移植成本的大头不在内核，也不在 Driver，而在"Platform 外设实现 + HAL 适配器"**：
   `src/platform/` 共 5 035 行，其中 STM32F4 family 占 3 530 行（`stm32f4.rs` 119 + 10 个外设/
   GPIO 模块）；`src/hal/stm32f4.rs` **单个文件 2 396 行**（占整个 HAL 5 217 行的 46%）。
   而 **STM32H743 只有 157 行的桩级平台**（`src/platform/stm32h743.rs`：`init` + `resolve`），
   没有任何 UART/I2C/SPI/DMA/Timer/EXTI/IWDG/时钟树模块，也**没有 HAL 适配器**
   （`src/hal/mod.rs:85-89` 把 `hal::stm32f4` 限定在 F405/F407）。→ 这是当前"新增不同系列 MCU"
   最大的、也是可预期的一块工作量（约 6.5k 行量级，见 §6）。
3. **同族 MCU（F4 family 内新增型号）的"便宜"是假的**：虽然外设实现可整份复用，但
   `platform-stm32f405` / `platform-stm32f407` / `platform-stm32h743` 这些 feature 判定**散落在
   13 个源文件**（`platform-stm32f405` 71 处、`platform-stm32f407` 57 处、`platform-stm32h743` 24 处），
   新增一个同族型号要逐处改 `any(feature = ...)` 列表。这是"移植摩擦"的第一来源（P-02）。
4. **Board 已经"集中描述"了一步（M3-1：`BOARD_PERIPHERALS` 单一事实源），但还没"集中配置"**：
   一块板的事实仍分布在 5 个文件（`pins.rs` / `peripherals.rs` / `mod.rs` / `config.rs` / `devices.rs`，
   共 606 行，`boards/kestrel_f405/`），且 `BoardConfig` 里的 `hse_hz`、`tick_hz`、`console_rtt`、
   `has_i2c_devices` **没有被任何平台代码读取**——时钟树实际由 `src/platform/stm32f4/clock.rs`
   的常量 `HSE_HZ = 8_000_000` 与 `src/platform/stm32f4.rs:66` 的 `TARGET_TICK_HZ` 决定（P-01）。
   换一块晶振不同的板，**要改的是 Platform 而不是 Board**，与目标"新增 Board 只描述板级差异"相反。
5. **Board 与 MCU family 仍是强绑定的**：`boards/kestrel_f405/mod.rs:58-62` 直接 `use
   crate::hal::stm32f4::{...}` 与 `crate::platform::stm32f4::{i2c, spi}`，`peripherals.rs:14`、
   `devices.rs:33` 引用 `platform::stm32f4::{i2c,spi,uart}::Instance`（P-10）。也就是说"新增 Board"
   目前隐含"这块 Board 只能挂在 F4 family 上"；H743 的 Board 必须另写一份（并先有 H743 的 HAL）。
6. **HAL 的"统一外设配置入口"只完成了一半**：`UartConfig`/`I2cConfig`/`TimerConfig` 是 MCU 无关的
   （`src/platform/config.rs`），但 `SpiConfig`/`DmaConfig` 仍是 `platform::stm32f4::spi::Config` /
   `dma::Config` 的**类型别名**且只对 F405/F407 存在（`src/platform/config.rs:155-161`）；
   SPI 配置用分频指数 `div_log2` 而不是目标频率（P-07/P-08）。→ 换 MCU 时 HAL 的 `config`
   不完整，且应用要知道 PCLK 才能配 SPI。
7. **Driver→HAL→Platform 的依赖链干净**（`Application → DPS310 Driver → HAL I2C → Platform I2C →
   Hardware`），DPS310 就是现成范例；`run.sh --check` 的跨 ISA 编译检查证明 drivers 在
   RISC-V + hal 目标上也能编译（不依赖 STM32/ARM 专属 API）。**把这条链路作为"新传感器只写
   Driver"的标准模板**即可，不需要新抽象层。

**一句话答案**：让"新增 MCU 只实现硬件差异、新增 Board 只描述板级差异、新增传感器只写 Driver"
的瓶颈是 ——（a）Platform feature 判定与 HAL 适配器按 family 复制（P-02/P-03/P-04）；
（b）Board 的时钟/外设事实没有真正喂给 Platform（P-01/P-10/P-12）；
（c）HAL 配置结构仍泄漏 family 类型（P-07/P-08）。这三类是 Phase 2 架构改造的第一优先级。

---

## 1. 审查范围、方法、限制

### 1.1 先核对当前分支与工作区（不依赖旧文档）

```
git rev-parse --abbrev-ref HEAD   → refactor/architecture-m1
git rev-parse HEAD                → 23e688e50d37a67a31b70fb5738cefae635292d0
git status --short                → 仅有本地未提交的 docs/evidence/results.jsonl（见 §1.4）
```

所有结论来自**当前工作树的源码**（`src/`、`boards/`、`drivers/`、`applications/`、`Cargo.toml`、
`scripts/`、`run.sh`），不引用旧文档的陈述作为依据；旧文档只用于对照（例如 `docs/architecture/`
已有审计会在文中注明）。

### 1.2 审查方法（离线）

1. 逐文件阅读 `src/platform/`、`src/hal/`、`boards/`、`drivers/`、`applications/`、`src/runtime.rs`、
   `src/lib.rs`、`Cargo.toml`、`run.sh`、`scripts/hw.sh`；
2. 用 `wc -l` / 逐文件统计量化"新增 MCU 需要写多少代码"（§6）；
3. 用 `cargo +stable check --no-default-features --features <组合>` 做**功能组合编译矩阵**（9 个合法
   组合 + 4 个必须被 `compile_error!` 拒绝的非法组合），见 `docs/architecture/port-001-offline-verification.md`
   与原始日志 `docs/evidence/port-001-offline-verification-2026-12-25.log`；
4. 运行 `./run.sh --check --selftest`（QEMU ARM，非实机）验证分层纯度检查与既有 66 条自测不回归；
5. 静态对照：`drivers/` 只依赖 HAL、`boards/` 无寄存器访问、`applications/` 不碰平台寄存器/裸引脚，
   由 `run.sh` 的纯度检查输出与手工 grep 交叉确认。

### 1.3 限制（如实）

- **没有实机**：`probe-rs list` 在本机返回 `No debug probes were found`；本报告不新增、不修改任何
  "实机通过"结论。F405 的既有实机证据（`eaef34a` 的 89/89 ×3 等）是**历史证据**，不代表当前 HEAD。
- 编译通过 ≠ 硬件可用：编译矩阵只能证明"feature 组合自洽、类型/依赖成立"，见
  `docs/architecture/m2-08-verification-system.md` 的 L0/L1/L2/L3 分级。
- 未运行 RISC-V QEMU 自测（不是本任务重点；按 2026-12-24 新规定，不改内核也不需要跑）。
- 本报告**不提出代码修改**；§8 的路线是"建议"，等负责人评审后再实施。

### 1.4 工作区里一处需要负责人决定的既有记录

`docs/evidence/results.jsonl` 有 9 条**本地未提交**记录（`hw.sh` 于 2026-12-25 生成、`log` 为
"(临时日志，未保存)"）：8 条 `h743 release selftest 66/66`、1 条 `f407 release selftest FAIL`
（commit `23e688e`）。它们**没有日志文件**，因此：(a) 不构成本报告的硬件证据；(b) 使
`./scripts/status.sh --check` 报「已记录的测试结果没有出现在 STATUS.md」。本任务**没有改动**这 9 条
记录（属于负责人本地数据），建议负责人二选一：补齐日志并补 `STATUS.md` 行，或在确认无保留价值后
删除。相关工具缺口见 P-21。

---

## 2. 代码基线（量化）

### 2.1 分层代码量（`wc -l`，当前工作树）

| 层 | 文件数 | 行数 | 说明 |
| --- | ---: | ---: | --- |
| `src/kernel/` | 16 | 6 030 | 调度/IPC/同步/定时器/syscall；**无 MCU 依赖** |
| `src/arch/` | 15 | 4 695 | ARMv7-M + RISC-V 两个 ISA 端口（`armv7m` 含 irq 分发器/MPU/FPU 上下文） |
| `src/platform/` | 19 | 5 035 | 其中 STM32F4 family **3 530**（`stm32f4.rs` 119 + `stm32f4/*.rs` 3 411） |
| `src/hal/` | 16 | 5 217 | 其中 `stm32f4.rs` **2 396**（46%），`mock.rs` 527，其余多为 trait/锁/所有权 |
| `boards/` | 8 | 811 | `kestrel_f405` 606（5 文件）+ `qemu_mock` 205 |
| `drivers/` | 10 | 1 838 | DPS310 6 文件 1 641 + `device.rs` 119 + `jedec_id.rs` 47 + 模块声明 31 |
| `applications/` | 3 | 465 | `mod.rs` 195 + `baro_logger.rs` 194 + 未挂载的 `example.rs` 73 |
| `src/selftest.rs` | 1 | 7 585 | 61 个 `check_*` 函数；平台专属断言与通用断言同文件、按 cfg 门控（P-17） |

### 2.2 构建结构

- **单 crate**（`Cargo.toml`，`[lib] name = "kestrel"`），无 Workspace；
- feature 单选：`platform-*` 5 个、`arch-*` 2 个、`board-*` 2 个、运行模式 `selftest`/`app`/`realtime`/
  `negative`/`iwdg-negative`、`hal`、`lang-*`；
- 合法性由 `src/lib.rs:50-74` 的 3 条 `compile_error!` + `src/platform/mod.rs:30-42` 的互斥矩阵 +
  `boards/kestrel_f405/mod.rs:41-46` 的依赖要求强制（已由编译矩阵验证，见 §1.2）；
- 链接脚本按平台在 `build.rs` 选择 `link/<platform>/memory.x`（`build.rs:20-33`）；
- 脚本映射：`scripts/hw.sh:106-121`（`--chip f405/f407/h743` → platform feature，F405/F407 追加
  `board-kestrel-f405`；H743 的 `--app` 被明确拒绝 `hw.sh:102-105`）；`run.sh:95-113`（QEMU ARM 默认
  features、RISC-V 显式 `--no-default-features`）。

### 2.3 测试现状（离线可验证的）

- **无 `#[test]` 单元测试**（全仓 grep 0 处）：本项目的"单元测试"由 QEMU ARM 自测套件承担
  （`src/selftest.rs`，66/66 @ 本次离线验证），mock 由 `src/hal/mock.rs` 提供（`MockI2c`、
  `MockSpiBus`、`MockPin` 等）；DPS310 的算法断言在 `m34d.*`（`src/selftest.rs` 的 `m34d` 段）。
- 实机证据**不在本次范围内**（无板）；见 §1.3。

---

## 3. 各层审查结论（任务书 §3 的六个问题）

> 详细问题（文件/类型/行为/影响/建议/风险）在 `docs/architecture/port-001-issue-priority.md`。
> 本节回答任务书 3.1–3.5 的"需要回答"。

### 3.1 Platform（3.1 六问）

| 问题 | 结论 |
| --- | --- |
| 哪些代码属于 MCU 特有实现？ | `src/platform/stm32f4/*.rs`（10 个：`clock`/`rcc`/`pinmux`/`gpio` 通用+`resolve`/`uart`/`i2c`/`spi`/`dma`/`timer`/`exti`/`iwdg`）+ `stm32f4.rs`（`init`/`resolve`/`FLASH_MPU_*`/`TARGET_TICK_HZ`/`CONSOLE`）与 `stm32h743.rs`（同形子集） |
| 哪些代码存在重复？ | ① 外设基址/位域常数按 family 各自写（**合理，不应强统一**）；② `resolve`/`PinMap` 结构在两个平台几乎相同（可抽表，P-20）；③ feature 判定重复（P-02）；④ `stm32f4/clock.rs` 的 HSE/PLL 常量与 Board 的 `hse_hz` 重复（P-01） |
| 哪些模块可以复用？ | 所有 **架构无关** 的部分：`src/platform/gpio.rs`（按 `PinMap` 地址操作的通用 GPIO 原语）、`src/platform/config.rs` 的纯描述类型（UART/I2C/Timer）、`src/platform/mod.rs` 的 `Pin/Port/PinMap` 与 `CONSOLE` 抽象、`src/platform/stm32f4/pinmux.rs` 的"合法性表"**模式**（数据不可复用） |
| 哪些模块必须独立实现？ | 时钟树（`clock`：HSE/PLL 位域、等待标志、超时回退）、`rcc`（外设门控/复位位）、`i2c`/`spi`/`uart`（寄存器与 FIFO/中断/DMA 语义）、`dma`（F4 流+通道 vs H7 DMAMUX）、`timer`（定时器实例/时钟）、`exti`（SYSCFG/EXTICR 布局）、`iwdg`（基址/寄存器布局不同）、`pinmux` 表与 AF 号、`resolve` 常量 |
| 新增 MCU 时需要新增多少代码？ | 同族型号：约 **0 行外设实现**，但要改 13 个文件的 feature 判定 + 可能改 `clock.rs` 常量（P-01/P-02）；不同系列（H743 级）：约 **6.5k 行**（`platform` 3.5k + HAL 适配器 2.4k + Board 0.6k，均按 F4 现有规模估算，见 §6） |
| 是否存在职责混乱或不必要的耦合？ | ① `src/console.rs` 用 platform feature 判断 RTT 后端，与 `platform::CONSOLE` 双重来源（P-18）；② `src/platform/config.rs` 把 `SpiConfig`/`DmaConfig` 别名到 family 类型（P-07）；③ Board 直接依赖 `platform::stm32f4::*::Instance`（P-10）；④ **没有发现** Platform 反向依赖 HAL/Board（纯度检查通过） |

**F4 与 H743 寄存器架构差异（不能强行统一）**：F4 GPIO 在 AHB1（`RCC_AHB1ENR` bit0..8，9 端口），
H743 GPIO 在 AHB4（`RCC_AHB4ENR` bit0..10，11 端口）；F4 DMA 是 DMA1/DMA2 流+通道（`0x4002_6000`/
`0x4002_6400`），H7 是 DMAMUX+请求线；F4 IWDG 在 `0x4000_3000`（`src/platform/stm32f4/iwdg.rs:22-25`），
H7 的 IWDG 基址不同；F4 EXTI 端口选择用 `SYSCFG_EXTICR`，H7 的 SYSCFG/EXTI 布局不同；F4 只有
TIM2..5（`src/platform/stm32f4/timer.rs:41-50`），H7 定时器集合与时钟树不同。→ **这些必须各自实现**，
共享的只能是"模块形状/接口/测试方法"。详见 `docs/architecture/port-001-platform-diff-f4-h743.md`。

### 3.2 HAL（3.2 八问）

| 问题 | 结论（证据） |
| --- | --- |
| API 是否跨 MCU 一致？ | **门面一致**：`hal/mod.rs` 的 `Gpio`/`SpiBus`/`I2c`/`Serial`/`Timer`/`DelayNs` trait 均为 `embedded-hal` 1.0 或自研统一形状（`src/hal/{serial,timer,dma,irq}.rs`）；**实现只有一份**：`hal::stm32f4`（仅 F405/F407，`hal/mod.rs:85-89`），H743 上 `hal` 能编译但没有可用句柄（P-03/P-04） |
| 是否泄漏 Platform 专用类型？ | **有**：`hal::config::SpiConfig` = `platform::stm32f4::spi::Config`、`DmaConfig` = `dma::Config`，且 `cfg` 限定 f405/f407（P-07）；`board::HalI2cBus` 等别名则只在 Board 层出现（应用侧不泄漏，`applications/` 纯度检查通过） |
| 外设初始化参数是否分散？ | **是**：以 USART1 为例，改波特率/帧格式涉及 `boards/kestrel_f405/peripherals.rs:71-91`（实例+引脚+默认 `UartConfig`）→ `boards/kestrel_f405/mod.rs:324-338`（`into_serial(cfg)`）→ `src/hal/stm32f4.rs:1138-1162`（`init_with`）→ `src/platform/stm32f4/uart.rs:172`（`init_cfg`）→ `src/platform/stm32f4/pinmux.rs:63-73`（AF 合法性）→ `src/platform/stm32f4/rcc.rs:49-84`（时钟门控）。**6 处、跨 3 层**（P-09/P-16） |
| 外设配置是否需要修改过多文件？ | 是；M3-1 已把"事实来源"收敛到 `BOARD_PERIPHERALS`（`docs/architecture/m3-1-peripheral-config.md`），但"改一个波特率"仍要理解 6 处（上条），且应用侧要用 `UartConfig` 表达默认值，否则取 `into_serial_default` |
| 外设资源生命周期是否明确？ | **是，且已验证**：`hal/pin.rs`（`PinClaim`/`PeripheralClaim` 位图）、`hal/reclaim.rs`（任务退出回收，32 槽）、`hal/lock.rs`（总线互斥）、`hal/slot.rs`（`SharedSlot`）、各句柄 `!Copy` + `Drop` + `close()`；边界（任务终止不跑 Drop）写在 `hal/reclaim.rs` 文档与 `docs/architecture/m1-2-ownership-design.md` |
| 错误处理和超时语义是否统一？ | `HalError`（7 变体，`hal/mod.rs:102-117`）统一映射到 `digital`/`spi`/`i2c`/`serial` 的 `ErrorKind`；但**等待语义两类**：`spin_limit` 自旋（`hal/block.rs:36` 默认 2 000 000；`Serial` 的 `with_spin_limit`）与内核 `Timeout` 阻塞（`SharedI2c::transaction_timeout`、`BusLock::acquire_timeout`），驱动层用 `DelayNs` 轮询（DPS310 `PollPolicy`）。→ 需要一张"语义表"（P-13） |
| 不支持的硬件能力如何表达？ | 用返回值表达：`HalError::Unsupported`（如 `Spi::transfer_dma` 仅 SPI1，`hal/stm32f4.rs:630-631`）、`HalError::Config`（非法分频/波特率）、`Combined` 无静默成功；**没有能力查询 API**（P-14） |
| 是否存在重复 Trait 或不必要的包装？ | 无明显重复 trait：GPIO/SPI/I2C/Delay 直接复用 `embedded-hal`；自研的只有 `serial::{Read,Write}`、`dma::MemCopy`、`irq::Controller`、`timer::Timer`、`clock::Clock`、`bus::RecoverableBus`、`i2c::I2cTarget`（每个都有"标准库缺失/本仓库语义"的理由）。`CsSpiDevice`/`SharedSpiBus`/`SharedI2c` 是所有权包装（M1.2），不属于"无意义包装"。**建议保持，不再加层** |

### 3.3 Board（3.3 八问）

| 问题 | 结论 |
| --- | --- |
| 引脚映射 | `boards/kestrel_f405/pins.rs`（39 行，纯 `Pin::new(Port::X, n)` 常量） |
| 外设实例选择 | `boards/kestrel_f405/peripherals.rs:71-91`（`BOARD_PERIPHERALS`：实例 + 引脚 + `default_cfg`） |
| 晶振与时钟配置 | `boards/kestrel_f405/config.rs:28-34` 有 `hse_hz = 8_000_000`、`tick_hz = 1_000`，**但没有任何平台代码读取它们**（grep 仅命中定义处）；实际生效的是 `platform::stm32f4::clock::HSE_HZ`（`clock.rs:27`）与 `TARGET_TICK_HZ`（`stm32f4.rs:66`）→ P-01 |
| 总线配置 | 同上（`I2cConfig::new(100_000)` / `SpiConfig::mode0(4)` / `UartConfig::new(115_200)` 在 `peripherals.rs`） |
| 板载设备登记 | `boards/kestrel_f405/devices.rs:74-82`：`DEVICES`（当前 1 条：`baro0`/`dps310`/I2C1/0x76/无 IRQ）；`DeviceLink` 引用 `platform::stm32f4::{i2c,spi}::Instance`（P-10） |
| 设备资源管理 | `mod.rs:117-213`：`Board::claim()` 全局唯一、`Board: !Copy`、`split()` → 6 个 `!Copy` 资源包装（`LedResource`/`ButtonResource`/`Spi1Resource`/`Usart1Resource`/`I2c1Resource`），消费式 `into_*` |
| Board 对 Platform 的依赖 | `mod.rs:58-63` 直接 `use crate::hal::stm32f4::*` 与 `crate::platform::...`；`_ = platform::stm32f4::{i2c,spi,uart}::Instance`（`peripherals.rs:14`、`devices.rs:33`）；`pinmux` 合法性由 Platform 在 `init` 时校验（Board 不重复） |
| Board 对 HAL 的暴露接口 | 类型别名 `HalLedOutput`/`HalButtonInput`/`HalI2cBus`/`HalDelay` + `HAL_DELAY` 常量（`mod.rs:100-111`）；应用只写这些别名 |
| 能否集中描述一块板？ | **部分**：事实源已收敛到 5 个文件；"改波特率/换引脚"仍要在 `peripherals.rs`、`pins.rs`（换引脚时）、`devices.rs`（改设备时）之间跳，且别名的"板级专职"代码 120 行样板（P-11）。**建议方案见 `docs/architecture/port-001-board-config-design.md`** |

### 3.4 Driver（3.4 六问）

| 问题 | 结论 |
| --- | --- |
| 是否直接访问寄存器？ | **否**：`drivers/official/dps310/*.rs` 只操作 `I2cTarget` 句柄（`read`/`write`/`transaction`）与 `DelayNs`；纯度检查 `run.sh`「drivers 只依赖 HAL」通过 |
| 是否直接依赖 STM32F4 或 H743？ | **否**：无 `stm32`/`platform::*`/`cortex_m` 符号（`run.sh --check` 的 `drivers/` 规则禁止 `platform::|stm32|qemu|0x400|0xE000|volatile|cortex_m` 与 `crate::board`）；本报告另做 grep 确认 |
| 是否依赖 Platform 专有类型？ | **否**：只依赖 `hal::{DelayNs, I2cOperation, I2cTarget}` 与 `drivers::device`（`dps310/mod.rs:60-61`）；`I2cTarget` 是 HAL 层 trait（`hal/i2c.rs:216-234`），由 `I2cDevice<'_,B>` blanket 实现，要求 `B: embedded_hal::i2c::I2c<SevenBitAddress, Error = HalError>` |
| 是否通过 HAL 获取硬件能力？ | **是**：`Dps310<D, DL>` 泛型 `D: I2cTarget`、`DL: DelayNs`（`dps310/mod.rs` 的 `impl` 约束）；地址来自调用方传入的 `I2cDevice`，驱动不写地址（`I2cTarget::addr7`） |
| 是否能在不同 MCU 上复用同一份驱动源码？ | **可以**：新 MCU 的 HAL I2C 适配器只要实现 `embedded_hal::i2c::I2c<Error = HalError>`（或提供 `I2cTarget` 实现），DPS310 零改动；`run.sh` 已把 drivers 放到 RISC-V + hal 目标编译（证明不存在 ARM/STM32 专属依赖） |
| 以 DPS310 为重点案例 | 见 `docs/architecture/port-001-driver-reuse-audit.md`（含依赖图、可复用性判据、与 H743 的关系、限制） |

### 3.5 Application（3.5 六问）

| 应用是否需要了解 | 结论（证据） |
| --- | --- |
| MCU 型号 | **不需要**：`applications/examples/baro_logger.rs` 只用 `board::{HalI2cBus, HAL_DELAY}` 别名；`applications/` 纯度检查禁止 `hal::stm32f4`/`hal::mock`/`platform::stm32` |
| 外设寄存器 | **不需要**（纯度检查禁止 `volatile`/`write_volatile`/`read_volatile`） |
| GPIO AF 映射 | **不需要**（AF 表在 `platform::stm32f4::pinmux`，只有 Platform 用它） |
| RCC 时钟使能 | **不需要**（`rcc::Peripheral::enable` 在 platform 驱动 `init` 内部） |
| 外设初始化细节 | **部分需要**：应用要显式 `SharedI2c::new(bus)` + `I2C_BUS.publish(...)`（`baro_logger.rs:71-82`），以及 `Dps310` 的 `Config`/`init()`（Q9：Board/Runtime 不自动初始化设备）；这是设计选择（`m3-4-driver-design.md` §6.3），可以接受 |
| Platform 专用类型 | **不需要**（同上，别名封装） |
| 其他 | **但** `applications/mod.rs:162-206` 的入口按 `#[cfg(feature = "board-kestrel-f405")]` 分支并解构 `BoardResources { i2c1, .. }` → 换板/换设备要改应用入口（P-15）；这不是"应用要懂 MCU"，而是"应用入口与板绑定" |

---

## 4. MCU 移植清单（任务书 §4.1）

> 依据：当前工作树源码。状态列的含义见 `docs/architecture/m2-08-verification-system.md`：
> **IMPL**=源码实现；**COMPILED**=本次离线编译验证；**STATIC**=静态/纯度检查；**QEMU**=QEMU ARM 自测（非实机）；
> **HW**=实机（本次不涉及）；**NOT-IMPL**=未实现。

| 项目 | 是否需要 MCU 专用实现 | 当前代码依据（文件:行） | 可复用部分 | 当前状态 |
| --- | --- | --- | --- | --- |
| 启动代码 | 是（复位/时钟/FPU/MPU/优先级/SysTick） | `src/platform/stm32f4.rs:146-178`（F4）、`src/platform/stm32h743.rs:122-149`（H743） | `src/arch/armv7m/*`（`init_tick_timer`/`mpu::init`/`init_interrupt_priorities`/`enable_cycle_counter`）；`src/runtime.rs` | F4: HW（历史）；H743: HW（历史 `f407/h743` 记录）；**本次无 HW** |
| 时钟树 | 是 | `src/platform/stm32f4/clock.rs`（367 行：HSE/PLL/超时回退/`TimerClocks`） | 只有"模式"（有界等待 + 回退 + `ClockInfo`）；H743 无 | F4: HW（历史）；H743: NOT-IMPL（仅 HSI 64 MHz 常量，`stm32h743.rs:35`） |
| GPIO | 部分（通用原语可复用；`resolve` 表是 MCU 事实） | `src/platform/gpio.rs`（299 行，通用，按 `PinMap` 地址）；`stm32f4.rs:97-132`、`stm32h743.rs:73-108`（`resolve`） | `platform/gpio.rs`（全部）；`PinMap` 结构 | IMPL + COMPILED |
| UART | 是 | `src/platform/stm32f4/uart.rs`（466 行） | `hal/serial.rs`（`User` trait/环缓冲）；`hal/stm32f4.rs` 的 `Serial` 包装模式 | F4: HW（历史）; H743: NOT-IMPL |
| I2C | 是 | `src/platform/stm32f4/i2c.rs`（571 行） | `hal/i2c.rs`（`SharedI2c`/`I2cDevice`/`I2cTarget`）；`hal/stm32f4.rs::I2c` | F4: HW（历史，数据相位曾 NOT VERIFIED）；H743: NOT-IMPL |
| SPI | 是 | `src/platform/stm32f4/spi.rs`（490 行） | `hal/spi.rs`（`CsSpiDevice`/`SharedSpiBus`/`SharedSpiDevice`）；`hal/stm32f4.rs::Spi` | F4: HW（历史，数据面 NOT VERIFIED）；H743: NOT-IMPL |
| DMA | 是 | `src/platform/stm32f4/dma.rs`（485 行：流/通道/标志） | `hal/dma.rs`（`StreamClaim`/`MemCopy`）；`hal/stm32f4.rs::DmaMem2Mem` | F4: HW（MEM2MEM）；H743: NOT-IMPL |
| Timer | 是 | `src/platform/stm32f4/timer.rs`（289 行：TIM2..5） | `hal/timer.rs`（`Timer` trait）；`hal/stm32f4.rs::HardwareTimer` | F4: HW（历史）；H743: NOT-IMPL |
| EXTI | 是 | `src/platform/stm32f4/exti.rs`（207 行：SYSCFG_EXTICR + IRQ 映射） | `hal/irq.rs`（`Claim`）；`hal/stm32f4.rs::ExtiInput` | F4: HW（仅 SWIER 软件触发，真实边沿 NOT VERIFIED）；H743: NOT-IMPL |
| 中断管理 | **否（共享）** | `src/arch/armv7m/irq.rs`（240 槽分发器 + `HANDLERS` 注册表） | 整个 `arch/armv7m`；`hal/irq.rs` | IMPL + QEMU + HW（历史）；H743 用同一份（`stm32h743.rs:133` 装 `in_isr`） |
| IWDG | 是 | `src/platform/stm32f4/iwdg.rs`（247 行，`0x4000_3000`） | `hal` 无权访问（平台内）；`iwdg_test.rs` 模式 | F4: HW（历史）；H743: NOT-IMPL |
| Kernel | **否（复用）** | `src/kernel/*`（6 030 行，16 文件） | 全部 | QEMU（66/66 本次）；HW（历史）；**不依赖 MCU** |
| HAL 公共接口 | **否（复用）** | `src/hal/{mod,i2c,spi,serial,dma,irq,pin,lock,slot,reclaim,block,clock,bus,timer}.rs`（~2 800 行，不含适配器） | 全部 | IMPL + QEMU（`hal.mock_traits`） |
| HAL 适配器 | **是（每个 family 一份）** | `src/hal/stm32f4.rs`（2 396 行，仅 f405/f407） | 无（但可照抄"形状"） | F4: HW（历史）；H743: **不存在** |
| Driver | **否（复用）** | `drivers/official/dps310/*`（1 641 行）、`drivers/device.rs`、`jedec_id.rs` | 全部（只依赖 HAL trait） | mock/QEMU（`m34d.*`）；F405 实机（历史 `eaef34a`） |
| Selftest 框架 | **是（部分平台断言）+ 复用主体** | `src/selftest.rs`（7 585 行，61 `check_*`）；F4 专属断言集中在 `#[cfg(...platform-stm32f405/407...)]` 块（约 50 处） | 通用断言（调度/IPC/同步/定时器/FPU/统计/护栏/故障/终止/mock HAL）；`m34d.*` mock 断言 | QEMU 66/66（本次）；实机 89/89（历史 `eaef34a`） |

**新增 MCU 时还必须改的"接线点"**（不属于上表的"外设实现"）：`Cargo.toml`（feature）、
`src/platform/mod.rs`（`current` + 互斥矩阵）、`src/lib.rs`（cfg 门）、`src/console.rs`（RTT 后端判断）、
`src/rtt.rs`、`src/hal/mod.rs`（适配器门）、`src/platform/config.rs`（`SpiConfig`/`DmaConfig` 别名门）、
`build.rs`（`memory.x`）、`link/<chip>/memory.x`、`scripts/hw.sh`（chip→feature/板）、
`src/selftest.rs`（断言门）。→ 这就是 P-02 的具体形状。

---

## 5. Board 移植清单（任务书 §4.2）

| 项 | 当前配置文件 | 涉及文件数 | 是否有重复配置 | 能否集中配置 | 建议改造方式 |
| --- | --- | ---: | --- | --- | --- |
| 时钟源和时钟参数（HSE/晶振） | `boards/kestrel_f405/config.rs:15-16`（`hse_hz`）**+** `src/platform/stm32f4/clock.rs:25-40`（实际生效的 `HSE_HZ`/PLL 常量） | 2（+ `main.rs` dev 常量） | **是（真实重复，且 Board 的那份不生效）** | 能：Board 声明 `ClockConfig`，Platform 读取（不在 Board 写寄存器） | 在 `BoardConfig` 增加 `clock: ClockConfig`；`platform::stm32f4::clock::init(profile)` 以参数接收（P-01） |
| GPIO 引脚 | `boards/kestrel_f405/pins.rs`（39 行，全部 `Pin` 常量） | 1 | 否（单一来源） | 能（已集中） | 保持；与 `peripherals.rs` 合并可选（减少跳转） |
| 外设实例 | `boards/kestrel_f405/peripherals.rs:71-91`（`BOARD_PERIPHERALS`） | 1 | 否 | 能（已集中） | 改成 `UartBus`/`I2cBus` 资源描述（含 `Pin` 组 + `cfg` + 逻辑名），去掉对 family `Instance` 枚举的直接引用（P-10） |
| 外设参数（默认波特率/SPI 模式/I2C 速率） | `peripherals.rs:76,84,90` | 1 | 否 | 能（已集中） | 同上；`SpiConfig` 改目标频率（P-08） |
| 板载设备 | `boards/kestrel_f405/devices.rs:74-82`（`DEVICES`） | 1 | 否 | 能（已集中） | 保持；`DeviceLink` 的 `instance` 改用逻辑总线名（P-10） |
| 设备注册 | 同 `DEVICES`（`driver` 名字符串由应用查找） | 1 | 否 | 能（已集中） | 保持；新增"启动器查找"约定（见 P-15） |
| 应用入口 | `applications/mod.rs:162-206`（按 `board-kestrel-f405` 分支启动 `baro_logger`） | 1 | 否 | 部分 | 改成"按 `board.devices()` 通用循环"或"每板一个 `applications` 配置"（P-15） |
| 资源包装 | `boards/kestrel_f405/mod.rs:236-355`（`LedResource`/`ButtonResource`/`Spi1Resource`/`Usart1Resource`/`I2c1Resource` 的 `into_*` 样板 ~120 行） | 1 | **结构重复（每块板复制）** | 部分（类型必须具体，但样板可宏化） | 引入 `resource!` 小宏或保留；评估见 P-11 |
| 构建/脚本接线 | `Cargo.toml`（`board-*` feature）、`scripts/hw.sh:119`（F405/F407 追加 `board-kestrel-f405`）、`src/selftest.rs:2424,2455,4503,6143`（Board 断言门） | 3 | 是（板名散落） | 部分 | 脚本按 `--board` 参数或 chip→board 表；selftest 用通用 `board::*` 探针（P-16/P-17） |

**新增一块同 MCU 的 Board 需要什么（当前）**：新建 `boards/<name>/`（5 文件：`mod.rs`/`config.rs`/
`pins.rs`/`peripherals.rs`/`devices.rs` ≈ 600 行，照 `kestrel_f405` 抄）+ `Cargo.toml` feature +
`scripts/hw.sh` 的 board 映射 + `applications/mod.rs` 的 cfg（若用默认入口）+ `selftest` 的板断言 cfg。
**理想**：只写 1 个 `board.toml`/Rust 常量表（引脚 + 外设 + 设备），`Board` 类型与包装由模板生成/复用。

---

## 6. 移植工作量估算（任务书 §4.3，全部按当前源码规模推算）

> 方法：以现有实现为基准取**行数**，不凭主观感受。估算只统计"新增/复制代码"，
> 不含测试与调试时间（调试时间取决于硬件可用性）。

| 场景 | 估算依据（当前源码） | 预计新增/改动 |
| --- | --- | --- |
| **新增同系列 MCU**（F4 寄存器模型，新型号/容量不同） | 外设实现整份复用（`stm32f4/*` = 3 411 行）；改动集中在 feature 判定（13 文件，`platform-stm32f405` 71 处 + `platform-stm32f407` 57 处）与链接脚本（`build.rs` + `link/<chip>/memory.x`）；若晶振/主频不同还要改 `clock.rs` 常量（P-01 未解决前必须改 platform） | **约 30–120 行**（feature 判定改写 + memory.x + cfg 门）+ 若改时钟则另加 `clock.rs` 常量与验证 |
| **新增不同系列 MCU**（H743 级：新寄存器架构） | 参考 F4 现状：`platform` 3 530 行（时钟 367 + RCC 163 + pinmux 126 + UART 466 + I2C 571 + SPI 490 + DMA 485 + Timer 289 + EXTI 207 + IWDG 247 + 核心 119）；`hal` 适配器 2 396 行；`Board` 606 行 → 合计 **约 6.5k 行**；其中 H743 现在只实现了 157 行（核心 init + GPIO 映射） | **约 6 000–6 500 行**（不含 selftest 断言与调试）+ selftest 平台断言 ~50 处 cfg |
| **新增同 MCU 的另一块 Board** | `boards/kestrel_f405` = 606 行（`mod.rs` 355 + `peripherals.rs` 91 + `devices.rs` 82 + `pins.rs` 39 + `config.rs` 34） | **约 600 行**（按现状）；若采用 §5 的集中配置设计，目标 **约 150–250 行** |
| **新增一种传感器 Driver** | DPS310 = 1 641 行（6 文件：`mod` 658、`config` 388、`regs` 182、`calc` 179、`calib` 118、`error` 116）+ `device.rs` 复用；其中相当一部分是寄存器表/校准数学（器件复杂度，不是框架成本） | **约 300–1 700 行**（取决于器件：简单 ID/寄存器器件 ≈ 100–300 行，如 `jedec_id.rs` 33 行；带校准/补偿的传感器 ≈ 1 000–1 700 行） |

**结论**：真正可复用的部分（kernel 6 030 + arch 4 695 + HAL 公共 2 800 + Driver 1 800 + selftest 通用部分）
已经把"新增传感器只写 Driver"变成现实；**剩余成本集中在 family 级 Platform/HAL 适配器与 Board 样板**。

---

## 7. 问题清单（摘要，详见 `docs/architecture/port-001-issue-priority.md`）

| 编号 | 问题 | 严重度 | 影响 |
| --- | --- | --- | --- |
| P-01 | Board 的时钟/节拍配置未被平台读取（`hse_hz`/`tick_hz`/`console_rtt`/`has_i2c_devices` 死字段），时钟由 platform 常量决定 | 高 | 换晶振/主频要改 Platform |
| P-02 | platform/board feature 判定散落 13 个文件 | 高 | 同族新增 MCU 需逐处改 cfg |
| P-03 | H743 只有桩级 platform（157 行），缺 8 类外设模块 | 高 | 不同系列 MCU ≈ 6.5k 行 |
| P-04 | H743 无 HAL 适配器（`hal::stm32f4` 仅 f405/f407） | 高 | H743 上 hal 编译通过但无句柄可用 |
| P-05 | H743 无 Board，`hw.sh --app` 被拒绝 | 中 | H743 无法跑应用；属事实，不是 bug（不虚构 Board） |
| P-06 | F4 与 H7 寄存器架构差异 | 约束（非缺陷） | 不能强行统一；只能共享模式 |
| P-07 | `SpiConfig`/`DmaConfig` 是 F4 类型别名且仅 f405/f407 存在 | 高 | HAL "统一配置入口"不完整 |
| P-08 | SPI 配置用 `div_log2` 而非目标频率 | 中 | 应用/Board 要知道 PCLK |
| P-09 | HAL 初始化入口双轨（`init` 与 `init_with` 并存） | 中 | 新用户不知道用哪个 |
| P-10 | Board 直接引用 `platform::stm32f4::*::Instance` 与 `hal::stm32f4::*` | 高 | Board 绑定 F4 family |
| P-11 | Board 资源包装 ~120 行样板每板复制 | 低 | 新板成本 |
| P-12 | `BoardConfig` 冗余/死字段 | 中 | 误导读者（以为配置生效） |
| P-13 | 阻塞/超时语义两类（spin_limit 自旋 vs kernel Timeout vs DelayNs） | 中 | 跨 MCU 语义一致性的隐患 |
| P-14 | 不支持能力只在返回值表达，无能力查询 | 低 | 文档负担 |
| P-15 | 应用入口按 Board feature 分支 | 中 | 换板要改应用入口 |
| P-16 | `scripts/hw.sh`/`run.sh` 硬编码芯片→feature/板 | 低 | 新 MCU 要改脚本 |
| P-17 | `selftest.rs` 7 585 行、平台断言与通用断言同文件 | 中 | 新 MCU 要逐处补 cfg/断言 |
| P-18 | `console.rs` 用 platform feature 判断 RTT（与 `platform::CONSOLE` 双重来源） | 低 | 新增 MCU 要改两处 |
| P-19 | 无 `#[test]` 单元测试；"单元测试"由 QEMU 自测承担 | 低（现状可接受） | 算法类逻辑只能在自测/模拟器里验证 |
| P-20 | `resolve()`/`PinMap` 在两个平台重复（可表驱动） | 低 | 可忽略的重复 |
| P-21 | `hw.sh` 无 `--log` 时仍记 `results.jsonl`（记 "(临时日志，未保存)"） | 中（证据完整性） | 会产生无日志的"通过"记录（见 §1.4） |

---

## 8. 建议的架构优化路线（等负责人评审，不在本阶段实施）

> 原则：**不新增抽象层数量**，只做三件事：把"family 常量/断言"收敛、把"Board 事实"真正喂给
> Platform、把"HAL 配置"改成 MCU 无关。每阶段可独立合并、可回归（QEMU ARM + 现有 F405 实机证据
> 不破坏；H743 实机等下载器恢复）。

| 阶段 | 内容（详见各设计文档） | 风险 | 依赖 |
| --- | --- | --- | --- |
| S1（低风险） | P-01/P-12：`BoardConfig` 增加 `ClockConfig` 并由 `platform::stm32f4::clock::init(profile)` 读取；删除死字段/文档校正；`console.rs` 改用 `platform::CONSOLE`（P-18） | 小：只改 fixture/常量传递，需 F405 实机回归一次 | 无 |
| S2（低风险） | P-02/P-17：加"family feature"（如 `platform-stm32f4` 家族门 + `chip-stm32f405/407` 子 feature）或集中 `cfg` 别名；把 `selftest` 的平台断言移入 `src/selftest/platform/` 模块；`scripts/hw.sh` 用 `--board` | 中：大量 cfg 改写，需编译矩阵全过 | S1 |
| S3（中风险） | P-07/P-08/P-09：`SpiConfig`/`DmaConfig` 改 MCU 无关（目标频率/模式/位序）+ platform 换算；统一 `Xxx::new(inst, pins, cfg)`（旧入口标 deprecated） | 中：改 HAL API，需同步 Board/应用/自测 | 无（可并行） |
| S4（中风险） | P-10/P-11/P-15/P-16：Board 资源描述去 family 化（逻辑总线名 + Board 提供 `into_*`）；Board 模板/宏；应用入口按 `board.devices()` 通用启动 | 中：改 Board API 与 `applications/`，需 F405 实机回归 | S3 |
| S5（高，等硬件） | P-03/P-04/P-05：实现 H743 platform 外设模块 + `hal::stm32h7` 适配器 + `boards/kestrel_h743`；先 `cargo check`，再有板后逐项实机验证（清单见 `port-001-hw-verification-checklist.md`） | 高：6.5k 行 + 实物依赖 | 下载器恢复 + 负责人确认 |
| 不做 | 不引入通用传感器框架、不复制驱动、不强行统一 F4/H7 寄存器实现、不加 trait object/动态分配 | — | — |

---

## 9. 验收标准对照（任务书 §9）

| # | 标准 | 本报告对应位置 |
| ---: | --- | --- |
| 1 | 明确新增 MCU 必须实现哪些硬件适配 | §4 表 + `port-001-platform-diff-f4-h743.md` |
| 2 | 明确哪些代码可以直接复用 | §3.1/§3.4、§4"可复用部分"列、`port-001-driver-reuse-audit.md` |
| 3 | 识别 HAL/Board/Platform 职责越界 | §3、P-01/P-07/P-10/P-12/P-18；`port-001-boundary-audit.md` |
| 4 | 指出外设配置分散的具体原因 | §3.2（6 处链路）、P-09/P-16 |
| 5 | 提出可落地的集中配置方案 | `port-001-board-config-design.md`、`port-001-hal-config-api-design.md` |
| 6 | 证明通用 Driver 的 MCU 解耦程度 | §3.4、`port-001-driver-reuse-audit.md`（依赖清单 + 纯度检查 + 跨 ISA 编译） |
| 7 | 不因追求抽象增加不必要复杂度 | §8 原则；§3.2"重复 Trait"结论；S1–S4 不加层 |
| 8 | 不破坏 F405/F407 现有架构与功能 | 本任务**未改任何代码**；离线验证见 `port-001-offline-verification.md` |
| 9 | 所有结论有真实源码依据 | 全文文件:行引用；§1.2 方法 |
| 10 | 无板时不出现实机通过虚假声明 | §1.3；全文只用 IMPL/COMPILED/STATIC/QEMU/HW（历史）标注 |

---

## 10. 未验证 / 限制（再次强调）

- 本报告是**离线静态审查 + 编译矩阵 + QEMU ARM 自测**，没有实机验证；`probe-rs list` 当前
  `No debug probes were found`。
- H743 任何"能力"都没有实机证据（历史 `h743` 记录见 `STATUS.md` §6，但当前 HEAD 无新增实机证据）。
- 编译通过仅代表 L0；QEMU 自测代表 L1（`docs/architecture/m2-08-verification-system.md` §2）。
- 9 条未提交的 `results.jsonl` 记录（§1.4）未经核实、无日志，不纳入本报告结论。

---

## 11. 交付物落点（任务书 §8 的 10 项）

| 任务书交付物 | 文件 |
| --- | --- |
| 1. 《KestrelOS MCU 移植复杂度审查报告》 | `docs/architecture/port-001-audit-report.md`（本文件） |
| 2. 《STM32F4 / STM32H743 Platform 差异分析》 | `docs/architecture/port-001-platform-diff-f4-h743.md` |
| 3. 《HAL / Board / Platform 职责边界审查》 | `docs/architecture/port-001-boundary-audit.md` |
| 4. 《MCU 移植标准模板设计》 | `docs/architecture/port-001-mcu-porting-template.md` |
| 5. 《Board 集中配置设计》 | `docs/architecture/port-001-board-config-design.md` |
| 6. 《HAL 外设配置入口优化设计》 | `docs/architecture/port-001-hal-config-api-design.md` |
| 7. 《Driver 跨 MCU 复用审查》 | `docs/architecture/port-001-driver-reuse-audit.md` |
| 8. 《移植复杂度问题与优化优先级清单》 | `docs/architecture/port-001-issue-priority.md` |
| 9. 《离线编译与静态验证记录》 | `docs/architecture/port-001-offline-verification.md` + 原始日志 `docs/evidence/port-001-offline-verification-2026-12-25.log` |
| 10. 《待下载器恢复后的实机验证清单》 | `docs/architecture/port-001-hw-verification-checklist.md` |

**Phase 1 到此暂停**：本阶段只提交审查报告与设计方案，**等待项目负责人评审**；不实施 HAL/Board/
Platform/Kernel 的任何修改。
