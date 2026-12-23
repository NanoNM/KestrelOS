# Driver 层设计（driver-design）

> **M3-4 更新（2026-12-23）**：Driver 生态的设备模型/总线语义/配置入口/验证方法以 [`m3-4-driver-design.md`](m3-4-driver-design.md)（设计）与 [`m3-4-driver-audit.md`](m3-4-driver-audit.md)（审计）为准；本文保留 M1 的分层规则与 `drivers/official/jedec_id.rs` 的说明。M3-4 新增：`drivers/device.rs`（`DeviceState`/`DeviceHealth`）；**仍没有任何真实器件驱动**（M3-4-D 硬件事实阻塞：板上 0 个器件被确认，不得按常见飞控配置推测）。

> 状态：M1 新增 `drivers/`：`drivers/mod.rs`、`drivers/official/mod.rs`、`drivers/official/jedec_id.rs`。
> `drivers/user/` **尚未创建**（为用户私有驱动预留的目录名，见 §6）。

## 1. 职责与约束

Driver 实现**具体器件的协议/寄存器序列**（读 ID、读寄存器、配置、采样……），必须：

1. **只依赖 HAL**：`crate::hal::{SpiDevice, SpiBus, OutputPin, I2c, DelayNs, serial, HalError, …}` 等 trait/类型；不得出现 `platform::*`、`stm32`、`qemu`、`0x400`、`volatile`、`cortex_m`（`run.sh --check` 对 `drivers/` 机械检查）。
2. **不硬编码 Board 引脚/实例**：拿到的是调用方传入的已初始化 HAL 设备（`SpiDevice<u8>`、`I2c` 等），背后是真引脚还是 mock 由调用方决定。
3. **错误透传**：返回 `Result<_, D::Error>`（HAL trait 的关联错误类型），不吞错、不 panic（除非不变量被破坏）。
4. **可测试**：用 `hal::mock` 或测试桩即可驱动协议逻辑；但 **mock 通过 ≠ 实机通过**——没有真实器件的 Driver 在 STATUS/文档中写 `NOT VERIFIED`。
5. **不引用内核**：Driver 不调用 `tasks::*`/`kernel::*`；等待/调度由 Application 决定（阻塞调用发生在任务上下文）。

## 2. 分层位置

```text
Application ──(组装)──► Board（资源）+ HAL Adapter（init）──► SpiDevice<I2c…> ──► Driver::read/write(dev)
                                                                    ▲
Driver 只看到这个 trait 对象/泛型参数；不知道 STM32F4、PA5/6/7、也不关心是 MockSpiBus 还是硬件。
```

Driver 是**被动库**：不拥有总线，不管理片选时序（片选由 `SpiDevice` 实现如 `hal::CsSpiDevice`/`hal::stm32f4::SpiDeviceCs` 负责——`transaction` 内保持片选有效）。需要多步事务时用 `SpiDevice::transaction(&mut [Operation::…])` 把它们组合在一次片选内。

## 3. 现有 Driver：`official::jedec_id`

- API：`pub fn read<D: SpiDevice<u8>>(dev: &mut D) -> Result<JedecId, D::Error>`；`JedecId{manufacturer, memory_type, capacity}`，`is_plausible()`。
- 协议：一次 `transaction(&mut [Operation::TransferInPlace(&mut [0x9F,0,0,0])])`，结果字节 1..3 = 制造商/类型/容量（W25Q128JV 例：`EF 40 18`）。
- 测试：`hal.mock_traits`（QEMU ARM 与 F405 实机都运行）中的 `board_driver` 诊断段：用 `CsSpiDevice(MockSpiBus, MockPin 片选, MockDelay)` 调 `read()` → `Ok`、`cs_asserts=1 cs_deasserts=1`；mock 是回环总线，返回全 0（`is_plausible=false`，测试只验证调用路径/片选计数）。
- **实机状态**：板上没有 SPI NOR Flash、PA7–PA6 也未短接 → **真实器件数据 `NOT VERIFIED`**；在 F405 实机上跑的只是同一段 mock-bus 断言（不冒充硬件验证）。

## 4. 编写一个新 Driver 的步骤

1. 目录：官方 `drivers/official/<name>.rs`（`drivers/official/mod.rs` 加 `pub mod <name>;`）；用户私有放 `drivers/user/<name>.rs`（🕓 未来）或自己的工程。
2. 形态：`pub struct <Device><I2C/SPI…> { dev, … }` 或函数式 API；构造只接受泛型 `D: SpiDevice<u8>` / `I: I2c<SevenBitAddress>` / `P: OutputPin`；需要延时时再收 `D: DelayNs` 或 `embedded_hal::delay::DelayNs` 泛型。
3. 只用 `embedded-hal` 1.0 的 trait（`SpiDevice::transaction`、`I2c::transaction`、`OutputPin/InputPin`、`DelayNs`）+ 本仓库自研 `hal::serial/dma/irq`（若需要）。
4. 寄存器常量（器件内部地址，不是 MCU 外设地址）放进模块 `const`；不要出现 `stm32`/引脚号。
5. 测试：在 `src/selftest.rs` 的 mock 段添加断言（用 `hal::mock::*` 或本地测试桩）；若确有能力接真实器件并实机验证，把日志存入 `docs/evidence/` 并在 `STATUS.md` 单独登记"实机验证"。
6. 文档：更新本文件"现有 Driver"表 + `docs/architecture.md` 索引。

## 5. 规划的飞控传感器 Driver（🕓 尚未实现，无任何代码）

MPU6000 / BMI088 / ICM42688（SPI IMU，需要 DRDY 外部中断与 `SpiDevice`）、BMP280 / MS5611（I2C/SPI 气压计）、GPS（UART，需要中断/DMA 接收路径）。**前置缺口**（见 [`../hal-landscape-chibios-freertos.md`](../hal-landscape-chibios-freertos.md)）：中断驱动 I/O、DMA 外设方向、超时语义、真实器件。未实现前不在 STATUS/README 写"已支持"。

## 6. `drivers/user/`（预留）

用户私有/实验性 Driver 的约定目录：不进官方验证矩阵、允许依赖 Board 特定的资源组合（由用户负责），但同样建议只依赖 HAL trait 以保持可移植。M1 未创建空目录；首次需要时创建 `drivers/user/mod.rs` 并在 `drivers/mod.rs` 加 `pub mod user;`。
