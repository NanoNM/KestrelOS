# KestrelOS M1.2 资源所有权审计（Phase A，现状基线）

> 日期：2026-12-22。分支 `refactor/architecture-m1`，基线 HEAD `1505762`（M1.1 收尾，已推送）。
> 本文只陈述**当前代码事实**（按文件:行核对），是 [m1-2-ownership-design.md](m1-2-ownership-design.md) 的输入。
> 结论先说：目前**没有**任何所有权机制——Board、GPIO、SPI/I2C/UART、DMA、IRQ 的句柄都可以复制或重复构造。
> M1.1 的 [resource-ownership.md](resource-ownership.md) 已列出问题；本文把它们落到具体行号、调用路径与并发场景。

## 1. 硬件资源清单（按 Board）

| 资源 | 物理资源（F405） | Board 暴露方式 | HAL 句柄类型 | 备注 |
| --- | --- | --- | --- | --- |
| LED1 | PB12 推挽输出，低有效（`boards/kestrel_f405/pins.rs:10`） | `Board.leds.led1` + `Board::led_output()`（`mod.rs:138`） | `hal::stm32f4::GpioPin`（`HalPin`） | 每次调用都 `init_output` 并写初始电平 |
| LED2 | PB13（`pins.rs:12`） | `Board.leds.led2` + `Board::led_output()` | 同上 | 同上 |
| BUTTON | PD8 上拉输入（`pins.rs:14`） | `Board.button` + `Board::button_input()`（`mod.rs:143`） | 同上（同一类型同时可输入/输出） | 每次调用都 `init_input` |
| USART1 | PA9 TX / PA10 RX，AF7（`pins.rs:17-20`） | `Board.peripherals.usart1`（`peripherals.rs:12`） | `hal::stm32f4::Serial`（`stm32f4.rs:246`） | 轮询阻塞；TX/RX 一体 |
| SPI1 | PA5 SCK / PA6 MISO / PA7 MOSI，AF5（`pins.rs:23-28`） | `Board.peripherals.spi1`（`peripherals.rs:23`） | `hal::stm32f4::Spi`（`stm32f4.rs:101`） | 总线 |
| SPI1 片选 | PA4 推挽输出，低有效（`pins.rs:30`） | `SpiPins.cs`（`peripherals.rs:33`） | `hal::stm32f4::GpioPin`（交给 `CsSpiDevice`） | 软件片选；`spi_device()` 自己 `GpioPin::output(cs,true)`（`stm32f4.rs:177`） |
| I2C1 | PB6 SCL / PB7 SDA，AF4 开漏+上拉（`pins.rs:33-36`） | `Board.peripherals.i2c1`（`peripherals.rs:38`） | `hal::stm32f4::I2c`（`stm32f4.rs:185`） | 总线上无器件（`has_i2c_devices=false`） |
| DMA2 stream 0..7 | DMA2 控制器（仅 MEM2MEM 已实现） | **Board 未描述**；应用/测试直接 `DmaMem2Mem::new(index)`（`stm32f4.rs:357`） | `hal::stm32f4::DmaMem2Mem`（`stm32f4.rs:351`） | 只有阻塞式内存到内存拷贝 |
| NVIC 中断线 | cortex-m4 NVIC（IRQ 0..） | **Board 未描述**；直接 `Nvic` 单元结构体（`stm32f4.rs:386`）或 `arch::armv7m::nvic::*` | `hal::stm32f4::Nvic` | 无 handler 注册表；IRQ 37 = USART1 |
| 控制台 RTT | SEGGER RTT（SWD） | 不属于 Board API（平台事实） | 不属于本次范围 | 不计入资源所有权 |

QEMU mock 板（`boards/qemu_mock/mod.rs`）：只有 LED×2 + BUTTON 的 `hal::mock::MockPin`（纯内存状态，**不是硬件**）；没有
USART/SPI/I2C/DMA/IRQ 资源。mock 的 SPI/I2C/UART/DMA/IRQ 测试桩由自测直接构造（`src/selftest.rs:2171-2337`）。

## 2. Copy / Clone 清单

| 类型 | 定义位置 | 当前派生 | 是否携带硬件资源 | 风险 |
| --- | --- | --- | --- | --- |
| `Board`（F405） | `boards/kestrel_f405/mod.rs:79-80` | `Clone, Copy` | 是（全部板级资源描述） | 复制即绕过唯一性；`Board::take()` 每次都成功 |
| `Led` / `Button` / `Leds` | `boards/kestrel_f405/mod.rs:49-74` | `Clone, Copy` | 是（引脚描述） | 同一引脚可被多次 `led_output()` |
| `BoardPeripherals` / `UartPins` / `SpiPins` / `I2cPins` | `boards/kestrel_f405/peripherals.rs:11-56` | `Clone, Copy` | 是（外设实例+引脚） | 可把同一 USART1/SPI1/I2C1 描述复制给多个所有者 |
| `BoardPins` | `pins.rs:36-37` | `Clone, Copy` | 否（单元占位） | 无（文档分组用） |
| `BoardConfig` | `config.rs:7-8` | `Clone, Copy` | 否（值快照） | 无 |
| `Board` / `Led` / `Button` / `Leds`（qemu mock） | `boards/qemu_mock/mod.rs:22-54` | `Clone, Copy` | 是（mock 电平模型） | 与 F405 同构；仿真下多个独立副本掩盖真实重复获取 |
| `hal::stm32f4::GpioPin` | `src/hal/stm32f4.rs:27-30` | `Clone, Copy` | 是（物理引脚） | 复制出多个"所有者"；同一类型同时实现输入/输出 trait |
| `hal::stm32f4::Spi` | `stm32f4.rs:100-103` | `Clone, Copy` | 是（SPI1 总线） | **核心问题**：`spi_device(bus, cs)` 消费一个副本后原副本仍可用；多个 Device 各持一份 `Spi` 副本，互不知道对方存在 |
| `hal::stm32f4::I2c` | `stm32f4.rs:184-187` | `Clone, Copy` | 是（I2C1 总线） | 复制出多个总线访问者 |
| `hal::stm32f4::Serial` | `stm32f4.rs:245-250` | `Clone, Copy` | 是（USART1） | 复制后可重复 `init` 重置 CR1/BRR |
| `hal::stm32f4::DmaMem2Mem` | `stm32f4.rs:350-353` | `Clone, Copy` | 是（DMA2 stream） | 同一 stream 两个句柄并发 `disable()/configure()` |
| `hal::stm32f4::Nvic` | `stm32f4.rs:385-386` | `Debug, Clone, Copy` | 是（全局 NVIC） | 复制无成本，但本身是 unit 结构体，任意代码可直接构造 |
| `hal::stm32f4::DwtDelay` | `stm32f4.rs:317-319` | `Debug, Clone, Copy` | 否（无状态延时器） | 无（可保留 Copy） |
| `hal::mock::MockPin` | `src/hal/mock.rs:21-27` | `Debug, Clone, Copy, PartialEq, Eq` | 模拟引脚状态（电平+历史） | 复制即产生独立状态副本，掩盖"同一引脚"语义（`history()` 各看各的） |
| `hal::mock::MockDelay` / `MockDma` / `MockIrq` | `mock.rs:322,340,364` | `Clone, Copy` | 测试桩状态 | 测试内可接受；但 `MockIrq` 作为"中断控制器句柄"复制会掩盖 IRQ 占用规则 |
| `hal::mock::{MockSpiBus, MockI2c, MockUart}` | `mock.rs:112,194,260` | 仅 `Debug`（非 Copy） | 测试桩 | 语义正确；M1.2 增加共享总线包装测试 |
| `hal::CsStats` / `hal::HalError` / `serial::ErrorKind` / `JedecId` | `spi.rs:26`, `mod.rs:74`, `serial.rs:10`, `jedec_id.rs:18` | Copy | 否（值/错误/诊断） | 无（保留） |
| `platform::stm32f4::spi::Spi` | `src/platform/stm32f4/spi.rs:129-131` | `Clone, Copy` | 是（寄存器视图） | HAL 的 Copy 根源；平台内部句柄同样可被复制 |
| `platform::stm32f4::i2c::I2c` | `src/platform/stm32f4/i2c.rs:105-107` | `Clone, Copy` | 是 | 同上 |
| `platform::stm32f4::uart::Uart` | `src/platform/stm32f4/uart.rs:95-97` | `Clone, Copy` | 是 | 同上 |
| `platform::stm32f4::dma::Stream` | `src/platform/stm32f4/dma.rs:84-86` | `Clone, Copy` | 是（DMA stream） | 同上；`mem_copy_words(stream,..)` 按值拿流 |
| `platform::*::Instance` / `Config` / `Probe` / `Pin` / `PinMap` / `Pull` / `AltDrive` / 错误枚举 | `platform/...` | Copy | 否（标识符/配置/值） | 无（保留 Copy） |
| `TaskEntry` 参数 `*mut u8`、内核 TCB | `src/tasks.rs:73` | 原始指针 | 可携带任意资源指针 | 无类型/生命周期检查；目前 my_led 传 `null_mut()` |

`drivers/official/jedec_id.rs` 不持有任何资源（只借用 `&mut D: SpiDevice`），`JedecId` 是值类型；Driver 层本身无 Copy 句柄问题。
`applications/examples/my_led.rs:22` 的 `static BUTTON_FLG: AtomicBool` 是纯共享标志（非硬件资源），保留。

## 3. 初始化入口（哪些函数会写寄存器 / 改硬件状态）

| 层 | 入口 | 做了什么 | 重复调用后果 |
| --- | --- | --- | --- |
| Board | `Board::take()`（`kestrel_f405/mod.rs:95`，`const fn`） | 打包常量描述 | 每次都返回完整副本（**无任何限制**） |
| Board | `Board::led_output(led)`（`mod.rs:138`） | `GpioPin::output(led.pin, led.active_low)` → `gpio::init_output` + `gpio::write` | 再次调用同一 LED：MODER/PUPDR 被重写、输出被重置为熄灭电平 |
| Board | `Board::button_input(button)`（`mod.rs:143`） | `GpioPin::input(pin, Pull::Up)` → `gpio::init_input` | 再次调用重置上下拉/模式 |
| HAL F405 | `GpioPin::output/input`（`stm32f4.rs:38,46`） | 平台 GPIO 初始化 | 任意调用方可对任意 `Pin` 重复初始化；`GpioPin::new(pin)`（`stm32f4.rs:34`）甚至不初始化就能得到"可读写"句柄 |
| HAL F405 | `Spi::init(...)`（`stm32f4.rs:107`） | `platform::spi::init`：写 SCK/MISO/MOSI 为 AF5，开 SPI1 时钟，写 CR1/CR2 | 第二次 `init` 直接 `wr(base,0)` 清 CR1，正在使用的外设配置被重置 |
| HAL F405 | `I2c::init(...)`（`stm32f4.rs:191`） | `platform::i2c::init`：AF4 开漏+上拉、写 CR1/CR2/CCR/TRISE | 重复初始化重置时序寄存器 |
| HAL F405 | `Serial::init(...)`（`stm32f4.rs:254`） | `platform::uart::init`：AF7、写 CR1/BRR | 重复初始化重置波特率与使能位 |
| HAL F405 | `spi_device(bus, cs_pin)`（`stm32f4.rs:177`） | `GpioPin::output(cs_pin,true)` + `CsSpiDevice::new(bus,cs,DwtDelay)` | 可对同一 `cs_pin` 多次组合出多个 Device（各持一份 Bus 副本） |
| HAL F405 | `DmaMem2Mem::new(index)`（`stm32f4.rs:357`） | 只做 `Stream::new(Dma2,index)` 范围检查；真正写寄存器在 `copy_words` | 同一 stream 可取任意多个句柄，各自 `disable()/configure()` |
| HAL F405 | `Nvic`（unit） | 即 `arch::armv7m::nvic::enable/disable/set_pending/...` | 无占用记录；任意代码可开关/挂起任意 IRQ |
| HAL mock | `MockPin::output/input`、`MockIrq::new`、`MockDma::default` | 创建一个独立的内存状态对象 | 每次都是新对象，没有"同一物理引脚/IRQ"概念（纯测试桩） |
| Platform 低层 | `gpio::init_*`、`spi/i2c/uart::init`、`dma::Stream::new`、`arch::armv7m::nvic::*` | 直接寄存器操作 | 全部无状态/无占用记录（平台层是受信底层，应用不得直接调用；现状仅靠纯度检查约束） |

## 4. 重复获取 / 重复初始化的真实路径（代码里已经存在）

1. **Board 被重复获取 4 次**：`runtime::boot` 取一次传给 `application::main`（`src/runtime.rs:49-50`），但 `my_led` 三个任务各自再 `Board::take()`（`applications/examples/my_led.rs:56,70,84`）——runtime 注入的 `board` 只被用来打印了 `board.name`（`applications/mod.rs:37`），注入链路**没有闭环**。
2. **同一物理引脚被独立初始化 3 次**：`blinker1→PB12`、`blinker2→PB13`、`button_watch→PD8` 各拿各的句柄；由于 `GpioPin` 是 `Copy`，任何任务都能再拿到同一引脚的第二个句柄（如 `Board::take().led_output(led1)` 两次），两个任务同时 `toggle()` 同一 LED 时 `toggle()` = 读 ODR + 写反相（`platform/gpio.rs:140-144`），读改写之间被抢占会丢失一次翻转。
3. **SPI1 在同一次启动里被初始化两次**：`check_hal_stm32f4` 先 `Spi::init(Spi1,...)`（`src/selftest.rs:2437`）建立总线句柄，随后又用 `Spi::init(Spi1,...)`（`:2458`）建第二个总线交给 `spi_device`（`:2465`）——第二个 `init` 把第一个句柄正在用的 CR1 清零重写；第一个句柄的 `cr1()/clock_hz()` 诊断此后读到的已经是第二次的配置。这真实演示了"重复初始化破坏已有句柄"。
4. **`spi_device()` 每次都对 PA4 调 `GpioPin::output`**：可重复把 PA4 重置为高（释放 CS），若此时另一事务正选中从设备会被打断。
5. **`DmaMem2Mem::new(0)` 与自测 `dma::Stream::new(Dma2,0)`（`selftest.rs:2588`）同流**：HAL 句柄与平台句柄各自独立；同一次启动里不同断言先后使用 stream0（`m7.dma_mem2mem` 与 `m7.hal_stm32f4` 的 DMA 段），前者的句柄是 `Copy`，可被保留到后者之后继续 `copy_words` 打断后者。
6. **`Nvic` 可任意构造**：`hal::stm32f4::Nvic` 是 unit 结构体，无占用表；自测 `m7.gpio_alt_and_nvic` 与 `m7.hal_stm32f4` 都直接操作 NVIC（前者经 `arch`、后者经 HAL），同一 IRQ 37 可被任意重复使能/禁用。
7. **`Serial` 的 TX/RX 不可分**：`Serial` 是单个 `Copy` 句柄，`serial::Write`/`Read` 都需 `&mut self`；复制 `Serial` 后两个任务可同时写同一 USART1 的 DR（`platform/uart.rs`），输出交错。

## 5. 并发访问风险（当前无锁、单核抢占式调度）

任务在任意指令边界可被更高优先级任务或节拍中断抢占；目前**没有**任何资源锁、临界区或占用表。

| 资源 | 并发场景 | 后果 | 现状防护 |
| --- | --- | --- | --- |
| GPIO 输出 | 两个任务各持同一引脚副本（Copy） | `toggle()` 的读-改-写竞态丢翻转；`init_output` 重置模式打断对方 | 无 |
| GPIO 片选 | 两个 `CsSpiDevice` 共用同一 `cs_pin`（两次 `spi_device`） | CS 被对方提前释放/拉低，从设备帧错乱 | 无 |
| SPI1 总线 | 两个设备各持一份 `Spi` 副本（Copy）或两次 `Spi::init` | 字节交错、CR1 被重写、一个设备的 CS 窗口内插入另一个设备的字节 | 仅 `CsSpiDevice` 文档声称"独占所有权即保证不会并发事务"——但 `Spi: Copy` 使该论据不成立 |
| SPI CS 窗口 | `CsSpiDevice::transaction` 执行中（CS 已低）被抢占 | 若另一任务也发起同总线事务：交错 | 无总线锁 |
| SPI `bus_mut()` | 公开返回 `&mut B`（`spi.rs:69`），绕过 CS 语义直接操作总线 | 设计上只是诊断/故障注入入口，但类型上不限制 | 无 |
| I2C1 | 两个任务各持一份 `I2c` 副本 | 多主/总线冲突，START/STOP 交错 | 无；当前总线上无器件 |
| UART | 两个任务各持一份 `Serial` 副本同时 `write` | DR 写入交错、CR1 被 `init` 重置 | 无 |
| DMA stream | 同一 stream 两个句柄 | 一方 `copy_words` 开头 `stream.disable()`（`platform/dma.rs:267`）中断另一方的传输 | 无 |
| NVIC | 两处对同一 IRQ `disable()`/`set_pending()` | 一方禁用另一方刚使能的中断 | 无 |

### 5.1 中断上下文边界（现状）

- `hal::spi`/`hal::i2c`/`hal::serial`/`hal::dma` 的阻塞操作都会自旋等待硬件标志（上限 5_000_000 次左右）；若放进中断上下文会长时间占住 ISR。
- 目前没有 HAL 级锁，因此不存在"ISR 里拿任务持有的锁"的死锁；M1.2 一旦引入总线锁，必须写明：**锁只在任务上下文使用，ISR 不得获取**，否则打断持锁任务会自旋/死锁。
- `kernel::port::critical` 只在有调度器上下文（`platform::init()` 之后）可用；HAL 门面不依赖内核（纯度检查只禁止 kernel/arch→HAL，但分层上 HAL 应保持在内核之下），所以 HAL 的所有权注册表用 `core::sync::atomic`，不调用内核锁。

## 6. 分层现状核对（M1.2 必须保持）

- `./run.sh --check` 现有三项纯度检查：kernel 无 arch/platform；kernel/arch 不依赖 HAL；drivers 只依赖 HAL、boards 不直接写寄存器、applications 不出现 `platform::stm32`/`Pin::new`/volatile（`run.sh:128-168`）。
- Driver 层 `drivers/official/jedec_id.rs` 只使用 `hal::{SpiDevice, SpiOperation}`；M1.2 对 `SpiDevice` trait 的用法不变，只改变"谁拥有总线"。
- Application 层目前出现 `crate::board::Board::take()` 3 次、`board.led_output/button_input`，不直接引用 `hal::stm32f4`（应用代码对具体引脚类型是泛型的：`blink_loop<P: OutputPin + StatefulOutputPin>`、`button_loop<P: InputPin>`）。M1.2 保持这种 trait 泛型。

## 7. 审计结论（需要 M1.2 设计回答的问题）

1. Board 如何做到只能成功获取一次，且传递/拆分不产生副本？
2. GPIO 如何用类型区分输入/输出/复用，并在 HAL 层拒绝同一物理引脚的第二次占用？`embedded-hal` 1.0 trait 方向如何保持？
3. SPI 总线如何去掉 `Copy`，同时支持"一条总线多个片选设备"？如何保证 CS 拉低→传输→CS 拉高的整个窗口互斥？出错时 CS 与锁如何恢复？
4. I2C 总线唯一所有权与多设备共享机制？`transaction` 是否互斥？repeated START 现状（不支持，不得虚报）？（M3-4-C 注：M2-03 起已支持相邻 `Write→Read` 合并）
5. UART 实例唯一、重复 init 拒绝、TX/RX 生命周期与阻塞/共享规则？
6. DMA stream 如何分配/占用？缓冲区、完成状态、错误/超时的生命周期边界在哪？哪些只是设计而非已实现？
7. IRQ 如何登记占用、防止重复注册？handler 注册框架现状如何如实描述？任务/ISR 边界规则？
8. Application 如何从 runtime 接收**唯一** Board、拆分成设备资源并只把任务需要的句柄传进去？在无动态分配、`TaskEntry = extern "C" fn(*mut u8) -> !` 下如何安全传递 move-only 句柄？
