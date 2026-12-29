# SKYWARD Mini：最小系统配置

## 目标

从 KestrelOS 1.0 SKYWARD 建立可独立启动的最小固件配置：保留内核、CPU/芯片支持、HAL、Board 和器件驱动；不把演示、自测和飞控业务装进基础系统。

## 保留

- `src/kernel/`：调度、任务、时间、IPC、同步、定时器。
- `src/arch/`：ARMv7-M 与 RISC-V 端口。
- `src/platform/`：QEMU、STM32F4、STM32H743 平台实现。
- `src/hal/`：HAL trait、资源所有权、平台适配。
- `boards/`：真实板级资源描述。
- `drivers/`：官方器件驱动和第三方器件驱动；由 Board/HAL 提供总线实例。
- `src/tasks.rs`、`src/runtime.rs`、`src/console.rs`：任务 API、启动和基础诊断。
- `src/storage/`：保留源码，但必须通过 `storage*` feature 显式启用。

## 最小配置排除项

启用 `skyward-mini` 时，不编译：
- `src/selftest.rs` 与 `src/selftest/`（仅 `selftest` feature 编译）。
- `src/demo.rs`（默认演示模式才编译）。
- 应用示例、实时探针、负向测试和 IWDG 破坏性测试。
- 可选存储子系统，除非显式启用 `storage*` feature。

启动顺序：入口 → Platform 初始化 → HAL 资源回收钩子安装 → 基础启动信息 → 创建 idle 任务 → 启动调度器。Mini 不创建任何业务任务，也不自动初始化器件；启动后仅运行 idle 任务并等待上层接入。Mini 不执行 200 tick 的启动计时诊断；该诊断保留在常规演示/测试构建中。

## 构建与运行

必须使用 `--no-default-features`，避免默认 QEMU Mock Board 混入真实硬件构建。

```bash
# XH-H743 / STM32H743IIT6
cargo +stable build --release --no-default-features \
  --features platform-stm32h743,board-xh-h743,skyward-mini

# Kestrel F4 Board / STM32F407
cargo +stable build --release --no-default-features \
  --features platform-stm32f407,board-kestrel-f405,skyward-mini

# H743：构建、烧录、复位并持续接收 RTT
./scripts/hw.sh --chip h743 --mini

# F407：构建、烧录、复位并持续接收 RTT
./scripts/hw.sh --chip f407 --mini
```

只构建不烧录：在硬件脚本命令后加 `--build-only`。实际烧录/运行需要本机 J-Link、probe-rs 和目标板。

## 驱动接入边界

- Driver 只依赖 HAL trait，不识别 MCU、Board 或具体 SPI/I2C 控制器编号。
- Board 声明总线实例、引脚和片选；应用负责将 Board 资源交给 Driver。
- Mini 保留驱动模块，不自动探测或初始化所有器件。设备初始化由后续应用（例如 Kestrel Flight）显式完成。
- 禁止为 Mini 把器件协议、飞控算法或板级引脚硬编码进 Kernel。

## 验收

1. H743 与 F407 的 Mini release 构建通过。
2. `selftest`、`demo`、`application`、`negative`、`realtime` 不进入 Mini 编译配置。
3. 固件上电完成平台初始化，创建 idle 并进入调度器。
4. 保留的 Driver 在启用 HAL 的配置下可被上层调用；逐个器件的实机状态仍按硬件证据记录，不能以编译通过代替实机验证。
5. 原有默认演示、自测、应用和 QEMU/RISC-V 构建行为不回归。

## 当前范围

本阶段是单 Cargo package 内的最小产品配置，不迁移 Cargo Workspace，不改变 Kernel/HAL/Platform/Board/Driver 的物理路径，也不删除历史测试和示例源码。后续只有在 Mini 构建与硬件启动稳定后，才评估把 Kernel、HAL、Drivers 拆成独立 crate。
