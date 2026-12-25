# ARCH-PORT-001 Phase 1 交付整合（口述稿 / 一页读懂）

> 日期：2026-12-25 ｜ 审查基线：`refactor/architecture-m1` @ `23e688e` ｜ 类型：**只读审查 + 设计提案**（未改代码，无实机）
> 用途：把 10 份交付物合成一份"从头讲到尾"的稿子。每一节末尾给出细节文档名；细节以各自文档为准。
> 当前条件：**没有连接开发板**（`probe-rs list` → `No debug probes were found`）。全文没有一句"实机通过"。

---

## 0. 一页结论

1. 内核、架构端口、通用 Driver **已经是跨 MCU 可复用的**：DPS310 只依赖 HAL 的 I2C/Delay trait，
   换 MCU 只要新 MCU 的 HAL I2C 适配器，驱动零改动。
2. 移植成本的大头不在内核/驱动，而在 **Platform 外设实现 + HAL 适配器**：
   F4 family 的 Platform 3 530 行、HAL 适配器单个文件 2 396 行；而 **H743 只有 157 行的桩平台**，
   没有外设实现、没有 HAL 适配器、没有 Board。
3. 同族 MCU 的"便宜"是假象：platform 的 feature 判定散落在 **13 个文件**，新增一个同族型号要逐处改。
4. Board 已经做到"单一外设事实源"，但**没做到"配置生效"**：Board 里写的 `hse_hz`、`tick_hz`、
   `console_rtt`、`has_i2c_devices` 根本没人读；真正的时钟来自 Platform 常量。
5. HAL 的"统一配置入口"只完成了一半：UART/I2C/Timer 配置是 MCU 无关的，但 **SPI/DMA 配置仍是 F4 类型别名**，
   SPI 还要写"分频指数"而不是频率。
6. 结论：阻碍"新增 MCU 只写硬件差异、新增 Board 只写板级差异、新增传感器只写 Driver"的，
   就是三件事——**板级事实没喂给平台**（P-01/P-12）、**feature 判定与外设适配器按 family 复制**（P-02/P-03/P-04/P-10）、
   **HAL 配置仍泄漏 family 类型**（P-07/P-08）。**不需要新抽象层**，只需要把这三处收敛。

---

## 1. 怎么审查的（前提）

- 先核对工作区：分支 `refactor/architecture-m1`，HEAD `23e688e`，不引用旧文档当依据，只读当前源码；
- 逐文件读 `src/platform/`、`src/hal/`、`boards/`、`drivers/`、`applications/`、`src/runtime.rs`、`src/lib.rs`、
  `Cargo.toml`、`run.sh`、`scripts/hw.sh`；用 `wc -l` 量化工作量；
- 离线验证：9 个合法 feature 组合编译、4 个非法组合拒绝、纯度检查 + QEMU ARM 自测（非实机）；
- 没有板：不跑 `hw.sh`，不写任何实机结论。细节：`port-001-offline-verification.md`。

---

## 2. 现状数字（源码事实）

| 层 | 文件 | 行数 | 备注 |
| --- | ---: | ---: | --- |
| kernel | 16 | 6 030 | 无 MCU 依赖 |
| arch（ARMv7-M + RISC-V） | 15 | 4 695 | 端口契约 |
| platform | 19 | 5 035 | F4 family 3 530（核心 119 + 10 模块 3 411）；H743 **157** |
| hal | 16 | 5 217 | `stm32f4.rs` 2 396（46%）；mock 527 |
| boards | 8 | 811 | `kestrel_f405` 606（5 文件）；`qemu_mock` 205 |
| drivers | 10 | 1 838 | DPS310 6 文件 1 641；`device.rs` 119 |
| applications | 3 | 465 | `mod.rs` 195；`baro_logger.rs` 194 |
| selftest.rs | 1 | 7 585 | 61 个 `check_*`，平台断言与通用断言同文件 |

F4 平台模块：clock 367、rcc 163、pinmux 126、uart 466、i2c 571、spi 490、dma 485、timer 289、exti 207、iwdg 247。
H743 平台：只有 `stm32h743.rs`（init + GPIO 映射 + 常量），**以上一个都没有**。
细节：`port-001-audit-report.md` §2；`port-001-platform-diff-f4-h743.md`。

---

## 3. 五个关键判断

**判断一：板级时钟没有生效（P-01）。**
Board 写了 8 MHz 晶振和 1 kHz 节拍，但真正决定时钟的是 `src/platform/stm32f4/clock.rs` 里的
`HSE_HZ = 8_000_000` 和 `src/platform/stm32f4.rs` 里的 `TARGET_TICK_HZ`；Board 那几行没人读。
后果：换一块晶振不同的板，你要改的是 Platform。这与"新增 Board 只写板级差异"直接冲突。

**判断二：同族移植要改 13 个文件（P-02）。**
`platform-stm32f405` 出现 71 次、`f407` 57 次、`h743` 24 次，分布在 Cargo.toml、lib.rs、
platform/mod.rs、hal/mod.rs、console.rs、rtt.rs、platform/config.rs、selftest.rs、iwdg_test.rs、
applications/mod.rs、两个板文件、hw.sh。加一个同族型号，每一处 `any(feature = ...)` 都要补。

**判断三：异族 MCU 是"从零写外设"（P-03/P-04）。**
H743 现在只有 157 行的初始化 + GPIO 映射；没有时钟树、RCC、UART、I2C、SPI、DMA、Timer、EXTI、IWDG；
HAL 适配器 `hal::stm32f4` 也只对 F405/F407 编译。按 F4 的实现规模推算，补齐一个异族 MCU 大约 6.5k 行
（platform 3.5k + HAL 适配器 2.4k + Board 0.6k）。这是最大的、也是可预期的一块工作。

**判断四：HAL 配置入口还漏着 family 类型（P-07/P-08）。**
`hal::config` 里，`UartConfig`、`I2cConfig`、`TimerConfig` 是 MCU 无关的；但 `SpiConfig`/`DmaConfig`
其实是 `platform::stm32f4::spi::Config`/`dma::Config` 的别名，还只在 f405/f407 存在。
另外 SPI 配置要写 `div_log2`（分频指数），应用想配"10 MHz"还得自己知道 PCLK。

**判断五：Board 与 MCU family 绑死（P-10）。**
Board 直接引用 `platform::stm32f4::{i2c,spi,uart}::Instance` 和 `hal::stm32f4::*` 句柄类型。
好处是类型安全、没有抽象；代价是 H743 的 Board 必须另写一份（而且要先有 H743 的 HAL）。

**好消息**：DPS310 驱动只 `use crate::hal::{DelayNs, I2cOperation, I2cTarget}` 和 `drivers::device`，
纯度检查和跨 ISA 编译都通过；换 MCU 只要实现 `embedded_hal::i2c::I2c<Error = HalError>` 的句柄，
驱动一行不改。也就是说"新增传感器只写 Driver"已经是现实。

---

## 4. 分层审查要点

| 层 | 做得好的 | 要改的 |
| --- | --- | --- |
| Platform | 寄存器细节都在平台内；GPIO 通用原语与 `Pin`/`PinMap` 是 MCU 无关的；启动顺序已成契约 | 时钟事实应从 Board 来（P-01）；feature 判定收敛（P-02）；H743 补外设（P-03） |
| HAL | `HalError` 7 变体统一映射；所有权/回收/总线锁/共享槽完整 | 配置结构去 family 化（P-07/P-08）；入口双轨（`init`/`init_with`，P-09）；等待语义出一张表（P-13） |
| Board | 引脚/外设/设备三张表集中；`BOARD_PERIPHERALS` 单一事实源；`Board::claim`/`split` 所有权干净 | 时钟声明要真生效（P-01）；死字段（P-12）；别直接引 family 类型（P-10）；包装样板可收敛（P-11） |
| Driver | 零 MCU 依赖；错误语义清晰；校准/补偿独立模块 | 无硬阻塞（H743 需要先有 HAL 句柄，P-04） |
| Application | 不碰寄存器/引脚/AF/RCC；只用 Board 别名 | 应用入口按 board feature 分支（P-15）；新板/新器件要改入口 |

细节：`port-001-boundary-audit.md`（P-01..P-21 逐条带文件/类型/行为/影响/建议/风险）、`port-001-driver-reuse-audit.md`。

---

## 5. 移植清单与工作量（源码依据，不拍脑袋）

**新增同系列 MCU**：外设实现可整份复用，改动集中在 13 处 feature 判定 + `link/<chip>/memory.x`
+ `build.rs` 一行；约 **30–120 行**改动；若晶振/主频不同，还要改 `clock.rs` 常量（P-01 未解决前）。

**新增不同系列 MCU**（H743 级）：约 **6 000–6 500 行**（platform 3.5k + HAL 适配器 2.4k + Board 0.6k），
再加 selftest 的平台断言门（约 50 处 cfg）。H743 当前只有 157 行（≈0% 外设能力）。

**新增同 MCU 的另一块 Board**：现状约 **600 行**（5 文件）；按本方案的集中配置可降到 **150–250 行**。

**新增一种传感器 Driver**：简单器件（如 `jedec_id.rs` 47 行）约 100–300 行；带校准/补偿的（DPS310）
约 1 000–1 700 行，其中大头是器件寄存器表与校准数学，不是框架成本。

细节：`port-001-audit-report.md` §4/§5/§6。

---

## 6. 四套设计提案（都不加抽象层）

**6.1 MCU 移植标准模板**（`port-001-mcu-porting-template.md`）
- 分三层文件：`platform/<family>.rs`（family 核心：启动/时钟/映射）、`platform/<family>/<外设>.rs`
  （每个实际支持的外设一份，**不支持的不要建空文件**）、`platform/<chip>.rs`（≤20 行芯片薄壳）；
- HAL 一个 family 一个适配器 `hal/<family>.rs`，句柄形状照 F4（`GpioOutput`/`GpioInput`/`Spi`/`I2c`/
  `Serial`/`DwtDelay`/`DmaMem2Mem`/`IrqLine`/`ExtiInput`/`HardwareTimer`/`<Family>Clock`），
  全部实现 `embedded-hal` trait + `HalError`、`!Copy`、构造即占用、`Drop` 释放、`close()` 关闭；
- 初始化顺序固定：钩子 → `install_in_isr` → 时钟（失败可回退、可读回）→ 节拍频率 → FPU/MPU →
  中断优先级 → DWT → SysTick（reload 用运行期频率）；
- 明确禁止：照抄 F4 寄存器代码改地址（F4 的 `CCR/TRISE`、`div_log2`、DMA 流+通道模型在 H7 不适用）；
  为了跨 family 复用而在 platform 内部加 trait 抽象。

**6.2 Board 集中配置**（`port-001-board-config-design.md`）
- 一块板集中到一个 `board.rs`：`NAME`、`CLOCK`（hse/target_sysclk/tick）、`PINS`（逻辑名 → 引脚）、
  `BUSES`（逻辑总线名 → 实例 + 引脚 + 默认配置）、`DEVICES`（连接事实）五张常量表；
- 引脚/总线用逻辑名互相引用，改引脚只改一行；
- 资源包装保留（所有权 + 类型安全不能丢），但 `into_*` 样板可由共享函数/小宏收敛（~120 行 → ~20 行）；
- 去 family 绑定：推荐"每板一个 `family.rs`（≤10 行）"放 `hal::<family>` 别名与实例常量，`board.rs` 不直接写 family 路径；
- 时钟如何生效：Board 暴露编译期常量 `BOARD_CLOCK`，`runtime::boot` 读它传给 `platform::init(&ClockSpec)`，
  **不改动"平台先初始化、再 Board::claim"的顺序**；
- 应用入口：按 `board.devices()` 通用循环 + 函数指针启动表，不再 `#[cfg(feature = "board-...")]` 分支。

**6.3 HAL 外设配置入口优化**（`port-001-hal-config-api-design.md`）
- `SpiConfig` 改为 MCU 无关：`clock_hz`（目标频率，platform 取最近分频并回读 `clock_hz()` 校验）、
  `mode`、`bit_order`、`data_bits`、`loopback`；`DmaConfig` 同理去 family 化；
- 构造入口统一为 `Xxx::new(inst, pins, cfg)`；旧 `init(...)` 保留一版并标 `deprecated`（不破坏现有调用）；
- 等待语义成表：寄存器轮询 = 有界自旋；共享总线取锁 = 可阻塞 + 超时；设备就绪 = `DelayNs` 轮询；
  ISR 禁止阻塞。**不**给每个句柄加超时字段（跨 MCU 语义会漂移）；
- 能力可选用静态表表达（`Unsupported` 返回值已经能表达，故列为低优先级）。

**6.4 Driver 跨 MCU 复用**（`port-001-driver-reuse-audit.md`）
- 判据六条：无 MCU 符号、无 `volatile`/裸指针、不依赖 kernel、不引用 board、配置/校准/补偿独立成模块、
  错误只表达器件/总线语义；
- DPS310 六条全满足；换 MCU 复用条件是 P-04（新 MCU 要有 HAL I2C 句柄）；
- 不引入"通用传感器框架"、不复制驱动源码。

---

## 7. 问题清单与建议排期

| 阶段 | 内容 | 风险 | 需要硬件 |
| --- | --- | --- | --- |
| S1 | P-01 时钟声明贯通、P-12 死字段、P-18 控制台统一、P-13 语义表、P-21 记录缺口 | 低 | F405 回归一次（可后补） |
| S2 | P-02 cfg 收敛、P-17 selftest 拆模块、P-16 脚本映射 | 中 | 编译矩阵 + QEMU |
| S3 | P-07/P-08/P-09 HAL 配置统一与入口统一 | 中 | 编译矩阵 + QEMU + F405 一次 |
| S4 | P-10 Board 去绑定、P-11 样板收敛、P-15 应用入口通用化 | 中 | QEMU app + F405 app |
| S5 | P-03/P-04/P-05 H743 平台 + HAL + Board | 高 | **必须**（等下载器） |
| 可选 | P-14 能力查询、P-19 host 单元测试、P-20 PinMap 表驱动 | 低 | 否 |

完整明细（P-01..P-21，含文件/类型/行为/影响/建议/风险）：`port-001-issue-priority.md`。

---

## 8. 离线验证做了什么

- 9 个合法 feature 组合 `cargo +stable check` 全通过：F405 selftest / app / iwdg-negative、F407 selftest、
  H743 selftest / realtime、QEMU ARM selftest、RISC-V selftest / app（RISC-V 仅编译，按 2026-12-24 新规定不跑回归）；
- 4 个非法组合被 `compile_error!` 按预期拒绝：硬件平台 + mock 板、平台互斥、app 无 Board、双 Board 同时；
- `./run.sh --check --selftest`（QEMU ARM）：分层纯度 4 项 OK + 66/66（L1 仿真，不是实机）；
- 原始输出：`docs/evidence/port-001-offline-verification-2026-12-25.log`。
- 未做：任何实机测试（无板）；`cargo test`（仓库本来 0 个 `#[test]`）。
- 一处**非本轮产生**的本地脏数据：9 条未提交、无日志的 `results.jsonl`（8×h743 66/66 + 1×f407 FAIL，
  `hw.sh` 2026-12-25 生成）——我没有改动、没当证据，已登记为 P-21。

---

## 9. 未验证与风险

- H743 的一切都未实机验证（当前无板，也无外设实现）；
- QEMU ARM 66/66 是仿真，和 F405 的 89/89 历史实机证据不可互相替代；
- H7 的 Cache/DMA 一致性、DTCM 不接 DMA 的约束未验证（实施前要先做可行性验证）；
- 本轮不能确认 F405/F407 的实机回归（S1–S4 一旦实施必须补一次）。

---

## 10. 需要负责人拍板的 5 个问题

1. S1 是否允许改 `platform::current::init` 签名（加 `&ClockSpec`）？——解决 P-01 的唯一实质改动点。
2. S2 是否接受新增 family feature（`platform-stm32f4` 家族 + chip 子 feature）来收敛 cfg？
3. S3 的 API 废弃策略：旧 `init(...)` 是否保留一版并标 `deprecated`？
4. S5（H743，约 6.5k 行）现在开始（无板只能到 L0/L1），还是等下载器恢复先验证基线？
5. 是否要为 `dps310::{calib,calc,config}` 增加 host 单元测试（需要 `cfg(test)`/小 crate 方案）？

---

## 11. 10 份交付物索引

| # | 文件 |
| ---: | --- |
| 1 | `port-001-audit-report.md`（主报告） |
| 2 | `port-001-platform-diff-f4-h743.md` |
| 3 | `port-001-boundary-audit.md` |
| 4 | `port-001-mcu-porting-template.md` |
| 5 | `port-001-board-config-design.md` |
| 6 | `port-001-hal-config-api-design.md` |
| 7 | `port-001-driver-reuse-audit.md` |
| 8 | `port-001-issue-priority.md` |
| 9 | `port-001-offline-verification.md` + `docs/evidence/port-001-offline-verification-2026-12-25.log` |
| 10 | `port-001-hw-verification-checklist.md` |

**Phase 1 到此暂停**：只提交审查与设计方案，等负责人评审后再决定是否实施 S1–S5。
