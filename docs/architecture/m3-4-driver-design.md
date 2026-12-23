# M3-4-B 设计：通用 Driver 设备模型（Device / Bus / Driver）

> 阶段：M3-4（Driver Ecosystem）· B 阶段（设计）
> 审计输入：[`m3-4-driver-audit.md`](m3-4-driver-audit.md)（`9637867`）；硬件盘点：[`../evidence/f405-hardware-inventory-2026-12-23.md`](../evidence/f405-hardware-inventory-2026-12-23.md)
> 独立性检查方法验证：`docs/evidence/m3-4-b-driver-independence-method-2026-12-23.log`
> 状态：**设计稿，待首席架构师审查**；本阶段**不含任何可执行代码改动**。
> **M3-4-D（首个真实驱动）仍处于硬件事实阻塞状态**（审计 §6：板上 0 个已确认器件）。
> 严格禁止：虚构板载器件、写具体传感器驱动、I2C 全地址枚举、Flash 擦除或其他破坏性硬件操作（本阶段均未做）。

---

## 0. 摘要（做了什么决定）

| 主题 | 决定 | 章节 |
| --- | --- | --- |
| Device 模型 | **不引入"通用 Device trait 框架"**；设备句柄 = 驱动自己的泛型 struct（`!Copy`，静态分配）；设备元数据/状态由两个**小类型**承载：`drivers::device::{DeviceState, DeviceHealth}`；Board 用 `DeviceSpec` 描述"连接事实" | §4 |
| Bus 语义 | **复用** `SharedSpiBus`/`SharedSpiDevice`/`SharedI2c`/`I2cDevice`/`CsSpiDevice`/`BusLock`；**只补缺口**：锁超时、静态共享槽、I2C 总线恢复入口、SPI 事务前 CS 归位 | §5 |
| 事务原子性 | 既有契约（M1.2/M2）**不变**，不重写；仅在文档里把"5 步窗口"写成可验收的合同，并补"超时/终止"两条边 | §5.2–5.4 |
| 锁超时 | `BusLock::acquire_timeout(Timeout)` 复用内核 `Mutex::lock_timeout`；错误映射到 `HalError::Timeout`（**不新增 HalError 变体**，用计数器区分） | §5.3 |
| 任务终止回收 | 复用内核 `release_mutexes_owned_by` 与 `hal::reclaim`；新增**共享 SPI 事务开始前的 CS 归位**（孤儿 CS 自愈 + 计数）；残留风险如实写明 | §5.4 |
| 错误恢复 | 新增 `hal::bus::RecoverableBus` + `SharedI2c::recover()`（持锁）；SPI 无总线级 reset → 标注 `NOT IMPLEMENTED`；设备级恢复由驱动 `recover()` + `DeviceHealth` 承担 | §5.5 |
| 配置入口 | 四层归属表（Board=连接事实 / Driver=协议默认 / HAL=总线时序 / App=运行参数）；Board 新增 `devices.rs` 的 `DeviceSpec` 与 **空表** `DEVICES` | §6 |
| Driver 独立性 | 两层验证：既有 grep + **新增跨 ISA 编译检查**（RISC-V + `hal` 目标编 drivers）；方法已用负例验证；独立 crate 方案**评估后暂不做** | §7 |
| SMP/AMP | 只写约束与接缝，**不实现** | §8 |
| I2C repeated START 文档矛盾 | 设计层结论（已支持合并语义）+ C 阶段 9 个文件的具体修正清单 | §9 |

---

## 1. 目标、非目标与约束

### 1.1 目标（对应任务书 §4、§5）

1. 设备驱动与具体 MCU 解耦；与底层总线实现解耦（只依赖 `hal` trait）。
2. 多设备共享 SPI/I2C 总线：所有权明确、事务不交叉。
3. 统一设备标识、配置、初始化、错误状态与生命周期。
4. 统一总线和设备的错误处理与恢复语义（含超时）。
5. 给后续传感器/执行器驱动提供**最小**基础；不给 M3-4-D 提前写任何器件。

### 1.2 非目标（明确不做，避免过度设计）

- 不引入 trait 对象注册表、设备管理器、动态内存、async/Future、设备树解析、热插拔。
- 不重写 `SharedSpiBus` / `SharedSpiDevice` / `SharedI2c` / `I2cDevice` / `CsSpiDevice` / `BusLock` / `hal::reclaim` / `hal::mock` 的既有语义。
- 不实现 SMP/AMP、跨核锁、IPI。
- 不改 `platform` 层（除非 B/C 中出现必须的平台级缺口——目前**没有**）。
- 不推进 M3-4-D；不写任何具体传感器驱动；不虚构板载器件。
- 不做 I2C 全地址枚举（用户 2026-12-23 指示"暂不执行"）、不做 Flash 擦除/写入等破坏性操作。

### 1.3 硬约束

- F405 selftest 64/64、QEMU ARM 45/45、QEMU RISC-V 35/35、IWDG 正向与独立负向、DMA 生命周期**不得回归**。
- 每阶段独立提交；无实机证据的能力一律标 `NOT VERIFIED`/`NOT IMPLEMENTED`。
- 不新增依赖（当前 HAL 树依赖 `embedded-hal 1.0`；M3-4 不新增）。

---

## 2. 复用清单（M3-4 不重写的东西）

| 能力 | 现状位置 | B 阶段结论 |
| --- | --- | --- |
| 整段事务互斥锁（阻塞 + 优先级继承 + ISR 拒绝 + 竞争计数） | `src/hal/lock.rs::BusLock`（包 `kernel::sync::Mutex`） | **复用**；只加超时入口与超时计数（§5.3） |
| 一条 SPI 总线多片选设备（CS 在锁内、失败也释放 CS、失败尽力 flush） | `src/hal/spi.rs::SharedSpiBus/SharedSpiDevice` | **复用**；只加"事务前 CS 归位"与 `transaction_timeout`（§5.4/§5.3） |
| 独占 SPI 设备（自己持总线 + CS） | `src/hal/spi.rs::CsSpiDevice`、`hal::stm32f4::spi_device` | **复用，不改** |
| I2C 共享总线 + 固定地址句柄（地址不匹配 `Err(Config)`） | `src/hal/i2c.rs::SharedI2c/I2cDevice` | **复用**；加 `recover()`（§5.5）；文档修正（§9） |
| I2C 合并事务（`Write→Read` → repeated START） | `hal::stm32f4::I2c::transaction` + `should_merge_write_read` | **复用，行为不改**；只改错误文档（§9） |
| 任务终止回收（独占句柄 deinit + 清占用） | `src/hal/reclaim.rs` + `kernel::port::task_exit` | **复用**；共享总线场景的缺口在 §5.4 处理 |
| 任务句柄一次性交接 | `applications::DeviceSlot<T>` | **复用，不改**；共享总线另加 HAL 层共享槽（§5.1） |
| 有界自旋 vs 任务阻塞 | `hal::block::{wait_until, WaitMode, Timeout}` | **复用**；驱动不得用自旋冒充阻塞 |
| 统一错误类型与 trait 映射 | `hal::HalError` | **复用**；不新增变体（§5.3 理由） |
| mock 面 | `hal::mock::{MockPin, MockSpiBus, MockI2c, MockDelay, …}` | **复用**；`MockI2c` 已是 8 字节寄存器文件模型，后续按 D 需要小幅扩展（§5.6） |
| Board 外设单一事实来源 | `boards/kestrel_f405/peripherals.rs::BOARD_PERIPHERALS` | **复用**；设备**连接事实**另表（§6.3） |
| 纯度检查 | `run.sh` L172–193 | **复用**；加跨 ISA 编译检查（§7） |

> 规则：**一个能力只有一个实现**。上表已有的一律不新增"包装器"；新增类型必须说明"为什么现有类型不能直接满足"（每一节都写了这条）。

---

## 3. 分层与职责边界（Device / Bus / Driver / Board / HAL / Platform）

```text
Application（装配 + 运行参数 + 任务/周期决策）
      │  使用 Board 暴露的设备资源与驱动类型；不碰寄存器/引脚/协议
      ▼
Board（连接事实：哪个总线、7 位地址或软件片选、可选中断脚、逻辑名）
      │  不实现协议；不写寄存器；不决定协议参数
      ▼
Driver（协议/寄存器序列 + 设备状态 + 恢复策略；只依赖 hal trait）
      │  只看到 SpiDevice<u8> / I2c<SevenBitAddress> / OutputPin / DelayNs / HalError
      ▼
HAL（总线事务语义、共享与互斥、错误语义、超时、mock）
      │  hal/stm32f4 适配器只在 hal 层出现；mock 与真实现同 trait
      ▼
Platform（STM32F4 外设寄存器：SPI/I2C/GPIO/RCC/DMA/NVIC）
      ▼
Hardware
```

### 3.1 每层的"该做什么 / 不该做什么 / 机械约束"

| 层 | 该做 | 不该做 | 机械约束（现状 → 本设计新增） |
| --- | --- | --- | --- |
| Application | 取 Board 资源、构造驱动句柄、创建任务、给运行参数 | 引脚/地址/寄存器常数；直接 `hal::stm32f4`；自行 `Board::claim` | `run.sh` grep（已有）；**新增**：应用不得出现驱动寄存器常数（约定，不机械检查） |
| Board | 引脚/外设实例/默认总线配置；**已确认器件**的连接事实 | 器件协议、寄存器序列、驱动类型名（不写 `use crate::drivers::…`） | `boards/` 禁寄存器访问（已有）；**新增**：`boards/` 禁 `crate::drivers::`（C 阶段加入 grep） |
| Driver | 协议、寄存器、解析、设备状态与恢复 | `platform::*`、`crate::board`、寄存器地址形式的外设访问、`kernel::*`/`tasks::*`、阻塞循环、`Board::claim` | `drivers/` grep（已有）；**新增**：跨 ISA 编译检查（§7） |
| HAL | 事务边界、共享互斥、错误/超时语义、mock | 任何具体器件协议、器件型号字符串 | `src/hal/*.rs`（除 `stm32f4.rs`）禁寄存器/架构（已有）；禁 `board::`（已有） |
| Platform | 外设寄存器与引脚复用 | HAL/Board/Driver 依赖 | `src/platform/` 禁 `hal::`/`board::`（已有） |

### 3.2 判定问题（放代码前的四个问题）

1. 这段代码提到具体芯片的寄存器/引脚号吗？→ 是：Platform 或 HAL 适配器。
2. 提到具体器件的寄存器/位定义/协议序列吗？→ 是：Driver。
3. 提到"这块板的某个器件接到哪"（地址、片选、中断脚）吗？→ 是：Board。
4. 只提到"跑多快、什么时候跑、要什么数据"吗？→ 是：Application。

---

## 4. 设备模型（Device）

### 4.1 设计取舍：为什么不是 "Device trait 框架"

审计与任务书都要求"不为了抽象而抽象"。Rust 的泛型 + 静态分发足以表达"设备"；引入 `trait Device` + 注册表会带来：

- 需要 trait 对象（`dyn`）或枚举擦除 → 要么动态内存，要么一个大枚举；
- 每个驱动被迫实现统一方法集（而传感器、存储、执行器的 API 形状差异很大）；
- 设备类型在编译期再也无法知道"用哪条总线/是否有中断脚"，失去静态检查。

**决定**：设备 = **驱动的一个泛型 struct**（`!Copy`，字段私有，持有已初始化的 HAL 设备句柄 + 协议配置 + `DeviceHealth`）；跨设备只有两个**小类型**共享（状态与健康度）和一个**板级描述**（连接事实，§6）。这是 M3-4-B 最重要的一个决定。

### 4.2 `drivers::device`（芯片无关，新建，C 阶段落地）

```rust
// drivers/device.rs —— 只依赖 core；不含任何平台/寄存器/芯片符号

/// 设备生命周期状态（粗粒度；不做"恢复中"等中间态，避免状态机膨胀）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceState {
    /// 已构造但没有成功 init（或刚被 reset）。
    Uninitialized,
    /// 最近一次 init/read 成功。
    Ready,
    /// 最近一次操作失败（需要调用方 decide：重试/恢复/停机）。
    Faulted,
}

/// 设备健康度：状态 + 计数（驱动内部持有；只读暴露给应用）。
#[derive(Debug, Clone, Copy)]
pub struct DeviceHealth {
    state: DeviceState,
    ok: u32,
    err: u32,
}

impl DeviceHealth {
    pub const fn new() -> Self;              // Uninitialized, 0, 0
    pub fn state(&self) -> DeviceState;
    pub fn ok_count(&self) -> u32;
    pub fn err_count(&self) -> u32;
    /// 操作成功：`ok+=1`，状态 → `Ready`。
    pub fn note_ok(&mut self);
    /// 操作失败：`err+=1`，状态 → `Faulted`（错误本身由调用方返回，不吞掉）。
    pub fn note_err(&mut self);
    /// 重新初始化成功后调用（等价 `note_ok`，但语义上清 `Faulted`）。
    pub fn mark_ready(&mut self);
}
```

**依据**：审计 P4（无设备级错误状态/恢复语义）。**边界**：`DeviceHealth` 不做策略（不自动重试、不自动恢复）；策略属于应用或驱动的显式 `recover()`。

### 4.3 设备句柄契约（每个驱动都要遵守）

```text
一个驱动模块必须有：
  1. 身份常量   pub const DRIVER: &str = "<模块名>";        // 诊断用，不是类型
  2. 协议配置   pub struct Config { … }  +  Default（合理的上电默认值，写明出处）
  3. 设备句柄   pub struct <Device><D: <总线 trait>> { dev: D, cfg: Config, health: DeviceHealth }
  4. 构造       pub fn new(dev: D, cfg: Config) -> Self        // 不访问总线、不 panic
  5. 识别       pub fn identify(&mut self) -> Result<Id, D::Error>   // 读 ID/WHO_AM_I
  6. 初始化     pub fn init(&mut self) -> Result<(), D::Error>       // 写协议配置；成功 mark_ready
  7. 数据访问   pub fn read_raw(&mut self) -> Result<Raw, D::Error>  // 只返回原始值
  8. 解析       pub fn parse(raw: Raw) -> Scaled（纯函数、可在 mock/主机上测）
  9. 健康/恢复  pub fn state(&self) -> DeviceState; pub fn health(&self) -> DeviceHealth;
                pub fn recover(&mut self) -> Result<(), D::Error>   // = 重新 init（幂等）
```

规则：

- **写操作（`init`、配置、`recover`）必须经 `SpiDevice::transaction` / `I2c::transaction`**，让片选/地址/持锁窗口由 HAL 保证；驱动**不得**自己 `set_low/set_high` 片选。
- **不得**在驱动内部 `loop {}` 无限重试；重试次数（若有）写在 `Config` 里且为有界常量；等待用 `hal::wait_until`（`Spin` 仅用于极短寄存器轮询；更长等待交回调用方或 `Block`）。
- **不得**吞错误：所有失败路径 `note_err()` 后**返回** `Err(e)`。
- 驱动**不依赖** `kernel`/`tasks`；"什么时候读"由应用的任务决定。
- 现有示例 `drivers/official/jedec_id.rs`（自由函数 `read<D: SpiDevice<u8>>`）**保持兼容不改**；新驱动按上述形状写。`jedec_id` 若将来需要状态/健康度，可加一个薄包装 struct，不改 `read()` 签名。

### 4.4 生命周期

| 阶段 | 谁负责 | 说明 |
| --- | --- | --- |
| 构造 | Application（`Device::new(hal_dev, cfg)`） | 纯值，不访问硬件；`!Copy`，只能被一个任务持有 |
| 识别/初始化 | Application 在启动任务里调 `identify()`、`init()` | 失败 → 应用决定重试/报错/停机；驱动把状态置 `Faulted` |
| 运行 | 应用任务循环调用 `read_raw()` | 每次成功/失败更新 `DeviceHealth` |
| 恢复 | 应用在 `Faulted` 后调 `recover()`（必要时先调总线 `recover()`，§5.5） | 幂等；失败保持 `Faulted` |
| 析构 | `Drop`（句柄被 drop 时释放 HAL 占用） | 任务**不得**在持有设备句柄时被终止（与 M1.2 同一条约束，见 §5.4） |

### 4.5 明确不做的设备能力（防止过度设计）

- 不提供 `trait Device` / `dyn Device` / 设备注册表 / 按名字查找设备。
- 不提供中断驱动（DRDY → 事件）的设备模型：`hal::stm32f4::ExtiInput` 存在但**非平台无关**（审计 P2）；M3-4-D 若需要，先做"读就绪引脚"（轮询 `InputPin`）或仅在 D 里评估；`DeviceSpec.irq` 只是**连接事实**（引脚），不代表已有中断读取设施。
- 不做电源管理、不做多个运行配置（profile）切换。

---

## 5. 总线模型（Bus）

### 5.1 共享总线的静态存放：`hal::slot::SharedSlot<T>`（新增，C）

**缺口**：现在要把一条总线共享给多个任务，只能把它放进 `static`。`applications::DeviceSlot<T>` 能做（`put`/`lease`），但它在 **applications 层**（HAL/Board/驱动不得依赖它）；自测里目前是临时自建的 `UnsafeCell<Option<SharedSpiBus<Spi>>>`（`selftest.rs` 里的 `SHARED_SPI`）。这是审计 P1 的一半根因。

**决定**：在 HAL 增加一个**只做"发布一次 → 取 `&'static` 引用"**的小类型；`DeviceSlot<T>` **不改**（它服务"一次性 move 交接"语义，两者语义不同，强行合并会改应用层行为）。

```rust
// src/hal/slot.rs
/// 一次性发布并共享引用的静态槽（SMP 未实现；单核下用原子状态机 + Release/Acquire 保证可见性）。
pub struct SharedSlot<T> { /* UnsafeCell<Option<T>> + AtomicU8 */ }

impl<T> SharedSlot<T> {
    pub const fn new() -> Self;
    /// 发布（只能成功一次）。成功即对象永久驻留，之后只能取共享引用。
    pub fn publish(&'static self, value: T) -> bool;
    /// 取 `'static` 共享引用；未发布返回 `None`。
    pub fn get(&'static self) -> Option<&'static T>;
    pub fn is_published(&self) -> bool;
}
```

语义对照（写进文档，避免"两个槽"混淆）：

| 类型 | 层 | 服务语义 | 成功后 | 典型用途 |
| --- | --- | --- | --- | --- |
| `applications::DeviceSlot<T>` | Application | **一次性 move 交接**给某个任务 | 值被 `take()` 到任务栈 | LED/按键等独占句柄交给对应任务 |
| `hal::slot::SharedSlot<T>` | HAL | **发布一次**、多任务共享 `&'static` | 值永久驻留，只能 `get()` | `SharedSpiBus`/`SharedI2c` 这类多设备共享总线 |

### 5.2 事务原子性（既有合同，不改实现；写清楚值得测的条款）

现状实现（`hal/spi.rs` `SharedSpiDevice::transaction`，`hal/i2c.rs` `I2cDevice::transaction`）已满足下列**合同**，M3-4 只是把合同写成验收项：

1. **互斥窗口 = 锁 + CS（SPI）/ 地址（I2C）**：取锁 → 选中 → 全部操作 → flush（成功）→ 释放选中 → 释放锁。
2. **错误路径不泄漏锁**：任何 `?`/提前返回都经 RAII（`LockGuard`）释放锁；SPI 失败前尽力 `flush` 一次（不覆盖原始错误）。
3. **CS 覆盖完整事务**：一个 `transaction()` 内 CS 只拉低一次、只抬高一次；操作出错也抬高。
4. **事务之间不交叉**：同总线上不同设备的 `transaction()` 不会交错（锁保证）；`with_bus` 与设备事务互斥。
5. **重入禁止**：`with_bus` 闭包里再取同一总线锁会 `fail_fast`（`lock.rs` 的 `in_isr`/非递归规则）；**驱动不得在 `transaction` 内调用 `with_bus`**（写进驱动契约 §4.3）。

**不做的事**：不改 `bus.read/write` 内部的寄存器轮询实现；不把 SPI 数据面/I2C 数据相位"实现出来"（那属于 M2 冻结范围，缺硬件）。

### 5.3 锁超时（审计 P3；C 实施）

**现状**：`BusLock::acquire()` 走 `Mutex::lock()`（永久等待）；`kernel::sync::Mutex::lock_timeout(Timeout)` 已存在但 HAL 没暴露。

**新增（不改变现有 API 语义）**：

```rust
// src/hal/lock.rs
impl BusLock {
    /// 限时取锁：成功返回守卫；超时返回 `Err(WaitError::Timeout)`（返回时不持锁）。
    pub fn acquire_timeout(&self, timeout: crate::kernel::ipc::Timeout)
        -> Result<LockGuard<'_>, crate::kernel::ipc::WaitError>;
    /// 发生过多少次"取锁超时"（诊断/自测）。
    pub fn timeouts(&self) -> u32;
}
// src/hal/spi.rs / i2c.rs（共享设备新增 inherent 方法；trait 实现保持 Forever）
impl<'a, B, CS, D> SharedSpiDevice<'a, B, CS, D>
where B: SpiBus<u8, Error = HalError>, CS: OutputPin<Error = HalError>, D: DelayNs {
    /// 带"等锁超时"的事务；语义与 `SpiDevice::transaction` 完全相同，只是取锁有界。
    pub fn transaction_timeout(&mut self, timeout: Timeout,
        ops: &mut [embedded_hal::spi::Operation<'_, u8>]) -> Result<(), HalError>;
}
impl<B> I2cDevice<'_, B>
where B: I2c<SevenBitAddress, Error = HalError> {
    pub fn transaction_timeout(&mut self, timeout: Timeout,
        ops: &mut [embedded_hal::i2c::Operation<'_>]) -> Result<(), HalError>;
}
impl<B: RecoverableBus> SharedI2c<B> {
    pub fn recover_timeout(&self, timeout: Timeout) -> Result<(), HalError>; // 取锁有界
}
```

**错误映射决定**：等锁超时 → **`HalError::Timeout`**。

- 理由：不新增 `HalError` 变体——`HalError` 同时实现 4 个 trait 的 `Error`（`digital/spi/i2c/serial`），加变体会波及所有 `match` 点与 4 张映射表；而"等锁超时"与"等硬件标志超时"对上游的可操作含义相同（重试/放弃）。
- 可诊断性由计数器提供：`BusLock::contention()`（已有）+ `BusLock::timeouts()`（新增）+ 设备 `DeviceHealth.err_count()`。
- trait `SpiDevice::transaction` / `I2c::transaction` 的默认实现继续用**永久等待**（embedded-hal 1.0 的 trait 没有超时参数）；需要边界的驱动调用上面的 inherent 方法并把 `Timeout` 放自己的 `Config`。
- ISR 上下文：`acquire_timeout` 与 `acquire` 一样在 ISR 里 `fail_fast`（沿用 `lock.rs` 的既有规则）。

**不做**：不给 `CsSpiDevice`（独占通道，无锁竞争）加超时参数；不改 `Mutex`/调度器。

### 5.4 任务终止后的资源回收与 CS 收尾（审计 P5；C 实施，风险如实记录）

**已有**：
- 内核 `release_mutexes_owned_by` 会释放被终止任务持有的总线 `Mutex`（所以等待者不会永久卡死）；
- `hal::reclaim` 对独占句柄（GPIO/SPI/I2C/UART/DMA/IRQ/Timer/EXTI）做 deinit + 清占用；
- 共享总线对象在 `SharedSpiBus::new`/`SharedI2c::new` 时 `disarm` 回收记录（不会有任务退出把别人在用的总线拆掉）；
- `reclaim.rs` 模块文档已如实标注残留："共享总线事务进行到一半时任务被终止的中间状态不保证（CS 可能保持有效）"。

**新增（最小、可验证、不改变正常路径语义）**：**共享 SPI 事务开始前对片选做"归位"**。

- 进入 `SharedSpiDevice::transaction(_timeout)` 时，先写一次**无效电平**（active_low → high；active_high → low）；若读回状态显示它此前**仍为有效电平**，说明上一个持有者（很可能是被终止的任务）没有释放片选 → 计入设备计数器 `cs_orphans`。
- 需要把 `SharedSpiDevice` 的 `CS` 约束从 `OutputPin` 收紧为 `OutputPin + StatefulOutputPin`（`hal::stm32f4::GpioOutput`、`hal::mock::MockPin` 都已实现；`CsSpiDevice` 不变，仍只要求 `OutputPin`）。
- 效果：**下一个事务自动把孤儿片选收回**，总线上其它设备不会被一块"永远选中"的从设备拖死；同时留下可断言的计数（`>0` 证明路径被走到）。
- 仍**不保证**：被终止任务那一笔事务的完整性（从设备可能只收到半帧）。这一点继续作为**文档约束**：*持有共享总线事务的任务不得被终止*；应用应让持设备句柄/做总线事务的任务常驻（与 M1.2 的 `DeviceSlot` 约束一致）。

**不做**：不做"任务退出时由内核回调来拉高 CS"（需要在 `hal::reclaim` 增加板级/引脚释放函数 + 与 SPI 设备句柄的生命周期耦合，收益 < 复杂度；归位法已足以避免"一条总线被一块从设备长期占死"）。

### 5.5 错误恢复（审计 P4；C 实施）

**总线级**：

```rust
// src/hal/bus.rs（或 hal/mod.rs）
/// 可做"总线级恢复"的 HAL 总线（寄存器复位/重写配置；具体实现见平台适配器）。
pub trait RecoverableBus {
    /// 恢复到已初始化、空闲、配置不变的状态；不允许改变引脚占用与时钟配置。
    fn recover_bus(&mut self) -> Result<(), HalError>;
}
```

- `hal::stm32f4::I2c` 实现：委托既有 `I2c::recover()`（SWRST + 重写 `CR2/CCR/TRISE/CR1`；**不做 9 脉冲消死锁**，旧限制保留）。
- `hal::mock::MockI2c` 实现（可注入失败，用于自测覆盖错误分支）。
- `SharedI2c::recover(&self)` / `recover_timeout(&self, t)`：**取锁 → `recover_bus()` → 释放锁**；因此恢复不会打断另一个任务正在进行的事务。
- **SPI：`NOT IMPLEMENTED`**。HAL 的 `Spi` 没有总线级复位入口（只有每次传输失败后的标志清理）；M3-4 不为其造一个新的复位流程（风险大于收益），文档如实标注。若将来需要：`RecoverableBus for Spi` 可通过"清标志 + 等空闲 + 重写 CR1"实现，届时按新阶段立项。

**设备级**：

- 驱动 `recover()`：按 §4.3 约定 = 重新 `identify`/`init`（幂等）；失败保持 `Faulted`。
- 推荐的应用侧恢复序列（写进文档与 F 阶段指南）：
  `read 失败 → 设备 recover() → 若仍失败且 Error 为 Bus/Timeout → SharedI2c::recover()（仅 I2C）→ 再 recover 设备 → 仍失败：记 `Faulted`、降级/停机`。
- **不做**：自动重试策略、看门狗式的设备管理任务、错误日志环形缓冲。

### 5.6 mock 与测试桩（C 可选，按 D 需要）

现状：`MockI2c` 已有 8 字节寄存器文件 + 寄存器指针（可做 `WHO_AM_I` 类读取的测试）；`MockSpiBus` 是回环（不是寄存器模型）。设计结论：

- I2C 器件测试：**复用 `MockI2c`**，按需加只读访问器（`regs()`/`set_reg()`）而不改字段类型；
- SPI 器件测试：若 M3-4-D 选 SPI 器件，C 阶段加一个**最小寄存器映射桩**（按操作序列解释命令字：写寄存器/读寄存器/读 ID），放在 `hal::mock`（平台无关）；若 D 选 I2C 器件则**不做**（不提前造）。
- 任何 mock 断言在文档里都标 `mock，非实机`。

---

## 6. 配置入口（Board / Driver / HAL / Application）

### 6.1 归属表（谁写什么）

| 配置 | 归属 | 位置 | 示例 |
| --- | --- | --- | --- |
| 芯片/引脚/外设实例（哪个 SPI、哪几个脚、软件片选哪脚） | **Board** | `boards/<board>/pins.rs`、`peripherals.rs` | `SPI1_SCK=PA5`、`SPI1_CS=PA4` |
| 器件连接事实（挂哪条总线、7 位地址或片选、可选中断脚、逻辑名） | **Board** | `boards/<board>/devices.rs`（新建，C） | `DeviceSpec { name:"…", driver:"…", link: DeviceLink::I2c{instance, addr7}, irq: None }` |
| 总线时序（SPI 模式/分频、I2C 时钟、UART 帧格式） | **HAL/Platform 类型，Board 给默认值** | `platform/config.rs`（M3-1 已有）+ `BOARD_PERIPHERALS` 默认值 | `SpiConfig::mode0(4)`、`I2cConfig::new(100_000)` |
| 器件协议参数（量程/ODR/滤波/寄存器默认值） | **Driver** | `drivers/official/<name>.rs::Config` + `Default` | `<Device>::Config::default()` |
| 运行参数（采样周期、阈值、使能、重试次数上限） | **Application** | `applications/…` | `imu_period_ms` |

**判定规则**：一个值若换一块板就要改 → Board；换一个芯片/总线时序才改 → HAL/Platform；换一个器件型号才改 → Driver；只有应用才关心 → Application。

### 6.2 "加一个设备要改哪里"（检查表；也是"配置入口是否清晰"的验收标准）

| 步骤 | 文件 | 是否必须 |
| --- | --- | --- |
| 1. 描述连接（总线/地址或片选/中断脚/逻辑名） | `boards/<board>/devices.rs` 的 `DEVICES` 一行 | 必须（仅已确认器件） |
| 2. 若该总线还没被描述（新引脚/新实例） | `boards/<board>/peripherals.rs` | 按需 |
| 3. 写驱动（协议/寄存器/解析） | `drivers/official/<name>.rs` + `drivers/official/mod.rs` | 必须 |
| 4. 装配与任务（`Device::new(...)`、周期、错误策略） | `applications/…` | 必须 |
| 5. HAL/Platform | — | **通常不动**（只有需要新外设能力时才动，属新阶段） |

**反例（不允许的写法）**：应用里写 `I2cConfig::new(400_000)` 或 `board::pins::I2C1_SCL`；Board 里写器件寄存器序列；Driver 里出现引脚号/引脚名；HAL 里出现器件型号字符串。

### 6.3 Board 设备描述形态（C 落地；**当前为空表**）

```rust
// boards/kestrel_f405/devices.rs（形态；C 阶段落地）
use crate::platform::Pin;
use crate::platform::stm32f4::{i2c, spi};

/// 器件与总线的**连接事实**（Board 层；不含任何器件协议）。
#[derive(Clone, Copy)]
pub enum DeviceLink {
    /// 挂在某条 I2C 上的 7 位地址器件。
    I2c { instance: i2c::Instance, addr7: u8 },
    /// 挂在某条 SPI 上、由软件片选选中的器件。
    Spi { instance: spi::Instance, cs: Pin, active_low: bool },
}

/// 一个**已确认存在**的板载器件描述。
#[derive(Clone, Copy)]
pub struct DeviceSpec {
    /// 板级逻辑名（日志/诊断，唯一）。
    pub name: &'static str,
    /// 驱动模块名（诊断用，不是类型）。
    pub driver: &'static str,
    /// 连接事实。
    pub link: DeviceLink,
    /// 数据就绪/中断引脚（已确认才填；未确认填 `None`）。
    pub irq: Option<Pin>,
}

/// 本板**已确认存在**的器件表。
///
/// 当前为**空**：`docs/architecture/m3-4-driver-audit.md` §5.2 的硬件盘点结论是
/// "0 个器件被确认存在"。加入条目前提：型号、地址/片选、接线都有实机证据或用户确认。
/// **不得根据常见飞控配置猜测填入。**
pub const DEVICES: &[DeviceSpec] = &[];
```

`Board` 侧只新增只读访问器 `board.devices() -> &'static [DeviceSpec]`（或直接 `pub const DEVICES`）；**不**新增"设备构造器"（Board 不出现 `crate::drivers::…`）。应用按表/按需装配：

```rust
// 伪代码（C 之后的样子；不是当前代码）
let res = board.split();
let i2c = res.i2c1.into_device(cfg)/* 或 into_bus → SharedI2c */;
```

> 说明：应用如何把"Board 的外设资源"变成"共享总线 + 设备句柄"的胶水代码（例如把 `SharedSpiBus` 发布进 `SharedSlot`）在 C 阶段以一个**不依赖任何真实器件**的示例/自测覆盖（mock 器件），不虚构板载器件。

### 6.4 Board 层的新增机械约束（C 阶段加到 `run.sh --check`）

`boards/` 里**禁止**出现 `crate::drivers::` 与 `drivers::`（Board 不依赖驱动类型；连接事实用字符串名表达）。

---

## 7. Driver 脱离 STM32 的真实编译验证（任务书 §5 第 6 条）

### 7.1 现状（审计 Q5）

- `drivers` 只在 `hal` feature 下编译（`src/lib.rs` L90–91）；默认 QEMU ARM 构建（无 STM32 平台）会编译它；
- RISC-V 构建（`--no-default-features`）**不带 `hal`** → drivers 不参与编译；
- 现有 `run.sh --check` 只有 grep（`drivers/` 禁 `platform::|stm32|qemu|0x400|0xE000|volatile|cortex_m`）。

### 7.2 设计的方法（两层，必须同时有）

**层 1：静态 grep（已有，保留）** —— 抓"坏符号"（`platform::`、`stm32`、寄存器地址、`volatile`、`cortex_m`）。

**层 2：跨 ISA 编译检查（新增，C）** —— 把 `hal` 打开在**非 STM32** 目标上编译，让 `drivers` 真正参与编译：

```bash
cargo +stable check --target riscv32imac-unknown-none-elf --no-default-features \
  --features arch-riscv32,platform-qemu-virt-riscv32,hal
```

（在 F405 构建之外，RISC-V 侧没有 `platform::stm32f4` / `hal::stm32f4`，因此驱动若引用它们会**编译失败**。）

**为什么两层都要**（本次实测证明）：`crate::platform::Pin` 这类**ISA 无关**类型在 RISC-V 构建里**存在**，只靠层 2 抓不到；反过来，`platform::stm32f4::…` 这类只在 STM32 平台存在的符号，层 2 能抓。

### 7.3 方法验证（2026-12-23 实测，原始记录在 `docs/evidence/m3-4-b-driver-independence-method-2026-12-23.log`）

| 实验 | 注入到 `drivers/official/mod.rs` 的临时代码 | 层 2（RISC-V+hal） | 层 2（F405 ARM） | 层 1（grep） |
| --- | --- | --- | --- | --- |
| A | `crate::platform::stm32f4::spi::{init,Instance,Config}` | **失败**（`E0433 cannot find stm32f4 in platform`） | 通过（注入代码在 STM32 上是合法代码） | **检出** |
| B | `crate::platform::Pin::new(Port::A, 5)`（ISA 无关） | 通过（**抓不到**） | 通过 | **检出** |
| — | 恢复原文件后 | 通过 | — | 无输出 |

结论：**层 2 能证明"驱动不依赖 STM32/ARM 专属 API"，层 1 负责"驱动不依赖 `platform`/寄存器语义"**；两者合起来才等于任务书要求的"Driver 不依赖具体 MCU 的独立性检查"。两次注入都已还原（工作树干净，未提交）。

### 7.4 落地位置（C）

- 把层 2 加进 `run.sh --check`（或独立 `scripts/driver-independence.sh` 并由 `--check` 调用；二选一在 C 定稿，优先 `run.sh --check` 单入口以免"两个检查入口"）。
- 层 1 grep 扩展：`boards/` 禁 `crate::drivers::`（§6.4）；`drivers/` 追加禁 `crate::board`（现状未被 grep 覆盖，只是"碰巧没写"）。
- **不做**：把 `drivers/` 拆成独立 crate（评估结论见下）。

### 7.5 评估：要不要拆独立 crate

| 方案 | 收益 | 代价 | 结论 |
| --- | --- | --- | --- |
| 保持 `drivers/` 在同 crate，靠 grep + 跨 ISA 编译 | 零重构；已有纯度检查 | 依赖只靠机械检查，不是类型系统 | **选它（M3-4）** |
| 拆 `kestrel-drivers` crate | compiler 强制"驱动只依赖 HAL trait" | 需要先把 `hal` trait 面抽成独立 crate 或用 path 依赖引用 `kestrel`（`hal` 现在在 `kestrel` 内、且 `hal` 又依赖 `kernel`）→ 牵动 M1/M2 已冻结结构 | 写入后续阶段候选，不在 M3-4 做 |

---

## 8. SMP / AMP 扩展空间（保留，不实现）

只加约束，不写多核代码（沿用 [`multicore-constraints.md`](multicore-constraints.md)）：

| 约束 | 说明 | 接缝（将来） |
| --- | --- | --- |
| C1 驱动 API 不含"当前任务/当前核"概念 | 驱动只吃 HAL 句柄与配置；调度/优先级/亲和性属于应用与内核 | SMP 时驱动无需改 |
| C2 设备句柄 `!Copy`、静态归属 | 一个设备句柄只属于一个任务；不共享可变引用 | 跨核共享需设备管理器（不在本阶段） |
| C3 总线互斥经 `BusLock` | `BusLock` 包内核 `Mutex`（含优先级继承）；SMP 需要跨核锁 | 换 `BusLock` 的内部实现即可，总线/驱动 API 不变 |
| C4 共享槽/句柄状态机是单核原子 | `SharedSlot`、`DeviceSlot` 用 `AtomicU8` + Release/Acquire | SMP 需跨核可见性约定；文档标注"单核假设" |
| C5 中断/DRDY 不在驱动模型内 | ISR 上下文的 `fail_fast`（`in_isr`）是单核判定 | SMP 需每核 `in_isr` 与跨核 IPI 语义 |

`M3-4` 不新增任何 SMP 分支、不加锁排序假设、不在驱动里写核号。

---

## 9. I2C repeated START 的文档矛盾：结论与修正方案（任务书 §10 第 10 条）

### 9.1 事实（审计 §3 Q4，已实机验证）

- `hal::stm32f4::I2c::transaction`（`src/hal/stm32f4.rs` L965–1000）用 `should_merge_write_read` 把**相邻的 `Operation::Write` + `Operation::Read`** 合并成一次 `write_read()`（`START → addr(W) → wr… → Sr → addr(R) → rd… → STOP`）；M2-03 起如此。
- `SharedI2c`/`I2cDevice` **委托** `B::transaction`，因此经共享句柄同样得到合并语义。
- 其它组合（两条 `Write`、两条 `Read`、`Read`+`Write`）仍是各自独立的 START…STOP；**单独调用 `write()`/`read()`** 也各是一条完整事务。
- 实机证据（`docs/evidence/f405-selftest-round3.log`，`87e0f20`）：`[diag] m2_i2c wr_rd_nack=true merged_nack=true write_nack=true read_nack=true recover=true … ok=true`。
- **数据相位**（ACK 之后）没有真实从设备 → 继续 `NOT VERIFIED`；`9 脉冲`消死锁**未实现**；10 位地址/SMBus 不支持。

### 9.2 设计结论（写进代码文档）

`src/hal/i2c.rs` 模块文档改为："**已支持相邻 `Write → Read` 合并（repeated START）**，由 `should_merge_write_read` 判定；其它组合为独立事务；数据相位待真实器件"。

### 9.3 C 阶段要改的文件清单（行为不变，只改声明；历史记录保留 + 加注）

| 文件 | 位置 | 处理 |
| --- | --- | --- |
| `src/hal/i2c.rs` | 模块文档 L12–16 | **改写**为 M2-03 之后的真实状态 |
| `docs/architecture/architecture-spec.md` | L119 | 改写"I2C repeated START 不支持" |
| `docs/architecture/m1-2-ownership-design.md` | L96、L184 | 顶部加注"M1.2 当时状态；M2-03 起已支持合并"并修正现状描述 |
| `docs/architecture/platform-design.md` | L45 | 修正"`transaction` 为逐条写/读无 repeated START" |
| `docs/architecture/resource-ownership.md` | L8 | 顶部约束行改为指向 m3-4 设计的现状口径 |
| `docs/context-checkpoint.md` | L36、L92 | 现状摘要改正；历史轮次保留原样并加注 |
| `STATUS.md` | L60、L200、L223、L248、L254、L275 | 现状行改正；§12 历史轮次只加注 |
| `CHANGELOG.md` | L67（M1.2 条目） | 加注"M2-03 起已支持合并 repeated START" |
| `KestrelOS_handover.md` | L17（M1.2 段） | 加注（不改历史结论） |
| `docs/development-roadmap.md`、`docs/architecture/m1-2-resource-audit.md`、`docs/architecture/m2-01-hal-api-audit.md` | 历史条目 | **不改历史**（分别为里程记录/当时审计），必要时加一行注 |

---

## 10. M3-4-C 实施清单（按依赖排序；每项都能独立验证）

| 编号 | 工作 | 文件 | 验证方式 | 风险 |
| --- | --- | --- | --- | --- |
| C1 | `BusLock::acquire_timeout` + `timeouts()` 计数 | `src/hal/lock.rs` | QEMU/mock：两任务一锁，超时返回 `Err(Timeout)`、计数器增、锁未泄漏；F405 实机：`SharedSpiDevice` 超时路径（若无竞争则 `timeouts=0` 断言 + mock 覆盖超时分支） | 低（复用 `Mutex::lock_timeout`） |
| C2 | `hal::slot::SharedSlot<T>` | `src/hal/slot.rs` + `hal/mod.rs` 导出 | QEMU/mock：publish 一次、二次发布 false、`get()` 稳定、`Sync` 用途在自测里跨任务共享 | 低 |
| C3 | `RecoverableBus` + `SharedI2c::recover/recover_timeout` + `MockI2c` 实现 | `src/hal/bus.rs`(或 mod.rs)、`i2c.rs`、`mock.rs`、`stm32f4.rs` | mock：恢复调用计数/失败注入；F405 实机：空闲总线上 `SharedI2c::recover()` → `Ok`、`SR2.BUSY=0`（复用 `m2` 的 recover 断言口径） | 低 |
| C4 | 共享 SPI 事务前 CS 归位 + `cs_orphans` 计数 + `transaction_timeout` | `src/hal/spi.rs` | mock：构造"CS 被留在有效电平"的设备 → 一次事务后 `cs_orphans=1` 且 CS 正确；F405 实机：既有 `shared_spi`/`m2_concurrency` 断言仍通过（+ `cs_orphans=0`） | 中（`StatefulOutputPin` 收紧约束；所有现有实现满足） |
| C5 | `drivers::device::{DeviceState, DeviceHealth}` | `drivers/device.rs` + `drivers/mod.rs` | QEMU：纯逻辑断言 | 低 |
| C6 | I2C repeated START 文档修正（§9.3 清单） | 文档 + `src/hal/i2c.rs` 注释 | `./scripts/status.sh --check` + `./run.sh --check` 纯度 | 低（只改声明） |
| C7 | 独立性检查落地（`run.sh --check` 加跨 ISA 检查；grep 扩展） | `run.sh` | 负例：临时注入 → 检查必须失败（方法已在 B 验证） | 低（多 ~4 s 编译） |
| C8 | Board `devices.rs`（`DeviceLink`/`DeviceSpec`/**空** `DEVICES`）+ `board.devices()` | `boards/kestrel_f405/devices.rs`、`mod.rs`、`run.sh` grep | 编译通过；`DEVICES.is_empty()` 断言（QEMU 与 F405）；`boards/` 禁 `crate::drivers::` | 低（无硬件动作） |
| C9 | （条件）SPI 寄存器映射 mock 桩 / `MockI2c` 只读访问器 | `src/hal/mock.rs` | QEMU | 仅当 D 需要 |

**C 阶段的硬性要求**：
- 不回归：F405 selftest 64/64、QEMU ARM 45/45、QEMU RISC-V 35/35、IWDG 正向/负向、DMA 生命周期；F405 实机证据在 C 结束后**重新跑一次**并记录（新增断言会让 64 变成 N，必须绑定新 commit 记录，旧 64/64 记录保留为历史）。
- 每项改动都要有对应的 mock/QEMU 断言；能在 F405 上断言的项（C1–C4、C8）必须上实机。
- 不在 C 阶段引入任何真实器件或器件协议。

---

## 11. M3-4-D / E 的前置条件与阻塞（不变）

- **D（首个真实驱动）**：仍被硬件事实阻塞（审计 §6）。解锁条件：用户提供板型/原理图/BOM/芯片丝印，或授权一次只读总线枚举（用户 2026-12-23 指示：**暂不执行**枚举）。
- 因此 C 阶段产出后，M3-4 停在"基础设施就绪、设备模型可用（有 mock 验证）、**无真实器件驱动**"的状态；不得用 mock 冒充实机。
- **E（验证）** 依赖 D；即使 D 解锁前，E 也要覆盖 C 的回归矩阵。

---

## 12. 需要首席架构师裁决/确认的事项

| 编号 | 问题 | 我的建议 |
| --- | --- | --- |
| Q1 | §5.3：锁超时统一映射到 `HalError::Timeout`（**不新增** `HalError` 变体），用 `BusLock::timeouts()` 区分诊断 | 同意（避免波及 4 张 trait 映射表） |
| Q2 | §5.4：`SharedSpiDevice` 的 `CS` 约束收紧为 `OutputPin + StatefulOutputPin`（为 CS 归位检测） | 同意（现有 `GpioOutput`/`MockPin` 均满足；`CsSpiDevice` 不变） |
| Q3 | §5.1：新增 `hal::slot::SharedSlot<T>` 而不是改造 `applications::DeviceSlot<T>` | 同意（语义不同：共享引用 vs move 交接；不动应用层） |
| Q4 | §4.2：`DeviceState`/`DeviceHealth` 放 `drivers/device.rs`（**不是** HAL） | 同意（设备概念属 Driver 层；HAL 不含器件语义） |
| Q5 | §5.5：`RecoverableBus` trait 放 `src/hal/bus.rs`，`SharedI2c::recover()` 取锁后委托；SPI 标 `NOT IMPLEMENTED` | 同意 |
| Q6 | §9.3：文档修正范围（9 个文件）+ 历史条目"只加注不改历史" | 同意 |
| Q7 | C 阶段新增断言会导致 F405 自测计数变化（64 → N） | 同意；按项目规则重跑并绑定新 commit 记录，历史 64/64 保留 |
| Q8 | §7.5：不拆 `kestrel-drivers` crate（评估后暂缓） | 同意（M3-4 范围外；先做方法验证） |
| Q9 | §4.4：设备句柄的 `init()` 由 Application 在启动任务里调用（不在 `Board` 或运行时里自动初始化） | 同意（与 M1.2 "谁持有谁初始化"一致） |

---

## 13. 任务书逐条追溯

| 任务书 | 条目 | 本设计位置 |
| --- | --- | --- |
| §4.1 Device（身份/配置/初始化/数据/错误状态/生命周期） | | §4.1–4.4 |
| §4.2 Bus（访问/互斥/错误传播/超时/恢复） | | §5.1–5.5 |
| §4.3 Device 与 Bus（多设备、CS 覆盖、地址与事务边界、不交叉） | | §5.2、§5.4 |
| §4.4 配置入口（Board/Driver/HAL/App） | | §6.1–6.4 |
| §4.5 设计原则（静态/无动态/无多余依赖/不过度抽象/不重复包装/不写型号进 HAL/单核假设/保留 SMP 空间） | | §1.2、§2、§4.1、§8 |
| §5 第 1–4 条（C 的职责） | | §10 |
| §5 第 5 条（Driver 脱离 MCU 的真实编译验证） | | §7 |
| §5 第 6 条（SMP/AMP 扩展空间，不实现） | | §8 |
| §10 第 10 条（I2C repeated START 文档修正） | | §9 |
| §9（不得虚构硬件/不得提前写驱动/不枚举/不擦 Flash） | | 全文；§6.3 空表、§11 |

---

## 14. 参考

- 审计：[`m3-4-driver-audit.md`](m3-4-driver-audit.md)
- 资源所有权：[`m1-2-ownership-design.md`](m1-2-ownership-design.md)、[`resource-ownership.md`](resource-ownership.md)
- HAL 成熟化：[`m3-3-hal-maturity.md`](m3-3-hal-maturity.md)（`WaitMode`/阻塞语义）
- 平台组织：[`m2-07-platform-organization.md`](m2-07-platform-organization.md)
- I2C 事务内核：[`m2-hal-platform-design.md`](m2-hal-platform-design.md) §6.2
- 多核约束：[`multicore-constraints.md`](multicore-constraints.md)
- 证据格式与口径：[`m2-08-verification-system.md`](m2-08-verification-system.md)
- 硬件盘点（本次）：[`../evidence/f405-hardware-inventory-2026-12-23.md`](../evidence/f405-hardware-inventory-2026-12-23.md)

---

## 15. M3-4-C 实施与验收（2026-12-23，代码提交 `0c570a6`；首席架构师 Q1–Q9 全部批准后执行）

### 15.1 落地对照（§10 清单 → 实际）

| 编号 | 结果 | 落地位置 | 与设计的差异 / 备注 |
| --- | --- | --- | --- |
| C1 | ✅ | `src/hal/lock.rs`(`acquire_timeout`/`timeouts`)、`spi.rs`(`transaction_timeout`)、`i2c.rs`(`transaction_timeout`/`recover_timeout`)、`i2c.rs`(`SharedI2c::lock_timeouts`)、`spi.rs`(`SharedSpiBus::lock_timeouts`) | `SharedSpiDevice` 内部抽出 `transaction_locked`（等锁方式参数化 + 孤儿归位）；trait 实现继续永久等待 |
| C2 | ✅ | `src/hal/slot.rs`、`hal/mod.rs` 导出 | 未改 `applications::DeviceSlot`（Q3） |
| C3 | ✅ | `src/hal/bus.rs`、`i2c.rs`、`stm32f4.rs`(`RecoverableBus for I2c`)、`mock.rs`(`RecoverableBus for MockI2c`，新增 `recovers`/`fail_recover`) | **SPI 总线级恢复未实现**（NOT IMPLEMENTED，按设计）；`I2c::recover()` 仍无 9 脉冲 |
| C4 | ✅ | `src/hal/spi.rs`（`StatefulOutputPin` 约束、`cs_orphans`、归位、`transaction_timeout`） | 归位**只在确实为孤儿时写**（避免正常路径多写一次、也保证既有片选历史断言不变）；`CsSpiDevice` 不变 |
| C5 | ✅ | `drivers/device.rs`、`drivers/mod.rs` 文档 | 未新增任何设备 trait/注册表（§4.1） |
| C6 | ✅ | `src/hal/i2c.rs` 模块文档 + 9 个文档文件（§9.3 清单）；历史条目只加注 | 另同步 `docs/architecture/m1-2-resource-audit.md` 的一处审计提问（加注） |
| C7 | ✅ | `run.sh --check`：drivers 禁 `crate::board`/`board::`；boards 禁 `crate::drivers`/`drivers::`；**跨 ISA 编译检查**（`cargo check --target riscv32imac-unknown-none-elf --no-default-features --features arch-riscv32,platform-qemu-virt-riscv32,hal`） | 方法与负例验证见 `docs/evidence/m3-4-b-driver-independence-method-2026-12-23.log` |
| C8 | ✅ | `boards/kestrel_f405/devices.rs`（`DeviceLink`/`DeviceSpec`/`DEVICES = &[]`）、`mod.rs`（`devices()` + 重导出） | **空表**：硬件盘点未确认任何器件；`m34.board_devices` 实测 `devices=0` |
| C9 | ⏸ 未做 | — | 触发条件（D 需要寄存器映射 mock 桩）未满足：D 仍被硬件事实阻塞 |

### 15.2 设计外但必需的改动（如实记录）

新增的静态总线锁/信号量把内核两张**固定容量静态表**占满，导致既有断言回归（真实回归，不是 flake）：

| 表 | 原值 | 新值 | 回归现象（QEMU ARM 实测） | 说明 |
| --- | --- | --- | --- | --- |
| `kernel::sync::TRACKED_MUTEXES` | 16 | **24** | `api.task_terminate_other`：`lock_released=false` | 表只追加不回收；后获取的锁无法登记 → 任务终止不能代释放 |
| `kernel::waitreg::MAX_WAIT_OBJECTS` | 32 | **48** | 同一断言：`dead_not_woken=false` | 对象登记失败 → 终止时等待位残留 → 名额被交给已退役任务 |

另：`m34` 的三个临时任务在 `give()` 之后才 `task_delete_self()`，orch（优先级 7）会立刻抢占继续，导致它们之后在别的断言里退役、打乱 `live_task_count` 期望 → 新增 `wait_retired()` 等它们真正 DORMANT/retired。

**这是固定容量静态表的真实边界**：任何新增的静态锁/等待对象都会消耗一格且永不归还。两表共 +160 B 静态 RAM；M3-4-D 若再引入新静态锁/信号量，需要重新核对容量。

### 15.3 验证结果（绑定 `0c570a6`）

| 平台 / 模式 | 结果 | 计数变化 | 日志 |
| --- | --- | --- | --- |
| F405 实机 release selftest（×3 连续） | ✅ `73/73` ×3 | 64 → **73**（+9：`m34.lock_timeout`/`m34.shared_slot`/`m34.device_health`/`m34.spi_cs_orphan`/`m34.spi_lock_timeout`/`m34.i2c_recover`/`m34.board_devices`/`m34.i2c_recover_hw`/`m34.spi_cs_orphan_hw`） | `docs/evidence/f405-selftest-c-round1.log`、`docs/evidence/f405-selftest-c-round2.log`、`docs/evidence/f405-selftest-c-round3.log` |
| F405 实机 IWDG 独立负向 | ✅ `IWDG_NEG_RESULT: PASS` | 回归项 | `docs/evidence/f405-iwdg-neg-c-2026-12-23.log` |
| QEMU ARM debug selftest | ✅ `51/51` | 45 → **51**（+6 `m34.*`；`board_devices` 只在 F405 Board 下编译） | `docs/evidence/qemu-arm-selftest-m3-4-c-2026-12-23.log` |
| QEMU RISC-V debug selftest | ✅ `35/35` | 不变（RISC-V 自测不启用 `hal`） | `docs/evidence/qemu-riscv-selftest-m3-4-c-2026-12-23.log` |
| `./run.sh --check`（QEMU ARM 路径） | ✅ 四项 OK（kernel/HAL/Board·Driver 纯度 + 跨 ISA 编译检查） | — | 同上 QEMU ARM 日志头部 |
| F405 release 链接 | ✅ `.bss` 末址 `0x2001e728`（余 6 360 B）、`.ccmram` 末址 `0x10009000`、`.text` 259 156 B | — | 本机 ELF 读段统计 |

**实机断言（不只是 mock）**：`m34.i2c_recover_hw`（真实 I2C1：`recover()`/`recover_timeout()` 成功、恢复后 `SR2.BUSY=0`、`CCR=210`、锁未持有）；`m34.spi_cs_orphan_hw`（真实 SPI2 + PB1 片选：孤儿片选归位、第二次不再归位、统计 1/1/1）。

### 15.4 风险与未完成（如实）

1. **M3-4-D 仍阻塞**（板上 0 个已确认器件）；未做 I2C 全地址枚举（用户 2026-12-23 指示）、未写任何传感器驱动、未虚构器件。
2. SPI 总线级恢复 `NOT IMPLEMENTED`；`I2c::recover()` 仍无 9 个 SCL 脉冲消死锁。
3. 孤儿片选归位只保证**下一笔事务**自愈；被终止任务那一笔可能半帧（契约仍是「持有共享总线事务的任务不得被终止」，§5.4）。
4. `m34` 的实机断言会占住 SPI2/I2C1 到 selftest 结束（与 M2 的 `SHARED_SPI` 同模式；后续断言不依赖它们）。
5. 固定容量表（互斥锁登记/等待对象登记）已扩容一次，见 §15.2。
6. 仍未验证（等硬件）：I2C 数据相位、SPI 数据面、外设方向 DMA 数据面、`SharedI2c` 多设备实机并发。
7. C9 未做（触发条件未满足）。

---

## 16. M3-4-D 实施与验收（2026-12-23，代码提交 `eaef34a`；硬件事实由用户确认）

### 16.1 落地对照

| 项 | 结果 | 位置 |
| --- | --- | --- |
| 阶段 A 审计 | ✅ | `docs/architecture/m3-4-d-dps310-audit.md`（`45407b4`） |
| 阶段 B 驱动核心 | ✅ 6 模块（`mod/regs/calib/calc/config/error`） | `drivers/official/dps310/`（`f05b899`，后续 `ccf92d2`/`8fe0500`/`eaef34a` 修订） |
| 阶段 C 板级集成 + 应用示例 | ✅ I2C1=PB8/PB7、`DEVICES`=baro0/dps310/I2C1/0x76/无 IRQ、`has_i2c_devices=true`、`baro_logger` | `boards/kestrel_f405/**`、`applications/examples/baro_logger.rs`（`9b3c5a4`） |
| 阶段 D 验证 | ✅ `m34d.*` 15 条 mock/算法 + 1 条实机；F405 `89/89` ×3；IWDG PASS；`--app` 39 笔；QEMU ARM `66/66`、RISC-V `35/35` | 见 §16.3 |
| 阶段 E 教学文档 | ✅ 10 章 | `docs/tutorials/dps310-driver-development.md` |
| 阶段 F 交付 | ✅ 本文 + STATUS/CHANGELOG/hardware-validation + 证据 | 见 §16.4 |

### 16.2 设计外但必需的改动（如实记录）

| 改动 | 为什么必须 | 规模 |
| --- | --- | --- |
| `hal::i2c::I2cTarget`（`addr7()`，实现给 `I2cDevice`、`&mut T`、`MockI2c`） | `embedded_hal::i2c::I2c::transaction` 每次要传地址，但驱动不应持有"板子接在哪"的连接事实（§6.1） | 1 trait + 3 impl |
| `hal::mock::MockI2c` 寄存器文件 8 → 128 字节 + `fail_next` + `set_reg/reg_value/set_regs` | DPS310 寄存器到 0x28 且含 18 字节校准块；总线错误需要注入点（§5.6 的"按 D 需要"） | 扩字段/加方法，既有语义不变 |
| `selftest` 内自带寄存器桩（`m34d::stub`，寄存器在 `static`） | 驱动独占句柄后测试仍需改寄存器（单次模式状态机、就绪位先后），`MockI2c` 在对象里做不到；把 `SharedI2c` 放栈上会让内核已登记锁表记录栈地址 | 测试局部，仍只实现 HAL trait |
| `Dps310::new(...) -> Result<Self, ConfigError>`（设计 §4.3 写 `-> Self`） | 非法配置必须在触碰总线前失败；另需注入 `DelayNs` 用于有界等待 | 见教程 §6.9 |
| `Error::ModeRejected { wanted, got }` + `MEAS_MODE_SWITCH_DELAY_US = 1 ms` + `Dps310::reset()` | 实机实测：`MEAS_CFG` 两次写太近会偶发不生效（读回 0xC0）；官方库/Linux 对超时的处置是复位+重初始化 | 见 `docs/evidence/f405-selftest-d-round2-anomaly-2026-12-23.md` |
| `drivers/official/dps310/` 而非任务书的 `src/drivers/dps310/` | 仓库既有布局（`drivers/official/<name>/`） | — |
| `boards/kestrel_f405` 的 `HalI2cBus`/`HalDelay`/`HAL_DELAY` 别名 | 应用不得写 `hal::stm32f4` 路径（`./run.sh --check`）；Board 应暴露具体 HAL 句柄类型 | 3 个别名 + 1 常量 |

### 16.3 验证结果（绑定 `eaef34a`）

| 平台 / 模式 | 结果 | 计数变化 | 日志 |
| --- | --- | --- | --- |
| F405 实机 release selftest（×3 连续） | ✅ `89/89` ×3（`m34d.dps310_hw` 三轮 `stalls=0`） | 73 → **89**（+16） | `docs/evidence/f405-selftest-d3-round1.log`、`docs/evidence/f405-selftest-d3-round2.log`、`docs/evidence/f405-selftest-d3-round3.log` |
| F405 实机 IWDG 独立负向 | ✅ `IWDG_NEG_RESULT: PASS` | 回归项 | `docs/evidence/f405-iwdg-neg-d-2026-12-23.log` |
| F405 `--app`（`baro_logger`） | ✅ `ran`，39 笔真实样本 | — | `docs/evidence/f405-app-dps310-2026-12-23.log` |
| QEMU ARM debug selftest | ✅ `66/66` + 五项检查 OK | 51 → **66** | `docs/evidence/qemu-arm-selftest-m3-4-d-2026-12-23.log` |
| QEMU RISC-V debug selftest | ✅ `35/35` | 不变 | `docs/evidence/qemu-riscv-selftest-m3-4-d-2026-12-23.log` |
| 算法独立向量（主机 Python 精确有理数） | ✅ 6 组向量 + 舍入敏感度 | — | `docs/evidence/m3-4-d-dps310-algorithm-vectors-2026-12-23.log` |
| 修复前轮次（历史，含 2 次实机失败） | ❌→✅ 见 §16.4 与异常记录 | 87 → 88 → 89 | `docs/evidence/f405-selftest-d-round1.log`、`docs/evidence/f405-selftest-d-round3.log`、`docs/evidence/f405-selftest-d-round2-anomaly-2026-12-23.md`、`docs/evidence/f405-selftest-d2-round1.log`、`docs/evidence/f405-selftest-d2-round2.log`、`docs/evidence/f405-selftest-d2-round3.log` |

### 16.4 风险与未完成（如实）

1. **实机偶发失败已修但根因是"实测归纳"**：`MEAS_CFG` 写间隔 1 ms 没有数据手册数字支撑（官方驱动只体现为
   独立 RMW 事务的间隔）；已有回读校验兜底（`ModeRejected`）与 `reset()` 处置，但无法断言"1 ms 是器件规格"。
2. **证据保管失误**：首轮取证时第 2 轮（86/87）的原始日志被第 3 轮同名覆盖；`results.jsonl` 的 FAIL 行改指向
   说明文件（含转录诊断行），**没有**伪造原始日志。详见 `docs/evidence/f405-selftest-d-round2-anomaly-2026-12-23.md` §2。
3. **实机未做错误注入**：NoAck/超时/总线故障无安全手段在真器件上制造 → 由 mock 断言覆盖（`m34d.bus_error` 等）。
4. `apply_temperature_correction()` 未在本机触发（`0x32=0x02`，该芯片已带修正）；该 API 只经 mock 覆盖的
   `ModeRejected`/标注与文档说明，实机路径 `NOT VERIFIED`。
5. 未实现（任务书范围外）：DRDY/中断、FIFO、SPI 模式、其他 DPS3xx 器件、通用传感器框架。
6. 固定容量静态表：本阶段未新增静态互斥锁/等待对象（`SharedI2c` 在 `--app` 中经 `SharedSlot` 静态发布一次，
   selftest 实机断言同理），表容量与 §15.2 相同，F405 全量自测已验证不回归。
7. 未推送远端（任务书要求）。
