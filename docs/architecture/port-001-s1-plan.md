# ARCH-PORT-001 S1 实施计划（Board 配置事实源贯通）— 待批准

> 2026-12-25 ｜ 范围：P-01、P-12、P-13、P-18、P-21 ｜ 基线：`2507f8f` ｜ **本文件只是计划，未改代码**
> 约束：不改 Kernel、不重写 HAL、不做 S2–S5、不动 `main`、不删已有实机证据、不伪造实机结果。

## 1. 方案总览

| 编号 | 改什么 | 关键文件 |
| --- | --- | --- |
| P-01 | 新增 `ClockSpec`；Board 声明 → `runtime::boot` 取常量 → `platform::…::init_with(&spec)`；平台按 spec 选 PLL 并校验 | `src/platform/config.rs`、`src/platform/stm32f4/clock.rs`、`src/platform/stm32f4.rs`、`boards/*/config.rs`、`src/runtime.rs` |
| P-12 | 删除 `BoardConfig` 中无消费者的 4 个字段（`hse_hz`/`tick_hz`/`console_rtt`/`has_i2c_devices`）；时钟移入 `CLOCK`；`led_count`/`has_button` 保留（自测在用） | `boards/kestrel_f405/config.rs`、`boards/qemu_mock/config.rs` |
| P-18 | `platform::CONSOLE` 作为唯一选择；`console.rs` 每支加编译期断言；删除 Board 的 `console_rtt` | `src/console.rs` |
| P-13 | 新增 `docs/architecture/hal-wait-semantics.md`（只文档，不改行为） | 新文档 |
| P-21 | `hw.sh` 无 `--log` 时自动落 `docs/evidence/…` 默认日志并记录真实路径；`status.sh` 拒绝 `(临时日志，未保存)` 行 | `scripts/hw.sh`、`scripts/status.sh` |

## 2. P-01 详细设计

### 2.1 新类型（`src/platform/config.rs`，HAL 已再导出 `hal::config`）

```rust
pub struct ClockSpec { pub hse_hz: u32, pub sysclk_hz: u32, pub tick_hz: u32 }
pub enum ClockSpecError { TickZero, SysclkBelowTick, SysclkNotMultipleOfTick, ReloadTooBig, Unsupported }
impl ClockSpec { pub const fn validate(&self) -> Result<(), ClockSpecError>; }
```

- 语义：`hse_hz == 0` = 仅内部 RC；`sysclk_hz == 0` = "平台固定时钟"（仅 QEMU 平台用，避免一块 QEMU 板
  同时服务 ARM(25 MHz)/RISC-V(1 GHz) 时写死一个假值）。
- `validate`（const，可编译期调用）：`tick_hz != 0`；`sysclk_hz != 0` 时 `sysclk_hz >= tick_hz`、
  `sysclk_hz % tick_hz == 0`、`sysclk_hz / tick_hz - 1 <= 0xFF_FFFF`；`sysclk_hz == 0` 时只查 `tick_hz != 0`。
- 有些限制是平台相关的（如 F4 只支持 8 MHz HSE → 168 MHz / 纯 HSI 16 MHz），由平台函数
  `pub const fn spec_supported(&ClockSpec) -> bool` 判定，供 Board 编译期断言。

### 2.2 Board 声明（单一事实源）

- `boards/kestrel_f405/config.rs`：新增
  `pub const CLOCK: ClockSpec = ClockSpec { hse_hz: 8_000_000, sysclk_hz: 168_000_000, tick_hz: 1_000 };`
  及 `const _: () = assert!(CLOCK.validate().is_ok());`、`const _: () = assert!(platform::stm32f4::clock::spec_supported(&CLOCK));`
  （非法时钟常量 → **编译失败**）；`boards/kestrel_f405/mod.rs` `pub use config::CLOCK;`。
- `boards/qemu_mock/config.rs`：`pub const CLOCK: ClockSpec = ClockSpec { hse_hz: 0, sysclk_hz: 0, tick_hz: 200 };`
  同样带 `validate` 断言；`spec_supported` 断言不适用（qemu 平台另行断言 tick 可整除，见 2.4）。
- `BoardConfig`：删除 `hse_hz`、`tick_hz`、`console_rtt`、`has_i2c_devices`（P-12；`has_i2c_devices` 的语义
  由 `DEVICES.is_empty()` 表达，当前无消费者）；`led_count`、`has_button` 保留（`src/selftest.rs:2444` 在用）。
- 事实来源唯一性：有 Board 的构建**只**用 `board::CLOCK`；平台常量 `DEFAULT_CLOCK` 只在无 Board 的
  构建（selftest/realtime/negative/demo）用，且取值 = 当前 `HSE_HZ`/`SYSCLK_PLL_HZ`/`TARGET_TICK_HZ`
  → 与现状等价（F405/F407 兼容）。

### 2.3 Platform（F4）

- `src/platform/stm32f4/clock.rs`：
  - 新增 `pub const fn pll_for(spec: &ClockSpec) -> Option<PllPlan>`：当前支持
    `(hse 8 MHz, sysclk 168 MHz) → (M=8, N=336, P=2, Q=7)` 与 `(hse 0, sysclk 16 MHz) → 纯 HSI`；
    其余 → `None`（`spec_supported` 即 `pll_for(..).is_some()`）。
  - `init(spec)` / `init_with_timeout(spec, timeout)`：不再读 `HSE_HZ`/`PLL_M`/… 常量，用
    `pll_for(spec)` 的结果；`None` → `Err(ClockError::UnsupportedSpec)`（新增变体，`last_error_code()=4`）
    并直接 `enter_hsi_fallback()`（不在寄存器上尝试错误配置）；HSI-only 分支跳过 HSE/PLL。
  - 保留 `HSE_HZ`/`SYSCLK_PLL_HZ` 常量仅供 `DEFAULT_CLOCK` 引用（不再被 `init` 直接使用）。
  - `selftest_fallback_probe()` 改为传 `DEFAULT_CLOCK`（行为不变）。
- `src/platform/stm32f4.rs`：
  - 新增 `pub const DEFAULT_CLOCK: ClockSpec = { 8_000_000, 168_000_000, 1_000 }`。
  - 新增 `pub fn init_with(clock: &ClockSpec)`；保留 `pub fn init()` = `init_with(&DEFAULT_CLOCK)`
    （`src/negative.rs:222` 等旧调用点零改动）。
  - `init_with`：顺序不变（钩子 → 时钟 → `set_ticks_per_second(spec.tick_hz)` → FPU/MPU → 优先级 →
    DWT → SysTick），SysTick reload 用**实际** `clock::sysclk_hz()/spec.tick_hz - 1`。
  - 若 `clock::init(spec)` 返回 `UnsupportedSpec`/超时：沿用现有 HSI 回退，tick 仍用 spec（16 MHz % 1 kHz = 0）。

### 2.4 其它三个平台（只为"签名统一 + tick 生效"，不扩功能）

| 平台 | `init_with(spec)` 行为 | `DEFAULT_CLOCK` |
| --- | --- | --- |
| `stm32h743` | 无 PLL：接受 `hse_hz==0` 且 `sysclk_hz ∈ {0, 64_000_000}`，其它 `UnsupportedSpec`；tick 用 spec | `{0, 64_000_000, 1_000}` |
| `qemu_mps2_an386` | 只用 `tick_hz`（须整除 25 MHz，否则 `UnsupportedSpec`→沿用现有节拍常量并报错？见下） | `{0, 0, 200}` |
| `qemu_virt_riscv32` | 只用 `tick_hz`（须整除 `TIMEBASE_HZ` 10 MHz） | `{0, 0, 200}` |

- QEMU 平台不消费 `hse/sysclk`（平台时钟固定），`tick_hz` 参与 `TIMER_INTERVAL_TICKS`/reload 计算；
  非法 tick → `init_with` 内的 `assert!`（编译期已由 Board `validate` 拦住；运行时再挡一次）。
- 平台 `init()` 保留为 `init_with(&DEFAULT_CLOCK)`，所有旧调用点不动。

### 2.5 调用链（顺序不变）

`runtime::boot()`：

```rust
#[cfg(any(feature = "board-kestrel-f405", feature = "board-qemu-mock"))]
let clock = crate::board::CLOCK;
#[cfg(not(any(feature = "board-kestrel-f405", feature = "board-qemu-mock")))]
let clock = crate::platform::current::DEFAULT_CLOCK;
crate::platform::current::init_with(&clock);
```

runtime 在 `platform` 初始化**之前**读取 `board::CLOCK`（编译期常量，**不需要** `Board::claim`，不改顺序）；
无 Board 的构建（selftest/realtime/negative/demo）走 `DEFAULT_CLOCK`（与现状完全一致）。

### 2.6 非法参数报错（验收 3）

| 场景 | 行为 |
| --- | --- |
| Board 常量非法（如 tick=0、sysclk 不能整除 tick、PLL 不支持的组合） | **编译失败**（Board 模块内 `const _: () = assert!(...)`） |
| 运行时传入非法 spec（直接调 `init_with`） | `init_with` 记录 `ClockError::UnsupportedSpec` 并回退 HSI（不静默用错时钟）；`last_error_code()` 可读 |
| 自测断言 | 新增 `m1.clock_spec_validation`：`validate()` 对 5 类非法输入返回对应错误、对合法输入 Ok（纯函数，QEMU 可跑） |

## 3. P-18 控制台单一来源

- 唯一事实：`platform::CONSOLE`（F4/H743=Rtt、QEMU ARM=Semihosting、QEMU RISC-V=Uart），不改。
- `src/console.rs`：保留 `#[cfg]`（后端模块存在性需要），但每个分支加
  `const _: () = assert!(matches!(crate::platform::CONSOLE, crate::platform::ConsoleBackend::X));`
  → "平台声明与分发表不一致"在编译期报错（当前两者一致，不改变行为）。
- 删除 `BoardConfig.console_rtt`（Board 不再声明控制台；P-12 一并处理）。

## 4. P-13 等待语义说明表

新增 `docs/architecture/hal-wait-semantics.md`，逐项列：调用 → 语义类别（有界自旋 / 可阻塞+超时 / 驱动
`DelayNs` 轮询）→ 上限与单位 → ISR 规则 → 返回错误 → 代码位置。覆盖：GPIO（无等待）、SPI（自旋）、
I2C（自旋 + `SharedI2c::transaction_timeout` 阻塞）、Serial（自旋 `spin_limit`，`read_block`/`tx_flush_block`
可阻塞）、Timer/DMA（自旋）、`BusLock`（阻塞/超时，ISR 拒绝）、`hal/block::{wait_until, wait_until_timed}`、
`reclaim`（仅任务上下文）、DPS310 `PollPolicy`（`DelayNs` 轮询）。**不改任何行为/签名**。

## 5. P-21 证据记录

- `scripts/hw.sh`：未给 `--log` 时，把临时日志复制到
  `docs/evidence/<chip>-<profile>-<mode>-<YYYYMMDD>-<HHMMSS>.log` 并以该路径 `--record`（不再写
  "(临时日志，未保存)"）；`--log` 行为不变。
- `scripts/status.sh`：`check_results_represented` 增加一项：`log` 为 `(临时日志，未保存)` → 报错。
- 工作区里**已有的 9 条**未提交无日志记录（`hw.sh` 2026-12-25 生成：h743 ×8 66/66、f407 ×1 FAIL）：
  **本计划不动它们**（待负责人决定补日志或删除）。加上 `status.sh` 新规则后它们会让门禁报错，属预期。

## 6. 完整修改清单（文件级）

| 文件 | 改动 |
| --- | --- |
| `src/platform/config.rs` | 新增 `ClockSpec`/`ClockSpecError`/`validate` |
| `src/platform/stm32f4/clock.rs` | `pll_for`/`spec_supported`/`PllPlan`；`init(spec)`、`init_with_timeout(spec, …)`；`ClockError::UnsupportedSpec`；fallback probe 传 `DEFAULT_CLOCK` |
| `src/platform/stm32f4.rs` | `DEFAULT_CLOCK`；`init_with(clock)`；`init()` 包装；reload 用实际 sysclk 与 `spec.tick_hz` |
| `src/platform/stm32h743.rs` | `DEFAULT_CLOCK`；`init_with`（只接受无 PLL 的 spec）；`init()` 包装 |
| `src/platform/qemu_mps2_an386.rs` | `DEFAULT_CLOCK`；`init_with`（tick 来自 spec） |
| `src/platform/qemu_virt_riscv32.rs` | 同上（`TIMER_INTERVAL_TICKS` 由 spec.tick 算） |
| `src/runtime.rs` | `boot()` 选 spec 并调用 `init_with(&clock)` |
| `boards/kestrel_f405/config.rs` + `mod.rs` | 新增 `CLOCK` + 编译期断言；删 4 个死字段；`pub use CLOCK` |
| `boards/qemu_mock/config.rs` + `mod.rs` | 同上（tick=200） |
| `src/console.rs` | 每后端分支加 `CONSOLE` 编译期断言 |
| `src/selftest.rs` | 新增 `m1.clock_spec_validation` 断言（纯函数；计入所有平台 ⇒ QEMU ARM 66→**67**，F405 89→**90**（待实机）） |
| `scripts/hw.sh`、`scripts/status.sh` | P-21 两处 |
| `docs/architecture/hal-wait-semantics.md` | 新文档（P-13） |
| `STATUS.md`/`CHANGELOG.md`/`roadmap`/`checkpoint`/`handover`/`hardware-validation.md` | 第五十六轮记录 + 能力分级（源码实现/编译/仿真/实机） |

## 7. 验证计划（实施后执行）

1. 编译矩阵：F405 selftest/app/iwdg-neg、F407 selftest、H743 selftest/realtime、QEMU ARM selftest/app、
   RISC-V selftest/app（仅编译）；4 个非法 feature 组合仍被拒（同 `port-001-offline-verification.md`）。
2. `./run.sh --check --selftest`（QEMU ARM，L1）：纯度 4 项 OK + 预期 **67/67**（新增 `m1.clock_spec_validation`）；
   RISC-V 不跑回归（按 2026-12-24 新规定，未改内核）。
3. `cargo +stable check` 证明 Board 的编译期断言生效：临时把 `CLOCK.tick_hz` 改 0 应编译失败（在分支上试一次，
   不进提交）；恢复后通过。
4. 文档门禁 `./scripts/status.sh --check`；证据与 `STATUS.md` 更新（QEMU 记 67/67，commit 绑定）。
5. **实机（待探针恢复，不伪造）**：F405 selftest **预期 90/90**（新增 1 条，加 89 基线）、`--app`、IWDG 负向；
   F407 selftest 预期 56/56（55+1）。全部在 `STATUS.md`/`hardware-validation.md` 标 **NOT VERIFIED（待实机）**。

## 8. 风险与回滚

| 风险 | 说明 | 缓解 |
| --- | --- | --- |
| 平台 `init` 签名变化 | 4 个平台 + runtime；旧调用点保留 `init()` 包装 | 保留 `init()`；编译矩阵覆盖 5 个平台 |
| 时钟行为回归 | F4 的 PLL 路径改成 `pll_for` 取参数 | 取值与现常量逐位相同；QEMU 纯函数断言；F405 实机回归待做（NOT VERIFIED） |
| `spec_supported` 过严 | 只支持 8M→168M 与纯 HSI | 明确报错（不静默）；后续可按需加表项（S1 不做） |
| QEMU tick 改由 Board 传入 | `qemu_mock` 的 tick=200 与平台现常量相同 | 平台断言 tick 可整除；编译期 validate |
| `status.sh` 新规则让门禁变严 | 已有 9 条无日志记录会触发 | 预期；由负责人处理那 9 条 |
| Board 字段删除影响外部代码 | 仅 `boards/*`、`selftest.rs` 用 `BoardConfig` | grep 确认；`led_count`/`has_button` 保留 |

**回滚**：S1 单提交（或少数几个提交）整体 `git revert`；无数据迁移；时钟常量回到
`platform/stm32f4/clock.rs`；`BoardConfig` 字段恢复；脚本改动独立，可单独 revert。

## 9. 需要负责人确认（批准即可开工）

1. 是否接受"**保留 `init()` + 新增 `init_with(&ClockSpec)`**"（推荐，零旧调用改动）？还是必须改 `init` 签名？
2. 无 Board 构建用平台 `DEFAULT_CLOCK`（= 当前常量）是否可接受（唯一的"平台侧默认"）？
3. QEMU 平台也接收 `ClockSpec`（只消费 `tick_hz`、忽略 `hse/sysclk`）是否可接受？
4. `hw.sh` 无 `--log` 时**自动落默认日志**（推荐）而非"不记录"，是否可接受？
5. 新增断言 `m1.clock_spec_validation` 计入所有平台（QEMU 66→67、F405 89→90 待实机）是否可接受？
   若希望 F405 保持 89，可改为仅在 QEMU（`platform-qemu-*`）编译该断言。
