# 当前架构调查（Architecture Refactoring M1 · 第二阶段，依据真实源码）

> **M1.1/M1.2 后续更新**：本文是 M1 开始前的架构调查快照（表中的 `GpioPin`/`Board::take`/`Nvic` 等为当时形态）。M1.1 Board feature 强制与 M1.2 资源所有权加固后的现状以 [architecture-spec.md](architecture-spec.md) §7/§8、[m1-2-resource-audit.md](m1-2-resource-audit.md)、[m1-2-ownership-design.md](m1-2-ownership-design.md) 与 `STATUS.md` 为准。

> 基线：`main` @ `938445f`（备份已验证，见 [`backup-record.md`](backup-record.md)）；调查在分支 `refactor/architecture-m1` 上进行。
> 本文只描述**代码里实际存在的东西**（2026-12-22 逐文件核对）；"目标"与"计划"另见 [architecture-spec.md](architecture-spec.md) 与 [§9 Workspace 迁移方案](#9-未来-workspace-迁移方案w1w4)。
> 代码量：`src/` + `user/` 共 64 个 `.rs` 文件、约 22,400 行（其中 `src/selftest.rs` 约 4,055 行）。

## 1. 构建形态（单 Cargo Package）

- 一个库 `kestrel`（`[lib] path = "src/lib.rs"`）+ 两个固件 bin：`KestrelOS`（`src/bin/arm.rs`，`required-features = ["arch-armv7m"]`）与 `KestrelOS-riscv`（`src/bin/riscv.rs`，`required-features = ["arch-riscv32"]`）。
- `.cargo/config.toml`：默认目标 `thumbv7em-none-eabihf`，`rustflags = ["-C","link-arg=-Tlink.x"]`；RISC-V 目标 `riscv32imac-unknown-none-elf`，`linker = "rust-lld"`，`-Tlink-riscv32.x`。
- `build.rs`（43 行）：按 feature **单选**平台并把对应 `link/<platform>/memory.x` 复制到 `OUT_DIR`（QEMU mps2 / stm32h743 / stm32f407 / stm32f405；RISC-V 用 `link-riscv32.x`，不 `INCLUDE memory.x`）。`cargo:rustc-link-search` 指向 `OUT_DIR` 与包根。
- 应用与自测**不是独立 crate**：`src/lib.rs` 在 `app` feature 下用 `#[path = "../user/mod.rs"] pub mod application;` 把 `user/` 挂进 `kestrel` 库；`selftest`/`demo`/`realtime`/`negative` 模块也都在库里（见 `docs/known-issues.md` KI-030）。
- 依赖仅 2 个可选 crate：`cortex-m`/`cortex-m-rt`（`arch-armv7m`）、`embedded-hal = "1.0.0"`（`hal`）。

## 2. 目录与文件职责（实际）

| 位置 | 行数量级 | 真实职责 | 归属层 |
| --- | --- | --- | --- |
| `src/kernel/`（`mod,sched,sync,ipc,time,timer,tickless,tickstat,task,syscall,waitreg,port`，12 文件） | — | 调度、同步、IPC、时间/定时器、tickless、tick 负载统计、TCB、syscall 分发、等待对象登记、端口函数指针契约 | Kernel |
| `src/arch/armv7m/`（`mod,fault,mpu,nvic,switch,syscall,task`） | — | Cortex-M 端口：启动后初始化、PendSV 切换、MPU、NVIC、SVC/syscall、故障处理器、FPU 上下文 | Arch |
| `src/arch/riscv32/` | — | RISC-V RV32 端口：陷阱/切换/定时器/PMP 等 | Arch |
| `src/hal/mod.rs` | 142 | HAL 门面：重导出 `embedded-hal` trait、统一错误 `HalError`、泛型辅助 `spi_transfer_and_flush` | **HAL 接口** |
| `src/hal/serial.rs` / `dma.rs` / `irq.rs` | 80 / 13 / 22 | 自研最小 trait（`embedded-hal` 1.0 无 serial/DMA/IRQ）：`serial::{Read,Write,…}`、`dma::MemCopy`、`irq::Controller` | **HAL 接口** |
| `src/hal/spi.rs` | 157 | `CsSpiDevice<B,CS,D>`：`SpiBus<u8>` + `OutputPin` 片选 + `DelayNs` → `SpiDevice<u8>` 组合层（含 `CsStats`） | **HAL 接口（通用组合）** |
| `src/hal/stm32f4.rs` | 412 | **HAL Adapter**：`GpioPin`/`Spi`/`SpiDeviceCs`+`spi_device`/`I2c`/`Serial`/`DwtDelay`/`DmaMem2Mem`/`Nvic` 实现上面的 trait（包装 `platform::stm32f4::*` 与 `arch::armv7m::nvic`）；仅 `arch-armv7m` + F405/F407 编译 | HAL Adapter（芯片相关） |
| `src/hal/mock.rs` | 419 | **HAL Mock**：`MockPin`（带 `history()`）、`MockSpiBus`（回环+故障注入）、`MockI2c`（假从机 0x50）、`MockUart`、`MockDelay`、`MockDma`、`MockIrq`；平台无关、无寄存器 | HAL Mock（模拟） |
| `src/platform/mod.rs` | 242 | 平台单选与互斥检查；`Port`/`Pin`/`PinMap` 抽象；`resolve`；`ConsoleBackend`；`core_clock_hz/cycles/ARCH_DESCRIPTION/host_nanoseconds` 门面；`pub mod gpio` | Platform 门面 + 抽象 |
| `src/platform/gpio.rs` | 215 | 建立在 `PinMap` 上的通用 GPIO 驱动（`init_output/init_input/write/toggle/read/read_output/init_alt/alt_config/pull_config`） | Platform 通用驱动（却放在 platform 名下） |
| `src/platform/stm32f4.rs` | 183 | **芯片平台**：F405/F407 共享；`resolve` 映射（GPIOA…I）、`init()`（装内核钩子→时钟→tick→MPU/FPU→优先级→DWT→SysTick）、`FLASH_MPU_BASE/BYTES`、`CONSOLE=Rtt`、`core_clock_hz/cycles` | Platform（MCU） |
| `src/platform/stm32f4/{clock,uart,spi,i2c,dma,iwdg}.rs` | 334/273/271/397/305/243 | H1–H11 寄存器驱动：时钟树+超时回退、USART 轮询、SPI 主机、I2C 主机、DMA 流、IWDG+复位原因 | Platform（MCU） |
| `src/platform/stm32h743.rs` | — | H743 独立平台（HSI 64 MHz、GPIOA…K、RTT、无 HAL 实现） | Platform（MCU） |
| `src/platform/stm32f405.rs` / `stm32f407.rs` | 薄包装 | `pub use … ::stm32f4::*` 风格的 feature 别名 | Platform（MCU 选择） |
| `src/platform/qemu_mps2_an386.rs` / `qemu_virt_riscv32.rs` | — | QEMU 仿真平台（半主机控制台 / 16550 UART、无 GPIO、定时器） | Platform（仿真） |
| `src/rtt.rs` | 136 | SEGGER RTT 上行缓冲（协议实现，独立于平台；`#[cfg(platform-stm32*)]` 才编译） | 平台支撑/传输 |
| `src/console.rs` | 230 | 控制台分发（按 `platform::CONSOLE` 选半主机/RTT/UART）、`kprintln!` 后端 `_print`、`halt()` | 运行时支撑 |
| `src/runtime.rs` | 180 | `boot()`：横幅→`platform::current::init()`→M2 计时自检→按 `app > selftest > realtime > demo` 选模式；`spawn`、`idle_entry`、`start_scheduler` | Runtime |
| `src/tasks.rs` | 850 | FreeRTOS 风格任务 API 门面（`task_create`/`delay_ms`/`start_scheduler`/`task_terminate`/通知/定时器/统计…），底层调用 `kernel::*`（少量 `arch`/`platform` 查询） | Runtime / 公共 API |
| `src/selftest.rs` | 4,055 | 系统自测套件（全部断言；实机断言直接调用 `platform::stm32f4::*` 与 `hal::stm32f4`）；`start()` | 系统测试（不是独立 crate） |
| `src/demo.rs`、`src/realtime.rs`、`src/negative.rs` | 275/282/457 | 演示固件、实时性探针、负向测试固件 | 系统测试/示例 |
| `src/text/` | — | 中英文案（`lang-zh`/`lang-en`） | 公共 |
| `src/bin/arm.rs`、`src/bin/riscv.rs` | 23/132 | 固件入口：`#[cortex_m_rt::entry] fn main() -> ! { runtime::boot() }`；RISC-V 自有 `_start`/陷阱向量后调 `kestrel::runtime::boot()` | 入口 |
| `user/mod.rs`、`user/my_led.rs`（默认）、`user/example.rs`（未挂载） | 46/190/73 | 应用入口 `application::main()` + LED/按键任务 `my_led`；引脚 PB12/PB13/PD8 写死在 `my_led.rs`；`example.rs` 未 `mod` 引用 | **Application（散落）** |
| `link/*/memory.x`、`link-riscv32.x`、`build.rs`、`.cargo/config.toml` | — | 链接与目标配置 | 构建 |
| `run.sh`、`scripts/hw.sh`、`scripts/status.sh` | — | QEMU/实机运行与证据记录；`run.sh --check` 做纯度检查（kernel 无架构/平台符号；HAL 分层：`src/kernel`、`src/arch` 不得引用 `hal::`/`embedded_hal`，`src/hal` 门面与 mock 不得出现寄存器/架构符号） | 工具 |
| `docs/`、`STATUS.md`、`handover`、`CHANGELOG.md` | 约 8,100 行文档 | SSOT 与证据链 | 文档 |

## 3. 代码级依赖（`grep` 统计 `crate::`，忽略注释）

```text
src/kernel   -> kernel, text, crate::fail_fast                 （不含 arch/platform/hal：机械检查保证）
src/arch     -> arch, kernel(21), console, text, kprintln!     （无 crate::platform 代码引用，仅文档提到）
src/platform -> arch(10), kernel(8: kernel::port 4 + kernel::time 4), platform, text
src/hal      -> platform(5), arch(1: armv7m::nvic)             （只有 stm32f4 适配器与 DwtDelay 用）
src/tasks.rs -> kernel(21), arch(4), platform(2), runtime(3)
src/runtime  -> platform(5), arch(1), kernel(4), application/demo/realtime/selftest, text
user/        -> tasks, kernel, hal, platform(gpio::Pull), console, kprintln!
```

要点与问题：
1. **内核零依赖 HAL/ARCH**：`kernel/` 只引用自身与 `text`/`fail_fast`，`run.sh --check` 机械保证。架构层不引用平台代码。
2. **arch/platform 双向参考**：`arch/armv7m` 的启动与钩子使用 `kernel::port`/`kernel::time`/`kernel::tickless`；`platform` 调用 `arch::armv7m::{cpu,mpu,nvic,…}` 并写 `kernel::port`/`time`。这是现有设计的"端口-平台协作"，本次不动。
3. **HAL Adapter 放在 `src/hal/stm32f4.rs`**（芯片相关代码在 HAL 目录内）——职责上它属于"Platform 对 HAL 的适配"；本次按文档定位为 HAL Adapter，未来可物理移到 `platforms/stm32f4/hal/` 而保持 `kestrel::hal::stm32f4` 路径兼容（`pub use` 原地转发）。
4. **Board 事实散落**：LED1=PB12 / LED2=PB13 / BUTTON=PD8 写死在 `user/my_led.rs`；SPI1/I2C1/USART1 引脚写死在 `src/selftest.rs`（`check_gpio_nvic`、`check_spi`、`check_i2c`、`check_uart`、`check_hal_stm32f4`）与各驱动 `pins_available()` 文档；CHIP 选择靠 feature。**没有 Board 层**。
5. **`src/platform/gpio.rs` 是通用驱动（只依赖 `PinMap`），却放在 platform 名下**；旧 API（`gpio::init_output/toggle` 等）被用户应用与自测广泛使用，本次保留并标记为"旧 API"，新应用走 Board + HAL `GpioPin`。
6. **`src/drivers/` 不存在**：没有芯片无关器件驱动层；`user/my_led.rs` 在 `hal` 关闭的构建（RISC-V `--app`）退回 `platform::gpio` 直接调用（即 Application 直接依赖 Platform 旧 API）。
7. **无统一初始化入口**：`runtime::boot()` 只做 `platform::current::init()`（芯片级）；板级/设备级初始化由应用自己在新任务里做（`my_led.rs` 每个任务里 `GpioPin::output(...)`）。Board 层缺位，`kestrel::init()` 体验不存在。
8. **模式与 feature 强耦合**：`app > selftest > realtime > demo` 的 `#[cfg]` 优先级写在 `runtime::boot()`；`selftest.rs` 4,055 行混合了内核断言、平台 H1–H11 断言、HAL 断言，实机断言直接依赖 `platform::stm32f4`/`hal::stm32f4`。

## 4. Feature / cfg 全表（`Cargo.toml` + 代码实际）

| feature | 含义 / 隐含 | 代码 cfg 落点（代表） |
| --- | --- | --- |
| `arch-armv7m` | Cortex-M 端口；启用 `cortex-m`/`cortex-m-rt` | `src/bin/arm.rs`、`arch::armv7m`、ARM 专属断言 |
| `arch-riscv32` | RISC-V 端口（无第三方依赖） | `src/bin/riscv.rs`、`arch::riscv32` |
| `platform-qemu-mps2-an386`（默认） | QEMU ARM 平台（隐含 `arch-armv7m`） | `platform::qemu_mps2_an386 as current` |
| `platform-qemu-virt-riscv32` | QEMU RISC-V 平台 | `platform::qemu_virt_riscv32 as current` |
| `platform-stm32h743` | H743 独立平台 | `platform::stm32h743 as current`、`rtt` |
| `platform-stm32f407` / `platform-stm32f405` | F4 家族平台（共享 `stm32f4.rs`） | `platform::stm32f4`、`rtt`、`hal::stm32f4`、F4 实机断言 |
| `hal`（默认） | 编译 `src/hal/`（门面+适配器+mock）与 HAL 断言 | `#[cfg(feature="hal")] pub mod hal`；`hal::stm32f4` 另需 `arch-armv7m` + F405/F407；`check_hal_mock` 任何启用 `hal` 的平台；`check_hal_stm32f4` 仅 F4 |
| `selftest` / `app` / `realtime` / `negative` | 运行模式（`app` 与 `selftest` 互斥 compile_error；`negative` 配合 `neg-*`） | `runtime::boot()` 分发；`user/` 仅在 `app` 下挂载 |
| `neg-recursive` / `neg-unlock-not-owner` / `neg-mpu-guard` / `neg-unpriv` / `neg-stack-overflow` / `neg-usage-fault` | 负向用例选择（隐含 `negative`） | `src/negative.rs` |
| `spi-loopback-wired` / `uart-loopback-wired` | 外部跳线后追加环回断言 | `selftest.rs` 中 `m7.spi_loopback` / `m7.uart_loopback` |
| `lang-zh` / `lang-en` | 文案语言 | `src/text/` |

平台互斥：`src/platform/mod.rs` 顶部用一串 `compile_error!` 拒绝同时打开两个平台 feature。`arch-*` 未做同样的 compile_error（由 bin 的 `required-features` 与 `cfg` 约束）。**没有任何 Board feature**（本次新增）。

## 5. 各架构编译入口与链接脚本关系

| 目标 | 入口 | 启动/运行时 | 链接 | 备注 |
| --- | --- | --- | --- | --- |
| `thumbv7em-none-eabihf`（ARM QEMU / STM32F4/F407/H743） | `src/bin/arm.rs` `#[cortex_m_rt::entry] fn main()` → `kestrel::runtime::boot()`（或 `negative::start()`） | `cortex-m-rt` 复位序列 + `cortex_m::Peripherals::take()`（仅在 `platform::init`） | `-Tlink.x`（cortex-m-rt），`INCLUDE memory.x`；`build.rs` 选 `link/<platform>/memory.x` 复制到 `OUT_DIR` | F405/F407/H743 需要 `--no-default-features --features platform-…`；`--crate-type bin` 只有一个 ELF `target/thumbv7em-none-eabihf/<profile>/KestrelOS` |
| `riscv32imac-unknown-none-elf`（QEMU virt） | `src/bin/riscv.rs` 自有 `_start`/陷阱向量 → `kestrel::runtime::boot()` | 项目自带启动代码（无第三方运行时） | `rust-lld -Tlink-riscv32.x` | `--arch riscv` 时 `run.sh` 用 `--no-default-features` 显式拼 features；`hal` 不启用 |

## 6. 哪些代码仍然与具体芯片强耦合（清单）

- `src/platform/stm32f4*.rs`、`src/platform/stm32f4/*.rs`：寄存器地址/位定义（预期内）。
- `src/platform/stm32h743.rs`、`src/platform/qemu_*.rs`：平台事实（预期内）。
- `src/hal/stm32f4.rs`：引用 `platform::stm32f4::{spi,i2c,uart,dma}`、`platform::gpio`、`arch::armv7m::nvic`、`platform::{cycles,core_clock_hz}`（**HAL Adapter 的芯片耦合**，本次保留在 `hal::stm32f4` 模块路径下，文档明确其身份）。
- `src/rtt.rs`（SEGGER RTT 协议，独立模块；被 F4/H7 平台选用）。
- `src/selftest.rs`：大量实机断言直接引用 `platform::stm32f4` 寄存器驱动与固定引脚（`PA5/6/7`、`PB6/7`、`PA9/10`、`PA4`、`PB0/1`、`PA13/14` 等）——是"系统测试"，不是可移植应用；本次不改写其断言，只确保仍通过。
- `user/my_led.rs`：硬编码 PB12/PB13/PD8，并在无 `hal` 时直接调 `platform::gpio`（**本次重构对象**）。

## 7. 目标架构与本次实际落点

```text
Application   applications/examples/my_led/(mod.rs)         ← 由 user/my_led.rs 迁移（本 crate 内模块）
     │ 使用
Board         boards/kestrel_f405/{mod,pins,peripherals,config}.rs   ← 新增（另有 boards/qemu-arm-mock 供 QEMU 应用构建）
     │ 提供资源（Pin 标号 / 外设实例描述）
Drivers       drivers/official/jedec_id.rs + drivers/mod.rs         ← 新增（只依赖 hal::* trait 的示例器件驱动）
     │ 只能经 HAL trait
HAL           src/hal/{mod,serial,dma,irq,spi}.rs  （接口/组合层，平台无关）
              src/hal/stm32f4.rs （Adapter：Platform → HAL trait，芯片相关）
              src/hal/mock.rs    （Mock：模拟，非硬件）
     │ 调用
Platform      src/platform/{mod,gpio}.rs、stm32f4.rs + stm32f4/{clock,uart,spi,i2c,dma,iwdg}.rs、stm32h743.rs、qemu_*.rs
     │
Hardware      STM32F405（当前实机）/ STM32F407、H743（未接回）/ QEMU 模型

独立：Kernel = src/kernel/；Arch = src/arch/；Runtime = src/runtime.rs + tasks.rs + console.rs + text/；入口 = src/bin/
```

**本次不拆 Cargo Workspace**（原因见 §9），采用"单 crate 内模块边界 + 顶层目录可迁移布局"：`boards/`、`applications/`、`drivers/` 是真实源码目录，由 `src/lib.rs` 以 `#[path]` 挂入；`src/hal`、`src/platform`、`src/kernel`、`src/arch` 保持现路径以免破坏所有平台 cfg、链接脚本与实机证据的 commit 对应关系。

## 8. 目标目录 ↔ 旧文件迁移对照表

| 旧位置 | 新位置 | M1 处理 | 说明 |
| --- | --- | --- | --- |
| `user/mod.rs` | `applications/mod.rs` | **迁移**（旧路径删除；`user/README.md` 留迁移说明） | 应用入口；`#[path = "../applications/mod.rs"] pub mod application;` |
| `user/my_led.rs` | `applications/examples/my_led.rs` | **迁移 + 改为从 Board 取资源** | PB12/PB13/PD8 移入 Board `pins.rs`；任务名 `blinker1`/`blinker2`/`button_watch`、栈 512、优先级 3、按键消抖 200 ms/轮询 10 ms、打印文案均不变 |
| `user/example.rs` | `applications/examples/example.rs` | 迁移（仍未挂载，保持"可选示例"） | 不删除 |
| （无） | `boards/kestrel_f405/{mod,pins,peripherals,config}.rs` | **新增** | F405 板级资源：LED1/LED2/BUTTON、USART1/SPI1/I2C1 实例与引脚、板载能力声明；不写寄存器 |
| （无） | `boards/qemu-arm-mock/{mod,pins,peripherals,config}.rs` | **新增** | QEMU ARM 应用构建用 mock 板（**明确标注模拟**：无真实 GPIO，仅让同一份应用代码在 QEMU 可编译运行） |
| （无） | `drivers/mod.rs`、`drivers/official/jedec_id.rs` | **新增** | 只依赖 `hal::{SpiDevice, OutputPin}` 的 JEDEC ID 读取示例驱动（mock 可测；无实机器件 → 实机 `NOT VERIFIED`） |
| `src/hal/*` | 不变 | 保持 | 接口/组合层/mock/适配器职责在文档中明确；未来物理移动见 §9 |
| `src/platform/*` | 不变 | 保持 | `platform/stm32f4/*` 已是 MCU 实现；未强行改目录 |
| `src/kernel/*`、`src/arch/*`、`src/bin/*`、`src/runtime.rs`、`src/tasks.rs`、`src/console.rs`、`src/rtt.rs`、`src/text/*`、`src/selftest.rs` 等 | 不变 | 保持（仅 `lib.rs`/`runtime.rs`/`scripts/hw.sh`/`run.sh`/`Cargo.toml` 做必要接线） | 不改内核调度与任务切换设计 |
| `docs/architecture.md` 等 | 更新 + 新增 `docs/architecture/*` | 更新/新增 | 见 [README 索引](../../README.md) |

## 9. 未来 Workspace 迁移方案（W1–W4）

为什么不这次拆：（1）`cortex-m-rt` 的 `#[entry]`、`link.x`/`memory.x` 与 `-Tlink-riscv32.x` 目前由根包 `build.rs` + `.cargo/config.toml` 提供，拆 crate 后链接脚本/入口归属需要重新设计；（2）`src/hal/stm32f4.rs` 同时依赖 `platform::stm32f4` 与 `arch::armv7m::nvic`，拆分必须同步调整可见性（`pub(crate)`→`pub`）与 feature 统一由谁定义；（3）`selftest.rs`（4,055 行）同时引用 kernel/arch/platform/hal 的 `crate::` 路径，迁移量最大；（4）实机验证链（`hw.sh --chip f405 --selftest/--app`、`results.jsonl` 的 commit 绑定）需保持每一步都能跑。按用户规范"遇到无法安全迁移的模块允许保留旧实现并报告"。

| 阶段 | 内容 | 退出条件 |
| --- | --- | --- |
| W1 | 新建 workspace：`crates/kestrel-kernel`（kernel+text+port）、`crates/kestrel-arch`（armv7m+riscv32，内含 `cortex-m` 依赖）、`crates/kestrel-runtime`（runtime+tasks+console+font）；根包退化为 `kestrel` 门面 crate re-export | `cargo check` ARM QEMU + RISC-V 通过，无循环依赖（kernel 不依赖 arch/hal） |
| W2 | `crates/kestrel-hal`（现 `src/hal` 的接口/组合层 + `embedded-hal` 依赖；mock 放 `kestrel-hal-mock` 或 feature）；`platforms/stm32f4` crate（含现 `platform/stm32f4*` 与 `hal::stm32f4` Redis 适配器，作为 `impl kestrel_hal::…`）；`platforms/stm32h7`、`platforms/qemu` 各自 crate | `hal::stm32f4` 路径通过 `pub use platforms_stm32f4::hal as …` 保持兼容；F405 实机复验 |
| W3 | `boards/kestrel-f405` crate（依赖 `platforms-stm32f4` 只取资源类型，不取寄存器）、`drivers/official` crate（只依赖 `kestrel-hal`）、`applications/examples` 独立 bin crate；工作区 feature 由顶层 `resolver = "3"` 统一切换 | 独立应用工程 `my-kestrel-app` 以 path/git 依赖 `kestrel-runtime`+`platforms-stm32f4`+`boards-kestrel-f405` 编译出 F405 固件 |
| W4 | 拆分 `selftest.rs`：内核断言随 kernel crate 单测（host/QEMU），平台/ HAL 断言移入各平台 crate 的集成测试或 `applications/tests` | 新旧断言逐条对应；`docs/testing.md` 更新 |

## 10. 本次 M1 的实际范围（与不做的部分）

**做**：备份与记录；本调查文档；Board 层（F405 真板 + QEMU mock 板）；Application 迁移（`applications/` + 用 Board 资源）；`drivers/` 最小切片；`runtime` 增加板级初始化阶段（不改内核/架构）；feature 与脚本接线；全部新增/更新文档；测试（fmt/编译/QEMU 双 ISA/实机 F405 selftest + LED 应用）。

**不做 / 留给后续（如实报告）**：Cargo Workspace 拆分（见 §9，M1 保留单 crate）；H743 Board（缺可靠的 H743 板级引脚事实与 HAL 实现，不虚构）；`kestrel::init() -> Result<Board, Error>` 完整统一初始化 API（先以 `runtime::boot()` 内增加 `platform::init → board::init → application::run(board)` 的最小阶段化形式落地，错误仍按现有 `fail_fast`/返回 `bool` 约定）；`src/platform/gpio.rs` 的物理搬迁（旧 API 保留兼容）；`selftest.rs` 拆分；中断驱动 I/O、外设 DMA 等 HAL 功能缺口（见 [HAL 差距清单](../hal-landscape-chibios-freertos.md)）。
