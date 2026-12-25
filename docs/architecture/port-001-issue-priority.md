# 移植复杂度问题与优化优先级清单（ARCH-PORT-001）

> 日期：2026-12-25 ｜ 基线：`23e688e` ｜ 用途：给负责人排期与裁决；**本阶段不实施**
> 字段口径：**严重度**（高/中/低）、**改造风险**（低/中/高）、**验证前置**（是否需要实机）

## 1. 汇总表（按优先级）

| 编号 | 一句话 | 严重度 | 改造风险 | 建议阶段 | 验证前置 |
| --- | --- | --- | --- | --- | --- |
| P-01 | Board 的时钟/节拍声明不生效，时钟由 platform 常量决定 | 高 | 中 | S1 | F405 实机一次（等下载器） |
| P-02 | platform/board feature 判定散落 13 个文件 | 高 | 中 | S2 | 编译矩阵全过（本任务已建） |
| P-03 | H743 平台缺 8 类外设实现（157 行桩） | 高 | 高 | S5 | H743 实机（等下载器） |
| P-04 | H743 无 HAL 适配器 | 高 | 高 | S5 | 同上 |
| P-07 | `SpiConfig`/`DmaConfig` 是 family 类型别名且只在 f405/f407 存在 | 高 | 中 | S3 | QEMU + 编译矩阵 |
| P-10 | Board 直接引用 family 类型（板与 MCU 绑定） | 高 | 中 | S4 | F405 实机一次 |
| P-05 | H743 无 Board、`--app` 被拒 | 中 | 中 | S5 | H743 实机 |
| P-08 | SPI 配置用分频指数而非目标频率 | 中 | 中 | S3 | QEMU + 编译矩阵 |
| P-09 | HAL 构造入口双轨（`init`/`init_with`） | 中 | 低 | S3 | 编译矩阵 |
| P-12 | `BoardConfig` 死字段（含 `has_i2c_devices`） | 中 | 低 | S1 | 编译矩阵 |
| P-13 | 等待/超时语义三类共存，无统一表 | 中 | 低 | S1（文档）/S3（整理） | 编译矩阵 |
| P-15 | 应用入口按 Board feature 分支 | 中 | 中 | S4 | QEMU app / F405 app |
| P-17 | `selftest.rs` 7 585 行、平台断言混在一起 | 中 | 中 | S2 | QEMU 自测 |
| P-21 | `hw.sh` 无日志也写 `results.jsonl`（证据完整性） | 中 | 低 | S1 | 无需硬件（脚本改） |
| P-06 | F4↔H7 寄存器差异（**约束，不是缺陷**） | 中（设计约束） | — | 不处理 | — |
| P-11 | Board 资源包装样板每板复制 | 低 | 低 | S4（可选） | QEMU + F405 |
| P-14 | 无能力查询 API | 低 | 低 | 可选 | — |
| P-16 | 脚本/断言硬编码 chip→feature/板 | 低 | 低 | S2 | 脚本自检 |
| P-18 | `console.rs` 与 `platform::CONSOLE` 双重来源 | 低 | 低 | S1 | 编译矩阵 |
| P-19 | 无 `#[test]` 单元测试 | 低（现状可接受） | 中 | 可选 | 需 host 可编译方案 |
| P-20 | `resolve`/`PinMap` 两平台重复 | 低 | 低 | 可选 | 编译矩阵 |

## 2. 逐条明细（文件 / 类型 / 行为 / 问题 / 影响 / 建议 / 风险）

### P-01 板级时钟声明不生效
- **文件**：`boards/kestrel_f405/config.rs:14-24`、`src/platform/stm32f4/clock.rs:25-40`、`src/platform/stm32f4.rs:66`
- **类型/函数**：`BoardConfig{tick_hz,hse_hz,console_rtt}`、`clock::HSE_HZ/SYSCLK_PLL_HZ`、`TARGET_TICK_HZ`
- **当前行为**：Board 声明 `hse_hz=8_000_000`、`tick_hz=1_000`；实际生效值来自 platform 常量。
  grep 证明 `hse_hz`/`console_rtt`/`tick_hz`（Board 侧）无消费者（`tick_hz` 只在 `apps/example.rs` 打印）。
- **问题**：板级事实与平台事实重复，且 Board 那份无效；文档误导。
- **影响**：换晶振/主频必须改 platform；两块同 family 但不同时钟的板无法共存。
- **建议**：`platform::config::ClockSpec{hse_hz, target_sysclk_hz, tick_hz}`；`runtime::boot` 读
  `crate::board::BOARD_CLOCK`（编译期常量，无需 `claim`）并传给 `platform::current::init(&spec)`；
  `platform` 内部按其计算 PLL 并在失败时回退（PLL 参数表可以按 `target_sysclk_hz` match，未知组合
  → 回退 + 记录错误码）。
- **风险**：中（改平台初始化签名；F405 实机必须回归一次；H7 尚无时钟树，不受影响）。

### P-02 feature 判定散落
- **文件（13）**：`src/lib.rs`、`src/platform/mod.rs`、`src/hal/mod.rs`、`src/platform/config.rs`、
  `src/console.rs`、`src/rtt.rs`、`src/selftest.rs`、`src/iwdg_test.rs`、`applications/mod.rs`、
  `boards/kestrel_f405/mod.rs`、`boards/qemu_mock/mod.rs`、`scripts/hw.sh`、`Cargo.toml`
- **计数**：`platform-stm32f405` 71 处、`platform-stm32f407` 57 处、`platform-stm32h743` 24 处、
  `board-kestrel-f405` 26 处（含脚本文档字符串）。
- **当前行为**：每个 cfg 点重复写 `any(feature = "platform-stm32f405", feature = "platform-stm32f407")`。
- **问题**：新增同族型号逐处改；漏一处 → 编译失败或断言不编译（静默少测）。
- **影响**：同族移植成本、出错概率。
- **建议**：引入 family 门（`platform-stm32f4` 家族 feature，`platform-stm32f405/f407` 作为 chip 子 feature），
  并把 `cfg` 判定集中到 1–2 个宏/常量（如 `cfg!(any_platform_stm32f4)` 的 `#[cfg]` 别名需要构建脚本
  支持；否则用 `cfg_if` 风格的单一模块集中 `#[cfg]`）。**不引入外部 crate**：可用 `build.rs` 生成
  `cfg` 别名或用"平台表 + `#[cfg]` 单点"组织。
- **风险**：中（大面积改动但机械；编译矩阵可完全覆盖）。

### P-03 H743 缺外设实现
- **文件**：`src/platform/stm32h743.rs`（157 行）
- **当前行为**：只有 `init`（钩子/FPU/MPU/优先级/DWT/SysTick）+ `resolve`（GPIO 映射）；无 clock/RCC/
  UART/I2C/SPI/DMA/Timer/EXTI/IWDG。
- **问题/影响**：H743 只能跑内核 + GPIO；任何外设能力都不可用（源码不存在）。
- **建议**：按 `port-001-platform-diff-f4-h743.md` §4 清单实现；每实现一项就登记能力状态
  （IMPL/COMPILED/NOT-HW-VERIFIED）。
- **风险**：高（新硬件、无板可测；H7 的 Cache/DMA 一致性需先做可行性验证）。

### P-04 H743 无 HAL 适配器
- **文件**：`src/hal/mod.rs:85-89`
- **当前行为**：`hal::stm32f4` 只在 f405/f407 编译；H743 上 `hal` 存在但无真实句柄。
- **影响**：H743 应用/驱动（含 DPS310）无法运行真实外设；只能 mock。
- **建议**：新增 `hal::stm32h7`（同形句柄，全部实现 `embedded-hal` trait + `HalError`），或把适配器
  改名 `hal::stm32` 按 family 分支（注意：改名会破坏现有 import，需一次性迁移）。
- **风险**：高（≈2.4k 行 + 无板）。

### P-05 H743 无 Board
- **文件**：`scripts/hw.sh:102-105`、`src/lib.rs:55-74`
- **当前行为**：H743 `--app` 被明确拒绝（正确做法：不虚构 Board）。
- **建议**：等 P-03/P-04 完成后新建 `boards/kestrel_h743`（按 `port-001-board-config-design.md`）。
- **风险**：中。

### P-07 HAL 配置结构泄漏 family 类型
- **文件**：`src/platform/config.rs:155-161`、`src/hal/mod.rs:84`
- **当前行为**：`SpiConfig = platform::stm32f4::spi::Config`、`DmaConfig = ...dma::Config`，且 `cfg` 限定 f405/f407。
- **影响**：H743/H7 下 `hal::config::SpiConfig` 不存在；应用无法用统一类型；SPI 配置需 family 知识。
- **建议**：见 `port-001-hal-config-api-design.md` §3.1。
- **风险**：中（改 HAL/Board/自测调用点）。

### P-08 SPI 配置用分频指数
- **文件**：`src/platform/stm32f4/spi.rs:120-177`、`hal/stm32f4.rs:545`
- **当前行为**：`Config::mode0(div_log2)`；SCK = PCLK2 / 2^div。
- **影响**：应用/Board 需要知道 PCLK；跨 MCU 语义不一致。
- **建议**：`SpiConfig.clock_hz`，platform 取最接近档；`Spi::clock_hz()` 回读校验。
- **风险**：中。

### P-09 构造入口双轨
- **文件**：`src/hal/stm32f4.rs:865/891`（I2C）、`1110/1138`（UART）、`545`（SPI 仅 cfg 版）
- **建议**：统一 `new(inst, pins, cfg)`；旧入口 `#[deprecated]` 保留一版。
- **风险**：低。

### P-10 Board 绑定 family 类型
- **文件**：`boards/kestrel_f405/mod.rs:58-63`、`peripherals.rs:14`、`devices.rs:33`
- **建议**：见 `port-001-board-config-design.md` §3.3（推荐方案 B：`family.rs` 一行别名）。
- **风险**：中（`BoardResources` 字段类型变化会影响 `applications/mod.rs`）。

### P-12 死字段
- **文件**：`boards/kestrel_f405/config.rs:22-24`（`has_i2c_devices` 无消费者）、`hse_hz`/`console_rtt`/`led_count`/`has_button` 部分只被
  `selftest.rs:2444-2445` 使用。
- **建议**：S1 与 P-01 一起处理：保留 `led_count`/`has_button`（自测用），删除 `has_i2c_devices`
  （用 `DEVICES.is_empty()` 表达），`console_rtt` 交给 `platform::CONSOLE`。
- **风险**：低。

### P-13 等待语义
- **文件**：`hal/block.rs:36`、`hal/stm32f4.rs:1096/1125/1154/1174`、`hal/i2c.rs:161`、`hal/lock.rs:98`
- **建议**：文档表 + 统一入口注释；**不**改语义（改语义风险高）。
- **风险**：低。

### P-15 应用入口按 Board feature 分支
- **文件**：`applications/mod.rs:162-206`
- **建议**：`board.devices()` 通用启动 + `static STARTERS: &[(&str, fn(...))]`（函数指针，无 trait object）。
- **风险**：中。

### P-17 selftest 结构
- **文件**：`src/selftest.rs`（7 585 行，61 个 `check_*`，~50 处平台/板 cfg）
- **建议**：拆 `src/selftest/{mod,core,hal_mock,platform_f4,platform_h7,board_f405}.rs`（纯搬移）。
- **风险**：中（搬移量大，需 QEMU 自测回归）。

### P-21 证据记录工具缺口
- **文件**：`scripts/hw.sh:363-377`
- **当前行为**：无 `--log` 时仍 `status.sh --record`，写 `log="(临时日志，未保存)"`。
- **影响**：产生不可追溯的"通过/失败"记录（本次工作区出现 9 条，见审查报告 §1.4）。
- **建议**：无日志时不记录（或自动写 `docs/evidence/` 默认文件名）；`status.sh --check` 对
  "(临时日志，未保存)" 直接报错。
- **风险**：低。

## 3. 排期建议（给负责人裁决）

| 批次 | 内容 | 工作量（估） | 是否需硬件 |
| --- | --- | ---: | --- |
| **S1**（文档+小修，低风险） | P-01 设计落地（ClockSpec 贯通）、P-12 死字段、P-18 控制台统一、P-13 语义表、P-21 记录缺口 | 1–2 天 | F405 实机回归一次（可后补） |
| **S2**（cfg 收敛） | P-02、P-17、P-16 | 2–4 天 | 编译矩阵 + QEMU |
| **S3**（HAL 配置统一） | P-07、P-08、P-09 | 2–3 天 | 编译矩阵 + QEMU + F405 一次 |
| **S4**（Board 去绑定 + 入口通用化） | P-10、P-11、P-15 | 2–3 天 | QEMU app + F405 app |
| **S5**（H743 落地） | P-03、P-04、P-05 | 2–3 周（≈6.5k 行 + 调试） | **必须**（等下载器） |
| 可选 | P-14、P-19、P-20 | 0.5–1 天 | 否 |

**裁决问题（需要负责人回答）**
1. S1 是否允许改 `platform::current::init` 签名（加 `&ClockSpec`）？——这是 P-01 的唯一实质改动点。
2. S2 是否接受"新增 family feature（`platform-stm32f4`）"？——若不允许新增 feature，则 cfg 收敛只能靠
   `build.rs` 生成 cfg 或保守保持现状。
3. S3 的 API 废弃策略：是否同意"旧 `init` 入口保留一版并标 deprecated"？
4. S5 是否现在就开始（无板情况下只能到 L0/L1）？还是等下载器恢复后先验证现有 H743 基线？
5. 是否需要为 `dps310::{calib,calc,config}` 增加 host 单元测试（需要 `cfg(test)`/独立 crate 方案，P-19）？

## 4. 不列入优化项（明确不做）

- 不合并 F4/H7 的寄存器实现（P-06 是约束）；
- 不引入通用传感器框架、无用 trait object、无动态分配；
- 不为了"目录一致"建空模块；
- 不改 `main` 分支、不合并、不重写内核；
- 不把 mock/QEMU 结果登记为硬件验证。
