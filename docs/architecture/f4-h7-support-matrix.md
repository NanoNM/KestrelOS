# STM32F4 / STM32H743 编译支持矩阵（Task 2）

> 数据来源：`src/platform/**`、`src/hal/**`、`boards/**` 的模块清单与门禁（`./run.sh --check`）。
> 状态词：**已实现（编译通过）** = 有真实寄存器级实现且本轮 `cargo check` 通过；
> **未实现** = 无代码；**部分** = 有代码但能力受限（逐项注明）。
> 本轮验收口径（任务书修订版）：**编译验收为主，不要求上电实证**。任何"实机已验证"都要看
> `STATUS.md` 里的实机记录——本轮新增代码**没有**实机记录，一律 `NOT VERIFIED`。

## 1. 层级与文件

| 层 | STM32F4（F405/F407） | STM32H743 |
| --- | --- | --- |
| Platform（寄存器/PAC/时钟/RCC/中断/启动） | `platform/stm32f4.rs` + `stm32f4/{clock,rcc,pinmux,gpio,uart,spi,i2c,dma,exti,timer,iwdg}.rs` | `platform/stm32h743.rs` + `stm32h743/{clock,rcc,pinmux,gpio,i2c,uart,spi,timer}.rs` |
| HAL（trait 适配器） | `hal/stm32f4.rs`（单体）+ `hal/stm32f4/{clock,delay,dma,exti,gpio,i2c,irq,serial,spi,timer,ownership}.rs` | `hal/stm32h743.rs` + `hal/stm32h743/{delay,gpio,i2c,serial,spi,timer,ownership}.rs` |
| Board | `boards/kestrel_f405/`（引脚/外设/设备/配置） | `boards/XHH743/`（I2C1、BMP388 设备条目、`HAL_DELAY`=DwtDelay） |
| 启动/链接 | `src/bin/arm.rs`、`cortex-m-rt`、`link/stm32f4{05,07}/memory.x` | `link/stm32h743/memory.x` |
| 控制台 | RTT（`src/rtt.rs`） | RTT |

## 2. 外设支持矩阵

| 外设 | STM32F405/F407 | STM32H743 | 说明（证据路径） |
| --- | --- | --- | --- |
| RCC / 时钟树 | 已实现（编译通过） | 已实现（编译通过，**部分**） | F4：HSE/PLL/168 MHz 目标配置 + `m7.clock_tree_hse_pll` 断言（实机记录见 STATUS）。H7：HSI 64 MHz + PLL1 路径；**400 MHz（VOS0）未验证**（历史 67/68 失败记录见 `docs/hardware-validation.md`）；`PWR_CSR1`/`PLLSRC_HSI` 常量未用告警保留 |
| GPIO（输入/输出/开漏/复用/速度） | 已实现（编译通过） | 已实现（编译通过） | `platform/*/gpio.rs`、`hal/*/gpio.rs`、`platform/gpio.rs`（通用寄存器抽象） |
| EXTI（外部中断线） | 已实现（编译通过） | 已实现（编译通过，NOT VERIFIED） | F4：`platform/stm32f4/exti.rs` + `hal/stm32f4/exti.rs`（`m2.irq_registry_and_exti`）。H7（2026-12-26 新增）：`platform/stm32h743/exti.rs` + `hal/stm32h743/irq.rs`（`ExtiInput`/`IrqLine`）；H7 的 EXTI 寄存器块与 F4 完全不同（`RTSR1+0x00/FTSR1+0x04/SWIER1+0x08/IMR1+0x80/PR1+0x88`，基址 0x5800_0000；SYSCFG 0x5800_0400）；只覆盖线 0..15、不写 `D3PMR1/D3PCR1`；详见 `docs/architecture/stm32h743-exti-iwdg-20261226.md` |
| USART/UART（轮询 + RX 中断环 + TX 环 + DMA 接口） | 已实现（编译通过） | 已实现（编译通过，**仅轮询**，NOT VERIFIED） | F4：`platform/stm32f4/uart.rs` + `hal/stm32f4/serial.rs`（本轮改为 `embedded-io` trait；`m2.uart_irq_ring`、`uart-loopback-wired` 可选）。H7（2026-12-26 新增）：`platform/stm32h743/uart.rs` + `hal/stm32h743/serial.rs`（USART1/2/3/6、UART4/5/7/8；`embedded_io::{Read,Write,ReadReady,WriteReady}`；**无中断、无 DMA、无环形缓冲**；详见 `docs/architecture/stm32h743-peripherals-20261226.md`） |
| SPI（主，8/16 位、LSB、DMA 接口） | 已实现（编译通过） | 已实现（编译通过，**仅轮询**，NOT VERIFIED） | F4：`platform/stm32f4/spi.rs` + `hal/stm32f4/spi.rs`；数据面仅内部回环/管理级断言（`m2.spi_config_and_frames`）。H7（2026-12-26 新增）：`platform/stm32h743/spi.rs` + `hal/stm32h743/spi.rs`（SPI v2 的 CFG1/CFG2/SR/IFCR/TXDR/RXDR；`SpiBus<u8/u16>`；`SpiDeviceCs`；**无 DMA/中断/回环**；**SPI6 主动拒绝**（`D3CCIPR.SPI6SEL` 未建模 → `KernelClock`）） |
| I2C（主机、重复 START、恢复） | 已实现（编译通过） | 已实现（编译通过） | F4：`m2.i2c_repeated_start_recover`、`m7.i2c_bus_probe`。H7：`m7h.i2c_config`、`m7h.i2c_transfer`（BMP388 采样实机成功，见 `docs/hardware-validation.md` 2026-12-26 07:23） |
| DMA（流管理 + 内存到内存） | 已实现（编译通过，**数据面受限**） | 已实现（编译通过，**仅内存到内存**，NOT VERIFIED） | F4：`platform/stm32f4/dma.rs` + `hal/stm32f4/dma.rs`；`m2.dma_stream_management`、`m7.dma_mem2mem`；外设方向数据面历史记录为 `Timeout`/`Err(Bus)`，**未验证**（`docs/known-issues.md`）。H7（2026-12-26 新增）：`platform/stm32h743/dma.rs` + `hal/stm32h743/dma.rs`（DMA1/DMA2 stream + **DMAMUX1**；`SxCR` 无 `CHSEL`；请求号表取自 ST HAL `stm32h7xx_hal_dma.h`）；**DTCM 不可达**（本仓库主 RAM 在 DTCM，`mem2mem` 先查 `in_dtcm` 拒绝）；无中断/无双缓冲/无外设 DMA；详见 `docs/architecture/stm32h743-dma-20261226.md` |
| 定时器（TIM 周期/单次、更新中断） | 已实现（编译通过） | 已实现（编译通过，**仅时基 + 轮询计数**，NOT VERIFIED） | F4：`platform/stm32f4/timer.rs` + `hal/stm32f4/timer.rs`（`m2.timer_oneshot_periodic`，IRQ 计数）。H7（2026-12-26 新增）：`platform/stm32h743/timer.rs` + `hal/stm32h743/timer.rs`（TIM2..TIM5，1 µs 时基，`PSC` 由 `D2CFGR` 运行时换算；**无 NVIC/ISR**，`fires()` 为轮询语义，`enable_interrupt()/set_callback()` 在 H7 上不存在）；**无 PWM/输入捕获/输出比较** |
| PWM | 已实现（编译通过，NOT VERIFIED） | 已实现（编译通过，NOT VERIFIED） | 2026-12-26（1.0 P2）：`platform/stm32f{4,743}/timer.rs` 的 `Channel` + `configure_pwm/set_duty_permille`（PWM 模式 1），HAL `PwmChannel` 实现 `embedded_hal::pwm::SetDutyCycle`（千分比）。限制：一通道独占整个 TIM 实例、无互补/死区/输入捕获/刹车/中断；详见 `docs/architecture/stm32-peripherals-p2-20261226.md` |
| ADC | 已实现（编译通过，NOT VERIFIED） | 已实现（编译通过，NOT VERIFIED） | 2026-12-26（1.0 P2）：`platform/stm32f4/adc.rs`（ADC v1：`SR/CR1/CR2/SMPR/SQR/DR` + `CCR.ADCPRE`）与 `platform/stm32h743/adc.rs`（新 ADC：`ISR/CR/CFGR/SMPR/SQR/DR` + 同步 `CKMODE/PRESC`）；HAL `Adc1`（单通道 12 位、轮询、单次/连续）。限制：无 DMA/中断/看门狗/注入组/差分，引脚模拟配置不在驱动内；`embedded-hal` **没有** ADC trait，故是自研形状 API |
| RTC / 挂钟 | 已实现（编译通过，NOT VERIFIED） | 已实现（编译通过，NOT VERIFIED） | 2026-12-26（1.0 P2）：`platform/stm32f{4,743}/rtc.rs`（RTC v2：`BDCR` 选 LSI/LSE、`PRER` 32768 分频、初始化模式、BCD 日历读写）+ HAL `Rtc`。限制：无闹钟/唤醒/时间戳/校准/亚秒；LSI 未校准（能走但不准）；`Drop` 不关备份域时钟。存储层仍用相对时间（`storage::sd::KestrelTime`） |
| 看门狗（IWDG） | 已实现（编译通过） | 已实现（编译通过，**未接入自测**，NOT VERIFIED） | F4：`platform/stm32f4/iwdg.rs` + `src/iwdg_test.rs`（`m7.iwdg_feed`、`--iwdg-neg`）；本轮修 `Prescaler::Div8.divisor()` 2→8。H7（2026-12-26 新增）：`platform/stm32h743/iwdg.rs`（IWDG1 @0x5800_4800；复位原因走 **`RCC_RSR`** @0x5802_44D0，位号与 F4 不同）；**没有**窗口模式/IWDG2；`iwdg_test` 仍只按 F4 门控 |
| 低功耗/待机 | **未实现** | **未实现** | 只有 tickless idle（内核节拍重编程），无 STOP/STANDBY 序列 |
| 中断控制器（NVIC）与 IRQ 注册表 | 已实现（编译通过） | 已实现（编译通过） | `arch/armv7m/{irq,nvic}.rs`（平台无关），F4/H7 共用 |
| 延时（DWT 周期计数器） | 已实现（编译通过） | 已实现（编译通过） | F4：`hal/stm32f4/delay.rs`；H7：`hal/stm32h743/delay.rs`（`HAL_DELAY` 实测 64068/64000 周期，见 STATUS §6） |
| RTT 调试传输 | 已实现（编译通过） | 已实现（编译通过） | `src/rtt.rs`（不属 platform，平台只声明 ConsoleBackend::Rtt） |

## 3. HAL 接口共享性（任务书 §三.1）

| 能力 | 公共 trait | F4 实现 | H7 实现 |
| --- | --- | --- | --- |
| GPIO 数字输入/输出 | `embedded_hal::digital::*`（`hal::pin` 资源占用） | ✅ | ✅ |
| SPI | `embedded_hal::spi::{SpiBus,SpiDevice}` + `hal::spi::{CsSpiDevice,SharedSpiBus}` | ✅ | ✅（`SpiBus<u8/u16>` + `SpiDeviceCs`；轮询，无 DMA） |
| I2C | `embedded_hal::i2c::I2c` + `hal::i2c::{I2cTarget,SharedI2c}` | ✅ | ✅ |
| 串口字节流 | `embedded_io::{Read,Write,ReadReady,WriteReady}` | ✅ | ✅（轮询；无中断/DMA） |
| 延时 | `embedded_hal::delay::DelayNs` | ✅ | ✅ |
| 定时器 | `hal::timer::Timer` | ✅ | ✅（轮询计数语义，`fires()` 需 `poll_update()`；无 ISR） |
| DMA | `hal::dma::*`（自研：embedded-hal 无 DMA trait） | ✅（受限） | ✅（仅内存到内存；DTCM 不可达） |
| IRQ 线 | `hal::irq::*`（自研） | ✅ | ✅（2026-12-26 增 `hal/stm32h743/irq.rs`：`IrqLine`/`ExtiInput`） |
| 时钟信息 | `hal::clock::Clock` | ✅ | ✅（`Stm32h743Clock`：`clock::info()` + `timer_clocks()` 运行时读回） |
| PWM | `embedded_hal::pwm::SetDutyCycle` | ✅（`PwmChannel`，千分比） | ✅（同上） |
| ADC | 自研形状 `Adc1`（`embedded-hal` 无 ADC trait） | ✅ | ✅ |
| RTC | 自研形状 `Rtc`（`embedded-hal` 无 RTC trait） | ✅ | ✅ |

> H7 的 `hal/stm32h743/mod.rs` 实际导出：`DwtDelay`、`GpioInput`/`GpioOutput`、`I2c`、
> `Serial`、`Spi`/`SpiDeviceCs`/`spi_device`、`HardwareTimer`、`Stm32h743Clock`
> —— 八个模块 `delay.rs gpio.rs i2c.rs serial.rs spi.rs timer.rs ownership.rs`，
> 仍**没有** `dma/exti/irq` 适配器（`hal::irq` 的能力来自架构层的 IRQ 注册表，不是 H7 外设驱动）。

## 4. 板级资源（Board）

| 板 | 外设/设备 | 状态 |
| --- | --- | --- |
| `kestrel_f405` | GPIO/SPI1/I2C1/UART/USART2/TIM2/DMA 流/EXTI 线、设备表（BMP388 等）、引脚表 | 已实现（编译通过） |
| `XHH743` | `BoardConfig`+`CLOCK`、I2C1 资源（`I2c1Resource::into_i2c_default`）、设备条目 `bmp388`@0x76、`HAL_DELAY=DwtDelay` | 已实现（编译通过）；其它外设 **未实现**（引脚表只有当 I2C1 路径） |
| `qemu_mock` | 仅仿真板（`board-qemu-mock`），与硬件 feature 互斥（`src/lib.rs` compile_error） | 已实现 |

## 5. 编译验收（本轮，2026-12-26）

全部 13 组 `cargo +stable check` 组合 `rc=0`，日志在 `docs/evidence/compile-logs/`：

| # | 目标 | features | 结果 |
| --- | --- | --- | --- |
| 01 | `riscv32imac-unknown-none-elf` | `platform-qemu-virt-riscv32,selftest` | rc=0 |
| 02 | riscv | `platform-qemu-virt-riscv32` | rc=0 |
| 03 | riscv | `platform-qemu-virt-riscv32,cs-impl` | rc=0 |
| 04 | `thumbv7em-none-eabihf` | `platform-qemu-mps2-an386,hal,selftest,board-qemu-mock` | rc=0 |
| 05 | ARM | `platform-stm32f405,hal,app,board-kestrel-f405` | rc=0 |
| 06 | ARM | `platform-stm32f405,hal,selftest,board-kestrel-f405` | rc=0 |
| 07 | ARM | `platform-stm32f407,hal,selftest,board-kestrel-f405` | rc=0 |
| 08 | ARM | `platform-stm32h743,hal,app,board-xh-h743` | rc=0 |
| 09 | ARM | `platform-stm32h743,hal,selftest,board-xh-h743` | rc=0 |
| 10 | ARM | `platform-stm32f405,hal,app,board-kestrel-f405,storage-all` | rc=0 |
| 11 | ARM | `platform-stm32h743,hal,app,board-xh-h743,storage-all` | rc=0 |
| 12 | ARM | `platform-stm32f405,hal,board-kestrel-f405,cs-impl` | rc=0 |
| 13 | ARM | `platform-stm32h743,hal,board-xh-h743,cs-impl` | rc=0 |
| — | 独立 Cargo 应用 | `examples/standalone-app`（依赖 kestrel + H743 板 + storage-nor/nand/params） | rc=0 |

> 2026-12-26 追加（H7 外设补齐后）：组合 08/09/11/13/14 **重跑** `rc=0`（日志同名覆盖），
> 新增文件与限制见 `docs/architecture/stm32h743-peripherals-20261226.md`。F4 组合 05/06/07/10/12
> 本轮未触及 F4 代码，沿用同日 `rc=0` 记录。

## 6. 如实缺口（Task 2 未完成项）

1. **H7 的 ADC / RTC / PWM 仍未实现**（F4 同样缺）。H7 现有：GPIO、I2C、USART/UART（轮询）、
   SPI（轮询，SPI6 除外）、TIM2..TIM5（时基 + 轮询计数）、EXTI（线 0..15）、IWDG1、
   `IrqLine`/`ExtiInput`、DMA（仅内存到内存 + DMAMUX1 路由）、DWT 延时、
   时钟（HSI 64 MHz / PLL1 64 MHz）。
2. H7 的**串口/SPI 没有中断与 DMA 路径**；H7 的 `timers` 没有 NVIC/ISR（`fires()` 需调用方
   `poll_update()`）；H7 的 `Serial` 无环形缓冲（F4 有）。H7 的 IWDG/DMA 没有自测（`iwdg_test`
   是 F4 专用；DMA 受 DTCM 不可达限制，连 mem2mem 自测都没有缓冲可用）。
3. PWM / ADC / RTC 已于 2026-12-26（1.0 P2）实现并编译通过，但**均未实机验证**，且有明确限制（PWM 一通道独占实例、ADC 无 DMA/中断、RTC 无闹钟且 LSI 未校准）。
4. F4 的外设方向 DMA 数据面历史上 `Timeout`/`Err(Bus)` 未验证；SPI/串口外部器件数据面未验证。
5. H7 400 MHz（VOS0）未验证；当前 64 MHz 路径。
6. **H7 新增外设全部 `NOT VERIFIED`**：无实机（无串口/SPI/中断源接线、探针未接入），引脚 AF 号
   来自 RM0433 表但本次未离线逐行核对原始 PDF；SPI6 内核时钟选择器未建模（主动拒绝）；
   `RCC_RSR.RMVF` 位号按 CMSIS 头写、未读回确认。
7. 存储子系统在 H7 上现在**有 SPI 适配器可编译**（`hal::stm32h743::SpiDeviceCs` 可用于
   `storage::nor::SpiNor`），但**没有**任何真实 NOR/TF 卡数据面证据；H7 上的存储验证仍只有
   内存介质（`RamNor`/`RamNand`/`SparseSectorDevice`）。
