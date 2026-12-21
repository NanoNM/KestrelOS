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
| **HAL 接口** | `src/hal/{mod,serial,dma,irq,spi}.rs` | 统一硬件访问接口：优先 `embedded-hal` 1.0（GPIO/SPI/I2C/Delay），1.0 未覆盖的 serial/DMA/IRQ 用自研 trait；统一错误 `HalError`；平台无关组合层（`CsSpiDevice`、`spi_transfer_and_flush`） | 任何寄存器/芯片名/架构符号；不实现器件协议 |
| **HAL Adapter** | `src/hal/stm32f4.rs`（芯片相关，仅 F405/F407 编译） | 把 Platform 驱动实现成 HAL trait（`GpioPin/Spi/SpiDeviceCs/I2c/Serial/DwtDelay/DmaMem2Mem/Nvic`） | 板级引脚选择（由 Board 传入）、器件协议 |
| **HAL Mock** | `src/hal/mock.rs`（平台无关） | 仿真/主机上的替代实现（`MockPin/MockSpiBus/MockI2c/MockUart/MockDelay/MockDma/MockIrq`） | 不得冒充硬件；实机断言不得走 Mock |
| **Board** | `boards/kestrel_f405/`（真实板）、`boards/qemu_mock/`（仅仿真） | 引脚映射、LED/按键、UART/SPI/I2C 实例选择、板载连接关系、板级时钟/节拍/能力声明、**把板级资源变成 HAL 句柄**（`led_output`/`button_input`） | 寄存器操作、外设驱动实现、器件协议；不虚构未验证资源 |
| **Driver** | `drivers/official/`（当前 `jedec_id.rs`）、`drivers/user/`（🕓 预留，尚未创建） | 器件协议与功能：只依赖 `hal::` trait；可被多个 Board 复用 | `platform::*`、寄存器地址、芯片名、具体引脚/实例 |
| **Application** | `applications/mod.rs` + `applications/examples/`（`my_led.rs` 为默认应用） | 任务/业务逻辑：通过 Board 拿 HAL 资源、通过 `tasks::*` 创建任务 | 寄存器、`platform::stm32*`、裸 `Pin::new`、外设寄存器细节 |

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
| Application 迁移（`user/` → `applications/`） | ✅ | `applications/mod.rs`、`applications/examples/my_led.rs`；任务名/栈/优先级/行为不变；F405 实机烧录运行 |
| Drivers 层最小切片 | ✅（仅 mock 验证） | `drivers/official/jedec_id.rs`；`hal.mock_traits` 的 `board_driver` diag 中 `drv=true`（mock 总线）；**无真实 SPI Flash → 实机数据 `NOT VERIFIED`** |
| 统一初始化阶段 | 🟨 部分 | `runtime::boot()`：运行时静态 → `platform::current::init()`（芯片）→ `Board::take()`（板级资源，仅 app 模式）→ `application::main(board)` → 各任务的 Driver/设备初始化。**尚无 `kestrel::init() -> Result<Board, Error>` 完整 API**（见 [application-development.md](application-development.md) §4） |
| 独立应用 Cargo 工程 | 🕓 未完成（已记录阻塞原因） | 单 crate 保留；验证路径见 [application-development.md](application-development.md) §5 与 [current-architecture.md](current-architecture.md) §9 |
| Cargo Workspace（`crates/`） | 🕓 计划 W1–W4 | 同上 §9（风险分析）；M1 采用"单 crate 内模块边界 + 顶层目录可迁移布局" |
| 物理移动 `src/platform/stm32f4/*` → `platforms/stm32f4/`、`src/hal/stm32f4.rs` → HAL Adapter 独立目录 | 🕓 计划 W2 | M1 保持路径与 cfg 兼容（不改所有 `crate::platform::stm32f4` 引用） |
| `drivers/user/`、`applications/tests/`、`platforms/stm32h7/` 等目录 | 🕓 未创建 | 不创建空目录（用户任务书："不要求一次性创建所有空目录"） |
| Kernel 调度/任务切换设计 | ✅ 未改 | 本 M1 未触碰 `src/kernel/`、`src/arch/` 设计 |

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
