# Board 集中配置设计（ARCH-PORT-001 · 设计方案，未实施）

> 日期：2026-12-25 ｜ 状态：**设计提案**（等评审）｜ 目标：**新增 Board 只描述板级差异**，
> 改一个外设参数不需要在 5 个文件之间反复跳；Board 仍不写寄存器、不实现协议。

## 1. 现状（实测）

`boards/kestrel_f405/`（606 行，5 文件）：

| 文件 | 行 | 内容 | 消费者 |
| --- | ---: | --- | --- |
| `pins.rs` | 39 | LED/SD 卡片/按键/USART1/SPI1/I2C1 的 `Pin` 常量 | `peripherals.rs`、`mod.rs` |
| `peripherals.rs` | 91 | `BOARD_PERIPHERALS`：`UartPins`/`SpiPins`/`I2cPins`（实例 + 引脚 + `default_cfg`） | `mod.rs`（资源包装） |
| `config.rs` | 34 | `BOARD_NAME`、`BoardConfig{tick_hz,hse_hz,console_rtt,led_count,has_button,has_i2c_devices}` | `mod.rs`（`Board::config()`）、`selftest.rs`（`led_count`/`has_button`） |
| `devices.rs` | 82 | `DEVICES`（1 条：`baro0`/`dps310`/I2C1/0x76/IRQ=None）、`DeviceLink`/`DeviceSpec` | `applications/mod.rs`（查表取地址） |
| `mod.rs` | 355 | `Board`（claim/split）+ 6 个 `!Copy` 资源包装（`into_*` ~120 行样板）+ HAL 类型别名 | `applications/mod.rs`、`src/runtime.rs` |

**问题**
1. `BoardConfig.hse_hz`/`tick_hz`/`console_rtt`/`has_i2c_devices` **无人读取**（P-01/P-12）；
   时钟实际由 `src/platform/stm32f4/clock.rs:25-40` 与 `src/platform/stm32f4.rs:66` 决定。
2. Board 直接引用 family 类型（`hal::stm32f4::*`、`platform::stm32f4::{i2c,spi,uart}::Instance`，P-10）
   → 换 MCU family 就要重写 Board。
3. 改一个外设参数仍要理解 6 处链路（P-09/P-16），且 SPI 配置要写分频指数（P-08）。
4. 资源包装样板每板复制（P-11）。

## 2. 设计目标（可验收）

1. **一块板的事实集中在一个文件里**（当前分散 5 处 → 目标 1 处 `board.rs`，`pins`/`peripherals`/
   `devices`/`config` 合并）。
2. **新增同 MCU 的另一块板**：复制 1 个文件、改常量即可编译（无需改 `mod.rs` 的样板）。
3. **改一个外设参数只改 1 处**，且应用侧可覆盖。
4. **板级时钟声明必须真正生效**（与 Platform 对接）。
5. Board 仍不写寄存器/协议；`run.sh` 的 `boards/` 纯度检查继续通过。

## 3. 方案（不新增层，只重组）

### 3.1 单一 `board.rs`（描述表）

```rust
// boards/<name>/board.rs（示意，未实施）
use crate::board_support::{BoardSpec, PinSpec, BusSpec, DeviceSpec, ClockSpec};

pub const NAME: &str = "kestrel-f405 (STM32F405RG, 8 MHz HSE -> 168 MHz, RTT)";

/// 板级时钟声明（由 Platform 读取；不在 Board 写寄存器）
pub const CLOCK: ClockSpec = ClockSpec {
    hse_hz: 8_000_000,          // 外部晶振；0 = 仅内部 RC
    target_sysclk_hz: 168_000_000,
    tick_hz: 1_000,
};

/// 板上有名字的引脚（逻辑名 → 物理引脚）
pub const PINS: &[PinSpec] = &[
    PinSpec::output("led1", Port::B, 12, ActiveLow),
    PinSpec::output("led2", Port::B, 13, ActiveLow),
    PinSpec::input_pull_up("button", Port::D, 8),
    PinSpec::alt("usart1.tx", Port::A, 9, Af::Usart1),
    PinSpec::alt("usart1.rx", Port::A, 10, Af::Usart1),
    PinSpec::alt("spi1.sck", Port::A, 5, Af::Spi1),
    PinSpec::alt("spi1.miso", Port::A, 6, Af::Spi1),
    PinSpec::alt("spi1.mosi", Port::A, 7, Af::Spi1),
    PinSpec::output("spi1.cs", Port::A, 4, ActiveLow),
    PinSpec::alt("i2c1.scl", Port::B, 8, Af::I2c1),
    PinSpec::alt("i2c1.sda", Port::B, 7, Af::I2c1),
];

/// 板上的总线（逻辑名 → family 外设实例 + 引脚 + 默认配置）
pub const BUSES: &[BusSpec] = &[
    BusSpec::uart("uart1", Instance::Usart1, "usart1.tx", "usart1.rx", UartConfig::new(115_200)),
    BusSpec::spi("spi1", Instance::Spi1, "spi1.sck", "spi1.miso", "spi1.mosi", "spi1.cs",
                 SpiConfig::clock_hz(10_000_000)),
    BusSpec::i2c("i2c1", Instance::I2c1, "i2c1.scl", "i2c1.sda", I2cConfig::new(100_000)),
];

/// 板上已确认的器件（连接事实，无协议）
pub const DEVICES: &[DeviceSpec] = &[
    DeviceSpec::i2c("baro0", "dps310", "i2c1", 0x76, None),
];
```

**关键点**
- `PinSpec`/`BusSpec`/`DeviceSpec`/`ClockSpec` 是**描述类型**，放在 `src/board_support.rs`
  （新文件，属于 HAL 之上、Board 之下的"板级描述词汇"，**不是新层**：它不实现任何硬件操作，
  只做数据类型；也可以直接放进 `hal` 的 `board` 模块以避免新目录）。
  若负责人不希望新增文件，可把描述类型放进 `hal::board_spec`，`boards/` 只写常量表。
- 引脚按**逻辑名**引用（`"i2c1.scl"`），不重复写 `Pin::new(...)`；`BusSpec` 引用引脚逻辑名 →
  改引脚只改 `PINS` 一行。
- `Instance` 是 family 枚举：为避免 Board 绑定 family，S4 引入"逻辑实例名 + 由 `hal::<family>`
  解析"（见 §3.3）。

### 3.2 资源包装（Board 必须保留的部分）

资源包装是"所有权 + 类型安全"的必要部分（M1.2），但样板可以收敛：

```rust
// boards/<name>/resources.rs（示意）
pub type HalI2cBus = crate::hal::stm32f4::I2c;     // 只有这一行随 family 而变
pub type HalDelay  = crate::hal::stm32f4::DwtDelay;

pub struct I2c1Resource<'a> { bus: &'a BusSpec }
impl I2c1Resource<'_> {
    pub fn into_i2c(self, cfg: I2cConfig) -> Result<HalI2cBus, HalError> { /* 由表驱动调用 HAL */ }
    pub fn into_i2c_default(self) -> Result<HalI2cBus, HalError> { self.into_i2c(self.bus.default_cfg) }
}
```

- `into_*` 的实现可以放在 `board_support` 的通用函数里（`open_i2c(&BusSpec, &PINS, cfg)`），
  Board 只做"字段转发"→ 样板从 ~120 行降到 ~20 行；
- **保留** `!Copy` 资源类型与 `Board::split()`（不能退回 `Board::take()` + `Copy` 句柄）。

### 3.3 去 family 化（P-10 的最小改法）

三种可选，**推荐 B**：

**A. 保持现状（不做）**：Board 直接写 `platform::stm32f4::i2c::Instance::I2c1`。成本：每块板绑 F4。
**B. 逻辑名 + 一行别名（推荐）**：
```rust
// boards/<name>/family.rs —— 唯一随 MCU family 改变的文件
pub use crate::hal::stm32f4 as hal_family;
pub use crate::platform::stm32f4 as platform_family;
pub const I2C1: platform_family::i2c::Instance = platform_family::i2c::Instance::I2c1;
```
`board.rs` 只写 `I2C1` 与 `hal_family::I2c`；换 family 只改 `family.rs`（≤10 行）。
**C. 字符串实例名 + 运行时解析**：`BusSpec.instance: "i2c1"`，由 `hal::<family>` 用 `match` 解析。
成本比 B 高（多一层解析、错误运行期化），收益仅在"同一份 board.rs 跨 family 复用"时才体现。

### 3.4 与 Application 的接口（P-15）

```text
Board::split() -> BoardResources { leds, button, buses, devices }
Application::main(board)
  ├─ 遍历 board.devices()：driver 名 → 启动器（`static STARTERS: &[(&str, fn(&Board))]`）
  │     —— 函数指针表，无 trait object/无动态分配
  └─ 若无匹配器件：打印并进入 idle（不虚构任务）
```

- 应用入口不再 `#[cfg(feature = "board-...")]` 分支；
- 每个器件启动器（如 `baro_logger::start`）由应用注册，Board 只提供连接事实。

## 4. 配置文件数量与改动面（对比）

| 项 | 现状 | 建议方案 | 改一个外设参数涉及文件 |
| --- | ---: | ---: | --- |
| 新增同 MCU 的另一块 Board | 新建 5 文件 ≈ 600 行 + 4 处接线（`Cargo.toml`/`hw.sh`/`applications`/`selftest`） | 新建 1 文件（`board.rs`）+ `family.rs`（若同 family 可共享）+ `Cargo.toml`/`hw.sh` 2 处 | 现状 6 处 → 建议 1–2 处 |
| 改 USART1 波特率 | `peripherals.rs`（默认值）+ 应用（覆盖） | `board.rs` 的 `BusSpec.default_cfg` 1 行 | 6 处（含 HAL/Platform 链路）→ 1 处 |
| 换 I2C 引脚 | `pins.rs` + `peripherals.rs`（2 处，且 `pinmux` 合法性可能拒绝） | `PINS` 1 行 | 2–3 处 → 1 处 |
| 换晶振 | **不可能**（要改 `platform/stm32f4/clock.rs`） | `CLOCK.hse_hz` 1 行 | Platform → Board |
| 新增板载器件 | `devices.rs` + 应用启动逻辑 | `DEVICES` 1 行 + 应用启动器注册 | 2 处 |

## 5. 与 Platform 的契约（解决 P-01）

```rust
// platform 侧（示意）
pub fn init(profile: Option<ClockSpec>) -> Result<ClockInfo, ClockError>;
```

- `runtime::boot()` 在 `app` 模式先 `Board::claim()` **再** `platform::init(board.clock())`？
  ——**不行**：当前顺序是"平台先初始化、再 Board::claim"（`src/runtime.rs:36-66`）。
  两种可行改法：
  1. **保持顺序，Board 时钟声明通过"编译期常量"传给平台**：把 `ClockSpec` 放进 `board` 的常量，
     `runtime` 在 `platform::init()` 前读取一个 `pub const BOARD_CLOCK: ClockSpec`（Board 模块编译期
     可见，无需 `claim`）；`hw.sh`/`run.sh` 不需要改；
  2. **调整顺序**：`Board::claim()` 只做令牌（不碰硬件），先取 Board 再 `platform::init(board.clock())`，
     最后 `application::main(board)`。风险：改变已文档化的启动顺序（`docs/architecture/application-development.md` §3）。
- **推荐 1**：零顺序变更、Board 的时钟声明仍"集中在一块板里"，`runtime` 用 `crate::board::BOARD_CLOCK`
  （`const`，无需运行时状态）；`platform::<family>::init()` 变 `init(&ClockSpec)`。
  注意：`platform` 不得依赖 `board`（纯度检查禁止），因此参数必须是 `platform::config::ClockSpec`
  值，由 `runtime`（可以在中间层）读取 `board::BOARD_CLOCK` 并传入 —— `runtime` 不属于 platform/hal，
  允许桥接。

## 6. 验收标准（方案实施后）

1. `BOARD_NAME`/`CLOCK`/`PINS`/`BUSES`/`DEVICES` 全部在一个 `board.rs`；
2. `config.rs` 的死字段全部消除（或接入消费方）；
3. 新增第二块同 MCU 的板：只新增 1–2 文件，`cargo check` 通过，应用入口无需修改；
4. `run.sh --check` 的 boards/纯度检查仍 OK；
5. F405 实机回归一次（等下载器恢复）。

## 7. 风险

- 描述类型（`PinSpec` 等）若设计过度（支持任意表达式/回调），会变成"配置框架"——**本方案刻意只允许
  常量表**（无闭包、无 trait object、无动态分配）。
- 逻辑引脚名引入"字符串键"，运行时解析错误可能变成 panic/静默跳过 → 必须在 `Board::claim()` 时
  做一次一致性校验（`run.sh`/自测断言可覆盖），不能把错误留到任务里。
- 保持兼容期间（S4 分两步），旧 `peripherals.rs`/`pins.rs` 可与新 `board.rs` 并存，避免一次性大改。
