# MCU 移植标准模板设计（ARCH-PORT-001 · 设计方案，未实施）

> 日期：2026-12-25 ｜ 状态：**设计提案**（等负责人评审）｜ 依据：`port-001-audit-report.md`、
> `port-001-platform-diff-f4-h743.md`、`port-001-boundary-audit.md`
> 原则：**不新增抽象层**；只规定"新增一颗 MCU 时必须写什么、可以照抄什么、必须改哪些接线点"。

## 1. 目标（验收口径）

新增一颗 MCU 后，应满足：

1. `cargo +stable check --no-default-features --features platform-<chip>,hal,selftest` 通过；
2. 新增代码**只在 platform 层与 HAL 适配器层**（+ 可选 Board）；kernel/arch/Driver/Application 不改；
3. 新增 MCU 的 feature 接线只改**一处集中定义**（当前散落 13 文件，见 P-02）；
4. 所有"未验证"能力在平台文档中显式标注，不因"编译通过"宣称可用。

## 2. 目录与文件模板（platform 层）

### 2.1 现状（F4 family 作为事实上的模板）

```text
src/platform/
├── mod.rs                 # Pin/Port/PinMap/resolve 门面、CONSOLE、cycles、host_nanoseconds（共享）
├── gpio.rs                # GPIO 通用原语：按 PinMap 地址操作，**与 MCU 无关**（共享）
├── config.rs              # UartConfig/I2cConfig/TimerConfig（MCU 无关）+ SpiConfig/DmaConfig（现状：family 别名）
├── <family>.rs            # family 核心：init()/resolve()/FLASH_MPU_*/TARGET_TICK_HZ/CONSOLE/ClockInfo 取用
│   └── <family>/          # family 外设实现（每个文件一个外设）
│       ├── clock.rs  rcc.rs  pinmux.rs
│       ├── uart.rs   i2c.rs  spi.rs
│       ├── dma.rs    timer.rs exti.rs  iwdg.rs
├── <chip>.rs              # 单个芯片：rock 常量（Flash/RAM/MPU 区域）+ `pub use` family 模块
└── <emulator>.rs          # QEMU 平台（可选）
```

F4 的实际布局：`stm32f4.rs`（family 核心 119 行）+ `stm32f4/{10 个外设模块}`（3 411 行）+
`stm32f405.rs` / `stm32f407.rs`（各 3 行的薄壳，`pub use stm32f4::*` + 芯片常量差异）。

### 2.2 建议的模板（同族复用、异族独立）

| 层 | 文件 | 是否必须新建 | 内容 |
| --- | --- | --- | --- |
| family 核心 | `src/platform/<family>.rs` | 异族必须；同族复用 | `init()`（**顺序固定**：钩子→`install_in_isr`→时钟→`set_ticks_per_second`→FPU/MPU→中断优先级→DWT→SysTick）、`resolve()`、`FLASH_MPU_BASE/BYTES`、`TARGET_TICK_HZ`、`CONSOLE`、`cycles()`、`core_clock_hz()`、`ARCH_DESCRIPTION`、`host_nanoseconds()` |
| 外设实现 | `src/platform/<family>/{clock,rcc,pinmux,uart,i2c,spi,dma,timer,exti,iwdg}.rs` | 每个实际支持的外设一个文件；**不支持的不要建空文件** | 只做寄存器（基址/位域/等待/超时/回退），不做策略；错误类型用 family 自己的 `enum` |
| 芯片薄壳 | `src/platform/<chip>.rs` | 每个型号一个（≤20 行） | `pub use <family>::*;` + 该型号特有常量（Flash/RAM/MPU 区域/可选的外设实例差异） |
| 门面 | `src/platform/mod.rs` | 修改 | 加 `pub mod <chip>; pub use <chip> as current;` 与互斥矩阵条目 |
| MCU 无关配置 | `src/platform/config.rs` | 修改（S3） | `UartConfig`/`I2cConfig`/`SpiConfig`/`DmaConfig`/`TimerConfig` 全部 MCU 无关 |
| HAL 适配器 | `src/hal/<family>.rs` | 异族必须；同族复用 | 句柄集合：`GpioOutput/GpioInput/Spi/I2c/Serial/DwtDelay/DmaMem2Mem/IrqLine/ExtiInput/HardwareTimer/<Family>Clock`；每个句柄实现对应 `embedded-hal` trait + `HalError`；所有权/回收/`close()` 与 F4 一致 |
| Board | `boards/<board>/` | 每块板 | 见 `port-001-board-config-design.md` |
| 链接 | `link/<chip>/memory.x` + `build.rs` 一行 | 必须 | Flash/RAM/CCM 布局 |
| 脚本 | `scripts/hw.sh`（chip→platform feature + probe-rs 芯片名） | 必须 | 见 §4 |
| 自测断言 | `src/selftest/platform/<family>.rs`（S2 后） | 按能力 | 只放该 family 的真实外设断言；通用断言不动 |

**反模式（明确禁止）**：
- 为"目录一致"创建空模块（例如 H743 没有实现 DMA 就不要 `dma.rs` 空文件）；
- 把 F4 的寄存器代码复制粘贴改地址当 H7 实现（P-06：F4 的 `CCR/TRISE`、`div_log2`、`BRR`、
  DMA 流+通道模型在 H7 不适用）；
- 为跨 family 复用而在 platform 里引入 trait 抽象（platform 内部只需函数/结构体）；
- 在 Board 里写任何寄存器操作或协议序列。

## 3. 初始化流程模板（必须同序）

```text
runtime::boot()
  ├─ 横幅（platform::ARCH_DESCRIPTION）
  ├─ platform::current::init()
  │    1. Peripherals::take()（ARM）
  │    2. kernel::port::install(request_switch, irq_save, irq_restore)
  │    3. kernel::port::install_in_isr(in_isr)          ← 漏装是真实缺陷（H743 历史）
  │    4. 时钟树（有界等待；失败回退内部 RC 并记录错误码）
  │    5. kernel::time::set_ticks_per_second(TARGET_TICK_HZ)
  │    6. FPU（若带 FPU）+ MPU/保护域
  │    7. init_interrupt_priorities(SCB)
  │    8. DWT 周期计数器（测量设施）
  │    9. SysTick / 节拍源（reload 按**运行期**频率算）
  ├─ hal::reclaim::install()（仅 hal）
  ├─ timing_check()（有宿主参考时钟才比数值）
  └─ 运行模式：app（Board::claim → application::main）/ selftest / realtime / demo
```

**检查点（新 MCU 落地时必须逐条确认）**：
1. 钩子先于任何中断；2. 节拍频率先于 SysTick；3. 中断优先级先于使能；
4. `install_in_isr` 必须安装（否则 HAL 的 ISR 拒绝/回收守卫失效）；
5. 时钟失败必须有回退路径且可读回（`core_clock_hz()`）；
6. reload 用运行期实际频率（不是常量），避免"节拍慢 N 倍"类静默错误。

## 4. HAL 接入方式模板

- **一个 family 一个适配器文件**（`src/hal/<family>.rs`）；句柄命名与语义**照 F4**（`GpioOutput`、
  `GpioInput`、`Spi`、`I2c`、`Serial`、`DwtDelay`、`DmaMem2Mem`、`IrqLine`、`ExtiInput`、
  `HardwareTimer`、`<Family>Clock`）。
- 每个句柄必须：
  - 构造时占用（`PinClaim`/`PeripheralClaim`/`StreamClaim`/`irq::Claim`）并 `register` 到
    `hal::reclaim`（任务上下文）；
  - `!Copy`、字段私有、`Drop` 释放占用、`close()` 显式关外设；
  - 错误映射到 `HalError`（7 变体），不得新增 family 专属错误泄漏到上层；
  - 阻塞/等待用 `hal::block::{wait_until, WaitMode}` 或内核 `Timeout`（语义表见 P-13）。
- 驱动兼容性判据：**实现 `embedded_hal::i2c::I2c<SevenBitAddress, Error = HalError>` 即可让
  DPS310 零改动复用**（`hal/i2c.rs:216-234` 的 `I2cTarget` blanket 实现依赖这条）。

## 5. Board 接入方式模板

见 `port-001-board-config-design.md`（集中配置 + 资源包装最小样板）。要点：
- Board 只写事实（引脚/外设实例/默认配置/器件表/时钟声明）；
- Board 不写寄存器、不实现协议、不引用 Driver；
- Board 通过"逻辑总线名 + HAL 别名"暴露资源，避免绑定具体 family 类型（P-10）。

## 6. 验证模板（每个新 MCU 必须产出）

| 级别 | 内容 | 命令 | 结果记录 |
| --- | --- | --- | --- |
| L0 编译 | 合法 feature 组合 + 非法组合被拒绝 | `cargo +stable check --no-default-features --features ...`（矩阵见 `port-001-offline-verification.md`） | `docs/evidence/port-00x-*.log` |
| L1 仿真 | QEMU 自测（若该 MCU 有仿真目标）或 mock 断言 | `./run.sh --check --selftest` | 同上 |
| STATIC | 纯度检查（分层/寄存器/反向依赖） | `./run.sh --check` 的 4 项输出 | 同上 |
| L2 实机 | 自测套件在该板跑通（计数与断言列表） | `./scripts/hw.sh --chip <chip> --selftest --log <path>` | `results.jsonl` + `STATUS.md` |
| L3 真实外设 | 外部器件/回路（如 SPI Flash、I2C 传感器） | 需要外部硬件与接线 | 同上，且**不得**用 mock 冒充 |

**不允许**：把 L0/L1 结果写成"实机通过"；把"源码存在"写成"功能可用"；无日志的通过记录（P-21）。

## 7. 接线点集中化（S2 的核心，解决 P-02）

当前分散的 13 个文件与建议：

| 文件 | 现状 | 建议 |
| --- | --- | --- |
| `Cargo.toml` | 每个 `platform-*` feature 手动列出隐含 arch | 保留（可加 `platform-<family>` 家族 feature） |
| `src/lib.rs` | 3 条 `compile_error!` + 平台/板 cfg | 用"family/board 声明表"生成已知集合；或至少把 cfg 别名集中到一处宏 |
| `src/platform/mod.rs` | 互斥矩阵手写 10 条 `all(...)` | 改为"统计启用的平台 feature 数量 > 1 即报错"（宏/常量求和） |
| `src/hal/mod.rs` | 适配器按 family cfg | 同上集中 |
| `src/platform/config.rs` | `SpiConfig`/`DmaConfig` 按 family cfg | S3 后不再需要 cfg |
| `src/console.rs` | 用 platform feature 选 RTT | 改用 `platform::CONSOLE`（P-18） |
| `src/rtt.rs` | 同左 | 同上 |
| `src/selftest.rs` | ~50 处平台/板 cfg | 拆模块 + 集中 cfg（P-17） |
| `src/iwdg_test.rs` | `cfg(arch-armv7m + platform-stm32f405)` | 按"有 IWDG 的平台"集中 |
| `applications/mod.rs` | 按 board feature 分支 | 按 `board.devices()` 通用启动（P-15） |
| `boards/*/mod.rs` | 板依赖检查 | 保留（要防止配错平台） |
| `scripts/hw.sh` | chip→feature/board 硬编码 | 加 `--board`/`--platform` 或 chip 表 |
| `build.rs` | 按平台复制 memory.x | 保留（加一行） |

**判定**：S2 的目标不是"零 cfg"，而是"新增 MCU 只需在**2 处**声明（`Cargo.toml` + 平台模块）"。

## 8. 模板落地检查单（新增 MCU 时逐条勾）

- [ ] `Cargo.toml`：新增 `platform-<chip>` feature（隐含 arch），必要时 family feature；
- [ ] `src/platform/<family>.rs` + `<family>/`（只建实际支持的外设）；
- [ ] `src/platform/<chip>.rs`（芯片常量薄壳）；
- [ ] `src/platform/mod.rs`：`current` 接线 + 互斥；
- [ ] `link/<chip>/memory.x` + `build.rs`；
- [ ] `src/hal/<family>.rs`（所有句柄实现 `embedded-hal` + `HalError`）；
- [ ] `src/hal/mod.rs`：适配器接线；
- [ ] `boards/<board>/`（若该 MCU 有板）；
- [ ] `scripts/hw.sh`：chip→probe-rs 名 + feature（+ 板）；
- [ ] scfg 集中化改动（若 S2 已落地则不需逐处改）；
- [ ] 编译矩阵全过 + 纯度检查 OK；
- [ ] 平台文档写清：已实现/已编译/已静态检查/已仿真/未实机，登记到 `STATUS.md` 与本文档家族行。
