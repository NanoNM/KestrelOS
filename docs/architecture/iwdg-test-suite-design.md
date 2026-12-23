# IWDG 正负向测试体系重构 — 阶段 B 设计

> 日期：2026-12-23 ｜ 状态：设计（阶段 C/D 实施依据）｜ 目标平台：STM32F405
> 依据：任务书 §6/§7/§10 与阶段 A 审计（`iwdg-test-suite-audit.md`）。

## 1. 跨复位测试状态

### 1.1 存储位置：`.uninit`（cortex-m-rt NOLOAD 段）

| 候选 | 结论 |
| --- | --- |
| RTC 备份寄存器（`RTC_BKPxR`） | **不选**：仓库没有任何 RTC/备份域/PWR 代码；写需开 PWR 时钟 + `PWR_CR.DBP`，读还需确认接口时钟/备份域状态；引入新的初始化顺序与平台代码，且"断电也保留"反而更容易让旧数据被误认（仍需魔数+校验） |
| `.uninit`（本方案） | **选**：cortex-m-rt `link.x` 收集 `*(.uninit)`，**NOLOAD、启动不清零**；F405 map 现为 `0x2001dd34`（`.bss` 之后、`RAM` 顶端前），只被本测试占用；旧 `IWDG_MARKER` 已在该段多次实机验证跨 IWDG 复位保留；不需要任何外设/时钟初始化 |

**不能假设普通全局变量跨复位保存**：`.bss` 每次启动被清零、`.data` 每次启动被重灌初值，都不行。

### 1.2 标记结构

```rust
#[repr(C)]
struct IwdgTestMarker {
    magic: u32,       // 0x4957_4447 = "IWDG"（ASCII 便于肉眼/日志辨认）
    version: u16,     // 结构版本，当前 2（旧 selftest 的魔数 0x49574447 + 无版本格式不再被接受）
    test_id: u16,     // 0=无 1=正向喂狗 2=负向(停喂→硬件复位)
    phase: u32,       // 0=IDLE 1=ARMED（已武装、等待/正在等待硬件复位）
    sequence: u32,    // 每次武装自增（区分不同测试轮次；回绕）
    checksum: u32,    // 对前 5 个字段的 FNV-1a（32 位）
}
```

- 写入顺序：先写 `magic..sequence`，再写 `checksum`（让"校验和有效"蕴含前 5 字段已写），读回校验。
- 读取判定：`magic == MAGIC && version == VERSION && checksum == FNV(fields)`，否则视为**无效/陈旧**
  并清空（RAM 冷上电是随机值，靠这三重判定避免误触发负向恢复分支）。
- 用 volatile 读写（`UnsafeCell` + `read_volatile/write_volatile`），不使用 atomic：
  写入/读取都在单核、无并发（阶段 C/D 的测试流程不在中断里操作标记）。

### 1.3 生命周期

- **正向**（常规 selftest，最后一条断言 `m7.iwdg_feed`）：
  1. 若启动时标记为 `test_id=FEED && phase=ARMED` → 说明**上一次正向测试期间发生了复位**（喂狗没保住）
     → 报 FAIL（`unexpected_reset=true`），清标记，**本次不再启动 IWDG**（避免再次复位、让 selftest 能打印失败结论）；
  2. 否则：清复位标志 → 写标记（FEED/ARMED，sequence+1）→ 读回校验 → `iwdg::start(Div32, RLR=100)`（≈101 ms）
     → 在 ≈200 ms 窗口内每 ≈40 ms `reload()` 一次（用 DWT 周期计时）→ 验证 `reset_flags()==0`（无新的复位标志）
     且全程未重启 → 清标记为 IDLE → 记断言通过。
  3. **启动后 IWDG 不可软件停止**：正向测试是 selftest 的最后一条断言；selftest 打印结论后不走 `halt()`，
     而是进入"喂狗保活"循环（`reload()` + 自旋）。取证脚本看到结论即结束 attach；芯片保持运行到下次
     复位/重烧。这同时把"正常运行时喂狗可靠"变成可观察行为（掉一次喂狗就会看到复位）。
- **负向**（独立固件模式，feature `iwdg-negative`，不进常规 selftest）：
  - 启动读标记：
    - 标记有效且 `test_id=NEG && phase=ARMED` → **Phase 2 验证**：
      `reset_cause() == IndependentWatchdog` 且 `RCC_CSR.IWDGRSTF` 置位 且标记仍完整；
      记录 `flags`、`raw_csr`；随后 `clear_reset_flags()`（读回 0）并清标记（**成功与否都清**，便于下次重跑）；
      打印 `IWDG_NEG_RESULT: PASS|FAIL(<原因>)` 后停机；
      **标记存在但无 IWDG 复位标志 → FAIL**（任务书 §7：不得推断成功）。若复位原因是 SFT/WWDG/BOR/PIN/POR
      也按 FAIL 记录并打印实际 `cause`。
    - 标记无效/陈旧（或为正向标记）→ **Phase 1**：打印破坏性提示与 `IWDG_NEG_PHASE1_ARMED`；
      写标记（NEG/ARMED，sequence+1）并读回校验（失败 → `IWDG_NEG_RESULT: FAIL(marker)` 停机，不启动 IWDG）；
      记录 `flags_before`（供诊断）→ `iwdg::start(Div32, RLR=100)` → 读回 `RLR/PR/SR` 诊断 →
      **不再调用 `reload()`、不调 `software_reset()`、不触发 panic/fail_fast** → 自旋等 IWDG 硬件复位。
  - 负向固件**不跑**常规 selftest 断言，避免引入其他复位源/长时间运行。
- 复位源隔离：Phase 1 期间唯一可能的复位源是 IWDG（无其他看门狗、无 `software_reset`、无异常路径打印）。

## 2. 复位原因识别接口（Platform 层，复用现有）

- `crate::platform::stm32f4::iwdg` 已提供：`reset_flags()`、`reset_cause()`、`clear_reset_flags()`、`raw_csr()`、
  `software_reset()`；阶段 C 只把复位标志位常量公开（`CSR_IWDGRSTF` 等），**在清标志之前**由 Phase 2 读取并记录。
- 判定顺序（任务书 §7）：**有效测试标记 ∧ IWDG 复位标志**，二者缺一即 FAIL；不从标记推断复位原因。

## 3. 模块与职责（任务书 §10）

| 层 | 本次内容 |
| --- | --- |
| Kernel | 无改动（不碰 IWDG/RCC） |
| HAL | 无改动（现有 `iwdg` 驱动接口够用，不重复加抽象） |
| Platform | `src/platform/stm32f4/iwdg.rs`：公开复位标志位常量；其余复用 |
| Board | 无改动（板级不承载测试流程） |
| Hardware Test | 新 `src/iwdg_test.rs`：标记读写/校验、`check_iwdg_feed`（正向）、`negative_main`（负向 Phase1/2）、`keepalive`（结论后喂狗保活） |
| Host | `scripts/hw.sh` 新增 `--iwdg-neg` 模式（独立测试流程与判定） |

## 4. 主机流程与判定（`scripts/hw.sh --iwdg-neg`）

1. 构建：`--no-default-features --features platform-stm32f405,hal,board-kestrel-f405,iwdg-negative`；
2. 烧录 → 复位 → attach 抓日志（复用 selftest 的"没拿到结论行就重连、最多 3 次尝试"逻辑，每次尝试分段）；
3. 判定：
   - 日志含 `IWDG_NEG_RESULT: PASS` → PASS；
   - 含 `IWDG_NEG_RESULT: FAIL(...)` → FAIL；
   - 只有 Phase 1（`IWDG_NEG_PHASE1_ARMED`）没有任何 Phase 2 结论行 → **INCONCLUSIVE**（设备未重启/未重连），
     **不以"调试器断连"当作复位成功**；
   - 连 Phase 1 都没抓到 → INCONCLUSIVE；
4. `status.sh --record mode=iwdg-neg result=PASS|FAIL|INCONCLUSIVE`；日志按 `f405-release-iwdg-neg-<日期>.log` 保存。

## 5. 三轮连续自测（任务书 §16）

- 用**同一份固件**连续 `./scripts/hw.sh --chip f405 --selftest` 三次，日志分别保存
  `docs/evidence/f405-selftest-round1.log` / `round2` / `round3`；
- 三轮各自必须出现「自测结论：全部通过」与完整断言计数；任意一轮无结论行/有失败 → 三轮验收不通过；
- 与负向测试**分别**记录（负向通过不能替代三轮，三轮通过不能替代负向）。

## 6. 风险与边界

- 正向测试启动 IWDG 后，selftest 结论之后固件不再停机而是持续喂狗（否则会被复位）；这是 IWDG 的
  硬约束（启动后不能软件关闭）——取证脚本看到结论即结束，不依赖固件停机。
- 负向固件在 IWDG 复位的瞬间会失去调试器会话（KI-037 同源自复位场景）；由 `hw.sh` 的重连机制处理，
  **判定只认 Phase 2 打印的 `IWDG_NEG_RESULT`**，不把会话丢失当作通过。
- 正向窗口（≈200 ms）依赖 LSI 频率（32 kHz 典型，数据手册范围宽）；按最坏情况（LSI 更快 → 更短超时）
  设计喂狗周期（≈40 ms < 101 ms×最坏系数），F405 实测通过后再写进证据。
- 不改写任何历史证据与 KI-037 状态。

## 7. 实施与实机验收（阶段 C/D/E，2026-12-23）

| 阶段 | 提交 | 内容 |
| --- | --- | --- |
| C | `4df6fd8` | `src/iwdg_test.rs`（标记 + `run_positive`/`positive_ok`/`keepalive`）、`selftest` 删除旧 `check_iwdg` 与 `IWDG_MARKER`、正向断言改名 `m7.iwdg_feed` 并移到**最后**、结论后喂狗保活；`iwdg::CSR_IWDGRSTF` 公开 |
| D | `74febe3` | feature `iwdg-negative` + `runtime::boot` 分发 + `negative_main/arm_and_wait/verify_after_reset`；`scripts/hw.sh --iwdg-neg`（判定 PASS/FAIL/INCONCLUSIVE、日志分段、`mode=iwdg-neg` 自动记录） |
| E-1 | `87e0f20` | Phase 1 启动 IWDG 前加 `IWDG_NEG_PHASE1_WRITE` + ≈2 s 观察窗口（首次负向实机运行 attach 晚于复位，只抓到 Phase 2） |
| E-2 | `cdab16b` | 证据提交：三轮 selftest 日志 + 负向测试日志 + `results.jsonl` + `STATUS.md` |

实机验收结果（F405，同一固件 `87e0f20`）：

- **三轮连续常规 selftest**：`f405-selftest-round1/2/3.log` 均 `64/64 通过` / `自测结论：全部通过`，
  单次启动无复位；`[diag] iwdg_feed started=true expect_timeout_ms~101 feeds=5 survived_ms=200
  unexpected_reset=false reset_flags=0x00000000 no_new_reset=true marker_ok=true rlr_rb=100 pr_rb=3 ok=true`。
- **独立负向测试**：`f405-iwdg-neg-2026-12-23.log` 抓到
  `IWDG_NEG_PHASE1_WRITE marked=true seq=1` → `IWDG_NEG_PHASE1_ARMED marked=true started=true …` →
  会话在复位瞬间丢失（KI-037 签名）→ `hw.sh` 试图 2 attach 重连 →
  `IWDG_NEG_PHASE2 seq=1 reset_flags=0x24000000 raw_csr=0x24000000 cause=IndependentWatchdog
  iwdg_flag=true marker_ok=true cleared=true flags_cleared=true` → `IWDG_NEG_RESULT: PASS`。
- 回归：QEMU ARM 45/45、RISC-V 35/35（F405 专属断言不在其中）；`scripts/status.sh --check` 四项全过。

结论：验收标准（任务书 §13）逐条满足——正向（启动/喂狗/无意外复位/有日志）、负向（真停喂/真 IWDG 复位/
复位后识别 IWDG 标志/标记正确/无软件模拟/结论可追溯）、回归（selftest 不回归、QEMU 不受影响、无 RAM 布局冲突、
status 检查通过）。
