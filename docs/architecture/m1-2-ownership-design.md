# KestrelOS M1.2 资源所有权设计（Phase B，已评审，已实施）

> 日期：2026-12-22。输入：[m1-2-resource-audit.md](m1-2-resource-audit.md)（Phase A 现状审计，基线 `1505762`）。
> 本文是 M1.2 的**所有权设计 + 实施结果对照**；状态标注与代码/证据一致：已实现 / 未实现（明确标注）。
> 约束：保持 M1 分层（Kernel 不依赖 Board；HAL 不依赖 Board；Driver 不依赖具体 Board；Application 不碰寄存器；
> Platform 写 MCU 实现；Board 描述与分配板级资源）；无动态分配、无 Workspace 拆分、不换调度器、不实现 SMP。

## 0. 架构评审记录

- 评审方式：Phase B 设计稿先交「首席架构师」技术评审与「副架构师」需求/验收口径评审（两路独立只读评审）。
- 结论：两路均为**有条件通过**；提出的必须修改项已全部落实到最终设计与代码：
  - 总线锁活性：单核抢占下裸自旋会死锁 → 改用内核带优先级继承的阻塞互斥锁 `kernel::sync::Mutex`（§5/§9）。
  - 共享总线的 `'static` 存放：`DeviceSlot::lease()` 提供一次性 `&'static T`；当前示例应用不使用共享总线，共享总线能力由 HAL + 自测验证，跨任务用法与边界写明（§2/§5/§14）。
  - IRQ：平台无关的 `hal::irq::Claim` 只做占用位图；寄存器操作在 `hal::stm32f4::IrqLine`（持 Claim）。`Controller` trait 只保留给 mock 测试桩（§9）。
  - 自测编排：`Board::claim()` 同一次启动只调用一次（`hal.mock_traits` 的 board 段）；`m7.hal_stm32f4` 不 claim Board，只测 HAL 句柄占用（§12）。
  - 口径：占用随句柄 `Drop` 释放；"重复 init 被拒绝"只对**同时存活**的句柄成立；注册表只在走它的调用上生效，直调 Platform/Arch 可绕过（§2/§14）。
  - 外设实例级占用：引脚位图之外增加 `PeripheralClaim`（SPI/USART/I2C 实例），换引脚重复 init 也会被拒绝（§4）。
  - SPI 错误路径：失败后先**尽力 flush（有界等空闲）**再释放 CS，保留原始总线错误（§5）。
  - 应用纯度门禁：`run.sh --check` 的 HAL 扫描覆盖 `src/hal/*.rs`（排除适配器），并禁止 `applications/` 出现 `Board::claim/take`、`hal::stm32f4`、`hal::mock`、板级原始引脚（§13）。
  - 已知边界补全：任务被终止时栈上句柄不会 `Drop`（占用直到复位）；串口 `Drop` 不关闭 USART（§7/§14）。

## 1. 目标与非目标

**目标**：Board 唯一获取且不可复制；GPIO 引脚唯一所有者且输入/输出/复用规则类型化；SPI 总线去 `Copy`、支持一总线多片选设备、整段事务互斥与错误恢复；I2C 唯一所有权 + 多设备共享 + 互斥粒度 + repeated START 如实标注；UART 唯一所有权/重复初始化拒绝/TX-RX 生命周期与阻塞共享规则；DMA stream 占用与缓冲区/完成状态边界；IRQ 占用登记与 handler 现状；Application/Task 资源传递闭环（Runtime → Board → Application split → Task 只拿自己的句柄）。

**非目标（未实现，不得写成已实现）**：SMP/多核调度/IPI/跨核锁；动态分配或引用计数句柄；中断驱动 I/O、DMA 外设方向、异步驱动；动态 IRQ handler 注册框架（仍是 `cortex-m-rt` 静态向量表）；`Serial` TX/RX 拆分；I2C repeated START；独立应用 crate / Workspace 拆分。

## 2. 所有权模型与三层纵深防御

```
runtime::boot()
  ├─ platform::current::init()                    （芯片级，不碰 Board）
  └─ board::Board::claim() -> Result<Board, _>    （静态 AtomicBool；全局只成功一次）
        └─ application::main(board: Board)        （Board 按值传入，!Copy，不能再次获取）
              └─ board.split() -> BoardResources  （纯描述 → move-only 资源包装；不写寄存器）
                    ├─ led1: LedResource    → into_output() → HalLedOutput   （占 PB12）
                    ├─ led2: LedResource    → into_output() → HalLedOutput   （占 PB13）
                    ├─ button: ButtonResource → into_input() → HalButtonInput（占 PD8）
                    ├─ spi1: Spi1Resource   → into_device(cfg) → SpiDeviceCs / into_bus / into_parts
                    ├─ usart1: Usart1Resource → into_serial(baud) → Serial    （占 USART1+PA9/PA10）
                    └─ i2c1: I2c1Resource   → into_i2c(speed) → I2c          （占 I2C1+PB6/PB7）
              └─ DeviceSlot<T>::put(handle) → 任务入口 LEDx_SLOT.take() → 句柄 move 到任务栈独占
```

| 层 | 机制 | 强制范围（如实） |
| --- | --- | --- |
| 类型层（编译期） | 资源句柄 `!Copy`/`!Clone`；资源包装只提供消费式 `into_*`；`Board` 字段私有、板级描述模块私有 | 消除"同一句柄被复制/同一包装初始化两次"的写法；不阻止绕过 Board 直接调 HAL/Platform 构造器 |
| 运行期登记表 | `hal::pin::{PinClaim, PeripheralClaim}`、`hal::dma::StreamClaim`、`hal::irq::Claim`、`Board::claim()` 的 `AtomicBool` | **只对经过它的调用生效**：直调 `platform::gpio::init_*`、`platform::stm32f4::*::init`、`arch::armv7m::nvic::*`、`MockPin::output` 不经过登记（平台层是受信底层，应用被纯度检查禁止直连）。因此是"纵深防御"，不是"任何一层单独都不可绕过" |
| 锁层 | `hal::lock::BusLock`（内核 `Mutex`：阻塞 + 优先级继承）包住 `SharedSpiBus`/`SharedI2c` 的整段事务 | 仅任务上下文；ISR 不得取锁；单核假设 |

**语义差别**：`Board::claim()` 是**一次性永久**（直到复位）；引脚/外设/DMA/IRQ 的占用是**占用期有效**，句柄 `Drop` 后释放、可再次占用。

`DeviceSlot<T>` 的状态机：`EMPTY→WRITING→FILLED→TAKEN`（move 交接）或 `FILLED→LEASED`（发布一次性 `&'static T`，此后不可 `take`/`put`）。`unsafe impl<T> Sync` 的依据：三个转移都由 `AtomicU8` 的 CAS 互斥，`UnsafeCell<Option<T>>` 只在胜出者的窗口里访问。**没有** `static BOARD`/`static ALL_RESOURCES` 之类聚合全局；槽是模块私有 `static`，一个槽只放一个任务专用的一个句柄。

## 3. Board（M12-01，已实现）

- `boards/kestrel_f405/mod.rs` 与 `boards/qemu_mock/mod.rs` 同形：
  - `pub fn claim() -> Result<Board, BoardError>`：`static BOARD_CLAIMED: AtomicBool` 的 CAS；第二次 `Err(BoardError::AlreadyClaimed)`。
  - `Board` **不 derive `Copy/Clone`**，字段私有；只读访问器 `name() -> &'static str`、`config() -> BoardConfig`（纯值快照）。
  - `pub fn split(self) -> BoardResources`：消耗 `Board`，把私有描述移入 `LedResource`/`ButtonResource`（F405 另有 `Spi1Resource`/`Usart1Resource`/`I2c1Resource`）。**纯拆分不碰硬件**；未消费的资源直接 `Drop` 无副作用。
  - F405 `HalLedOutput = hal::stm32f4::GpioOutput`、`HalButtonInput = hal::stm32f4::GpioInput`；mock 均为 `hal::mock::MockPin`（`!Copy`，内存状态）。两个 Board 导出同名类型别名，应用只写 `crate::board::HalLedOutput/HalButtonInput/BoardResources`。
- Runtime（`src/runtime.rs`）：`match board::Board::claim() { Ok(b) => application::main(b), Err(_) => 打印错误 + console::halt() }`。
- 板级原始描述（`pins.rs`、`peripherals.rs`、`Led/Button/...`、`BOARD_PERIPHERALS`）不再对外公开；应用纯度检查禁止 `applications/` 出现 `Board::claim/take`、`board::pins`、`BOARD_PERIPHERALS`、`hal::stm32f4`、`hal::mock`。

## 4. GPIO（M12-02，已实现）

- `src/hal/pin.rs`（平台无关，只依赖原始 `(port_index, pin_number)` 数字，不引用 `platform::Pin`）：
  - `PinClaim::claim(port_index, pin_number) -> Result<PinClaim, HalError>`：`[AtomicU32; 11]` 位图（Port A..K × 16 引脚）；已占用/越界 → `Err(HalError::Config)`；`Drop` 清位。
  - `PeripheralClaim::claim(PeripheralKind::{Spi,Usart,I2c}, instance_index) -> Result<..., HalError>`：外设实例级位图（每类 8 实例槽，STM32F4 用 SPI/USART/I2C 各 3 个）。**同一实例换一组引脚也不能二次 init**。
  - `is_claimed`/`is_peripheral_claimed`/`claimed_count`：诊断。
- `hal::stm32f4` 句柄（`!Copy`/`!Clone`，按模式分离 trait）：
  - `GpioOutput::new(pin, initial_high) -> Result<Self, HalError>`：`claim_pin` → `gpio::init_output` → 写初值；实现 `OutputPin + StatefulOutputPin`。
  - `GpioInput::new(pin, pull) -> Result<Self, HalError>`：占引脚 → `gpio::init_input`；实现 `InputPin`。
  - 模式转换（消费式，**保留同一 claim**）：`GpioOutput::into_input(self, pull) -> Result<GpioInput, HalError>`、`GpioInput::into_output(self, initial_high) -> Result<GpioOutput, HalError>`。失败（平台无引脚）时句柄被消费、claim 被释放。
  - 复用（AF）模式不由 GPIO 句柄提供：只由外设 `init` 在占用同一 `PinClaim` 后配置（`Spi` 持 3 个引脚 claim、`I2c` 2 个、`Serial` 2 个，片选是 `GpioOutput`）。释放只能通过 `Drop` 外设句柄；释放后引脚回到未占用（硬件保持上次配置）。
  - `embedded-hal` 1.0 方向不变：输出句柄只实现输出 trait，输入句柄只实现输入 trait（不再一个 `GpioPin` 两用）。
- mock：`MockPin` 去掉 `Copy/Clone`（仍 `Debug/PartialEq/Eq`）；**不参与**物理位图（无物理引脚），仿真唯一性只由类型层保证——不得据此声称硬件已保护。
- 已知边界：句柄 `Drop` 后释放占用，所以"重复 init 被拒绝"只在第一个句柄**同时存活**时成立；任务被终止不跑 `Drop`，占用直到复位（§14）。

## 5. SPI（M12-03，已实现）

- 独占式（单设备）：`CsSpiDevice<B, CS, D>` 持有 `B`（总线）、`CS`（`GpioOutput`）、`D`，`!Copy`。`hal::stm32f4::spi_device(bus: Spi, cs: GpioOutput) -> SpiDeviceCs`；`Spi::init` 占用实例 + SCK/MISO/MOSI；`GpioOutput::new(PA4,true)` 占 CS。
- 共享式（一条总线多片选设备）：`src/hal/spi.rs`
  - `SharedSpiBus<B> { lock: BusLock, bus: UnsafeCell<B> }`（`!Copy`；`unsafe impl Sync` 仅因锁内访问）。`new(bus)`、`device(cs, delay) -> SharedSpiDevice<'_,B,CS,D>`、`with_bus(|bus|..)`（持锁整段独占，诊断/特殊序列；闭包内不得重入同一总线的设备事务——非递归互斥锁会 `fail_fast`）、`contention()`、`is_locked()`。
  - `SharedSpiDevice` 不暴露 `bus_mut`；`CsSpiDevice::bus_mut` 只存在于独占设备（`&mut self`），文档标注为故障注入/诊断后门。
  - `SpiDevice::transaction` 临界段：**`BusLock::acquire()`（整段持锁）→ 拉 CS → 按序执行操作 → 成功 flush / 失败尽力 flush → 释放 CS → `drop(guard)` 解锁**。CS 拉低失败时 `?` 提前返回，守卫 `Drop` 解锁。错误时先做一次有界 `flush()` 尽力等总线空闲（避免残余移位帧串到下一个设备），保留原始总线错误；释放 CS 的错误只在总线操作成功时返回。
- 无需 `Copy` 的根源修复：`hal::stm32f4::Spi`、`platform::stm32f4::spi::Spi` 均 `!Copy`（接收者 `&self`）；`CsSpiDevice`/`SharedSpiBus`/`SharedSpiDevice` 均 `!Copy`。**CS 独占 ≠ 总线安全**：互斥点是"锁 + CS 窗口在同一临界段"，不是谁持有 CS。
- 多设备共享的 `'static` 存放：`SharedSpiDevice<'a>` 借用 `'a SharedSpiBus`。单任务/mock/硬件自测用栈上总线即可；若要把设备交给其它任务，应用需把总线放进 `DeviceSlot<SharedSpiBus<Spi>>` 并用 `lease() -> Option<&'static SharedSpiBus<Spi>>` 取 `'static` 引用，再在其上 `device(...)`。**当前示例应用不使用 SPI/共享总线**；跨任务共享属已提供能力、未在应用层实机演示（§14）。
- JEDEC ID mock 测试保留（`drivers/official/jedec_id` 只依赖 `SpiDevice`；实机仍 `NOT VERIFIED`）。Board 只描述一路已验证 CS（PA4）；硬件"一总线两设备"演示的第二路 CS 用空闲引脚 PB0，属 HAL 能力演示而非 Board 资源。

## 6. I2C（M12-04，已实现/规则明确）

- 独占：`hal::stm32f4::I2c`（`!Copy`，占 I2C 实例 + SCL/SDA；`init` 重复返回 `Err(Config)`；Drop 释放占用，硬件保持使能——未做 `deinit`）。
- 共享：`src/hal/i2c.rs`：`SharedI2c<B> { lock: BusLock, bus: UnsafeCell<B> }`；`device(addr7) -> I2cDevice<'_,B>`（固定地址，`!Copy`）；`with_bus`（持锁；不得重入）、`contention()`、`is_locked()`。
- 互斥粒度：`I2cDevice::transaction` 对**整个 operations 切片**持锁（`BusLock`，内核 Mutex），期间无其它任务能驱动总线；trait 方法传入的 `address` 必须等于句柄固定地址，否则 `Err(HalError::Config)`（不发生事务）。
- **repeated START（M1.2 当时：不支持）**（`NOT IMPLEMENTED`）。**〔M3-4-C 文档注：M2-03 起 `hal::stm32f4::I2c::transaction` 已把相邻 `Write → Read` 合并为一次 repeated START；本条保留 M1.2 当时结论不改〕**。底层 `platform::stm32f4::i2c` 的 `write`/`read` 各自产生完整 START…STOP；`transaction` 是按序执行多条独立事务 + 全程总线锁，不是合并事务；`[Write, Read]` 不等价于 repeated START。`MockI2c::write_read` 只是 mock 的寄存器读模型。本板无 I2C 从器件（`has_i2c_devices=false`），数据收发实机 `NOT VERIFIED`。

## 7. UART（M12-05，已实现/规则明确）

- `hal::stm32f4::Serial`（`!Copy`）：`init` 占 USART 实例 + TX/RX 两个引脚 claim；同时存活时第二次 `init`（同引脚或换引脚同实例）→ `Err(Config)`。
- TX/RX 生命周期：TX 与 RX 由同一句柄持有，生命周期 = 句柄生命周期；move 给某任务后独占；`Drop` 只释放引脚占用，**不关闭 USART**（无 `deinit`；硬件保持使能，应用不得在句柄 Drop 后把同引脚改作它用）。
- 阻塞访问：沿用 polling blocking（`write`/`flush`/读首字节自旋上限 `with_spin_limit`）；不引入异步/中断/DMA I/O。
- 共享规则：同句柄只能被一个执行上下文以 `&mut self` 使用；跨任务共享必须由应用显式串行化（例如单一"串口任务"）。**TX/RX 拆分（`split`）未实现**，明确列为未提供。
- 任务终止/`Drop` 不 deinit 同 §14。

## 8. DMA（M12-06，已实现范围 / 设计边界）

- `src/hal/dma.rs`：`StreamClaim::claim(controller, stream)`，`AtomicU8` 位图按（控制器 0=DMA1/1=DMA2，stream 0..=7）；同 stream 第二次 → `Err(Config)`；Drop 清位。`is_claimed`/`contention` 诊断。
- `hal::stm32f4::DmaMem2Mem::claim(index) -> Result<Self, HalError>`：占 DMA2 stream（0..=7；非法/已占 → `Err(Config)`）；`!Copy`；`stream_index()` 诊断。旧 `new()` 已删除（原无占用保护）。
- 缓冲区生命周期：`MemCopy::copy_words(&mut self, src:&[u32], dst:&mut [u32])` 借用缓冲、**阻塞到完成或超时**才返回；缓冲必须在调用期间有效且位于 DMA 可见 SRAM（CCM 地址被 `dma::in_ccm` 拒绝）。
- 完成/错误：轮询 `wait_done`；成功时 NDTR=0 且已关 EN；超时/传输错误时先 `disable()` 再返回 `Err`，不留半配置 stream；无回调/中断通知。
- 平台驱动：`platform::stm32f4::dma::Stream` 去 `Copy`，`mem_copy_words(&Stream, …)` 改按引用（调用点同步更新）。
- **仅实现**：DMA2 内存到内存、单流、阻塞拷贝。**未实现**：stream 优先级/仲裁、外设方向 DMA（USART/SPI+DMA）、双缓冲/循环、FIFO 模式、队列、完成中断；这些只在设计文字中，不是已实现功能。

## 9. IRQ（M12-07，占用登记已实现；handler 框架未实现）

- `src/hal/irq.rs`（平台无关）：`Claim::claim(irq) -> Result<Claim, HalError>`，`AtomicU32` 位图 256 条线；已占用或 ≥256 → `Err(Config)`；`Drop` 清位；`irq()`、`is_claimed()`、`claimed_count()`。`Claim` **只表达占用**，不含寄存器操作。
- `hal::stm32f4::IrqLine::claim(irq) -> Result<Self, HalError>`：持有 `Claim`；`irq()`、`enable/disable/is_enabled/set_pending/clear_pending/is_pending`、`priority/set_priority` 都只作用于自己那条线。`hal::irq::Controller` trait 只保留给 mock 测试桩 `MockIrq`。
- **handler 注册现状（如实）**：没有动态注册/注销框架；handler 是 `cortex-m-rt` 静态向量表中链接期确定的 `extern "C" fn`。规则：① 持有 `IrqLine/Claim` 的模块负责确保对应向量已绑定有效 handler；② `claim` 不自动使能中断，默认保持关闭；③ `Drop` 只释放登记位，**不**执行 `disable()`——需要关闭中断的代码必须先显式 `disable()` 再 `Drop`；④ 未绑 handler 就使能仍会进 `DefaultHandler`（自测 IRQ 37 保持"禁用态挂起/清除、再 enable 读回、立即 disable"的顺序）。
- 残余风险：`arch::armv7m::nvic::*` 与 `platform::stm32f4::uart::enable_rx_irq` 仍直接操作 NVIC，不经过 `Claim`；目前没有任何外设驱动 claim 自己的 IRQ。登记表只约束走它的调用者，不能声称"重复注册已被硬件级防止"。
- 任务/ISR 边界：`Claim` 登记/释放与 `BusLock`、所有阻塞 HAL 操作只在任务上下文（或启动初始化阶段）使用；ISR 内不得 `claim`、不得取 `BusLock`、不得调用阻塞 HAL；ISR 与任务共享数据用内核临界区/IPC。
- 暂不重构中断框架（无 handler 表、无优先级分配器）；Board 暂不描述 IRQ。

## 10. Application / Task 传递（M12-08，已实现闭环）

- `applications/mod.rs`：`DeviceSlot<T>`（`put(&'static self, T)->bool`、`take(&'static self)->Option<T>`、`lease()->Option<&'static T>`、`is_filled`）。
- `application::main(board: Board)`：`board.name()` 打印 → `board.split()` → `my_led::start(resources)`。
- `applications/examples/my_led.rs`：
  - `static LED1_SLOT: DeviceSlot<board::HalLedOutput>`、`LED2_SLOT`、`BUTTON_SLOT: DeviceSlot<board::HalButtonInput>`（模块私有）。
  - `start(resources)`：解构 `BoardResources { led1, led2, button, .. }`（F405 未用的 SPI1/USART1/I2C1 资源保持未初始化并被丢弃）→ `into_output()/into_input()` 得三个唯一句柄 → 各 `put` 进入自己任务的槽 → `task_create(blinker1/2/button_watch, 名称/栈 512/优先级 3 不变, param = null_mut, prio)`。
  - 任务入口 `extern "C" fn blinker1(_param:*mut u8)->!` 第一件事 `LED1_SLOT.take()`，句柄 move 到任务栈独占使用；`take` 第二次返回 `None`（打印诊断并停驻）。**没有** `Board::take()/claim()`；没有把整块 Board 或 BoardResources 交给任务；没有"全部硬件资源"全局。
  - `BUTTON_FLG: AtomicBool` 保留（非硬件资源的共享标志，与原行为一致）。
- 为什么不用 `param: *mut u8` 传递句柄：`TaskEntry` 的参数是无类型裸指针，把 `T` 还原要靠调用方类型正确，写错即 UB。改为"槽的类型即句柄类型、任务入口只对自己的槽调用 `take()`"，**不存在类型擦除/错误 transmute**；`param` 传 `null_mut()`（与改造前的任务创建形式一致）。`DeviceSlot<T>` 本身仍是应用私有静态槽：一次写入、一次取走、不提供 `&T` 共享访问（`lease` 仅供 `'static` 总线对象，且进入 `LEASED` 后不可再取），因此是显式一次性交接而不是隐式共享。
- 边界：任务被终止不跑 `Drop` → 其栈上句柄的占用（引脚/外设/DMA/IRQ）直到复位才释放；持有设备句柄的任务不得自行终止/被终止后继续使用设备。单核原子状态机假设；SMP 未实现。

## 11. 关键 API 变化（M1/M1.1 → M1.2）

| 位置 | M1.1 | M1.2 |
| --- | --- | --- |
| Board | `Board::take() -> Board`（const，任意次），`Board: Copy`；公开字段 `leds/button/peripherals/config/name` | `Board::claim() -> Result<Board, BoardError>`（全局一次）；`Board: !Copy` 字段私有；`name()`/`config()`/`split()` |
| Board 资源 | `board.led_output(led) -> Option<HalPin>`、`button_input(button)`（可重复调用、每次重新 init） | `split() -> BoardResources { led1: LedResource, led2, button, spi1, usart1, i2c1 }`；`LedResource::into_output() -> Result<HalLedOutput, HalError>`、`ButtonResource::into_input()`、`Spi1Resource::{into_bus, into_parts, into_device}`、`Usart1Resource::into_serial(cfg: UartConfig)`、`I2c1Resource::into_i2c(cfg: I2cConfig)`（全部消费式一次） |
| GPIO | `hal::stm32f4::GpioPin`（Copy，输入输出同一个类型），`GpioPin::new(pin)` 不初始化 | `GpioOutput`（OutputPin+StatefulOutputPin）/`GpioInput`（InputPin），`!Copy`；`::new(pin, …) -> Result<_, HalError>`；`into_input(pull)`/`into_output(initial)`；`pin()` |
| 引脚/外设占用 | 无 | `hal::pin::{PinClaim::claim(port,pin), PeripheralClaim::claim(kind,index), is_claimed, is_peripheral_claimed}` |
| SPI | `hal::stm32f4::Spi: Copy`；`spi_device(bus, cs_pin: Pin) -> Option<SpiDeviceCs>`；`CsSpiDevice`（总线可复制） | `Spi: !Copy`（占实例+3 引脚，`init -> Result`）；`spi_device(bus: Spi, cs: GpioOutput) -> SpiDeviceCs`；新增 `SharedSpiBus::new/device/with_bus/contention/is_locked`、`SharedSpiDevice::{stats,cs,delay,is_active_low,bus_contention,active_high}`；`CsSpiDevice`/`SharedSpiDevice` 失败后尽力 flush 再释放 CS |
| I2C | `hal::stm32f4::I2c: Copy` | `I2c: !Copy`（占实例+2 引脚）；新增 `hal::i2c::{SharedI2c, I2cDevice}`（固定地址、trait `transaction` 校验地址并全程持锁） |
| UART | `hal::stm32f4::Serial: Copy` | `Serial: !Copy`（占实例+2 引脚）；`brr/effective_baud/with_spin_limit` 改 `&self`/消费式；无 split |
| DMA | `DmaMem2Mem::new(index) -> Option<Self>`、Copy；`dma::mem_copy_words(Stream,..)` | `DmaMem2Mem::claim(index) -> Result<Self, HalError>`、`!Copy`、`stream_index()`；`hal::dma::StreamClaim`；`mem_copy_words(&Stream,..)` |
| IRQ | `Nvic`（unit）实现 `Controller`，任意构造、任意 irq 号 | `hal::irq::Claim`（占用）；`stm32f4::IrqLine::claim(irq) -> Result`，`Controller` 仅 `MockIrq` |
| 平台驱动 | `spi::Spi/i2c::I2c/uart::Uart/dma::Stream` 为 `Copy`，方法取 `self` | 全部 `!Copy`；方法取 `&self`（`Uart`/`Dma` 等私有辅助同改）；`Stream` 增 `Debug` |
| 应用 | 任务内 `Board::take()`；`HalPin` 别名 | `DeviceSlot<T>` + `board::{HalLedOutput, HalButtonInput, BoardResources}`；任务入口 `SLOT.take()`；无 `Board::take/claim` |

## 12. 验证结果（Phase D，证据绑定被测源码 commit；数字只写 STATUS.md）

顺序：**F405 实机** → ARM QEMU → RISC-V QEMU 回归 → status 门禁。

1. **F405 实机 release 自测**（`./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 45`，日志入 `docs/evidence/`）：
   `m7.hal_stm32f4` 新增/保持的断言全部通过——GPIO 重复占用拒绝/模式往返/Drop 后重占；USART1、SPI1 持有期间重复 init 被拒绝；独占 `spi_device`（PA4 CS）事务；共享 SPI 总线两设备（PA4/PB0）交替事务 + 锁持有/释放 + CS 读回高；I2C 重复 init 拒绝 + `SharedI2c` 地址校验/持锁；`DmaMem2Mem::claim(0)` 重复 claim 拒绝 + 拷贝；`IrqLine::claim(37)` 重复 claim 拒绝 + 使能/挂起/禁用读回。
   `hal.mock_traits`（同一次实机启动内运行）中 `board_driver` 段：`Board::claim()` 成功、二次 claim 被拒、LED1（PB12）初值高、BUTTON（PD8）输入可读；`ownership` 段全部 true。
2. **F405 实机 `--app`**（`./scripts/hw.sh --chip f405 --app --speed 1000`，日志入 `docs/evidence/`）：结果 `ran`；横幅 `应用目录：applications/   板级：kestrel-f405 (…)`，无 `[my_led] … 未分配/重复分配` 诊断 → 三个任务从各自槽取到句柄并运行。LED 闪烁/按键为肉眼现象，自动化只证"烧录并运行、无错误诊断"。
3. **ARM QEMU**（`./run.sh --check --selftest`）：三项纯度检查 OK（HAL 扫描现覆盖 `src/hal/*.rs` 除适配器 + 新增 `applications` 禁止自行获取 Board/直连适配器）；`hal.mock_traits` 含 `ownership` 段（PinClaim/PeripheralClaim/StreamClaim/Claim 重复占用拒绝 + Drop 后可重占；`SharedSpiBus` 两设备交替事务、各自 CS 历史 `[low,high]`、锁在 `with_bus` 内持有/之后释放、错误路径 CS 释放且 stats 3/3/3、错误后另一设备仍可事务；`SharedI2c` 固定地址、地址不匹配 `Err(Config)`、持锁/释放）。已知 KI-035 归档类：开发期间一次预跑出现 `sched.delay_accuracy` 失败（40/41，`hal.mock_traits` 通过；该次未入库），按约定复跑一次后全部通过；正式取证运行一次通过（数字见 STATUS.md）。
4. **RISC-V QEMU**（`./run.sh --arch riscv --selftest`）：不启用 `hal`，回归不变（数字见 STATUS.md）。
5. **`./scripts/status.sh --check`**：四项 OK（见 STATUS AUTOGEN 与 results.jsonl）。
6. **格式**：新增文件 `src/hal/{lock,pin,i2c}.rs` 与本次重写/修改的 `boards/kestrel_f405/mod.rs`、`boards/qemu_mock/mod.rs`、`applications/{mod.rs,examples/my_led.rs}`、`src/hal/{mod,spi,stm32f4}.rs` 通过 `rustfmt --edition 2024 --check`；`src/selftest.rs` 新增/修改行的 rustfmt 差异为 0（全文件仍有 68 处与基线相同的既有差异，未全仓格式化）；`cargo check` 各目标仅保留改造前已有的 8 条库告警（无新增告警）。
7. 未做/无法做的实机项：真实 SPI Flash/I2C 从设备/环回接线（`NOT VERIFIED`）；F407/H743 本轮只做编译检查（未上实机）；F405 `--app` 的 LED/按键现象属肉眼观察。

## 13. 实施顺序与提交（实际）

1. HAL 基础：`hal/lock.rs`（内核 Mutex 包装）、`hal/pin.rs`（引脚+外设实例占用）、`hal/dma.rs`（StreamClaim）、`hal/irq.rs`（Claim）。
2. 平台驱动去 `Copy`/接收者改 `&self`；HAL 适配器新句柄（`GpioOutput/GpioInput/Spi/I2c/Serial/DmaMem2Mem/IrqLine`）；`hal/spi.rs` 共享总线、`hal/i2c.rs` 共享 I2C、`MockPin` 去 `Copy`。
3. Board：`claim()`/`split()` + 资源包装（F405 与 qemu_mock 同形）。
4. Runtime + `DeviceSlot` + `my_led` 改造。
5. 自测更新（`hal.mock_traits` 的 ownership 段、`m7.hal_stm32f4` 新增实机断言；调用点全部迁移）与 `run.sh` 纯度门禁扩展。
6. 文档/证据/STATUS/CHANGELOG/检查点/交接/路线图；分阶段提交并普通 fast-forward 推送 `refactor/architecture-m1`（提交清单见最终报告/STATUS §12）。
7. `docs/architecture/architecture-spec.md`/`module-boundaries.md`/`board-design.md`/`application-development.md`/`resource-ownership.md` 同步 M1.2 规则与"未实现"清单。

## 14. 风险与未解决项（必须如实保留）

- **任务终止泄漏占用**：`DeviceSlot` 中未取走或已取到任务栈上的句柄，在任务被 `task_terminate/delete_self` 时不会 `Drop` → 引脚/外设/DMA/IRQ 占用直到复位；无回收机制。规则：持有设备句柄的任务不得终止。
- **Drop ≠ deinit**：`Serial`/`Spi`/`I2c`/`GpioOutput` 的 `Drop` 只释放登记位，不关闭外设/不改回输入模式；串口尤其不得在 Drop 后复用其引脚（USART 仍使能驱动它们）。未提供 `deinit()`。
- **占用是合作协议**：直调 Platform/Arch（`platform::gpio::init_*`、`spi/i2c/uart::init`、`arch::nvic`、`uart::enable_rx_irq`）或 `MockPin::output` 绕过所有登记；现有平台级自测（`m7.gpio_alt_and_nvic` 等）仍是直调。IRQ 登记与静态向量表无强制关联。
- **中断/任务边界**：`BusLock` 是内核 Mutex，只在任务上下文有效（需当前任务）；ISR 内取锁/阻塞操作不允许。单核假设，无 SMP/跨核互斥/IPI。
- **共享总线/多任务**：`SharedSpiBus`/`SharedI2c` 的整段互斥由内核 Mutex 提供（优先级继承/阻塞/非递归）；等待者优先级继承的开销、无超时永久等待；跨任务共享需静态存放总线（`DeviceSlot::lease`），示例应用未使用，仅 HAL 层/自测验证（mock + F405 实机单任务交替事务），**未**做双任务并发压测。
- **UART**：无 TX/RX split、无中断/DMA 接收/发送、无环形缓冲；跨任务共享需应用显式串行化。
- **I2C**：无 repeated START（**〔M3-4-C 注：M2-03 起已支持相邻 `Write → Read` 合并〕**）；`transaction` 是多条独立事务 + 总线锁；无真实从器件，数据通路 `NOT VERIFIED`。
- **DMA**：仅 DMA2 MEM2MEM 阻塞单流；无外设方向 DMA/异步/中断/队列/FIFO/循环模式。
- **SPI/Ownership 的物理边界**：Board 只描述 PA4 一路 CS；F405 "共享总线两设备"用空闲 PB0 演示；真实 SPI Flash 未接，JEDEC 仍 mock 回环 `Ok(JedecId{0,0,0})`。
- **Mock 差异**：`MockPin` 不参与物理引脚位图；QEMU 通过只证明类型层/位图逻辑/mock 总线语义，不能替代实机 GPIO 证据。
- **H743/F407**：本轮仅编译检查，未实机复跑；H743 仍无 Board/HAL/`--app`。
- **格式基线**：全仓 rustfmt 基线不干净（既有差异未修）；本轮只保证新增/重写文件通过检查。
