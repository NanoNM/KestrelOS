# 应用开发指南（application-development，M1 版）

> 状态：M1 把应用代码从 `user/` 迁到 **`applications/`**，默认示例改为通过 **Board** 取资源。**M1.2（本文件末尾「M1.2 资源传递」）**：应用从 Runtime 接收唯一 `Board`、`board.split()` 拆分、把每个任务所需的唯一句柄放进该任务专用的 `DeviceSlot<T>`；任务入口 `take()` 一次；任务**不得**再 `Board::claim()/take()`。下方 M1 章节里的 `Board::take()`/`led_output`/`GpioPin`/`board.peripherals` 写法是历史描述，**当前 API 以文末 M1.2 章节为准**。
> **2026-12-24 变更（用户指示）**：默认示例 `applications/examples/my_led.rs`（LED 闪烁 + 按键）**已删除**；当前唯一的仓内示例是 `applications/examples/baro_logger.rs`（仅 `board-kestrel-f405`，M3-4-D 的 DPS310 采样应用）。QEMU/RISC-V 的 `--app` 构体现在**没有默认任务**（只拆资源、不初始化外设，调度器进入 idle）。本文 §1/§2/§5 与 M1.2 示例里出现的 `my_led` 均按 **git 历史**理解（删除前最后版本见 `09c8ab6` 及更早）。
> 注意：应用目前仍是 `kestrel` 库内的模块（由 `src/lib.rs` `#[path = "../applications/mod.rs"]` 挂入，仅 `app` feature），
> **独立 Cargo 工程尚未实现**（§5 记录阻塞原因与验证路径）。原有 FreeRTOS 风格任务 API 与文档见 [`../app-writing-guide.md`](../app-writing-guide.md)。

## 1. 目录

```text
applications/
├── mod.rs                     # 应用入口 main(board: Board) -> !；按 Board 器件表挂载示例
└── examples/
    ├── baro_logger.rs         # 当前唯一仓内示例（仅 F405）：DPS310 周期采样
    └── example.rs             # 队列/生产者-消费者示例（未挂载，按需启用）
```

`user/` 目录只剩 `user/README.md` 迁移说明（旧路径已不再被编译）。

## 2. 已删除的默认示例 `examples/my_led.rs`（历史对照）

> **该文件已于 2026-12-24 删除**（用户指示）；下表保留迁移对照作为历史记录，代码见 git `09c8ab6` 及更早提交。

| 项 | 迁移前（`user/my_led.rs`） | 迁移后（`applications/examples/my_led.rs`，已删除） |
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
            ├─ [app]       Board::claim() → Result<Board, BoardError>   ← M1.2：全局唯一、!Copy（失败即停机）
            │               └─ application::main(board)                 ← 按值接收唯一 Board
            │                     ├─ board.split() → BoardResources（move-only 资源包装）
            │                     ├─ 应用消费所需资源：into_output/into_input/into_bus/… → 唯一 HAL 句柄
            │                     ├─ DeviceSlot<T>::put(句柄)（每任务一个槽、一个句柄）
            │                     └─ task_create(...) → 各任务入口 SLOT.take() → 句柄 move 到任务栈独占；
            │                          外设（SPI/UART/I2C）由需要的任务/驱动用 split() 到的资源消费初始化
            └─ [selftest/demo/realtime] 不涉及 Board；直接进入各自 start()
```

明确区分：**内核/运行时**（静态，无 init 函数）→ **芯片初始化**（`platform::init`）→ **板级**（M1.2：`Board::claim()` 全局唯一 + `split()` 纯拆分）→ **应用分配**（只对实际需要的资源 `into_*`，消费即初始化）→ **设备使用**（任务独占句柄）→ **应用逻辑**。没有"一个巨大的 init()"；也没有把所有外设一次全开。

## 4. 写一个新应用（M1 当前方式，仓内模块）

1. 新建 `applications/examples/<name>.rs`；`applications/mod.rs` 里 `#[path = "examples/<name>.rs"] mod <name>;`（M3-4-D 起按 Board 器件表决定是否启动；当前仓内示例只剩 `baro_logger`）。
2. 入口签名 `pub fn main(board: Board) -> !`；创建任务后 `start_scheduler()`（`crate::tasks::*`）。
3. ~~任务里 `let board = Board::take();`~~（M1 历史写法，**M1.2 已禁止**）；当前写法见文末「M1.2 资源传递」：`main` 里 `board.split()`，任务入口 `SLOT.take()`。
4. 外设（M1.2）：`let board::BoardResources { spi1, .. } = board.split();` → `let (bus, cs) = spi1.into_parts(spi::Config::mode0(4))?;` → 独占用 `hal::stm32f4::spi_device(bus, cs)`；多设备用 `SharedSpiBus::new(bus)` + 各设备 `GpioOutput` 片选；UART/I2C 类似（`res.usart1.into_serial(hal::config::UartConfig::new(115_200))`、`res.i2c1.into_i2c(hal::config::I2cConfig::new(100_000))`；也可用 `*_default()` 取板级默认配置）。
5. 构建/运行：
   - QEMU ARM（mock board）：`./run.sh --app --timeout 3`
   - QEMU RISC-V（mock board；`run.sh` 自动加 `hal,board-qemu-mock`）：`./run.sh --arch riscv --app --timeout 3`
   - F405 实机：`./scripts/hw.sh --chip f405 --app --speed 1000 --log docs/evidence/…log`

`kestrel::init() -> Result<Board, Error>` 的统一体验（用户任务书 §7 期望形）🕓 **尚未提供**：当前是 `runtime::boot()` 内固定阶段 + M1.2 `Board::claim() -> Result<Board, BoardError>`（Runtime 已处理失败：打印并停机）；应用层错误处理仍是现有 `fail_fast`/`bool` 约定。完整 `kestrel::init` API 需与 Runtime/Platform 的错误模型一起设计（见 [architecture-spec.md](architecture-spec.md) §4）。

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

**已完成的"最小验证"**：历史上同一份 `applications/examples/my_led.rs`（**已于 2026-12-24 删除**）在 QEMU ARM（mock board）、QEMU RISC-V（mock board）与 F405 实机（`board-kestrel-f405`）三种目标上编译/运行，证明 Application 只依赖 Board/HAL trait 即可换板换平台；当前唯一示例 `baro_logger` 仅在 F405（`board-kestrel-f405`）构建。独立 crate 化在 W3 完成后补做外部示例工程。

## 6. 迁移/兼容性提示

- 旧的 `./run.sh --app`、`./run.sh --arch riscv --app`、`./scripts/hw.sh --chip f405 --app` 命令保持不变（脚本已更新 feature：QEMU 自动加 `hal,board-qemu-mock`；F405/F407 自动加 `board-kestrel-f405`）。
- RISC-V **自测**不启用 `hal`（仍 32 条，计数不变）；RISC-V `--app` 新增启用 `hal,board-qemu-mock`（引脚为 `hal::mock::MockPin`，与旧 `platform::gpio` 在 QEMU 上的 no-op 行为等价：无真实 GPIO）。
- `user/` 下旧源码已移走；旧文档中写 `user/my_led.rs` 的地方见 [architecture-spec.md](architecture-spec.md) 与 README 更新说明。

## M1.1 补充：Board 选择与应用构建（2026-12-22 起强制）

- 应用固件（feature `app`）**必须**显式带一个 Board：`board-kestrel-f405`（实机 F405/F407）或 `board-qemu-mock`（仅 QEMU）。三者都不带时 `src/lib.rs` 的 `compile_error!` 会失败并提示应选哪个 feature。
- 一次构建只能选一个 Board；`board-kestrel-f405` 与 `board-qemu-mock` 同选 → 编译失败。`board-qemu-mock` 是仅仿真的 Mock Board，与任一硬件平台（`platform-stm32f405/407/h743`）同选 → 编译失败。
- 默认 `cargo build`（默认 features）面向 **QEMU ARM + mock 板**，不是硬件构建；实机构建必须 `--no-default-features` 并显式选平台与真实 Board。推荐直接用脚本：`./run.sh --app`（QEMU ARM）、`./run.sh --arch riscv --app`（QEMU RISC-V，自动加 `hal,board-qemu-mock`）、`./scripts/hw.sh --chip f405 --app` / `--chip f407 --app`（自动加 `board-kestrel-f405`）。
- H743 暂无 Board：`./scripts/hw.sh --chip h743 --app` 会在构建前被拒绝（exit 2）；H743 的 `--selftest/--neg/--realtime` 不带 Board 仍可用。
- ~~应用通过 `board.led_output(...)`/`board.button_input(...)` 取句柄~~ 是 M1 历史写法；**M1.2 起**改为 `board.split()` 得到资源包装，再 `into_output()/into_input()` 消费得到唯一句柄，见文末。

## M1.2 资源传递：Runtime → Board（唯一）→ Application split → Task 只拿自己的句柄

**强制规则**

1. **Runtime** 是唯一调用 `board::Board::claim()` 的地方（`src/runtime.rs`，仅 `app` 模式）；`claim()` 全局只成功一次，第二次 `Err(BoardError::AlreadyClaimed)`；失败时打印诊断并 `console::halt()`。Runtime 把 `Board` **按值**传给 `application::main(board)`。
2. **Application**（`applications/mod.rs` 的 `main` 与各示例的 `start`）负责 `let resources = board.split();`，只对**实际需要**的资源调用消费式 `into_*`；未用到的资源直接丢弃（不写寄存器、不占引脚）。禁止声明 `static BOARD`/`static ALL_RESOURCES` 之类聚合全局。
3. **每个任务只拿自己的句柄**：在示例模块里声明模块私有的 `static XXX_SLOT: DeviceSlot<具体句柄类型> = DeviceSlot::new();`，在创建任务前 `put(handle)`（只能成功一次），任务入口第一件事 `let ... = XXX_SLOT.take() else { … }`（只能成功一次，句柄按值 move 到任务栈）。一个任务一个槽一个句柄；**不得**把 `Board` 或 `BoardResources` 整体放进某个槽交给任务。
4. **禁止** `applications/` 出现：`Board::claim`、`Board::take`、`hal::stm32f4`、`hal::mock`、`board::pins`、`BOARD_PERIPHERALS`、`platform::stm32*`、`Pin::new`、`volatile`。这些由 `./run.sh --check` 机械检查（文档注释 `//!`/`///` 不计）。
5. 句柄类型用 `board::HalLedOutput` / `board::HalButtonInput` / `board::BoardResources` 等**按板导出的同别名**，应用代码不写具体平台类型（F405 是 `hal::stm32f4::GpioOutput/GpioInput`，QEMU mock 是 `hal::mock::MockPin`）。
6. 任务入口签名仍为 `extern "C" fn(*mut u8) -> !`，但**不使用 `param` 传句柄**（`param` 传 `null_mut()`）：裸指针类型擦除写错类型即 UB；槽本身的类型 `T` 就是句柄类型，`take()` 返回 `Option<T>`，不存在 transmute。任务名/栈/优先级与 M1 相同（`blinker1`/`blinker2`/`button_watch` 512 字、优先级 3）。
7. 句柄生命周期：`take()` 后归任务栈独占所有；任务运行期间一直有效。**任务被终止时 Rust 不会跑 `Drop`** → 句柄占用的引脚/外设/DMA/IRQ 直到复位才释放；持有设备句柄的任务不得自行终止或被终止后再使用设备。

**示例（历史上是 `applications/examples/my_led.rs`；该文件已于 2026-12-24 删除，当前实际代码见 `applications/examples/baro_logger.rs`）**

```ignore
static LED1_SLOT: DeviceSlot<board::HalLedOutput> = DeviceSlot::new();

extern "C" fn blinker1(_param: *mut u8) -> ! {
    let Some(led) = LED1_SLOT.take() else { /* 诊断并停驻 */ };
    blink_loop(led, 500)            // 只依赖 embedded-hal 的 OutputPin + StatefulOutputPin
}

pub fn start(resources: board::BoardResources) -> bool {
    let board::BoardResources { led1, led2, button, .. } = resources;
    let led1 = match led1.into_output() { Ok(v) => v, Err(_) => return false }; // 消费即占 PB12
    // …led2 / button 同理…
    if !LED1_SLOT.put(led1) { return false; }
    task_create(blinker1, "blinker1", 512, core::ptr::null_mut(), 3) && /* …其余两个任务… */
}
```

**共享总线（SPI/I2C）提示**：`SharedSpiBus`/`SharedI2c` 可被多个设备句柄借用；若设备要跨任务持有，总线对象本身需 `'static`：放进 `DeviceSlot<SharedSpiBus<Spi>>` 并 `lease() -> Option<&'static SharedSpiBus<Spi>>`（进入 `LEASED` 后不可再 `take`），然后 `bus.device(cs, delay)`。当前应用层实例是 `baro_logger`：`static I2C_SLOT: DeviceSlot<(HalI2cBus, u8)>` + `static I2C_BUS: SharedSlot<SharedI2c<HalI2cBus>>`（`SharedSlot` 只发布一次 `&'static` 共享总线，供驱动任务的 `I2cDevice` 借用）。其余 SPI 路径仍未在实机应用层演示（HAL + 自测验证见 [m1-2-ownership-design.md](m1-2-ownership-design.md) §5/§12/§14）。

**资源使用错误速查**：`HalError::Config` 通常表示引脚/外设已被占用或参数/地址不匹配；`HalError::Busy`/`Timeout`/`NoAck`/`Bus` 语义见 `src/hal/mod.rs`。重复 `init` 只有在第一个句柄**仍然存活**时才会被拒绝（占用随 `Drop` 释放）。
