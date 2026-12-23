# Platform 层设计（platform-design）

> 状态：M1 **保持现有 `src/platform/` 路径与实现不变**（仅文档定位与边界澄清）。物理迁移到 `platforms/stm32f4/` 等列入 Workspace 计划 W2（见 [current-architecture.md](current-architecture.md) §9）。

## 1. 职责

Platform 负责某个 MCU 家族或某个仿真机的**寄存器级事实与实现**：

- 寄存器访问（volatile 读写、位定义）；
- GPIO 配置（MODER/OTYPER/PUPDR/AFR/BSRR…）、PinMux / Alternate Function（AF0–AF15）；
- 外设初始化与驱动：时钟树（HSE→PLL、AHB/APB 分频、FLASH 等待周期、超时回退）、USART、SPI、I2C、DMA、IWDG、复位原因；
- 中断控制器（经 `arch::armv7m::nvic`）、平台级中断优先级、SysTick 重装；
- 平台事实喂给内核/运行时：`CORE_CLOCK_HZ`/`core_clock_hz()`、`TARGET_TICK_HZ`、`CONSOLE`、`ARCH_DESCRIPTION`、`host_nanoseconds()`、`cycles()`；
- `platform::gpio`（通用 GPIO 驱动，旧 API，保留兼容）；`platform::resolve(Pin) -> Option<PinMap>`（标号→地址）。

**不负责**：认识 LED/按键/器件（Board/Driver 的事）、实现 HAL trait（HAL Adapter 的事）、调度（Kernel）。

## 2. 现有平台一览（真实状态）

| feature | 目录/文件 | MCU/模型 | 实机/HAL 状态（以 `STATUS.md` 为准） |
| --- | --- | --- | --- |
| `platform-stm32f405` | `src/platform/stm32f4.rs` + `stm32f4/{clock,uart,spi,i2c,dma,iwdg}.rs` + `stm32f405.rs` 薄包装 | STM32F405RG（Cortex-M4F，1 MiB Flash / 128 KiB SRAM / 64 KiB CCM） | **当前实机板**：H1–H11 驱动 + HAL Adapter 全部实机验证；`board-kestrel-f405` 已接入；release 自测全部断言通过 |
| `platform-stm32f407` | 同一份 `stm32f4.rs`（`platform-stm32f407` 薄包装） | STM32F407VE（512 KiB Flash；其余同 F4 家族） | 编译验证；板已拆除 → F407 实机 `NOT VERIFIED`（HAL/Board 同样未测） |
| `platform-stm32h743` | `src/platform/stm32h743.rs`（独立） | STM32H743IIT6（Cortex-M7，HSI 64 MHz，GPIOA…K，RTT） | 历史实机自测/负向/实时性证据见 STATUS §6；**无 HAL Adapter、无 Board、无 HAL 实机验证** → 不宣称 HAL 支持 |
| `platform-qemu-mps2-an386`（默认） | `src/platform/qemu_mps2_an386.rs` | QEMU Cortex-M4（半主机控制台、无 GPIO、200 Hz tick） | 仿真；应用走 `board-qemu-mock`（mock 引脚） |
| `platform-qemu-virt-riscv32` | `src/platform/qemu_virt_riscv32.rs` | QEMU RV32 virt（16550 UART） | 仿真；自测 32 条不变（不启用 `hal`）；`--app` 走 `board-qemu-mock`（需 `hal`，`run.sh` 已加） |

平台 feature 互斥在 `src/platform/mod.rs` 顶部以 `compile_error!` 保证；`platform::current` 指向被选平台。

## 3. STM32F405 / F407 复用原则

- **同一份 `stm32f4` 实现**：寄存器级差异仅 Flash/RAM 大小与 MPU Flash 区域大小，用 feature 表达（`FLASH_MPU_BYTES` 1024K vs 512K、`link/stm32f405/memory.x` vs `link/stm32f407/memory.x`、`ARCH_DESCRIPTION` 文本、`stm32f405.rs`/`stm32f407.rs` 别名）。
- Board 构建在 `platform-stm32f405`（当前唯一有实机条件的板）；F407 仅编译验证。
- 任何 F4 家族新芯片：优先新增 `platform-stm32f4xx` feature + 薄包装 + `memory.x`，不复制驱动。

## 4. HAL Adapter 与 Platform 的关系

`src/hal/stm32f4.rs` 是 **HAL Adapter（芯片相关）**：它实现 `embedded-hal` 1.0 与自研 `serial/dma/irq` trait，内部调用 `platform::stm32f4::{spi,i2c,uart,dma}::*` 与 `platform::gpio::*`，并使用 `arch::armv7m::nvic`（只经 `hal::irq::Controller` 包装）。它**只**在 `arch-armv7m` + F405/F407 编译；其它平台启用 `hal` 时只有接口层与 mock。

| HAL 能力 | 实现类型 | 底层 Platform | 实机验证 |
| --- | --- | --- | --- |
| GPIO `OutputPin/StatefulOutputPin/InputPin` | `hal::stm32f4::{GpioOutput,GpioInput}`（M1.2：分离、`!Copy`、`PinClaim` 占用） | `platform::gpio`（经 `PinMap`） | ✅ `m7.hal_stm32f4 gpio=true`（含重复占用拒绝/模式转换）、`m7.gpio_alt_and_nvic` |
| `SpiBus<u8>` | `hal::stm32f4::Spi` | `platform::stm32f4::spi`（H7） | ✅ `spi=true`（发送/全双工/flush/寄存器） |
| `SpiDevice<u8>` + 片选 | `hal::stm32f4::SpiDeviceCs`（`spi_device(bus, cs: GpioOutput)`，独占）或 `hal::spi::SharedSpiDevice`（`SharedSpiBus::device`，共享总线整段持锁） | `Spi` + `GpioOutput` + `DwtDelay` | ✅ `spidev=true`、`shared_spi=true`（SPI1 + PA4/PB0，M1.2）；**CS 独占 ≠ 总线安全** |
| `I2c<SevenBitAddress>` | `hal::stm32f4::I2c` | `platform::stm32f4::i2c`（H8） | ✅ 配置+NoAck 路径 `i2c=true`；`write/read` 数据 **`NOT VERIFIED`**（无从器件；`transaction` 自 M2-03 起对相邻 `Write→Read` 合并为 repeated START，数据相位仍未验证） |
| `serial::{Read,Write}` | `hal::stm32f4::Serial` | `platform::stm32f4::uart`（H6） | ✅ `serial=true`（写/flush/BRR/读超时）；轮询，无中断/DMA |
| `DelayNs` | `hal::stm32f4::DwtDelay` | `platform::cycles()/core_clock_hz()`（DWT） | ✅ `delay=true(dt≈168000 cy)` |
| `dma::MemCopy` | `hal::stm32f4::DmaMem2Mem` | `platform::stm32f4::dma`（H9，DMA2 MEM2MEM） | ✅ `dma=true`；外设方向 **`NOT VERIFIED`/未接入** |
| IRQ（M1.2） | `hal::stm32f4::IrqLine::claim(irq)`（持 `hal::irq::Claim`）；`irq::Controller` trait 仅 mock 测试桩 `MockIrq` 实现 | `arch::armv7m::nvic`（H5） | ✅ `nvic=true`（含重复 claim 拒绝）；handler 仍是静态向量表，无动态注册 |

## 5. 新增 Platform 的步骤（概要）

1. 新建 `src/platform/<chip>.rs`（或多文件 `src/platform/<chip>/`），实现 `resolve`（若无 GPIO 恒 `None`）、`init()`（装 `kernel::port` 钩子 → 时钟 → 优先级 → 定时器）、`CORE_CLOCK_HZ/core_clock_hz/cycles/CONSOLE/ARCH_DESCRIPTION/host_nanoseconds/TARGET_TICK_HZ`。
2. `Cargo.toml` 增加 `platform-<chip> = ["arch-<isa>"]`；`src/platform/mod.rs` 加 `pub mod <chip>; pub use <chip> as current;` 并把它加进互斥 `compile_error!` 列表；`build.rs` 加 `link/<chip>/memory.x` 分支。
3. 需要 HAL 时写 `src/hal/<chip>.rs`（Adapter），并在 `src/hal/mod.rs` 用 `#[cfg(all(feature="arch-…", feature="platform-…"))] pub mod <chip>;` 挂入——**未实机验证前不得在 STATUS 写"已支持"**。
4. 新 Board：见 [board-design.md](board-design.md) §3。完整移植手册另见 [`../porting-guide.md`](../porting-guide.md)。

## 6. M1 未做（如实）

- 未把 `src/platform/stm32f4/*` 移到 `platforms/stm32f4/`；未把 `hal::stm32f4` 移出 `src/hal/`（有路径兼容考虑，计划 W2）。
- 未给 H743 写任何 HAL Adapter/Board/HAL 断言（保持 `NOT VERIFIED`）。
- 未改任何寄存器驱动逻辑、时钟/超时/DMA/IWDG 实现。
