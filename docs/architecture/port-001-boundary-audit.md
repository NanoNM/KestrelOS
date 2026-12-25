# HAL / Board / Platform 职责边界审查（ARCH-PORT-001）

> 日期：2026-12-25 ｜ 基线：`23e688e` ｜ 方法：`src/`/`boards/`/`drivers/`/`applications/` 逐文件核对
> + `run.sh` 纯度检查输出（本次 `./run.sh --check` 全部 OK）+ 手工 `grep` 交叉验证。
> 本文只判定边界与越界，不提实施；实施方案与优先级见 `port-001-issue-priority.md`。

## 1. 规则基线（当前仓库已强制执行的）

`run.sh` 的分层纯度检查（本次运行全部通过）：

```
OK: kernel 无架构/平台依赖
OK: arch/kernel 不依赖 HAL；HAL 门面与 mock 无寄存器/架构依赖；platform 不依赖 HAL/Board
OK: drivers 只依赖 HAL；boards 无寄存器访问；applications 不碰平台寄存器/裸引脚且不自行获取 Board
OK: drivers 在 RISC-V + hal 目标上编译通过（不依赖 STM32/ARM 专属 API）
```

具体禁项（`run.sh` 实现）：

| 目录 | 禁止出现 |
| --- | --- |
| `src/drivers/`（本仓库为 `drivers/`） | `platform::`、`stm32`、`qemu`、`0x400`、`0xE000`、`volatile`、`cortex_m`、`crate::board`/`board::` |
| `boards/` | `crate::drivers`/`drivers::`（以及寄存器访问/`volatile`） |
| `applications/` | `platform::stm32`、`read_volatile`、`write_volatile`、`Pin::new`、`Board::claim`、`Board::take`、`hal::stm32f4`、`hal::mock`、`board::pins`、`BOARD_PERIPHERALS` |
| `src/hal/*.rs`（适配器除外） | 寄存器/架构符号；HAL → Board 依赖 |
| `src/kernel/`、`src/arch/` | `hal::`、`embedded_hal`、具体芯片符号 |

**这套规则本身的评价**：覆盖了"寄存器泄漏""反向依赖""应用自行取板"三类主要越界，且是**机械可验证**的；
不足是它只查字符串，不查**语义泄漏**（例如 Board 依赖 `platform::stm32f4::i2c::Instance` 是合法字符串，
但把 Board 钉死在 F4 family 上——见 §3.3 P-10）。

## 2. 各层实际职责（源码核对结果）

### 2. presumed 职责 vs 实际

| 层 | 文档/注释声称的职责 | 实际代码（文件:行） | 偏差 |
| --- | --- | --- | --- |
| Platform | "具体平台的事实：频率/重装值/中断优先级/控制台后端/引脚映射/外设寄存器实现"（`src/platform/mod.rs:1-28`） | 除上述外，F4 平台还**拥有**时钟树常量（`clock.rs:25-40`）、`TARGET_TICK_HZ`（`stm32f4.rs:66`）、`ConsoleBackend` 常量（`stm32f4.rs:69`）与通用 GPIO 原语（`gpio.rs`） | 无越界；但**板级事实被平台持有**（P-01） |
| HAL | "门面 + 适配器 + 所有权"（`src/hal/mod.rs:1-40`） | 门面 trait + `HalError` + 锁/槽/回收/占用位图 + `hal::stm32f4`（2396 行）+ `hal::mock` | 无越界；但 `hal::config` 再导出 `platform::config`（`hal/mod.rs:84`）把 family 类型带进 HAL 公共面（P-07） |
| Board | "只描述板级硬件 + 资源组织，不写寄存器、不实现协议"（`boards/kestrel_f405/mod.rs:1-6`） | 引脚常量、`BOARD_PERIPHERALS`、`DEVICES`、`Board::claim/split`、5 个 `!Copy` 资源包装（`into_*`） | 无寄存器/协议越界 ✅；但**直接依赖 family 类型**（`hal::stm32f4::{...}`、`platform::stm32f4::{i2c,spi,uart}::Instance`）→ 板与 MCU family 绑定（P-10） |
| Driver | "只依赖 HAL trait、协议/寄存器/校准/补偿"（`drivers/official/dps310/mod.rs:1-30`） | 只 `use crate::hal::{DelayNs, I2cOperation, I2cTarget}` + `drivers::device`（`dps310/mod.rs:60-61`） | **零越界**（纯度检查 + 手工 grep 双确认） |
| Application | "取 Board 资源、建任务、处理业务"（`applications/mod.rs:1-21`） | `main(board)` + `split()` + `DeviceSlot` + 启动 `baro_logger`；示例只依赖 `board::{HalI2cBus, HAL_DELAY}` 与 HAL/Driver | 无寄存器越界 ✅；但入口用 `#[cfg(feature = "board-kestrel-f405")]` 分支（`applications/mod.rs:162-206`）→ 换板要改入口（P-15） |

### 2.2 依赖方向实测（谁引用谁）

| 依赖 | 实测 | 是否允许 |
| --- | --- | --- |
| kernel → arch | 仅经 `crate::arch::current` 端口契约（`src/runtime.rs:17`、`src/kernel/port.rs`） | ✅ |
| arch/kernel → hal | 无（纯度检查） | ✅ |
| platform → hal | 无（纯度检查；`src/platform/config.rs` 属 platform 自有类型） | ✅ |
| hal → platform | `hal/mod.rs:84` `pub use crate::platform::config`；`hal/stm32f4.rs` 用 `platform::*` | ✅（方向正确：hal → platform） |
| hal → Board | 无（纯度检查） | ✅ |
| Board → hal | `boards/kestrel_f405/mod.rs:58-59` `use crate::hal::stm32f4::{...}`、`use crate::hal::HalError` | ✅（方向正确） |
| Board → platform | `mod.rs:60-62` `use crate::platform::{Pin, config::{...}, gpio::Pull}`；`peripherals.rs:14`、`devices.rs:33` 用 `platform::stm32f4::{i2c,spi,uart}` 的 `Instance` | ✅ 方向；❌ **粒度**（引用具体 family 模块 = 绑定 MCU） |
| Board → drivers | 无（`DeviceSpec.driver` 是字符串，`mod.rs:179-186` 说明） | ✅ |
| Application → Board/HAL/Driver | `applications/examples/baro_logger.rs:30-34` | ✅ |
| Application → platform | 仅 `crate::board::*`/`hal::*`（纯度检查禁止 `platform::stm32`） | ✅ |
| Driver → board/platform/kernel | 无 | ✅ |

## 3. 越界与耦合清单（编号与 `port-001-issue-priority.md` 一致）

| 编号 | 位置（文件:行） | 类型/函数 | 当前行为 | 问题 | 影响 | 建议（不在本阶段实施） | 改造风险 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P-01 | `boards/kestrel_f405/config.rs:14-24` / `src/platform/stm32f4/clock.rs:25-40` / `src/platform/stm32f4.rs:66` | `BoardConfig{tick_hz,hse_hz,console_rtt,...}` vs `HSE_HZ`/`SYSCLK_PLL_HZ`/`TARGET_TICK_HZ` | Board 声明 `hse_hz=8_000_000`、`tick_hz=1_000`，但**无任何代码读取**（grep 仅命中定义）；实际生效的是 platform 常量 | 板级时钟事实"写在 Board 里但不生效"，读者误以为改 Board 就能改时钟 | 换晶振/主频必须改 platform；两块板无法共用同一 platform 而不同时钟 | Board 增加 `ClockConfig`（HSE 频率/PLL 参数/目标 SYSCLK/节拍），`platform::stm32f4::clock::init(profile)` 以参数接收并按需回退；`TARGET_TICK_HZ` 改为由 Board 提供 | 中：改 platform 时钟 API + 所有平台初始化调用；需 F405 实机回归（等下载器） |
| P-02 | `src/lib.rs`、`src/platform/mod.rs`、`src/hal/mod.rs`、`src/console.rs`、`src/rtt.rs`、`src/platform/config.rs`、`src/selftest.rs`、`scripts/hw.sh`、`Cargo.toml`、`build.rs`、`applications/mod.rs`、`boards/*/mod.rs`、`src/iwdg_test.rs`（13 文件） | `#[cfg(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))]` 等 | 同一"family 判定"在各文件重复书写（`platform-stm32f405` 71 处、`platform-stm32f407` 57 处、`platform-stm32h743` 24 处） | 新增同族型号要逐处改 cfg；易漏（漏一处 → 编译错误或断言缺失） | 同族移植成本与出错率 | Phase 2 引入"family 门 + chip 子 feature"（例如 `platform-stm32f4` 家族 + `chip-f405/f407`），并把 platform 断言移入 `src/selftest/platform/` | 中：大量 cfg 改写；编译矩阵必须全过（本次已建立矩阵） |
| P-03 | `src/platform/stm32h743.rs`（157 行） | H743 平台 | 只有 `init`/`resolve`/常量；无 clock/RCC/UART/I2C/SPI/DMA/Timer/EXTI/IWDG 模块 | H743 只有"能跑内核+GPIO 映射"，外设不可用 | 不同系列 MCU 需 ~3.5k 行 platform | 按 `port-001-platform-diff-f4-h743.md` §4 清单实现；先 HSI，再 HSE/PLL/Cache | 高（新硬件、无板可测） |
| P-04 | `src/hal/mod.rs:85-89` | `pub mod stm32f4` 门控 | 只有 f405/f407 编译 HAL 适配器；H743 上 `hal` 编译通过但没有任何真实句柄实现 | H743 应用无法用 GPIO/I2C/UART/SPI/DMA/Timer | 同上 | 新增 `hal::stm32h7`（同形句柄，实现 `embedded-hal` trait + `HalError`），或把适配器改名 `hal::stm32` 按 family 分支 | 高 |
| P-05 | `scripts/hw.sh:102-105`、`src/lib.rs:55-74` | H743 Board | H743 无 Board；`--app` 被显式拒绝 | H743 无法跑应用/驱动 | 需先有 Board | 不虚构 Board；等硬件与 platform 就绪后新建 `boards/kestrel_h743` | — |
| P-07 | `src/platform/config.rs:155-161`、`src/hal/mod.rs:84` | `SpiConfig`/`DmaConfig` 别名 + `hal::config` | `SpiConfig = platform::stm32f4::spi::Config`、`DmaConfig = ...dma::Config`，且 `cfg` 限定 f405/f407 | HAL 的"统一配置入口"在 H743 上**根本不存在**类型；且 SPI 配置是 family 私有字段 | HAL 跨 MCU 不一致；应用改配置要碰 family 类型 | 在 `platform::config` 定义 MCU 无关的 `SpiConfig{clock_hz,cpol,cpha,bit_order,data_bits}` 与 `DmaConfig{dir,width,circular,...}`，由 family 驱动换算成寄存器值 | 中：改 HAL/Board/自测调用点 |
| P-08 | `src/platform/stm32f4/spi.rs:120-177` | `Config::mode0(div_log2)`、`prescaler(div_log2)` | 配置用"分频指数"，实际 SCK = PCLK2 / 2^div | 应用/Board 必须知道 PCLK 才能配频率；跨 MCU 语义不同 | 配置体验差、易错 | S3：以目标频率为输入，platform 计算最近分频并回报 `clock_hz()`（已能读回，`hal/stm32f4.rs:594`） | 中 |
| P-09 | `src/hal/stm32f4.rs:865`/`891`、`1110`/`1138`、`545`（无 `init_with`） | `init` 与 `init_with` 并存 | I2C/UART 各有两套入口（旧参数版与 `cfg` 版），SPI 只有 `cfg` 版 | 新用户不知用哪个；两套语义需同步维护 | API 稳定性/学习成本 | S3：统一 `new(inst, pins, cfg)`；旧入口标 `#[deprecated]` 保留一版 | 低 |
| P-10 | `boards/kestrel_f405/mod.rs:58-63`、`peripherals.rs:14`、`devices.rs:33` | Board 资源描述 | Board 直接引用 `hal::stm32f4::{GpioOutput,GpioInput,I2c,Serial,Spi,DwtDelay}` 与 `platform::stm32f4::{i2c,spi,uart}::Instance` | Board 与 F4 family 强绑定 → H743 必须另写一份 Board；同形样板每板复制 | 新板/新 MCU 的 Board 成本 600 行 | S4：Board 用"逻辑总线名 + HAL 句柄别名"（别名由 Board 从 family 适配器选取），`DeviceLink` 用逻辑总线名而非 `Instance` 枚举；资源包装留在 Board（必要） | 中：改 Board API 与 `BoardResources` 字段 |
| P-11 | `boards/kestrel_f405/mod.rs:236-355` | 5 个资源包装 ~120 行 | 每块板复制同样的 `into_output/into_input/into_bus/into_parts/into_device/into_serial/into_i2c` 样板 | 样板重复，改一处要同步多板 | 新板成本 | 可保留（类型必须具体），或用声明式小宏（不引入新层）；若做，必须保证 `run.sh` 纯度检查仍过 | 低 |
| P-12 | `boards/kestrel_f405/config.rs:22-24`、`boards/qemu_mock/config.rs` | `BoardConfig.has_i2c_devices`、`console_rtt`、`hse_hz`、`tick_hz` | 死字段（`has_i2c_devices` 无任何读取；`console_rtt`/`hse_hz` 只定义） | 与 P-01 同源；另有"能力布尔"与 `DEVICES` 重复语义的历史痕迹（M3-1 已删 `has_usart1` 等，但 `has_i2c_devices` 还在） | 误导 | S1：`BoardConfig` 只保留真正被消费的字段，或把字段接入消费方；`has_i2c_devices` 由 `DEVICES.is_empty()` 表达 | 低 |
| P-13 | `src/hal/block.rs:36`（`SPIN_LIMIT_DEFAULT=2_000_000`）、`hal/stm32f4.rs:1096/1125/1154/1174`、`hal/i2c.rs:161`、`hal/lock.rs:98` | 等待语义 | 三种等待：自旋（`spin_limit`）、内核 `Timeout` 阻塞（`transaction_timeout`/`acquire_timeout`）、驱动 `DelayNs` 轮询（DPS310 `PollPolicy`） | 语义分散、无统一表；跨 MCU 时"超时"含义可能不同 | 驱动/应用错误处理不一致 | 出一张"语义表 + 统一入口"（`WaitMode` 已存在，`hal/block.rs:40-70`）；DPS310 的 `PollPolicy` 文档化 | 低（文档 + 小整理） |
| P-14 | `src/hal/mod.rs:102-117`（`HalError`） | 能力表达 | 不支持 → `Unsupported`/`Config` 返回值；无查询 API | 应用无法"先问再配" | 文档负担 | 可选：`platform::capabilities()` 静态表（不加 trait） | 低 |
| P-15 | `applications/mod.rs:162-206` | 应用入口 | 用 `#[cfg(feature = "board-kestrel-f405")]` + `baro_addr` 查找启动 `baro_logger` | 换板/换器件要改入口 | 新板要改应用 | S4：入口按 `board.devices()` 通用循环启动（driver 名字 → 启动器注册表用函数指针 static，不用 trait object） | 中 |
| P-16 | `scripts/hw.sh:106-121`、`run.sh:95-113`、`src/selftest.rs:2424/2455/4503/6143` | 芯片/板 → feature 映射 | chip→platform feature 与板 feature 硬编码；selftest 按 board feature 门控断言 | 新芯片/新板要改脚本 + 断言门 | 移植摩擦 | 脚本加 `--board`/`--platform`；selftest 用"板存在性探针"而非 feature 门 | 低 |
| P-17 | `src/selftest.rs`（7 585 行，61 个 `check_*`） | 自测套件 | 通用断言与 F4/H743 专属断言同文件，靠 ~50 处 `cfg` 分隔 | 新 MCU 要逐处补 cfg/新断言；文件过大（维护成本） | 移植摩擦 | S2：拆 `src/selftest/`（core / hal_mock / platform_f4 / platform_h7 / board_*） | 中：纯搬移，需回归 |
| P-18 | `src/console.rs:46-70,196-206`、`src/platform/stm32f4.rs:69`/`stm32h743.rs:52` | 控制台后端 | `console.rs` 用 platform feature 判断 RTT；同时平台有 `CONSOLE` 常量 | 双重来源，新增 MCU 要改两处 | 移植摩擦/不一致 | S1：`console.rs` 只读 `platform::CONSOLE`；平台常量保持唯一 | 低 |
| P-19 | 全仓（`#[test]` 0 处） | 单元测试 | 无 host 单元测试；算法/DPS310 补偿由 `m34d.*` 在 QEMU/实机自测里验证 | 纯数学（`calc.rs`）无法在没有 QEMU 的环境快速验证 | 影响开发效率，不影响正确性结论 | 可选：为 `dps310::{calib,calc,config}` 增加 `#[test]`（需要 host 可编译；当前 crate 是 `no_std` 固件库，需 `cfg(test)` 分支或独立 crate——**不列为优先项**） | 中 |
| P-20 | `src/platform/stm32f4.rs:97-132` vs `stm32h743.rs:73-108` | `resolve`/`PinMap` 构造 | 两平台各自写同样的偏移（`+0x00/+0x04/+0x0C/+0x10/+0x14/+0x18`）与 stride | 轻微重复 | 可忽略 | 可共享一个 `gpio_pinmap(base, rcc_en, rcc_en_mask, index, pin)` 构造函数 | 低 |
| P-21 | `scripts/hw.sh:363-377` | `results.jsonl` 记录 | `--log` 未给时仍 `--record`，`log="(临时日志，未保存)"` | 会产生"无日志的通过/失败记录"，破坏证据可追溯性（本次工作区已出现 9 条，见审查报告 §1.4） | 证据完整性 | 无日志时不记录，或强制要求 `--log`（`hw.sh` 已默认带 log 目录时可用） | 低 |

## 4. 边界结论（回答"能否集中描述一块板"）

- **能集中到"事实表"**：`pins.rs`（引脚）+ `peripherals.rs`（实例/默认配置）+ `devices.rs`（器件）
  三张表已经把"这块板有什么"集中，且 `BOARD_PERIPHERALS` 是单一事实源（M3-1）。
- **还不能集中到"一个入口"**：因为 `mod.rs` 的资源包装把"表 → HAL 句柄"的消费逻辑写成了
  板内样板（P-11），并且 `BoardConfig` 的时钟字段没有接入平台（P-01）。
- **不该集中的**：寄存器级细节（Platform 的）、协议细节（Driver 的）。当前没有任何一方越界做这些。

## 5. 建议（不新增抽象层）

1. 保留现有 5 层与 5 个文件结构；只做"事实 → 配置结构 → 平台消费"的贯通（S1）；
2. Board 不再引用 family 具体类型（S4），改由"逻辑总线名 + HAL 别名"，把 family 类型只留在
   `hal::<family>` 与 Board 的一行别名里；
3. 不给 Platform 增加"通用外设框架"；H7 的外设实现照 F4 的模块形状独立写。
