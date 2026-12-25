# ARCH-PORT-001 S2 设计书（Platform Feature 收敛 + 构建脚本映射 + Selftest 拆分）

> 2026-12-25 ｜ 基线 `3dd3f32` ｜ 范围 P-02 / P-16 / P-17 ｜ **性质：设计阶段，未修改任何源码**（`git status` 仅剩用户自己的未跟踪文件）
> 约束：不改 Kernel、不改 HAL 行为与 Board 资源模型、不做 S3–S5、不动 DPS310/BMP388、不删实机证据、不提交/推送/合并。

---

## 0. 结论摘要（先看这一节）

| 项 | 结论 |
| --- | --- |
| P-02 家族 feature | 可行，且收益明确：**55 处**含 `platform-stm32f4*` 的 `cfg` 中，**41 处**是「F405 或 F407」家族判断 → 可收敛成 1 条 `feature = "platform-stm32f4"`；**14 处**是真·芯片差异（F405 独有的 UART/IWDG/Flash 尺寸等），保持芯片 feature |
| P-02 风险点 | 家族 feature 会被子 feature 自动打开 ⇒ **不能**把它写进现有互斥配对表（否则 F405 单芯片构建会自相矛盾地报错）；需要单独一条「家族 feature 不能单独构建」规则 |
| P-16 映射 | `hw.sh` 现有 3 段分散判断（`--chip` 解析 / 探针芯片名 / feature 拼接）合并为一张表 + 一个 `--verify-map` 自检，脚本与 `Cargo.toml` 不再各写一份 |
| P-17 拆分 | 可行，但发现 **4 处与任务书建议结构冲突**（见 §6）：`platform_h7.rs` 目前会是**空文件**、任务书建议的 `core.rs` 与 `no_std` 的 `core` crate 同名、`m34/m34d` 是按 mock/hw **交叉**分布的（必须按函数拆到两个文件）、`check_uart`/`check_iwdg_feed` 是 **F405 专属**而非家族 |
| 本轮实测 | **无**（设计阶段）。现状基线引用 S1 `416e79f` 的 10 组合 `rc=0` + QEMU ARM 67/67 + RISC-V 36/36 |
| 评审裁决（2026-12-25） | 见 **§7**：C1 不创建 `platform_h7.rs`；C2 改名 `core_checks.rs`；C3 接受按函数拆分；C4 接受（**保留芯片级 cfg**）；Q5 批准 `chip-map.sh --verify` 接入 `status.sh --check` 第 5 条门禁（三条约束见 §7） |
| 授权状态 | **设计已批准（2026-12-25）**；批准范围仅限设计调整，不授权修改源码，实施需单独授权 |

---

## 1. 现状审计（源码事实，可复核）

### 1.1 feature 声明（`Cargo.toml`）

```
arch-armv7m = ["dep:cortex-m", "dep:cortex-m-rt"]      arch-riscv32 = []
platform-qemu-mps2-an386  = ["arch-armv7m"]            platform-qemu-virt-riscv32 = ["arch-riscv32"]
platform-stm32h743        = ["arch-armv7m"]
platform-stm32f407        = ["arch-armv7m"]             platform-stm32f405 = ["arch-armv7m"]
board-kestrel-f405 = ["hal", "arch-armv7m"]            board-qemu-mock = ["hal"]
```
**没有**家族 feature（`platform-stm32f4` 不存在）。

### 1.2 `cfg` 站点分类（脚本统计：`#[cfg(...)]`/`#[cfg_attr(...)]` 含 `platform-stm32f4*` 的表达式共 **55** 条）

| 类别 | 条数 | 举例 | S2 处理 |
| --- | --- | --- | --- |
| **FAMILY**（`any(f405, f407)`） | **31** | `…/platform/mod.rs:54` `pub mod stm32f4`；`…/hal/mod.rs:85`；`…/config.rs:156/160`；`boards/kestrel_f405/mod.rs:41`；`selftest.rs` 里 20 条（`check_*` 门控与 `mod m2/m3` 门控） | → `feature = "platform-stm32f4"` |
| **FAMILY + H743**（`any(h743, f407, f405)` 及 `not(any(...))`） | **10** | `src/console.rs:47/56/74/81/92/224/229`（RTT vs 半主机 后端选择）、`src/lib.rs:55/103`、`src/platform/mod.rs:30`（互斥表） | → 3 项压成 2 项 `any(h743, platform-stm32f4)` |
| **CHIP405_ONLY** | 12 | `src/lib.rs:108`（`iwdg_test`）；`selftest.rs:2227/3247/4480/4577/4590`（H6 UART、H10 IWDG 正向）；`platform/stm32f4.rs:60/62/202/204`（**Flash 尺寸 / MPU 区域**差异）；`platform/mod.rs:62/64` | **保持芯片 feature**（真差异） |
| **CHIP407_ONLY** | 2 | `platform/mod.rs:57/59`（`stm32f407` 模块别名） | **保持芯片 feature** |
| 合计 | **55** | | 41 处收敛 / 14 处保留 |

**旁证**：字符串出现次数 `platform-stm32f405` 56、`platform-stm32f407` 46、`platform-stm32h743` 15（含 `Cargo.toml`/脚本/文档）。文件分布：`src/selftest.rs`（53）、`src/console.rs`（21）、`src/platform/mod.rs`（20）、`src/lib.rs`（7）、`src/platform/stm32f4.rs`（4）、`src/platform/config.rs`（4）、`src/hal/mod.rs`（2）、`src/rtt.rs`（2）、`src/iwdg_test.rs`（2）、`boards/kestrel_f405/mod.rs`（2）。

### 1.3 其它受 P-02 影响但与 feature 名称无关的点

- `build.rs:22-32` 按 `CARGO_FEATURE_PLATFORM_STM32F405/F407/H743` 选 `link/<chip>/memory.x`（F405 1024 KiB / F407 512 KiB）→ **必须**继续按**芯片** feature 判定（家族 feature 分不出 Flash 大小），设计里显式写死这条约束。若同时打开 f405+f407，`build.rs` 会先命中 f407 分支 → 需在 `build.rs` 里加一条「家族已开但没选芯片 → panic 说明」。
- `scripts/hw.sh:106-119` 自己维护 `PROBE_CHIP` 与 `PLATFORM_FEATURE`；`run.sh:96-114` 维护 QEMU 侧 feature（两者不冲突，但 `hw.sh` 的 `--chip` 解析、芯片→feature、Board 拼接是**三段**分散判断）。

---

## 2. P-02 设计：Feature 依赖关系

### 2.1 目标关系图

```
platform-stm32f4            = ["arch-armv7m"]        ← 家族（只能被子 feature 打开）
platform-stm32f405          = ["platform-stm32f4"]    ← 芯片（保留原构建命令）
platform-stm32f407          = ["platform-stm32f4"]
```

┌─────────────── platform-stm32f4（家族，纯 cfg 谓词） ───────────────┐
│  platform/stm32f4.rs（共用实现）、hal 的 F4 实现、console RTT 选择、  │
│  selftest 的 F4 检查、boards/kestrel_f405 的家族前置条件              │
└───────────────┬──────────────────────────────┬────────────────────┘
      platform-stm32f405               platform-stm32f407
      芯片差异（14 处 cfg）：Flash/MPU 尺寸、            ← 仅模块别名
      H6 UART(USART1)、H10 IWDG 正向、iwdg_test 模块
```

互斥关系（**家族层** 4 选 1）：`platform-qemu-mps2-an386` / `platform-qemu-virt-riscv32` / `platform-stm32h743` / `platform-stm32f4`；外加**芯片层** `platform-stm32f405` × `platform-stm32f407` 互斥。

### 2.2 必须遵守的三条规则（否则会自相矛盾）

1. **互斥表按家族写，不能把家族与自己的子 feature 配对**。因为 `platform-stm32f405` 会自动打开 `platform-stm32f4`；若互斥表里有 `all(platform-stm32f4, platform-stm32f405)`，任何合法 F405 构建都会被报错。
   - 建议实现：家族两两 6 组 `all(a, b)` + 芯片两两 1 组，全部放在 `src/platform/mod.rs` 顶部（替换现在的 10 组）。
2. **新增「家族不能单独构建」规则**（`platform/mod.rs`）：
   ```rust
   #[cfg(all(feature = "platform-stm32f4",
            not(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))))]
   compile_error!("`platform-stm32f4` 是 STM32F4 家族 feature，不能单独构建固件；请选 `platform-stm32f405` 或 `platform-stm32f407`");
   ```
   现状是这条组合会落到「找不到 `platform::current`」的次生错误（见 §3 的 B4），需要它给出单一、明确的第一错误。
3. **`build.rs` 仍按芯片 feature 选 `memory.x`**，并加一条家族已开、芯片未选的 `panic!`（避免 `build.rs` 静默回落到 QEMU 链接脚本）。

### 2.3 逐文件改动清单（实施阶段照此执行，本轮不改）

| 文件 | 改动 | 处数 |
| --- | --- | --- |
| `Cargo.toml` | 新增 `platform-stm32f4 = ["arch-armv7m"]`；`platform-stm32f405/407` 改为 `["platform-stm32f4"]`；注释更新 | 3 行 |
| `src/platform/mod.rs` | 互斥表改家族版 6 组 + 芯片 1 组；新增「家族不能单独构建」；`pub mod stm32f4` 门控改家族 | 3 处 |
| `src/hal/mod.rs:85` | 家族门控 | 1 |
| `src/console.rs` 7 处 | `any(h743, f407, f405)` → `any(h743, platform-stm32f4)`（含 `not(...)`） | 7 |
| `src/lib.rs:55`、`:103` | mock 板与硬件平台互斥、`rtt` 模块门控 → 家族 | 2 |
| `src/rtt.rs:50`、`src/iwdg_test.rs:60` | `cfg_attr(..., link_section=...)` 门控 → 家族 | 2 |
| `src/platform/config.rs:156/160` | 家族门控（时钟断言段） | 2 |
| `src/platform/stm32f4.rs` | **不动**（4 处是芯片差异） | 0 |
| `boards/kestrel_f405/mod.rs:41` | 前置条件用家族 | 1 |
| `src/selftest.rs` | 20 处家族门控（`check_*` 与 `mod m2/m3/m34/m34d` 的外层）→ 家族；5 处 F405 专属（H6/H10）**保持芯片**；建立默认（改完前一处都不删） | 20 |
| `build.rs` | 家族已开而芯片未选 → `panic!` 说明 | 1 |
| `docs/architecture/*`、`STATUS.md` | 记录新 feature | — |

合计约 **36 处 cfg / 3 处 Cargo / 1 处 build.rs**，预期净变化 **+25 / −40 行**量级。

### 2.4 兼容性

- **构建命令零变化**：`--features platform-stm32f405,hal,board-kestrel-f405,selftest` 等全部照旧（家族被隐式打开）。`run.sh` / `hw.sh` 的可选 feature 拼接不变（`hw.sh` 的改动见 §3，属另一项 P-16）。
- **新增**一种显式写法 `--features platform-stm32f4,platform-stm32f405,…`：语义等价于只写 f405（幂等），允许但不推荐；文档写清「推荐只写芯片 feature」。
- `--check-cfg`：新 feature 在 `Cargo.toml` 声明后，`cfg(feature="platform-stm32f4")` 不再触发 `unexpected_cfgs` 告警。

---

## 3. 合法 / 非法组合矩阵

### 3.1 合法组合（实施后必须全部 `rc=0`；★ = S2 新增的断言点）

| # | `--no-default-features --features …` | 用途 | 现状 | S2 后判据 |
| --- | --- | --- | --- | --- |
| L1 | `platform-stm32f405,hal,board-kestrel-f405,selftest` | F405 自测 | rc=0 | rc=0（编译） |
| L2 | `platform-stm32f405,hal,board-kestrel-f405,app` | F405 应用 | rc=0 | rc=0 |
| L3 | `platform-stm32f405,hal,board-kestrel-f405,iwdg-negative` | IWDG 负向固件 | rc=0 | rc=0 |
| L4 | `platform-stm32f407,hal,board-kestrel-f405,selftest` | F407 自测 | rc=0 | rc=0 |
| L5 | `platform-stm32f407,hal,board-kestrel-f405,app` | F407 应用 | 未单独验（hw.sh 允许） | rc=0 ★ |
| L6 | `platform-stm32f405,selftest`（无 Board/无 HAL） | `DEFAULT_CLOCK` 路径 | rc=0 | rc=0 |
| L7 | `platform-stm32f407,selftest` | 同上 | rc=0 | rc=0 |
| L8 | `platform-stm32f405,realtime` | 无 Board realtime | rc=0 | rc=0 |
| L9 | `platform-stm32h743,hal,selftest` | H743 | rc=0 | rc=0（不受影响） |
| L10 | `platform-stm32h743,hal,realtime` | H743 | rc=0 | rc=0（不受影响） |
| L11 | `arch-armv7m,platform-qemu-mps2-an386,hal,board-qemu-mock,selftest` | QEMU ARM | rc=0 + 67/67 | rc=0 + 67/67 + 测试清单逐行一致 |
| L12 | `arch-riscv32,platform-qemu-virt-riscv32,selftest` | RISC-V | rc=0 + 36/36 | rc=0（编译；规则 9：内核未改，不扩大回归）|
| L13 | `arch-riscv32,platform-qemu-virt-riscv32,hal,board-qemu-mock,app` | RISC-V 应用 | rc=0 | rc=0 |
| L14 ★ | `platform-stm32f4,platform-stm32f405,hal,board-kestrel-f405,selftest` | 显式家族 + 芯片（幂等） | 现状不存在该 feature | rc=0 ★ |

### 3.2 非法组合（必须以**单一、明确**的 `compile_error!` 失败，`rc=101`）

| # | 组合 | 应报的第一个错误 | 现状 | S2 后 |
| --- | --- | --- | --- | --- |
| B1 | `platform-stm32f405` + `board-qemu-mock` | `board-qemu-mock` 是仅仿真 Mock Board… | 已有 | 保留（门控改家族） |
| B2 | `platform-stm32f405` + `platform-stm32h743` | `platform feature 互斥：每次构建只能选择一个平台` | 已有（另有次生 `E0252 the name current is defined multiple times`） | 保留；家族版互斥表仍命中（家族×H743） |
| B3 | `platform-stm32f405` + `platform-stm32f407`（**两个芯片**） | 平台互斥 | 已有 | 保留（芯片层互斥 1 组） |
| B4 ★ | `platform-stm32f4`（**只有家族**） | `platform-stm32f4` 是家族 feature，不能单独构建固件… | **现状会漏成次生错误**（`platform::current` 未定义） | 新增该 `compile_error!`（§2.2 规则 2）；`build.rs` 也加 `panic!`（§2.2 规则 3） |
| B5 ★ | `platform-stm32f4` + `platform-qemu-mps2-an386` | 平台互斥 | 现状该组合本就不成立（无家族 feature） | 家族版互斥表命中（家族×qemu-arm） |
| B6 ★ | `platform-stm32f4` + `platform-stm32h743` | 平台互斥 | 同上 | 家族版互斥表命中（家族×H743） |
| B7 | `platform-stm32f405,hal,app`（无 Board） | `应用固件（app feature）必须显式选择一个 Board…` | 已有 | 保留 |
| B8 | `board-kestrel-f405` + `board-qemu-mock` | `Board feature 互斥…` | 已有 | 保留 |
| B9 | `platform-stm32h743` + `board-kestrel-f405` | `board-kestrel-f405 需要 hal + arch-armv7m + platform-stm32f405/platform-stm32f407` | 已有（`boards/kestrel_f405/mod.rs:41`） | 文案改为「…platform-stm32f4 家族（F405/F407）」，报错点不变 |

> 判据：每一条只看 **第一行 `error:`** 是否就是预期文案；次生错误（`E0252`、`cannot find …`）允许存在但不允许取代第一错误。S1 的 B2 已有次生错误，S2 不新增。

---

## 4. P-16 设计：芯片 → Feature → Board → 构建参数（单一映射表）

### 4.1 现状问题（源码事实）

`scripts/hw.sh` 三处各自判断同一件事：`--chip` 解析（`:63-70`）、探针芯片名（`:106-115`）、Board/Loopback feature 拼接（`:117-121`）；`KESTREL_CHIP` 环境默认 `f407`（`:45`）。`run.sh:96-114` 另有一份 QEMU 侧映射（与 hw.sh 不重叠，但两处都不校验「脚本写的 feature 是否真在 `Cargo.toml` 有」）。S2 前 `platform-stm32f4` 不存在，所以**脚本与 Cargo 无冲突**；但 S2 引入家族 feature 后，脚本若写芯片 feature、Cargo 里家族存在，就出现「两处各维护」的隐患 → 本项要把它变成**可机械校验**。

### 4.2 目标：`scripts/chip-map.sh`（新文件，~60 行，纯函数、被 `hw.sh` source）

```text
chip_map(chip)  →  PROBE_CHIP | PLATFORM_FEATURE | BOARD_FEATURE | TARGET | ELF_NAME | LOG_NAME
f405|stm32f405  →  STM32F405RG | platform-stm32f405 | board-kestrel-f405 | thumbv7em-none-eabihf | f405
f407|stm32f407  →  STM32F407VE | platform-stm32f407 | board-kestrel-f405 | thumbv7em-none-eabihf | f407
h743|stm32h743  →  STM32H743ZI  | platform-stm32h743 | (空)                 | thumbv7em-none-eabihf | h743
其它            →  报错退出 2（"--chip 只支持 f405、f407 或 h743"）
未选 Board 而 MODE=app → 报错退出 2（H743 无已验证 Board，与现状一致）
chip_map --verify → 【只读，不写任何文件】双向对比 `Cargo.toml` 的 `platform-*`/`board-*` 声明：
                    ① 表里写的 feature 必须存在于 Cargo.toml；
                    ② Cargo.toml 里每个 `platform-*` 必须出现在表里（否则就是"漏登记"）。
                    任一不满足 → 打印缺失项 + 退出 1（非零）；全部通过 → 退出 0
```

- `hw.sh` 只保留一个 `case`：调用 `chip_map "$CHIP"` 取 `PROBE_CHIP` / `PLATFORM_FEATURE` / `BOARD_FEATURE`，随后 `FEATURES="$PLATFORM_FEATURE,hal${BOARD_FEATURE:+,$BOARD_FEATURE}"` 再拼 `spi/uart-loopback` 与 mode。**参数集与默认值不变**（`--chip`、`--app`、`--selftest`、`--realtime`、`--neg`、`--iwdg-neg`、`--release`、`--debug`、`--no-build`、`--log`、`--speed`、`--under-reset` 全部保留）。
- `scripts/status.sh --check` 增一条「构建脚本映射与 Cargo.toml 一致」（第 5 条门禁，调 `chip-map.sh --verify`）。**已获批准**，并受三条约束（§7 Q5）：① `--verify` **只读**，绝不写文件；② **双向**核对（表→Cargo 与 Cargo→表），缺失/非法映射返回**非零**退出码；③ **不得改动或破坏现有 4 条门禁及其历史证据检查逻辑**（AUTOGEN 快照 / 不写死数量 / 链接与证据路径 / results 与日志）；新门禁只追加独立一条，失败信息单独打印，改为只读聚合式失败而不改变前四条的既有输出与判定。
- `hw.sh --help` 增加「映射表」小节，由 `chip-map.sh --table` 打印，避免文档另抄一份。
- 日志/证据行为**不动**：S1 的「无 `--log` 自动落 `docs/evidence/<chip>-<profile>-<mode>-<ts>.log`」与 `status.sh` 拒绝 `(临时日志，未保存)` 保持不变；`LOG_NAME` 与结果记录的 `platform=` 值（`f405`/`f407`/`h743`）也保持不变，`results.jsonl` 历史行可继续解析。

### 4.3 映射表（交付物 3）

| 芯片名（`--chip`） | 别名 | 探针芯片（probe-rs） | Platform Feature | Board Feature | 目标 | 允许的模式 | 说明 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `f405` | `stm32f405` | `STM32F405RG` | `platform-stm32f405`（隐含 `platform-stm32f4`） | `board-kestrel-f405` | `thumbv7em-none-eabihf` | demo / selftest / realtime / neg / iwdg-neg / app | 当前接入板；Flash 1024 KiB |
| `f407` | `stm32f407` | `STM32F407VE` | `platform-stm32f407`（隐含 `platform-stm32f4`） | `board-kestrel-f405` | `thumbv7em-none-eabihf` | demo / selftest / realtime / neg / app | Flash 512 KiB；`--iwdg-neg` 目前仅 F405（`iwdg_test` 门控）→ 拒绝 |
| `h743` | `stm32h743` | `STM32H743ZI` | `platform-stm32h743` | —（无已验证 Board） | `thumbv7em-none-eabihf` | demo / selftest / realtime / neg | `--app` 明确拒绝（现状一致） |

> 注：`--iwdg-neg` 目前由 `iwdg_test` 模块（`#[cfg(all(arch-armv7m, platform-stm32f405))]`）提供 → 表里显式写「仅 f405 允许」，`--chip f407 --iwdg-neg` 应在脚本层就给出明确错误（现状是交给 cargo 编译失败）。

---

## 5. P-17 设计：Selftest 拆分（仅搬迁）

### 5.1 现状结构（`src/selftest.rs`，7 609 行；`tally.check(` 调用点 **124** 处）

| 行段 | 内容 | 行数 |
| --- | --- | --- |
| 1–633 | 模块文档、栈/队列/静态量/常量（12 个自测任务、信号量、互斥锁、原子计数） | ~633 |
| 634–1075 | 任务入口函数（`pre_hi_entry`、`pi_lo_entry`、`unpriv_entry` …） | ~442 |
| 1076–1108 | `Tally`（`passed`/`total` + `check()` 打印）与 `wait_result()` | ~33 |
| 1109–3670 | 26 个顶层 `check_*`（15 个归 core、3 个归 HAL mock、8 个归 F4 平台；合计 62 个 `check*` = 26 + m2 8 + m3 3 + m34 9 + m34d 16） | ~2 562 |
| 3671–4600 | `orch_entry`（编排 + **28 处内联 `tally.check`** + 调用各 `check_*`） | ~930 |
| 4606–4680 | `pub fn start()`（注册 12 任务、MPU 布区） | ~75 |
| 4690–5545 | `mod m2`（IRQ/EXTI、Timer、UART 中断、SPI/DMA、I2C、DMA、生命周期、并发） | ~856 |
| 5546–5847 | `mod m3`（UART 帧、阻塞读、DMA 错误） | ~302 |
| 5848–6293 | `mod m34`（Driver 基础设施：**6 个 mock** + **1 个 Board** + **2 个实机**） | ~446 |
| 6294–7609 | `mod m34d`（DPS310：`stub` 桩 + 15 个 mock/算法 + 1 个实机 `check_dps310_hw`） | ~1 316 |

### 5.2 拆分前后对照表（交付物 4：函数级，全部 62 个 `check*` + 4 个 `mod`）

**目标文件与行数估算**（按现文件函数段统计，含注释/空行；实施后以实际 `wc -l` 为准）

| 目标文件 | 内容 | 估算行数 | `tally.check` 调用点 |
| --- | --- | --- | --- |
| `selftest/mod.rs` | 文档、静态量/栈/队列、任务入口、`Tally`/`wait_result`、`orch_entry`、`start()`、`mod` 声明与再导出 | ~2 900 | 29（`orch_entry` 内联 28 + `nvic_dummy_handler` 1） |
| `selftest/core_checks.rs` | 通用基础测试（内核/API，含 ARM 专属门控）——**裁决 C2：命名 `core_checks.rs`，避免与 `no_std` 的 `core` crate 同名** | ~1 230 | 17 |
| `selftest/hal_mock.rs` | HAL mock（`check_hal_mock`/`check_hal_ownership`/`check_m3_hal_block` + `m34` 的 6 个 mock + `m34d` 的 15 个 mock + `stub` 桩） | ~1 700 | 41 |
| `selftest/platform_f4.rs` | F4 平台实机（`check_hal_stm32f4`/`check_dma_mem2mem`/`check_i2c`/`check_spi`/`check_uart`/`check_gpio_nvic`/`check_clock_tree`/`check_iwdg_feed` + `m2` 全部 + `m3` 全部 + `m34` 的 2 个实机） | ~2 100 | 35 |
| `selftest/board_f405.rs` | F405 板级（`m34::check_board_devices` + `m34d::check_dps310_hw`） | ~210 | 2 |

> **裁决 C1：本期不创建 `selftest/platform_h7.rs`**（没有 H743 专属自测，空文件无价值）。H743 相关位置留在 `mod.rs` 顶部注释：将来新增 H743 专属断言时再建该文件。故本轮目标文件 = `mod.rs` / `core_checks.rs` / `hal_mock.rs` / `platform_f4.rs` / `board_f405.rs` 共 **5 个**。

> 调用点合计 29+17+41+35+2 = **124**，与全文件实测的 `tally.check(` 调用点数一致（`grep -c` 口径）。「估算行数」按现文件函数段统计（含注释/空行，段界有 ±几行误差），实施后以实际 `wc -l` 为准。

**逐函数归属（节选，完整表见实施时提交前的脚本对照）**

| 现位置 | 函数 | 行 | `tally.check` | 现 cfg 门控 | 新文件 |
| --- | --- | --- | --- | --- | --- |
| 1109 | `check_task_stats` | T28 任务统计 | 1 | 无 | `core_checks.rs` |
| 1188 | `check_task_delete` | T29 | 1 | 无 | `core_checks.rs` |
| 1293 | `check_stack_classes` | T30 | 1 | 无 | `core_checks.rs` |
| 1430 | `check_notifications` | T31 | 1 | 无 | `core_checks.rs` |
| 1557 | `check_recursive_and_timeout` | T32 | 1 | 无 | `core_checks.rs` |
| 1661 | `check_software_timers` | T33 | 1 | 无 | `core_checks.rs` |
| 1766 | `check_cpu_time` | T34 | 1 | 无 | `core_checks.rs` |
| 1856 | `check_fpu_context` | T35 | 1 | `arch-armv7m` | `core_checks.rs` |
| 1909 | `check_tickless` | T36 | 1 | `arch-armv7m` | `core_checks.rs` |
| 1944 | `check_task_stack_guard` | T37 | 1 | `arch-armv7m` | `core_checks.rs` |
| 2002 | `check_tick_load` | T38 | 1 | `arch-armv7m` | `core_checks.rs` |
| 2032 | `check_m3_kernel` | M3-2 | 3 | 无 | `core_checks.rs` |
| 3472 | `check_task_terminate` | T39 | 1 | `arch-armv7m` | `core_checks.rs` |
| 3595 | `check_unprivileged_app` | T40 | 1 | `arch-armv7m` | `core_checks.rs` |
| 3653 | `check_clock_spec_validation` | S1 时钟校验 | 1 | 无 | `core_checks.rs` |
| 2137 | `check_m3_hal_block` | M3-3 等待语义 | 1 | `hal` | `hal_mock.rs` |
| 2274 | `check_hal_mock` | HAL mock 门面（含 Board 段） | 1 | `hal` | `hal_mock.rs` |
| 2894 | `check_hal_ownership` | M1.2 所有权（返回 bool） | 0（由 `check_hal_mock` 汇总） | `hal` | `hal_mock.rs` |
| 2228 | `check_iwdg_feed` | H10 正向 | 1 | `arch-armv7m` + `platform-stm32f405` | `platform_f4.rs` |
| 2546 | `check_hal_stm32f4` | 阶段 2 HAL 实机 | 1 | `hal` + `arch` + 家族 | `platform_f4.rs` |
| 3042–3471 | `check_dma_mem2mem` / `check_i2c` / `check_spi` / `check_uart` / `check_gpio_nvic` / `check_clock_tree` | H1–H9 | 2/2/3/3/1/1 | 家族（`check_uart` 仅 F405） | `platform_f4.rs` |
| 4690–5545 | `mod m2`（8 个 `check_*` + 6 个辅助） | M2 实机 | 12 | `hal` + `arch` + 家族 | `platform_f4.rs` |
| 5546–5847 | `mod m3`（3 个 `check_*`） | M3-3 实机 | 7 | `hal` + `arch` + 家族 | `platform_f4.rs` |
| 5902–6167 | `m34::check_lock_timeout` / `shared_slot` / `device_health` / `spi_cs_orphan` / `spi_lock_timeout` / `i2c_recover` | M3-4-C mock | 8 | `hal`（模块级） | `hal_mock.rs` |
| 6168 | `m34::check_board_devices` | 器件表 | 1 | `board-kestrel-f405` | `board_f405.rs` |
| 6213/6251 | `m34::check_i2c_recover_hw` / `check_spi_cs_orphan_hw` | M3-4-C 实机 | 2/1 | `arch` + 家族 | `platform_f4.rs` |
| 6534–7446 | `m34d::check_*`（15 个 mock/算法）+ `stub` 桩 | DPS310 | 27 | `hal`（模块级） | `hal_mock.rs` |
| 7447 | `m34d::check_dps310_hw` | DPS310 实机 | 1 | `arch` + 家族 | `board_f405.rs` |

### 5.3 搬迁规则（保证「名称/数量/顺序/统计」零变化）

1. **只移动函数定义，不动 `orch_entry` 的调用序列**：`orch_entry` 里的 `check_*` 调用行**逐字保留**（顺序 = 输出顺序）。
2. **`mod.rs` 用再导出把旧名字留在原地**：`pub(super) use core_checks::check_task_stats; …`（或把 5 个子模块用 `use …::*;` 全部再导出），这样 `orch_entry` 一行都不用改；Rust 只按定义位置看 `cfg`，因此**每个函数的原有 `#[cfg(...)]` 必须原样贴在函数上**，不能只留在 `mod` 声明上（否则 QEMU/RISC-V 构建会多/少断言）。
3. **`Tally` 与 `wait_result` 保持唯一实现**（`mod.rs`），子模块 `use super::{Tally, wait_result};` —— 统计逻辑一字不改。
4. **`static` 全部留在 `mod.rs`**（栈/队列/信号量/锁/原子量），子模块引用 `super::*`；`#[cfg_attr(..., link_section = ".ccmram")]` 的静态量原样保留。
5. **`m34`/`m34d` 的 `mod` 级 `use` 列表**（`crate::hal::mock::…`、`crate::drivers::official::dps310::…`）随函数拆到两个文件：mock 侧 import 去 `hal_mock.rs`，实机侧 import 去 `platform_f4.rs`/`board_f405.rs`；`m34d::stub` 与 mock 断言**一起**去 `hal_mock.rs`（实机断言只用真 I2C，不用桩）。
6. **`cfg` 门控**：模块声明与函数上的 cfg 双重保留（更严格、不宽松）；`platform_f4.rs` 整体 `#[cfg(platform-stm32f4)]`（QEMU/RISC-V 构建完全不计入），`board_f405.rs` 整体 `#[cfg(feature="board-kestrel-f405")]`，`core_checks.rs`/`hal_mock.rs` 只靠函数级 cfg（双 ISA 需要它们）。
7. **不删除任何重复测试**：`tally.check(` 调用点 124 处 / 不同断言名 92 个；重名的 23 个名字都是**互斥分支**（提前失败 `false` + 最终判定，例如 `m7.dma_mem2mem` 在 `:3061` 与 `:3093`，`m34d.reset` 在 `:7354` 与 `:7384`），同一次构建只会执行其中一个，**不是重复测试**。另有个别断言名跨构建目标复用（如 `m7.*` 在 QEMU 与实机同名），也非重复。审计结论：**无重复断言**；实施完成后用「前后执行清单逐行 diff」（QEMU ARM 本次实际执行 67 条）再确认一次。

### 5.4 验证方案（实施阶段执行；通过判据写死）

| 动作 | 判据 |
| --- | --- |
| 拆分前采集**测试清单**：`KESTREL_NO_RECORD=1 ./run.sh --check --selftest`，抽出所有 `[通过]/[失败]` 行 + 汇总行（67 项） | 存为拆分前清单（不入库也可以，临时文件） |
| 拆分后同命令 | **逐行完全一致**（名称、顺序、总数 67/67）；差异 = 失败 |
| `cargo check` **14** 条合法组合（§3.1 L1–L14）+ **9** 条非法组合（§3.2 B1–B9） | 合法全 `rc=0`；非法全 `rc=101` 且第一行 `error:` 为预期文案 |
| 纯度检查 | `./run.sh --check` 4 项 OK（`run.sh`/`status.sh` 未引用 `src/selftest.rs` 路径，已核实，无脚本要改） |
| RISC-V | 仅编译（`arch-riscv32,platform-qemu-virt-riscv32,selftest`），执行 `./run.sh --arch riscv --selftest` 仅在 reviewer 要求时（规则 9：本次不改内核语义） |
| `hw.sh` 兼容性 | `bash -n`；`--chip f405/f407/h743` help/解析/拒绝路径；`--app` + h743 仍 `exit 2`；`--iwdg-neg` + f407 新增明确拒绝 |
| `chip-map.sh --verify` | 通过（表里 feature 全在 `Cargo.toml`，且 `Cargo.toml` 的 `platform-*` 全在表里） |

---

## 6. 与任务书建议结构的冲突（已报告并已获裁决，见 §7）

| # | 冲突 | 事实（源码依据） | 裁决 |
| --- | --- | --- | --- |
| **C1** | `platform_h7.rs` 会是**空模块** | 全仓 `selftest.rs` 里没有一条 `cfg(feature = "platform-stm32h743")` 的断言（这类 cfg 只出现 f405/f407/arch/hal/board）；H743 自测走的是通用 ARM 断言（40/40） | **本期不创建**（空文件无实际价值；将来加 H743 专属断言时再建） |
| **C2** | 任务书建议的 `core.rs` 与 `no_std` 的 `core` crate **同名** | `src/selftest.rs` 及其子模块大量使用 `core::sync::atomic::…`；`mod core` 会遮蔽 `core` 路径 | **改名 `core_checks.rs`** |
| **C3** | `m2/m3/m34/m34d` 按 mock/hw **交叉**分布，拆分不是「整模块搬家」而是「按函数拆」 | `m34`：6 个 mock（`hal` 门控）+ 1 个 Board（`board-kestrel-f405`）+ 2 个实机（`arch`+家族）；`m34d`：15 个 mock + `stub` 桩 + 1 个实机 | **接受按函数拆**（按测试实际归属迁移，不为保留原模块边界制造错误结构） |
| **C4** | `check_uart`（H6）与 `check_iwdg_feed`（H10）是 **F405 专属**，不是「F4 家族」 | `selftest.rs:3247/2227` 门控为 `all(arch-armv7m, platform-stm32f405)` | **接受**：归 `platform_f4.rs`，但**必须原样保留芯片级 `cfg` 门控**，不得扩大到整个 F4 家族 |
| **C5** | `check_hal_stm32f4` 的 `tally.check` 在 `selftest.rs:2881`（按函数段切分时显示 0 是段界问题，实际 1 处） | 已核对 `selftest.rs:2881` | 归属 `platform_f4.rs`，不涉及行为 |
| **C6** | `bmp388` 目录 | 用户正在写 `drivers/official/bmp388/{regs.rs,calibration.rs}`，**未被任何已跟踪文件引用**（`git grep bmp388` 只命中 `STATUS.md` 与本报告）；`drivers/mod.rs` 未声明它 | 本轮**不触碰**；不进入编译；若用户后续把它加入 `drivers/official/mod.rs`，需重跑 S2 编译矩阵 |

---

## 7. 评审裁决记录（2026-12-25，已生效 —— **设计已批准，未授权改源码**）

| # | 问题 | 裁决 | 理由／约束 |
| --- | --- | --- | --- |
| Q1 | `platform_h7.rs` 本期是否创建 | **不创建** | 没有 H743 专属自测，空文件没有实际价值 |
| Q2 | `core.rs` 命名 | **改 `core_checks.rs`** | 避免与 Rust 的 `core` crate 混淆，提高可读性 |
| Q3 | `m34`/`m34d` 拆分粒度 | **接受按函数拆分** | 按测试实际归属迁移，不为保留原模块边界制造错误结构 |
| Q4 | `check_uart`（H6）/`check_iwdg_feed`（H10）归属 | **接受**（→ `platform_f4.rs`） | **但必须原样保留芯片级 `cfg` 门控**，不得扩大到整个 F4 家族 |
| Q5 | `chip-map.sh --verify` 接入 `status.sh --check` 第 5 条门禁 | **批准接入** | ① `--verify` **只读**，不得修改任何文件；② **双向**核对芯片映射与 `Cargo.toml` feature，非法或缺失映射必须返回**非零**退出码；③ **不得破坏现有 4 条门禁**及历史证据检查逻辑（AUTOGEN 快照 / 不写死数量 / 链接与证据路径 / results 与日志） |

**评审附带的实施前约束（实施阶段逐条核对）**：

1. S2 仍严格限定为 **P-02、P-16、P-17**。
2. **不碰 BMP388**；**不提前实施 S3–S5**。
3. Selftest 拆分必须保持 **测试名称、执行顺序、断言数量、统计结果、cfg 行为**一致（判据：拆分前后 QEMU ARM 执行清单逐行 diff + 67/67）。
4. **不得以 QEMU 结果替代实机验证**：本轮仍无探针（`probe-rs list` 空），F405/F407/H743 实机项一律标 `NOT VERIFIED`。
5. **本次裁决只批准设计调整，不代表授权开始修改源码**。

---

## 8. 风险与回滚

| 风险 | 等级 | 缓解 |
| --- | --- | --- |
| 家族 feature 被写进互斥表 → 合法 F405 构建立刻失败 | **高** | §2.2 规则 1 写进实施检查单；L1/L4 作为回归第一道 |
| 家族 feature 单独构建漏成次生错误（B4） | 中 | 新增 `compile_error!` + `build.rs` `panic!`，并把它列入非法矩阵 |
| `build.rs` 选错 `memory.x`（F405/F407 都是家族） | 中 | 保持按芯片 feature 分支；加家族已开、芯片未选的 panic；L1/L4 编译后用 `-Z` 或 `cargo rustc -- --print` 不现实 → 改为审查 `build.rs` 分支顺序 + 现有 `link/<chip>/memory.x` 不被修改 |
| selftest 拆分改变断言集合（cfg 漏贴） | **高** | 每函数 cfg 原样保留 + 前后测试清单逐行 diff（67 行）+ QEMU ARM 67/67 |
| 拆分时 `Tally`/静态量可见性变化 → 编译错误或统计被改 | 中 | 静态量/Tally 一律留 `mod.rs`；子模块 `use super::*`；不改 `Tally::check` |
| `hw.sh` 映射重构改变既有参数行为 | 中 | 参数集逐项列在 §4.2；`bash -n` + 每种 chip/mode 组合 smoke（不烧录，`--build-only` 或只跑解析路径） |
| `bmp388` 正在编写，误编译进构建 | 低（当前） | 未被 `mod` 引用，不进编译；S2 不触碰该目录；收益：即便它编译失败也不影响本轮 |
| 引入 `--verify` 第 5 条门禁后误报或误伤前 4 条 | 低 | 只**追加**一条独立门禁（§7 Q5 约束③）：只读、不改文件、双向核对、非零退出；前 4 条判定与输出保持原样；失败信息指出缺哪个 feature |

**回滚**：P-02 是 `Cargo.toml` 3 行 + 36 处 cfg 替换；P-16 是 `hw.sh` 一段 + 新文件 `chip-map.sh`；P-17 是把 5 个文件的内容**原样**搬回 `selftest.rs`（无逻辑改动）。三者互相独立，可单独 revert；回滚后行为 = 基线 `3dd3f32`。无数据/链接脚本/内核改动，无迁移脚本。

---

## 9. 实施顺序（已按裁决调整，**待单独实施授权后才动代码**）

1. 建 `chip-map.sh`（表 + `--verify` 只读双向核对）+ `hw.sh` 改为查表（先做，最小依赖）。
2. `Cargo.toml` 加家族特征 → `platform/mod.rs`/`console.rs`/`lib.rs`/`hal/mod.rs`/`rtt.rs`/`iwdg_test.rs`/`boards/kestrel_f405/mod.rs`/`config.rs`/`selftest.rs` 家族替换 → `build.rs` 家族保护（**`check_uart`/`check_iwdg_feed` 的 F405 专属 cfg 原样保留**，裁决 Q4）。
3. 跑 14 个合法 + 9 个非法组合（§3），存日志。
4. 拆分 selftest（**裁决 C1：不建 `platform_h7.rs`**）：先采集 QEMU ARM 测试清单 → 搬 `core_checks.rs`/`hal_mock.rs`/`platform_f4.rs`/`board_f405.rs`（按裁决 C3 逐函数归属）→ `mod.rs` 再导出 → 重跑清单 diff。
5. 跑纯度检查、`chip-map.sh --verify`、`status.sh --check`（前 4 条判据不变 + 新第 5 条通过）。
6. 写报告（改动/验证/风险/回滚/Git commit）→ **停下等架构评审**。

---

## 10. 本轮交付物对应

| 任务书交付物 | 本文件位置 |
| --- | --- |
| 1. Feature 依赖关系图 | §2.1 |
| 2. 合法与非法组合矩阵 | §3.1 / §3.2 |
| 3. 芯片构建映射表 | §4.3（+ §4.2 单一映射实现方案） |
| 4. Selftest 拆分前后对照表 | §5.2（62 个 `check*` + 4 个 `mod` 全量归属；`tally.check` 124 调用点分布；裁决后目标文件 5 个） |
| 5. 编译及回归测试结果 | §0 现状基线（S1 `416e79f`：10 组合 rc=0、QEMU ARM 67/67、RISC-V 36/36）+ §5.4 / §9 的**待执行**判据（设计阶段未改代码，本轮无新编译结果；**实机一律 `NOT VERIFIED`**） |
| 6. Git diff、风险和回滚方案 | §2.3（预期 diff 规模）、§8（风险 + 回滚）；本轮实际 diff：**无源码改动**（仅本设计文档） |

---

## 11. 本轮范围声明（对照评审约束）

- 本轮只做**设计书修订**（把 C1–C4 与 Q5 裁决、三条 `--verify` 约束、实施前约束写入本文件），**未修改任何源码、脚本、`Cargo.toml`**。
- **未触碰** `drivers/official/bmp388/`、`docs/evidence/results.jsonl`（用户本地 9 条无日志记录保持原样）、`.vscode/`、`C测试外设/`。
- **未实施** S3–S5；**未提交、未推送、未合并**（设计已批准，源码实施等待单独授权）。
- 设计书目标物只有 5 个文件：`selftest/{mod,core_checks,hal_mock,platform_f4,board_f405}.rs`（无 `platform_h7.rs`）。
