# Board 资源所有权审查（M1.1 Architecture Hardening）

> **M1.2 更新（2026-12-22）**：本文是 M1.1 时点的审查快照（描述 M1.1 代码：`Board::take()`、`GpioPin` 等均 `Copy`）。
> M1.2 已按其结论实施资源所有权加固：**已解决** —— Board 唯一 `claim()` 且 `!Copy`；GPIO 输入/输出分离为
> `GpioOutput`/`GpioInput` 并加引脚占用位图；SPI/I2C/UART 句柄 `!Copy` + 外设实例级占用；SPI/I2C 共享总线整段互斥；
> DMA stream / IRQ 线占用登记。**仍未解决**（详见 [m1-2-ownership-design.md](m1-2-ownership-design.md) §14）：
> 任务终止不 `Drop` 导致占用泄漏、句柄 `Drop` 不 deinit 外设、直调 Platform/Arch 可绕过登记、IRQ handler 仍无动态注册、
> UART 无 TX/RX 拆分、I2C repeated START（相邻 `Write→Read` 合并）自 M2-03 起支持（数据相位未验证）、DMA 仅 MEM2MEM 阻塞、SMP 未实现。**当前规则以 M1.2 文档为准**：
> [m1-2-resource-audit.md](m1-2-resource-audit.md)（现状审计）+ [m1-2-ownership-design.md](m1-2-ownership-design.md)（设计与实施对照）。
>
> 以下为 M1.1 原文（历史快照）。
>
> 日期：2026-12-22。基线：分支 `refactor/architecture-m1`（M1 提交 `b5f1e25` 之上）。**审查 + 记录文档，未实现完整资源管理框架**；
> 以下"现状"均按真实代码核对，"未解决"就是未解决——不要读成已解决。

## 1. 审查对象

- `boards/kestrel_f405/mod.rs`：`Board`（`#[derive(Clone, Copy)]`）、`Board::take()`（`const fn`，每次返回同一份纯数据）、`led_output/button_input -> Option<HalPin>`；`HalPin = hal::stm32f4::GpioPin`（`#[derive(Clone, Copy)]`）。
- `boards/kestrel_f405/peripherals.rs`：`BoardPeripherals{usart1,spi1,i2c1}`（`Copy`），字段为 `UartPins{instance,tx,rx}`、`SpiPins{instance,sck,miso,mosi,cs}`、`I2cPins{instance,scl,sda}`；`Instance` 枚举来自 `platform::stm32f4::{uart,spi,i2c}`（`Copy`）。
- `boards/qemu_mock/mod.rs`：同形状的 `Copy` 板级描述（`HalPin = hal::mock::MockPin`）。
- HAL Adapter（`src/hal/stm32f4.rs`）：`GpioPin::{new,output,input}`、`Spi::init`、`I2c::init`、`Serial::init`、`spi_device(bus, cs_pin)`、`DmaMem2Mem::new(index)`、`Nvic`（unit struct）、`DwtDelay`；全部是 `Copy`/无状态的薄句柄。
- 平台驱动：`platform::gpio::{init_output,init_input,init_alt,write,read,read_output,toggle}`（对 `PinMap` 直接读写寄存器）；`platform::stm32f4::{uart,spi,i2c,dma}::init/*`；`arch::armv7m::nvic::*`。

## 2. 逐项审查结论

### 2.1 外设实例所有权

| 资源 | 现状 | 风险 | 结论 |
| --- | --- | --- | --- |
| `Board`/`BoardPeripherals` | `Copy` 纯数据；任意任务可再次 `Board::take()` 得到同一份描述 | 不是所有权令牌：无法阻止两个任务同时用 `board.peripherals.usart1` | ❌ 未解决（按设计是"描述"，不是独占句柄） |
| `USART1`/`SPI1`/`I2C1` 实例 | `hal::stm32f4::{Serial,Spi,I2c}::init(instance,…)` 每次都重新配置外设寄存器（`platform::stm32f4::{uart,spi,i2c}::init`），返回 `Copy` 句柄；无"已占用"标记、无 deinit 状态机 | 两个任务各调一次 `Serial::init(Usart1,…)` 会同时拿到 USART1 的两个句柄；后一次 init 会覆盖前一次配置（例如波特率/引脚复用），并发使用导致寄存器写入互相踩 | ❌ 未解决：仅靠约定（一个外设只在一个任务里初始化一次；例如 `my_led` 只在 `button_watch` 初始化为输出、在 blinker 中仅使用各自 LED 引脚） |
| `platform::stm32f4::spi::Spi`/`uart::Uart` 等底层驱动句柄 | 同样是 `Copy`（仅含实例枚举/基址） | 同上 | ❌ 未解决 |
| 共享总线的多从设备 | `hal::CsSpiDevice` 独占一个 `SpiBus` + 一个片选句柄（move 语义），同一总线不能同时被两个 `CsSpiDevice` 持有；但 `hal::stm32f4::Spi` 是 `Copy`，可绕过 `CsSpiDevice` 被复制出多个 | 通过 `Spi` 的 `Copy` 仍可共享同一 SPI 外设；`CsSpiDevice` 只在"用它自己的类型"时保证独占 | 🟨 部分（组合层有 move 所有权；底层句柄是 `Copy`） |

### 2.2 GPIO 重复获取限制

- `Board::led_output(led)` 每次调用都执行 `GpioPin::output(pin, initial_high)` → `gpio::init_output(pin)` + `gpio::write(pin, initial)`：**可重复调用、幂等但无独占检查**；两次调用会重置输出电平（再次把已点亮的 LED 拉回熄灭初值）。
- `GpioPin::new(pin)` 公开构造器不做任何配置/占用登记；`HalPin` 是 `Copy`，一个句柄可被复制成任意多个。
- **现状**：`my_led` 三个任务各自 `Board::take()`：`blinker1` 取 `led1`、`blinker2` 取 `led2`、`button_watch` 取 `button`（三个引脚互不相同；同一引脚没有跨任务共享）。`selftest` 的 `m7.hal_stm32f4` 直接使用 PB0/PB1/PA4/SPI1/I2C1/USART1 等固定引脚（不经 Board，系统测试范围）。
- **结论**：❌ 未解决——没有"引脚已被占用"的运行时/编译期登记（type-state 或 token 池都没有）；唯一的保护是代码审查与文档约定。`applications/` 纯度检查禁止 `Pin::new` 全区出现，只防应用直接写裸引脚，不防重复 `led_output` 同一 `Led`。

### 2.3 DMA 通道分配责任

- `hal::dma::MemCopy` 只抽象内存到内存拷贝；`hal::stm32f4::DmaMem2Mem::new(index)` 只检查 `index 0..=7`（DMA2），返回 `Option`；**不做通道/流占用登记**。`dma::mem_copy_words` 只用 DMA2 MEM2MEM（不需要外设请求通道编号，H9 验证）；`platform::stm32f4::dma::Stream::new`/`enable`/`configure` 公开可被任意调用。
- 现状责任归属：**无管理器**。约定：`selftest` 的 `m7.dma_mem2mem` 用 DMA2 stream0、`m7.hal_stm32f4` 的 `dma` 段用 `DmaMem2Mem::new(0)`（串行执行，无并发）；缓冲区必须在 SRAM（`dma::in_ccm` 检查，CCM 不可 DMA）。外设方向 DMA（USART/SPI TX/RX）**未接入**（`NOT VERIFIED`），因此"通道分配"目前只有内存到内存这一条路径。
- **结论**：❌ 未解决——没有 DMA 通道分配器/所有权令牌；若将来接入 USART/SPI DMA，必须引入（见 §3）。

### 2.4 IRQ 资源管理责任

- `hal::irq::Controller` 实现 `hal::stm32f4::Nvic`（unit struct，`Copy`）：`enable/disable/set_pending/clear_pending/is_pending/is_enabled` 直接写 NVIC 寄存器；**不登记 handler、不检查是否已被别的驱动占用**。
- 现状：`arch::armv7m::nvic` 是裸控制器；没有中断向量/处理函数的注册抽象（H5 只做 NVIC 读回；H6 的 `uart::enable_rx_irq` 只置 `CR1.RXNEIE` + NVIC enable，没有 RX 中断服务路径）。`m7.hal_stm32f4` 的 NVIC 段用 USART1 IRQ 37 做读回：**禁用态**挂起→清除→使能读回→禁用（因为 IRQ 37 没有注册 handler，使能且挂起会进 cortex-m-rt DefaultHandler 自旋——2026-12-21 实机教训）。
- **结论**：❌ 未解决——IRQ 归属、handler 注册、共享中断（多个外设同一 IRQ）与优先级分配都还没有机制；当前约定是"系统测试/驱动自行保证不同时占用同一个 IRQ"。

### 2.5 未来跨核资源访问的安全边界（审查意见，不是现状能力）

M1/M2 是**单核**实现（KestrelOS 目前只支持单核启动；SMP 未实现）。将来若有多核，以下边界必须显式设计，当前代码**都不满足**，不得假设已有：

1. **外设实例归属核**：每个 `Instance`（USART/SPI/I2C/DMA stream）必须静态归属某个核或由跨核锁保护；`Copy` 句柄不能跨核自由复制。现状 `Board`/`GpioPin`/`Spi` 等均 `Copy`，无核归属信息。
2. **GPIO 复用与引脚冲突**：需要全系统（跨核）唯一的引脚所有权表；`Board::take()`/`led_output` 需变成一次性资源分配（move/token）。
3. **内存序与临界区**：`kernel::port::{irq_save, irq_restore}` 目前是单核开关中断（`arch::armv7m::cpu::irq_save/restore`），对其它核无效；`AtomicUsize/AU32` 的 `Relaxed/Acquire/Release` 用法只保证单核 + 中断并发下的正确性（详见 [multicore-constraints.md](multicore-constraints.md)）。
4. **中断路由与 IPI**：NVIC 仅本核（Cortex-M 单核；将来多核需 GIC/其它控制器与核间中断）。
5. **DMA 与缓存一致性**：若多核或带 D-Cache 的核（如 H743 的 Cortex-M7，当前 H743 平台未启用 Cache）共用 DMA 缓冲，需要 cache 维护/MPU 属性约定；现状无。
6. **运行时全局状态**：`console.rs` 的格式化缓冲、`rtt.rs` 的 RTT 上行缓冲、`selftest.rs` 的静态测试缓冲等是单核全局 `static`，跨核共享需加锁或改为每核实例。

## 3. 现状汇总与后续（不提前实现）

| 资源 | 所有权/互斥现状 | 结论 |
| --- | --- | --- |
| Board 描述 (`Board`, `BoardPeripherals`) | 纯数据 `Copy`，可重复 `take()` | ❌ 无独占；文档约定 |
| GPIO 引脚 | `GpioPin` `Copy`；`led_output` 可重复调用并重置电平 | ❌ 无重复获取限制 |
| USART/SPI/I2C 实例 | `Copy` 句柄 + `init` 可重复；无占用标记/无 stop 状态机 | ❌ 无所有权 |
| SPI 片选/事务 | `CsSpiDevice` move 拥有 `bus+cs`，`transaction` 内 CS 低→高（出错也释放） | 🟨 组合层内正确；底层 `Spi` 仍 `Copy` |
| DMA 通道/流 | `DmaMem2Mem::new(0..=7)` 仅范围检查；无分配器；仅 MEM2MEM 已接入 | ❌ 无分配 |
| IRQ | `Nvic` 裸操作；无 handler 注册/占用检查 | ❌ 无管理 |
| 跨核访问 | 单核实现，无核归属/跨核锁 | ❌ 未实现（SMP 非 M1/M2 目标） |

**后续建议**（待授权，不在 M1.1 实现）：引入"资源令牌"模式（Board 一次性 `split()` 产出 move-only 的 `GpioToken/UsartToken/SpiToken/I2cToken/DmaStreamToken/IrqToken`；HAL Adapter `init` 消费 token 返回设备句柄；跨任务共享用内核 `Mutex<T>` 包装）；按 [hal-landscape-chibios-freertos.md](../hal-landscape-chibios-freertos.md) 的 G4 处置 `Copy` 句柄（破坏性 API 变更需负责人确认）。
