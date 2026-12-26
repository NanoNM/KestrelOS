# STM32H743 外设补齐（2026-12-26，USART / SPI / TIM / Clock）

> 任务书 §二「F4/H7 全层级完善」的第二批：在 H7 已有的 GPIO + I2C 之上，补 **USART/UART**、
> **SPI**、**TIM2..TIM5** 与 **`hal::clock::Clock`**。
> **验收口径**：编译通过（组合 08/09/11/13/14 `rc=0`），**没有任何实机证据** —— 板上没有接
> 串口/SPI 器件，探针也未接入（`probe-rs list` 为空）。因此下表所有"状态"都是
> **已实现（编译通过，NOT VERIFIED）**，不是"硬件验证通过"。

## 1. 新增文件与层级

| 层 | 文件 | 内容 |
| --- | --- | --- |
| Platform | `src/platform/stm32h743/uart.rs` | USART1/2/3/6、UART4/5/7/8：RCC 门控 + 内核时钟选 PCLK + `BRR` + 轮询收发 |
| Platform | `src/platform/stm32h743/spi.rs` | SPI1..SPI6（SPI v2：CFG1/CFG2/SR/IFCR/TXDR/RXDR）：主机轮询全双工 8/16 位 |
| Platform | `src/platform/stm32h743/timer.rs` | TIM2..TIM5：1 µs 时基（`PSC` + `ARR` + 单次/周期） |
| Platform | `src/platform/stm32h743/pinmux.rs`（扩） | USART/UART 与 SPI 的 `(实例, 引脚)` 校验表 + AF 号（唯一来源） |
| Platform | `src/platform/stm32h743/rcc.rs`（扩） | 增加 `Tim2..Tim5` 的 APB1LENR 位与 `Bus::Apb1` |
| Platform | `src/platform/stm32h743/clock.rs`（扩） | `timer_clocks()`：读 `D2CFGR` 预分频换算 APB1/APB2 定时器时钟 |
| HAL | `src/hal/stm32h743/serial.rs` | `Serial`：`embedded_io::{Read,Write,ReadReady,WriteReady}`，占用实例 + TX/RX 引脚 |
| HAL | `src/hal/stm32h743/spi.rs` | `Spi`：`embedded_hal::spi::SpiBus<u8/u16>`；`SpiDeviceCs = CsSpiDevice<Spi, GpioOutput, DwtDelay>` |
| HAL | `src/hal/stm32h743/timer.rs` | `HardwareTimer`（`hal::timer::Timer`）+ `Stm32h743Clock`（`hal::clock::Clock`） |
| HAL | `src/hal/stm32h743/ownership.rs`（扩） | `release_usart` / `release_spi` / `release_timer` |

`src/hal/stm32h743/mod.rs` 现在导出：`DwtDelay`、`GpioInput`/`GpioOutput`、`I2c`、`Serial`、
`Spi`/`SpiDeviceCs`/`spi_device`、`HardwareTimer`、`Stm32h743Clock`。

## 2. 寄存器事实来源（可复核）

| 事实 | 来源 | 备注 |
| --- | --- | --- |
| USART/SPI 寄存器偏移与位域 | ST CMSIS `stm32h743xx.h`（`SPI_TypeDef`、`USART_*_Pos`） | 已逐项比对：USART ISR `RXNE_RXFNE=5`、`TXE_TXFNF=7`、`TEACK=21`、`REACK=22`；SPI v2 用 **CFG1/CFG2/SR/IFCR/TXDR(+0x20)/RXDR(+0x30)**，不是 F4 的 `DR` |
| USART/SPI 实例基址 | libopencm3 `stm32/h7/memorymap.h` | USART1 0x4001_1000 … UART8 0x4000_7C00；SPI1 0x4001_3000、SPI2 0x4000_3800、SPI3 0x4000_3C00、SPI4 0x4001_3400、SPI5 0x4001_5000、SPI6 0x5802_1400 |
| 内核时钟选择器与取值 | ST HAL `stm32h7xx_hal_rcc_ex.h` + libopencm3 `h7/rcc.h` | `D2CCIP2R.USART16910SEL`(bit5:3)/`USART234578SEL`(bit2:0)：0=PCLK2/PCLK1、3=HSI、4=CSI、5=LSE；`D2CCIP1R.SPI123SEL`(bit14:12)：0=PLL1Q、1=PLL2P、2=PLL3P、3=外部、4=per_ck；`SPI45SEL`(bit18:16)：0=PCLK2、3=HSI、4=CSI、5=HSE；`D1CCIPR.CKPERSEL`(bit29:28)：0=HSI、1=CSI、2=HSE |
| RCC 使能位 | 仓库内已有 `platform/stm32h743/rcc.rs`（本次核对一致） | USART1/6 APB2ENR bit4/5；USART2/3、UART4/5 APB1LENR bit17..20；UART7/8 bit30/31；SPI1 APB2ENR bit12、SPI2/3 APB1LENR bit14/15、SPI4/5 APB2ENR bit13/20、SPI6 APB4ENR bit5 |
| 引脚 AF 号 | RM0433「Alternate function mapping」表（**本次未能离线复核原始 PDF**） | USART1/2/3/6、UART7 = AF7；USART1 的 PB14/PB15 例外为 AF4；UART4/5/8 = AF8；SPI1/2/4/5/6 = AF5；SPI3 = AF6 |

> 表的最后一行是**唯一没有离线权威文件逐行比对**的部分（AF 号在数据手册而非 CMSIS 头里）。
> 因此引脚复用表在文档与代码注释里都标了 `NOT VERIFIED`；真实板级接线也未知。

## 3. 能力与**明确限制**（不掩饰）

### 3.1 USART/UART（`platform::stm32h743::uart` + `hal::stm32h743::Serial`）
- 只做 **轮询**：`write_byte/write/flush/try_read_byte/read_byte_timeout`；`embedded_io::Read` 是
  **有界自旋**（`spin_limit` 默认 2×10⁶ 次循环），超限返回 `HalError::Timeout`。
- **没有**中断驱动（无 `RXNEIE/TXEIE`、无 IRQ handler）、**没有** DMA、**没有** TX/RX 环形缓冲。
- `FIFOEN=0`（legacy 模式）；内核时钟显式选 **PCLK**（`USART16910SEL=0` / `USART234578SEL=0`），
  `BRR = round(PCLK / baud)`（`OVER8=0`，12.4 定点）。
- 帧格式支持：8/9 位、无/偶/奇校验、1 停止位的组合；表外组合返回 `UartError::Frame`
  （`HalError::Config`），**不**静默降级。
- 初始化等 `TEACK/REACK` 回执（有界），未回执则回退关外设并返回 `UartError::Ack`。
- `XHH743` 板**没有**把任何串口实例写进 Board（真实接线未知，不虚构）；控制台仍是 RTT。

### 3.2 SPI（`platform::stm32h743::spi` + `hal::stm32h743::Spi`）
- 只做**主机、全双工、轮询**：`CR2.TSIZE=n` + `CR1.CSTART=1` + 逐帧 `SR.TXP`/`SR.RXP` +
  `SR.EOT` 收尾并清 `IFCR.EOTC`；`TXDR`/`RXDR` 按帧长用 8 位 / 16 位访问。
- **没有**中断、**没有** DMA、**没有** CRC、**没有** TI/I2S 模式、**没有**内部回环
  （SPI v2 无 loopback 位）、**没有**硬件 NSS 输出（`SSM=1`、`SSOE=0`：片选由软件 GPIO 控制，
  即 `CsSpiDevice`）。
- **SPI6 被明确拒绝**：`D3CCIPR.SPI6SEL` 未建模 → `SpiError::KernelClock`（不猜频率）。
- SPI1/2/3 内核时钟显式选 **per_ck**（`SPI123SEL=4`），因为 SPI123 的选择器里**没有 PCLK**
  （复位默认是 PLL1Q，本仓库时钟树不建模 PLL1Q）；per_ck 由 `D1CCIPR.CKPERSEL` 运行时读回。
  SPI4/5 选 **PCLK2**。
- `flush()` 的语义：v2 没有 `BSY` 位可等，`wait_idle()` 只检查 `SR` 的错误标志
  （`OVR/UDR/CRCE`），有错返回 `HalError::Busy`。这点与 F4 的 `BSY` 轮询不同，写进注释。

### 3.3 TIM2..TIM5（`platform::stm32h743::timer` + `hal::stm32h743::HardwareTimer`）
- 只做**时基**：`PSC = APB1 定时器时钟 / 1 MHz - 1`（运行期读 `D2CFGR` 换算），单次/周期、
  `counter()`、`period_ticks()`、`prescaler()`。
- **没有** PWM / 输出比较 / 输入捕获 / 编码器（不碰 `CCMR/CCER/CCR`）。
- **没有** NVIC/ISR 接线：`HardwareTimer::fires()` 是**轮询**语义（需要显式调 `poll_update()`
  才累加），两次轮询之间多次更新事件会折叠成 1 次。F4 的 `enable_interrupt()`/`set_callback()`
  在 H7 上**不存在**（不提供空壳）。

### 3.4 Clock（`hal::stm32h743::Stm32h743Clock`）
- `profile()` 全部由 `clock::info()` + `clock::timer_clocks()` 运行时读回换算
  （`sysclk/hclk/pclk1/pclk2/apb1_timer/apb2_timer`）。
- 时钟树本身仍是 **HSE 8 MHz → PLL1 → 64 MHz（失败回退 HSI 64 MHz）**；400 MHz VOS0 未验证。

## 4. 验证矩阵（本轮）

| 项目 | 结果 | 证据 |
| --- | --- | --- |
| H7 app 构建 | rc=0 | `docs/evidence/compile-logs/08-h743-app.log` |
| H7 selftest 构建 | rc=0 | `docs/evidence/compile-logs/09-h743-selftest.log` |
| H7 + storage-all 构建 | rc=0 | `docs/evidence/compile-logs/11-h743-storage-all.log` |
| H7 + cs-impl 构建 | rc=0 | `docs/evidence/compile-logs/13-h743-cs-impl.log` |
| 独立 Cargo 应用（依赖 H7 板） | rc=0 | `docs/evidence/compile-logs/14-standalone-app.log` |
| 串口/SPI 实际收发、波特率误差、SCK 频率、TIM 计数精度 | **NOT VERIFIED** | 无器件、无探针 |
| 引脚 AF 号（RM0433 表） | **NOT VERIFIED** | 无离线权威文件逐行比对，且真实接线未知 |

## 5. 未做（诚实清单）

1. H7 的 **DMA / EXTI / IWDG / ADC / RTC / PWM** 仍未实现（与 F4 的 PWM/ADC/RTC 一样）。
2. H7 串口/SPI 的**中断与 DMA**路径未实现；`fires()` 只有轮询语义。
3. H7 的 `XHH743` Board 只描述 I2C1（板级串口/SPI 接线未知，不虚构）。
4. 存储子系统在 H7 上现在**有 SPI 适配器可编译**（`hal::stm32h743::SpiDeviceCs` 满足
   `storage::nor::SpiNor` 的 `SpiDevice<u8>` 约束），但**没有**任何真实 NOR/TF 卡数据面证据；
   H7 上的存储验证仍只有内存介质（`RamNor`/`RamNand`/`SparseSectorDevice`）。
