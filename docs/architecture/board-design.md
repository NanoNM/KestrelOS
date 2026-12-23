# Board 层设计（board-design）

> 状态：M1 已落地 `boards/kestrel_f405/`（真实板）与 `boards/qemu_mock/`（仅仿真）。**M1.2 起**：`Board::claim()` 全局唯一、
> `Board: !Copy`、`split() -> BoardResources` 给出 move-only 资源包装（详见 [m1-2-ownership-design.md](m1-2-ownership-design.md) §3 与本文 §4.1/§6）。
> 下方 §1–§3 中旧的 `Board::take()`/`led_output`/`GpioPin` 写法是 M1 历史描述，**当前 API 以 §4.1/§6 为准**。
> `boards/kestrel_h743/` **未创建**：H743 尚无 HAL 实现，也没有经过逐脚确认的板级引脚表，不虚构。

## 1. 定位

Board 是**一块具体开发板的硬件描述与资源组织层**：

- 知道"这块板上 LED1 接 PB12、按键接 PD8、USART1/SPI1/I2C1 用哪些脚"；
- 不知道、也不操作任何寄存器（寄存器属于 Platform）；
- 不实现器件协议（属于 Driver）；
- 把板级资源**变成可用的 HAL 句柄**：M1.2 起是 `Board::split()` → move-only 资源包装（`LedResource::into_output()` 等，消费一次），交给 Application/Driver 使用。

采用 **Rust 静态配置（const）**，不引入 Devicetree：`const PIN: Pin` 是编译期常量；资源**描述**（`Led/Button/*Pins/BoardConfig`）是 `Copy` 的纯值且**模块私有**；**所有者** `Board` 与资源包装 `!Copy`（M1.2），零动态分配。

## 2. 文件结构（以 `boards/kestrel_f405/` 为例）

| 文件 | 内容 | 是否允许改板时编辑 |
| --- | --- | --- |
| `mod.rs` | `Board`（字段私有、`!Copy`）+ `Board::claim()`（`AtomicBool` 全局一次）+ `name()/config()/devices()/split()` + 资源包装 `LedResource/ButtonResource/Spi1Resource/Usart1Resource/I2c1Resource`（消费式 `into_output/into_input/into_bus/into_parts/into_device/into_serial/into_i2c`）+ `BoardError{NotPresent,Unsupported,AlreadyClaimed}` + 类型别名 `HalLedOutput/HalButtonInput/HalI2cBus/HalDelay/HAL_DELAY` | 模板固定；换板一般只改下面三个私有模块 |
| `pins.rs`（私有模块） | 板级引脚常量：`LED1=PB12`、`LED2=PB13`、`BUTTON=PD8`、`USART1_TX/RX`、`SPI1_SCK/MISO/MOSI/CS`、`I2C1_SCL/SDA` | ✅ 主要修改处 |
| `peripherals.rs`（私有模块） | **M3-1 单一外设事实来源**：外设实例 + 引脚组 + 默认配置：`BoardPeripherals{usart1,spi1,i2c1}`、`UartPins/SpiPins/I2cPins`（含 `default_cfg`）、`BOARD_PERIPHERALS`（不对外公开，应用只能经 `split()` 拿资源包装） | ✅ 选实例/换脚/改默认配置时只改这里 |
| `config.rs` | `BOARD_NAME`、`BoardConfig`（节拍、HSE、控制台、板载人机部件 `led_count/has_button`、`has_i2c_devices`）；**M3-1 起不再有 `has_usart1/has_spi1/has_i2c1`**（外设有无只看 `BOARD_PERIPHERALS`） | ✅ 改板级事实处 |

QEMU mock 板（`boards/qemu_mock/`）只有 `mod.rs/pins.rs/config.rs`：没有真实外设实例，`HalPin = hal::mock::MockPin`，`BOARD_NAME` 明确写 `simulation only … NOT hardware`。

## 3. 新增一块 Board 的步骤（普通用户改板指南）

1. 复制模板：`cp -r boards/kestrel_f405 boards/<your-board>`（或从 `qemu_mock` 抄最小结构）。
2. 改 `pins.rs`：按原理图填 `LED*`、`BUTTON`、外设引脚（未焊接的不要写）。
3. 改 `peripherals.rs`：选择存在的实例（`Usart1/2/3`、`Spi1/2/3`、`I2c1/2/3`），填对应引脚。
4. 改 `config.rs`：`BOARD_NAME`、`tick_hz`、`hse_hz`、`console_rtt`、能力声明（只声明已验证的事实）。
5. `Cargo.toml` 增加一对 feature（示例）：
   ```toml
   board-your-board = ["hal", "arch-armv7m"]
   ```
   并在 `src/lib.rs` 增加同样的 `#[cfg(feature = "board-your-board")] #[path = "../boards/your_board/mod.rs"] pub mod board;`
   （若与现有 `board-qemu-mock` 并存，注意 `#[cfg(all(feature="board-qemu-mock", not(feature="board-kestrel-f405")))]` 的互斥写法——M1 只支持相对这两个名字做"F405 优先"的覆盖，新增更多板时建议改成显式互斥 `compile_error!`，属 🕓 W3 工作）。
6. 在 `mod.rs` 按 M1.2 模板写：`Board`（字段私有、不 derive Copy/Clone）、`static BOARD_CLAIMED: AtomicBool` + `claim() -> Result<Board, BoardError>`、`split() -> BoardResources` 与消费式资源包装（内部调对应平台的 HAL Adapter，例如 `GpioOutput::new(pin, initial_high)`；不要直接写寄存器）。同时导出与现有板同名的 `HalLedOutput`/`HalButtonInput` 类型别名，保证同一份应用代码可编译。
7. 运行验证：
   - 构建：`cargo +stable build --release --no-default-features --features platform-stm32f405,hal,board-your-board,selftest`（按实际平台替换）；
   - 应用：`./scripts/hw.sh --chip f405 --app`（脚本已为 F405/F407 自动带 `board-kestrel-f405`；换板名时同步 `scripts/hw.sh` 的 `FEATURES` 行）；
   - `./run.sh --check` 应通过 Board 纯度检查（`boards/` 不得出现寄存器访问）。

## 4. 能力与诚实声明（kestrel-f405）

| 能力 | 值 | 依据 |
| --- | --- | --- |
| LED1/LED2 | PB12/PB13，低电平点亮 | 迁移前用户代码，2026-12-21/22 实机运行 |
| BUTTON | PD8 上拉输入，按下为低 | 同上 |
| USART1 | PA9/PA10 AF7 | H4/H6 实机；环回需短接（当前未短接，`m7.uart_loopback` 在 feature 后） |
| SPI1 | PA5/PA6/PA7 AF5 + 软件片选 PA4 | H4/H7/`m7.hal_stm32f4` 实机；自收需 PA7–PA6 短接（未接） |
| I2C1 | **PB8/PB7**（SCL=PB8、SDA=PB7）AF4 开漏上拉 | 用户确认的板级接线（M3-4-D 修正；原记录 PB6/PB7）。总线上有 **DPS310XTSA1 @0x76**（`devices.rs::DEVICES`，`has_i2c_devices = true`） |
| 传感器 | **无**（未连接/未验证任何器件） | — |
| 控制台 | RTT（SWD） | F4 平台事实 |

Board 只写**有实机证据或用户确认的板级事实**：M3-4-D 起 `DEVICES` 有 1 条已确认器件（DPS310 @0x76，
`has_i2c_devices=true`），其余未确认的器件仍不写进 Board（不把未确认的设备"描述成存在"）。

## 4.1 Board 选择规则与资源所有权（M1.1）

- **feature 互斥/合法性**由 `src/lib.rs` 的 `compile_error!` 强制：一次构建只能选一个 Board；`board-qemu-mock` 只在 QEMU 平台合法、不得用于硬件平台；`app` 构建必须显式带一个 Board（详见 [architecture-spec.md](architecture-spec.md) §7 与证据 `docs/evidence/m1-1-board-feature-matrix-2026-12-22.log`）。`board-kestrel-f405` **不是**默认 feature；默认 features（QEMU ARM 目标）才带 `board-qemu-mock`。
- **M1.2 资源所有权（已实施）**：`Board::claim()` 全局只成功一次（第二次 `Err(BoardError::AlreadyClaimed)`）；`Board: !Copy`、字段私有，只能 `split()` 成 move-only 资源包装并各消费一次；引脚/外设实例/DMA stream/IRQ 线有运行期占用登记（`hal::pin`/`hal::dma`/`hal::irq`）；`GpioOutput`/`GpioInput` 输入输出分离且 `!Copy`；SPI/I2C/UART 句柄 `!Copy`。**未解决**：任务终止不 Drop 导致占用泄漏、Drop 不 deinit 外设、直调 Platform/Arch 可绕过、IRQ handler 无动态注册等（见 [m1-2-ownership-design.md](m1-2-ownership-design.md) §14）。M1.1 的审查快照见 [resource-ownership.md](resource-ownership.md)（历史）。

## 5. 与其它层的关系

- Application（M1.2）：Runtime `board::Board::claim()` 得到唯一 `Board` 并按值传入 `application::main(board)`；应用 `board.split()` 后把每个任务需要的句柄放入任务专用 `DeviceSlot<T>`，任务入口 `take()` 一次独占使用。应用**不得**调用 `Board::claim()/take()`，也不得直接引用板级原始引脚（`run.sh --check` 门禁）。
- Driver：Board 不直接创建 Driver；应用消费 `res.spi1.into_parts(cfg)`（或 `into_device(cfg)`）得到 `(Spi, GpioOutput)` / `SpiDeviceCs`，再把 `&mut dev` 传给 `drivers::official::jedec_id::read(&mut dev)`；多设备共享总线用 `SharedSpiBus::new(bus)` + 各设备自己的 `GpioOutput` 片选。
- Platform：Board 仅引用其 `Pin/Port/Instance` 标号类型；真正的寄存器配置由 HAL Adapter → Platform 完成。

## 6. M1.2 资源拆分与转移一览（kestrel-f405）

| 资源包装（`split()` 产出，`!Copy`） | 消费方法（只能调一次） | 实际占用（构造时） |
| --- | --- | --- |
| `LedResource`（PB12 / PB13，低有效） | `into_output() -> Result<GpioOutput, HalError>` | `PinClaim` PB12/PB13；推挽输出，初始高（熄灭） |
| `ButtonResource`（PD8，上拉） | `into_input() -> Result<GpioInput, HalError>` | `PinClaim` PD8；输入上拉 |
| `Spi1Resource`（SPI1 + PA5/6/7 + CS PA4） | `into_bus(cfg)` / `into_parts(cfg) -> (Spi, GpioOutput)` / `into_device(cfg) -> SpiDeviceCs` | `PeripheralClaim(Spi,0)` + PA5/6/7（`into_parts`/`into_device` 还占 PA4） |
| `Usart1Resource`（USART1 + PA9/PA10） | `into_serial(cfg: UartConfig) -> Result<Serial, HalError>`（另有 `into_serial_default()`） | `PeripheralClaim(Usart,0)` + PA9/PA10 |
| `I2c1Resource`（I2C1 + PB8/PB7） | `into_i2c(cfg: I2cConfig) -> Result<HalI2cBus, HalError>`（另有 `into_i2c_default()`） | `PeripheralClaim(I2c,0)` + PB8/PB7 |

- 未消费的资源直接 `Drop`：不占位图、不写寄存器、不改变引脚状态。
- `into_*` 失败（引脚被占用/平台不支持/参数非法）时，已取得的局部占用随 Rust `Drop` 自动释放；该包装已被消费，不能重试。
- QEMU mock 板的 `BoardResources` 只有 `led1/led2/button` 三个包装，`into_output/into_input` 返回 `hal::mock::MockPin`（内存状态，不参与 `hal::pin` 位图）。
- 板只描述一路已验证 CS（PA4）；"一条总线多个设备"的 HAL 能力由 `hal::spi::SharedSpiBus` 提供，第二路 CS 需应用用空闲引脚自行 `GpioOutput::new` 占用（F405 自测用 PB0 演示，属 HAL 能力验证，不是 Board 已验证资源）。
