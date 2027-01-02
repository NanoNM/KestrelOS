# KestrelOS 项目索引

> **用途**：开发者与 AI Agent 的统一导航入口。先读本文件，再按任务读取权威文档和源码。
> **当前分支与 HEAD**：`main` @ `807e7b7`（含 OSAL 契约 + **O2 KestrelOS Adapter** + Conformance 装配固件；工作树干净）。SKYWARD Mini 拆分分支 `refactor/skyward-minimal-os` 另见其历史记录。
> **维护原则**：本文件只负责导航与边界提示；当前状态看 `STATUS.md`，设计约束看架构文档，验证结论看证据日志。

## 1. 首先阅读什么

| 目的 | 权威入口 |
|---|---|
| 当前项目状态、阻塞项、近期工作 | `STATUS.md` |
| 版本变化 | `CHANGELOG.md` |
| 项目定位、快速开始、平台概览 | `README.md` |
| 总体架构与模块边界 | `docs/architecture.md`、`docs/architecture/architecture-spec.md`、`docs/architecture/module-boundaries.md` |
| 各平台/外设能力状态 | `docs/architecture/support-matrix.md`、`docs/architecture/f4-h7-support-matrix.md` |
| 编译命令与组合 | `Cargo.toml`、`docs/compile-matrix.md` |
| 实机验证和证据 | `docs/hardware-validation.md`、`docs/evidence/` |
| 测试方法 | `docs/testing.md` |
| 已知问题 | `docs/known-issues.md` |
| 开发路线 | `docs/development-roadmap.md` |
| 应用开发 | `docs/architecture/application-development.md`、`docs/app-writing-guide.md` |
| 新平台/新板移植 | `docs/porting-guide.md`、`docs/architecture/platform-design.md`、`docs/architecture/board-design.md` |
| 驱动开发 | `docs/architecture/driver-design.md`、`docs/architecture/m3-4-driver-design.md` |
| SKYWARD Mini 最小系统 | `docs/architecture/skyward-mini.md` |
| 存储子系统 | `docs/architecture/storage-design.md`、`docs/architecture/vfs-usage.md` |
| 历史上下文 | `AI_CONTEXT.md`、`KestrelOS_handover.md`（仅作历史参考，必须与当前源码和 STATUS 核对） |
| Middleware / OSAL（跨 OS 契约 + KestrelOS Adapter） | `middleware/OSAL/design.md`（契约规范）、`middleware/Kestrelos-adapter/guide.md`（Adapter 设计）、`middleware/Kestrelos-adapter/conformance/README.md`（Conformance 测试固件说明） |

## 2. 项目结构地图

### 核心源码

| 路径 | 职责 | 入口/补充 |
|---|---|---|
| `src/lib.rs` | crate 根、模块挂载、feature 合法性约束 | 先看它确认模块是否启用 |
| `src/bin/arm.rs` | ARM 固件入口 | Cortex-M |
| `src/bin/riscv.rs` | RISC-V 固件入口 | RV32 |
| `src/runtime.rs` | 启动、平台初始化、Board 注入和运行模式装配 | 与 `src/tasks.rs` 配合 |
| `src/tasks.rs` | 对应用提供的任务 API 门面 | 任务创建/延时/调度 |
| `src/kernel/` | 架构无关内核 | 见下方 Kernel 索引 |
| `src/arch/` | CPU 架构端口 | ARMv7-M、RISC-V |
| `src/platform/` | 芯片/仿真平台底层实现 | 时钟、GPIO、外设寄存器 |
| `src/hal/` | 外设抽象、资源所有权和平台适配 | 受 `hal` feature 控制 |
| `boards/` | 板级资源、引脚和外设映射 | 由 `board-*` feature 单选 |
| `drivers/` | 器件驱动 | 官方驱动位于 `drivers/official/` |
| `applications/` | 应用入口、官方示例和设备句柄交接 | 受 `app` feature 控制 |
| `src/storage/` | 块设备、介质、文件系统和 VFS | 受 `storage*` feature 控制 |
| `middleware/` | 运行在 OS 之上的通用组件层：`middleware/OSAL/`（跨 OS 契约 crate，独立包）、`middleware/Kestrelos-adapter/`（**KestrelOS Adapter，独立 lib crate，依赖 `kestrel-osal` + `kestrel`**，并带 `conformance/` 装配固件与 `evidence/` 证据）；根 crate 不依赖 OSAL/Adapter | 入口 `middleware/guide.md`、`middleware/OSAL/design.md`、`middleware/Kestrelos-adapter/guide.md` |
| `src/selftest.rs`、`src/selftest/` | 自测入口与分组测试 | 测试实现不等同于实机证据 |
| `src/realtime.rs` | 实时性探针 | 真实芯片测量入口之一 |
| `src/negative.rs` | 负向/故障测试 | 可能故意触发停机或复位 |
| `build.rs`、`link/` | 构建期配置和链接脚本 | 目标内存布局以对应脚本为准 |
| `run.sh`、`scripts/` | QEMU、实机、报告和辅助工具 | 见第 7 节 |

### Kernel / Architecture

- `src/kernel/task.rs`、`sched.rs`：任务状态、TCB 与调度。
- `src/kernel/ipc.rs`、`mailbox.rs`、`event.rs`、`sync.rs`、`wait.rs`、`waitreg.rs`：IPC、同步和等待机制。
- `src/kernel/time.rs`、`timer.rs`、`tickless.rs`、`hires.rs`、`tickstat.rs`：时间、定时器和计量。
- `src/kernel/health.rs`、`rtprof.rs`：健康监控与实时性剖析。
- `src/kernel/port.rs`：内核与架构端口之间的函数指针契约。
- `src/arch/armv7m/`：Cortex-M 启动、异常、中断、上下文切换、MPU/SVC。
- `src/arch/riscv32/`：RV32 启动、陷阱、上下文切换和 PMP。

### Platform / HAL

- `src/platform/qemu_mps2_an386.rs`：QEMU Cortex-M 平台。
- `src/platform/qemu_virt_riscv32.rs`：QEMU RISC-V 平台。
- `src/platform/stm32f4/`：STM32F4 家族寄存器实现；`stm32f405.rs`、`stm32f407.rs` 是芯片入口。
- `src/platform/stm32h743/`：STM32H743 寄存器实现。
- `src/hal/`：公共 GPIO/I2C/SPI/串口/DMA/IRQ/Timer/PWM/资源抽象。
- `src/hal/stm32f4/`、`src/hal/stm32h743/`：对应芯片的 HAL 适配。
- `src/hal/mock.rs`：Mock 接口实现/测试支持。

### Boards

- `boards/qemu_mock/`：仅供 QEMU 使用的 Mock Board。
- `boards/kestrel_f405/`：F405/F407 共用板级描述；具体芯片平台由 Cargo feature 选择。
- `boards/XHH743/`：XH-H743 板级描述，包含配置、引脚、外设和设备表。

### Drivers

官方驱动目录按类别组织：

- `drivers/official/barometer/dps310/`：DPS310 气压计；入口 `mod.rs`，子模块 `calib.rs`、`calc.rs`、`config.rs`、`error.rs`、`regs.rs`。
- `drivers/official/barometer/bmp388/`：BMP388 气压计；入口 `mod.rs`，子模块 `calibration.rs`、`config.rs`、`error.rs`、`regs.rs`。
- `drivers/official/imu/icm426xx/`：ICM426xx IMU 驱动；入口 `lib.rs`，子模块 `fifo.rs`、`ll.rs`、`ready.rs`、`register_bank.rs`、`uninitialized.rs`。当前目录包含 ICM-42688-P / ICM-42686-P 变体定义；集成编译和硬件验证状态必须以当前构建结果及证据为准，不得仅凭文件存在宣称已验证。
- `drivers/official/jedec_id.rs`：SPI Flash JEDEC ID 识别辅助。
- `drivers/device.rs`：设备状态与健康度公共类型。

驱动入口：`drivers/mod.rs` → `drivers/official/mod.rs` → 对应类别模块。新增驱动时同步类别 `mod.rs`、Cargo feature（如确有必要）、文档和验证记录。

### Applications

- `applications/mod.rs`：应用入口和 feature 分发。
- `applications/slot.rs`：一次性设备句柄交接槽 `DeviceSlot`。
- `applications/examples/xhh7app.rs`：XH-H743 示例应用。
- `applications/examples/baro_logger.rs`：F4 气压计采样示例。
- `applications/examples/nand_file_app.rs`：H743 NAND 文件读写演示。
- `applications/examples/pwm_*.rs`、`timer_*.rs`：PWM、输入捕获、编码器和单脉冲示例。
- `applications/examples/example.rs`：队列/任务基础示例（是否挂载以 `applications/mod.rs` 为准）。

应用通常只消费 Board 提供的资源并组合 HAL/Driver；不应直接操作芯片寄存器。

### Storage

- `src/storage/block.rs`：块设备抽象。
- `src/storage/nor.rs`、`spi_nand.rs`、`nand.rs`：NOR/NAND 介质及 NAND 管理。
- `src/storage/sd.rs`：SD 卡与 FAT32 相关路径。
- `src/storage/littlefs.rs`：LittleFS 引擎适配。
- `src/storage/ram.rs`：内存介质/测试介质。
- `src/storage/params.rs`：参数存储。
- `src/storage/vfs.rs`：虚拟文件系统。
- `src/storage/mod.rs`：模块入口；由 `storage*` feature 控制。

## 3. 架构边界

架构概念关系：

```text
Application
    ↓
Board ───── Driver
    ↓         ↓
   HAL ←──────┘
    ↓
 Platform
    ↓
 Architecture
    ↓
 Kernel
```

这是职责关系图，不代表所有模块都能任意互相依赖。具体允许依赖以 `docs/architecture/module-boundaries.md`、`architecture-spec.md` 和源码编译约束为准。

| 层 | 应负责 | 不应负责 |
|---|---|---|
| Kernel | 任务、调度、IPC、同步、时间、定时器等通用机制 | 芯片寄存器、具体 Board、HAL/Driver |
| Architecture | CPU 启动、异常/陷阱、上下文切换、MPU/PMP | 具体外设板级连接、业务逻辑 |
| Platform | 芯片寄存器、时钟树、GPIO/外设底层行为 | 应用业务、板级器件组合 |
| HAL | 稳定外设接口、资源所有权、等待/总线抽象和芯片适配 | 业务任务、Board 资源决策 |
| Board | 引脚、外设实例、设备地址/连接事实、资源组合 | 通用寄存器驱动、业务任务 |
| Driver | 器件协议、寄存器序列、校准/解析、设备状态 | 具体 MCU 寄存器、Board 引脚和任务调度 |
| Application | 任务、设备组合、业务状态机 | 直接写芯片寄存器或绕过 Board 获取资源 |
| Middleware（`middleware/`） | 通用系统服务（消息总线/设备管理/工作队列/参数/健康监控）及其跨 OS 契约 OSAL | 直接依赖 `src/kernel/` 内部模块、操作寄存器、把业务下沉到 Kernel |

重要约束：

1. Kernel / Architecture 不依赖 HAL、Platform、Board 或具体芯片。
2. Driver 优先依赖通用 HAL trait 和自身类型，不依赖具体 Platform/Board。
3. Board 描述资源事实；外设寄存器操作由 Platform/HAL 完成。
4. Application 通过 Board 获取资源，再交给 HAL/Driver；避免自行构造硬件地址或绕过资源所有权。
5. 具体例外、历史遗留和机械检查范围以 `module-boundaries.md` 与 `./run.sh --check` 为准，不从本表推导未声明的依赖许可。
6. Middleware 与 OS 双向解耦：Kernel/Architecture 不依赖 `middleware/` 下任何 crate；Middleware Core 只依赖 `kestrel-osal` 契约，不直接引用 `src/kernel/`；OS 侧的 OS Adapter 负责把契约映射到内核公共接口。详见 `middleware/OSAL/design.md`。

## 4. 平台与 Cargo Feature

Feature 的真实定义以 `Cargo.toml` 为准；平台和 Board 必须匹配，硬件构建应使用 `--no-default-features`。

| 目标 | Platform feature | Board feature | 目标三元组 |
|---|---|---|---|
| QEMU ARM MPS2 AN386 | `platform-qemu-mps2-an386` | `board-qemu-mock` | `thumbv7em-none-eabihf` |
| QEMU RISC-V virt | `platform-qemu-virt-riscv32` | 按运行模式与 Cargo 约束选择 | `riscv32imac-unknown-none-elf` |
| STM32F405 | `platform-stm32f405` | `board-kestrel-f405` | `thumbv7em-none-eabihf` |
| STM32F407 | `platform-stm32f407` | `board-kestrel-f405` | `thumbv7em-none-eabihf` |
| STM32H743 | `platform-stm32h743` | `board-xh-h743` | `thumbv7em-none-eabihf` |

常见运行/能力 feature（不是平台选择项）：

- `hal`：启用 HAL 门面和相应依赖。
- `app`：应用运行模式；必须选择合法 Board，且不能与 `selftest` 同时使用。
- `selftest`：自测运行模式。
- `skyward-mini`：SKYWARD Mini 产品配置；受 `src/lib.rs` 的互斥约束。
- `realtime`：实时性探针模式。
- `storage`、`storage-nor`、`storage-sdcard`、`storage-nand`、`storage-params`、`storage-all`：按需启用存储组件。
- `board-kestrel-f405`、`board-xh-h743`、`board-qemu-mock`：Board 选择项，单次构建只能选择一个合法 Board。
- `m1-selftest`、`m1-soak`、`rt-profile`、`driver-hw-selftest` 等：专项验证开关；使用前阅读 Cargo.toml 注释，部分开关要求真实器件/接线。

构建前先检查 `Cargo.toml` 的 feature 依赖和 `src/lib.rs` 的 `compile_error!`。不要根据旧任务书猜测 feature 名称。

## 5. 常用构建与验证入口

### QEMU

```bash
./run.sh --check --selftest
./run.sh --release --selftest
./run.sh --arch riscv --selftest
./run.sh --app --timeout 3
./run.sh --arch riscv --app --timeout 3
./run.sh --realtime
./run.sh --help
```

### 真实芯片

```bash
./scripts/hw.sh --chip f407 --selftest
./scripts/hw.sh --chip f407 --app
./scripts/hw.sh --chip h743 --selftest
./scripts/hw.sh --chip h743 --app
./scripts/hw.sh --help
```

脚本参数以脚本当前 `--help` 和实现为准。不要把旧文档中的 F405/F407 使用状态当成当前设备连接状态。

### 辅助工具

- `scripts/status.sh`：状态信息汇总。
- `scripts/rt02-measure.sh`：RT-02 实时性测量辅助。
- `scripts/mem-report.py`：内存/栈报告辅助。
- `scripts/chip-map.sh`：芯片映射辅助。
- `scripts/h743-regs.sh`、`scripts/h743-vos-probe.sh`：H743 寄存器/VOS 调查辅助。
- `build.rs`、`link/`：构建和链接布局；修改时核对目标芯片内存映射。

## 6. 文档导航

### 架构与设计
- `docs/architecture.md`：总体架构说明。
- `docs/architecture/architecture-spec.md`：架构规范。
- `docs/architecture/current-architecture.md`：当前架构调查。
- `docs/architecture/module-boundaries.md`：模块依赖边界。
- `docs/architecture/resource-ownership.md`、`m1-2-ownership-design.md`：资源所有权。
- `docs/architecture/platform-design.md`、`board-design.md`、`driver-design.md`：分层设计。
- `docs/architecture/application-development.md`：应用开发流程。

### Kernel / 实时性
- `docs/architecture/kernel-1.0-report.md`：Kernel 1.0 能力报告。
- `docs/architecture/kernel-feature-matrix.md`：内核 feature 矩阵。
- `docs/architecture/rt-02-optimization.md`、`rt-02.4-audit.md`、`rt-02-profile.md`：实时性优化、审计和剖析。
- `docs/realtime.md`：实时性测量口径与边界。

### 平台 / HAL / 驱动
- `docs/architecture/support-matrix.md`：统一支持矩阵。
- `docs/architecture/f4-h7-support-matrix.md`：F4/H7 外设差异。
- `docs/architecture/m2-hal-platform-design.md`：HAL/Platform 设计。
- `docs/architecture/m3-4-driver-design.md`、`m3-4-driver-audit.md`：驱动设计与审计。
- `docs/porting-guide.md`、`docs/stm32f407-port-log.md`、`docs/stm32h743-port-log.md`：移植与端口记录。

### 存储 / 测试 / 发布
- `docs/architecture/storage-design.md`、`docs/architecture/vfs-usage.md`：存储设计和使用。
- `docs/testing.md`、`docs/compile-matrix.md`：测试与编译矩阵。
- `docs/hardware-validation.md`、`docs/evidence/`：硬件验证及原始证据。
- `docs/known-issues.md`：已知问题。
- `docs/development-roadmap.md`：开发路线。
- `CHANGELOG.md`：版本记录。

### Middleware（`middleware/`）
- `middleware/guide.md`：Middleware 研发大纲（里程碑 M1–M5）。
- `middleware/OSAL/README.md`：OSAL 契约速览（八个能力 trait、错误/超时/句柄语义、上下文规则、能力标志与依赖闭合、审计、构建与测试命令）。
- `middleware/OSAL/guide.md`：Middleware 设计指南（含 OSAL 职责边界，§4）。
- `middleware/OSAL/design.md`：**OSAL 接口规范**（权威契约：不变量、错误/超时语义、上下文规则、能力矩阵、KestrelOS Adapter 映射规范、验收与测试计划）。
- `middleware/OSAL/src/`：契约 crate `kestrel-osal`（`no_std`、零依赖、无动态内存）；宿主机测试 `cargo test --manifest-path middleware/OSAL/Cargo.toml --target x86_64-pc-windows-gnu`。
- `middleware/Kestrelos-adapter/README.md`：Adapter 速览（依赖方向、使用方式、OSAL→Kernel 映射、静态容量与 IPC、构建与 QEMU 实跑命令、已知边界）。
- `middleware/Kestrelos-adapter/`：**KestrelOS Adapter**（独立 lib crate `kestrelos-adapter`：`Cargo.toml` + `src/lib.rs`，`no_std`，依赖 `kestrel-osal` + `kestrel`（根 package 的 lib）；实现全部 8 个 OSAL 子 trait；详细设计与已知边界见 `guide.md`）。构建：`cargo check --manifest-path middleware/Kestrelos-adapter/Cargo.toml`（ARM 默认 `arm-qemu`；RISC-V 加 `--target riscv32imac-unknown-none-elf --no-default-features --features riscv-qemu`）。
- `middleware/Kestrelos-adapter/conformance/`：**装配 crate**（package `kestrelos-adapter-conformance`），把 OS + Adapter 链成 QEMU 固件并实跑 `conformance::audit` + 73 项功能检查；说明见该目录 `README.md`。
- `middleware/Kestrelos-adapter/evidence/`：Adapter 构建矩阵（`summary.txt` + 6 份 `*.log`）与 QEMU 实跑日志（`conformance-qemu-arm.log`、`conformance-qemu-riscv.log`）。

## 7. 验证状态的判定规则

统一使用以下区分，禁止混写：

| 状态 | 含义 |
|---|---|
| IMPLEMENTED | 源码中存在实现 |
| COMPILE PASS | 指定目标、feature 和工具链的构建通过 |
| QEMU PASS | 指定 QEMU 配置和测试通过 |
| HW PASS | 指定真实芯片、板卡、接线、固件和测试有可追溯证据 |
| NOT VERIFIED | 尚无对应级别证据 |
| PARTIAL / BLOCKED | 部分实现或存在明确阻塞 |
| NOT IMPLEMENTED | 尚未实现 |

证据要求：

- 编译结果绑定 commit、目标三元组、feature、工具链和命令。
- QEMU 结果绑定 commit、仿真器配置、测试输出。
- 实机结果绑定芯片/板卡、接线条件、固件构建、测试命令和原始日志。
- 历史日志只能证明其对应历史 commit 的结果，不能自动证明当前 HEAD。
- 支持矩阵与 `STATUS.md` 有冲突时，先查原始证据并修正权威文档；本索引不自行裁定测试结果。

## 8. AI Agent 工作规则

1. **任务开始**：检查 `git status -sb`、当前分支和 HEAD；工作区有用户改动时不得覆盖。
2. **先定位后修改**：读本索引，再读对应模块入口、调用链和 1–3 份权威设计文档；不要无差别扫描全仓库。
3. **先核实 Cargo**：修改 feature、依赖或模块导出前，先检查 `Cargo.toml`、`src/lib.rs` 和各级 `mod.rs`。
4. **遵守分层**：先确定代码归属层，禁止为了快速编译而引入反向依赖或绕过 Board/HAL 资源所有权。
5. **控制范围**：只修改任务授权范围；不顺手重构、不删除预留结构、不为了清零 warning 破坏扩展点。
6. **验证真实**：先跑与改动直接相关的最小构建，再跑必要回归；明确记录未运行的测试。
7. **不伪造证据**：不把编译通过说成实机通过，不把旧日志说成当前提交结果，不推测引脚/器件/时钟。
8. **交付**：说明改动文件、关键差异、执行命令、结果、未验证项和剩余风险；提供可审查的 Git diff。
9. **权限边界**：没有用户明确授权，不提交、不推送、不合并，不修改任务范围外文件。

## 9. 索引维护规则

- 顶层目录、模块入口、驱动/应用增删或架构边界变化时更新本文件。
- 每次更新同步分支和基准 HEAD；不要手工沿用旧 SHA。
- 路径必须来自当前仓库树；删除或改名的路径必须移除。
- Feature 名称必须来自当前 `Cargo.toml`。
- 状态与测试数字只链接权威文档，不在索引中复制易过期的验收快照。
- 更新后检查所有 Markdown 相对链接和路径；无法自动验证的链接明确标注，不得声称全部通过。
