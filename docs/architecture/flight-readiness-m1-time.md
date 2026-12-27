# M1-2 设计说明：高精度时间系统

> 状态：**进行中**（2026-12-28 01:07）。H743 实机已验证；F407 未接线 → 实机部分 `NOT VERIFIED`。
> 所有指标注明平台/负载/采样次数/测量方法，不把「已测到的数」说成「已达标」。

## 1. 问题与现状

| 项 | 现状 | 缺口 |
| --- | --- | --- |
| 系统 Tick | `kernel::time`（1 kHz，`TickInstant` 64 位，`to_micros` 等） | 只有 1 ms 分辨率 |
| CPU 周期计数器 | `arch::armv7m::cpu::cycles()`（`DWT_CYCCNT`，H743/F4 由平台 `init()` 启动；QEMU 无） | 之前只用于测量（`tickstat`/`DwtDelay`），**没有对外的时间基** |
| 微秒单调时间 | **本轮新增 `kernel::hires`** | — |
| 周期任务执行时间/抖动 | **本轮新增 `PeriodMonitor`** | 仅自测内使用，尚未成为应用层公共 API |
| ISR→任务唤醒延迟 | **本轮新增 `hires::since_tick_micros()`**，可测 | 仅测 SysTick→任务，未测外部 IRQ→任务 |

## 2. 设计（`src/kernel/hires.rs`）

### 2.1 时间基

- 每个 SysTick 入口，在 `time::on_tick()` **之前**调用 `hires::on_tick(tick_cycles)`，
  用 seqlock（`SEQ` 奇偶）发布 `(snap_ticks, snap_cycles)`。
  `snap_ticks = ticks() + 1`（**本拍完成后的 tick 数**）。
- `micros() = snap_ticks * (1_000_000/tps) + (now_cycles - snap_cycles) * 1_000_000 / cps`
  （`cps` = 每秒周期数 = 64 000 000 on H743，168 000 000 on F407）。
- 快照过期（`delta > 2 拍`，即长时间关中断/停节拍）→ 记 `lost_sync += 1`，退化为
  `ticks * 1_000_000 / tps`，保证不回退。
- 没有周期计数器的平台（QEMU/RISC-V）不调用 `init` → `available() == false`，`micros()`
  退化为 tick 换算（毫秒粒度）。
- 上下文：任务/ISR 都可调用；无锁、常数时间（seqlock 读者重试只发生在 SysTick 写快照的
  几条指令窗口内）。

### 2.2 接口

```rust
pub fn init(cycles_per_second: u32, now_cycles: fn() -> u32)  // 平台 init 调用
pub fn available() -> bool
pub fn cycles_per_second() -> u32
pub fn on_tick(tick_cycles: u32)          // 仅架构端口 SysTick handler 调用
pub fn micros() -> u64                     // 启动以来微秒（单调）
pub fn since_tick_micros() -> u32          // 距最近一次 SysTick 快照的微秒（ISR→任务延迟）
pub fn cycles_to_us(cycles: u32) -> u32
pub fn elapsed_micros(since: u64) -> u64
pub fn lost_sync() -> u32                  // 快照过期退化次数（诊断）
```

### 2.3 周期任务统计（`PeriodMonitor`）

- `start(period_cycles, now)`、`on_wake(now_cycles) -> jitter_cycles`、`on_done(now_cycles)`、
  `report() -> PeriodReport`。
- `PeriodReport`：`count`、执行时间 `exec_{min,avg,max}_cycles`、抖动
  `jitter_{min,avg_abs,max}_cycles`（带符号）、`missed`（间隔 > 1.5 周期）。
- 第一次 `on_wake` 只建立基准（`start()` 与第一拍之间存在相位差，不计入抖动）。
- 全部原子累加，`!Copy`，可静态放置。

### 2.4 实机修正记录（2026-12-28）

- 快照的 tick 数一开始用 `ticks()`（增量前）→ 基准早一拍，`micros()` 被单调兜底钳成
  整毫秒（实机 `el_us=3000` 而不是 3025）→ 亚节拍分辨率丢失。改成 `ticks()+1` 后
  `el_us=3015 / cyc_us=3034`。
- 第一版 `on_wake` 把第一拍计进抖动 → `jitter_min = -19265 cycles(-301 µs)` 的假值；
  改成第一次只建立基准后 `jitter = -3259..3259 cycles`。

## 3. H743 实机结果（2026-12-28 01:06）

平台：XHH743（STM32H743IIT6），SYSCLK 64 MHz，tick 1 kHz，无 D-Cache/I-Cache，单任务 + 自测编排者。
构建：`platform-stm32h743,hal,board-xh-h743,selftest,m1-selftest`，**99/99 通过**。
证据：`docs/evidence/h743-m1-time-99-of-99-20261228-0106.log`。

| 指标 | 实测值 | 采样/方法 |
| --- | --- | --- |
| 微秒时间基单调性 | `samples=176 non_monotonic=0`，`el_us=3015` vs DWT `cyc_us=3034`，`diff=19 µs`（容差 80），`lost_sync=0` | 忙等 3 ms 窗口内连续采样 `micros()` |
| 1 kHz 周期任务执行时间 | `exec = 2205/2256/2254 cycles` = **34/35/35 µs**（min/avg/max） | 300 拍，任务体忙等 20 µs（`cycles` 打点） |
| 1 kHz 周期任务抖动 | `jitter = -3259 / 643 / 3259 cycles` = **-51 / +10 / +51 µs**（min/avg_abs/max），`missed=0` | 299 个有效样本（`PeriodMonitor`） |
| ISR→任务 唤醒延迟 | `samples=300 min/avg/max = 127/133/179 µs` | 任务 `sched::delay(1)` 醒来后立即读 `since_tick_micros()` |
| 节拍处理耗时（旁证） | `tickstat: last=5907 cycles(92 µs) max=11657 cycles(182 µs)`，预算 64000 cycles(1 ms)，`overruns=0` | 既有 `kernel.tick_load_measured` |
| **系统 Tick 精度** | 1500 拍：tick_us=1,500,000 vs DWT 1,499,980 → **+13 ppm**（0.0013%）；端点均在节拍边界后同一相位采样 | m1.tick_and_micro_accuracy（delay(1)×1500，DWT 周期差换算） |
| **微秒计时精度** | 1.5 s 窗口内 micros() 增量 1,500,001 µs vs DWT 1,499,980 µs → 相对误差 < 1‰（四舍五入后 0‰） | 同上 |
| 长时间无回退/溢出 | **75 s soak 通过**（见 §3.1）：75 次采样全部单调，`lost_sync=0`，跨 `DWT_CYCCNT` 32 位回绕 | `m1.hires_soak_75s`（`m1-soak` 构建） |
| F407 | **NOT VERIFIED**（板子未接线；代码路径与 H743 相同，只用 `sysclk_hz` 作 `cps`） | — |

### 3.1 75 s soak（2026-12-28 02:40 / 02:59，`m1-soak` 构建）

构建 `platform-stm32h743,hal,board-xh-h743,selftest,m1-selftest,m1-soak`，**117/117 通过**。

- 采样：每 1 s（10 × `delay(100)`）读一次 `hires::micros()`，共 75 个采样点；
  进度行 `t=15s/30s/45s/60s/75s` 均 `ticks==micros/1000`、`lost_sync=0`、`non_monotonic=0`。
- `cyccnt_wrap_compensated=1`（75 s × 64 MHz = 4.8e9 > 2^32，确实跨过一次 `DWT_CYCCNT` 回绕）。
- 判据：`samples==75 && non_mono==0 && lost_sync==0 && 73_000<=dt_ticks<=77_000 &&
  err_permille<=5 && wraps==1`。

**修复前（02:40，`docs/evidence/h743-m1-soak-117-of-117-20261228-0240.log`）**：
`dt_ticks=75000 micros_us=74999699 dwt_us=75775455 err_permille=10` —— tick 派生时间比
DWT 硬件时钟**慢约 1%**，宿主 wall clock 也显示每「秒」≈1.014 s；1.5 s 窗口（+13 ppm）
看不出来，分钟级窗口才暴露。

**根因定位（本轮修掉）**：tickless 批计量有两处把「已经过去的硬件时间」丢掉：

1. `arch::armv7m::cpu::tick_reprogram()` 直接写 `RVR = t*period-1` + `CVR = 0`，把「距上一次
   节拍边界已经过掉的相位」抹掉 → 改为先读 `CVR` 得 `phase`，写
   `RVR = phase + (t-1)*period - 1`，使中断正好落在「下一边界起第 t 个边界」；`tick_elapsed()`
   同步按 `phase` 重算已过的边界数；`t==1` 拒绝（避免把节拍周期改错）。
2. `SysTick` ISR 里 `cpu::tick_rearm()`（写 `CVR = 0` 重新计时）原先排在
   `publish_skipped()`（批量 32 拍要发 31 个节拍事件）**之后** → 每次批量到期漏掉约 151 µs，
   修复后实测 `3018` 次批量等待共漏 456 ms（`err_permille=6`）；把 `tick_rearm()` 提到
   补记之前，漏掉的部分只剩异常进入延迟。
   另外 `kernel::tickless::resume()` 在「正常批量到期」时不再重复 `tick_rearm()`（ISR 已恢复逐拍，
   再写一次会再把 ISR 返回→调度→空闲循环这段时间抹掉），只在「被提前唤醒」时恢复。

**修复后（02:59，`docs/evidence/h743-m1-soak-tickless-fixed-117-of-117-20261228-0259.log`）**：
`dt_ticks=75000 micros_us=74999693 dwt_us=75006957 cyccnt_wrap_compensated=1 err_permille=0
lost_sync=0 non_monotonic=0`，`tickless: suspends=3018 credited_ticks=75093 max_bulk=32` ——
tick 与 DWT 在 75 s 窗口内一致到 **0.1‰**（99 µs / 75 s），原来那个 ~1% 的系统性偏差消失。
回归：H743 默认 94/94、H743 + `m1-selftest` 116/116、QEMU 68/68（含 `api.tickless_idle`）、
F407 编译通过，均在修复后复跑。

**解读**：ISR→任务 127–179 µs 与 `tickstat` 的节拍处理 92–182 µs 一致——延迟主要花在
SysTick 处理本身（调度器记账 + 就绪队列），不是上下文切换。这条数据同时是 M1-3
「最大关中断/高优先级响应」的重要输入：**当前 tick ISR 约 92–182 µs**。

## 4. 未完成 / 风险

- **F407 实机**未测（`NOT VERIFIED`）。
- **小时级 soak** 未做：目前最长 **75 s**（`m1-soak`，跨 CYCCNT 回绕），小时级长期运行 /
  内存泄漏 / 长窗回绕仍未测（`NOT VERIFIED`）。
- tickless 相位保留修复后，75 s 窗口内 tick 与 DWT 误差 0.1‰；但**被外部中断提前唤醒**
  （`tickless::resume` 的 `was_bulk` 分支）仍会丢一次子拍相位（< 1 拍）。当前 soak 里没有
  外部中断唤醒，因此这条路径的长期累积未实测（`NOT VERIFIED`，估计 < 1‰/次唤醒）。
- 仅测了 SysTick→任务；**外部 IRQ→任务**的延迟（GPIO/TIM 中断唤醒）见 `flight-readiness-m1-realtime.md`
  （已补 TI3 外设中断→任务 119 µs）。
- `hires` 目前只在自测里用，未作为公共 API 文档化给应用层；`PeriodMonitor` 未接入调度器
  （不自动统计）。
- 打开 D-Cache 不影响 `hires`（只读 PPB 寄存器），但会改变 RTT 时序样本。
