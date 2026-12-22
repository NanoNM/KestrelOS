# 应用开发指南（application-development，M1 版）

> 状态：M1 把应用代码从 `user/` 迁到 **`applications/`**，默认示例改为通过 **Board** 取资源。
> 注意：应用目前仍是 `kestrel` 库内的模块（由 `src/lib.rs` `#[path = "../applications/mod.rs"]` 挂入，仅 `app` feature），
> **独立 Cargo 工程尚未实现**（§5 记录阻塞原因与验证路径）。原有 FreeRTOS 风格任务 API 与文档见 [`../app-writing-guide.md`](../app-writing-guide.md)。

## 1. 目录

```text
applications/
├── mod.rs                     # 应用入口 main(board: Board) -> !；挂载默认示例
└── examples/
    ├── my_led.rs              # 默认官方示例：LED1/LED2 闪烁 + 按键切换（原 user/my_led.rs）
    └── example.rs             # 队列/生产者-消费者示例（未挂载，按需启用）
```

`user/` 目录只剩 `user/README.md` 迁移说明（旧路径已不再被编译）。

## 2. 默认示例 `examples/my_led.rs`（迁移对照）

| 项 | 迁移前（`user/my_led.rs`） | 迁移后（`applications/examples/my_led.rs`） |
| --- | --- | --- |
| 引脚 | 硬编码 `Pin::new(Port::B,12)` / `(Port::B,13)` / `(Port::D,8)` | Board 资源：`board.leds.led1/led2`、`board.button`（F405 的 `boards/kestrel_f405/pins.rs`：PB12/PB13/PD8；QEMU 的 `boards/qemu_mock`） |
| 引脚配置 | 应用直接调 `hal::stm32f4::GpioPin::output/input`（或 `hal` 关闭时旧 `platform::gpio`） | `board.led_output(led)` / `board.button_input(button)`（Board → HAL 句柄） |
| 任务循环 | `blink_loop<P: OutputPin + StatefulOutputPin>`、`button_loop<P: InputPin>` | **不变** |
| 任务名/栈/优先级 | `blinker1`(512,3)、`blinker2`(512,3)、`button_watch`(512,3) | **不变** |
| LED 行为 | LED1 500 ms 翻转、LED2 200 ms 翻转（`BUTTON_FLG=true` 时）；flag=false 时 1 ms 轮询 | **不变** |
| 按键行为 | 低有效，按下打印 `[button] pressed at tick=…`、翻转 `BUTTON_FLG`、200 ms 消抖、每 10 ms 扫描 | **不变**（未改消抖逻辑） |
| 依赖 feature | `app` +（可选 `hal`） | `app` + `hal` + 一个 `board-*`（F405 实机：`board-kestrel-f405`；QEMU：`board-qemu-mock`） |

## 3. 启动与初始化顺序（M1 实际，见 `src/runtime.rs::boot`）

```text
_reset / _start（bin/arm.rs 或 bin/riscv.rs）
  └─ kestrel::runtime::boot()
       ├─ 横幅（M1）
       ├─ platform::current::init()        ← 芯片级：钩子→时钟(H1/H2 168MHz 或 HSI 回退)→tick 频率→FPU/MPU→优先级→DWT→SysTick
       ├─ M2 计时自检（有宿主参考时钟时）
       └─ 运行模式互斥：app > selftest > realtime > demo
            ├─ [app]       Board::take()   ← 板级：纯资源描述（无寄存器访问）
            │               └─ application::main(board)
            │                     ├─ 创建任务（task_create：静态栈池/TCB）
            │                     └─ 各任务内做 Driver/设备级初始化：
            │                           board.led_output(..) → HAL Adapter → Platform 寄存器配置
            │                           （外设如 SPI/UART/I2C 同样在任务里经 board.peripherals 初始化）
            └─ [selftest/demo/realtime] 不涉及 Board；直接进入各自 start()
```

明确区分：**内核/运行时**（静态，无 init 函数）→ **芯片初始化**（`platform::init`）→ **板级**（`Board::take`，纯数据）→ **设备初始化**（各任务的 HAL/Driver 调用）→ **应用逻辑**。没有"一个巨大的 init()"；也没有把所有外设一次全开。

## 4. 写一个新应用（M1 当前方式，仓内模块）

1. 新建 `applications/examples/<name>.rs`；`applications/mod.rs` 里 `#[path = "examples/<name>.rs"] mod <name>;`（替换或并存 `my_led`）。
2. 入口签名 `pub fn main(board: Board) -> !`；创建任务后 `start_scheduler()`（`crate::tasks::*`）。
3. 任务里：`let board = Board::take();`（或把 `board` 存成 `static`/经参数传入）→ `board.led_output(board.leds.led1)` 得 `HalPin`（在 F405 是 `hal::stm32f4::GpioPin`；在 QEMU 是 `hal::mock::MockPin`）→ 用 `embedded-hal` trait 方法操作。
4. 外设：`board.peripherals.spi1`（实例+引脚）→ `hal::stm32f4::Spi::init(...)` → `hal::stm32f4::spi_device(bus, cs)` → `drivers::official::jedec_id::read(&mut dev)`；I2C/UART 类似（`I2c::init`、`Serial::init`）。
5. 构建/运行：
   - QEMU ARM（mock board）：`./run.sh --app --timeout 3`
   - QEMU RISC-V（mock board；`run.sh` 自动加 `hal,board-qemu-mock`）：`./run.sh --arch riscv --app --timeout 3`
   - F405 实机：`./scripts/hw.sh --chip f405 --app --speed 1000 --log docs/evidence/…log`

`kestrel::init() -> Result<Board, Error>` 的统一体验（用户任务书 §7 期望形）🕓 **尚未提供**：当前是 `runtime::boot()` 内固定阶段 + `Board::take()`（不可失败）；错误处理仍是现有 `fail_fast`/`bool` 约定。完整 API 需与 Runtime/Platform 的错误模型一起设计（见 [architecture-spec.md](architecture-spec.md) §4）。

## 5. 独立 Cargo 工程（用户任务书 §6）—— M1 未完成，阻塞原因与路径

**目标体验**（尚未实现）：

```text
my-kestrel-app/
├── Cargo.toml   # 依赖 kestrel-kernel / kestrel-runtime / platforms / boards / drivers
└── src/main.rs  # #[entry] fn main() -> ! { kestrel_runtime::boot::<BoardF405>() }
```

**阻塞原因（如实）**：
1. 当前是单 Cargo Package：`kestrel` 库把 `applications/`、`boards/`、`drivers/` 以 `#[path]` 编译进自身；crate 外部无法替换 `application` 模块或选择 `board-*`（feature 统一）。
2. 固件链接依赖根包的 `build.rs`（按平台复制 `memory.x` 到 `OUT_DIR`）+ `.cargo/config.toml`（`-Tlink.x` / `-Tlink-riscv32.x`、目标三元组）；外部工程需自备同等的链接脚本/入口或由 runtime crate 提供构建模板。
3. `cortex-m-rt` 的 `#[entry]`、`_start`（RISC-V）与 `#[panic_handler]` 目前在根 bin/库内，拆 crate 需重新归属（见 [current-architecture.md](current-architecture.md) §9 W1–W3）。
4. 不能在 M1 内安全完成 workspace 拆分（用户任务书允许："如果当前拆分会导致链接、编译目标、feature 或实机验证风险过高，可以保留单 crate 内的模块隔离，并给出未来 Workspace 迁移方案"）。

**已完成的"最小验证"**：同一份 `applications/examples/my_led.rs` 在 QEMU ARM（mock board）、QEMU RISC-V（mock board）与 F405 实机（`board-kestrel-f405`）三种目标上编译/运行，证明 Application 只依赖 Board/HAL trait 即可换板换平台；独立 crate 化在 W3 完成后补做外部示例工程。

## 6. 迁移/兼容性提示

- 旧的 `./run.sh --app`、`./run.sh --arch riscv --app`、`./scripts/hw.sh --chip f405 --app` 命令保持不变（脚本已更新 feature：QEMU 自动加 `hal,board-qemu-mock`；F405/F407 自动加 `board-kestrel-f405`）。
- RISC-V **自测**不启用 `hal`（仍 32 条，计数不变）；RISC-V `--app` 新增启用 `hal,board-qemu-mock`（引脚为 `hal::mock::MockPin`，与旧 `platform::gpio` 在 QEMU 上的 no-op 行为等价：无真实 GPIO）。
- `user/` 下旧源码已移走；旧文档中写 `user/my_led.rs` 的地方见 [architecture-spec.md](architecture-spec.md) 与 README 更新说明。

## M1.1 补充：Board 选择与应用构建（2026-12-22 起强制）

- 应用固件（feature `app`）**必须**显式带一个 Board：`board-kestrel-f405`（实机 F405/F407）或 `board-qemu-mock`（仅 QEMU）。三者都不带时 `src/lib.rs` 的 `compile_error!` 会失败并提示应选哪个 feature。
- 一次构建只能选一个 Board；`board-kestrel-f405` 与 `board-qemu-mock` 同选 → 编译失败。`board-qemu-mock` 是仅仿真的 Mock Board，与任一硬件平台（`platform-stm32f405/407/h743`）同选 → 编译失败。
- 默认 `cargo build`（默认 features）面向 **QEMU ARM + mock 板**，不是硬件构建；实机构建必须 `--no-default-features` 并显式选平台与真实 Board。推荐直接用脚本：`./run.sh --app`（QEMU ARM）、`./run.sh --arch riscv --app`（QEMU RISC-V，自动加 `hal,board-qemu-mock`）、`./scripts/hw.sh --chip f405 --app` / `--chip f407 --app`（自动加 `board-kestrel-f405`）。
- H743 暂无 Board：`./scripts/hw.sh --chip h743 --app` 会在构建前被拒绝（exit 2）；H743 的 `--selftest/--neg/--realtime` 不带 Board 仍可用。
- 应用通过 Board 取 HAL 资源（`board.led_output(...)`/`board.button_input(...)`）是 M1 既定写法；但请注意 [resource-ownership.md](resource-ownership.md) 的审查结论：`Board`/`GpioPin` 等句柄仍 `Copy`、`Board::take()` 与 `led_output()` 可重复调用，尚无独占令牌——不要在应用里假设"取到即独占"，也不要在多处重复初始化同一外设。
