# M1-4 设计说明：故障处理与系统保护

> 状态：**部分实现（2026-12-28 01:20）**。H743 实机已验证心跳门控 / 栈水位 / 故障现场记录；
> IWDG 破坏性验证、故障时安全输出硬件路径 **未做**（`NOT VERIFIED`）。F407 未接线。

## 1. 已有实现（复用，已核对）

| 项 | 位置 | 说明 |
| --- | --- | --- |
| 故障处理器 | `src/arch/armv7m/fault.rs` | `UsageFault`/`BusFault`/`HardFault`：打印 `FAIL-FAST` + CFSR/HFSR/DFSR/MMFAR/BFAR，然后 `console::halt()` |
| MemManage（非特权） | `src/arch/armv7m/mpu.rs` | 终止违规任务、释放其用户态互斥锁、调度器继续（KI-024） |
| 栈哨兵 + 水位 | `arch/armv7m/task.rs` `TaskStack` 填充图案；`tasks::task_stats` 的 `stack_used_words`/`stack_guard_ok` | 任务切换时统计 |
| IWDG | `platform::stm32h743::iwdg` / `stm32f4::iwdg`（预分频/重装/启动/喂狗/复位原因）；`src/iwdg_test.rs`（**仅 F4**：正向 `m7.iwdg_feed`、负向 `iwdg-negative` 复位流程） | H743 的 IWDG 模块存在但 selftest 未启动过 |

## 2. 本轮新增

### 2.1 故障现场记录（`arch::armv7m::fault`）

- 新增静态记录：`KIND_*`（0 none、1 UsageFault、2 BusFault、3 HardFault、4 MemManage(priv)、
  5 MemManage(task)）+ `CFSR/HFSR/MMFAR/BFAR` + **压栈 PC**（异常帧里的 PC）。
- 接口：`fault::record(...)`、`fault::last() -> (kind, cfsr, hfsr, mmfar, bfar, pc)`、
  `fault::kind_name(kind)`、`fault::clear_record()`。
- 填值点：`report_and_halt`（Usage/Bus/Hard，Hard 另记压栈 PC）；`mpu::MemoryManagement`
  的非特权分支（读 PSP 异常帧偏移 24 取 PC）。

**实机证据**（H743，`docs/evidence/h743-m1-fault-105-of-105-20261228-0119.log`，T24 注入）：

```text
[diag] unpriv_bad terminated=true faults=1 last_addr=0x20000000 lock3_released=true
        fault_kind=5(MemManage(task)) cfsr=0x00000082 mmfar=0x20000000 stacked_pc=0x0802403a
```

→ 类型（MemManage(task)）、地址（MMFAR=0x20000000）、堆栈现场（压栈 PC=0x0802403a，落在
Flash 代码区）、原因位（CFSR 0x82 = DACCVIOL | MMARVALID）全部落到了可读记录里。

### 2.2 关键任务心跳 + 看门狗喂狗门控（`src/kernel/health.rs`，新）

- `HealthMonitor`（8 个静态槽位，`const fn new()` 可静态放置；无堆、无锁、常数时间）：
  `register(name, timeout_us) -> Option<u8>`、`beat(slot)`、`age_us(slot)`、`beats(slot)`、
  `stale_mask()`、`registered()`、`should_feed() -> bool`、`feed_counts()`、`reset()`。
- 全局 `kernel::health::MONITOR` + 便捷函数 `register/beat/should_feed`。
- **喂狗契约**：板级/应用的监控任务只能在 `should_feed() == true` 时调 `iwdg::reload()`；
  `should_feed()` 要求**所有已登记关键任务**都在各自超时内打过心跳。
- 文档明确：心跳必须在任务自己的代码里打，**不要在 ISR 里代替任务打心跳**。

**实机证据（H743）**：两个关键任务（编排者 `m1_orch` + 独立任务 `m1_crit`，超时各 15 ms）：

```text
[m1-fault] health: slots=(0,1) healthy_feeds=30/30 refused_after=46/60 stale_at_tick=44
           a_beats=30 b_beats=88 accepted=44 refused_total=46 空闲任务喂狗对照=60/60拍都会喂
[通过] m1.health_heartbeat_gate
```

解读：健康期 30 拍全部放行；`m1_orch` 停止打心跳后第 14 拍（tick 44）`stale_mask` 出现它的位，
门控开始拒绝（60 拍中 46 次拒绝）；另一个关键任务 `m1_crit` 一直不超时（`b_beats=88`）。
**对照**：空闲任务式喂狗在这 60 拍里会 60 次都喂——这正是任务书禁止的模式。

### 2.3′ 运行期栈阈值告警（M1-5，新增）

- 	asks::stack_alarms(&mut entries) -> (live_tasks, alarms)：扫描全部存活任务的栈水位，
  使用率 ≥ STACK_ALARM_PERCENT（90%）的报告出来（名字/已用字/容量字，最多 MAX_STACK_ALARMS=8 条）。
- 实机断言 m1.stack_alarm_threshold：创建一个在 256 字栈上用 900 B 数组的任务，
  实测 larms=1 first=m1_stack_hog(246/256)（即 96%）→ 阈值告警路径可用。

### 2.3 栈水位 / 栈哨兵报告（M1-4/M1-5）

- 自测 `m1.stack_watermark_report`：遍历 `tasks::task_stats`，报告最大使用率与最差任务，
  并检查全部存活任务 `stack_guard_ok`。
- H743 实测：`live_tasks=16 max_usage=33% worst=orch (520/1536 words) guard_all_ok=true`。
- 结论：当前栈配置余量充足（最大值 33%）；这是采样时刻的值，**不是**最坏路径 WCET 证明。

## 3. H743 IWDG：健康门控喂狗（正向，2026-12-28 01:30 实机）

`selftest` **最后一条断言** `m1.h743_iwdg_health_gated_feed`（`m1_fault_tests::check_iwdg_health_gated`，
仅 `m1-selftest` 构建）：启动 IWDG1（`Prescaler::Div32`、`RLR=999` → 约 1000 ms 超时，
`timeout_ms=1000`）→ 登记关键任务槽位 → 循环 30 × 10 ms：**心跳 + 只有
`health::should_feed()` 为真才 `iwdg::reload()`** → 校验寄存器读回与无意外复位。

H743 实测（`docs/evidence/h743-m1-iwdg-107-of-107-20261228-0130.log`，107/107 通过）：

```text
[m1-fault] iwdg(H743): started=true expect_ms=1000 pr_rb=3 rlr_rb=999 sr=0x0
           health_gated_feeds=30/30 refused=0 cause_before=Software cause_after=Software
[通过] m1.h743_iwdg_health_gated_feed
```

- `started=true`：IWDG1 真的启动了；`pr_rb=3`（Div32）/`rlr_rb=999` 读回一致；`SR=0`（无同步挂起）。
- `health_gated_feeds=30/30`：门控全程放行（关键任务心跳在 ±200 ms 超时内），**没有发生意外复位**
  （`cause_after=Software` = 本次是调试器软复位进入的）。
- 结论打印后：IWDG 不可软件停止 → 固件走 `iwdg_keepalive()`（每 50 ms 经 `should_feed()`
  门控喂狗），与 F4 的 `iwdg_test::keepalive` 同一思路；因此**自测结束后固件不会停机**（会一直喂狗）。

**仍未做（NOT VERIFIED）**：**停喂 → IWDG 硬件复位 → 复位原因 `IWDG1RSTF` 读回**的破坏性验证
（需要一片会被复位重跑的固件模式；F4 有 `iwdg-negative`，H743 没有）→ 目前
「复位原因」只在代码里可用（`iwdg::reset_cause()`），H743 未经真实 IWDG 复位验证。

## 3b. 故障注入：UsageFault / BusFault / HardFault 处理器实机验证（2026-12-28 02:25–02:27）

专用破坏性构建（`Cargo.toml` 新 feature `m1-fault-inject-bus/-usage/-hard`，**不进常规 selftest**；
打开后不跑 selftest，见 `src/runtime.rs`）：

| 构建 | 注入 | 实机输出 | 证据 |
| --- | --- | --- | --- |
| `m1-fault-inject-bus` | 读未映射地址 `0x6000_0000` | `FAIL-FAST: BusFault…`；`CFSR=0x00008200`（PRECISERR + BFARVALID）、`HFSR=0`、`BFAR=0x60000000` | `docs/evidence/h743-m1-fault-inject-bus-20261228-0225.log` |
| `m1-fault-inject-usage` | 执行 UDF（`.short 0xde00`） | `FAIL-FAST: UsageFault…`；`CFSR=0x00010000`（UNDEFINSTR）、`HFSR=0`、MMFAR/BFAR 不可用 | `docs/evidence/h743-m1-fault-inject-usage-20261228-0226.log` |
| `m1-fault-inject-hard` | 清 `SHCSR.USGFAULTENA` 后执行 UDF → 升级 | `FAIL-FAST: HardFault…`；`CFSR=0x00010000`、**`HFSR=0x40000000`（FORCED）**、`DFSR=0x00000001` | `docs/evidence/h743-m1-fault-inject-hard-20261228-0227.log` |

→ 三个不可恢复故障处理器都在真实硬件上被验证：打印正确、CFSR/HFSR/DFSR/BFAR 现场正确、停机符合设计
（`console::halt`，不会带着损坏状态继续跑）。故障现场记录（`fault::record`）在同一路径里写入，
但随即停机，只能停机后读；非特权的 `MemManage(task)` 记录（kind=5）已在 T24 里实机回读。

## 4. 任务书要求与现状对照

| 要求 | 现状 |
| --- | --- |
| HardFault/MemManage/BusFault/UsageFault 信息记录（地址/类型/堆栈现场） | ✅ 记录接口 + 实机 MemManage(task) 回读证据；✅ **Usage/Bus/Hard 三个处理器实机注入验证**（见 §3b：CFSR/HFSR/BFAR 现场正确） |
| 栈水位与溢出检测 | ✅ 栈哨兵 + 水位报告；运行期只在任务切换时检查（非逐写检测） |
| IWDG 喂狗检查 | ✅ 门控逻辑实机验证（`m1.health_heartbeat_gate`）+ **H743 IWDG1 实启 + 健康门控喂狗 300 ms 无意外复位 + 寄存器读回**（`m1.h743_iwdg_health_gated_feed`）；结论后 `iwdg_keepalive()` 保活 |
| 任务心跳与超时监控 | ✅ `kernel::health`（本轮新增） |
| 任务异常退出与资源回收 | ✅ 既有 `task_terminate`/retired 槽位复用（selftest `api.task_terminate_other` 通过） |
| 复位原因 | 🟡 `iwdg::reset_flags()/reset_cause()` 存在；H743 本轮读回为 Software（调试器置位）；**真实 IWDG 复位后的 `IWDG1RSTF` 读回未验证**（`NOT VERIFIED`） |
| **故障时安全输出由独立于调度的硬件路径保障** | ❌ **未实现**（硬件/板级设计项：需要独立看门狗/安全驱动电路或带安全输出的外设；当前代码层没有这条路径）→ `NOT VERIFIED` |

## 4. 未完成 / 风险

- H743 的 **IWDG 启动 → 停喂 → 复位 → 复位原因读取** 未做（破坏性，需在单独固件模式里跑，
  类似 F4 的 `iwdg-negative`；当前 H743 没有对应 feature）。
- 安全输出硬件路径（任务书明确要求）**未实现**，属于硬件/板级设计工作，软件侧只能提供
  「故障时停喂 + 记录原因」。
- 「关键任务健康」目前由应用自己登记与打心跳；内核不会自动把任务纳入监控
  （无「默认全部任务受监控」）。
- 故障现场对 UsageFault/BusFault 没有压栈 PC（handler 没有帧参数）；只有 HardFault 与
  非特权 MemManage 记到了 PC。
- `m1.fault_record_api` 只断言「清零后可读回 none」，是一次 API 可达性检查；真正的记录
  证据来自 T24 的 diag 行。
