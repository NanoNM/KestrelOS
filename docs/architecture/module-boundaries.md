# 模块边界与依赖方向（Module Boundaries）

> M1 实际代码的边界定义。与 [current-architecture.md](current-architecture.md)（现状调查）配套；
> 目标规范见 [architecture-spec.md](architecture-spec.md)。依赖方向由 `./run.sh --check` 机械检查。

## 1. 允许的依赖（箭头 = "可以引用"）

| 调用方 → 被调用方 | Kernel | Arch | Platform | HAL 接口 | HAL Adapter/Mock | Board | Driver | Runtime | Application |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Kernel | — | ✗（机械查） | ✗ | ✗ | ✗ | ✗ | ✗ | ✗ | ✗ |
| Arch | ✓（`kernel::port/time/tickless`） | — | ✗（仅文档提及） | ✗ | ✗ | ✗ | ✗ | ✗ | ✗ |
| Platform | ✓（`kernel::port/time`） | ✓（`arch::armv7m::*`） | — | ✗ | ✗ | ✗ | ✗ | ✗ | ✗ |
| HAL 接口/组合（`hal/{mod,serial,dma,irq,spi,i2c,lock,pin}.rs`） | ✗ | ✗ | ✗（`lock.rs` 单向包装 `kernel::sync::Mutex` 作总线锁；见 §4） | — | ✗ | ✗ | ✗ | ✗ | ✗ |
| HAL Adapter（`hal::stm32f4`） | ✗ | ✓（`armv7m::nvic`） | ✓（`platform::stm32f4::*`、`platform::{cycles,core_clock_hz}`、`platform::gpio`） | ✓ | — | ✗ | ✗ | ✗ | ✗ |
| HAL Mock（`hal::mock`） | ✗ | ✗ | ✗ | ✓（trait） | — | ✗ | ✗ | ✗ | ✗ |
| Board（`boards/*`） | ✗ | ✗ | 仅**类型/标号**：`platform::{Pin,Port}`、`platform::stm32f4::{spi,i2c,uart}::{Instance,Config}`、`platform::gpio::Pull`（F405） | 经 `hal::stm32f4::{GpioOutput,GpioInput,Spi,I2c,Serial,spi_device}` / `hal::mock::MockPin` | ✓（经 `crate::hal`） | — | ✗ | ✗ | ✗ |
| Driver（`drivers/*`） | ✗ | ✗ | ✗ | ✓（`crate::hal::{SpiDevice, SpiOperation, …}`） | ✗（由调用方传入） | ✗ | — | ✗ | ✗ |
| Runtime（`runtime.rs`） | ✓ | ✓（`TaskStack/switch`） | ✓（`platform::current::init`） | ✗ | ✗ | ✓（`Board::claim`，仅 app；失败即停机） | ✗ | — | ✓（`application::main(board)`，按值传唯一 Board） |
| Application（`applications/*`） | 经 `crate::tasks` / `crate::kernel` | ✗ | ✗ | ✓（`crate::hal::{OutputPin, StatefulOutputPin, InputPin}` 等 trait；`HalError` 值类型） | 经 `Board::split()` 得到的 move-only 资源包装与 `DeviceSlot<T>` | ✗（禁止 `Board::claim/take`、直连 `hal::stm32f4`/`hal::mock`、`board::pins`） | ✓（官方驱动） | ✓（`tasks::*`） | — |

图例：✓ 允许；✗ 禁止。说明：
- Kernel → Arch 的 ✗ 是机械检查（`src/kernel/` 不得出现 `cortex_m|SYST|…` 等）；Arch → Kernel 的 ✓ 是现有端口实现（`kernel::port` 钩子、`time`、`tickless`），本次未动。
- Platform 的 `platform::gpio.rs` 是"通用 GPIO 驱动（作用在 `PinMap` 上）"，仍留在 `src/platform/` 名下（旧 API）；新代码走 HAL `GpioPin` → `gpio::*`。物理搬迁列入 W2。
- Board 引用 `platform::stm32f4::{spi,i2c,uart}::Instance` 与 `platform::Pin/Port` 属于"引用资源描述类型"，不执行任何寄存器操作（`run.sh --check` 查 `boards/` 无 volatile/地址常量）；它不访问 `platform::stm32f4::spi::Spi` 等驱动实现。

## 2. 每层公开面（M1）

| 层 | 对外 API（节选） |
| --- | --- |
| Kernel | `kernel::{sched,sync,ipc,time,timer,tickless,tickstat,task,syscall,waitreg,port}`；`tasks::*` 门面（`task_create`、`delay_ms`、`start_scheduler`、`notify_*`、`Timer`、`task_terminate`…） |
| Arch | `arch::{TaskStack,current}`；`armv7m::{cpu,mpu,nvic,switch,syscall,fault,task}`；`riscv32::*` |
| Platform | `platform::{Pin,Port,PinMap,resolve,ConsoleBackend,CONSOLE,core_clock_hz,cycles,ARCH_DESCRIPTION,host_nanoseconds}`；`platform::current::{init,resolve,…}`；`platform::gpio::{Pull,AltDrive,init_output,init_input,init_alt,write,toggle,read,read_output,alt_config,pull_config}`（旧 API，保留）；`platform::stm32f4::{clock,uart,spi,i2c,dma,iwdg}` |
| HAL | `hal::{OutputPin,StatefulOutputPin,InputPin,PinState,DelayNs,SpiBus,SpiDevice,SpiOperation,I2c,SevenBitAddress,I2cOperation,serial::{Read,Write,ErrorType,…},dma::{MemCopy,StreamClaim,CONTROLLER_DMA1,CONTROLLER_DMA2},irq::{Controller,Claim},pin::{PinClaim,PeripheralClaim,PeripheralKind},lock::BusLock,HalError,CsSpiDevice,CsStats,SharedSpiBus,SharedSpiDevice,SharedI2c,i2c::I2cDevice,spi_transfer_and_flush}`；`hal::stm32f4::{GpioOutput,GpioInput,Spi,SpiDeviceCs,spi_device,I2c,Serial,DwtDelay,DmaMem2Mem,IrqLine}`；`hal::mock::*` |
| Board | `board::Board::{claim,name,config,split}`；`board::BoardError::{NotPresent,Unsupported,AlreadyClaimed}`；`board::BoardResources`（`led1/led2/button`、F405 另有 `spi1/usart1/i2c1`）；`board::{LedResource,ButtonResource,Spi1Resource,Usart1Resource,I2c1Resource}`；`board::{HalLedOutput,HalButtonInput}`；`board::BoardConfig`。板级原始引脚/外设描述与 `BOARD_PERIPHERALS` 不再对外公开 |
| Driver | `drivers::official::jedec_id::{read,JedecId}` |
| Runtime | `runtime::{boot,spawn,idle_entry,start_scheduler}`；`console::{_print,_println,halt}`；`text::*` |

## 3. 边界违例的检测方式

1. **静态（CI/本地）**：`./run.sh --check` 的四组 grep（见 [architecture-spec.md](architecture-spec.md) §5）；M1.2 起 HAL 扫描覆盖 `src/hal/*.rs`（仅排除适配器 `stm32f4.rs`）并查 HAL→Board 依赖；`applications/` 另查 `Board::claim|take`、`hal::stm32f4|hal::mock`、`board::pins`、`BOARD_PERIPHERALS`。
2. **编译期**：
   - `src/lib.rs`（M1.1）：两 Board 同选、`board-qemu-mock` + 硬件平台、`app` 无 Board → 三组 `compile_error!`（见 [architecture-spec.md](architecture-spec.md) §7）；
   - `boards/kestrel_f405/mod.rs` 顶部 `compile_error!`：未同时开 `hal`+`arch-armv7m`+F405/F407 时拒绝编译；
   - `boards/qemu_mock/mod.rs`：未开 `hal` 时 `compile_error!`；
   - `src/platform/mod.rs`：平台 feature 互斥 `compile_error!`（原有）；
   - `applications/mod.rs`：`app` 与 `selftest` 互斥 `compile_error!`（原有）。
3. **人工审查**：`drivers/user/` 与未来外部 Driver 不在本仓库 grep 范围，遵循 [driver-design.md](driver-design.md) 的约定。

## 4. 已知边界例外（如实记录）

- `src/tasks.rs` 引用 `crate::platform`（2 处：查询/断言类）与 `crate::arch`（4 处：栈/切换信息）——属于既有任务门面实现，未动。
- `src/runtime.rs` 在 `app` 模式下调用 `crate::board::Board::claim()`（M1.2；全局唯一，失败打印诊断并 `halt`）；非 `app` 模式（selftest/demo/realtime/negative）不引用 Board。
- `src/hal/lock.rs`（HAL 门面）包装内核 `kernel::sync::Mutex` 作共享总线锁：单向依赖（内核/架构不得依赖 HAL，纯度检查保证）；`src/hal/*.rs`（除适配器 `stm32f4.rs`）仍不得出现寄存器/架构符号或 Board 依赖（`run.sh --check` 以 glob 检查）。
- `boards/kestrel_f405/peripherals.rs` 用 `platform::stm32f4::{i2c,spi,uart}::Instance` 选择外设实例——这是"资源描述"，不是寄存器操作；`Instance` 本身只是枚举（无寄存器代码）。
- `hal::stm32f4::DwtDelay` 使用 `platform::cycles()/core_clock_hz()`（跨层读 CPU 周期计数），属 HAL Adapter 对平台事实的读取。
- `selftest.rs` 保留直接引用 `platform::stm32f4::*` 与 `hal::stm32f4` 的实机断言（系统测试，不在分层约束对象内；W4 计划拆分）。
