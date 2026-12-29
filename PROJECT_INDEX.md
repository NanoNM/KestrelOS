# KestrelOS 项目索引

> 用途：作为开发者与 AI Agent 的代码导航入口，先定位模块和权威文档，再读取具体源码。
> 基准分支：`KestrelOS1.0-SKYWARD`
> 索引基准树：`a17769a40d0f692fb814d3d9775a6bec53b5a9aa`（2026-12-29 查询）
> 规则：本索引只负责导航；实现状态以源码、`STATUS.md`、支持矩阵和带时间戳的验证证据为准。

## 1. 从哪里开始

| 需求 | 首选入口 |
|---|---|
| 了解项目当前状态 | `STATUS.md` |
| 了解版本变化 | `CHANGELOG.md` |
| 了解系统总体设计 | `docs/architecture.md`、`docs/architecture/architecture-spec.md` |
| 查模块职责与依赖边界 | `docs/architecture/module-boundaries.md` |
| 查各平台/外设支持状态 | `docs/architecture/support-matrix.md`、`docs/architecture/f4-h7-support-matrix.md` |
| 查开发顺序 | `docs/development-roadmap.md` |
| 查构建组合 | `Cargo.toml`、`docs/compile-matrix.md` |
| 查硬件测试结论 | `docs/hardware-validation.md`、`docs/evidence/` |
| 查已知缺陷和限制 | `docs/known-issues.md` |
| 开发应用 | `docs/architecture/application-development.md`、`docs/app-writing-guide.md` |
| 移植芯片/开发板 | `docs/porting-guide.md`、`docs/architecture/platform-design.md`、`docs/architecture/board-design.md` |
| 理解历史交接信息 | `KestrelOS_handover.md`、`AI_CONTEXT.md`（历史快照，需与当前状态核对） |

## 2. 代码分层索引

依赖方向按架构规范理解；不要因目录位置推断允许跨层依赖。

| 层 | 代码位置 | 主要职责 | 进一步阅读 |
|---|---|---|---|
| CPU 架构 | `src/arch/` | ARMv7-M / RV32 启动、异常、上下文切换、MPU/PMP | `docs/architecture/kernel-1.0-report.md` |
| Kernel | `src/kernel/` | 调度、任务、IPC、同步、时间、定时器、健康监控、实时性分析 | 同上、`docs/architecture/rt-02-optimization.md` |
| Platform | `src/platform/` | 芯片寄存器、时钟、GPIO、外设底层实现 | `docs/architecture/platform-design.md` |
| HAL | `src/hal/` | 对上提供外设 trait、资源所有权、DMA/IRQ/总线抽象及芯片适配 | `docs/architecture/m2-hal-platform-design.md` |
| Board | `boards/` | 板级引脚、外设实例、设备表、资源组合 | `docs/architecture/board-design.md` |
| Driver | `drivers/official/`、`drivers/user/` | 设备芯片驱动；优先依赖通用 HAL/embedded-hal 接口 | `docs/architecture/driver-design.md` |
| Application | `applications/` | 应用入口、官方示例、设备资源交接 | `docs/architecture/application-development.md` |
| Storage | `src/storage/` | 块设备、NOR、NAND、SD、LittleFS、参数存储、VFS | `docs/architecture/storage-design.md`、`docs/architecture/vfs-usage.md` |
| Runtime / API | `src/runtime.rs`、`src/tasks.rs`、`src/lib.rs` | 启动流程、任务 API、crate 对外导出和 feature 约束 | `Cargo.toml`、`docs/architecture/architecture-spec.md` |
| 测试 | `src/selftest.rs`、`src/selftest/`、`docs/evidence/` | 自测断言、专项测试和验证记录 | `docs/testing.md` |
| 构建与工具 | `build.rs`、`run.sh`、`scripts/`、`link/` | 构建配置、QEMU、实机烧录、测量、链接脚本 | `docs/compile-matrix.md` |

## 3. 关键源码入口

### Kernel / Architecture
- `src/kernel/mod.rs`：内核模块入口。
- `src/kernel/sched.rs`、`task.rs`：调度与任务。
- `src/kernel/ipc.rs`、`queue.rs`（若当前树存在）、`sync.rs`、`event.rs`、`mailbox.rs`：IPC 与同步相关实现；以实际模块声明为准。
- `src/kernel/time.rs`、`timer.rs`、`tickless.rs`、`hires.rs`：时间与定时器。
- `src/arch/armv7m/`：Cortex-M 端口。
- `src/arch/riscv32/`：RV32IMAC 端口。

### Platform / HAL / Board
- `src/platform/stm32f4/`：F405/F407 共用的 STM32F4 底层实现。
- `src/platform/stm32h743/`：STM32H743 底层实现。
- `src/hal/`：公共 HAL 接口。
- `src/hal/stm32f4/`、`src/hal/stm32h743/`：芯片 HAL 适配。
- `boards/kestrel_f405/`：F4 板级配置目录；F405/F407 feature 关系以 `Cargo.toml` 为准。
- `boards/XHH743/`：XH-H743 板级配置。
- `boards/qemu_mock/`：QEMU mock board。

### Drivers / Applications / Storage
- `drivers/official/bmp388/`：BMP388 气压计。
- `drivers/official/dps310/`：DPS310 气压计。
- `drivers/official/jedec_id.rs`：JEDEC Flash ID 识别。
- `applications/mod.rs`：应用分发入口。
- `applications/slot.rs`：设备资源交接槽。
- `applications/examples/`：官方示例应用。
- `src/storage/`：存储子系统各组件。

## 4. 平台与构建索引

平台 feature 以 `Cargo.toml` 为准，硬件构建应使用 `--no-default-features` 并显式选择平台、HAL 和 Board。

| 目标 | Platform feature | Board feature / 目录 | 说明 |
|---|---|---|---|
| QEMU ARM | `platform-qemu-mps2-an386` | `board-qemu-mock` / `boards/qemu_mock` | Cortex-M 仿真 |
| QEMU RISC-V | `platform-qemu-virt-riscv32` | 按 Cargo feature 约束 | RV32IMAC |
| STM32F405 | `platform-stm32f405` | `board-kestrel-f405` / `boards/kestrel_f405` | F4 共用平台实现 |
| STM32F407 | `platform-stm32f407` | `board-kestrel-f405` / `boards/kestrel_f405` | F4 共用平台实现 |
| STM32H743 | `platform-stm32h743` | `board-xh-h743` / `boards/XHH743` | H7 独立平台实现 |

常用入口：
- QEMU：`run.sh`
- 实机：`scripts/hw.sh`
- 实时性测量：`scripts/rt02-measure.sh`
- 内存报告：`scripts/mem-report.py`
- 状态汇总：`scripts/status.sh`

不要把“能编译”写成“已实机验证”。各能力状态以支持矩阵及对应证据日志为准。

## 5. 文档索引

### 架构与边界
- `docs/architecture/architecture-spec.md`：架构规范。
- `docs/architecture/current-architecture.md`：当前架构调查。
- `docs/architecture/module-boundaries.md`：模块边界。
- `docs/architecture/resource-ownership.md`：资源所有权。
- `docs/architecture/board-design.md`、`platform-design.md`、`driver-design.md`：分层设计。
- `docs/architecture/application-development.md`：应用开发流程。

### 内核与实时性
- `docs/architecture/kernel-1.0-report.md`：内核 1.0 能力报告。
- `docs/architecture/kernel-feature-matrix.md`：内核 feature 矩阵。
- `docs/architecture/rt-02-optimization.md`：RT-02 / RT-02.4 优化记录。
- `docs/architecture/rt-02.4-audit.md`：RT-02.4 并发审计。
- `docs/architecture/rt-02-profile.md`：实时性分段剖析。
- `docs/realtime.md`：实时性测量口径与边界。

### 硬件与驱动
- `docs/architecture/f4-h7-support-matrix.md`：F4/H7 外设差异和支持状态。
- `docs/architecture/stm32h743-peripherals-20261226.md`：H743 外设记录。
- `docs/architecture/stm32h743-dma-20261226.md`：H743 DMA 记录。
- `docs/architecture/stm32h743-i2c-phase1.md`：H743 I2C 阶段记录。
- `docs/bmp388-calibration-check.md`：BMP388 校准相关记录。

### 存储、验证与发布
- `docs/architecture/storage-design.md`：存储设计。
- `docs/architecture/vfs-usage.md`：VFS 使用说明。
- `docs/testing.md`：测试方法。
- `docs/compile-matrix.md`：编译矩阵。
- `docs/hardware-validation.md`：硬件验证证据索引。
- `docs/known-issues.md`：已知问题。
- `docs/development-roadmap.md`：开发路线。
- `CHANGELOG.md`：版本历史。

## 6. 当前项目事实（索引快照）

- 版本：KestrelOS 1.0.0；发布代号 SKYWARD；发布 tag：`v1.0-skyward`。
- 内核：自研，支持 ARMv7-M 与 RV32IMAC；单核、静态内存设计。
- 主要硬件平台：STM32F405、STM32F407、STM32H743；另有 QEMU ARM/RISC-V。
- H743 1.0 发布记录：64 MHz 基线；README 记录默认 selftest 94/94、M1 selftest 122/122、M1 soak 123/123、RT profile 120/120。
- QEMU 发布记录：ARM 68/68、RISC-V 36/36。
- 以上为发布文档中的验收快照，不代表每个硬件外设均已实机验证；逐项状态以 `docs/architecture/support-matrix.md` 和证据日志为准。
- 飞控应用后续工作不能被误认为已经在此分支实现；应先检查 `applications/`、Cargo feature 和实际代码。

## 7. AI Agent 检索规则

1. 先读本索引，再按任务定位 1–3 个权威文档和实际源码；不要每轮重复读取全部项目背景。
2. 涉及当前实现时，源码优先于历史交接文档；涉及验证状态时，证据日志优先于概述性文字。
3. 先检查 `Cargo.toml` feature、模块声明和 `src/lib.rs` 导出，再修改 Rust 模块路径或依赖。
4. 追踪调用链时，从入口向下读：`src/lib.rs` → `src/runtime.rs` / `src/tasks.rs` → 对应模块；应用从 `applications/mod.rs` 开始。
5. 不把旧日志、旧分支、历史提交的通过结果当作当前 HEAD 的验证结果。
6. 不虚构 Board 引脚、外设接线、芯片能力或硬件测试结果。
7. 修改前确认当前分支、HEAD、工作区状态；用户未授权时不直接改动实现代码。
8. 本索引是导航，不替代设计规范、支持矩阵、任务书和测试证据。

## 8. 更新规则

每次发布或目录/模块边界发生变化时更新本索引。更新时：
- 同步基准分支和 tree/commit SHA。
- 新增/删除顶层模块时更新第 2–4 节。
- 新增关键驱动或应用时更新第 3 节。
- 状态变化只链接权威状态文档，不在索引内复制长篇验收记录。
