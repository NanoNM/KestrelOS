# KestrelOS M2 Phase A：HAL & Platform 审计报告（M2-01/M2-02 交付）

> 日期：2026-12-22。基线：`refactor/architecture-m1` @ `08f2241`（M1.2 完成后）。
> 方法：逐文件静态审计（HAL 门面 `src/hal/`、STM32F4 平台 `src/platform/stm32f4*/`、HAL 适配器
> `src/hal/stm32f4.rs`、mock `src/hal/mock.rs`、arch NVIC `src/arch/armv7m/nvic.rs`、Kernel 时间/同步
> `src/kernel/{time,timer,sync,port}.rs`、板级 `boards/kestrel_f405/`），并与已有实机证据
> （`docs/evidence/f405-*`、`STATUS.md`）交叉核对。**只记录事实与差距；设计方案见
> [`m2-hal-platform-design.md`](m2-hal-platform-design.md)。**

## 0. 结论摘要（先看这一段）

| 维度 | 现状 | M2 判定 |
| --- | --- | --- |
| 分层 | HAL 门面/mock 不碰寄存器且不依赖 Board（`run.sh --check` 强制）；MCU 实现只在 `hal/stm32f4.rs` + `platform::stm32f4::*`；内核/arch 不依赖 HAL | 维持，不拆 Workspace |
| embedded-hal 1.0 | 已实现 `OutputPin`/`StatefulOutputPin`/`InputPin`、`SpiBus<u8>`、`SpiDevice<u8>`、`I2c<SevenBitAddress>`、`DelayNs`；串口/DMA/IRQ 无标准 trait → 自研 | 保持；补齐缺口而非换框架 |
| 同步 I/O | GPIO/SPI/I2C/UART 全部轮询阻塞；无中断驱动 I/O、无异步（Future）接口 | M2 增加中断驱动串口 RX/TX 与 DMA 外设传输；Future 明确不实现 |
| SPI | 仅 8 位、MSB first、软件 CS、无 DMA/中断；`transfer_byte` 固定 8 位；错误标志只读 DR 清 | 补 LSBFIRST/DFF 配置与能力校验；保留软件 CS；DMA 在 M2-04 接入 |
| I2C | 无 repeated START（`write`/`read` 各自 START…STOP）；无总线恢复；单字节读序列需重审 | 实现真 repeated START 的 `write_read` + 总线恢复；无从器件 → 数据相位仍 `NOT VERIFIED` |
| UART | 仅轮询 8N1；`enable_rx_irq` 只置位 RXNEIE+NVIC，**没有 handler/缓冲**；无 DMA；无 TX/RX 拆分 | 实现中断驱动 RX（环形缓冲）+ TX 中断；DMA 收发；拆分仍不实现（显式标注） |
| DMA | 只有 DMA2 MEM2MEM 阻塞拷贝；`configure()`/`wait_done()` 未被任何外设使用；固定 32 位、无 FIFO/循环/中止语义 | 增外设方向（USART1/SPI1，通道表约束）、中止/错误、对齐/CCM 校验；循环 DMA 明确未实现 |
| IRQ/EXTI | `Claim` 只做占用；handler 是 cortex-m-rt 的静态 `DefaultHandler` 向量；**无注册模型**；无 EXTI 驱动；无 ISR/task 上下文判别 | 新增向量分发器 + 固定槽位注册表（arch）+ `IrqLine` 安装/卸载（HAL）+ EXTI 驱动与 `ExtiInput` |
| Timer | 只有内核软件定时器（tick 驱动，回调在守护任务）与 SysTick；**无硬件定时器抽象**；仅有 DWT 忙等延时 | 新增 `hal::timer` 抽象 + TIM2..TIM5 平台驱动（1 µs 分辨率、单次/周期、溢出中断） |
| Clock/RCC | 时钟树固定 8 MHz HSE→PLL 168 MHz，带超时回退；各驱动**各自**内联开关 RCC 位；无外设时钟/复位模型、无定时器时钟换算 | 新增 `rcc`（使能/禁用/复位/读回）与定时器时钟换算；既有驱动改为走 `rcc` |
| PinMux | `gpio::init_alt` 只校验 `af <= 15`，**不校验该引脚是否支持该 AF / 该外设实例** | 新增每外设合法引脚表（`pinmux`），驱动 `init` 拒绝不支持的 `(instance,pin)` |
| 资源生命周期 | 句柄 `Drop` 只释放占用登记，不 deinit 外设；任务终止不跑 `Drop` → 占用泄漏到复位（M1.2 §14） | 新增显式 `close()`（deinit+释放）、平台 `deinit()`、任务终止回收钩子（`hal::reclaim`） |
| 验证 | F405 实机为最高优先级证据（断言数量与结论见 `STATUS.md` §5.1）；QEMU ARM / RISC-V 作共享内核回归；F407/H743 仅编译 | M2 每个新能力都加 F405 实机断言；无真实器件的结论一律 `NOT VERIFIED` |

## 1. HAL 接口清单与差距（M2-01）

行号指基线 `08f2241` 的文件内行号。状态列：✅ 已实现且有证据；🟡 已实现无实机数据证据；❌ 未实现。

### 1.1 GPIO

| 项 | 位置 | 现状 | M2 |
| --- | --- | --- | --- |
| `GpioOutput::new/into_input/set_high/set_low/toggle/is_set_high/is_set_low` | `src/hal/stm32f4.rs:48-131` | ✅ 实机（`m7.hal_stm32f4`）；`PinClaim` 占用、`!Copy` | 保持；`Drop` 释放登记（不变），新增 `close()` 恢复输入并释放 |
| `GpioInput::new/into_output/is_high/is_low` | `src/hal/stm32f4.rs:134-177` | ✅ 实机 | 同上 |
| `GpioOutput` 开漏输出 / 输出速度 | `src/platform/gpio.rs:79-93` | ❌ 仅推挽、无 OSPEEDR 配置 | 平台加 `init_output_open_drain`/速度参数（EXTI 不依赖）；HAL 仅需开漏时暴露 |
| 模拟模式 / `deinit`（恢复高阻） | `src/platform/gpio.rs` | ❌ `init_output/init_input/init_alt` 无对应关闭 | 加 `gpio::deinit(pin)`：MODER=00、PUPDR=00、清 AF 字段 |
| EXTI（引脚边沿中断） | — | ❌ | 新增 `platform::stm32f4::exti` + `hal::stm32f4::ExtiInput` |
| `MockPin` | `src/hal/mock.rs:26-121` | ✅ 双 ISA mock；不参与物理引脚位图 | 保持 |

差距结论：GPIO 基本 trait 完整；缺"关"路径与 EXTI。

### 1.2 SPI

| 项 | 位置 | 现状 | M2 |
| --- | --- | --- | --- |
| `spi::Config`（`div_log2,cpol,cpha,loopback`） | `src/platform/stm32f4/spi.rs:99-131` | 🟡 mode0/分频读回实机；CPOL/CPHA 仅寄存器写入、无实机数据 | 增 `bit_order`、`data_bits`（8/16）；4..=15 位拒绝（`Config`） |
| `Spi::init` | `spi.rs:174-213` | ✅ 实机；引脚 AF5 写死、不校验引脚是否支持 SPI 实例 | 加 `pinmux` 校验；加 `deinit()` |
| `transfer_byte` | `spi.rs:245-276` | ✅ 实机 8 位；错误时读 DR 清标志后返回 `Hardware`，**未等 BSY=0** | 16 位 `transfer_word`；错误后等待空闲（有界）+ 清 OVR；统一 `SpiError` |
| `Spi: SpiBus<u8>` | `src/hal/stm32f4.rs:186-261` | ✅ 实机；`read/write/transfer/transfer_in_place/flush` | 增 `SpiBus<u16>`（仅 `data_bits==16` 配置下成功，否则 `Err(Config)`） |
| `CsSpiDevice/SharedSpiBus/SharedSpiDevice` | `src/hal/spi.rs:36-371` | ✅ mock 错误路径/共享；F405 单任务交替事务 | 不变（M1.2 已评审）；CS 建立/保持时间由 `Operation::DelayNs` 表达，**无自动 setup/hold** |
| DMA | — | ❌ | `Spi::transfer_dma`（仅 SPI1；DMA2 stream2/3，ch3） |
| 中断驱动 SPI | — | ❌ 未实现（不在 M2 范围） | 明确标注 |
| `MockSpiBus` | `src/hal/mock.rs:127-210` | ✅ 双 ISA | 加位序/字宽 mock 语义支持（`word_bits`）以测驱动无关代码？否 —— mock 保持 8 位回环；位序/字宽由平台读回+内部环回验证 |

### 1.3 I2C

| 项 | 位置 | 现状 | M2 |
| --- | --- | --- | --- |
| `timing(pclk1,speed)` | `platform/stm32f4/i2c.rs:149-177` | ✅ 实机 `(210,43)/(35,13)` | 保持；只支持 100k/400k |
| `write(addr7,data)` | `i2c.rs:265-322` | 🟡 无器件 → `NoAck` 路径实机；数据相位 `NOT VERIFIED`；结尾 `STOP` 后调 `abort_stop` 再次写 STOP（冗余） | 重写为状态机式事务内核（START/地址/写/重START/读/STOP 统一） |
| `read(addr7,buf)` | `i2c.rs:325-389` | 🟡 同上；单字节读序列（清 ACK→STOP→RXNE）需按 RM0090 验证；末尾无条件写 STOP | 统一事务内核正确处理 1 字节 / 2 字节 / N 字节 / NACK 于最后字节 |
| repeated START | — | ❌（M1.2 §6 明确 `NOT IMPLEMENTED`） | `write_read(addr7, wr, rd)`：`START→addr(W)→wr…→Sr→addr(R)→rd…→STOP` |
| `I2c::transaction(ops)` | `hal/stm32f4.rs:322-350` | 🟡 逐条 `write`/`read`；`[Write,Read]` 是两段完整事务 | 合并相邻 `[Write,Read]`（同地址）为一次 `write_read`；其余保持顺序执行 |
| 总线恢复 | — | ❌（仅 `init` 里 SWRST） | `recover()`：SWRST 释放 + 9 个 SCL 脉冲 + STOP；`BUSY` 超时上限 |
| 错误/超时 | 全部自旋上限 2_000_000；`AF/BERR/ARLO/OVR` 处理；**无 TIMEOUT 标志检查** | 🟡 | 统一；错误路径保证清 AF + STOP + 等 BUSY=0；超时同样 STOP |
| `deinit` | — | ❌ | `PE=0`、释放引脚 |
| `SharedI2c`/`I2cDevice` | `src/hal/i2c.rs` | ✅ mock 实机混合 | 不变 |

现实约束：板上**无 I2C 从器件**（用户 2026-12-20 告知；`m7.i2c_bus_probe` 实测 `NoAck`）。因此无论
怎么实现，ACK 后的数据相位在 M2 内仍只能标 `NOT VERIFIED`；可验证的是配置、START→地址→NACK→STOP、
repeated START 的错误路径（第二次 START 前 NACK 即退出）、恢复后 `BUSY=0`/无残留标志。

### 1.4 UART

| 项 | 位置 | 现状 | M2 |
| --- | --- | --- | --- |
| `uart::init`（8N1、BRR、AF7） | `platform/stm32f4/uart.rs:128-161` | ✅ 实机 `m7.uart_config`；USART1 用 PA9/PA10 写死，未校验实例-引脚 | 加 `pinmux` 校验（USART1..3 各自合法引脚表） |
| `write_byte/flush/try_read_byte/read_byte_timeout/write` | `uart.rs:190-265` | ✅ 实机发送；错误（FE/NE/ORE/PE）时读 DR 丢弃并返回 `None`（**错误种类丢失**） | 保留轮询 API；新增错误计数/状态读回 |
| `enable_rx_irq/disable_rx_irq` | `uart.rs:268-282` | ❌ 只写 RXNEIE+NVIC，无 handler、无缓冲；M1.2 标记"未重构中断框架" | 由新的 arch handler 注册表承接：`Serial::enable_rx_interrupt()` 安装真实 ISR |
| 中断驱动 RX | — | ❌ | `hal::serial::RingBuffer`（SPSC、ISR 生产者/任务消费者、溢出计数）+ `Serial::try_read/read_timeout/available/overruns` |
| 中断驱动 TX | — | ❌ | `Serial::write_async`（固定 TX 环 + TXE 中断）+ `tx_pending/tx_flush` |
| DMA TX/RX | — | ❌ | `Serial::write_dma/read_dma/exchange_dma`（仅 USART1；DMA2 stream7/5，ch4；CR3 DMAT/DMAR） |
| TX/RX 拆分 | — | ❌（M1.2 §7） | **仍不实现**；明确标注；共享用"单串口任务"模式 |
| 半双工单线模式（`CR3.HDSEL`） | — | ❌ | 平台 `set_half_duplex`（内部 TX→RX 连通）：既是真实功能，也让中断/DMA 接收路径无需外部短接即可实机验证 |
| 其它帧格式（校验/停止位/流控/9 位） | — | ❌ | 明确不实现（仅 8N1） |
| `deinit` | — | ❌ | `CR1=0`（关 UE/TE/RE）、清 RXNEIE/TXEIE、释放引脚 |

### 1.5 DMA

| 项 | 位置 | 现状 | M2 |
| --- | --- | --- | --- |
| `StreamClaim` | `src/hal/dma.rs:26-76` | ✅ | 保持；`Drop` 释位 |
| `dma::mem_copy_words` | `platform/stm32f4/dma.rs:270-293` | ✅ F405 实机（`m7.dma_mem2mem`） | 保持 |
| `Stream::configure` | `dma.rs:199-236` | 🟡 仅 32 位、固定最高优先级、`TCIE` 恒置、`FCR=0`；无通道校验；无 PSIZE/MSIZE 选择 | 通用 `Config`（方向、宽度 8/16/32、循环、优先级、FIFO 开关）；通道 0..=7 校验 |
| 外设方向 | — | ❌ 无调用者、无验证 | USART1（TX ch4/s7、RX ch4/s5）与 SPI1（TX ch3/s3、RX ch3/s2）；HAL `Spi::transfer_dma`、`Serial::{write,read,exchange}_dma` |
| 中止 | — | 🟡 `disable()` 仅清 EN+标志，不等 EN 读 0 | `abort()`：清 EN → 等 EN=0（有界）→ 清全部标志 |
| 错误处理 | `wait_done` | 🟡 TEIF/FEIF/DMEIF → `Transfer(err)` + disable；无错误注入实测 | 保留 + 单测错误路径（可注入：非法配置/CCM 拒绝；TEIF 真实注入不可行 → 标注） |
| 缓冲区生命周期/对齐 | `MemCopy::copy_words` | 🟡 借用缓冲阻塞至完成；检查 CCM；**未检查对齐**（u32 切片天然 4 字节对齐） | 字节 DMA 用 `u8` 切片（无对齐要求）；16 位需 2 字节对齐（校验）；文档写明"缓冲须在调用期间有效、位于 DMA 可达 SRAM（非 CCM）、不可与栈重叠" |
| 中断驱动 DMA | — | ❌ | **不实现**（阻塞轮询完成）；评估结论写入设计文档 |
| 循环/双缓冲/FIFO/突发 | — | ❌ | 明确不实现 |

### 1.6 IRQ

| 项 | 位置 | 现状 | M2 |
| --- | --- | --- | --- |
| `hal::irq::Claim`、`IrqLine` | `src/hal/irq.rs`、`hal/stm32f4.rs:518-569` | ✅ F405 实机占用/使能/挂起读回 | 保持 API；`IrqLine` 增加 handler 安装/卸载；`Drop` 改为：disable IRQ + 卸 handler + 释放（安全关闭） |
| handler 注册 | — | ❌ 全部 240 条外部中断在链接期指向 cortex-m-rt `DefaultHandler` | `arch::armv7m::irq`：自建 `__INTERRUPTS` 向量（240×统一 trampoline）→ 读 `SCB.ICSR.VECTACTIVE` → 查固定槽位表（`AtomicUsize`）→ 调已注册 `fn()`；未注册回落 `DefaultHandler` |
| 生命周期 | — | ❌ | `IrqLine::install_handler(&mut self, fn()) -> Result<(),HalError>`：占用未释放前才可装；重复安装 `Err(Config)`；`IrqLine::Drop`/`disable` 保证不残留"已使能但无 handler" |
| 上下文边界 | — | ❌ 无判别 | `arch::armv7m::irq::in_isr()`（读 IPSR）；`kernel::port::in_isr()` 钩子；`BusLock::acquire` 在 ISR 中 `fail_fast`（协议错误），文档化 ISR 允许/禁止表 |
| 优先级 | `arch/armv7m/mod.rs:210 init_interrupt_priorities` | 🟡 内核保留优先级：SysTick/PendSV 特定值；外设 `enable_rx_irq` 写 `0x80` 绕过 | `IrqLine::set_priority` 校验不得高于内核保留阈值（低于数值 = 更高优先级）；返回 `Err(Config)` 拒绝；文档写清优先级分组假设 |
| EXTI | — | ❌ | 见 1.1 |
| `Controller` trait | `hal/irq.rs:92` | 仅 `MockIrq` 实现 | 保留为 mock 测试桩（M1.2 决策） |

### 1.7 Timer / Delay / Clock

| 项 | 位置 | 现状 | M2 |
| --- | --- | --- | --- |
| 内核软件定时器 | `kernel/timer.rs` | ✅（tick 驱动，守护任务回调，K6 实机/双 ISA） | 不改；文档明确"软件定时器 ≠ 硬件定时器" |
| SysTick | `arch/armv7m/mod.rs`、`platform/stm32f4.rs:161` | ✅ 1 kHz 调度节拍（tickless 可重编程） | 不改；M2-06 明确：SysTick 只属于调度节拍，不提供给应用的定时器抽象 |
| 硬件定时器 | — | ❌ | `platform::stm32f4::timer`（TIM2..TIM5，APB1 定时器时钟=PCLK1×2=84 MHz，PSC 固定为 `clk/1MHz-1` → 1 µs/计数）；单次（OPM）/周期、更新中断；ARR 宽度按实例（TIM2/TIM5 32 位，TIM3/TIM4 16 位）校验 |
| 统一 Timer 抽象 | — | ❌ | `hal::timer::{Timer, TimerMode}` trait + `hal::stm32f4::Timer`（占 `PeripheralKind::Timer` 实例 + IRQ Claim） |
| 定时器中断 → 回调 | — | ❌ | 通过 arch handler 注册表安装 `fn()`；HAL 计时 `fires()` 计数由权限…由适配器在 ISR 内自增（`fn()` 入口 = 适配器 trampoline，用户回调经 `set_callback(fn())` 可选） |
| DWT 延时 | `hal/stm32f4.rs:436-461` | ✅ 实机 ±10% | 保持；`MockDelay` 仅累计 ns |
| 时钟树初始化/回退 | `clock.rs:203-285` | ✅ F405 实机 `m7.clock_tree_hse_pll`（含 HSI 回退探针） | 保持；`enter_hsi_fallback` 后 `APB` 分频仍为 /4,/2（实际 pclk1=4 MHz、pclk2=8 MHz），`info()` 已按 CFGR 读回，文档写明回退态外设频率随之下降 |
| 定时器时钟换算 | — | ❌ | `clock::timer_clocks()`：APB1/APB2 预分频 ≠1 → ×2；否则 ×1 |
| RCC 外设时钟模型 | 各驱动内联 | 🟡 各自读改写 `RCC_*ENR`，无禁用/复位 | `platform::stm32f4::rcc`：`Peripheral` 枚举 → `enable/disable/reset/is_enabled`；既有驱动改用它 |
| HAL Clock 抽象 | — | ❌ | `hal::clock::Clock` trait（`sysclk_hz/hclk_hz/pclk1_hz/pclk2_hz/timer_clock_hz`）+ `Stm32f4Clock` |

### 1.8 接口命名、错误类型、初始化语义（M2-01 统一规则）

| 规则 | 内容 |
| --- | --- |
| 构造命名 | `X::claim(resource) -> Result<X, HalError>`：**只做占用**（Board/IRQ/DMA stream）；`X::init(resource, config) -> Result<X, HalError>`：占用 + 配置硬件；`X::new(resource)`：不占共享登记表的纯对象（如 `DwtDelay`、`SharedSpiBus::new`、`GpioOutput/GpioInput::new` 例外：`new` 已含占用与初始化，保留 M1.2 名称不变） |
| 关闭 | 新增 `X::close(self) -> Result<(), HalError>`：**显式 deinit 硬件（外设禁用、引脚恢复高阻/输入）+ 释放占用**。`Drop` 语义保持 M1.2 的保守规则（只释放占用登记，不碰硬件），以免在析构里做可能影响其它用户的操作；文档明确"要归还硬件请调用 `close()`" |
| 错误类型 | 全 HAL 统一 `HalError { Busy, Timeout, NoAck, Bus, Config, Unsupported, Overrun }`（新增 `Overrun` 用于串口/SPI 溢出）；各标准 trait 的 `kind()` 映射逐项写清（`Timeout→SpiErrorKind::Other` 而非 `Overrun`；`Overrun→Overrun`；`NoAck→I2cErrorKind::NoAcknowledge`） |
| 初始化语义 | 所有 `init` 成功返回即硬件可用的唯一所有者；失败不留下部分占用（`PinClaim`/`PeripheralClaim` 先于寄存器配置，失败路径由 Drop 自动回滚）；重复初始化同一实例/引脚同时存活 → `Err(Config)` |
| 阻塞/同步边界 | 轮询接口一律 `&mut self`、有界自旋上限（超时返回 `Err(Timeout)`，不永久自旋）；中断驱动接口以 `enable_*_interrupt()` 显式开启、ISR 只做有界无阻塞动作（读 DR、入环、计数）；DMA 接口阻塞至完成或超时（借用缓冲期间不可并发访问）；**async/Future：不提供，`NOT IMPLEMENTED`** |
| HAL vs Platform 分工 | HAL（`src/hal/{timer,serial,dma,irq,clock,pin,lock,spi,i2c,reclaim}.rs`）：平台无关 trait、组合层（CS、共享总线、环形缓冲、占用登记、回收登记）、错误类型；Platform（`src/platform/stm32f4/*`）：寄存器映射、时钟/复位、引脚复用合法性、外设状态机、ISR 入口函数；HAL 适配器（`src/hal/stm32f4.rs`）：把平台驱动包成 trait 对象并接入占用/回收登记。HAL 不得依赖 Board（已由 `run.sh --check` 强制） |

## 2. STM32F405 平台审计（M2-02）

### 2.1 已具备的寄存器级能力（基线）

| 模块 | 文件 | 关键寄存器/事实 | 时钟依赖 | deinit |
| --- | --- | --- | --- | --- |
| GPIO | `platform/gpio.rs` + `stm32f4.rs::resolve` | MODER/OTYPER/PUPDR/IDR/ODR/BSRR/AFR | RCC_AHB1ENR bit0..8 | ❌ |
| RCC/Clock | `platform/stm32f4/clock.rs` | RCC_CR/PLLCFGR/CFGR/CSR；FLASH_ACR；HSE=8 MHz→PLL 336/2=168 MHz，AHB/1、APB1/4=42 MHz、APB2/2=84 MHz | — | ❌（有意：时钟不关） |
| SPI1/2/3 | `platform/stm32f4/spi.rs` | CR1/CR2/SR/DR；SSM+SSI 软件从选；AF5 | SPI1 APB2ENR bit12；SPI2/3 APB1ENR bit14/15 | ❌ |
| I2C1/2/3 | `platform/stm32f4/i2c.rs` | CR1/CR2/DR/SR1/SR2/CCR/TRISE；AF4 开漏+上拉 | APB1ENR bit21/22/23 | ❌ |
| USART1/2/3 | `platform/stm32f4/uart.rs` | SR/DR/BRR/CR1/CR2/CR3；8N1；AF7 | USART1 APB2ENR bit4；USART2/3 APB1ENR bit17/18 | ❌ |
| DMA1/2 | `platform/stm32f4/dma.rs` | LISR/HISR/LIFCR/HIFCR + stream CR/NDTR/PAR/M0AR/FCR | AHB1ENR bit21/22 | 部分（disable） |
| IWDG | `platform/stm32f4/iwdg.rs` | KR/PR/RLR/SR；RCC_CSR 复位原因 | LSI | 不可停（硬件特性） |
| NVIC | `arch/armv7m/nvic.rs` | ISER/ICER/ISPR/ICPR/IABR/IPR | — | — |
| SysTick/DWT | `arch/armv7m/{mod,cpu}.rs` | SYST 1 kHz；DWT CYCCNT | — | — |
| RTT | `src/rtt.rs` | SWD RTT 控制台 | — | — |

### 2.2 硬件限制（不得被 HAL 隐藏）

1. **无硬件 CS 管理**：SPI 仅用软件 NSS（SSM/SSI）；CS 建立/保持时间只能由软件 `DelayNs`/GPIO 保证。
2. **SPI 半双工内部环回仅用于验证移位通路**；真实全双工通路的证明需要外部 MISO 激励或短接（现有 `spi-loopback-wired` feature）。
3. **USART 只有 1 字节 RDR + 移位寄存器**：连续接收必须靠中断/DMA 及时取走，否则 ORE；轮询逐字节收发会丢后续字节。无内部环回模式，但 **HDSEL 单线半双工模式下 RX 内部连到 TX**（RM0090 §30.3.5），可用于无外部短接的自收验证。
4. **I2C 无从器件**：ACK 之后的数据相位在 M2 内不可实机验证。
5. **DMA 不能访问 CCM（`0x1000_0000..0x1001_0000`）**；RTT 缓冲与启动栈位于 CCM。
6. **DMA 外设请求映射固定**：USART1_TX=DMA2 Stream7 Ch4、USART1_RX=DMA2 Stream5 Ch4；SPI1_TX=DMA2 Stream3 Ch3、SPI1_RX=DMA2 Stream2 Ch3（RM0090 Table 42/43）。用错通道会静默无请求 → 驱动必须写死合法映射并拒绝其它组合。
7. **NVIC 优先级**：内核保留 SysTick/PendSV 等系统异常优先级；外设中断优先级不得高于它们（见 `arch/armv7m/mod.rs::init_interrupt_priorities`）。
8. **定时器时钟**：APB 预分频 ≠1 时定时器时钟 = 2×PCLK；当前 APB1/4 → TIM2..7 时钟 84 MHz，APB2/2 → TIM1/8..11 时钟 168 MHz。
9. **EXTI 线 ↔ 引脚号绑定**：`EXTIx` 只能接 `P?x` 同号引脚（通过 SYSCFG_EXTICR 选端口）；IRQ 号为 0..4→6..10、5..9→23、10..15→40。
10. **任务终止不运行析构**（内核语义，M1.2 §14）：资源回收只能靠内核钩子显式完成，不能依赖 `Drop`。

### 2.3 本轮发现的缺陷/不一致（将修）

| # | 位置 | 问题 | 处置 |
| --- | --- | --- | --- |
| P1 | `platform/stm32f4/{uart,spi,i2c}.rs::init` | 不校验 `(instance, pin)` 是否是该外设的合法复用引脚；任意引脚都能被写成 AF 却不会工作 | `pinmux` 表 + 拒绝 `Err(Pin/Config)` |
| P2 | 各驱动 `enable_*_clock` | 直接读改写 RCC 位、重复代码、只开不关 | `rcc` 模块统一 |
| P3 | `i2c::write/read` | 结尾重复 STOP、单字节读序列需按手册重写、无恢复 | 事务内核重写 |
| P4 | `spi::transfer_byte` | 错误返回前不等 BSY、不清 OVR；16 位/位序缺失 | 修正 + 扩展 |
| P5 | `uart::read_byte_timeout` | 错误标志只丢弃字节，调用方无法区分 ORE/FE/NE/PE | ISR 计数 + 状态 API（轮询仍返回 None） |
| P6 | `hal/stm32f4.rs::Serial::write` | 部分写入（`n>0` 但 `n<buf.len()`）时不报错，调用方需自行检查 `Ok(n)`（与 trait 语义一致但易误用） | 文档写明；不改签名 |
| P7 | `hal/stm32f4.rs::Spi::transfer` | `read.len() > write.len()` 时以 0xFF 填充（符合 trait 契约：多出的读字节写 0xFF）✔；`write.len() > read.len()` 时多出的写字节被忽略 | 保持标准语义 |
| P8 | `hal/irq.rs` 占用登记与真实向量无关联 | 见 1.6 | 注册表 + `IrqLine` 自动使能/卸载绑定 |

## 3. 验证基线（M2 开工前）

- F405 实机 release 自测：全部通过（断言数量与结论见 `STATUS.md` §5.1 的权威记录；原始日志 `docs/evidence/f405-release-selftest-49-ownership-2026-12-22.log`），`--app` 运行成功。
- QEMU ARM debug 自测全部通过（含三项纯度检查）；QEMU RISC-V 回归通过；F407/H743 本轮仅编译。数字见 `STATUS.md` §3/§4/§5。
- 本机 J-Link 可用（`probe-rs list` → `1366:0101:000000123456`）；F405 板只确认有 LED1/LED2/按键、无外部短接/从器件假设。
- M2 的每一类新能力都需要：F405 实机断言（进 `src/selftest.rs`，单独 tally 项 → 数字只写 STATUS.md）、原始日志入 `docs/evidence/`、结果绑定源码 commit 写入 `docs/evidence/results.jsonl`。

## 4. M2 范围与明确不做

**做**：IRQ handler 注册/生命周期/上下文边界、EXTI、硬件 Timer 抽象+驱动、RCC/Clock 模型+pinmux、UART 中断驱动 RX/TX+环形缓冲、USART1/SPI1 的 DMA 外设方向、I2C repeated START+恢复、SPI 位序/位宽、外设 `deinit/close`、任务终止资源回收、双任务共享总线并发验证、审计/设计/验证文档。

**不做（M2 内不实现，文档如实标注）**：SMP、异步（Future）I/O、UART TX/RX 拆分、SPI 中断驱动、循环/双缓冲/FIFO/突发 DMA、DMA 完成中断驱动的异步传输、I2C 从器件数据相位实机验证（硬件不存在）、SPI 真实外部从器件（Flash/IMU…）、PWM/输入捕获/输出比较（仅预留 Timer 基础）、H743 HAL、Cargo Workspace 拆分、动态分配、重写内核/调度器。

## 5. 实施后回填（2026-12-22，M2 收尾）

本审计是 **Phase A 基线快照**（基线 `08f2241`），行号与"现状"列不在实施后改写。实施结果与实测结论以
[`m2-hal-platform-design.md`](m2-hal-platform-design.md)（定稿 §0 评审落实、§9 API 表、§10 验证、§12 风险）、
[`m2-07-platform-organization.md`](m2-07-platform-organization.md)、
[`m2-08-verification-system.md`](m2-08-verification-system.md)（结论分级、外设实现清单、可达矩阵）为准。与审计预期**不同**的实测事实（必须按实测口径引用）：

1. SPI `BIDIMODE/BIDIOE` 单线双向在 F405/F407 上**不会**把发送内部回送给接收（`Err(Timeout)`）→ 不能用内部环回验证 SPI 数据。
2. SPI `CR2.DS` 位在 F4 上写后读回 0（无效）；16 位帧仅由 `CR1.DFF=1` 决定，DS 字段不作为能力依据。
3. 外设方向 DMA（USART1/SPI1）数据面在 F405/F407 实机**未通过**（USART1 TX 流 `TCIF` 不置位 → `Err(Timeout)`；SPI1 `transfer_dma` → `Err(Bus)`，TX `TEIF`）→ 标 NOT VERIFIED，暂缓；已实机通过的只有流管理（配置/使能/中止/拒绝/清理）与 MEM2MEM。
4. I2C 无真实从器件 → repeated START 成功后的数据相位 NOT VERIFIED；已实机通过的是 NACK 路径、`recover()` 寄存器恢复与关闭/重开。
5. EXTI 仅以 `SWIER` 软件触发实机验证；真实引脚边沿 NOT VERIFIED。
6. 平台 `in_isr` 钩子：STM32F4 与 QEMU 一开始就装；**STM32H743 `init()` 实施时遗漏，收尾复检发现并修复（提交 `d6e98bb`）**——这是审计中"无上下文判别"风险在新增平台上的真实复发，已写入 `m2-07` §5 的新平台接入检查单。
