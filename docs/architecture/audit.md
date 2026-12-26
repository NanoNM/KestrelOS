# KestrelOS 1.0 仓库与架构审计（P0）

> 执行分支：`release/1.0-completion`（由 `main@0d454f2` 切出；`main` 本地比 `origin/main` 领先 20 个提交，
> 尚未 push）。审计日期：2026-12-26。
> 口径：**只记录仓库里能核对到的事实**；状态词见 `docs/architecture/support-matrix.md` 表头。
> 本文件不做"清理式删除"——只修事实错误与确认无消费者的死配置。

## 1. 仓库状态（审计时）

| 项 | 值 | 核对方式 |
| --- | --- | --- |
| 当前分支 | `release/1.0-completion`（新切出） | `git rev-parse --abbrev-ref HEAD` |
| HEAD | `0d454f2`（`docs: 刷新 F4 编译日志…`） | `git log --oneline -1` |
| 远端 | `origin = https://github.com/NanoNM/KestrelOS.git` | `git remote -v` |
| `origin/main` | 落后本地 `main` 20 个提交（`0 20`） | `git rev-list --left-right --count origin/main...HEAD` |
| 工作树 | 干净（P0 开始时） | `git status --short` |
| 普通分支 | `main`、`refactor/architecture-m1`（本地）；`origin/main`、`origin/refactor/architecture-m1` | `git branch -a` |
| 工具链 | cargo/rustc `1.99.1`；目标 `thumbv7em-none-eabihf`、`riscv32imac-unknown-none-elf` | 历史编译日志（`docs/evidence/compile-logs/`） |
| 跟踪文件 | 423 个 | `git ls-files` |
| 版本 | `0.1.0`，无 git tag | `Cargo.toml` |

### 1.1 审计时确认的**事实错误**（本次已修）

| 位置 | 错误陈述 | 实际 | 处置 |
| --- | --- | --- | --- |
| `STATUS.md`（整份） | 分支写 `refactor/architecture-m1`、AUTOGEN 区块 HEAD 写 `c444d3a`、§1 称 `main` "未推送、未合并（远端 main 仍为 `adeda0a69aef…`）"、称"当前接入的板子是 STM32F407" | 这些在 `main` 上 20 个提交的演化后都已过期；当前分支是 `release/1.0-completion`，HEAD 见上表；无探针接入（`probe-rs list` 为空，2026-12-26 复核） | **重写 `STATUS.md`** 为 1.0 口径（见 §6） |
| `Cargo.toml` feature | 仍定义 `storage-selftest-nor = ["storage-nor"]` 并附"默认不启用"注释 | 全仓库无任何 `cfg(feature = "storage-selftest-nor")`，`docs/execution-status.md` 也记"开关已删除" | **删除该 feature 与注释**（死配置） |
| `Cargo.toml` 注释 | `storage-nor` 注释写"纯 Rust no_std 实现（`littlecore-littlefs-core`）" | 实际依赖是 `littlefs-rust-core 0.1`（`littlecore-…` 是已拒绝的候选，见 `docs/dependency-selection.md`） | 注释改为 `littlefs-rust-core` |

### 1.2 历史文档（**不改写**）

`docs/known-issues.md`、`docs/*-port-log.md`、`docs/hardware-validation.md`、`docs/evidence/**`、
`docs/logs/**` 是历史记录，按项目规则（`STATUS.md` 特别规定 2/3）**不改写**；其中的旧状态由
`STATUS.md` 与 `docs/execution-status.md` 指向最新口径。

## 2. 代码清单（按层）

行数来自对跟踪源码的统计（不含 `target/`、`C:\...\C测试外设`，后者是用户外部目录，本仓库不碰）。

| 层 | 目录 | 文件数 | 行数 | 内容摘要 |
| --- | --- | --- | --- | --- |
| Kernel | `src/kernel/` | 16 | 6014 | 任务/调度/IPC/时间/内存/事件/等待/port 等（详见 `kernel-feature-matrix.md`） |
| Arch | `src/arch/` | 15 | 4680 | `armv7m`（NVIC/SCB/MPU/irq/上下文）与 `riscv32` 端口 |
| Platform | `src/platform/` | 30 | 9914 | `stm32f4`（clock/rcc/pinmux/gpio/uart/spi/i2c/dma/exti/timer/iwdg）、`stm32h743`（clock/rcc/pinmux/gpio/i2c/uart/spi/timer/exti/iwdg/dma）、两个 QEMU 平台、`config.rs`/`gpio.rs` 通用层 |
| HAL | `src/hal/` | 39 | 7026 | 门面 trait 与实现：`stm32f4`（12 文件）、`stm32h743`（9 文件）、`mock.rs`、`serial.rs`/`spi.rs`/`i2c.rs`/`timer.rs`/`clock.rs`/`dma.rs`/`irq.rs`/`pin.rs`/`ownership.rs`/`reclaim.rs`/`block.rs`/`lock.rs`/`slot.rs`/`bus.rs`/`delay.rs`/`mod.rs` |
| Storage | `src/storage/` | 9 | 4486 | `mod`/`block`/`ram`/`nor`/`littlefs`/`sd`/`nand`/`params`/`vfs`（详见 `storage-design.md`） |
| Drivers | `drivers/` | 15 | 2755 | `official/{jedec_id, bmp388, dps310}`；`bmp388` 为用户自写，保留原样 |
| Boards | `boards/` | 13 | 1150 | `kestrel_f405`、`XHH743`、`qemu_mock` |
| Applications | `applications/` | 5 | 782 | 示例应用 `baro_logger`、`xhh7app`（`xhh7app` 为用户自写）；`slot.rs` 设备交接槽 |
| 顶层 | `src/*.rs` | 12 | 12295 | `lib.rs`、`runtime.rs`、`tasks.rs`、`console.rs`、`rtt.rs`、`demo.rs`、`selftest.rs`（最大）、`selftest_storage.rs`、`negative.rs`、`realtime.rs`、`iwdg_test.rs`、`critical.rs` |
| 独立应用 | `examples/standalone-app/` | 3（+lock） | — | 独立 Cargo 应用，验证公开 API 边界 |

`src/bin/{arm,riscv}.rs` 是固件入口（`[[bin]]`），不是孤儿模块。

## 3. Cargo feature 与依赖审计

### 3.1 feature 清单（`Cargo.toml`）

| 类别 | feature | 消费者（`cfg(feature=…)` 计数） | 结论 |
| --- | --- | --- | --- |
| 架构 | `arch-armv7m`（50）、`arch-riscv32`（9） | 两端口 | 有效 |
| 平台 | `platform-qemu-mps2-an386`（2）、`platform-qemu-virt-riscv32`（2）、`platform-stm32f4`（3）、`platform-stm32f405`（4）、`platform-stm32f407`（2）、`platform-stm32h743`（2） | 各平台 | 有效 |
| 门面 | `hal`（12） | HAL + 平台适配 | 有效 |
| 板 | `board-kestrel-f405`（5）、`board-xh-h743`（6）、`board-qemu-mock` | 各板 | 有效（`board-qemu-mock` 通过 `not(...)` 组合判定） |
| 运行模式 | `selftest`（1）、`app`（1）、`iwdg-negative`（1）、`realtime`（1）、`negative`（3） | 各入口 | 有效 |
| 负向测试 | `neg-mpu-guard`（5）、`neg-stack-overflow`（5）、`neg-unpriv`（4）、`neg-usage-fault`（4）、`neg-recursive`/`neg-unlock-not-owner`（经 `src/negative.rs` 使用） | 负向固件 | 有效 |
| 语言 | `lang-en`（2）、`lang-zh`（默认） | 文本语言 | 有效 |
| 回路自测 | `spi-loopback-wired`（1）、`uart-loopback-wired`（2） | 可选短路板级条件 | 有效（仍是可选开关，不是死配置） |
| 存储 | `storage`（3）、`storage-nor`（16）、`storage-sdcard`（16）、`storage-nand`（6）、`storage-params`（4）、`storage-all` | `src/storage/` + `src/selftest_storage.rs` | 有效 |
| 组件适配 | `cs-impl`（1） | `src/critical.rs` | 有效 |
| **死配置** | `storage-selftest-nor` | **0** | **本次删除** |

### 3.2 依赖清单

| crate | 版本 | 可选性 | 被谁用 |
| --- | --- | --- | --- |
| `cortex-m` / `cortex-m-rt`（`device`） | 0.7.7 / 0.7.5 | `arch-armv7m` | 启动、SCB、向量表 |
| `embedded-hal` | 1.0.0 | `hal` | GPIO/SPI/I2C/Delay/PWM 等标准 trait |
| `embedded-io` | 0.7 | `hal` | 串口 `Read/Write/ReadReady/WriteReady` |
| `critical-section` | 1.2（`restore-state-u32`） | `cs-impl` | 第三方 crate 临界区落到内核原语 |
| `embedded-storage` | 0.3 | `storage` | NOR/块设备 trait |
| `heapless` | 0.9 | `storage` | VFS 路径/名字 |
| `littlefs-rust-core` | 0.1 | `storage-nor` | LittleFS v2 |
| `embedded-sdmmc` | 0.10 | `storage-sdcard` | SD SPI 协议 + FAT32 |
| `postcard` / `serde`（derive） | 1.1 / 1 | `storage-params` | 无堆序列化 |
| （**无**）`alloc`、`std`、C 编译器产物 | — | — | 全仓库 `no_std`，无 `alloc` |

许可证与评估记录：`docs/dependency-selection.md`（本轮 P3 会追加 `bbqueue`/`defmt`/`bitflags`/`static_cell`/`embedded-io-async` 的复核结论）。

## 4. 架构分层与边界检查

| 约束 | 结果 | 核对方式 |
| --- | --- | --- |
| `kernel/` + `arch/` 不引用 HAL/平台/板 | 通过 | `grep`（历史 `m1`/`m3` 审计与本轮抽检一致） |
| `platform/` 不引用 `board`/`hal` | 通过（H743 新模块 grep = 0；F4 由 `./run.sh --check` 纯度门禁覆盖） | grep |
| `hal/` 不引用 `board` | 通过（H743 `hal/stm32h743/**` grep = 0） | grep |
| `drivers/` 不引用寄存器/平台 | 通过（`drivers/official/**` 只用 `embedded-hal`/`embedded-io` 与自有类型） | grep + 独立 Cargo 应用（`examples/standalone-app`） |
| `boards/` 不写寄存器 | 通过（只导出引脚/实例/常量） | 代码审阅 |
| `storage/` 不引用平台/寄存器 | 通过（存储只依赖 trait 与 `hal::DelayNs`/`SpiDevice`） | grep |

## 5. 重复实现 / 占位 / 待定项

### 5.1 确认的重复（保留，说明理由）

| 重复点 | 说明 | 处置 |
| --- | --- | --- |
| `hal/stm32f4/*` 与 `hal/stm32h743/*` 同名文件（`gpio.rs`、`spi.rs`、`timer.rs`、`serial.rs`、`ownership.rs`…） | 两个 STM32 系列的寄存器差异大（F4 的 `SR/DR` vs H7 的 `ISR/TDR`；F4 `CHSEL` vs H7 DMAMUX；H7 EXTI 在 D3 且偏移不同），共享的是 `hal` 门面 trait 与通用结构（`hal::pin`/`hal::reclaim`/`hal::serial::IoState`） | 保留；由 `platform` 吸收差异，HAL 层只在"通用状态机/注册表/错误类型"共享 |
| 两套文档矩阵：`f4-h7-support-matrix.md` 与新增 `support-matrix.md` | 前者聚焦"F4/H7 逐外设 + 缺口"，后者是 1.0 的统一索引（Kernel/Platform/HAL/Board/Driver/Applications/Storage） | 新增 `support-matrix.md` 作入口，指向明细；旧文档保留为明细 |
| `kernel-feature-matrix.md`（K1–K12）与 `docs/kernel-completion-plan.md` | 后者是计划，前者是矩阵 | 计划文档保留作历史；矩阵作为当前口径 |
| `docs/execution-status.md`、`docs/context-checkpoint.md`、`KestrelOS_handover.md` | 三份交接/进度类文档并存，内容有重叠 | 本轮不合并（历史交接记录有价值）；`execution-status.md` 作为最近一次进度快照继续维护，`STATUS.md` 为 SSOT |
| `docs/architecture.md` 与 `docs/architecture/*` | 前者是总览，后者是分主题 | 保留（总览改为入口说明即可，不删内容） |

### 5.2 占位 / 未实现（如实记录）

| 位置 | 内容 | 状态 |
| --- | --- | --- |
| `src/storage/nand.rs` | ECC 为 Hamming SEC-DED（非 BCH-8/12）；BCH 接口位置是 `Ecc` trait，未实现 | PARTIAL（文档已写明） |
| `src/hal/bus.rs` | SPI 总线级恢复 `RecoverableBus` 在 F4 侧为 NOT IMPLEMENTED（只有标志清理） | NOT IMPLEMENTED（文档写明） |
| `src/platform/stm32h743/clock.rs` | `VOS0`（400 MHz）注释：需 SYSCFG_PWRCR.ODEN，未实现/未验证 | NOT IMPLEMENTED / NOT VERIFIED |
| `drivers/official/bmp388/{calibration.rs,regs.rs}` | 两处 `todo!` 注释（用户自写驱动） | 保留原样，不改 |
| `src/*.rs` 主文件 | 未见空函数体占位（`fn …(&self) {}` 启发式扫描 = 0 命中） | — |
| 模块孤儿检查 | 165 个 `.rs` 中仅 `src/bin/{arm,riscv}.rs` 与 `examples/standalone-app/target/**` 构建产物未被 `mod` 引用 | 无孤儿源码模块 |

### 5.3 失效/陈旧接口

- `docs/execution-status.md` 与 `Cargo.toml` 之间关于 `storage-selftest-nor` 的冲突：**已修**（删 feature）。
- `hal/serial.rs` 自建 `Read/Write/Error` 已于 Task 3 删除；剩 `SerialPort`/`IoState`/`RingBuffer`/`SerialFault`
  是中断机制，不是重复 I/O trait（用户 2026-12-26 明确"保持现状"）。
- `STATUS.md` 的旧分支/旧 commit/旧测试数字：**已在 §6 重写**。

## 6. `STATUS.md` 更新要点

- 顶部 AUTOGEN 区块**不再手写伪自动生成内容**：改为明确标注"人工维护，最近一次更新 2026-12-26；
  机器记录在 `docs/evidence/results.jsonl`"，并写清当前分支 `release/1.0-completion`、HEAD `0d454f2`。
- §1 分支/远端改为 1.0 状态（本地 `main` 领先 `origin/main` 20 提交，`release/1.0-completion` 由 `main` 切出；推送后由 `git ls-remote` 校验）。
- 硬件验证结果只保留**有日志的证据**（H743 release selftest 71/71 @`dba9255`、F405 89/89 @`eaef34a`、
  QEMU ARM 67/67 @`416e79f`、QEMU RISC-V 35/35…）；其它一律 `NOT VERIFIED`。
- 新增 §"1.0 收尾进度"表（P0–P6 状态）。

## 7. 审计结论

1. 仓库在 `main@0d454f2` 的基础上是**干净、可编译**的（15 组组合日志 `rc=0`，见 `docs/compile-matrix.md`）。
2. 唯一需要立刻修的**事实错误**是 `STATUS.md` 过期、`Cargo.toml` 的死 feature 与旧注释——本阶段已修。
3. 真正剩余的**功能缺口**（不属于"文档错误"）集中在：
   - **PWM / ADC / RTC**：F4 与 H7 都未实现（HAL trait 需新增）。
   - **H7 的串口/SPI 中断与 DMA 路径**、H7 定时器 NVIC（`fires()` 为轮询语义）、H7 IWDG/DMA 自测。
   - **Kernel 侧**的完整性逐项定级见 P1 报告（历史 `m3-kernel-audit.md` 已列过差距，本轮复核）。
4. 没有发现"用空函数/伪造结果"的占位实现；`todo!` 只出现在用户自写驱动注释里。
5. 代码分层纯度门禁保持通过（见 §4）。

## 8. 结论后要做的事（进入 P1 起）

- P1：对 K1–K12 与全部 KI 逐项复核 → 写 `docs/architecture/kernel-1.0-report.md`（COMPLETE/PARTIAL/DEFERRED/NOT_REQUIRED）。
- P2：补 F4/H7 的 **PWM / ADC / RTC**（Platform + HAL）与 H7 的定时器/串口中断（量力而行，未做项如实标），
  更新 `support-matrix.md` 与 `f4-h7-support-matrix.md`。
- P3：组件清单按任务书 §五 补 `bbqueue`/`defmt`/`bitflags`/`static_cell`/`embedded-io-async` 复核，
  写 `docs/architecture/embedded-io-report.md`。
- P4：补 `docs/architecture/vfs-usage.md`（VFS 使用文档），核对 storage 文档与新任务书要求逐条对应。
- P6：全目标 **release** 构建 + 警告汇总 → `docs/evidence/compile-logs/`，更新 `compile-matrix.md`。
