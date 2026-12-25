# Driver 跨 MCU 复用审查（ARCH-PORT-001）

> 日期：2026-12-25 ｜ 基线：`23e688e` ｜ 重点案例：**DPS310**（`drivers/official/dps310/`）
> 结论先行：**DPS310 驱动已完全与 MCU 解耦**，换 MCU 只需新 MCU 的 HAL I2C 适配器，驱动零改动。
> 证据：源码依赖清单 + `run.sh` 的 drivers 纯度检查 + 跨 ISA 编译检查（本次均通过）。

## 1. 依赖清单（逐文件核对）

| 文件 | 行 | 外部依赖（use） | 是否含寄存器/芯片符号 |
| --- | ---: | --- | --- |
| `dps310/mod.rs` | 658 | `crate::drivers::device::{DeviceHealth, DeviceState}`、`crate::hal::{DelayNs, I2cOperation, I2cTarget}`（`mod.rs:60-61`） | 无（只有器件寄存器常量经 `regs` 模块引用，且是**器件**事实不是 MCU 事实） |
| `dps310/regs.rs` | 182 | 无（只用 `core`） | 器件寄存器地址/位域（DPS310 数据手册事实）——**允许** |
| `dps310/calib.rs` | 118 | 无 | 无 |
| `dps310/calc.rs` | 179 | 无（整数运算，`i128` 通分） | 无 |
| `dps310/config.rs` | 388 | 无 | 无 |
| `dps310/error.rs` | 116 | 无 | 无 |
| `drivers/device.rs` | 119 | 无（`core` 仅） | 无 |
| `drivers/official/jedec_id.rs` | 47 | `crate::hal::SpiDevice` 等（HAL trait） | 无 |

**汇总**：`drivers/` 全部依赖只有两种：`crate::hal::*` 的 trait 与 `crate::drivers::device`。
`run.sh --check` 的 `drivers/` 禁项（`platform::`/`stm32`/`qemu`/`0x400`/`0xE000`/`volatile`/`cortex_m`/
`crate::board`/`board::`）——本次运行输出 `OK: drivers 只依赖 HAL`。

## 2. 依赖链（真实调用路径）

```text
Application（baro_logger.rs）
  └─ Dps310::new(dev, delay, cfg)
        dev: I2cDevice<'_, B>            ← hal::i2c::I2cDevice（绑定 7 位地址 + 事务）
             B: embedded_hal::i2c::I2c<SevenBitAddress, Error = HalError>
        delay: DL: embedded_hal::delay::DelayNs   ← DwtDelay（F4）或 MockDelay（自测）
  └─ Dps310::identify()/init()/sample()/recover()
        └─ I2cTarget::transaction(addr7, ops)     ← hal trait（`hal/i2c.rs:216-234`）
             └─ SharedI2c<B>::device(addr7)       ← 取锁（BusLock）+ 地址绑定
                  └─ B::transaction(...)          ← HAL 适配器（F4：hal/stm32f4.rs::I2c）
                       └─ platform::stm32f4::i2c::I2c::transaction(...)  ← 平台寄存器实现
                            └─ STM32F4 I2C1 硬件
```

**判据**：驱动只出现 `I2cTarget`（HAL trait）+ `DelayNs`（embedded-hal）+ `DeviceHealth`。
→ 换 MCU 只要新 MCU 的 HAL 适配器实现 `embedded_hal::i2c::I2c<SevenBitAddress, Error = HalError>`，
`I2cTarget` blanket 实现（`hal/i2c.rs:221-228`）会自动提供 `addr7()`，DPS310 代码**一行不改**。

## 3. 可复用性判据（可用来审查未来驱动）

一个驱动"可跨 MCU 复用"当且仅当：

1. **不出现 MCU 符号**：无 `platform::*`、无 `stm32*`/`qemu*`、无 `cortex_m`、无具体寄存器地址
   （器件寄存器除外，且必须集中在 `regs.rs` 一类的纯常量模块）；
2. **不使用 `volatile`/裸指针**：总线访问必须经 HAL trait；
3. **不依赖 `kernel`**：等待用 `DelayNs`（驱动内部轮询）或 HAL 的阻塞语义，不直接拿 `Timeout`
   （`Timeout` 属内核类型，见 `hal/i2c.rs:214-215` 的边界说明）；
4. **不引用 `board`/`Board`/`DeviceSpec`**：地址/片选由调用方传入或由 HAL 句柄绑定；
5. **配置/校准/补偿独立成模块**，可用纯函数在 host/QEMU 验证（DPS310 的 `calib`/`calc`/`config`）；
6. **错误类型只表达器件/总线语义**（`Error<E>` 泛型含 `E` = HAL 错误类型），不含 MCU 错误枚举。

DPS310 六条全满足（逐条对应见 §4）。

## 4. DPS310 逐条核对

| # | 判据 | DPS310 实现 | 证据 |
| ---: | --- | --- | --- |
| 1 | 无 MCU 符号 | 无 | `run.sh --check` drivers 段 OK；手工 grep 无 `stm32`/`platform::`/`0x400`/`0xE000` |
| 2 | 无 volatile/裸指针 | 无（全部经 `I2cTarget`） | `dps310/mod.rs` 的 `read_regs/write_reg` 实现 |
| 3 | 不依赖 kernel | 只用 `DelayNs` + 自己的 `PollPolicy` | `mod.rs` 的 `poll_single`/`wait_mask` |
| 4 | 不引用 board | 地址由 `I2cDevice`（HAL）绑定，驱动用 `I2cTarget::addr7()` | `hal/i2c.rs:216-234`；`baro_logger.rs:86` 只传 `shared.device(addr7)` |
| 5 | 模块化 | `regs`/`calib`/`calc`/`config`/`error` 分离 | 目录结构；`m34d.calib_decode`/`m34d.temperature`/`m34d.pressure`/`m34d.precision` 断言 |
| 6 | 错误语义 | `Error<E>{Bus,Identity,ModeRejected,NotInitialized,Calibration,Config,NotReady,Timeout,InvalidData}` | `dps310/error.rs`；无 MCU 错误 |

## 5. 跨 MCU 复用实测（离线）

- **跨 ISA 编译**：`run.sh --check` 的第 4 项把 `drivers/` 放到 `arch-riscv32,platform-qemu-virt-riscv32,hal`
  目标编译 → 通过（本次日志 `OK: drivers 在 RISC-V + hal 目标上编译通过（不依赖 STM32/ARM 专属 API）`）。
  这证明驱动不依赖 ARM/STM32 专属 API，是"跨 MCU 复用"的强静态证据。
- **多 MCU 目标编译**：H743 目标（`platform-stm32h743,hal,selftest`）编译通过，但 **H743 没有 HAL 适配器**
  （P-04），因此 DPS310 在 H743 上编译通过 ≠ 可运行：`I2cTarget` 需要一个 `B: I2c<Error=HalError>` 的
  句柄，H743 目前只能给 `hal::mock::MockI2c`（仿真）。→ **H743 实机复用 DPS310 的前置条件是 P-04**。
- **实机证据（历史）**：F405 `eaef34a`（89/89 ×3 与 `--app` 39 笔样本）是 DPS310 在真实 STM32F4 上
  工作的证据；**本轮无板，无新实机证据**。

## 6. 反向案例：`jedec_id.rs`（47 行）说明"简单器件更便宜"

`drivers/official/jedec_id.rs` 只依赖 `hal::SpiDevice`，一次事务读 JEDEC ID；无寄存器表/校准。
→ 说明"新增一种传感器 Driver"的成本主要由**器件复杂度**（寄存器表、校准、补偿）决定，
框架开销已经很小（`DeviceHealth` + 一条 HAL trait）。

## 7. 复用结论与建议

| 结论 | 说明 |
| --- | --- |
| 驱动**不需要**任何 MCU 相关改动即可在新 MCU 上复用 | 只要新 MCU 提供 `I2c<Error=HalError>`（或 SPI 设备）句柄 |
| 不应复制驱动源码 | 复制会分裂校准/补偿的维护面；没有任何技术必要 |
| 不应引入"通用传感器框架" | 现有 `DeviceHealth` + 驱动自带 `Config` 已够；框架会违反任务书"不为抽象而抽象" |
| 驱动层需要补的只是"能力缺口" | 无 DRDY/中断、无 FIFO、无 SPI 模式（DPS310 这些能力未实现，如实标注） |

**给 Phase 2 的建议**
1. H743 落地 P-04 后，把 DPS310 在 H743 上的**编译 + mock 断言**作为"驱动跨 MCU"验收（实机等硬件）；
2. 新增驱动时照 §3 六条判据自查，并在 `drivers/` 纯度检查下保持 0 违规；
3. 若驱动需要中断/DRDY，只在 HAL 层加"就绪通知"的最小能力（`ExtiInput` 已存在），不在驱动里
   加 poll 策略框架。
