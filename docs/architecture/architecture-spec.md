# KestrelOS 架构规范（Architecture Spec）—— 目标架构与 M1 落地状态

> 版本：Architecture Refactoring M1（2026-12-22）。授权：项目负责人（本任务书）。
> **本文区分「目标」与「已落地」**：已落地部分对应分支 `refactor/architecture-m1` 的实际代码；
> 未落地部分明确标 🕓 计划，不作为"已实现"。

## 1. 目标分层

```text
                 Application   applications/            （业务逻辑；不碰寄存器）
                      │
                      ▼
                    Board     boards/                  （板级硬件描述与资源；不写寄存器）
                      │
             +────────┴────────+
             ▼                 ▼
          Driver            （直连 HAL）
      drivers/official       drivers/user            （器件协议；只依赖 HAL trait）
             │                 │
             +────────┬────────┘
                      ▼
                     HAL      src/hal/                （接口 + 通用组合层 + Mock；平台无关）
                      │
                      ▼
                  Platform    src/platform/            （MCU 寄存器实现、时钟、PinMux、DMA、NVIC）
                      │
                      ▼
                 MCU Hardware

独立且不依赖上述任一层：Kernel（src/kernel/）与 Arch（src/arch/）。
```

Hardware → Platform → HAL → Board/Driver → Application 的**依赖方向单向**；Kernel、Arch 不依赖
Board/Driver/Application（也不依赖 HAL，见 §5 机械检查）。

## 2. 各层职责（权威定义）

| 层 | 目录（M1 实际） | 负责 | 不负责 |
| --- | --- | --- | --- |
| **Kernel** | `src/kernel/` | 任务/调度/同步/IPC/定时器/tickless/syscall/端口契约（`kernel::port`） | 任何架构/平台/HAL/Board 符号；不感知具体 MCU |
| **Arch** | `src/arch/{armv7m,riscv32}/` | CPU 端口：启动后进入、上下文保存/恢复、临界区、MPU/PMP、NVIC/异常、定时器寄存器 | 板级引脚、外设驱动、应用逻辑 |
| **Runtime** | `src/runtime.rs`、`src/tasks.rs`、`src/console.rs`、`src/text/` | 启动编排（`boot()`）、任务编写门面、控制台分发、文案 | 外设协议、板级事实 |
| **Platform** | `src/platform/`（`stm32f4.rs` + `stm32f4/{clock,uart,spi,i2c,dma,iwdg}.rs`、`stm32h743.rs`、`qemu_*.rs`、`gpio.rs`） | 寄存器访问、GPIO 配置、外设初始化、时钟树、PinMux/AF、DMA 控制器、NVIC/中断、板级给内核的"平台事实"（频率/控制台后端） | 认识"LED/按键"这类板级概念；不依赖 HAL/Board/Driver |
| **HAL 接口** | `src/hal/{mod,serial,dma,irq,spi,i2c,lock,pin}.rs` | 统一硬件访问接口：优先 `embedded-hal` 1.0（GPIO/SPI/I2C/Delay），1.0 未覆盖的 serial/DMA/IRQ 用自研 trait；统一错误 `HalError`；平台无关组合层（`CsSpiDevice`/`SharedSpiBus`/`SharedI2c`、`spi_transfer_and_flush`）；M1.2 资源占用登记（`pin`/`dma`/`irq`）与总线锁（`lock`，包装内核 `Mutex`） | 任何寄存器/芯片名/架构符号；不实现器件协议；不得依赖 Board |
| **HAL Adapter** | `src/hal/stm32f4.rs`（芯片相关，仅 F405/F407 编译） | 把 Platform 驱动实现成 HAL trait：M1.2 起 `GpioOutput`/`GpioInput`（输入输出 trait 分离）、`Spi`/`SpiDeviceCs`、`I2c`、`Serial`、`DwtDelay`、`DmaMem2Mem`、`IrqLine`；全部 `!Copy`，构造时占用引脚/外设实例/DMA stream/IRQ 线 | 板级引脚选择（由 Board 传入）、器件协议 |
| **HAL Mock** | `src/hal/mock.rs`（平台无关） | 仿真/主机上的替代实现（`MockPin/MockSpiBus/MockI2c/MockUart/MockDelay/MockDma/MockIrq`） | 不得冒充硬件；实机断言不得走 Mock |
| **Board** | `boards/kestrel_f405/`（真实板）、`boards/qemu_mock/`（仅仿真） | 引脚映射、LED/按键、UART/SPI/I2C 实例选择、板载连接关系、板级时钟/节拍/能力声明；M1.2 起 `Board::claim()`（全局唯一）+ `Board: !Copy` + `split() -> BoardResources`（move-only 资源包装；消费式 `into_output/into_input/into_bus/into_device/into_serial/into_i2c` 才初始化硬件） | 寄存器操作、外设驱动实现、器件协议；不虚构未验证资源；不对外暴露可复制的原始引脚/外设描述 |
| **Driver** | `drivers/official/`（当前 `jedec_id.rs`）、`drivers/user/`（🕓 预留，尚未创建） | 器件协议与功能：只依赖 `hal::` trait；可被多个 Board 复用 | `platform::*`、寄存器地址、芯片名、具体引脚/实例 |
| **Application** | `applications/mod.rs` + `applications/examples/`（当前唯一示例 `baro_logger.rs`，仅 F405；`my_led.rs` 已于 2026-12-24 删除） | 任务/业务逻辑：从 Runtime 注入的唯一 `Board` 经 `split()` 拆资源、把各任务所需句柄放入各自 `DeviceSlot<T>`、通过 `tasks::*` 创建任务 | 寄存器、`platform::stm32*`、裸 `Pin::new`、外设寄存器细节、`Board::claim/take`、直连 `hal::stm32f4`/`hal::mock`、板级原始引脚 |

## 3. Schema 原则（设计原则）

1. **HAL 不混入 MCU 寄存器实现**：接口/组合层/Mock 在 `src/hal/` 的平台无关文件；芯片绑定集中在 `hal::stm32f4`（文档定位为 HAL Adapter），并由 `run.sh --check` 检查门面与 mock 不含寄存器/架构符号。🕓 未来物理迁往 `platforms/stm32f4/`，路径以 `pub use` 兼容。
2. **Platform 一 chip 多 board**：`platform::stm32f4` 同时服务 STM32F405 与 F407（差异用 feature：Flash 大小 `FLASH_MPU_BYTES`、`link/*/memory.x`、`ARCH_DESCRIPTION`）；`kestrel-f405` Board 建立在 F4 平台之上。H743 独立实现（`src/platform/stm32h743.rs`），**H743 目前没有任何 HAL Adapter / Board / 实机 HAL 验证 → 仍是 `NOT VERIFIED`，不得宣称已支持**。
3. **Board 是纯数据 + 资源工厂**：Rust 静态配置（const），不引入 Devicetree；不写寄存器；普通用户改板 = 新增 `boards/<name>/` 四个文件（`mod.rs/pins.rs/peripherals.rs/config.rs`）+ 选 `board-*` feature（见 [board-design.md](board-design.md)）。
4. **Drivers 通用**：只依赖 HAL；无 `platform::`/`0x400`/`stm32`/`cortex_m` 字样（机械检查见 §5）。
5. **Kernel/Arch 独立**：`kernel/` 不得出现架构/平台/HAL 标识符；`arch/` 不得依赖 HAL（机械检查）。
6. **验证诚实**：Mock/QEMU 结果不得写成实机；实机证据进 `docs/evidence/` 并在 `STATUS.md` 分列（§3/§4/§5/§6）。

## 4. M1 实际落地矩阵

| 目标项 | M1 状态 | 证据 / 位置 |
| --- | --- | --- |
| 原始项目备份 + 记录 | ✅ | [backup-record.md](backup-record.md)（bundle+快照已验证） |
| 独立重构分支 | ✅ | `refactor/architecture-m1`（由 `main@938445f` 切出；未 push、未合并） |
| 当前架构调查 + 迁移对照 | ✅ | [current-architecture.md](current-architecture.md) |
| Board 层（F405 真实板） | ✅ | `boards/kestrel_f405/{mod,pins,peripherals,config}.rs`；F405 实机 release 自测含 `board=true(kestrel-f405…)` |
| Board 层（QEMU mock 板） | ✅（仅仿真） | `boards/qemu_mock/`；QEMU ARM / RISC-V `--app` 构建运行，板名明确标 `simulation only` |
| Application 迁移（`user/` → `applications/`） | ✅ | `applications/mod.rs`、`applications/examples/my_led.rs`（该示例已于 2026-12-24 删除，现为 `baro_logger.rs`）；任务名/栈/优先级/行为不变；F405 实机烧录运行 |
| Drivers 层最小切片 | ✅（仅 mock 验证） | `drivers/official/jedec_id.rs`；`hal.mock_traits` 的 `board_driver` diag 中 `drv=true`（mock 总线）；**无真实 SPI Flash → 实机数据 `NOT VERIFIED`** |
| 统一初始化阶段 | 🟨 部分 | `runtime::boot()`：运行时静态 → `platform::current::init()`（芯片）→ M1.2：`Board::claim()`（全局唯一、`!Copy`，失败即停机）→ `application::main(board)` → `board.split()` → 应用消费资源得唯一句柄 → `DeviceSlot` → 任务只拿自己的句柄。**尚无 `kestrel::init() -> Result<Board, Error>` 完整 API**（见 [application-development.md](application-development.md) §4） |
| 独立应用 Cargo 工程 | 🕓 未完成（已记录阻塞原因） | 单 crate 保留；验证路径见 [application-development.md](application-development.md) §5 与 [current-architecture.md](current-architecture.md) §9 |
| Cargo Workspace（`crates/`） | 🕓 计划 W1–W4 | 同上 §9（风险分析）；M1 采用"单 crate 内模块边界 + 顶层目录可迁移布局" |
| 物理移动 `src/platform/stm32f4/*` → `platforms/stm32f4/`、`src/hal/stm32f4.rs` → HAL Adapter 独立目录 | 🕓 计划 W2 | M1 保持路径与 cfg 兼容（不改所有 `crate::platform::stm32f4` 引用） |
| `drivers/user/`、`applications/tests/`、`platforms/stm32h7/` 等目录 | 🕓 未创建 | 不创建空目录（用户任务书："不要求一次性创建所有空目录"） |
| Kernel 调度/任务切换设计 | ✅ 未改 | 本 M1 未触碰 `src/kernel/`、`src/arch/` 设计 |
| **M1.1 收尾（2026-12-22）**：Board feature 互斥/合法性强制 | ✅ | `src/lib.rs` 三组 `compile_error!`（两 Board 同选 / mock 板+硬件平台 / app 无 Board）；`scripts/hw.sh` 对 `--chip h743 --app` 提前拒绝；正反向编译矩阵 `docs/evidence/m1-1-board-feature-matrix-2026-12-22.log`；见 §7 |
| M1.1：资源所有权审查（只记录，不实现框架） | ✅ 审查记录（历史快照；M1.2 已按其结论实施） | [resource-ownership.md](resource-ownership.md)：M1.1 时点现状；当前规则见 §8 与 [m1-2-ownership-design.md](m1-2-ownership-design.md) |
| **M1.2 资源所有权加固**（2026-12-22，已实施） | ✅（未实现项见设计 §14） | Phase A 审计 [m1-2-resource-audit.md](m1-2-resource-audit.md)；Phase B 设计+评审+实施对照 [m1-2-ownership-design.md](m1-2-ownership-design.md)；规则表见 §8；证据见 `STATUS.md` §3–§5.1/§12 |
| M1.1：多核架构约束（只加约束，不实现 SMP） | ✅ 规范 + 审计 | [multicore-constraints.md](multicore-constraints.md)：C1–C7；Scheduler/Task/Sync/IPC/Interrupt/Timer/Memory/Runtime 现状差距如实列出 |

## 5. 机械检查（`./run.sh --check`）

`--check` 在构建前执行四组 grep（任何命中即失败）：

1. Kernel 纯度：`src/kernel/` 不得含 `cortex_m|SYST|SCB|PendSV|NVIC|PSP|mepc|…|riscv` 与 `qemu|stm32|mps2|artery`（`//!` 文档行除外）。
2. HAL 分层：`src/kernel/`、`src/arch/` 不得含 `hal::|embedded_hal`；`src/hal/{mod,mock,serial,dma,irq,spi}.rs` 不得含 `0x400|0xE000|cortex_m|volatile|core::arch`。
3. **Board/Driver（M1 新增）**：`drivers/` 不得含 `platform::|stm32|qemu|0x400|0xE000|volatile|cortex_m`；`boards/` 不得含 `0x400|0xE000|read_volatile|write_volatile|core::arch`；`applications/` 不得含 `platform::stm32|read_volatile|write_volatile|Pin::new`。
4. CI 门禁（`scripts/status.sh --check`）：AUTOGEN 新鲜度、当前文档不写死计数、链接与证据存在、结果登记齐全。

## 6. 非目标（M1 不做）

- 不重写内核/调度/切换；不删除任何既有功能、断言或平台路径；不改 HAL trait 的既有语义（仍为阻塞轮询）。
- 不引入 Devicetree、Kconfig、async 执行器、厂商 HAL crate。
- 不把任何未实机验证的能力标记为已支持（H743 HAL、外设 DMA、中断驱动 I/O、I2C 数据读写等保持 `NOT VERIFIED`）。

## 7. Board feature 选择规则（M1.1 起强制）

| 规则 | 实现 | 验证（见 `docs/evidence/m1-1-board-feature-matrix-2026-12-22.log`） |
| --- | --- | --- |
| 一次构建恰好选一个 Board | `src/lib.rs`：`#[cfg(all(feature="board-kestrel-f405", feature="board-qemu-mock"))] compile_error!(…)` | N1（F405+mock 同选）、N5（默认 features + board-kestrel-f405）必须失败 ✅ |
| Mock 板只能用于 QEMU，不得成为硬件构建的隐式默认 | `src/lib.rs`：`board-qemu-mock` + 任一 `platform-stm32f405/407/h743` → `compile_error!`；`Cargo.toml` 默认 features 仅服务默认的 QEMU ARM 目标；`hw.sh` 的硬件构建一律 `--no-default-features` 且只加真实 Board | N2（F405+mock）必须失败 ✅；硬件正例 P2/P3/P4 通过 ✅ |
| `app` 构建必须显式带一个 Board | `src/lib.rs`：`app` + 无任何 `board-*` → `compile_error!`；`run.sh` 为 QEMU ARM/RISC-V `--app` 自动加 `hal,board-qemu-mock`，`hw.sh` 为 F405/F407 自动加 `board-kestrel-f405` | N3（F405 app 无 Board）、N6（H743 app）、N7（RISC-V app 无 Board/hal）必须失败 ✅ |
| 真实 Board 只能配对应平台 | `boards/kestrel_f405/mod.rs` 顶部 `compile_error!`（需 `hal`+`arch-armv7m`+F405/F407）；`board-kestrel-f405` 隐含 `hal`+`arch-armv7m` | N4（F405 板 + QEMU ARM 平台）必须失败 ✅ |
| H743 无 Board：自测/负向/实时性可用，`--app` 明确拒绝 | `scripts/hw.sh`：`--chip h743 --app` → stderr 说明并 exit 2；H743 selftest 的 `board_driver` 段标 `board=true(n/a (no board-* feature))`，不虚构 Board | N8（脚本级拒绝）✅；P5（H743 selftest，无 Board）编译通过 ✅ |
| QEMU RISC-V 自测不启用 `hal`/Board（保持 32 条不变）；RISC-V `--app` 显式 `hal,board-qemu-mock` | `run.sh`：RISC-V `--app` 追加 `hal`、`board-qemu-mock`；自测不加 | P6/P7 编译通过 ✅；QEMU 运行见 STATUS §4/§12 |

**注意**：默认 `cargo build`（不带 `--no-default-features`）的目标是 **QEMU ARM + mock 板**，这是默认 feature 组合的显式选择，不是硬件构建；任何硬件构建都必须 `--no-default-features` 并显式选平台与真实 Board（`scripts/hw.sh` 已如此）。`board-kestrel-f405` 不是默认 feature。

**M1.1 未实现**：资源所有权/独占令牌框架（M1.2 已实施一部分，规则见 §8）、SMP（见 [multicore-constraints.md](multicore-constraints.md)）、`kestrel::init()`、Workspace 拆分。

## 8. 资源所有权规则（M1.2 起强制，已实施）

| 资源 | 规则 | 机制 | 未实现/边界（不得虚报） |
| --- | --- | --- | --- |
| Board | 全局只成功 `claim()` 一次；`Board: !Copy`，字段私有；只经 `split()` 得到 move-only 资源包装并消费一次 | `AtomicBool` + 类型层 | `claim` 永久占用（直到复位）；Runtime 失败即停机 |
| GPIO | 同一物理引脚同一时刻只有一个 `GpioOutput` 或 `GpioInput`；输入/输出 trait 分离；`into_input/into_output` 保留占用 | `hal::pin::PinClaim`（原始 `(port,pin)` 位图）+ `!Copy` 句柄 | mock 引脚不进位图；复用（AF）只由外设 init 占用；Drop 释放后可重占；直调 `platform::gpio` 可绕过 |
| SPI | 总线 `!Copy`；独占 `CsSpiDevice` 或 `SharedSpiBus::device` 多设备；事务整段（CS 有效→传输→flush→CS 释放）持锁；出错也释放 CS（先尽力 flush）并解锁 | `PeripheralClaim`+3 `PinClaim`+`BusLock`（内核 Mutex，优先级继承） | 无总线仲裁/队列/异步/DMA；共享总线跨任务需 `DeviceSlot::lease` 静态存放；示例应用未用，仅 HAL+自测验证（单任务交替，无并发压测） |
| I2C | 总线 `!Copy`；独占 `I2c` 或 `SharedI2c::device(addr)`；`transaction` 整段持锁；地址不匹配 `Err(Config)` | `PeripheralClaim`+2 `PinClaim`+`BusLock` | **相邻 `Write→Read` 合并为 repeated START**（M2-03 起：`should_merge_write_read` + `hal::stm32f4::I2c::write_read`）；其它组合仍是独立事务；无真实从设备 → 数据相位 `NOT VERIFIED` |
| UART | `Serial: !Copy`；`init` 占实例+2 引脚；TX/RX 同一句柄；polling blocking 不变 | `PeripheralClaim`+2 `PinClaim` | **无 TX/RX split**、无中断/DMA；`Drop` 只释放占用不关闭 USART；跨任务共享由应用串行化 |
| DMA | `DmaMem2Mem::claim(index)` 占 DMA2 stream；`!Copy`；缓冲借用至阻塞完成；超时/错误先 disable | `hal::dma::StreamClaim`（控制器×8 stream） | 仅 DMA2 MEM2MEM 阻塞；无外设方向/异步/中断/队列 |
| IRQ | `hal::irq::Claim`/`stm32f4::IrqLine` 占一条线；重复 claim 拒绝；操作只作用于自己的线；`claim` 不自动使能；Drop 只释放登记 | `Claim` 位图（256 线） | **无动态 handler 注册框架**（静态向量表）；Drop 不 disable；`arch::nvic`/`uart::enable_rx_irq` 仍可绕过；无外设 claim 自己的 IRQ |
| Task 传递 | Runtime `claim` → Application `split()` → 各任务专用 `DeviceSlot<T>` → 任务入口 `take()` 一次；`applications/` 禁止 `Board::claim/take`、`hal::stm32f4`/`hal::mock`、板级原始引脚 | `DeviceSlot` 状态机 + `run.sh --check` 门禁 | 任务终止不跑 `Drop`（占用泄漏到复位）；无 SMP |

### 8.1 M2 新增规则（2026-12-22 实施，已实机验证部分见 STATUS.md）

| 资源/机制 | 规则 | 机制 | 未实现/边界（不得虚报） |
| --- | --- | --- | --- |
| IRQ handler | 外部中断只在 arch 注册表登记后由分发器调用；未注册 → `DefaultHandler`（不静默吞）；`IrqLine::enable()` 需已装 handler 且优先级 ≥ `PERIPHERAL_PRIO_MIN(0x80)` | `arch::armv7m::irq`（240 槽 `AtomicUsize`）+ `hal::irq`/`IrqLine` | 一线多 handler、优先级分组未实现；0x80 是**策略分区**不是硬件强制（绕过 HAL 直写 NVIC 仍可能） |
| ISR/task 上下文 | ISR 中 `BusLock` 阻塞原语 fail-fast；回收登记只在任务上下文成功 | `kernel::port::install_in_isr`（F4/QEMU/**H743 已于 `d6e98bb` 补装**） | 新平台若忘记安装钩子 → 守卫静默失效（H743 曾如此）；`fn()` handler 无法编译期禁止阻塞调用 |
| Timer | 硬件 Timer（TIM2..TIM5，1 µs）与内核 SysTick 节拍、软件定时器分工明确；`ARR = ticks − 1`、PSC 由运行期时钟换算且要求整除 | `platform::stm32f4::timer` + `hal::timer` + `HardwareTimer` | PWM/输入捕获/输出比较未实现；1 µs 是计数分辨率不是中断延迟 |
| 句柄生命周期 | `close()` = deinit 硬件 + 释放全部占用 + 注销回收 token；`Drop` 保守（只释放登记/关中断，不 deinit） | 各 HAL 句柄 `close()`/`Drop` + 平台 `deinit` | 被终止任务不跑 `Drop` |
| 任务终止回收 | 只覆盖**调度器启动后、任务上下文创建的独占句柄**；`MAX_TRACKED=32`；bootstrap/共享总线（`disarm`）/平台直调句柄不跟踪；"尽力归还登记"，不保证共享总线或半途事务一致；持 `BusLock` 的任务不得被终止 | `hal::reclaim::Tracked` + `kernel::port::task_exit`（临界区内调用，`owner+generation` 匹配） | 非任务上下文所有权、跨核回收、表满降级 |
| 共享总线并发 | 一总线多设备整段持锁（内核 Mutex，优先级继承），错误路径先 flush 再释放 CS；双任务压测通过 | `hal::{lock,spi}` `SharedSpiBus`/`SharedSpiDevice` | 无排队/仲裁/QoS；SPI 数据回读未验证（内部回环实测不成立） |
| DMA | 仅 USART1/SPI1 映射（RM0090），字节宽度、阻塞轮询；首次使用才占流；`abort()` 可停可清可复用 | `platform::stm32f4::dma` + `hal::dma`/`hal/stm32f4.rs` | **外设方向数据面 NOT VERIFIED**（USART1 TX `TCIF` 不置、SPI1 `Err(Bus)`）；循环/双缓冲/FIFO/中断异步未实现 |

设计与评审细节见 [m1-2-ownership-design.md](m1-2-ownership-design.md)。
