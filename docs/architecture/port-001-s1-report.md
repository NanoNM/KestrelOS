# ARCH-PORT-001 S1 实施报告（Board 配置事实源贯通）

> 2026-12-25 ｜ 基线 commit：`9c21b6f`（计划）｜ **状态：实现完成，离线验证通过，等待负责人批准提交/下一阶段**
> 范围：P-01、P-12、P-13、P-18、P-21。**未改 Kernel、未改 HAL 门面/语义、未做 S2–S5、未动 `main`。**
> 证据等级声明：本轮**没有实机**（`probe-rs list` 无探针），所有实机数字均为**历史证据**，本轮只做到**编译级**与**QEMU 仿真级**。

---

## 1. 改动清单（16 个文件，+447 / −77）

| # | 文件 | 改动 | 对应项 |
| --- | --- | --- | --- |
| 1 | `src/platform/config.rs` | 新增 `ClockSpec { hse_hz, sysclk_hz, tick_hz }` + `ClockSpecError`（5 变体）+ `const fn validate()` | P-01 |
| 2 | `src/platform/stm32f4/clock.rs` | 新增 `ClockPlan` / `const fn plan_for(&ClockSpec) -> Option<ClockPlan>` / `const fn spec_supported`；`init(spec)`、`init_with_timeout(spec, …)`；新错误 `UnsupportedSpec`（`last_error_code()==4`）→ 直接回退 HSI，不在寄存器上试错 | P-01 |
| 3 | `src/platform/stm32f4.rs` | 新增 `DEFAULT_CLOCK`（= 原 `HSE_HZ`/`SYSCLK_PLL_HZ`/`TARGET_TICK_HZ`，等价改造前）、`init_with(&ClockSpec)`；`init()` 保留为 `init_with(&DEFAULT_CLOCK)` 的薄封装 | P-01 |
| 4 | `src/platform/stm32h743.rs` | `DEFAULT_CLOCK` + `init_with`：只接受 `hse=0` 且 `sysclk∈{0, 64 MHz}`，非法 tick → 停机并打印明确原因；SysTick 重装按 `CORE_CLOCK_HZ / tick` | P-01 |
| 5 | `src/platform/qemu_mps2_an386.rs` | `DEFAULT_CLOCK {0,0,200}` + `init_with`：tick 必须整除 25 MHz，否则停机；重装 `CORE_CLOCK_HZ / tick` | P-01 |
| 6 | `src/platform/qemu_virt_riscv32.rs` | `DEFAULT_CLOCK {0,0,200}` + `init_with`：`interval = TIMEBASE_HZ / tick`，不整除则停机 | P-01 |
| 7 | `src/runtime.rs` | `platform::current::init()` → `init_with(&boot_clock())`；新增 `fn boot_clock()`：有 Board 用 `board::CLOCK`，无 Board 用平台 `DEFAULT_CLOCK`。**初始化顺序不变**（时钟仍在 `Board::claim` 之前） | P-01 |
| 8 | `boards/kestrel_f405/config.rs` | 新增 `pub const CLOCK: ClockSpec = {8 MHz, 168 MHz, 1 kHz}` + 两条 `const _: ()` 编译期断言（`validate` / `spec_supported`）；`BoardConfig` 删除 `hse_hz`/`tick_hz`/`console_rtt`/`has_i2c_devices`，只留 `led_count`/`has_button` | P-01/P-12 |
| 9 | `boards/qemu_mock/config.rs` | 同上，`CLOCK = {0, 0, 200}` + `validate` 断言；`BoardConfig` 同样瘦身 | P-01/P-12 |
| 10 | `boards/kestrel_f405/mod.rs`、`boards/qemu_mock/mod.rs` | `pub use config::{BoardConfig, CLOCK};` | P-01 |
| 11 | `src/console.rs` | 三个后端分支各加一条 `const _: () = assert!(matches!(platform::CONSOLE, …))`（cfg 与原分发完全一致）→ 分发 cfg 与平台声明不一致时**编译失败** | P-18 |
| 12 | `src/selftest.rs` | 新增 `check_clock_spec_validation`（3 合法 + 4 非法 `ClockSpec`）→ `m1.clock_spec_validation`；时钟树断言改传 `DEFAULT_CLOCK` | P-01 |
| 13 | `scripts/hw.sh` | 无 `--log` 时自动落盘 `docs/evidence/<chip>-<profile>-<mode>-<ts>.log` 并记录真实路径，打印 `== 日志自动保存 ==` | P-21 |
| 14 | `scripts/status.sh` | `check_results_represented` 额外拒绝 `log == "(临时日志，未保存)"` 的行 | P-21 |
| 15 | `docs/architecture/hal-wait-semantics.md`（新） | 等待语义三种口径（A 有界自旋 / B 阻塞+内核超时 / C 驱动轮询）、逐接口表、ISR 硬规则、超时选型 | P-13 |
| 16 | `docs/evidence/qemu-*-selftest-port001-s1-2026-12-25.log`（新，2 份） | 本轮 QEMU ARM / RISC-V 自测日志 | P-21 |

未触碰：`src/kernel/`、`src/arch/`、`src/hal/`（除既有再导出）、`drivers/`、`applications/`、`user/`、`main` 分支、`.vscode/`、`C测试外设/`、`drivers/official/bmp388/`（非本轮产出）、`docs/evidence/results.jsonl`（其中 9 条无日志记录**保持原样未提交**）。

## 2. 关键设计决策

1. **事实源单一**：有 Board 的构建，时钟只有一个来源 —— `boards/<board>/config.rs` 的 `CLOCK`。平台常量 `DEFAULT_CLOCK` 只在**无 Board** 构建（`selftest`/`realtime`/`negative`）使用，取值与改造前平台常量逐字段相等 ⇒ F405/F407 行为不变。
2. **零调用点迁移**：`platform::*::init()` 全部保留为薄封装，`run.sh`/`hw.sh`/自测入口不需要改；新入口只有 `runtime::boot` 一处调用。
3. **初始化顺序不变**：`boot_clock()` 是编译期常量，不需要 `Board::claim`，所以时钟仍在「钩子 → 时钟树 → 节拍 → MPU/FPU → 优先级 → SysTick」原位置。
4. **非法时钟双层拦截**：Board 常量非法 → **编译失败**（E0080）；运行期绕过（例如 spec 由外部拼接）→ F4 回退 HSI 16 MHz 并置 `UnsupportedSpec`，H743/QEMU 停机并打印原因（沿用各平台既有失败口径）。
5. **QEMU 平台只消费 `tick_hz`**：`sysclk_hz = 0` 表示「平台固定频率」，避免一块 mock 板同时服务 25 MHz ARM 与 1 GHz RISC-V 时被迫写假值。

## 3. 验证结果（本轮实际执行）

### 3.0 实机 = NOT VERIFIED（无探针）

`probe-rs list` → `No debug probes were found`。本轮没有 F405/F407/H743 实机运行，全部实机数字仅为历史记录，不冒充当前。

### 3.1 编译矩阵（10 组合，全部 `rc=0`）

| 组合（`--no-default-features`） | 结果 |
| --- | --- |
| `platform-stm32f405,hal,board-kestrel-f405,selftest` | `rc=0` |
| `platform-stm32f405,hal,board-kestrel-f405,app` | `rc=0` |
| `platform-stm32f405,hal,board-kestrel-f405,iwdg-negative` | `rc=0` |
| `platform-stm32f407,hal,board-kestrel-f405,selftest` | `rc=0` |
| `platform-stm32h743,hal,selftest` | `rc=0` |
| `platform-stm32h743,hal,realtime` | `rc=0` |
| `arch-armv7m,platform-qemu-mps2-an386,hal,board-qemu-mock,selftest` | `rc=0` |
| `arch-riscv32,platform-qemu-virt-riscv32,selftest` | `rc=0` |
| `arch-riscv32,platform-qemu-virt-riscv32,hal,board-qemu-mock,app` | `rc=0` |
| `platform-stm32f405,selftest` / `platform-stm32f407,selftest` / `platform-stm32f405,realtime` / `platform-stm32f405,hal,iwdg-negative`（**无 Board**，走 `DEFAULT_CLOCK`） | 均 `rc=0` |

### 3.2 编译期断言真的会拦（内存真相，非推演）

把 `boards/kestrel_f405/config.rs` 临时改成非法值再编译：

| 改动 | 结果 |
| --- | --- |
| 原样 | `rc=0` |
| `tick_hz: 0`（节拍为 0） | `rc=101`，`error[E0080]: evaluation panicked: assertion failed: CLOCK.validate().is_ok()` |
| `hse_hz: 25_000_000`（平台不支持的晶振） | `rc=101`，`error[E0080]: … assertion failed: crate::platform::stm32f4::clock::spec_supported(&CLOCK)` |

两次改动后**均已恢复原文件**（脚本内置 `finally` 还原并逐字节比对通过）。

### 3.3 QEMU 自测（`KESTREL_NO_RECORD=1`，不写入 results.jsonl）

| 目标 | 结果 | 日志 |
| --- | --- | --- |
| QEMU ARM（mps2-an386） | **67/67 通过**（新增 `m1.clock_spec_validation`） | `docs/evidence/qemu-arm-selftest-port001-s1-2026-12-25.log` |
| QEMU RISC-V（virt） | **36/36 通过**（新增同一断言） | `docs/evidence/qemu-riscv-selftest-port001-s1-2026-12-25.log` |

RISC-V 本轮为何要跑：本次 diff 触达 `src/runtime.rs`，属 STATUS 规则 9 的「修改内核」判定范围，故照常回归。冻结校验输出：`./scripts/status.sh --check` → 纯度检查 4× OK、`results.jsonl` 每条结果均在 STATUS 可查；**唯一失败项是按新规则精确列出的 9 条无日志记录（`(临时日志，未保存)`）**，这正是 P-21 想让门禁做的事，属预期行为。

### 3.4 纯度检查

`./run.sh --check` 的 4 条纯度（`kernel/arch` 不依赖 HAL/Board、`drivers` 不依赖 HAL/Board、`boards` 不写寄存器、`applications` 不越层）全部 OK。改造过程中曾出现一次失败：`src/platform/stm32f4.rs` 的 `///` 文档注释里写了 `` `board::CLOCK` ``（纯度检查会过滤 `//!` 但不过滤 `///`），已改写措辞。

## 4. 与验收条件的对照

| 验收项 | 结论 |
| --- | --- |
| Board 时钟真正到达 Platform | ✅ `board::CLOCK` → `runtime::boot_clock()` → `platform::current::init_with()` → `clock::init(spec)`，SysTick/节拍均按 spec 计算 |
| 不存在两个互相矛盾的时钟源 | ✅ 有 Board 时 `DEFAULT_CLOCK` 不参与；无 Board 时才用，且取值等价改造前 |
| 非法时钟配置能明确报错 | ✅ 编译期 `E0080` + 运行期 `UnsupportedSpec`（F4 回退 HSI，H743/QEMU 停机打印原因） |
| F405/F407 兼容 | ✅ 默认板 `CLOCK` 与原常量逐字段相等；12 组合全部编译通过；**运行期行为未实机验证（HW = NOT VERIFIED）** |
| 合法特性组合都可编译 | ✅ 见 3.1 |
| 完整改动清单 + 风险 + 回滚 | ✅ 见 §1/§5/§6 |
| 实机未验证项标注 | ✅ 见 §7 |

## 5. 风险

| 风险 | 等级 | 说明与缓解 |
| --- | --- | --- |
| 时钟改动是「总线树级」改动，一旦参数错会全系统失效 | 中 | 参数未改：`8 MHz→168 MHz` 仍为 M=8/N=336/P=2/Q=7；仅把常量搬成入参。回退路径（HSI 16 MHz）保留 |
| 编译期断言依赖 `const fn` 求值，未来 Rust 版本行为变化 | 低 | 断言只在 Board 常量上，失败信息明确；已有 3 条 `check_clock_spec_validation` 覆盖语义 |
| 删除 `BoardConfig` 4 字段可能影响外部使用者 | 低 | 全仓 grep 无消费者；`has_i2c_devices` 语义由 `DEVICES.is_empty()` 表达 |
| QEMU 平台非法 tick 由「静默错算」改为「停机」 | 低 | 只在配置非法时触发，合法组合已验证 67/67、36/36 |
| `status.sh` 新规则会让「无日志记录」直接失败 | 低 | 设计意图；当前工作区因此有 9 条失败项（用户本地历史记录，未提交） |

## 6. 回滚

改动集中在 16 个文件，**互不依赖外部迁移脚本**，回滚只需一步：

```bash
git revert --no-edit <S1 提交>          # 或在提交前：git checkout -- <上述 16 文件>
```

回滚后行为与基线 `9c21b6f` 完全一致（`ClockSpec`、编译期断言、`hal-wait-semantics.md`、新日志一并消失；`BoardConfig` 4 字段恢复）。**不需要**回滚 `memory.x`、链接脚本、Kernel、HAL。

## 7. 待硬件验证清单（HW = NOT VERIFIED）

| 项 | 期望 | 依据 | 阻塞 |
| --- | --- | --- | --- |
| F405 `release selftest` | **90/90**（比历史 89/89 多 `m1.clock_spec_validation`） | 历史 89/89 @ `eaef34a` | 无探针 |
| F407 `release selftest` | **56/56**（比历史 55/55 多 1 项） | 历史 55/55 @ `d6e98bb` | 无探针 |
| F405 时钟树/节拍实测 | PLL 锁存成功、`sysclk=168 MHz`、节拍 1 kHz 与 DWT 校准一致 | 改造前验证方法 | 无探针 |
| H743 `release selftest` | 编译通过与旧数一致（历史 40/40，H743 平台仍为桩实现） | `cc26aef` | 无探针 |
| F405 IWDG 负向 | PASS（与 `eaef34a` 同口径） | `eaef34a` | 无探针 |

下载器/探针恢复后按 `docs/architecture/port-001-hw-verification-checklist.md` 逐项补齐，再更新 `STATUS.md` 与 `docs/hardware-validation.md`。

## 8. Git 状态与下一步

- 代码与文档提交：**`416e79f`**（`feat(platform): ARCH-PORT-001 S1 — Board 时钟事实源贯通与配置收敛`），其后一个 docs 提交更新 `STATUS.md`/`CHANGELOG.md`/路线图/检查点/交接/`hardware-validation.md` 与本报告。
- 未提交：`docs/evidence/results.jsonl`（用户本地 9 条无日志记录，按要求保留原样不提交）、`.vscode/`、`C测试外设/`、`drivers/official/bmp388/`（均非本轮产出，未触碰）。
- 下一步（需负责人批准）：① 推送 `refactor/architecture-m1`（`git ls-remote` 校验）；② 进入 S2（P-02/P-10 家族 feature 收敛与 Board 依赖清理）；③ 探针恢复后按 `port-001-hw-verification-checklist.md` + §7 补齐 F405/F407 实机。
