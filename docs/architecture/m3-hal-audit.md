# M3-0 HAL 成熟度审计（HAL Maturity Audit）

> 日期：2026-12-23 ｜ 状态：审计结论 ｜ 基线：`refactor/architecture-m1` @ `4e9397e`
> 被测源码提交：`d6e98bb`。证据来源同 `docs/architecture/m3-kernel-audit.md`（F405 release 57/57）。
> 审计范围：`src/hal/`、`src/platform/`、`boards/`、`drivers/`、`applications/`。

## 1. 外设能力审计表

| 外设/能力 | 状态 | 源码位置 | 验证证据 | 配置缺口 / 未验证项 |
| --- | --- | --- | --- | --- |
| GPIO | 已实现且验证 | `src/platform/gpio.rs`（`init_output`/`init_input(Pull)`/`init_alt`/`init_output_open_drain`/`set_speed`/`deinit`）；`src/hal/pin.rs`（`GpioOutput`/`GpioInput`/占用登记）；`src/hal/stm32f4.rs` | `m7.gpio_alt_and_nvic`、`m2.resource_lifecycle`、`hal.mock_traits` | 无统一 `GpioConfig` 结构；复用走 `init_alt(pin, af, drive, pull)` 底层原语 |
| UART | 基础 + RX 中断环 + TX 队列已实现且验证；**仅 8N1** | `src/platform/stm32f4/uart.rs`（BRR/轮询/中断事件）、`src/hal/serial.rs`（`Read`/`Write`/`RingBuffer`）、`src/hal/stm32f4.rs`（`Serial`：`enable_rx_interrupt`/`queue_write`/`try_read`/`available`/DMA） | `m7.uart_config`、`m7.uart_loopback`、`m2.uart_irq_ring` | 无校验/数据位/停止位配置（仓库无 `data_bits`/`stop_bits`/`parity` 配置项）；USART1 DMA 数据面 NOT VERIFIED（TX TCIF 不置位）；USART 仅 8N1 |
| SPI | 配置与帧已实现且验证 | `src/platform/stm32f4/spi.rs`（`Config{div_log2,cpol,cpha,loopback,bit_order,data_bits}`；`transfer_word`/`transfer_in_place`/`transfer_dma`/`recover_error`）、`src/hal/spi.rs`（`CsSpiDevice`/`SharedSpiBus`/`SharedSpiDevice`） | `m7.spi_config`、`m2.spi_config_and_frames`、`m2.shared_bus_concurrency`、`hal.mock_traits` | SPI 数据面 NOT VERIFIED（无外部从设备；内部自环不可行）；SPI1 DMA 数据面 NOT VERIFIED（`Err(Bus)` TEIF）；无中断模式；位宽限 8/16 |
| I2C | 事务与错误恢复已实现；数据相位 NOT VERIFIED | `src/platform/stm32f4/i2c.rs`（`start_addr`/`write_bytes`/`read_bytes`/`write_read`/`recover` SWRST）、`src/hal/i2c.rs`（`SharedI2c`、`should_merge_write_read`）、`src/hal/stm32f4.rs`（`I2c`） | `m7.i2c_bus_probe`、`m2.i2c_repeated_start_recover`、`m2.shared_bus_concurrency` | 仅 7 位地址；无 9 脉冲总线恢复；总线上无从设备 → 读写事务均 `NoAck`（数据相位、repeated-START 成功路径 NOT VERIFIED） |
| Timer | oneshot/periodic 已实现且验证 | `src/hal/timer.rs`（`Timer` trait：`start_oneshot`/`start_periodic`/`stop`/`is_running`/`fires`/`counter`）、`src/hal/stm32f4.rs`（`HardwareTimer`）、`src/platform/stm32f4/timer.rs`（TIM2..5） | `m2.timer_oneshot_periodic` | **PWM / 输入捕获 未实现**（trait 只描述时基；无通道/CCR API） |
| DMA | stream 管理与内存搬运已实现且验证 | `src/hal/dma.rs`（`StreamClaim`/`MemCopy`）、`src/hal/stm32f4.rs`（`DmaMem2Mem`、外设 DMA）、`src/platform/stm32f4/dma.rs`（`Stream::configure_ex`/`abort`） | `m7.dma_mem2mem`、`m2.dma_stream_management` | 外设方向 DMA 数据面 NOT VERIFIED（仅诊断字段，不判定）；无中断驱动的完成/回调 |
| IRQ | 已实现且验证 | `src/hal/irq.rs`（`Claim`/`Controller`）、`src/hal/stm32f4.rs`（`IrqLine`：`claim`/`install_handler`/`enable`/`set_priority`）、`src/arch/armv7m/irq.rs` | `m2.irq_registry_and_exti`、`m7.gpio_alt_and_nvic`、`m2.resource_lifecycle` | 优先级 `>= 0x80` 是软件策略（arch/HAL 强制，硬件不强制）；无中断嵌套深度诊断 |
| 资源生命周期 | 已实现且验证 | `src/hal/pin.rs`（`PERIPHERAL_CLAIMED`）、`src/hal/reclaim.rs`（`Tracked`/`sweep`/`install`）、`src/hal/lock.rs`、各句柄 `Drop`/`close()` | `m2.resource_lifecycle`、`m2.shared_bus_concurrency` | 回收表上限 32；仅任务上下文创建的独占句柄可回收；共享总线构造时 disarm；terminate 不跑 Drop |
| 错误/阻塞语义 | 部分统一 | `src/hal/mod.rs`（`HalError` 统一枚举 + 各 trait 错误映射） | `hal.mock_traits`、各外设断言 | **语义不统一**：所有等待是有界自旋（`spin_limit`），而 `serial::Read` 文档写"阻塞读"（`src/hal/serial.rs:68-72`）；无统一超时配置；`spin_limit` 默认 `2_000_000`（`src/hal/stm32f4.rs:1084`） |

## 2. 外设配置分散现状（M3-1 的直接对象）

当前要配置一个外设，需要跨 5 类位置：

```text
boards/kestrel_f405/pins.rs          引脚常量（PB/PA…）
boards/kestrel_f405/peripherals.rs   实例 + 引脚分组（UartPins/SpiPins/I2cPins）
boards/kestrel_f405/mod.rs           资源包装 into_serial/into_bus/into_device/into_i2c…
boards/kestrel_f405/config.rs        能力布尔（has_usart1/has_spi1/has_i2c1…）
src/platform/stm32f4/pinmux.rs       引脚复用合法性表（(实例, 引脚) → 是否合法）
src/platform/stm32f4/uart.rs:161-162 AF7 硬编码（init_alt(...,7,...)）
src/platform/stm32f4/spi.rs:217-219  AF5 硬编码
src/platform/stm32f4/i2c.rs:173-174  AF4 硬编码
src/hal/stm32f4.rs                    HAL 适配器构造参数（baud/config/speed_hz）
```

重复与散落：

| 编号 | 问题 | 位置 | 影响 |
| --- | --- | --- | --- |
| H1 | 能力布尔与 `BOARD_PERIPHERALS` 表重复表达同一事实 | `boards/kestrel_f405/config.rs` vs `peripherals.rs` | 两处可互相矛盾 |
| H2 | AF 号在 pinmux 注释/表与各外设驱动里重复（7/5/4） | `pinmux.rs`、`uart.rs`、`spi.rs`、`i2c.rs` | 改引脚映射需改多处 |
| H3 | 同类外设构造参数继续散落在板级包装与 HAL | `boards/kestrel_f405/mod.rs`、`src/hal/stm32f4.rs` | 开发者无法在一个入口看到完整配置 |
| H4 | 驱动层只有一个 mock 示例；无设备访问模型文档 | `drivers/official/jedec_id.rs` | M3-4 要建通用设备访问模型 |
| H5 | 巨型单文件 | `src/hal/stm32f4.rs`（78.8KB）、`src/selftest.rs`（238KB） | 维护/审查成本（非违规） |

## 3. 未验证项（NOT VERIFIED，沿用 M2 结论）

- SPI 数据面；SPI1 DMA 数据面（TEIF/`Err(Bus)`）；USART1 DMA 数据面（TX TCIF 不置位）；I2C 数据相位（含 repeated-START 成功路径、read_bytes 1/2/N）；EXTI 真实引脚边沿；CS/SCK 时序（无逻辑分析仪）；H743 的 M2 能力（无板可跑）。
- 以上均在 M3 中不得改写为已通过，除非拿到真实硬件证据。

## 4. 结论

HAL 已覆盖 M2 要求的基础访问接口与资源生命周期（有 F405 实机断言），但**配置入口分散、阻塞语义不统一、Timer 缺 PWM/捕获、UART 仅 8N1、DMA 生命周期偏管理级**。
M3-1 先做配置规整化（单一外设事实来源 + 配置结构体），M3-3 再做阻塞语义收敛与 UART/DMA 能力完善，M3-4 再做设备访问模型与首个真实驱动。
