# IWDG 正负向测试体系重构 — 阶段 A 现状审计

> 日期：2026-12-23 ｜ 状态：审计（只读，不改代码）｜ 目标平台：STM32F405
> 依据：用户任务书《KestrelOS IWDG 正负向测试体系重构设计书》§14 阶段 A。

## 1. 现有 IWDG 测试（`src/selftest.rs::check_iwdg`）

- 位置：`src/selftest.rs`（`#[cfg(all(feature = "arch-armv7m", feature = "platform-stm32f405"))]`）。
- 断言名：`m7.iwdg_reset_and_cause`（F405 selftest 计数里的 1 条）。
- 结构：**一个函数里同时做正/负两件事，靠"第一次启动 / 第二次启动"分支**：
  - 第一次启动（`IWDG_MARKER != MAGIC`）：写 `.uninit` 魔数 → `iwdg::start(Div32, 100)`（约 101 ms 超时）
    → 忙等喂狗 5 次、每次约 40 ms（总约 200 ms > 超时）→ 打印 `iwdg boot=first …` → **停止喂狗并自旋**
    → 等 IWDG 硬件复位（本次启动到此中断，**不会打印任何结论**）；
  - 第二次启动（`IWDG_MARKER == MAGIC`）：断言 `reset_cause() == IndependentWatchdog` 且
    `RCC_CSR.IWDGRSTF` 置位 → 清魔数 → `clear_reset_flags()` → 读回 0 → 打印 `iwdg boot=after_reset …`，
    并把它记作 1 条 selftest 断言；其余断言继续跑完并打印 `自测结果 N/N`。
- 跨复位标记：`static IWDG_MARKER: AtomicU32` + `#[unsafe(link_section = ".uninit")]`（`src/selftest.rs`）。
- 与任务书问题的对应：正/负耦合（一个函数两种语义）、预期复位打断常规 selftest（**每次 selftest
  都会让芯片复位一次**，日志变成两段启动）、复位前后靠 `boot=first/after_reset` 衔接、
  难单独判断负向是否真的触发硬件复位、取证脚本只能把"无结论行"当成失败或瞬态（KI-037 的现场之一）。

## 2. Platform：IWDG 与复位原因（`src/platform/stm32f4/iwdg.rs`，H10/H11）

- IWDG：`start(Prescaler, reload)`（`KR=0xCCCC` 启动 → `0x5555` 解锁 → `PR`/`RLR` → 等 `PVU/RVU` → `0xAAAA` 重载）、
  `reload()`、`status()`、`reload_value()`、`prescaler_code()`、`timeout_ms(pr, rlr)`、`LSI_HZ = 32_000`（未校准，±40% 数据手册范围）。
  `Prescaler::{Div4..Div256}`；`start` 拒绝 `reload == 0 || > 0xFFF`。
- 复位原因：`reset_flags()`（`RCC_CSR & 0xFE00_0000`：`BORRSTF 25 / PINRSTF 26 / PORRSTF 27 /
  SFTRSTF 28 / IWDGRSTF 29 / WWDGRSTF 30 / LPWRRSTF 31`）、`reset_cause() -> ResetCause`（优先级
  IWDG > WWDG > SFT > LPWR > BOR > PIN > POR）、`clear_reset_flags()`（**实测 RMVF 在 bit24**）、
  `raw_csr()`、`software_reset()`（`SCB_AIRCR = 0x05FA_0004`）。
- **结论**：平台层能力已齐备（启动/喂狗/读回/超时估算/复位原因/清标志），阶段 B 的"复位原因识别接口"
  直接复用，不重复实现；只需补**复位标志位的常量公开**（`IWDGRSTF` 位号目前是私有常量，测试侧用 `1 << 29`）。

## 3. 启动流程与跨复位存储

- 启动：`src/bin/arm.rs` → `kestrel::runtime::boot()`（`src/runtime.rs`）：平台 `init()` → `timing_check()`
  → 模式分发（`app` > `selftest` > `realtime` > `demo`）→ `selftest::start()`。
- `console::exit(code)` 在真实芯片上等于 `halt()`（`cpsid i + wfi`，有调试器时忙等）。
- `.uninit` 段：由 `cortex-m-rt` 的 `link.x` 收进 `*(.uninit)`，**NOLOAD、启动不清零**；当前 map：
  `0x2001dd34`（`.bss` 之后、RAM 顶端 `0x20020000` 之前，4 字节），只有 `selftest::IWDG_MARKER` 在用。
  `IWDG_MARKER` 经 F405 实机多次验证能跨 IWDG 系统复位保留。
- **备份寄存器（RTC_BKPxR）**：仓库里**没有**任何 RTC/备份域/PWR 代码（`grep BKP|RTC|PWR_CR` 无命中），
  写备份寄存器需要开 PWR 时钟 + `PWR_CR.DBP`，读也需要确认接口时钟与备份域状态；引入它要新增平台代码与
  初始化顺序约束，收益是"power-on 也不丢"（对"防旧数据误触发"反而是缺点，仍需魔数+校验）。
- 无其他模块占用 `.uninit`。

## 4. Host 取证脚本（`scripts/hw.sh`）

- 模式：`demo`（默认）/`selftest`/`neg <case>`/`realtime`/`app`；`--build-only`/`--no-build`/`--log`/`--speed`/`--timeout`/`--under-reset`。
- selftest 判定：日志含「全部通过」或 `all checks passed` 且不含 `[失败]`/`存在失败项`/`[FAIL]`。
- KI-037 处理（2026-12-23）：selftest 模式下 attach 没拿到结论行就重连，最多 3 次，每次尝试分段写进同一日志
  （正是因为旧 `check_iwdg` 会让芯片在自测中途复位、attach 会话在复位瞬间丢失）。
- **没有**独立的 IWDG 测试模式；`--neg` 是 fail-fast 负向用例（CPU 违约），与 IWDG 复位无关。
- `scripts/status.sh --record`：`mode` 字段可自由取值（`selftest`/`neg`/`app`/…）；`--check` 要求
  `results.jsonl` 里每条非 superseded 记录的 `commit` 出现在 `STATUS.md`（数字型 result 还要出现在 STATUS 里）。

## 5. 现有证据与 KI-037 现状（不得改动）

- M3-2 60/60、M3-3 64/64 的 F405 日志里都有两段启动（`boot=first` → IWDG 复位 → `boot=after_reset`），
  这就是旧 `check_iwdg` 的产物；日志与 `results.jsonl` 是历史证据，**本次重构不改写**。
- KI-037（attach 在 IWDG 复位瞬间丢会话）状态 🟨 MITIGATED，取证侧重连已在 `scripts/hw.sh`；
  本次不改 `scripts/hw.sh` 里既有的 selftest 判定逻辑，只**新增**独立模式；KI-037 状态不因本次重构变更。

## 6. 阶段 B 直接依赖的结论（待设计文档展开）

1. 复位原因接口：复用 `iwdg::{reset_flags, reset_cause, clear_reset_flags, raw_csr}`；补公开 `CSR_IWDGRSTF` 位号常量。
2. 跨复位状态：**选 `.uninit`**（已实机验证跨 IWDG 复位保留、无 PWR/DBP 初始化耦合、启动不清零），
   结构带 `magic + version + test_id + phase + sequence + checksum`（任务书 §6 要求的版本与校验）。
3. 正/负拆分落点：正向留在 `selftest`（改名 `m7.iwdg_feed`，**放在最后一条断言之后**并配"喂狗保活"出口，
   因为 IWDG 启动后不能软件停掉）；负向做**独立固件模式**（新 feature + `hw.sh` 新模式），不进常规 selftest。
4. 无其他复位源干扰：Phase 1 只调 `iwdg::start` + `reload` 之外的写，不调 `software_reset()`、不触发
   fail_fast/panic（这些都会留下 `SFTRSTF`/异常痕迹或提前停机）。
