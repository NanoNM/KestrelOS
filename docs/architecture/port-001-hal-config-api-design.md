# HAL 外设配置入口优化设计（ARCH-PORT-001 · 设计方案，未实施）

> 日期：2026-12-25 ｜ 状态：**设计提案**（等评审）｜ 目标：**HAL 成为稳定接口**：
> 配置一次写全、跨 MCU 语义一致、错误/超时/所有权/能力表达明确；**不再增加包装层**。

## 1. 现状盘点（源码依据）

### 1.1 当前的配置类型（`src/platform/config.rs`，HAL 通过 `hal::config` 再导出）

| 类型 | 定义 | 跨 MCU | 问题 |
| --- | --- | --- | --- |
| `UartConfig { baud, word_bits, parity, stop_bits }` | `config.rs:70-113` | ✅ | 无流控/过采样/反相（未实现，语义缺口，见 §4） |
| `I2cConfig { clock_hz }` | `config.rs:118-133` | ✅ | 无地址宽度/超时/时钟拉伸策略（7 位地址是固定约定） |
| `TimerConfig { period_ticks, periodic }` | `config.rs:135-153` | ✅ | 无 PWM/输入捕获（未实现） |
| `SpiConfig` = `platform::stm32f4::spi::Config` | `config.rs:155-157` | ❌ **family 类型** | 只在 f405/f407 存在；字段是 `div_log2`（分频指数）而非目标频率 |
| `DmaConfig` = `platform::stm32f4::dma::Config` | `config.rs:159-161` | ❌ **family 类型** | 同上；只在 f405/f407 存在 |

`SpiConfig` 的字段（`src/platform/stm32f4/spi.rs:120-177`）：
`div_log2`（默认 `Config::mode0(4)` = PCLK/32）、`cpol`、`cpha`、`loopback`、`bit_order`、`data_bits`。
→ 应用想"10 MHz SPI"必须自己算 `div_log2`（还要知道 PCLK2）。

### 1.2 当前的构造入口（HAL 适配器）

| 外设 | 入口 | 配置参数 | 说明 |
| --- | --- | --- | --- |
| SPI | `Spi::init(inst, sck, miso, mosi, cfg: spi::Config)` | family 配置 | `hal/stm32f4.rs:545-576`；无 `init_with` |
| I2C | `I2c::init(inst, scl, sda, speed_hz: u32)` 与 `I2c::init_with(inst, scl, sda, I2cConfig)` | 双轨 | `hal/stm32f4.rs:865-898`（`init_with` 只是转发） |
| UART | `Serial::init(inst, tx, rx, baud: u32)` 与 `Serial::init_with(inst, tx, rx, UartConfig)` | 双轨 | `hal/stm32f4.rs:1110-1162` |
| Timer | `HardwareTimer::claim(inst)` + `start_with(TimerConfig)` | 分两步 | `hal/stm32f4.rs:2237,2275` |
| GPIO | `GpioOutput::new(pin, initial_high)` / `new_open_drain(...)`；`GpioInput::new(pin, Pull)` | 无统一 `GpioConfig` | `hal/stm32f4.rs:317,334,445` |
| DMA | `DmaMem2Mem::claim(index)` + `dma::Config`（family） | family 配置 | `hal/stm32f4.rs:1855` |
| Delay | `DwtDelay`（unit struct） | — | `hal/stm32f4.rs:1810` |

### 1.3 等待/超时/能力（现状）

| 语义 | 实现位置 | 说明 |
| --- | --- | --- |
| 自旋上限 | `hal/block.rs:36` `SPIN_LIMIT_DEFAULT = 2_000_000`；`Serial::with_spin_limit`（`hal/stm32f4.rs:1174`） | 所有寄存器等待是"自旋 N 次"，不是时间 |
| 内核 `Timeout` 阻塞 | `SharedI2c::transaction_timeout`（`hal/i2c.rs:161`）、`BusLock::acquire_timeout`（`hal/lock.rs:98`） | 任务上下文可用；ISR 拒绝 |
| 驱动轮询 | DPS310 `PollPolicy{interval_us,max_attempts}`（`drivers/official/dps310/config.rs`） | 用 `DelayNs` 间隔 + 次数上限 |
| 能力表达 | `HalError::Unsupported`（`hal/mod.rs:113`）：SPI DMA 仅 SPI1（`hal/stm32f4.rs:630-631`） | 无查询 API |

## 2. 设计原则

1. **配置结构归 `platform::config`（MCU 无关）**，HAL 只再导出 —— 保持现有分层方向（hal → platform）。
2. **HAL 适配器只做"配置 → 寄存器"的换算**（含 PCLK 计算、分频取整、参数合法性校验）。
3. **不在 HAL 增加"配置框架"**（无 builder trait、无注册表、无动态分发）。
4. **旧入口保留一版**（标 `#[deprecated]`），避免破坏现有板/自测/示例。
5. **不支持的参数组合必须返回 `Config`**，绝不静默降级。

## 3. 目标 API（提案）

### 3.1 配置结构（MCU 无关）

```rust
// src/platform/config.rs（示意）
pub struct UartConfig { pub baud: u32, pub word_bits: WordBits, pub parity: Parity, pub stop_bits: StopBits }
// 新增可选字段（缺省即可兼容）：flow_control: Option<FlowControl>（未实现时构造即 Err(Unsupported)）

pub struct I2cConfig { pub clock_hz: u32 }              // 不变（7 位地址为约定）

pub struct SpiConfig {                                  // 替换原 family 别名
    pub clock_hz: u32,                                  // 目标 SCK（Hz），platform 取最接近分频
    pub mode: SpiMode,                                  // CPOL/CPHA
    pub bit_order: BitOrder,                            // MsbFirst / LsbFirst
    pub data_bits: u8,                                  // 8 / 16
    pub loopback: bool,                                 // 仅调试（真实芯片可能不支持 → Err(Config)）
}

pub struct DmaConfig {                                  // 替换原 family 别名
    pub direction: DmaDirection,                        // MemoryToMemory / PeripheralToMemory / MemoryToPeripheral
    pub width: DmaWidth,                                // Byte / HalfWord / Word
    pub circular: bool,
    pub priority: DmaPriority,                          // Low..VeryHigh（可缺省）
}

pub struct TimerConfig { pub period_ticks: u32, pub periodic: bool }  // 不变
```

**取舍**：`SpiConfig.clock_hz` 由 platform 换算分频；回读 `Spi::clock_hz()`（已存在，
`hal/stm32f4.rs:594`）用于验证"实际 SCK 与目标差 ≤ 一个分频档"。`DmaConfig` 的
`pinc/minc` 从"调用方参数"降为"由 direction 推导"（`MemoryToMemory` 时两者均 true 等），
减少应用可配错的项。

### 3.2 构造入口（统一形状，保留旧入口）

```rust
// 新形状（推荐）—— 每个外设一条
impl Spi   { pub fn new(inst: SpiInstance, sck: Pin, miso: Pin, mosi: Pin, cfg: SpiConfig) -> Result<Self, HalError>; }
impl I2c   { pub fn new(inst: I2cInstance, scl: Pin, sda: Pin, cfg: I2cConfig) -> Result<Self, HalError>; }
impl Serial{ pub fn new(inst: UartInstance, tx: Pin, rx: Pin, cfg: UartConfig) -> Result<Self, HalError>; }
// 旧入口：Spi::init（= new）、I2c::init(speed)->new(I2cConfig::new(speed))、
//         Serial::init(baud)->new(UartConfig::new(baud))  —— 标 #[deprecated]，保留一版
```

**为什么保留双轨一段时间**：`boards/`、`src/selftest.rs` 大量使用旧签名；集中修改一次风险大
（且本阶段无实机回归）。废弃计划：S3 加新 API → 下一阶段迁 Board/自测 → 再删旧 API。

### 3.3 等待语义（统一表，不新增 trait）

| 场景 | 语义 | API |
| --- | --- | --- |
| 寄存器轮询（TXE/RXNE/BSY/标志） | **有界自旋**（次数上限，单位不是时间） | `hal::block::wait_until(pred, WaitMode::spin(n))` |
| 共享总线取锁（任务上下文） | 可阻塞 + 超时（内核 tick） | `SharedI2c::transaction_timeout(Timeout)`、`BusLock::acquire_timeout` |
| 设备就绪轮询（驱动，如 DPS310） | 用 `DelayNs` 间隔 + 次数上限（不依赖内核） | 驱动自己的 `Config`（`PollPolicy`） |
| ISR 上下文 | 禁止阻塞 → `HalError::Busy` 或拒绝 | 由 `BusLock`/`wait_until_timed` 拒绝 |

**目标**：文档/注释把"哪种操作是哪种等待"写清楚（`hal/block.rs` 已定义 `WaitMode`，缺一张总表）；
**不**给每个句柄新增超时字段（会带来跨 MCU 语义差异）。

### 3.4 能力声明（可选，低成本）

```rust
// 每个 family 适配器提供静态能力表（无 trait、无动态）
pub struct FamilyCaps { pub spi_dma: &'static [u8], pub uart_dma: &'static [u8], ... }
pub const CAPS: FamilyCaps = ...;
```

用途：应用/自测在配置前检查；**没有能力查询也不影响正确性**（返回值已能表达），因此列为低优先级（P-14）。

### 3.5 错误类型（保持 `HalError` 7 变体）

- `Busy`（忙）、`Timeout`（有界等待耗尽）、`NoAck`（I2C NACK）、`Bus`（总线/帧错）、
  `Config`（参数/引脚/映射非法）、`Unsupported`（平台不支持该能力）、`Overrun`（接收溢出）；
- 映射表（`hal/stm32f4.rs` 各 `map`）：`Pin|Config|Speed → Config`、`Timeout → Timeout`、
  `NoAck → NoAck`、`Hardware → Bus`。**新 family 必须照此映射**，不得新增 family 错误到上层。

## 4. 明确不做（避免过度设计）

- 不做"配置 DSL/代码生成/TOML 解析"（增加构建依赖与复杂度，违背"配置集中在常量表"方向）；
- 不为每种外设引入 trait（现有 `embedded-hal` trait 已覆盖 GPIO/SPI/I2C/Delay；自研 `Serial`/`Timer`/
  `MemCopy`/`Controller` 补缺口）；
- 不新增"外设注册表/工厂"（那是 Board/Application 的事：`DeviceSlot` + `BOARD_PERIPHERALS` 已够）；
- 不在 HAL 里实现时钟树切换（P-01 由 Platform 接收 `ClockSpec` 后自行处理）。

## 5. 迁移成本（按当前调用点估算）

| 迁移项 | 影响文件 | 说明 |
| --- | --- | --- |
| `SpiConfig` 字段改 `clock_hz` | `src/platform/config.rs`、`boards/kestrel_f405/peripherals.rs:84`、`boards/kestrel_f405/mod.rs`、`src/selftest.rs`（`ra` 段 spi 配置） | 分频指数 → 频率换算需逐处改成常量频率 |
| `DmaConfig` 字段改 MCU 无关 | `src/platform/config.rs`、`src/hal/stm32f4.rs:1855+`、`src/selftest.rs`（DMA 段） | `pinc/minc` 推导 |
| `Xxx::new` 统一 | `src/hal/stm32f4.rs`、`boards/*`、`src/selftest.rs` | 旧入口保留一版，可分两步 |

**风险**：API 变更导致 Board/自测大面积改动（P-02 的 cfg 重复会放大改造成本）→ 建议先做 S2（cfg 集中）
再做 S3（配置/构造统一），或至少同批提交并通过完整编译矩阵 + QEMU 自测。

## 6. 验收（方案实施后）

1. `Spi`/`I2c`/`Serial` 配置结构全部在 `platform::config` 且无 family 类型；
2. `hal::config` 在 **所有** 平台 feature 下都存在同一组类型（编译矩阵可验证）；
3. `cargo check` 全部合法组合通过；`./run.sh --check --selftest` OK；F405 实机回归一次（等下载器）；
4. 旧入口标注 `#[deprecated]`，无功能变化。
