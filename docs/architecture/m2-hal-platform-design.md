# KestrelOS M2 HAL & Platform 增强设计（Phase B）

> 日期：2026-12-22。输入：[m2-01-hal-api-audit.md](m2-01-hal-api-audit.md)（Phase A，基线 `08f2241`）。
> 约束：不重写 Kernel/Arch、不提前实现 SMP、不拆 Cargo Workspace、不引入动态分配、不虚构芯片/外设能力、
> 不混入无关目录重构、不修改 main。**先审计 → 再设计 → 架构评审 → 再实施**。
>
> 状态标注：`已实现` / `未实现` / `NOT VERIFIED`。实施完成后本文与代码/证据逐项对齐。

## 0. 架构评审记录

（评审后填写：评审方式、结论、必须修改项与落实位置。）

## 1. 目标与非目标

**目标（M2-01..M2-09 对应）**

1. M2-01：HAL 接口统一（命名/错误/初始化语义/同步-阻塞-异步边界/HAL-Platform 分工）；纳入审计 §1.8 规则。
2. M2-02：F405 平台补齐 —— RCC 外设时钟/复位模型、PinMux 合法性校验、`deinit`、EXTI、Timer、SPI/I2C/UART 修正与扩展、寄存器/时钟依赖文档化。
3. M2-03：SPI mode/频率/位宽(8/16)/位序(MSB/LSB)/CS 时序语义/错误路径；I2C repeated START（`write_read`）+ Write/Read/WriteRead + 超时/NACK/恢复 + 共享总线；UART 中断驱动 RX/TX + 环形缓冲 + 共享规则；DMA 收发（见 M2-04）。
4. M2-04：DMA 外设方向（仅 F405 可实机验证的 USART1/SPI1）、完成/中止/错误处理、缓冲区生命周期/对齐/CCM 要求；循环/双缓冲/FIFO/异步中断传输不实现。
5. M2-05：IRQ handler 注册模型 + 生命周期 + NVIC/优先级约束 + EXTI + ISR/task 上下文边界（`in_isr` + `BusLock` ISR 拒绝）。
6. M2-06：统一 Timer 抽象 + TIM2..TIM5 驱动（单次/周期、1 µs 分辨率、溢出中断）；软件定时器/SysTick 分工明确；定时器时钟随时钟树读回。
7. M2-07：Platform 组织：family（`platform::stm32f4`）/chip（`stm32f405.rs`/`stm32f407.rs`）/emulator（QEMU 两个模块）边界；`rcc`/`pinmux`/`timer`/`exti` 为 family 共享；H743 路线与其它 MCU/ISA 评估写入设计文档。
8. M2-08：外设验证体系 —— 统一"验证记录"字段（芯片/板/外设型号/接线引脚/程序版本/原始日志/结论）+ 实机可达矩阵；本轮在 F405 上验证内部可达的真实外设通路（USART1 HDSEL 自环、SPI1 内部环回、EXTI 软件触发、TIM 定时中断、DMA 外设流）；真实外部器件（Flash/IMU/气压/磁力/串口设备/I2C 器件/PWM/输入捕获）明确列为"待用户提供开发板后另立 Board/驱动验证"。
9. M2-09：资源生命周期 —— 平台 `deinit`、HAL `close()`、`Drop` 语义明确、任务终止回收（内核任务退出钩子 + HAL 回收登记表）、SPI/I2C 多任务并发压力验证（共享总线双任务）。

**非目标（明确不做，文档如实标注）**：SMP/多核；async/Future 接口；UART TX/RX 拆分；SPI 中断驱动；I2C 从器件数据相位实机验证（硬件不存在）；SPI 真实外部从器件；循环/双缓冲/FIFO/突发 DMA；DMA 完成中断驱动的异步传输；PWM/输入捕获/输出比较；9 时钟 I2C 总线消死锁；H743 外设 HAL；Cargo Workspace；动态分配；重写内核。

## 2. 分层与文件

```text
src/arch/armv7m/irq.rs       向量分发器（__INTERRUPTS 240×trampoline → 固定槽位 handler 表）+ in_isr()
src/kernel/port.rs           + in_isr 钩子 + task_exit 钩子（仅函数指针契约，内核仍零架构/平台/HAL 依赖）
src/kernel/sched.rs          在 terminate()/exit_current() 退役任务后调用 port::task_exit(index)
src/platform/stm32f4.rs      family 门面（init 安装 in_isr 钩子）
src/platform/stm32f4/rcc.rs      外设时钟/复位模型（enable/disable/reset/is_enabled）
src/platform/stm32f4/pinmux.rs   每外设合法 (instance,pin) 表；驱动 init 校验
src/platform/stm32f4/exti.rs     EXTI + SYSCFG EXTICR + SWIER/PR
src/platform/stm32f4/timer.rs    TIM2..TIM5 时基/单次/周期/更新中断
src/platform/stm32f4/{gpio,spi,i2c,uart,dma,clock}.rs  扩展/修正（见 §5..§8）
src/hal/irq.rs               + raw_release（回收用）
src/hal/pin.rs               + raw_release（回收用）
src/hal/dma.rs               + raw_release；DmaWidth/DmaConfig 等平台无关类型
src/hal/serial.rs            + RingBuffer<N>（SPSC，中断生产者/任务消费者，溢出计数）
src/hal/timer.rs             Timer trait + TimerMode（平台无关）
src/hal/clock.rs             Clock trait + ClockProfile（平台无关）
src/hal/reclaim.rs           Tracked（任务终止回收登记）+ install() 内核任务退出钩子
src/hal/stm32f4.rs           适配器：IrqLine handler 安装、ExtiInput、Timer、DmaMem2Mem/DmaChannel、
                             Serial 中断 TX/RX + DMA、Spi DMA + 位序/位宽、I2c write_read 合并、close()
src/hal/spi.rs, i2c.rs       组合层不变（M1.2 已评审）；仅注释同步
src/selftest.rs              + M2 实机断言组（每类能力独立 tally 项）+ mock 纯逻辑断言（RingBuffer 等）
run.sh                       纯度检查补充（arch/irq.rs 不出现 hal；platform 不依赖 hal；新文件自动纳入）
```

依赖方向：`hal → kernel(port/sched/types) + arch(armv7m::irq/nvic) + platform`；`platform` 不依赖 HAL/Board；`arch` 不依赖 HAL/Board；`kernel` 仍零架构/平台/HAL 标识符。

## 3. 中断模型（M2-05）

### 3.1 向量分发器（`arch/armv7m/irq.rs`）

- Cargo：`cortex-m-rt` 打开 `features = ["device"]`（cortex-m-rt 不再内建 `__INTERRUPTS`），由本仓库提供
  `#[unsafe(link_section = ".vector_table.interrupts")] #[unsafe(no_mangle)] static __INTERRUPTS: [unsafe extern "C" fn(); 240]`，
  240 项全部指向 `kestrel_irq_dispatch`。
- `dispatch()`：读 `SCB.ICSR.VECTACTIVE`（`0xE000ED04 & 0x1FF`）；`>= 16` → `irq = vect - 16`；查
  `static HANDLERS: [AtomicUsize; 240]`（0 = 未注册）；非 0 → 取 `fn()` 调用；否则调用 cortex-m-rt 的
  `DefaultHandler`（保持既有"未处理外部中断停机"行为，不静默吞掉）。
- 注册表：`register(irq, Handler) -> Result<(), IrqRegisterError::{Invalid, AlreadyRegistered}>`（CAS 0→ptr）、
  `unregister(irq, Handler) -> bool`（仅当匹配时清 0）、`registered(irq) -> Option<Handler>`、`is_registered(irq)`。
  `Handler = fn()`（无捕获、无参数；ISR 共享状态通过 `static Atomic*` 传递，禁止在 ISR 内阻塞/加锁）。
- `in_isr() -> bool`：`VECTACTIVE != 0`。
- 成本：每次外部中断多约 10 条指令（读 ICSR + 表查 + 间接调用）；优先级/嵌套/尾链由 NVIC 按 IRQ 号照旧处理。
- 该分发器对所有 ARMv7-M 平台（STM32F4 与 QEMU mps2-an386）编译生效；RISC-V 端口无此模块（其外部中断路径不变）。

### 3.2 HAL 绑定（`IrqLine`）

- `IrqLine::install_handler(&mut self, handler: fn()) -> Result<(), HalError>`：需已有 `Claim`；重复安装 → `Err(Config)`；
  成功后 `self.handler = Some(handler)`。HAL 层拒绝 IRQ ≥ 240（`Claim::claim` 仍按 256 线登记，安装时校验）。
- `uninstall_handler(&mut self) -> bool`。
- `enable(&self)` 要求已安装 handler？—— 不强制（保留 M1.2 的"只占用不使能"能力与既有断言），但文档写清：
  **未安装 handler 就 enable 仍会进入 `DefaultHandler`**。`IrqLine::Drop`：若已安装则 `nvic::disable` + `irq::unregister` + 释放 Claim（不再留下"已使能但无人负责"的线）。`disable()` 保持只关 NVIC。
- `set_priority(prio) -> Result<(), HalError>`：只接受 `prio >= kernel_reserved_min()`（数值越小优先级越高）；低于/等于内核保留最高阈值 → `Err(Config)`（防止外设抢占 SysTick/PendSV/SVC）；`priority()` 读回。保留阈值由 `arch::armv7m` 导出（`PERIPHERAL_PRIO_MIN`）。
- 上下文纪律：ISR 内允许：读/写外设寄存器（有界）、读 `Atomic*`、`push` 中断环、请求内核 `Semaphore::give`/`sched::wake`（非阻塞内核 API）、软件清中断标志。ISR 内禁止：`BusLock::acquire/try_acquire`（`fail_fast`）、阻塞 HAL（`Serial::read/write` 等）、`Timer::start`、资源 claim/release、`kprintln!`（RTT 阻塞风险，文档警示）。
- `kernel::port::in_isr()`：新增函数指针钩子；ARM 平台 `init()` 注册 `archv7m::irq::in_isr`；未注册默认 `false`（RISC-V 不注册，不改变其行为）。

### 3.3 EXTI（`platform::stm32f4::exti` + `hal::stm32f4::ExtiInput`）

- 平台 `exti::Exti`（`!Copy`）：`init(port: Port, line: u8, edge: Edge) -> Result<Exti, ExtiError>`（line 0..=15，port A..=I）；
  内部：`rcc::enable(SysCfg)` → `SYSCFG_EXTICR[line/4]` 写端口码 → 按 `Edge::{Rising,Falling,Both}` 写 RTSR/FTSR →
  清 PR → 写 IMR。方法：`line()/irq()/set_edge()/enable()/disable()/is_enabled()/clear_pending()/is_pending()/
  software_trigger()`（SWIER）与读回 `imr()/rtsr()/ftsr()/exticr()`。`Drop`：IMR 清位 + 清挂起（不碰 SYSCFG 其它线）。
  映射：line0..4→IRQ6..10；line5..9→IRQ23；line10..15→IRQ40。
- HAL `ExtiInput`：`new(pin: GpioInput, edge: exti::Edge) -> Result<Self, HalError>`（占 `IrqLine`：claim(irq)；构造
  `Exti::init(pin.port, pin.number, edge)`；把 pin 的 `PinClaim` 与 `GpioInput` 一起持有）；`enable_interrupt(&mut self,
  handler: fn())`：安装 handler → EXTI enable → NVIC enable；`disable_interrupt()`；`clear_pending()/is_pending()/
  software_trigger()`；`is_high()/is_low()`（转 input）；`Drop`：禁 IRQ、卸 handler、mask line。handler 由用户提供，
  必须在 ISR 中清 EXTI PR（提供 `clear_pending` 通过 `fn` 内静态句柄不可行 → 用户 handler 调
  `hal::stm32f4::exti_clear_pending(line)` 自由函数）。测试在 F405：`-- 按键 PD8（Falling）--` + 软件触发 SWIER 验证
  handler 被调用、计数、pending 清除、`in_isr()==true`；读回 IMR/RTSR/EXTICR；**真实引脚边沿需接线/按键，标 NOT VERIFIED**。

## 4. Timer / Clock（M2-06 / M2-02）

- `platform::stm32f4::clock::timer_clocks() -> TimerClocks { apb1_timer_hz, apb2_timer_hz }`：由 `info()` +
  `RCC_CFGR.PPRE1/PPRE2` 是否 ≠ 1 决定 ×2；当前 PLL 配置 → APB1 定时器 84 MHz、APB2 定时器 168 MHz。
- `platform::stm32f4::timer`：`Instance::{Tim2,Tim3,Tim4,Tim5}`（基址 0x40000000/0400/0800/0C00，APB1ENR bit0..3，
  IRQ 28/29/30/50；TIM2/TIM5 32 位 ARR，TIM3/TIM4 16 位）。`Timer::init(inst, prescale_to_1mhz auto, period, one_pulse)`：
  PSC = timer_clk/1_000_000 − 1（运行期读回时钟；回退 HSI 时自动变为 7 等）；1 tick = 1 µs；周期 tick 上限按实例校验。
  CR1：CEN bit0、OPM bit3、URS bit2；DIER UIE bit0；SR UIF bit0；EGR UG bit0；CNT/PSC/ARR。方法：`configure(period, one_pulse)`、
  `start/stop/is_running`、`enable_update_irq/disable_update_irq`、`update_pending/clear_update`、`counter/period_ticks/
  prescaler/tick_hz`、读回 `cr1/sr/dier`；`Drop`：停表、关 UIE、rcc disable。
- `hal::timer`：
  ```rust
  pub const TICKS_PER_SECOND: u32 = 1_000_000; // 1 µs 分辨率（由平台换算到实际时钟）
  pub trait Timer: ErrorType {
      fn resolution_hz(&self) -> u32;
      fn start_oneshot(&mut self, ticks: u32) -> Result<(), Self::Error>;
      fn start_periodic(&mut self, ticks: u32) -> Result<(), Self::Error>;
      fn stop(&mut self);
      fn is_running(&self) -> bool;
      fn fires(&self) -> u32;
      fn counter(&self) -> u32;
  }
  ```
  `hal::stm32f4::Timer::claim(inst) -> Result<Timer, HalError>`：占 `PeripheralClaim::Timer(inst)` + `IrqLine::claim(irq)`；
  `enable_interrupt(&mut self) -> Result<(),HalError>`（安装平台 trampoline → ISR 清 UIF、`FIRES[inst] += 1`、调用可选回调）；
  `set_callback(&mut self, fn())`、`disable_interrupt()`、`fires()`；`close()`：停表、关中断、卸 handler、关时钟。
  同 IRQ 被别处占用 → `Err(Config)`。周期为 0 或超过实例 ARR → `Err(Config)`。
- `hal::clock::{Clock, ClockProfile}`：`ClockProfile { sysclk_hz, hclk_hz, pclk1_hz, pclk2_hz, apb1_timer_hz, apb2_timer_hz }`；
  `Stm32f4Clock` 实现 `Clock::profile()`（全部运行期读回，不用常量表）。文档明确"硬件 Timer 由 TIMx 计数与更新中断提供；系统 tick 是 SysTick 调度节拍；两者互不替代"。
- `platform::stm32f4::rcc`：`Peripheral::{Gpio(u8), Spi1..3, I2c1..3, Usart1..3, Dma1, Dma2, Tim2..5, SysCfg}`；
  `enable/disable/is_enabled/reset`（reset：RSTR 置位→清位）。既有 uart/spi/i2c/dma/gpio 的时钟使能改用它（行为不变）。
- `platform::stm32f4::pinmux`：`usart_pins(inst, tx, rx)`、`spi_pins(inst, sck, miso, mosi)`、`i2c_pins(inst, scl, sda)` 返回 bool；
  驱动 `init` 在不合法时返回既有 `Pin` 错误（`hal` 映射为 `HalError::Config`）。仅收录数据手册确认的 F405/F407 LQFP64 引脚；
  未收录的实例/引脚一律拒绝（I2C3 仅 PA8/PC9）。`gpio::init_alt` 保持平台底层原语（不做全表 AF 校验，文档注明）。

## 5. UART 中断驱动与 DMA（M2-03 / M2-04）

### 5.1 `hal::serial::RingBuffer<const N: usize>`

- 字段 `buf: UnsafeCell<[u8; N]>`, `head/tail: AtomicU32`, `overflow: AtomicU32`；`unsafe impl Sync`（SPSC：只有 ISR 调 `push`，
  只有持有 `&mut Serial` 的任务调 `pop`；head 由生产者独占写，tail 由消费者独占写，Acquire/Release 配对）。
- API：`new()/push(u8)->bool/pop()->Option<u8>/len()/is_empty()/is_full()/clear()/overflow_count()/capacity()`。
- 满时 `push` 返回 false 并 `overflow++`（丢新字节，不覆盖旧数据）；ISR 内永不阻塞。

### 5.2 平台 uart 扩展

- `init` 增加 `pinmux::usart_pins` 校验。
- 新增：`irq_rx_event(inst) -> RxEvent { byte: Option<u8>, errors: u32 }`（读 SR；RXNE → 读 DR 得字节；有错误位 → 读 DR 清除并返回
  `errors = SR & (PE|FE|NE|ORE)`）；`irq_tx_ready(inst) -> bool`；`irq_write_tx(inst, b)`；`irq_set_enables(inst, rx: bool, tx: bool)`
  （CR1.RXNEIE bit5 / TXEIE bit7）；`set_half_duplex(&self, bool)`（CR3.HDSEL bit3；单线半双工内部 TX→RX）；
  `set_dma(&self, tx: bool, rx: bool)`（CR3.DMAT bit7 / DMAR bit6）；`deinit(&self)`（CR1=0、CR3=0）；`sr/cr1/cr3` 读回。
- 既有轮询 API 不变（`enable_rx_irq/disable_rx_irq` 保留为平台原语，文档标注"无 handler，仅限受信底层自测"）。

### 5.3 HAL `Serial` 扩展（`hal::stm32f4::Serial`）

- 每实例静态：`RX_RING: [RingBuffer<128>; 3]`、`TX_RING: [RingBuffer<128>; 3]`、`RX_ERRORS: [AtomicU32; 3]`、`TX_ACTIVE: [AtomicBool; 3]`。
  （实例由 `PeripheralClaim` 独占，因此每实例至多一个 `Serial` 句柄；静态环无别名问题。）
- `enable_rx_interrupt(&mut self) -> Result<(), HalError>`：首次调用 claim IRQ、安装 `usartN_irq` trampoline（`fn()`）到 arch 注册表、
  清 pending、使能 NVIC；置 CR1.RXNEIE。`enable_tx_interrupt(&mut self)` 同理置 TXEIE。`disable_interrupts(&mut self)`。
  `Drop`：关 RXNEIE/TXEIE、卸 handler、关 NVIC、清环与计数（不关 USART）。
- ISR（`usartN_irq`）：`irq_rx_event` → `byte` 入 RX 环；`errors` 或入 `RX_ERRORS`；若 `TX_ACTIVE` 且 `irq_tx_ready` → 从 TX 环取一个字节写 DR；
  TX 环空时 `TX_ACTIVE=false` 并关 TXEIE。（ISR 内不打印、不加锁、不阻塞。）
- 任务 API：`try_read() -> Option<u8>`、`available() -> usize`、`rx_overruns() -> u32`、`rx_errors() -> u32`（PE|FE|NE|ORE 位图累计）、
  `read(&mut self, buf)`（`serial::Read`）：中断模式下先有界自旋等环非空（超时 `Err(Timeout)`），再尽量取走；非中断模式沿用轮询。
  `write_async(&mut self, data: &[u8]) -> Result<usize, HalError>`：入 TX 环并启动 TXE 中断（环满时返回已接收字节数；0 且非空 → `Err(Busy)`）；
  `tx_pending() -> usize`；`tx_flush(&mut self) -> Result<(), HalError>`：有界等到环空且 `TC=1`。`write`（阻塞 trait）在存在异步 TX 时先 `tx_flush` 再轮询。
- DMA（仅 USART1；其余实例 → `Err(Unsupported)`）：init 时占 `DMA2 Stream7 (USART1_TX, ch4)` 与 `DMA2 Stream5 (USART1_RX, ch4)`（`StreamClaim`）。
  `write_dma(&mut self, data: &[u8]) -> Result<(), HalError>`：CR3.DMAT=1 → Stream 配置 M2P 8 位、MINC、items=len、PAR=DR；
  使能流 → 等 TCIF/TEIF（有界）→ 清 DMAT → 等 USART TC。`read_dma(&mut self, buf: &mut [u8]) -> Result<usize, HalError>`：CR3.DMAR=1 →
  Stream 配置 P2M 8 位、MINC、items=len；等到 TCIF 或 IDLE（SR.IDLE）→ 停流 → 读 NDTR 得接收数 → 清 IDLE（读 SR+DR）→ 清 DMAR。
  `exchange_dma(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<usize, HalError>`：先 arm RX 流，再 TX 流，等待两者（用于半双工自环验证）。
  DMA 缓冲：`&[u8]`/`&mut [u8]` 借用期间保持有效；必须在 SRAM（非 CCM，由调用方保证数据切片来源；适配器检查地址落入 CCM → `Err(Config)`）；
  字节宽度无对齐要求。完成轮询（阻塞）；**不提供** DMA 完成中断的异步 API。

### 5.4 多任务共享规则

- 同一 `Serial` 句柄 `&mut self` 独占；跨任务共享仍由应用规定"单一串口任务"（TX/RX 拆分未实现）。中断模式下 ISR 与任务通过
  `RingBuffer` 的 SPSC 规则交互；`clear()` 只能在持有 `&mut Serial` 且中断关闭时调用。

## 6. SPI / I2C 完善（M2-03）

### 6.1 SPI

- `spi::Config` 增 `bit_order: BitOrder::{MsbFirst, LsbFirst}`、`data_bits: u8`（仅 8 或 16；其它 → `Err(Config)`）；
  保留 `div_log2/cpol/cpha/loopback` 与 `mode0()/mode0_loopback()`；新增 `with_lsb_first()`、`with_data_bits(u8)`（const builders）。
  CR1：LSBFIRST bit7、DFF bit11；CR2：DS[3:0] = (bits−1)（8→7、16→15）；16 位用 DFF=1。
- `Spi::transfer_byte`（8 位）保持；新增 `transfer_word(&self, u16) -> Result<u16, SpiError>`（16 位帧）；16 位模式下 `transfer_byte` 返回 `Err(Config)`。
  错误路径：遇 OVR/MODF/FRE/CRCERR → 读 SR+DR 清 → 有界等 BSY=0 → 返回 `Err(Hardware)`。
- `Spi::deinit(&self)`：SPE=0、CR1=0、CR2=0、清错误标志；`rcc::disable(SpiN)` 由所在句柄 `Drop`/`close` 决定（平台 `deinit` 关时钟）。
- HAL `Spi`：实现 `SpiBus<u8>`（仅 `data_bits==8` 时可用，否则 `Err(Config)`）与 `SpiBus<u16>`（仅 16 位配置）；
  增 `config()` 读回（`bit_order/data_bits`）；`close()`；`Drop` 保守（释放占用与 DMA 流，不关硬件）。
- `Spi::transfer_dma(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<(), HalError>`：仅 SPI1、8 位、等长（否则 `Err(Config)`）；
  claim 的 `DMA2 Stream3 (SPI1_TX, ch3)` / `DMA2 Stream2 (SPI1_RX, ch3)`；CR2.TXDMAEN/RXDMAEN；先 arm RX 再 TX；等两流 TCIF/TEIF（有界）→ 关 DMAEN。
  仅阻塞；DFF=16 的 DMA 未实现。SPI2/3 → `Err(Unsupported)`。
- `CsSpiDevice`/`SharedSpiDevice`：不变。CS 时序：软件 CS 的建立时间用事务首操作 `Operation::DelayNs(ns)` 表达；自动 setup/hold 参数
  不加入（避免隐藏 DelayNs 语义）；**用逻辑分析仪测 CS/SCK 时序标 NOT VERIFIED**（无仪器）。

### 6.2 I2C

- `platform::stm32f4::i2c` 重写为事务内核：
  - `fn start_addr(&self, addr7, read: bool, repeated: bool) -> Result<(), I2cError>`：置 START → 等 SB → 写 DR 地址 → 等 ADDR/AF/BERR/ARLO/OVR（有界）；
    ADDR：读 SR1+SR2 清；AF：`stop_release()` 后返回 `NoAck`；其它错误：`stop_release()` 后 `Bus`；超时：`stop_release()` 后 `Timeout`。
  - `fn stop(&self, limit) -> Result<(), I2cError>`：写 STOP → 等 BUSY=0（有界）→ 读 SR1 清 STOPF → 清 AF。
  - `write(addr7, data)`：start_addr(W) → 每字节等 TXE 写 DR（最后字节后等 BTF）→ stop。
  - `write_read(addr7, wr, rd)`：start_addr(W) → 写 wr（等 BTF 确认最后字节已出）→ **重复 START**（不写 STOP，置 START，等 SB）→
    写地址读位 → 等 ADDR → 按 `rd.len()` 读（1 字节 / 2 字节 / N 字节序列，末字节前清 ACK 发 NACK）→ stop。`rd.is_empty()` 退化为 `write`；`wr.is_empty()` 退化为 `read`。
  - `read(addr7, buf)`：start_addr(R) → 读序列 → stop。
  - `recover(&self) -> Result<(), I2cError>`：PE=0 → SWRST 置位/清位 → 按保存的 pclk/速度重写 CR2/CCR/TRISE/CR1=PE|ACK → 检查 BUSY=0。
    **不实现** 9 个 SCL 脉冲消死锁（无器件/无拉低条件可验证）。
  - `deinit(&self)`：PE=0、CR1=0。
- HAL `I2c::transaction(address, ops)`：合并相邻同地址的 `[Write(w), Read(r)]` 为一次 `bus.write_read(address, w, r)`（真 repeated START）；
  其它组合顺序执行独立事务；错误即停。`I2c::recover()`/`close()` 暴露。`SharedI2c`/`I2cDevice` 不变（其 `transaction` 委托给 `B::transaction`，因此同样得到合并语义）。
- 验证边界：无 I2C 从器件 → ACK 之后数据相位（含 repeated START 成功后）**NOT VERIFIED**；可验证：`write_read(0x3C,..)` 在**第一次地址后 NACK**时返回
  `Err(NoAck)` 且 `BUSY=0`、`MSL=0`、无残留 AF/BERR/ARLO/OVR；`recover()` 后寄存器配置与空闲总线读回；mock `[Write,Read]` 合并路径由
  mock 从设备（`MockI2c`）语义覆盖？—— `MockI2c` 是 HAL 层独立实现，不经过 `I2c::transaction` 合并代码；因此合并逻辑只在 F405 上以 NACK 路径与寄存器读回验证。

## 7. DMA 模型（M2-04）

- `platform::stm32f4::dma`：
  - `pub enum Width { Byte, HalfWord, Word }`；`pub struct Config { dir, pinc, minc, width: Width, circular: bool, priority: Priority, items: u32, par: u32, m0ar: u32, channel: u8, tc_ie: bool }`。
  - `Stream::configure_ex(&self, &Config) -> Result<(), DmaError>`：检查 EN=0、channel 0..=7、items 1..=0xFFFF（循环模式 0..=0xFFFF）、地址宽度对齐
    （HalfWord→2 字节、Word→4 字节）；写 CR/NDTR/PAR/M0AR/FCR。旧 `configure(dir,pinc,minc,items,par,m0ar,channel)` 保留为固定 32 位的兼容封装（内部调用 `configure_ex`）。
  - `Stream::abort(&self)`：清 EN → 有界等 EN=0 → 清全部标志；`Stream::wait_done` 保持（TCIF→disable；TE/FE/DME→Transfer）；`Stream::enable/disable/clear_flags/flags/ndtr/par/m0ar/cr`。
  - 仅 **DMA2 支持 MEM2MEM**（RM0090）；外设方向 DMA1/DMA2 均可。
- HAL `hal::dma`：`StreamClaim` 不变 + `raw_release(ctrl, stream)`；`MemCopy` 不变；新增 `DmaDirection` 文档用枚举？—— 保留在平台类型。
- HAL 适配器：`DmaMem2Mem` 内部改用 `configure_ex`（32 位字、MINC+PINC）。
- 外设映射常量集中在 `hal::stm32f4::dma_map` 模块（注释给 RM0090 表号）：`USART1_TX=(DMA2,7,4)`, `USART1_RX=(DMA2,5,4)`,
  `SPI1_TX=(DMA2,3,3)`, `SPI1_RX=(DMA2,2,3)`。`Spi::init`/`Serial::init` 对 SPI1/USART1 在构造时 claim 对应两条流（`StreamClaim`），
  其它实例 `Err(Unsupported)`（DMA 方法）。SPI2/3/USART2/3 的 DMA 映射未纳入 → 不声称支持。
- 缓冲区规则：调用期间保持有效、不移动；必须在 DMA 可达 SRAM（检查 CCM：`in_ccm(ptr)` 或 `in_ccm(end)` → `Err(Config)`）；字节宽度无对齐要求，
  半字/字有对齐检查；不得使用任务栈上会在传输中被换出的缓冲（阻塞调用期间不返回，栈帧有效）。循环 DMA/双缓冲/FIFO/突发/中断驱动异步传输：**不实现**。
- 验证（F405）：`Serial` 半双工 HDSEL 自环下 `exchange_dma(tx 8 字节, rx 16 字节)`：收到 8 字节且逐字节相等（IDLE 提前结束 + NDTR 计数）；
  `write_dma` 后 `NDTR==0`、`TCCR` 标志、USART TC=1；`Spi` 内部环回 `transfer_dma` 收发逐字节相等；`DmaChannel`/`abort()` 用长 MEM2MEM 拷贝中途停止并确认 EN=0、标志清、可重新配置。

## 8. 资源生命周期（M2-09）

### 8.1 `deinit` 与 `close`

- 平台驱动新增 `deinit`（GPIO：`gpio::deinit(pin)` → MODER=00/PUPDR=00/AF 清零；SPI：SPE=0、CR1/CR2=0、rcc disable；
  I2C：PE=0、CR1=0、rcc disable；UART：CR1=0、CR3=0、rcc disable；Timer：CEN=0、DIER=0、rcc disable；EXTI：IMR 清位、清 pending；DMA stream：`abort()`）。
- HAL 句柄新增 `close(self) -> Result<(), HalError>`：先 `deinit` 硬件（含释放引脚为高阻输入），再让各 claim 字段在函数末尾 `Drop` 释放占用并注销回收 token。
  `Drop` **保持保守**（只释放占用登记与注销 token，不碰硬件）：避免析构顺序问题与"释放引脚后被其它外设接管但硬件仍使能"的隐性破坏（M1.2 §14 的规则保留）。
- 句柄的 `Drop` 对已安装中断的句柄（Serial/Timer/ExtiInput/IrqLine）执行"关 NVIC + 卸 handler"（纯安全收尾，不改变外设配置）。

### 8.2 任务终止回收（`hal::reclaim` + 内核任务退出钩子）

- 内核（`kernel/port.rs` + `kernel/sched.rs`，仅新增函数指针契约与两处调用，不改调度逻辑）：
  `port::install_task_exit(fn(usize))`；`sched::exit_current()` 在 TCB 退役后、`request_switch` 前调用；`sched::terminate(index)` 在临界区外、请求切换前调用。
  钩子运行在任务上下文、中断开启；契约：不得阻塞/加锁/调用内核阻塞 API，只能做有界寄存器操作与原子操作（HAL 的释放函数满足）。
- `hal::reclaim`：
  ```rust
  pub type Releaser = fn(u64);
  pub struct Tracked { /* slot, key, owner */ }
  impl Tracked {
      pub fn register(key: u64, release: Releaser) -> Option<Tracked>; // 仅当调度器已启动、非 ISR、表有空位时登记 owner=current_index
      pub fn adopt_current(&self) -> bool; // 把 owner 改成当前任务（DeviceSlot::take 时调用：所有权随句柄移动）
      pub fn owner(&self) -> Option<usize>;
  }
  impl Drop for Tracked { /* 释放槽位 */ }
  pub fn install();       // runtime::boot() 在 hal 打开时调用；安装内核任务退出钩子（幂等）
  pub fn tracked_count() -> usize; // 诊断
  ```
  固定表 `MAX_TRACKED = 32`，所有变更在 `kernel::port::critical` 内完成（原子字段仅为满足 `Sync`）。表满/启动前/ISR 中 → 返回 `None`（句柄仍工作，但不受回收保护；`tracked_count` 可诊断；文档写明上限）。
- 句柄在构造时 `Tracked::register(key, releaser)`（每句柄一个 token，key 编码该句柄拥有的全部资源：引脚 `(port,pin)`、外设实例、DMA 流、IRQ 号）；
  释放函数在 `hal::stm32f4` 定义（`release_gpio/release_spi/release_i2c/release_serial/release_dma_mem/release_irq/release_timer/release_exti`）：
  deinit 硬件 + `hal::pin::raw_release` + `PeripheralClaim::raw_release` + `StreamClaim::raw_release` + `hal::irq::Claim::raw_release` + `arch::irq::unregister`。全部幂等。
- `applications::DeviceSlot::take()` 在返回句柄前调用 `Tracked::adopt_current()`（通过 `hal::reclaim::TrackedResource` trait 提供 `token(&self)`）；
  这样 bootstrap 阶段创建、经槽交给任务的句柄，所有权在 `take()` 时转移到真正使用它的任务 → 该任务被终止时由钩子回收。`put()` 前（槽内待取）仍归创建者。
- 适用范围与边界（如实）：只覆盖经 HAL 适配器构造并登记成功的句柄；直接平台调用/自测句柄不受保护；DMA 外设传输进行中被终止不会自动中止（外设可能仍使能 → 释放函数会 `abort()` 流并关 DMAEN）；
  任务在持有 `BusLock` 时被终止：内核既有的 `release_mutexes_owned_by` 会移交该内核 Mutex（BusLock 内部即内核 Mutex，登记于 `sync::TRACKED` 上限 16），但**不保证**共享总线的中间状态（CS 可能保持有效）→ 规则：持有共享总线事务的任务不得被终止。
- 验证（F405 + mock）：子任务经 HAL 创建 `GpioOutput(PA0)` / `DmaMem2Mem(1)` / `IrqLine(39)` 并登记；`tasks::task_terminate` 后断言
  `is_claimed` 全为 false、可重新占用、PA0 恢复输入（MODER 读回 0）；自删除路径同样验证。

### 8.3 并发压力验证

- F405 实机：主任务创建 `SharedSpiBus<Spi>`，`DeviceSlot::lease()` 得 `&'static`，两个同优先级任务各持一个 `SharedSpiDevice`（CS=PA4 / PB0），
  在 SPI 内部环回模式下各做 N 次事务（每次写不同模式字节并校验回读），结束后断言：两任务完成、所有数据一致、`contention()>0`（确实发生竞争）、
  锁已释放。若内部环回与多设备 CS 组合在实机不成立则保留交替事务证据并把并发压测降级为 mock/文档标注（以实测为准）。

## 9. 关键 API 变化（M1.2 → M2）

| 位置 | M1.2 | M2 |
| --- | --- | --- |
| arch | 无外部中断注册 | `arch::armv7m::irq::{register,unregister,registered,in_isr}` + 自建 `__INTERRUPTS` |
| kernel | `port::{install,install_tickless,is_installed,…}` | + `install_in_isr/in_isr`、`install_task_exit/task_exit`（仅钩子） |
| `hal::irq` | `Claim` 占用 | + `raw_release`；`IrqLine::install_handler/uninstall_handler/handler`；`Drop` 关 IRQ 并卸 handler；`set_priority -> Result` 拒绝抢占内核保留优先级 |
| `hal::stm32f4` | Gpio/Spi/I2c/Serial/DwtDelay/DmaMem2Mem/IrqLine | + `close()`、`ExtiInput`、`Timer`、`SpiBus<u16>`、`Spi::transfer_dma`、`Serial::{enable_rx_interrupt,enable_tx_interrupt,disable_interrupts,try_read,available,rx_overruns,rx_errors,write_async,tx_pending,tx_flush,write_dma,read_dma,exchange_dma}`、`I2c::recover`、`Stm32f4Clock`、`exti_clear_pending` |
| `hal::serial` | ErrorKind/Error/ErrorType/Read/Write | + `RingBuffer<N>` |
| `hal::dma` | StreamClaim/MemCopy | + `raw_release` |
| `hal::timer`（新） | — | `Timer` trait（`resolution_hz/start_oneshot/start_periodic/stop/is_running/fires/counter`） |
| `hal::clock`（新） | — | `Clock`/`ClockProfile` |
| `hal::reclaim`（新） | — | `Tracked::{register,adopt_current,owner}`、`TrackedResource`、`install`、`tracked_count` |
| `hal::HalError` | 6 变体 | + `Overrun`（serial Overrun / SPI Overrun 映射；Timeout 不再映射为 SPI Overrun） |
| `platform::stm32f4` | clock/dma/i2c/iwdg/spi/uart | + `rcc`、`pinmux`、`exti`、`timer`；spi/i2c/uart/dma/gpio 增删见 §4..§8 |
| `hal::mock` | MockPin/SpiBus/I2c/Uart/Delay/Dma/Irq | + mock 侧 `RingBuffer` 纯逻辑测试（结构本身在 `hal::serial`）；`MockSpiBus` 可选实现 `SpiBus<u16>` 回环以测试泛型驱动 |

## 10. 验证计划（F405 优先；证据绑定源码 commit）

### 10.1 新增自测项（`src/selftest.rs`，仅 `arch-armv7m + platform-stm32f4*`）

| tally 名 | 断言要点 |
| --- | --- |
| `m2.irq_registry_and_exti` | `IrqLine::claim(irq)+install_handler`；handler 被 NVIC 真实触发（EXTI line8=PD8 按键，Falling；`software_trigger` 置 pending → ISR 执行）；ISR 内 `port::in_isr()==true`、任务内 false；handler 计数==1；pending 清；读回 EXTI IMR/RTSR/EXTICR；重复安装/重复 claim 拒绝；优先级低于内核保留值被拒；Drop 后 handler 已卸、NVIC 禁用、Claim 可重占；未注册 IRQ 不发生（不使能）。**真实引脚边沿 NOT VERIFIED（无接线仪器）** |
| `m2.timer_oneshot_periodic` | TIM2 1 MHz：`resolution_hz==1_000_000`、PSC 读回；单次 1000 µs：DWT 实测 ≈1 ms（±5%）、fires==1、CEN 自动清 0；周期 500 µs：fires 在 2.5 ms 窗口内 ≥4、stop 后不再增长（再等 1 ms 不变）；`counter` 单调；重复 claim 拒绝；Drop/close 后 S1 UIE 清、时钟禁用可读 |
| `m2.uart_irq_ring` | 半双工 HDSEL 内部环回：使能 RX 中断后轮询写 6 字节 → ISR 入环，`available()==6`、逐字节相等、`rx_errors()==0`；`write_async` 12 字节 → `tx_flush` → RX 环收到 12 字节相同、`tx_pending()==0`；再写 200 字节（> 环容量）验证 TX 环回压/`write_async` 返回计数与 `tx_flush` 后全部到达 RX（RX 环同时只 128 → 需要边 flush 边取；改为发送 200 但 RX 环会溢出 → 用 `try_read` 边取？同任务不能并发。改：验证 `write_async(150)` 返回 ≤128 且 `tx_flush` 成功后 RX 环溢出计数 >0（证明溢出计数生效）与 RX 环内容为新字节尾部；`rx_overruns()` 反映 ORE） |
| `m2.spi_config_and_dma` | 配置读回：LSBFIRST/DFF/DS/CPOL/CPHA/分频；16 位内部环回 `SpiBus<u16>` 收发一致；8 位在 16 位配置下 `Err(Config)`；非法 data_bits 拒绝；pinmux 非法引脚组合拒绝（如 SPI1 用 PA0）；`transfer_dma` 内部环回 8 字节一致、两流 NDTR==0、EN=0、CR2 DMAEN 清除 |
| `m2.i2c_repeated_start_recover` | 无器件：`write_read(0x3C,&[..],&mut[..])` → `Err(NoAck)`（第一次地址 NACK）；`transaction(&mut [Write(&[0x00]), Read(&mut buf)])` 走合并路径 → `Err(NoAck)`；`recover()` 后 CR2/CCR/TRISE/CR1 恢复、`SR2.BUSY==0`、无残留错误位；`pinmux` 非法引脚拒绝。数据相位 NOT VERIFIED |
| `m2.dma_peripheral` | USART1 HDSEL：`exchange_dma` 8 字节 TX→RX 逐字节相等（NDTR 计数 8）；`write_dma` 后 NDTR==0、TC 置位、无 TE/FE；`read_dma` 空转超时返回 `Err(Timeout)` 并干净中止（DMAR 清、流 EN=0）；CCM/长度不等/SPI2 拒绝；中途 `abort()` 后 EN=0、标志清、可重配。SPI1 已含于上项 |
| `m2.lifecycle_reclaim` | 任务终止回收（GPIO/DmaMem2Mem/IrqLine 三资源 + 硬件读回）；自删除路径；`Tracked` 表计数归零；`close()` 后硬件 deinit 读回（SPI CR1 SPE=0、I2C CR1 PE=0、UART CR1=0、pin MODER=0）且可重占；正常 Drop 不 deinit（硬件保持，读回验证） |
| `m2.shared_bus_concurrency` | 双任务 SharedSpiBus 内部环回 N 次事务数据一致 + contention>0 + 锁释放（若实机组合不成立 → 记录实测并降级） |
| `hal.mock_traits` 扩展 | `RingBuffer` 满/空/回绕/溢出计数；（mock 下）`Tracked` adopt/owner 语义不依赖硬件 |

### 10.2 回归

- QEMU ARM `./run.sh --check --selftest`：三项纯度检查（新增文件自动纳入；`arch/armv7m/irq.rs` 在 arch 中不得出现 `hal::`；platform 不依赖 hal）+ 原断言 + mock 新断言。
- RISC-V `./run.sh --arch riscv --selftest`：原断言回归（hal 不启用；新 arch 模块不编译）。
- F407 / H743 `cargo check`；F405 `--app` 回归；`scripts/status.sh --check`。
- 实机日志入 `docs/evidence/`；`results.jsonl` 记录绑定被测源码 commit。

## 11. 实施顺序（将按此提交）

1. 审计 + 设计 + 评审（本文档 §0 记录）。
2. 架构/内核钩子 + IRQ 分发器 + `IrqLine` handler + EXTI + 测试（`m2.irq_registry_and_exti`）。
3. RCC/pinmux/时钟换算 + Timer 驱动 + HAL Timer/Clock + 测试（`m2.timer_oneshot_periodic`）。
4. SPI 配置扩展（位序/位宽/错误路径/ deinit）；I2C 事务内核（write_read/recover）；测试（`m2.spi_config_and_dma` 的 SPI 部分、`m2.i2c_repeated_start_recover`）。
5. UART 中断 RX/TX + RingBuffer；DMA 平台扩展 + USART1/SPI1 DMA；测试（`m2.uart_irq_ring`、`m2.dma_peripheral`、`m2.spi_config_and_dma` 的 DMA 部分）。
6. `deinit/close` + `reclaim` + 内核任务退出钩子 + 并发压测；测试（`m2.lifecycle_reclaim`、`m2.shared_bus_concurrency`）。
7. 文档/STATUS/CHANGELOG/checkpoint/handover/roadmap/hardware-validation；证据日志；分阶段提交并普通 fast-forward 推送 `refactor/architecture-m1`。

## 12. 风险与未解决项（必须如实保留）

- **真实器件缺失**：I2C 从器件、SPI Flash/传感器、外部 UART 设备均不存在于当前 F405 板 → 所有"真实外设数据相位"保持 `NOT VERIFIED`；内部环回/HDSEL 自环比外部接线弱，只在文档中标为"芯片内部自收验证"。
- **任务终止回收**：仅覆盖经 HAL 登记且在表容量（32）内的句柄；bootstrap 创建的句柄须经 `DeviceSlot::take()` 转移所有权；平台直调句柄不受保护；持有共享总线/BusLock 的任务被终止的中间状态不保证；持有 DMA 外设传输的句柄被终止会中止流但外设可能停在半帧。
- **ISR 安全**：`fn()` handler 无法类型化禁止阻塞调用；靠 `in_isr()` + `BusLock` 拒绝 + 文档纪律；未加入编译期上下文检查。
- **Timer 中断延迟/抖动**：1 µs 分辨率是计数分辨率，不是中断延迟；未做实时性统计（仅测 DWT 窗口近似）；TIM2/TIM5 32 位、TIM3/TIM4 16 位周期上限不同（文档写明）。
- **DMA**：仅 USART1/SPI1 外设方向；仅字节宽度与阻塞轮询；无循环/双缓冲/FIFO/突发/DMA 中断异步；通道映射来自 RM0090，若与具体硅片修订不符需实测修正（本轮以 F405 实机自收验证为准）；CCM 检查只覆盖适配器包装的路径。
- **I2C repeated START 数据相位**：无器件 → 未验证；NACK/错误/恢复路径可验证。
- **SPI 位宽 4..15 位、硬件 NSS、CRC、TI 模式**：不实现。
- **UART**：仅 8N1、USART1..3 的 pinmux 表只收 LQFP64 常见引脚；TX/RX 拆分、异步 Future、DMA 中断模式不实现；错误种类累计位图不去重（ORE 后可能持续）。
- **时钟回退**：HSE 失败回退 HSI 后外设时钟频率变化（定时器分辨率按运行期时钟自适应）；时钟树仍固定配置，未提供运行期重配 API。
- **SMP/多核**：未实现；回收登记表与占用位图均为单核假设。
- **格式基线**：全仓 rustfmt 基线不干净（既有差异），本轮只保证新增/重写文件与新增行。
