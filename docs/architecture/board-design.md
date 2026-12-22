# Board 层设计（board-design）

> 状态：M1 已落地 `boards/kestrel_f405/`（真实板）与 `boards/qemu_mock/`（仅仿真）。
> `boards/kestrel_h743/` **未创建**：H743 尚无 HAL 实现，也没有经过逐脚确认的板级引脚表，不虚构。

## 1. 定位

Board 是**一块具体开发板的硬件描述与资源组织层**：

- 知道"这块板上 LED1 接 PB12、按键接 PD8、USART1/SPI1/I2C1 用哪些脚"；
- 不知道、也不操作任何寄存器（寄存器属于 Platform）；
- 不实现器件协议（属于 Driver）；
- 把板级资源**变成可用的 HAL 句柄**（`led_output(led) -> Option<HalPin>`、`button_input(button) -> Option<HalPin>`），交给 Application/Driver 使用。

采用 **Rust 静态配置（const）**，不引入 Devicetree：对单核 MCU 的小板子，`const PIN: Pin` + `#[derive(Clone, Copy)] struct Board` 已足够，且编译期常量化、零运行时开销、可被静态分析。

## 2. 文件结构（以 `boards/kestrel_f405/` 为例）

| 文件 | 内容 | 是否允许改板时编辑 |
| --- | --- | --- |
| `mod.rs` | `Board` 结构（`name/leds/button/peripherals/config`）+ `Board::take()` + `led_output/button_input`（调 HAL 适配器）+ `Led/Button/Leds/BoardError` + `HalPin` 别名 | 模板固定；换板一般只改下面三个文件 |
| `pins.rs` | 板级引脚常量：`LED1=PB12`、`LED2=PB13`、`BUTTON=PD8`、`USART1_TX/RX`、`SPI1_SCK/MISO/MOSI/CS`、`I2C1_SCL/SDA` | ✅ 主要修改处 |
| `peripherals.rs` | 外设实例选择 + 引脚组：`BoardPeripherals{usart1,spi1,i2c1}`、`UartPins/SpiPins/I2cPins`、`BOARD_PERIPHERALS` | ✅ 选实例/换脚时改 |
| `config.rs` | `BOARD_NAME`、`BoardConfig`（节拍、HSE、控制台、能力声明 `has_usart1/has_spi1/has_i2c1/has_i2c_devices/led_count/has_button`） | ✅ 改时钟/能力声明处 |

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
6. 在 `mod.rs` 写 `HalPin` 与 `led_output/button_input`：调对应平台的 HAL Adapter（例如 STM32F4 用 `hal::stm32f4::GpioPin::output(pin, active_low)`）。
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
| I2C1 | PB6/PB7 AF4 开漏上拉 | H4/H8 实机；总线上**无器件**（`has_i2c_devices = false`） |
| 传感器 | **无**（未连接/未验证任何器件） | — |
| 控制台 | RTT（SWD） | F4 平台事实 |

Board 只写**有实机证据的板级事实**；`has_i2c_devices=false`、无传感器资源，是为了不把未焊接的设备"描述成存在"。

## 4.1 Board 选择规则与资源所有权（M1.1）

- **feature 互斥/合法性**由 `src/lib.rs` 的 `compile_error!` 强制：一次构建只能选一个 Board；`board-qemu-mock` 只在 QEMU 平台合法、不得用于硬件平台；`app` 构建必须显式带一个 Board（详见 [architecture-spec.md](architecture-spec.md) §7 与证据 `docs/evidence/m1-1-board-feature-matrix-2026-12-22.log`）。`board-kestrel-f405` **不是**默认 feature；默认 features（QEMU ARM 目标）才带 `board-qemu-mock`。
- **资源所有权现状（未解决，不要当成已解决）**：`Board`/`BoardPeripherals`/`GpioPin` 等句柄是 `Copy` 的纯数据/薄封装；`Board::take()` 可重复调用；`led_output(led)` 可对同一引脚重复调用并重置电平；USART/SPI/I2C 实例无占用标记；DMA 流与 NVIC 中断号无分配器。完整审查见 [resource-ownership.md](resource-ownership.md)。

## 5. 与其它层的关系

- Application：`let board = crate::board::Board::take();`（或由 `runtime::boot()` 传入 `application::main(board)`）；用 `board.led_output(board.leds.led1)` 得到 `HalPin`（HAL trait 实现）。
- Driver：Board 不直接创建 Driver；应用把 `board.peripherals.spi1`（实例+引脚）交给 `hal::stm32f4::Spi::init` → `spi_device(bus, cs)` 得到 `SpiDeviceCs`，再传给 `drivers::official::jedec_id::read(&mut dev)`。
- Platform：Board 仅引用其 `Pin/Port/Instance` 标号类型；真正的寄存器配置由 HAL Adapter → Platform 完成。
