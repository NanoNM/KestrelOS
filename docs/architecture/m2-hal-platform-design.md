# KestrelOS M2 HAL & Platform 增强设计（Phase B，实施后定稿）

> 日期：2026-12-22。输入：[m2-01-hal-api-audit.md](m2-01-hal-api-audit.md)（Phase A，基线 `08f2241`）。
> 约束：不重写 Kernel/Arch、不提前实现 SMP、不拆 Cargo Workspace、不引入动态分配、不虚构芯片/外设能力、
> 不混入无关目录重构、不修改 main。流程：先审计 → 再设计 → 架构评审 → 实施 → 实机/仿真取证 → 回填本文。
>
> **本文是实施后的定稿**：设计阶段写成"将/待实施"的条目已按实际落地改写；每条能力标注
> `已实现`（有实机证据）/ `已实现，仿真或编译验证` / `未实现` / `NOT VERIFIED`（已实现但无实机证据）。
> 断言数量、通过计数只写在 `STATUS.md`；原始日志在 `docs/evidence/`。配套文档：
> [m2-07-platform-organization.md](m2-07-platform-organization.md)（Platform 组织与 H743/RISC-V 路线）、
> [m2-08-verification-system.md](m2-08-verification-system.md)（验证体系、外设实现清单、交付物映射）。

## 0. 架构评审记录

评审方式：两路独立评审子代理（评审所用代理均已结束，不再参与后续工作），评审对象为设计稿 v1（对应
`08f2241` 之后的未提交设计）；两路结论均为 **"有条件通过"**，条件逐条落实后才进入实施。下表左列是评审
意见原文要点，右列是实施后的落实位置（全部已落到代码，非仅文档承诺）。

| 编号 | 评审意见（来源） | 结论 | 落实位置 |
| --- | --- | --- | --- |
| M1（首席） | 任务退出钩子若在临界区外运行，槽位可能已被复用，释放会作用到新句柄 | 已修订 | `kernel/sched.rs::exit_current()/terminate()`：`mark_retired` 之后、**同一 `port::critical` 内**调用 `port::task_exit(index)`（中断屏蔽、槽位未被复用）；`reclaim::sweep(owner)` 按 `owner + generation` 双重匹配 |
| M2（首席） | 回收登记表不能依赖 `adopt_current` 式所有权迁移（迁移时表项状态难证明、槽复用竞态） | 已删除该设计 | `Tracked::register(key:u32, release:fn(u32))` 只在 `sched::is_started() && !in_isr()` 时成功且 `owner = 当前任务 index`；bootstrap 期创建的句柄**不登记**；无 `adopt_current` |
| M3（首席） | 回收释放函数不应成为公开的任意释放入口 | 已收紧 | `PinClaim/PeripheralClaim/StreamClaim/irq::Claim::raw_release` 全部 `pub(crate)`；模块级 `raw_release_pin/raw_release_peripheral/raw_release_stream/raw_release_claim` 仅 crate 内可见 |
| M4（首席） | 优先级"内核保留区"不能被表述成硬件强制的安全隔离 | 已改述 | `PERIPHERAL_PRIO_MIN/DEFAULT = 0x80` 是 **arch 导出的策略分区常量**，非硬件强制；`install_handler` 不自动改优先级；`enable()` 要求已装 handler 且当前优先级 `>= 0x80`（否则 `Err(Config)`，先 `set_priority`）；`set_priority` 拒绝 `<0x80` |
| M5（首席） | 回收语义不能表述为"保证清理"，共享/半途事务无法保证一致 | 已改述 | 文档与注释统一为"**尽力归还登记**：释放独占占用位、调用平台 deinit/abort；不保证共享总线或半途事务的一致性"。共享总线构造时 `token.disarm()`；持有 `BusLock` 时被终止的后果由应用规则禁止 |
| M6（副） | `DefaultHandler` 回退与 `in_isr` 钩子必须在**所有** ARM 平台注册，否则守卫在别的芯片上静默失效 | 已修复（实施后复检时发现遗漏，补修） | 分发器未注册 → `DefaultHandler`（不静默吞中断）；`install_in_isr(irq::in_isr)` 已装在 `platform/stm32f4.rs::init()`、`platform/qemu_mps2_an386.rs::init()`，以及 **`platform/stm32h743.rs::init()`（提交 `d6e98bb` 补上；此前遗漏，H743 上 `in_isr()` 恒 false）** |
| M7（副） | I2C 事务合并判定混在适配器循环里，难以单测 | 已抽出 | `hal/i2c.rs::should_merge_write_read(ops, i)` 纯函数，`I2c::transaction` 调用它 |
| M8（副） | SPI 16 位与内部环回验证依赖未经证实的硅片行为假设 | 已实测否定并如实回退 | 实机：`BIDIMODE/BIDIOE` 单线双向**不回送**（RXNE 不置，`Err(Timeout)`）；`CR2.DS` 写后读回 0（无效），16 位仅由 `CR1.DFF` 决定；内部环回不能用于 SPI 数据验证 → SPI 数据面 `NOT VERIFIED`（见 §12） |
| M9（副） | UART 自测若用内部自环，必须写明是"芯片内部自收"，不等于外部串口互通 | 已写明 | `m2.uart_irq_ring` 用 `CR3.HDSEL` 单线半双工内部自环；本机仅证明芯片内部 TX→RX 自收，外部串口设备仍 `NOT VERIFIED` |
| M10（副） | `RingBuffer`/DMA 内存序与上限要写清（Acquire/Release、SPSC、容量、溢出计数） | 已写入 | §5.1；`RingBuffer<N>` 定长 `[u8; N]`，满时丢新字节且 `overflow++`；`push` 仅 ISR 调用、`pop` 仅持 `&mut Serial` 的任务调用 |
| M11（副） | Timer 命名/API 需明确：claim 是否强制占 IRQ、ARR 写入值、分辨率来源、时钟整除校验 | 已落实 | HAL 类型名 `HardwareTimer`（避免与 `hal::timer::Timer` trait 同名）；`claim` 用 `IrqLine::claim_internal`（不经 HAL 占用位图、不登记回收）**不强制占 IRQ**；`enable_interrupt` 才装 handler；`configure(ticks)` 写 `ARR = ticks − 1`；`resolution_hz()` 读回运行期时钟换算；`PSC = timer_clk/1 MHz − 1` 要求整除否则 `Err(Config)` |

## 1. 目标与非目标

**目标（M2-01..M2-09 对应，实施结果一览）**

| 项 | 目标 | 结果 |
| --- | --- | --- |
| M2-01 | HAL 接口统一（命名/错误/初始化语义/同步-阻塞-异步边界/HAL-Platform 分工）；审计 §1.8 规则 | 已实现；`HalError::Overrun` 新增，Timeout 不再误映射为 SPI Overrun |
| M2-02 | F405/F4 平台补齐：RCC 外设时钟/复位、PinMux 校验、`deinit`、EXTI、Timer、SPI/I2C/UART 修正 | 已实现；实机证据见 §10 |
| M2-03 | SPI 位序/位宽/错误路径；I2C repeated START + 恢复；UART 中断 RX/TX + 环形缓冲 + 共享规则；DMA 收发 | SPI 配置与帧握手已实现并实机验证；**SPI 数据面 NOT VERIFIED**；I2C 事务内核已实现，NACK/恢复路径实机通过，**数据相位 NOT VERIFIED**；UART 中断 RX/TX + 环已实现并实机通过（HDSEL 内部自收）；DMA 见 M2-04 |
| M2-04 | DMA 外设方向（USART1/SPI1）、完成/中止/错误、缓冲规则；循环/双缓冲/FIFO/异步不实现 | 流管理（配置/使能/中止/拒绝不支持/清理）与 MEM2MEM 已实现并实机通过；**外设方向数据面实机返回错误/超时 → NOT VERIFIED、暂缓**；循环/双缓冲/FIFO/DMA 中断未实现 |
| M2-05 | IRQ handler 注册模型 + 生命周期 + NVIC/优先级 + EXTI + ISR/task 边界 | 已实现；F405 实机：注册表/EXTI 软件触发（SWIER）/`in_isr`/Drop 清理由 `m2.irq_registry_and_exti` 覆盖；**真实引脚边沿 NOT VERIFIED** |
| M2-06 | 统一 Timer 抽象 + TIM2..5（单次/周期、1 µs、更新中断）；与软件定时器/SysTick 分工；时钟读回 | 已实现；F405 实机 `m2.timer_oneshot_periodic` 通过（DWT 实测） |
| M2-07 | Platform 组织：family/chip/emulator 边界；H743 路线；其它 MCU/ISA 评估 | 见 [m2-07-platform-organization.md](m2-07-platform-organization.md)；H743 `install_in_isr` 遗漏已修（`d6e98bb`），H743 仅 `cargo check`（未实机） |
| M2-08 | 外设验证体系：统一记录字段 + 实机可达矩阵 + 结论分级 | 见 [m2-08-verification-system.md](m2-08-verification-system.md) |
| M2-09 | 平台 `deinit`、HAL `close()`、`Drop` 语义、任务终止回收、共享总线并发压力 | 已实现；F405 实机 `m2.resource_lifecycle`、`m2.shared_bus_concurrency` 通过 |

**非目标（明确不做，文档如实标注）**：SMP/多核；async/Future 接口；UART TX/RX 拆分；SPI 中断驱动；I2C 从器件数据相位实机验证（硬件不存在）；SPI 真实外部从器件；循环/双缓冲/FIFO/突发 DMA；DMA 完成中断驱动的异步传输；PWM/输入捕获/输出比较；9 时钟 I2C 总线消死锁；H743 外设 HAL；Cargo Workspace；动态分配；重写内核。

## 2. 分层与文件（实施后）

```text
src/arch/armv7m/irq.rs       向量分发器（__INTERRUPTS 240×→kestrel_irq_dispatch，HANDLERS[AtomicUsize;240]）+ in_isr()
src/kernel/port.rs           + install_in_isr/in_isr + install_task_exit/task_exit（仅函数指针契约，内核仍零架构/平台/HAL 依赖）
src/kernel/sched.rs          exit_current()/terminate() 在同一 port::critical 内、mark_retired 之后调用 port::task_exit(index)
src/platform/stm32f4.rs      family 门面（init 安装 in_isr 钩子）
src/platform/stm32h743.rs    init 同样安装 in_isr 钩子（d6e98bb 补）
src/platform/stm32f405.rs / stm32f407.rs   仅 feature 选择与 FLASH_MPU_BYTES 等差异，共享 family 实现
src/platform/stm32f4/rcc.rs      外设时钟/复位模型（Peripheral 枚举 + enable/disable/is_enabled/reset）
src/platform/stm32f4/pinmux.rs   每外设合法 (instance,pin) 表；驱动 init 校验
src/platform/stm32f4/exti.rs     EXTI + SYSCFG EXTICR + SWIER/PR
src/platform/stm32f4/timer.rs    TIM2..TIM5 时基/单次/周期/更新中断
src/platform/stm32f4/clock.rs    timer_clocks() → TimerClocks{apb1_timer_hz, apb2_timer_hz}
src/platform/stm32f4/{gpio,spi,i2c,uart,dma}.rs   扩展/修正
src/platform/gpio.rs         + OutputSpeed/set_speed/init_output_open_drain/deinit(pin)
src/hal/irq.rs               + Claim::raw_release（pub(crate)）；IrqLine 语义见 §3.2
src/hal/pin.rs               + PeripheralKind::Timer、raw_release（pub(crate)）、PERIPHERAL_CLAIMED 位图
src/hal/dma.rs               + StreamClaim::raw_release（pub(crate)）
src/hal/serial.rs            + RingBuffer<N>（SPSC，中断生产者/任务消费者，溢出计数）
src/hal/timer.rs             Timer trait + validate_ticks
src/hal/clock.rs             Clock trait + ClockProfile
src/hal/reclaim.rs           Tracked（任务终止回收登记）+ TrackedResource + install() 内核任务退出钩子
src/hal/stm32f4.rs           适配器：IrqLine/ExtiInput/HardwareTimer/Spi(16 位、DMA)/I2c(write_read、recover)/
                             Serial(中断 RX/TX + DMA)/DmaMem2Mem(abort)/GpioOutput(开漏、close)、close()
src/hal/spi.rs, i2c.rs       组合层：+ should_merge_write_read 纯函数；SharedSpiBus/SharedI2c::new 构造时 disarm 回收 token
src/hal/mock.rs              MockSpiBus/MockI2c 实现 TrackedResource（返回 None，不登记）
src/selftest.rs              + mod m2（8 个 tally 项，仅 arch-armv7m + stm32f405/407）；m7.hal_stm32f4 的 nvic 段按新语义更新
run.sh                       纯度检查补充：src/platform/ 禁 hal::/embedded_hal/crate::board/board::；hal/stm32f4.rs 禁 board::
```

依赖方向：`hal → kernel(port/sched/types) + arch(armv7m::irq/nvic) + platform`；`platform` 不依赖 HAL/Board；`arch` 不依赖 HAL/Board；`kernel` 仍零架构/平台/HAL 标识符。`run.sh --check` 的三项纯度检查在最终提交上通过。

## 3. 中断模型（M2-05）——已实现

### 3.1 向量分发器（`arch/armv7m/irq.rs`）

- Cargo：`cortex-m-rt` 打开 `features = ["device"]`（cortex-m-rt 不再内建 `__INTERRUPTS`），由本仓库提供
  `#[unsafe(link_section = ".vector_table.interrupts")] #[unsafe(no_mangle)] static __INTERRUPTS: [unsafe extern "C" fn(); 240]`，
  240 项全部指向 `kestrel_irq_dispatch`。`build.rs` 在 `OUT_DIR` 生成空 `device.x` 满足 `link.x` 的 `INCLUDE device.x`。
- `dispatch()`：读 `SCB.ICSR.VECTACTIVE`（`0xE000ED04 & 0x1FF`）；`>= 16` → `irq = vect - 16`；查
  `static HANDLERS: [AtomicUsize; 240]`（0 = 未注册）；非 0 → 取 `fn()` 调用；否则调用 cortex-m-rt 的
  `DefaultHandler`（保持既有"未处理外部中断停机"行为，不静默吞掉）。
- 注册表：`register(irq, Handler) -> Result<(), RegisterError::{Invalid, AlreadyRegistered}>`（CAS 0→ptr）、
  `unregister(irq, Handler) -> bool`（仅当匹配时清 0）、`registered(irq) -> Option<Handler>`、`is_registered(irq)`、
  `registered_count()`、`is_registered`。`Handler = fn()`（无捕获、无参数；ISR 共享状态通过 `static Atomic*` 传递）。
- `in_isr() -> bool`：`VECTACTIVE != 0`。`kernel::port::in_isr()` 默认 `false`，由 ARM 平台 `init()` 安装；**STM32F4、QEMU mps2-an386、STM32H743 三处均已安装**（H743 为 `d6e98bb` 补修）。
- 成本：每次外部中断多约 10 条指令（读 ICSR + 表查 + 间接调用）；优先级/嵌套/尾链由 NVIC 按 IRQ 号照旧处理。
- 该分发器对所有 ARMv7-M 平台（STM32F4、H743、QEMU mps2-an386）编译生效；RISC-V 端口无此模块（其外部中断路径不变，`in_isr()` 恒 false，HAL 不启用）。

### 3.2 HAL 绑定（`IrqLine`）——已实现，F405 实机验证

- `IrqLine::claim(irq) -> Result<IrqLine, HalError>`：占 HAL IRQ 占用位图 + 登记回收；`claim_internal` 供 `Serial`/`ExtiInput`/`HardwareTimer` 内部使用（不登记回收）。
- `install_handler(&mut self, handler: fn()) -> Result<(), HalError>`：重复安装 → `Err(Config)`；成功后 `self.handler = Some(handler)`；安装到 arch 注册表。**不自动改优先级**。
- `uninstall_handler(&mut self) -> bool`、`has_handler()`。
- `enable(&self) -> Result<(), HalError>`：要求已装 handler **且** 当前 NVIC 优先级数值 `>= PERIPHERAL_PRIO_MIN(0x80)`，否则 `Err(Config)`（未装 handler 时不再可能进入 `DefaultHandler`）；写 NVIC 使能位。`disable()` 关 NVIC 且清 pending。`is_enabled()`。
- `set_priority(&self, prio: u8) -> Result<(), HalError>`：`prio < 0x80` → `Err(Config)` 不写寄存器（防止外设抢占 SysTick/PendSV/SVC 等内核保留区）；`priority()` 读回。**这是策略分区，不是硬件强制隔离**：内核节拍等仍依赖正确配置。
- `Drop`：关 NVIC、清 pending、卸 handler、释放 Claim 与回收 token。`close()` 显式做同样清理并释放占用。
- 上下文纪律：ISR 内允许：读/写外设寄存器（有界）、读 `Atomic*`、`push` 中断环、请求内核 `Semaphore::give`/`sched::wake`（非阻塞内核 API）、软件清中断标志。ISR 内禁止：`BusLock::acquire/try_acquire`（`hal::lock` 在 `port::in_isr()` 时 `fail_fast("bus-lock-in-isr")`）、阻塞 HAL（`Serial::read/write` 等）、`Timer::start`、资源 claim/release、`kprintln!`（RTT 阻塞风险）。

### 3.3 EXTI（`platform::stm32f4::exti` + `hal::stm32f4::ExtiInput`）——已实现；仅软件触发实机验证

- 平台 `exti::Exti`（`!Copy`）：`init(port: Port, line: u8, edge: Edge) -> Result<Exti, ExtiError>`（line 0..=15，port A..=I）；
  内部：`rcc::enable(SysCfg)` → `SYSCFG_EXTICR[line/4]` 写端口码 → 按 `Edge::{Rising,Falling,Both}` 写 RTSR/FTSR →
  清 PR → 写 IMR。方法：`line()/irq()/set_edge()/enable()/disable()/is_enabled()/clear_pending()/is_pending()/
  software_trigger()` 与读回 `port_code()/imr_bit()/rtsr_bit()/ftsr_bit()/registers()`。`Drop`：IMR 清位 + 清挂起。
  映射：`irq_for_line`：line0..4→IRQ6..10；line5..9→IRQ23；line10..15→IRQ40。
- HAL `ExtiInput`：`new(pin: GpioInput, edge: exti::Edge) -> Result<Self, HalError>`（占 `IrqLine::claim(irq)`，优先级设 0x80、构造 `Exti::init(pin.port, pin.number, edge)`，与 pin 的 `PinClaim` 一起持有）；`enable_interrupt(&mut self, handler: fn())`（安装 handler → EXTI enable → NVIC enable）；`disable_interrupt()`；`clear_pending()/is_pending()/software_trigger()`；`is_armed()/is_high()/is_low()/diagnostics()`。handler 需在 ISR 内调 `hal::stm32f4::exti_clear_pending(line)` 清 PR。`Drop`：禁 NVIC、卸 handler、mask line、释放。
- **实机（F405，`m2.irq_registry_and_exti`）**：PD8 / EXTI8 / IRQ23，配置读回一致；`SWIER` 触发 → handler 执行 2 次、`port::in_isr()==true`（任务内 false）；屏蔽后 `SWIER` 不置 PR；`Drop` 后 NVIC/EXTI/注册表清理，可重新 claim。**真实引脚边沿 NOT VERIFIED**（无外部信号/按键验证）。

## 4. Timer / Clock（M2-06 / M2-02）——已实现，F405 实机验证

- `platform::stm32f4::clock::timer_clocks() -> TimerClocks { apb1_timer_hz, apb2_timer_hz }`：由 `info()` + `RCC_CFGR.PPRE1/PPRE2` 是否 ≠ 1 决定 ×2；当前 PLL 配置 → APB1 定时器 84 MHz、APB2 定时器 168 MHz（运行期读回）。
- `platform::stm32f4::timer`：`Instance::{Tim2,Tim3,Tim4,Tim5}`（基址 0x40000000/0400/0800/0C00，APB1ENR bit0..3，IRQ 28/29/30/50；TIM2/TIM5 32 位 ARR，TIM3/TIM4 16 位）。`Timer::init(inst)`：`PSC = timer_clk/1_000_000 − 1`（要求整除，否则 `Err(Config)`；运行期读回时钟，回退 HSI 时自动变化）；1 tick = 1 µs。`configure(ticks)` 写 `ARR = ticks − 1`，周期上限按实例校验。`start/stop/is_running`、`enable_update_irq/disable_update_irq`、`update_pending/clear_update/reset_counter`、`counter/period_ticks/prescaler/tick_hz/instance/cr1/dier/sr`；`deinit/force_deinit`；`clear_update_flag(inst)` 供 ISR 使用；`Drop`：停表、关 UIE。
- `hal::timer`：`trait Timer { resolution_hz, start_oneshot(ticks), start_periodic(ticks), stop, is_running, fires, counter }` + `validate_ticks`。
- HAL 类型 **`HardwareTimer`**（`hal::stm32f4`）：`claim(inst)` 占 `PeripheralClaim::Timer(inst)` + `IrqLine::claim_internal(irq)`（不强制占 IRQ、不登记回收）；`instance()/resolution_hz()/prescaler()/registers()/period_ticks()/set_callback(fn())/enable_interrupt()/disable_interrupt()/close()`；`impl hal::timer::Timer`；`Drop` 停表关 UIE。ISR trampoline：清 UIF、`FIRES[inst] += 1`、调用可选回调。重复 claim → `Err(Config)`；周期 0 或超过 ARR → `Err(Config)`。
- `hal::clock::{Clock, ClockProfile}`：`ClockProfile { sysclk_hz, hclk_hz, pclk1_hz, pclk2_hz, apb1_timer_hz, apb2_timer_hz }`；`Stm32f4Clock` 实现 `Clock::profile()`（全部运行期读回，不用常量表）。分工：硬件 Timer 由 TIMx 计数与更新中断提供；系统 tick 是 SysTick 调度节拍；软件定时器是 tick 驱动的内核对象（回调在守护任务）；四者互不替代。
- `platform::stm32f4::rcc`：`Peripheral::{Gpio(u8),Spi1..3,I2c1..3,Usart1..3,Dma1,Dma2,Tim2..5,SysCfg}`；`enable/disable/is_enabled/reset`（reset：RSTR 置位→清位）；既有 uart/spi/i2c/dma/gpio 的时钟使能改用它。
- `platform::stm32f4::pinmux`：`usart_pins(inst, tx, rx)`、`spi_pins(inst, sck, miso, mosi)`、`i2c_pins(inst, scl, sda)`；驱动 `init` 校验先于寄存器写入，不合法返回既有 Pin/Config 错误。仅收录数据手册确认的 F405/F407 LQFP64 引脚；未收录一律拒绝（如 I2C3 仅 PA8/PC9）。`gpio::init_alt` 仍是平台底层原语（不做全表 AF 校验）。
- **实机（F405，`m2.timer_oneshot_periodic`）**：TIM2，`resolution_hz == 1_000_000`、`PSC = 83`；单次 1000 µs DWT 实测 1001 µs、`fires == 1`；周期 500 µs 在 2.5 ms 窗口实测 5 次、stop 后不增；close 后 RCC 时钟禁用、NVIC 关、handler 卸。

## 5. UART 中断驱动与 DMA（M2-03 / M2-04）

### 5.1 `hal::serial::RingBuffer<const N: usize>`——已实现

- 字段 `buf: UnsafeCell<[u8; N]>`, `head/tail/overflow: AtomicU32`；`unsafe impl Sync`（SPSC：只有 ISR 调 `push`，只有持有 `&mut Serial` 的任务调 `pop`；head 由生产者独占写，tail 由消费者独占写，Acquire/Release 配对）。
- API：`new()/push(u8)->bool/pop()->Option<u8>/len()/is_empty()/is_full()/clear()/overflow_count()/capacity()`。
- 满时 `push` 返回 false 并 `overflow++`（丢新字节，不覆盖旧数据）；ISR 内永不阻塞。容量 `N`，实际可存 `N` 字节（head/tail 单调计数，索引取模）。

### 5.2 平台 uart 扩展——已实现

- `init` 增加 `pinmux::usart_pins` 校验。
- 新增：`RxEvent`、`irq_rx_event(inst) -> RxEvent { byte: Option<u8>, errors: u32 }`（读 SR；RXNE → 读 DR 得字节；错误位 → 读 DR 清除并计入 `errors`）；`irq_tx_ready(inst)`；`irq_write_tx(inst, b)`；`irq_set_enables(inst, rx, tx)`（CR1.RXNEIE bit5 / TXEIE bit7）；`clear_error_flags`；`Uart::{dr_addr,sr,cr3,set_half_duplex,set_dma,idle_pending,clear_idle,deinit,force_dma_off,force_deinit}`；映射级 `force_deinit/force_dma_off/cr1_of/cr3_of`。
- **旧 `enable_rx_irq/disable_rx_irq` 已删除**（设计稿曾计划保留为平台原语；实施时删除，避免"无 handler 就使能 NVIC"的入口存在）。既有轮询 API 不变。

### 5.3 HAL `Serial` 扩展（`hal::stm32f4::Serial`）——已实现；中断环实机通过，DMA 数据面 NOT VERIFIED

- 每实例静态：`RX_RINGS/TX_RINGS: [RingBuffer<128>; 3]`、`RX_ERRORS/TX_ACTIVE/RX_IRQ_ON` 等原子量。（实例由 `PeripheralClaim` 独占，每实例至多一个 `Serial` 句柄，静态环无别名问题。）
- `enable_rx_interrupt(&mut self) -> Result<(), HalError>`：首次调用 claim IRQ（`IrqLine::claim_internal`）、设优先级 `PERIPHERAL_PRIO_DEFAULT`、安装 `usartN_irq` trampoline、使能 NVIC；置 CR1.RXNEIE。`disable_interrupts(&mut self)`。`Drop`：关中断源、卸 handler/关 NVIC（若安装）、清环与计数（不关 USART）。
- ISR（`usartN_irq`）：`irq_rx_event` → `byte` 入 RX 环；`errors` 计入 `RX_ERRORS`；`TX_ACTIVE` 且 `irq_tx_ready` → 从 TX 环取一字节写 DR；TX 环空时 `TX_ACTIVE=false` 并关 TXEIE。（ISR 内不打印、不加锁、不阻塞。）
- 任务 API（实际名）：`try_read() -> Option<u8>`、`available() -> usize`、`rx_overruns() -> u32`、`rx_errors() -> u32`、`queue_write(&[u8]) -> Result<usize, HalError>`（入 TX 环并启动 TXE 中断；环满返回已接收数）、`tx_pending() -> usize`、`tx_flush(&mut self) -> Result<(), HalError>`（有界等到环空且 TC=1）；`serial::Read/Write` 适配：中断模式先有界自旋等环/等发送，超时 `Err(Timeout)`；另有 `raw()/brr()/effective_baud()/with_spin_limit()` 等既有接口。`close()`。
- DMA（仅 USART1；其余实例 → `Err(Unsupported)`）：**首次调用 DMA 方法时才** claim `DMA2 Stream7 (USART1_TX, ch4)` 与 `DMA2 Stream5 (USART1_RX, ch4)` 并登记回收。`write_dma`、`read_dma`、`exchange_dma`（先 arm RX 再 TX）；辅助 `dma_tx_remaining()/dma_rx_remaining()/dma_claimed()/last_dma()`。DMA 缓冲须在 DMA 可达 SRAM（适配器检查 CCM → `Err(Config)`）；字节宽度；阻塞轮询；不提供 DMA 中断异步 API。
- **实机（F405，`m2.uart_irq_ring`，HDSEL 内部半双工自环）**：使能 RX 中断后轮询写 6 字节 → ISR 入环逐字节比对；`queue_write` 12 字节 → `tx_flush` → RX 环收到 12 字节一致；两轮各 128 字节：第一轮 `queue_write(128)=Ok(128)` 全部回环入环，第二轮 `queue_write(128)=Ok(72)`（TX 环容量 128 − 未取走的 56），随后 RX 环满溢出计数 `overruns = 71 > 0`、`available()==128`、尾 4 字节 `[0,1,2,3]`、错误位图无 PE/FE/NE 异常。**这是芯片内部自收，不代表外部串口设备互通。**
- **DMA 实机事实（`m2.dma_stream_management` 诊断段）**：`exchange_dma` 数据曾正确进入 RX，但 TX 流的 `TCIF` 不置位（仅 `HTIF`、`NDTR=0`）→ 阻塞等待 `Err(Timeout)`；`write_dma` 同样超时。且不同次运行 RX 观测值不一致（一次为期望的 `[33..40]`，重跑为其它值）→ **USART1 DMA 数据面 NOT VERIFIED，暂缓**；仅"首次使用才占流、CR3.DMAT/DMAR 清位、不支持的实例被拒、流被清理"这些管理路径被实机断言。

### 5.4 多任务共享规则

- 同一 `Serial` 句柄 `&mut self` 独占；跨任务共享仍由应用规定"单一串口任务"（TX/RX 拆分未实现）。中断模式下 ISR 与任务通过 `RingBuffer` 的 SPSC 规则交互；`clear()` 只能在持有 `&mut Serial` 且中断关闭时调用。

## 6. SPI / I2C 完善（M2-03）

### 6.1 SPI——已实现；配置/帧握手实机通过，**数据面 NOT VERIFIED**

- `spi::Config` 增 `bit_order: BitOrder::{MsbFirst, LsbFirst}`、`data_bits: u8`（仅 8 或 16；其它 → `Err(Config)`）；保留 `div_log2/cpol/cpha/loopback` 与 `mode0()/mode0_loopback()`；新增 `with_lsb_first()`、`with_data_bits(u8)`、`with_mode(cpol,cpha)`（const builders）。`init` 先校验 pinmux 与位宽（先于寄存器写入），清 SR/DR 旧标志再 SPE。
- CR1：LSBFIRST bit7、DFF bit11 按位宽写入。CR2：`DS[3:0] = (bits−1)` 仍写入，但**实机发现 STM32F405 上 CR2.DS 位写后读回 0（无效）；16 位帧实际由 CR1.DFF=1 决定**；CR2 低两位 RXDMAEN/TXDMAEN 可正常读写。16 位握手完成但数据未验证。
- `Spi::transfer_byte`（8 位）、`transfer_word(&self, u16)`（16 位帧，半字 volatile 访问 DR，非对齐地址或 8 位模式下 → `Err(Config)`）、`transfer_in_place`（`SpiBus<u8>` 与 `SpiBus<u16>`）。16 位模式下字节 API 返回 `Err(Config)`。错误路径：遇 OVR/MODF/FRE/CRCERR → 读 SR+DR 清 → `recover_error` 有界等 BSY=0 → `Err(Hardware)`。
- `Spi::deinit/force_deinit`、诊断读回 `cr1_of/cr2_of/sr_of/probe_ds/probe_ds_spe_off/probe_cr2_spe_off`；`rcc::disable` 由 `close()`/`Drop` 决定。
- HAL `Spi`：`init` 登记回收；`data_bits()`、`transfer_word`、`transfer_in_place`、`SpiBus<u8>/SpiBus<u16>`、`close()`、`TrackedResource`；`Drop` 保守（释放占用与 DMA 流，不关硬件）。
- `Spi::transfer_dma(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<(), HalError>`：仅 SPI1、8 位、等长（否则 `Err(Config)`）；首次调用才 claim `DMA2 Stream3 (SPI1_TX, ch3)` / `DMA2 Stream2 (SPI1_RX, ch3)` 并登记回收；CR2.TXDMAEN/RXDMAEN（SPE=1 时写）；先 arm RX 再 TX；阻塞有界等 TCIF → 关 DMAEN。SPI2/3 → `Err(Unsupported)`。
- `CsSpiDevice`/`SharedSpiDevice` 不变。CS 时序由事务首操作 `Operation::DelayNs(ns)` 表达；**用逻辑分析仪测 CS/SCK 时序 NOT VERIFIED**（无仪器）。
- **实机（F405，`m2.spi_config_and_frames`）**：模式 3 + /16 + LSB first + CPOL/CPHA/LSBFIRST/BIDIMODE/BIDIOE/SPE 位读回正确；BIDIMODE/BIDIOE 单线双向内部**不回送**（`transfer_in_place` → `Err(Timeout)`，记录该事实）；正常全双工 8 位 `transfer_in_place` 成功且无 OVR/MODF/FRE/CRCERR，`flush` 成功；16 位（DFF=1）两半字握手成功、无硬件错误；8 位配置下 `transfer_word` 与 16 位配置下字节写被拒；12 位、非法引脚组合被拒；SPI2 `transfer_dma` → `Err(Unsupported)`。**MISO 悬空 → 收到的数值不判等，数据面 NOT VERIFIED。**
- **SPI DMA 实机事实**：`transfer_dma` → `Err(Bus)`，流标志 TX `TEIF`（`flags=[8,0,ndtr_tx,ndtr_rx]`）→ 已清理（CR2 DMAEN 清、流 EN=0）但**数据面 NOT VERIFIED，暂缓**。

### 6.2 I2C——事务内核已实现；NACK/恢复实机通过，数据相位 NOT VERIFIED

- `platform::stm32f4::i2c` 重写为事务内核：`start_addr(addr7, read, repeated)`、`write_bytes`、`read_bytes`、`stop_and_release`、`wait_idle`；公开 `write(addr7, data)`、`read(addr7, buf)`、`write_read(addr7, wr, rd)`（**repeated START**：写 → 等 BTF → 置 START 不发 STOP → 地址读 → 读序列 → STOP）、`recover()`、`deinit/force_deinit`、读回 `cr1_of/cr2_of/trise_of/sr2_of`；`init` 校验 pinmux；`init` 用 RMW 保留既有位。
- `read_bytes` 的 1/2/N 字节序列按 RM0090 实现（末字节前清 ACK 发 NACK）但**从未被真实从器件驱动过 → NOT VERIFIED**。
- `recover(&self)`：PE=0 → SWRST 置位/清位 → 按保存的 pclk/速度重写 CR2/CCR/TRISE/CR1=PE|ACK → 检查 BUSY=0。**不实现** 9 个 SCL 脉冲消死锁（无器件/无拉低条件可验证）。
- HAL `I2c`：`raw()`、`write_read()`、`recover()`、`close()`、`TrackedResource`；`transaction(address, ops)`：相邻同地址 `[Write(w), Read(r)]` 且 `should_merge_write_read(ops,i)` 为真时合并为一次 `bus.write_read(address, w, r)`（真 repeated START）；其它组合顺序独立事务；错误即停。`SharedI2c`/`I2cDevice` 委托 `B::transaction`，同样得到合并语义。
- **实机（F405，`m2.i2c_repeated_start_recover`）**：无器件、上拉存在 → `write_read`、`transaction` 合并路径、`write`、`read` 均在地址相位 `Err(NoAck)` 且总线回到空闲；`recover()` 后 `SR2.BUSY=0`、`CR2/CCR/TRISE/CR1` 恢复为 init 值；I2C2 错误引脚组合被拒；`close()` 后 CR1=0 且可重新初始化。**ACK 之后的数据相位（含 repeated START 成功后的读写）NOT VERIFIED**（无从器件）。

## 7. DMA 模型（M2-04）

- `platform::stm32f4::dma`：
  - `Width::{Byte, HalfWord, Word}`；`Priority`；`Config { dir, pinc, minc, width, circular, priority, items, par, m0ar, channel, tc_ie }`。
  - `Stream::configure_ex(&self, &Config) -> Result<(), DmaError>`：校验 EN=0、channel 0..=7、items 范围与循环模式、地址宽度对齐、M2M 仅 DMA2；写 CR/NDTR/PAR/M0AR/FCR。旧 `configure(...)` 保留为 32 位兼容封装。
  - `Stream::abort(spin_limit)`：清 EN → 有界等 EN=0 → 清全部标志；`wait_done` 保持（TCIF→disable；TE/FE/DME→Transfer）；`enable/disable/clear_flags/flags/ndtr/par/m0ar/cr`。
- HAL `hal::dma`：`StreamClaim` + `raw_release(ctrl, stream)`（`pub(crate)`）；`MemCopy`、`CONTROLLER_DMA1/DMA2`、`is_claimed` 不变。
- `DmaMem2Mem`：`claim`、`stream_index`、`copy_words`（内部 `mem_copy_words`，32 位字 MEM2MEM）、`abort()`、`close()`、`TrackedResource`（登记回收）。`DmaChannel` 未新增（`DmaMem2Mem` 直接覆盖 MEM2MEM 场景）。
- 外设映射（RM0090）：`USART1_TX=(DMA2,7,4)`、`USART1_RX=(DMA2,5,4)`、`SPI1_TX=(DMA2,3,3)`、`SPI1_RX=(DMA2,2,3)`。其它实例 → `Err(Unsupported)`。
- 缓冲区规则：调用期间保持有效；必须在 DMA 可达 SRAM（适配器 `dma_range_ok` 检查 CCM → `Err(Config)`）；字节宽度无对齐要求，半字/字在 `configure_ex` 有对齐检查。
- **验证分级（F405 实机）**：
  - 已实机断言：首次使用前流未被占用、使用后已占；CR3.DMAT/DMAR 清位；USART2 `write_dma` → `Err(Unsupported)`；DMA2 stream1 循环 M2M `configure_ex` → enable → `abort` → `EN=0` 且标志清 → 同一流随后 `mem_copy_words` 4 字成功（真实 MEM2MEM 数据正确）。
  - **仅诊断、不作断言**：USART1 `exchange_dma`/`write_dma`/`read_dma` 在 HDSEL 自环下均 `Err(Timeout)`（TX 流 TCIF 不置位，仅 HTIF、NDTR=0；重跑 RX 观测值不稳定）；SPI1 `transfer_dma` → `Err(Bus)`（TX TEIF）。→ **外设方向 DMA 数据面 NOT VERIFIED，暂缓；不得表述为"DMA 已可用"。**
- **循环 DMA 评估结论（不做）**：`Config.circular` 能写 CR.CIRC，FCR 用直接模式；但没有调用者、没有循环/双缓冲 HAL API；循环模式与阻塞式 API、UART IDLE 检测、任务被终止后的清理语义冲突（循环流永不 TC，`wait_done` 永不返回；终止回收只能 `abort`）。因此**不声称支持循环 DMA**，字段保留仅供寄存器级实验。双缓冲/FIFO/突发/内存到内存突发/DMA 中断异步传输同样不实现。

## 8. 资源生命周期（M2-09）

### 8.1 `deinit` 与 `close`——已实现，F405 实机验证

- 平台 `deinit`：GPIO `gpio::deinit(pin)` → MODER=11（analog，高阻）/PUPDR=0/OSPEEDR=0/AF 清；SPI → SPE=0、CR1=0、CR2=0；I2C → PE=0、CR1=0；UART → CR1=0、CR3=0；Timer → 停表、关 UIE；EXTI → IMR 清位、清 pending；DMA stream → `abort()`。`close()` 同时 `rcc::disable` 对应外设时钟。
- HAL 句柄 `close(self)`（`GpioOutput`/`Spi`/`I2c`/`Serial`/`IrqLine`/`HardwareTimer`/`DmaMem2Mem`）：先 deinit 硬件、释放引脚/外设/流/IRQ 占用并注销回收 token，再让原句柄 `Drop` 走保守路径（已释放，幂等）。
- `Drop` **保守**：只释放占用登记与注销 token、关闭中断/卸 handler（纯安全收尾），**不 deinit 硬件**；实机 `m2.resource_lifecycle` 验证：Spi1 `close()` 后 SPE=0、引脚释放、MODER=3、RCC 关、可重开；只 `Drop` 不 `close()` 时 SPE 仍=1、引脚已释放。

### 8.2 任务终止回收（`hal::reclaim` + 内核任务退出钩子）——已实现，F405 实机验证

- 内核（`kernel/port.rs` + `kernel/sched.rs`，仅函数指针契约与调用点，不改调度逻辑）：
  `port::install_task_exit(fn(usize))`、`task_exit(index)`、`task_exit_installed()`；`sched::exit_current()` 与 `sched::terminate(index)` 在 `mark_retired` 之后、**同一 `port::critical` 临界区内**（中断屏蔽、槽位未复用）调用 `port::task_exit(index)`。契约：不得阻塞/加锁/调用内核阻塞 API，只做有界寄存器与原子操作（HAL 释放函数满足）。
- `hal::reclaim`：
  ```rust
  pub const MAX_TRACKED: usize = 32;
  pub struct Tracked { /* slot, key, owner(index), generation */ }
  impl Tracked {
      pub fn register(key: u32, release: fn(u32)) -> Option<Tracked>; // 仅当 sched::is_started() && !in_isr() && 表有空位：owner = 当前任务 index，带 generation
      pub fn owner(&self) -> Option<usize>;
      pub fn disarm(self); // 放弃回收保护并释放槽（共享总线构造时用）
  }
  impl Drop for Tracked { /* 释放槽位（generation 递增） */ }
  pub struct TrackedResource { token: Option<Tracked> } // 句柄内嵌
  pub fn sweep(owner: usize); // 内核钩子入口：按 owner+generation 匹配，取出 release(key) 调用
  pub fn install();           // runtime::boot() 在 hal 打开时调用；安装 task_exit 钩子（幂等）
  pub fn tracked_count() -> usize; pub fn tracked_for(owner: usize) -> usize; // 诊断
  ```
  固定表 `MAX_TRACKED = 32`，所有变更在 `kernel::port::critical` 内完成。表满/启动前/ISR 中 → 返回 `None`（句柄仍工作，但不受回收保护）。
- 句柄在构造时 `Tracked::register(key, releaser)`（每句柄一个 token，key 打包其拥有的引脚码/实例/DMA 流/IRQ 号）；释放函数在 `hal::stm32f4`（`release_pin/spi/i2c/serial/spi_dma/serial_dma/stream/irq/exti/mem_dma/timer`）：deinit/abort 硬件 + `pin::raw_release` + `PeripheralClaim::raw_release` + `StreamClaim::raw_release` + `irq::Claim::raw_release` + `arch::irq::unregister`。全部幂等。
- **适用范围与边界（如实；没有 `adopt_current`）**：
  - 只覆盖在调度器启动后、任务上下文里经 HAL 适配器构造且登记成功的**独占**句柄；bootstrap 期创建的句柄不登记；共享总线 `SharedSpiBus<Spi>`/`SharedI2c<I2c>` 在 `new()` 构造时 `token.disarm()`（不再受回收保护）；平台直调句柄不受保护。
  - 这是"**尽力归还登记**"：释放独占占用位并调用平台 deinit/abort；**不保证**共享总线中间状态或半途事务（DMA 外设传输进行中被终止只 `abort` 流，外设可能停在半帧；CS 可能保持有效）。
  - 任务在持有 `BusLock`/共享总线的多步事务时被终止：内核 `release_mutexes_owned_by` 会移交内核 Mutex，但总线中间状态不保证 → 规则：持有共享总线事务的任务不得被终止。
  - 回收不跑 `Drop`（Rust 析构不会为被终止任务运行），释放全靠登记表。
- **实机（F405，`m2.resource_lifecycle`）**：子任务 `m2_holder` 经 HAL 占 `GpioOutput(PB1)` + `DmaMem2Mem(DMA2 stream4)` + `IrqLine(38)`，`tracked_for == 3`；父任务 `task_terminate` 子任务后 `pin::is_claimed(1,1)=false`、`dma::is_claimed(DMA2,4)=false`、`irq::is_claimed(38)=false`、`pin::claimed_count()==0`、表计数回落到创建前、PB1 MODER=3（analog）、可重新占用。创建前已有其它登记（`before` 用差值断言，不断言为 0）。

### 8.3 并发压力验证——已实现，F405 实机验证

- F405 实机：自测静态 `BusCell` 发布 `SharedSpiBus<Spi>`（SPI1 全双工 mode0(4)），两个同优先级子任务经信号量 `CONC_START` 同时放行，各持 `SharedSpiDevice` 做 8 次事务（`TransferInPlace` + `DelayNs(300_000)` 让持锁窗口跨时间片），断言两任务完成、16 次事务全部成功无硬件错误、`contention()>0`（确实发生竞争，实测 3..7 次）、锁已释放；子任务 `task_delete_self()`，父任务等 `task_stats.state=="DORMANT"` 后继续。
- **说明**：因 SPI 内部回环经实测不成立，此压测验证的是**共享总线互斥与事务完成/数据缓冲完好**，不验证 MISO 数据回读。`m2.shared_bus_concurrency` 通过。

## 9. 关键 API 变化（M1.2 → M2，实施后为准）

| 位置 | M1.2 | M2（实际） |
| --- | --- | --- |
| arch | 无外部中断注册 | `arch::armv7m::irq::{register,unregister,registered,registered_count,take_handler,is_registered,in_isr}` + `RegisterError` + 自建 `__INTERRUPTS`；`PERIPHERAL_PRIO_MIN/DEFAULT=0x80`（策略常量） |
| kernel | `port::{install,install_tickless,is_installed,…}` | + `install_in_isr/in_isr`、`install_task_exit/task_exit/task_exit_installed`（仅钩子）；`sched::exit_current/terminate` 在临界区内调用退出钩子 |
| `hal::irq` | `Claim` 占用 | + `Claim::raw_release`（`pub(crate)`）；`IrqLine::{install_handler,uninstall_handler,has_handler}`；`enable() -> Result`（需 handler 且优先级 ≥ 0x80）；`disable()` 同时清 pending；`set_priority() -> Result`（拒 < 0x80）；`Drop` 关 NVIC+清 pending+卸 handler+释放；`close()` |
| `hal::stm32f4` | Gpio/Spi/I2c/Serial/DwtDelay/DmaMem2Mem/IrqLine | + `close()`（GpioOutput/Spi/I2c/Serial/DmaMem2Mem/IrqLine/HardwareTimer）；`GpioOutput::new_open_drain`；`Spi::{data_bits,transfer_word,transfer_in_place,transfer_dma,last_dma_flags}`、`SpiBus<u16>`；`I2c::{raw,write_read,recover}`；`Serial::{raw,enable_rx_interrupt,disable_interrupts,try_read,available,rx_overruns,rx_errors,queue_write,dma_tx_remaining,dma_rx_remaining,dma_claimed,tx_pending,tx_flush,write_dma,read_dma,exchange_dma,last_dma}`；`DmaMem2Mem::{abort,close}`；`ExtiInput`、`HardwareTimer`、`Stm32f4Clock`、`exti_clear_pending(line)`；各句柄实现 `TrackedResource` |
| `hal::serial` | ErrorKind/Error/ErrorType/Read/Write | + `RingBuffer<N>` |
| `hal::dma` | StreamClaim/MemCopy | + `raw_release`（`pub(crate)`） |
| `hal::timer`（新） | — | `Timer` trait（`resolution_hz/start_oneshot/start_periodic/stop/is_running/fires/counter`）、`validate_ticks` |
| `hal::clock`（新） | — | `Clock`/`ClockProfile` |
| `hal::reclaim`（新） | — | `Tracked::{register(key:u32, release:fn(u32)), owner, disarm}`（**无 adopt_current**）、`TrackedResource::token/disarm`、`sweep`、`install`、`tracked_count/tracked_for`、`MAX_TRACKED=32` |
| `hal::pin` | `PinClaim`/`PeripheralClaim` | + `PeripheralKind::Timer`、`raw_release`（`pub(crate)`） |
| `hal::spi`/`i2c` | 组合层 | + `should_merge_write_read`（i2c）；`SharedSpiBus::new`/`SharedI2c::new` 构造时 disarm 回收 token |
| `hal::lock` | `BusLock` | `acquire/try_acquire` 在 `port::in_isr()` 时 `fail_fast("bus-lock-in-isr")` |
| `hal::HalError` | 6 变体 | + `Overrun`（serial overrun / SPI Overrun / I2C overrun 映射；Timeout 不再映射为 SPI Overrun，映射为 `SpiErrorKind::Other`） |
| `hal::mock` | MockPin/SpiBus/I2c/Uart/Delay/Dma/Irq | + `MockSpiBus`/`MockI2c` 实现 `TrackedResource`（返回 None） |
| `platform::stm32f4` | clock/dma/i2c/iwdg/spi/uart | + `rcc`、`pinmux`、`exti`、`timer`；`clock::timer_clocks`；`spi/i2c/uart/dma/gpio` 增删见 §4..§8（删除 `uart::{enable_rx_irq,disable_rx_irq}`） |
| `platform::stm32h743` | — | `init()` 补 `install_in_isr(armv7m::irq::in_isr)`（`d6e98bb`） |

## 10. 验证结果（取证后回填；计数见 STATUS.md，原始日志在 docs/evidence/）

### 10.1 新增自测项（`src/selftest.rs` 的 `mod m2`，`cfg(all(hal, arch-armv7m, stm32f405|stm32f407))`）

| tally 名（实际） | 实机观测要点 | 未被证明的部分（NOT VERIFIED） |
| --- | --- | --- |
| `m2.irq_registry_and_exti` | PD8/EXTI8/IRQ23 配置读回；SWIER 触发 handler 2 次、`in_isr` true；屏蔽后 SWIER 不置 PR；Drop 清理、可重占 | 真实引脚边沿（需要外部信号） |
| `m2.timer_oneshot_periodic` | TIM2 1 MHz、PSC=83；单次 1000 µs → DWT 1001 µs、fires=1；周期 500 µs → 2500 µs 内 5 次、stop 后不增；close 后时钟/NVIC/handler 清 | 长时间抖动统计、PWM/输入捕获 |
| `m2.uart_irq_ring` | HDSEL 自环：RX 中断 6 字节入环；`queue_write` 12 字节 + `tx_flush` 回环一致；128+128 压力：`Ok(128)`、`Ok(72)`、溢出计数 71、环尾 `[0,1,2,3]`、错误位图干净 | 外部串口设备互通、ORE 触发测试、TX/RX 拆分 |
| `m2.spi_config_and_frames` | 模式/位序/分频/DFF 读回；BIDIMODE 不回送（Timeout）；全双工 8 位握手无硬件错误；16 位 DFF 握手；非法位宽/引脚拒绝；SPI2 DMA 拒绝 | **SPI 数据面**（无外部从器件/MISO 悬空）；CR2.DS 写不进（读回 0）；`transfer_dma` → `Err(Bus)` |
| `m2.i2c_repeated_start_recover` | 无器件：`write_read`/合并事务/`write`/`read` 均 `Err(NoAck)`；`recover()` 后寄存器恢复、BUSY=0；非法引脚拒绝；close 后可重开 | **数据相位**（ACK 之后、repeated START 成功后的读写）、9 脉冲恢复 |
| `m2.dma_stream_management` | 首次使用前未占、后已占；DMAT/DMAR 清；USART2 拒绝；循环 M2M `configure_ex`→enable→`abort`→EN=0/标志清→同流真实 MEM2MEM 4 字拷贝成功 | **外设方向 DMA 数据面**：`exchange_dma`/`write_dma`/`read_dma` 均 `Err(Timeout)`（TX TCIF 不置），`transfer_dma` `Err(Bus)`（TX TEIF）；仅诊断不断言 |
| `m2.resource_lifecycle` | `m2_holder` 任务占 GPIO+DMA+IrqLine 三项（`tracked_for==3`）；`task_terminate` 后占用全释放、表计数回落、PB1 MODER=3、可重占；Spi1 `close()` 后 SPE=0/引脚释放/RCC 关/可重开；仅 Drop 不 deinit | 持有共享总线/持锁时被终止的一致性；表满（>32）场景 |
| `m2.shared_bus_concurrency` | 两个同优先级任务经 `SharedSpiBus<Spi>` 各 8 次事务（含 300 µs 延时跨时间片）：16 次成功、竞争计数 3..7、锁已释放、子任务自删除并归 DORMANT | 真实 SPI 数据回读（内部回环被否定）；I2C 共享并发 |

说明：设计稿中的 `m2.spi_config_and_dma`、`m2.dma_peripheral`、`m2.lifecycle_reclaim` 在实际实现中分别定名/拆分为 `m2.spi_config_and_frames`、`m2.dma_stream_management`（+ 不参与断言的 `m2_dma_dataplane` 诊断行）、`m2.resource_lifecycle`。`m2.spi_config_and_frames` 的诊断行不含任何恒定占位字段：`ds_effective` 是 `CR2.DS` 的实测读回（预期 false），`dma` 字段打印真实 `Result`，`m2_dma_dataplane` 行明确标注 NOT VERIFIED 且 `observed_data_ok` 不参与通过判定。`m7.hal_stm32f4` 的 nvic 段按新语义更新（无 handler 的 enable 被拒、低优先级被拒、install→set_priority(0x80)→enable→disable→Drop 清理）。

### 10.2 回归与取证

- F405 实机 release 自测（`scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 120`）：见 `STATUS.md` §5.1；一次运行在既有的 `m7.iwdg_reset_and_cause` 阶段因 `probe-rs attach` 丢失会话报 `Firmware exited unexpectedly: Exception`，原始日志保留为 `docs/evidence/f405-release-selftest-57-m2-2026-12-22-transient-attach-exception.log`，判定为**瞬态基础设施失败**（KI-037）；同命令重跑通过。
- QEMU ARM `./run.sh --check --selftest`（三项纯度 + 全量断言）、RISC-V `./run.sh --arch riscv --selftest`：在最终代码提交 `d6e98bb` 上重跑，结果与日志见 `STATUS.md`。
- F407 实机（最终提交 `d6e98bb`，板子由 F405 换回 F407 后）：release 自测与 `--app` 见 `STATUS.md` §5；观测到与 F405 相同的 SPI `Err(Bus)`、USART1 TX-DMA `Err(Timeout)`、`CR2.DS` 读回 0、BIDIMODE 不回送。
- F405 在 `d6e98bb` 上未重跑（两次 `probe-rs download` 超时，无 RTT 日志）；M2 期间**没有** F405 `--app` 成功记录。
- H743：`cargo check --no-default-features --features platform-stm32h743,hal` 与 `platform-stm32h743,selftest` 通过（`d6e98bb`）；**H743 本轮未实机**，`install_in_isr` 修复只有编译级证据。
- `scripts/status.sh --check`、`git status`、远端一致性：见提交记录与 STATUS。

## 11. 实施与提交顺序（实际）

1. 审计（`m2-01-hal-api-audit.md`）→ 设计（本文 v1）→ 两路评审（§0）→ 按评审修订设计。
2. 代码提交 `2a31b6c`：内核钩子 + IRQ 分发器 + `IrqLine`/EXTI + RCC/pinmux/Timer + SPI/I2C/UART/DMA + `reclaim`/`close` + 自测 `mod m2`（一次提交，含全部 M2 代码）。
3. 追加提交 `d6e98bb`：H743 `install_in_isr` 补修；自测诊断去除占位字段、明确 DMA 数据面 NOT VERIFIED。
4. 取证：F405 实机自测/应用、F407 实机复测（板子接回 F407 后）、QEMU ARM、RISC-V；证据与 `results.jsonl` 绑定被测源码 commit。
5. 文档回填（本文 + M2-07 + M2-08 + audit 回填指针）→ `STATUS.md`/`CHANGELOG.md`/路线图/交接/checkpoint/hardware-validation → `status.sh --write` 刷新 AUTOGEN → 普通 fast-forward 推送 `refactor/architecture-m1`。

## 12. 风险与未解决项（必须如实保留）

- **瞬态基础设施失败（KI-037）**：F405 上 `m7.iwdg_reset_and_cause` 阶段偶发 `probe-rs attach` 在 IWDG 硬件复位瞬间丢失会话（报 `Firmware exited unexpectedly: Exception`，日志停在等待复位之后）。同命令同镜像重跑通过 → 不判定为固件缺陷，记录为 known-issue，不阻塞 M2；但该阶段重跑一次是已知规避手段。
- **USART1 DMA 数据面（暂缓）**：HDSEL 自环下 TX 流 `TCIF` 不置位（仅 `HTIF`，`NDTR=0`），阻塞等待超时；RX 观测值跨次运行不稳定。`write_dma/read_dma/exchange_dma` 属已实现 API，但**数据面 NOT VERIFIED**。
- **SPI1 DMA 数据面（暂缓）**：`transfer_dma` 实机 `Err(Bus)`（TX `TEIF`）。已清理流状态，但**数据面 NOT VERIFIED**。
- **SPI 数据面（等待外部硬件）**：F405 上 `BIDIMODE/BIDIOE` 内部自环不回送；MISO 悬空时数值无意义；`CR2.DS` 在 F405 上写后读回 0（只有 `CR1.DFF` 生效）。8/16 位数据正确性、16 位帧内容、CS/SCK 时序全部 `NOT VERIFIED`，需外部从器件/短接/逻辑分析仪。
- **I2C 数据相位（等待真实从器件）**：只有 NACK/错误/恢复路径实机验证；`read_bytes` 1/2/N 字节序列、repeated START 成功后的读写从未被真实器件驱动；9 脉冲总线消死锁未实现。
- **EXTI 真实引脚边沿（等待外部信号）**：仅 SWIER 软件触发验证；NVIC 真实边沿路径未验证。
- **任务终止回收边界**：固定 32 槽；只覆盖调度器启动后任务上下文创建的独占句柄；bootstrap/共享总线（disarm）/平台直调句柄不受保护；"尽力归还登记"，不保证共享总线或半途事务一致性；持锁任务不得被终止；释放逻辑不跑 `Drop`。
- **ISR 安全**：`fn()` handler 无法编译期禁止阻塞调用；靠 `in_isr()` + `BusLock` 拒绝 + 文档纪律；`in_isr` 依赖平台 `init()` 安装钩子（F4/QEMU/H743 已装；新增平台必须记得安装，否则守卫静默失效——H743 曾遗漏，`d6e98bb` 修复，本轮无 H743 实机证据）。
- **优先级分区是策略**：`0x80` 阈值由 arch 导出并强制执行于 HAL `enable()/set_priority()`，但硬件不阻止其它代码直接写 NVIC 寄存器。
- **DMA**：仅 USART1/SPI1 外设方向映射；字节宽度、阻塞轮询；循环/双缓冲/FIFO/突发/DMA 中断异步未实现；`Config.circular` 仅寄存器字段无 HAL 支持；CCM 检查只覆盖适配器路径。
- **Timer**：1 µs 是计数分辨率不是中断延迟；未做中断延迟统计；TIM3/TIM4 周期上限 16 位。
- **UART**：仅 8N1；pinmux 只收常见引脚；TX/RX 拆分、异步 Future、DMA 中断模式不实现；错误位图累计不去重。
- **平台验证覆盖**：F405 实机为主要证据；F407 实机仅 release selftest 复测；H743 仅 `cargo check`，**H743 上 M2 新功能（IRQ 注册表/EXTI/Timer/中断 UART DMA/reclaim 回收）无实机证据**；RISC-V 无 HAL，仅共享内核回归。
- **编译告警与格式**：全仓仍有约 20+ 条告警（未清，分类处理：未使用导入/未读字段/dead_code 等，非本轮范围）；新增文件已 `rustfmt`，既有大文件未整体格式化。
- **SMP/多核**：未实现；回收登记表与占用位图均为单核假设。
