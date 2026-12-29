# RT-02 实时路径性能剖析报告（第一阶段）

> 课题：KestrelOS RT-02 内核实时性专项（STM32H743 实机）。
> 第一阶段只做**审查 + 测量**，不做大规模改动。
> 实测日期：2026-12-28。全部数据来自 H743 实物（XH-H743 核心板，STM32H743IIT6）。

## 1. 工作区状态核对（任务书 §3.2 要求）

| 项 | 任务书写法 | 实际 |
|---|---|---|
| 基线提交 | `d43d19a` | **`6853ec7`**（`d43d19a` 的**下一个**提交，即上次授权的 M1 推送） |
| 工作区 | 有大量未提交改动 | **干净**（`git status --porcelain` 空） |

结论：任务书写的 `d43d19a` 是发出任务书时的快照；实际仓库 HEAD 已包含用户授权推送的 M1 提交
`6853ec7`（`feat(m1): Flight Readiness M1 内核增强 + TIMER-PWM 收尾`）。本轮**没有**回退、
没有重置、没有覆盖任何用户改动；所有 RT-02 修改都叠加在 `6853ec7` 之上。

## 2. 实时路径调用图（审查结果）

### 2.1 SysTick 异常入口（`src/arch/armv7m/mod.rs::SysTick`）

```text
SysTick (exception, 硬件压 8 字帧到被中断任务的栈)
├─ cpu::cycles_if_available()            ← K13 计时起点（tick_t0）
├─ tickless::on_tick_isr()               ← 取走"批量到期"标记（swap）
│   └─ 若 bulk > 1（空闲后批量到期）:
│        cpu::tick_rearm()                ← 先把 SysTick 恢复逐拍（相位修正）
│        time::advance(bulk-1)            ← 补记 tick
│        tickless::publish_skipped(...)   ← 每拍发一个 TICK_EVENTS 事件（bulk-1 次）
│        tickless::note_credited(bulk)
├─ hires::on_tick(c)                     ← seqlock 快照 (ticks, cycles)
├─ time::on_tick()
│   ├─ TICK_COUNT.fetch_add(1)
│   └─ ipc::publish_tick(now)  ──────────► Queue::try_send  → port::critical{...}
├─ sched::on_tick()  ────────────────────► port::critical {  ← 【最长关中断就在这里】
│   ├─ 超时唤醒: EARLIEST_TIMEOUT 到期 → O(MAX_TASKS) 全表扫描 + recompute_earliest_timeout()
│   ├─ timer::on_tick(now)               ← 再嵌一层 port::critical，O(MAX_TIMERS)=8 全表扫描
│   │    └─ 有到点 → sched::notify_give(service) → 又一层 critical
│   ├─ 时间片记账: t.bump_cpu_ticks(), tick_slice()==0 → 扫就绪位图找同优先级
│   └─ highest_ready_priority()          ← 扫就绪位图 + 每个任务读 effective_priority
└─ need || !STARTED → request_reschedule()（置 PendSV，可重入置位型）
   └─ tickstat::record(used, budget)     ← 收尾记账
```

### 2.2 上下文切换（`src/arch/armv7m/switch.rs::PendSV`）

```text
PendSV (naked asm)
├─ mrs r0, psp / isb / tst lr,#4 / beq → MSP 路径（启动前只计数）
├─ stmdb r0!, {r4-r11}                  ← 软件帧（8 字）
├─ [扩展帧] vstmdb r0!, {d8-d15}        ← FPU S16–S31
├─ bl pendsv_switch(psp) → kernel::sched::on_context_saved(saved)
│   └─ port::critical {
│        stack_guard_intact()           ← 被换出任务的栈底哨兵检查
│        set_context / bump_switches_out
│        Ready/Running → set_ready_bit
│        pick_next(prev)                ← O(MAX_TASKS) 循环，含 `%`（软件除法）
│        clear_ready_bit / mark_running / reload_slice / CURRENT.store
│      }
├─ apply_thread_privilege()             ← MPU 区域 0/4/5 读写 + CONTROL 读改写 + ISB
└─ vldmia/ldmia r0! / msr psp / EXC_RETURN 构造 / bx lr
```

### 2.3 临界区（`src/kernel/port.rs::critical` + `src/arch/armv7m/mod.rs::cpu`）

```text
port::critical(f):
  IRQ_SAVE_HOOK()  → cpu::irq_save()  : mrs primask + cpsid i   （PRIMASK 全局屏蔽）
  CRITICAL_DEPTH += 1
  f()
  CRITICAL_DEPTH -= 1
  最外层: IRQ_RESTORE_HOOK(token) → msr primask, token
          + SWITCH_PENDING → invoke_switch_hook()
```

关键事实（审查发现，均为 P0 候选）：

1. `port::critical` 是**全局 PRIMASK**屏蔽——任何外设中断都被一并屏蔽；
2. `sched::on_tick()` 把「超时全表扫描 + 软件定时器全表扫描 + 时间片 + 优先级比较」**整体**包在一个临界区里；
3. 嵌套临界区确实存在：`sched::on_tick` → `timer::on_tick` → `notify_give`（三层）；
4. 没有 tick 事件消费者时 `publish_tick` 仍然每拍跑一次完整队列发送；
5. 没有任何激活的软件定时器时，`timer::on_tick` 仍然每拍扫 8 个槽位；
6. `pick_next` 用 `(prev + offset) % count` 做轮转 —— 32 位软件除法，每拍切换都跑；
7. 上下文切换每次都重写 MPU 区域 4/5 与 CONTROL（即使特权级/区域没变）；
8. `idle_prepare`（空闲任务每圈）里 `next_wakeup()` 做 O(MAX_TASKS)+O(MAX_TIMERS) 扫描。

## 3. 测量方法（RT-02.1 建立的分段 DWT 剖析）

新增诊断模块 [`src/kernel/rtprof.rs`](../../src/kernel/rtprof.rs)（feature `rt-profile`，默认关闭）：

- 每个分段记录 **周期数**：`sum` / `min` / `max` + 一张 40 桶直方图；
- P50/P99 由直方图累加得到，**报告值是桶上界**（<1024 周期按 32 周期线性分桶，1024 以上按 2 的幂分桶）；
  min/avg/max 是精确值；
- 打点位置：SysTick 各调用边界 + `sched::on_tick` 内部四段 + `timer::on_tick` 内部 + PendSV 决策段 +
  特权级更新段 + 最外层临界区（`irq_save/irq_restore`）+ tickless prepare/resume；
- 任务上下文的操作级微基准：信号量 give / 互斥锁 lock / 通知 give / 队列 try_send（各 500 样本）。

**代价必须说明**：每次 `record` 是 4 条原子读改写 + 1 次周期计数器读，一个节拍里插 8 段。
所以：`rt-profile` 构建的数字比"无测量"构建**更大**（本次实测 `tick_total` avg 9692 cycles 对比
`m1-selftest` 无剖析构建的 `tickstat` avg 6451 cycles）。**优化前后都用同一个 `rt-profile` 构建对比**，
差值才是真实收益；"无测量开销"的数字另看 `m1-selftest` 的 `tickstat` / `irq_off` 统计。

## 4. 统一测试条件（任务书 §2 要求记录）

| 项 | 值 |
|---|---|
| 芯片 | STM32H743IIT6（XH-H743 核心板） |
| SYSCLK / CPU | **64 000 000 Hz**（HSE 8 MHz → PLL1 M=1/N=32/P=4；`source=HsePll`） |
| HCLK / PCLK1 / PCLK2 | 64 MHz / 64 MHz / 64 MHz（全部 /1） |
| `FLASH_ACR` | **0x0000_0037**：`LATENCY=7` 等待周期、`WRHIGHFREQ=3`、**PRFTEN=0（预取未开）** |
| I-Cache / D-Cache | **都关**（`icache=false dcache=false`；平台 `init` 不开 Cache，M1 把它留给显式开关） |
| 系统节拍 | SysTick 1 kHz（`reload = 63999`，tick 预算 64000 cycles） |
| 任务数 | 19（`MAX_TASKS = 19`，selftest 编排者 + 空闲 + 演示任务） |
| 构建 | `--release --no-default-features --features platform-stm32h743,hal,board-xh-h743,selftest,m1-selftest,rt-profile` |
| 窗口负载 | 1000 拍，每拍 `sched::delay(1)`（→ 每拍 1 次批量到期扫描 + 2 次上下文切换） |
| 1 µs | = 64 cycles |

> 这条 `FLASH_ACR=0x37` + 无 Cache 的事实是本次剖析**最重要的环境发现**：内核代码在 Flash 上、
> 7 个等待周期且无预取无指令缓存下取指，所以绝大多数路径的周期数约为"应有值"的 4–8 倍。
> 它既是优化空间（RT-02.7 时钟树/取指配置），也解释了为什么"看代码不像会这么慢"。

## 5. 基线分段实测（64 MHz，rt-profile 构建，1000 拍窗口）

| 分段 | n | min | avg | P99(桶上界) | max | avg µs | max µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `tick_total`（节拍处理全程） | 1000 | 9677 | **9692** | 16383 | 9713 | **151.4** | 151.8 |
| `tick_tickless_hook` | 1000 | 165 | 165 | 191 | 165 | 2.6 | 2.6 |
| `tick_hires_snapshot` | 1001 | 210 | 210 | 223 | 211 | 3.3 | 3.3 |
| `tick_time_incr` | 1001 | 150 | 150 | 159 | 150 | 2.3 | 2.3 |
| `tick_ipc_publish` | 1001 | 1034 | **1034** | 2047 | 1052 | **16.2** | 16.4 |
| `tick_sched` | 1002 | 3641 | **6707** | 8191 | 6734 | **104.8** | 105.2 |
| ├ `sched_timeout_scan` | 1002 | 120 | **3168** | 4095 | 3191 | **49.5** | 49.9 |
| ├ `sched_timer_scan` | 1002 | 1061 | **1061** | 2047 | 1080 | **16.6** | 16.9 |
| ├ `sched_slice_account` | 1003 | 259 | 259 | 287 | 483 | 4.0 | 7.5 |
| └ `sched_prio_check` | 1003 | 284 | 292 | 319 | 293 | 4.6 | 4.6 |
| `tick_stat_record` | 1003 | 240 | 240 | 255 | 240 | 3.8 | 3.8 |
| `ctx_switch_decision` | 2001 | 1747 | **1910** | 4095 | 2074 | **29.8** | 32.4 |
| `ctx_switch_priv` | 2001 | 550 | **550** | 575 | 552 | **8.6** | 8.6 |
| `critical_section`（最外层） | 6010 | 309 | **1949** | 8191 | **6143** | **30.5** | **96.0** |
| `timer_scan`（定时器扫描本体） | 1005 | 604 | 604 | 607 | 626 | 9.4 | 9.8 |
| `idle_prepare` | 1000 | 2739 | **2748** | 4095 | 2764 | **42.9** | 43.2 |
| `op_sem_give` | 500 | 577 | 717 | 8191 | 8296 | 9.0 | 129.6 |
| `op_mutex_lock` | 500 | 1232 | 1353 | 2047 | 8853 | 19.3 | 138.3 |
| `op_notify_give` | 500 | 663 | 744 | 2047 | 8304 | 10.4 | 129.8 |
| `op_queue_send` | 500 | 873 | 1047 | 16383 | 8614 | 13.6 | 134.6 |

（`op_*` 的 max ≈ 8300 cycles 不是操作本身慢，而是被 SysTick 抢占了 —— 临界区里的操作不会再被抢。）

### 5.1 与既有基线（任务书 §2）对照，并补测

| 指标 | 任务书基线 | 本轮复测（无剖析构建，m1-selftest） |
|---|---:|---:|
| SysTick ISR | 92–182 µs | `tickstat last=6451 (101 µs) max=14680 (229 µs)`，`overruns=0` |
| 最大关中断 | 51–67 µs | `max=3439 cycles (53.7 µs)`，avg 15 µs，1808 样本 |
| 高优先级任务响应 | 65–129 µs | `min/avg/max=4307/7111/7145 cycles = 67/111/111 µs`（200 样本） |
| 外设中断→任务 | 119 µs | `6380/6380/6386 cycles = 99/99/99 µs`（TIM3 ~2 ms，200 样本） |
| 10 kHz ISR 压力 | 111 µs | `hits=2003 takes=2003 lost=0 max=6472 cycles (101 µs)` |
| 优先级反转 | 573 µs | `33870 cycles (529 µs)` |
| 1 kHz 抖动 | ±51 µs | 见 M1-2 证据（`m1.hires_1khz_period_stats`） |
| 自测 | — | 117/117（m1-selftest）、118/118（rt-profile 构建） |

### 5.2 主要耗时来源（按 avg 占比排序，窗口内总计 ≈ 9692 cycles/拍）

1. **`sched::on_tick` = 6707 cycles（69%）**
   - 超时扫描 3168（每次 `delay(1)` 都会让 `EARLIEST_TIMEOUT` 到点 → 每拍一次 O(19) 全表扫描 +
     又一次 O(19) 重算，且两趟都在临界区里）；
   - 软件定时器扫描 1061（**窗口里一个激活定时器都没有**，却每拍扫 8 个槽）；
   - 时间片 259 + 优先级比较 292。
2. **`publish_tick` = 1034 cycles（10.7%）**：把 tick 发进 `TICK_EVENTS`，但窗口里**没有消费者**，
   每拍都是"队列满 → 丢弃计数 + 完整 try_send 路径"。
3. **`ctx_switch_decision` = 1910 cycles ×2 次/拍**：`pick_next` 的 O(19) 循环 + `%` 取模 + 位图读写。
4. **`ctx_switch_priv` = 550 cycles ×2**：无条件重写 MPU 区域 4/5 + CONTROL + ISB。
5. **`idle_prepare` = 2748 cycles**：空闲任务每圈都做 `highest_ready_priority()`（扫位图）+
   `next_wakeup()`（O(19) + O(8) 两趟全表扫描，各带一次临界区）。
6. **最外层临界区最长 6143 cycles（96 µs）**，avg 1949（30.5 µs）：最长的一次就是
   `sched::on_tick()` 的那一整段（超时扫描 + 定时器扫描都在其中）。
   其余临界区的典型值：`mutex_lock` 1232、`queue_send` 873、`notify_give` 663、`sem_give` 577 cycles。
7. **环境乘数**：`FLASH_ACR.LATENCY=7` + 预取/指令缓存全关（见 §4）。

### 5.3 优化优先级与预估收益（第一阶段结论）

| 优先级 | 项 | 目标分段 | 现测 | 预估 | 依据 |
|---|---|---|---:|---:|---|
| P0-1 | tick 事件：无消费者不发布 | `tick_ipc_publish` | 1034 | ≈ 30 | 一个 flag load + 分支 |
| P0-2 | 软件定时器快速路径（激活位图） | `timer_scan` / `sched_timer_scan` | 604 / 1061 | ≈ 30 | 无激活定时器时一次 load |
| P0-3 | 超时扫描合并 + 移出长临界区 | `sched_timeout_scan` + 临界区 max | 3168 / 6143 | 300–600 / < 640 | 一趟扫完、只在小窗口里关中断 |
| P0-4 | 临界区改 BASEPRI + 缩短 | `critical_section` max | 6143 | < 640 | 只保护位图/状态更新 |
| P1-1 | 就绪位图 + 位运算选任务 | `ctx_switch_decision` | 1910 | 200–400 | 去 O(N) 与软件除法 |
| P1-2 | 切换时跳过未变的 MPU/CONTROL 写 | `ctx_switch_priv` | 550 | ≈ 50 | 缓存上次写入的状态 |
| P1-3 | 空闲路径缓存（下一事件、就绪判空） | `idle_prepare` | 2748 | 100–300 | 只在变化时重算 |
| 独立项 A | H743 取指配置（I-Cache / 预取 / 等待周期） | 全部 | 乘数 | 2–6× | **必须单独列出**，不得与源码优化混计 |
| 独立项 B | H743 提频（400 MHz 方案，RT-02.7） | 全部 | — | 与 A 独立 | 见 `clock.rs` 的历史记录（两次尝试均未上机） |

**达标路径判断（任务书 §5 目标）**：

- SysTick < 30 µs（1920 cycles）：单靠 P0-1/P0-2/P0-3 可从 9692 降到 ~1500–2500 cycles；
  再加上取指配置（独立项 A）有较大余量；
- 最长关中断 < 10 µs（640 cycles）：必须靠 P0-3/P0-4 把扫描移出临界区，**不能**靠换屏蔽机制；
- 高优先级响应 < 20 µs（1280 cycles）：受"ISR 自身 + 切换"约束，需要 P0 + 独立项 A；
- 1 kHz 抖动 ±5 µs（320 cycles）：取决于节拍 ISR 变短后延迟抖动收窄，需实测定论。

## 6. 本阶段改动清单

| 文件 | 改动 |
|---|---|
| `Cargo.toml` | 新增 feature `rt-profile`（默认关） |
| `src/kernel/rtprof.rs` | 新增：分段统计模块（24 段、40 桶直方图、快照/重置） |
| `src/kernel/mod.rs` | 注册 `rtprof` |
| `src/kernel/hires.rs` | 新增 `cycles_now()`（分段计时的公共时间戳源） |
| `src/kernel/time.rs` | `on_tick` 拆出"自增 / 发布"两段打点（仅 `rt-profile`） |
| `src/kernel/sched.rs` | `on_tick` 四段打点、`on_context_saved` 打点（仅 `rt-profile`） |
| `src/kernel/timer.rs` | `on_tick` 扫描打点（仅 `rt-profile`） |
| `src/kernel/tickless.rs` | `prepare` / `resume` 打点（仅 `rt-profile`） |
| `src/arch/armv7m/mod.rs` | SysTick 各段打点；`irq_off` 计量扩展到 `rt-profile` 构建 |
| `src/arch/armv7m/switch.rs` | 特权级/MPU 更新段打点 |
| `src/selftest/rt02_tests.rs` | 新增：剖析窗口 + 操作级微基准（只打印，不做达标断言） |
| `src/selftest.rs` | 注册 `rt02_tests`（H743/m1-selftest 门控） |
| `src/selftest/m1_fault_tests.rs` + `src/tasks.rs` | 修"栈池瞬态未回收"误判（新增 `stack_blocks_free()` + 有界等待） |

> 断言口径：**没有**新增/删除/放宽任何断言。本轮 rt-profile 构建曾暴露 `m1.health_heartbeat_gate`
> 与 `m1.stack_alarm_threshold` 失败，根因是这两个用例在前序任务刚 `task_delete_self`、栈块尚未被
> 回收的瞬态就断言"创建成功"。修法是有界等待空闲栈块（等不到仍然判失败），**不是**降低断言。

## 7. 证据

- 剖析日志：`docs/evidence/h743-rt02-profile-baseline-20261228-0414.log`
- 基线复测（无剖析）：`docs/evidence/h743-m1-selftest-baseline-20261228-0357.log`
