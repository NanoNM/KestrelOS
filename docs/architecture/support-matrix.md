# KestrelOS 1.0 支持矩阵（统一入口）

> 状态词（任务书 §八口径）：
> **IMPLEMENTED** 有实际代码实现 · **COMPILE PASS** 指定目标编译通过 · **NOT VERIFIED** 未经真实硬件验证 ·
> **PARTIAL** 部分实现 · **NOT IMPLEMENTED** 尚未实现 · **BLOCKED** 存在明确阻塞。
> **COMPILE PASS ≠ 硬件验证通过**。本矩阵只陈述"有代码 + 本轮编译通过"，硬件验证结果只认
> `docs/evidence/` 里带日志的记录（见 §7）。

明细文档：
- 内核逐项：`docs/architecture/kernel-1.0-report.md`（P1 产出）
- F4/H7 逐外设与差异：`docs/architecture/f4-h7-support-matrix.md`
- 平台寄存器事实：`docs/architecture/stm32h743-{peripherals,exti-iwdg,dma}-20261226.md`、`port-001-platform-diff-f4-h743.md`
- 存储：`docs/architecture/storage-design.md`
- 组件：`docs/dependency-selection.md`、`docs/architecture/embedded-io-report.md`（P3 产出）

## 1. Kernel（`src/kernel/` + `src/arch/` + `src/{runtime,tasks}.rs`）

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| 任务创建/启动/挂起/恢复/删除、状态机 | IMPLEMENTED · COMPILE PASS | `kernel/task.rs`、`tasks.rs`；逐项定级见 P1 报告 |
| 优先级调度 + 同优先级时间片 + 抢占 | IMPLEMENTED · COMPILE PASS | `kernel/sched.rs`；QEMU ARM 67/67 @`416e79f`（历史） |
| 调度锁 / 临界区（`port::critical`） | IMPLEMENTED · COMPILE PASS | 双 ISA（ARMv7-M `PRIMASK`、RISC-V `mstatus`） |
| Mutex / Semaphore / Event / Queue / 任务通知 | IMPLEMENTED · COMPILE PASS | `kernel/{mutex,sem,event,queue,notify}.rs`；逐项见 P1 |
| 优先级继承 / 优先级反转处理 | 见 P1 报告（历史记录为部分实现） | 不在此重复声明 |
| 时间管理（tick、系统时钟、软件定时器、延时/超时、溢出） | IMPLEMENTED · COMPILE PASS | `kernel/{time,timer,wait}.rs` |
| 栈分配/检查（哨兵）、MPU 保护域 | IMPLEMENTED · COMPILE PASS | 负向测试 feature `neg-stack-overflow` / `neg-mpu-guard`（仅 F4 实机有历史证据） |
| 错误处理 / fail_fast | IMPLEMENTED · COMPILE PASS | `src/negative.rs`、`kernel/port.rs` |
| SMP / 多核 | NOT_REQUIRED（1.0） | 单核目标；约束见 `multicore-constraints.md` |
| 死锁检测 / 优先级天花板 | DEFERRED | 历史降级为按需（`STATUS.md` §2 记录） |

## 2. Platform（`src/platform/`）

| 能力 | STM32F405/F407 | STM32H743 | 说明 |
| --- | --- | --- | --- |
| 时钟树 / RCC | IMPLEMENTED · COMPILE PASS · 历史实机证据（F405/F407 有实机测试记录） | IMPLEMENTED · COMPILE PASS · 64 MHz 有历史实机证据；**400 MHz VOS0 未实现/未验证** | F4：HSE 8 MHz→PLL 168 MHz；H7：HSI 64 / HSE→PLL1 64 MHz |
| GPIO | COMPILE PASS · 历史实机 | COMPILE PASS · 历史实机（`m7h.*`） | `platform/{gpio.rs,stm32*/gpio.rs}` |
| NVIC / 中断向量 / 优先级 | COMPILE PASS · 历史实机 | COMPILE PASS · NOT VERIFIED（新模块） | `arch/armv7m/{nvic,irq}.rs` 共享；H7 新增 `hal/stm32h743/irq.rs` |
| EXTI | COMPILE PASS · 历史实机（`m2.irq_registry_and_exti`） | COMPILE PASS · **NOT VERIFIED** | H7 EXTI 在 D3 域且寄存器偏移不同于 F4（`stm32h743/exti.rs`） |
| USART/UART | COMPILE PASS · 历史实机（中断环/回环可选） | COMPILE PASS · **NOT VERIFIED**（仅轮询） | F4 有中断环/DMA 接口；H7 只有 8N1 等可配帧轮询 |
| SPI | COMPILE PASS · 历史实机（配置级；数据面 NOT VERIFIED） | COMPILE PASS · **NOT VERIFIED**（仅轮询；SPI6 主动拒绝） | H7 为 SPI v2（CFG1/CFG2/SR/TXDR/RXDR） |
| I2C | COMPILE PASS · 历史实机 | COMPILE PASS · 历史实机（BMP388 @0x76 采样成功，2026-12-26 07:23 记录） | H7 为 I2C v2（TIMINGR/ISR/ICR） |
| DMA | COMPILE PASS · 数据面历史记录 Timeout/Err(Bus)（NOT VERIFIED） | COMPILE PASS · **NOT VERIFIED**（仅内存到内存 + DMAMUX1；DTCM 不可达） | H7 `SxCR` 无 `CHSEL` |
| 定时器（TIM） | COMPILE PASS · 历史实机（单次/周期） | COMPILE PASS · **NOT VERIFIED**（时基 + 轮询计数） | F4 有 IRQ；H7 无 NVIC/ISR |
| PWM | IMPLEMENTED · COMPILE PASS · NOT VERIFIED | IMPLEMENTED · COMPILE PASS · NOT VERIFIED | 1.0 P2：TIM2..TIM5 PWM 模式 1 + `PwmChannel`(`SetDutyCycle`)；限制：一通道独占实例、无互补/死区 |
| ADC | IMPLEMENTED · COMPILE PASS · NOT VERIFIED | IMPLEMENTED · COMPILE PASS · NOT VERIFIED | 1.0 P2：ADC1 单通道 12 位轮询（F4 ADC v1 / H7 新 ADC 同步时钟） |
| RTC | IMPLEMENTED · COMPILE PASS · NOT VERIFIED | IMPLEMENTED · COMPILE PASS · NOT VERIFIED | 1.0 P2：RTC v2 BCD 日历（LSI/LSE）；限制：无闹钟/校准、LSI 未校准 |
| IWDG | COMPILE PASS · 历史实机（`m7.iwdg_feed` + 独立负向固件） | COMPILE PASS · **NOT VERIFIED**（未接自测） | H7 走 `RCC_RSR` |
| 启动/链接脚本 | COMPILE PASS | COMPILE PASS | `link/stm32f4{05,07}/memory.x`、`link/stm32h743/memory.x` |
| 低功耗（STOP/STANDBY） | NOT IMPLEMENTED | NOT IMPLEMENTED | 只有 tickless idle |

## 3. HAL（`src/hal/`）

| 接口 | 公共 trait | F4 | H7 | 说明 |
| --- | --- | --- | --- | --- |
| GPIO | `embedded_hal::digital::{InputPin,OutputPin,StatefulOutputPin}` | ✅ | ✅ | 资源占用在 `hal::pin` |
| EXTI/IRQ | `hal::irq::*` + `hal::stm32*::{IrqLine,ExtiInput}` | ✅ | ✅（新） | |
| 串口 | `embedded_io::{Read,Write,ReadReady,WriteReady}` | ✅ | ✅ | 自建 I/O trait 已删除（Task 3） |
| SPI | `embedded_hal::spi::{SpiBus,SpiDevice}` + `hal::spi::{CsSpiDevice,SharedSpiBus}` | ✅ | ✅（新） | H7 无 DMA/中断 |
| I2C | `embedded_hal::i2c::I2c` + `hal::i2c::{SharedI2c,repeated START}` | ✅ | ✅ | |
| DMA | `hal::dma::MemCopy`（自研门面） | ✅（受数据面限制） | ✅（仅内存到内存） | |
| 定时器 | `hal::timer::Timer` | ✅（IRQ 计数） | ✅（**轮询** `fires()`） | |
| PWM | `embedded_hal::pwm::SetDutyCycle` | ✅ | ✅ | 千分比占空比 |
| ADC | 自研形状 `Adc1`（`embedded-hal` 无 ADC trait） | ✅ | ✅ | 单通道 12 位轮询 |
| RTC | 自研形状 `Rtc`（`embedded-hal` 无 RTC trait） | ✅ | ✅ | BCD 日历（无闹钟/校准） |
| Watchdog | `platform::stm32*::iwdg`（无标准 trait） | ✅ | ✅ | |
| Delay | `embedded_hal::delay::DelayNs` | ✅ | ✅ | H7 用 DWT，历史实测 64068/64000 |
| Clock | `hal::clock::Clock` | ✅ | ✅（新） | H7 `Stm32h743Clock` |
| 资源管理 | `hal::pin`/`hal::ownership`/`hal::reclaim`/`hal::slot` | ✅ | ✅ | `!Copy` 句柄 + 回收 |

## 4. Board / Driver / Applications

| 层 | 内容 | 状态 |
| --- | --- | --- |
| Board | `boards/kestrel_f405`（GPIO/SPI1/I2C1/UART/USART2/TIM2/DMA/EXTI + 器件表） | IMPLEMENTED · COMPILE PASS · 有历史实机记录 |
| Board | `boards/XHH743`（`BoardConfig`/`CLOCK`、I2C1 资源、`bmp388@0x76`、`HAL_DELAY`） | IMPLEMENTED · COMPILE PASS；**其它外设未写进 Board**（板级接线未知，不虚构） |
| Board | `boards/qemu_mock` | IMPLEMENTED · COMPILE PASS |
| Driver | `drivers/official/jedec_id`（SPI NOR JEDEC 识别） | IMPLEMENTED · COMPILE PASS · NOT VERIFIED |
| Driver | `drivers/official/dps310`（I2C 气压计） | IMPLEMENTED · COMPILE PASS · F405 实机历史证据（`eaef34a`） |
| Driver | `drivers/official/bmp388`（用户自写） | IMPLEMENTED · COMPILE PASS · H743 实机历史证据（`dba9255`） |
| 驱动独立性 | 只用 `embedded-hal`/`embedded-io` 与自有类型；由 `examples/standalone-app` 独立验证 | COMPILE PASS |
| Applications | `baro_logger`（F405）、`xhh7app`（H743，用户自写）、`DeviceSlot` | IMPLEMENTED · COMPILE PASS |

## 5. Storage（`src/storage/`，feature `storage*`）

| 组件 | 状态 | 说明 / 证据 |
| --- | --- | --- |
| 统一错误 `StorageError` | IMPLEMENTED · COMPILE PASS | 含 `embedded_storage::nor_flash::NorFlashError` 与 `core::error::Error` |
| 块设备抽象 `SectorDevice` + `embedded-sdmmc` 适配 | IMPLEMENTED · COMPILE PASS | `block.rs` |
| 内存介质 `RamNor`/`RamSectorDevice`/`SparseSectorDevice` | IMPLEMENTED · COMPILE PASS · QEMU 行为自测通过 | `docs/evidence/qemu-arm-selftest-storage-20261226.log` |
| SPI NOR 驱动（JEDEC/页编程/擦除） | IMPLEMENTED · COMPILE PASS · NOT VERIFIED（无芯片；模拟芯片自测通过） | `nor.rs` + `storage.spi_nor` 断言 |
| LittleFS 引擎（`littlefs-rust-core`） | IMPLEMENTED · COMPILE PASS · NOT VERIFIED（无芯片；QEMU 内存介质跑通） | `littlefs.rs`；KI-039 四缺陷已修并记录 |
| TF/SD 卡 SPI + FAT32（`embedded-sdmmc`） | IMPLEMENTED · COMPILE PASS · NOT VERIFIED（无卡；稀疏卷自测通过） | `sd.rs` |
| NAND 介质抽象 + SEC-DED ECC + 坏块 + 磨损均衡 | IMPLEMENTED · COMPILE PASS · NOT VERIFIED（仅 `RamNand` 模拟） | `nand.rs`；BCH 为 NOT IMPLEMENTED |
| 参数存储（postcard/serde 双槽） | IMPLEMENTED · COMPILE PASS | `params.rs` |
| VFS（mount/open/read/write/seek/mkdir/remove/stat/read_dir/sync） | IMPLEMENTED · COMPILE PASS · QEMU 自测通过 | `vfs.rs`；用法见 `docs/architecture/vfs-usage.md` |

## 6. Feature / 构建矩阵（详见 `docs/compile-matrix.md` 与 `docs/evidence/compile-logs/`）

| 目标 | 组合 | 结果 |
| --- | --- | --- |
| Kernel 独立（RISC-V，无 `hal`） | `platform-qemu-virt-riscv32[,selftest|,cs-impl]` | COMPILE PASS（rc=0，日志 01–03） |
| QEMU ARM | `platform-qemu-mps2-an386,hal,selftest,board-qemu-mock[,storage-all]` | COMPILE PASS（04/15） |
| STM32F405 | `platform-stm32f405,hal,app|selftest,board-kestrel-f405[,storage-all|,cs-impl]` | COMPILE PASS（05/06/10/12） |
| STM32F407 | `platform-stm32f407,hal,selftest,board-kestrel-f405` | COMPILE PASS（07） |
| STM32H743 | `platform-stm32h743,hal,app|selftest,board-xh-h743[,storage-all|,cs-impl]` | COMPILE PASS（08/09/11/13） |
| 独立 Cargo 应用 | `examples/standalone-app` | COMPILE PASS（14） |
| release 构建 | 见 `docs/compile-matrix.md` §release（P6 产出） | 见该处 |

## 7. 硬件验证（只认带日志的证据）

| 平台/模式 | 结果 | 证据 |
| --- | --- | --- |
| H743 release selftest | 71/71 @`dba9255`（2026-12-26） | `docs/evidence/h743-release-selftest-20261226-064515.log` |
| H743 release app（BMP388 采样） | ran @`dba9255` | `docs/evidence/h743-release-app-20261226-072313.log` |
| F405 release selftest | 89/89 @`eaef34a` | `docs/evidence/f405-selftest-d3-round3.log` |
| F407 release selftest | FAIL @`e4bc1d5`（2026-12-26，最近一次记录） | `docs/evidence/f407-release-selftest-20261226-074120.log`（未修复；见 §8） |
| QEMU ARM selftest | 67/67 @`416e79f`；含 storage 组合另一次日志 `qemu-arm-selftest-storage-20261226.log` | `docs/evidence/` |
| QEMU RISC-V selftest | 35/35 @`0a5b827` | `docs/evidence/qemu-riscv-selftest-my-led-removed-2026-12-24.log` |
| 探针 | **无探针**（`probe-rs list` 空，2026-12-26 复核） | — |

> 1.0 阶段**不要求**任何实机运行（任务书 §一.5、§八）。上表仅记录历史事实，不代表 1.0 验收条件。

## 8. 已知缺口（不掩盖）

1. **PWM / ADC / RTC 已实现并编译通过（1.0 P2），但均未实机验证**，且都有明确限制（PWM 一通道独占
   整个 TIM 实例、无互补/死区；ADC 无 DMA/中断/看门狗、引脚模拟配置不在驱动内；RTC 无闹钟/校准、
   LSI 未校准）。`embedded-hal` 没有 ADC/RTC trait，故两者是自研形状 API。
2. H7：串口/SPI 无中断与 DMA 路径；TIM 无 NVIC/ISR（`fires()` 轮询）；IWDG/DMA 未接入自测；
   SPI6 内核时钟未建模（`Spi6` 主动拒绝）；400 MHz VOS0 未实现。
3. NAND BCH ECC 未实现（只有 Hamming SEC-DED）；无真实 NAND。
4. F4 外设方向 DMA 数据面历史未通过（`Timeout`/`Err(Bus)`，见 `docs/known-issues.md`）。
5. F407 release selftest 最近一次实机记录为 FAIL（`e4bc1d5`）——本轮为 1.0 编译验收阶段，不做实机，问题留在
   `docs/known-issues.md` 与 `docs/evidence/` 记录里（不在此宣称已修）。
6. 引脚 AF 表（H7 USART/SPI）来自 RM0433 表但未离线逐行核对，且板级接线未知（Board 未声明）。

> **2026-12-26 增补（实机证据）**：H743 的 SPI 在本轮首次上实机——修掉两个平台 bug（`CR1.SSI` 未置导致
> 主模式被清；SPI 复用功能号按实例给而不是按引脚给——SPI3 的 MOSI(PB2/PB5)=AF7 而 SCK/MISO=AF6）。
> 修复后 W25N01GV（SPI3：PC10/PC11/PB2 + CS=PA15）读 ID/擦/写/读回通过（8 MHz、500 kHz），
> 见 `docs/evidence/h743-nand-w25n01gv-rw-8mhz-20261226-192501.log`。**H7 SPI 其它实例（SPI1/2/4/5/6）仍为 NOT VERIFIED**。
