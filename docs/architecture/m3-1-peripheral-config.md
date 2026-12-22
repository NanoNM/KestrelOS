# M3-1 外设配置规整化（Peripheral Configuration Consolidation）

> 日期：2026-12-23 ｜ 基线：`refactor/architecture-m1` ｜ 证据：F405 release 57/57（本阶段代码提交后实机复跑）。

## 1. 目标

"配置一个外设不应需要在大量文件之间反复跳转"（M3 任务书 §5）。本阶段只做配置规整化，
不改外设能力、不改 HAL trait、不改运行行为。

## 2. 改动

| 项 | 之前 | 之后 |
| --- | --- | --- |
| 外设事实来源 | 引脚（`pins.rs`）+ 实例表（`peripherals.rs`）+ 能力布尔（`config.rs` `has_*`）+ 板级包装参数 + 平台 AF 常量，分散 5 类位置 | **`boards/<board>/peripherals.rs::BOARD_PERIPHERALS` 唯一**：实例 + 引脚 + `default_cfg`；`config.rs` 删除 `has_usart1/has_spi1/has_i2c1` |
| AF 号 | `uart.rs` 写死 7、`spi.rs` 写死 5、`i2c.rs` 写死 4，与 `pinmux.rs` 注释重复 | **`platform::stm32f4::pinmux::{af_for_usart, af_for_spi, af_for_i2c}` 唯一来源**，驱动一律调用 |
| 配置结构 | 裸参数：`into_serial(baud)`、`into_i2c(speed_hz)`；SPI 直接暴露平台 `spi::Config` | `platform::config::{UartConfig, I2cConfig, TimerConfig}` + 别名 `SpiConfig`（= `spi::Config`）、`DmaConfig`（= `dma::Config`）；`hal::config` 再导出为统一入口 |
| HAL 入口 | `Serial::init(inst, tx, rx, baud)`、`I2c::init(..., speed_hz)` | 新增 `Serial::init_with(..., UartConfig)`、`I2c::init_with(..., I2cConfig)`、`HardwareTimer::start_with(TimerConfig)`；旧函数保留兼容 |
| Board 包装 | `into_serial(u32)`、`into_i2c(u32)`、`into_bus(platform spi::Config)` | `into_serial(UartConfig)`、`into_i2c(I2cConfig)`、`into_bus(SpiConfig)` + `*_default()`（取板级默认配置） |

`platform::config` 放在 platform 层的原因：分层方向是 `hal → platform`，platform 不得引用 `hal::`
（`run.sh --check` 机械检查）。HAL 只做再导出，配置结构的唯一实现在 platform，不重复定义。

## 3. 改配置需要改哪里（验收口径）

| 想改什么 | 只改这一处 |
| --- | --- |
| 换引脚 / 换外设实例 / 改默认波特率、默认 SPI 模式、默认 I2C 速率 | `boards/kestrel_f405/peripherals.rs`（+ 必要时 `pins.rs` 引脚常量） |
| 改某外设的复用功能号 | `src/platform/stm32f4/pinmux.rs`（`af_for_*` 与合法性表） |
| 应用用非默认配置 | 应用里传 `hal::config::*Config` 给 `into_serial/into_bus/into_i2c` |
| 改平台寄存器级实现 | `src/platform/stm32f4/<外设>.rs` |

## 4. 验证

- `./run.sh --check --selftest`（QEMU ARM）：纯度检查 OK + **41/41**。
- `./run.sh --arch riscv --selftest`（QEMU RISC-V）：**32/32**。
- F405 实机 release selftest：**57/57**（先遇一次 KI-037 瞬态 attach 失败，重跑通过；两份日志均保留）。
- 编译检查：F405/F407 selftest、F405 `--app`、H743 `hal` 全部通过。

## 5. 风险 / 未变项

- 外设能力（UART 仅 8N1、SPI/I2C/DMA 数据面 NOT VERIFIED 等）**未改变**，仍沿用 M2 结论。
- Board 资源包装签名变化（`into_serial(baud)` → `into_serial(UartConfig)` 等）会影响仓库外调用方；
  `applications/`、`src/selftest.rs` 均不直接使用这些包装（走 HAL 直接构造），无内部回归。
- `TimerConfig`/`DmaConfig` 目前只建立结构与入口（`HardwareTimer::start_with` 已接线；DMA 的配置
  接线与生命周期收敛在 M3-3）。
