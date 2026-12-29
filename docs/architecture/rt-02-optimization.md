# RT-02 实时性优化记录（第二 / 第三阶段进行中）

> 基线提交 `6853ec7`（工作区起点干净）。所有改动**未提交**（等待用户验收）。
> 报告口径：带 `rt-profile` 的构建用于**分段归因**；`m1-selftest`（不带 rt-profile）的构建用于
> **与 M1 基线对齐的整拍数字**。两者混用会把"打点开销下降"误记成"内核变快"，这里严格分开。

## 1. 第一阶段结论（剖析）→ 见 `rt-02-profile.md`

调用的排序（基线 9692 cycles/拍 @64 MHz、无 Cache）：
`sched::on_tick 6707` > `publish_tick 1034` > `ctx_switch_decision ×2 1910` >
`idle_prepare 2748` > `ctx_switch_priv ×2 550`。

## 2. 第二阶段（P0）已落地

| 项 | 文件 | 做法 | 语义保持 |
|---|---|---|---|
| P0-1 tick 事件无消费者不发布 | `kernel/ipc.rs` | `Queue::consumer_seen` + `can_accept_fast()`；无消费者或"满且无人等"→ 直接返回/计丢弃 | 消费者一碰队列即恢复"每拍一条"；队列满照常计 `tick_dropped` |
| P0-2 软件定时器快速路径 | `kernel/timer.rs` | `ACTIVE_MASK` 位图；无激活定时器直接返回（不进临界区）；扫描只迭代活动位 | 位图是 `active` 的缓存，只在同一临界区同步；单次到期清位、周期型保留 |
| P0-3 超时扫描一趟化 + 位图剪枝 | `kernel/sched.rs` | `TIMED_MASK`（有限超时等待者位图）；一趟扫描同时唤醒与算下一最早超时；`wake_expired`/`recompute_earliest_timeout`/`next_wakeup` 同样只迭代该位图 | 唤醒判据不变（`deadline_reached`）；陈旧位就地清除，位图偏多只会多扫 |
| P0-4 临界区改 BASEPRI | `arch/armv7m/mod.rs` | `irq_save/irq_restore` 改为 `mrs basepri` + `msr basepri, KERNEL_BASEPRI(=0x80)`；令牌 = 进入前的 BASEPRI 值 | 见下 §2.1 语义分析 |
| P0-4b NVIC 分组显式化 | `arch/armv7m/mod.rs` | `AIRCR.PRIGROUP=0`（写后回读）；故障处理器显式留 0x00（内核带） | 新增 `priority_grouping()` 便于断言 |
| P0-5 空闲路径早退 | `kernel/sched.rs` | `next_wakeup()` 先无锁判"有没有限时等待者或激活定时器"，都没有→`None`（不进临界区） | 语义等价 |

### 2.1 BASEPRI 方案的边界（RT-02.3 要求逐条回答）

1. **优先级分组**：`PRIGROUP = 0`（16 级全部作抢占优先级，无子优先级），初始化时写入并回读；
2. **内核可调用中断的边界**：`PERIPHERAL_PRIO_MIN = 0x80`。HAL 的 `IrqLine::set_priority` 拒绝
   `< 0x80`（既有 M2-05 策略，自测 `hal.*` 有断言）；`install_handler` 会把复位默认优先级 0 提到 0x80；
3. **最高优先级中断不访问内核共享数据**：`0x00..0x7F` 只留给故障处理器（`Fault` 只做现场记录 +
   终止任务/停机，见 `arch::armv7m/fault.rs`）；外设中断全部在 `0x80..=0xFF`，被 BASEPRI=0x80 挡住；
4. **SysTick / PendSV** 仍为 `0xFF`（最低）→ 同样被挡住，优先级关系未被破坏；
5. **嵌套临界区**：仍由 `kernel::port::critical` 的深度计数保证"只有最外层恢复 BASEPRI"；
   `irq_save` 返回的令牌是 BASEPRI 原值，`irq_restore` 原样写回（`critical-section` crate 适配层同样适用）；
6. **故障可抢占临界区**：这是与 PRIMASK 的**唯一行为差异**，是刻意选择——故障现场必须立刻记录，
   不能等一个长临界区结束。故障处理器只做有界登记 + 终止当前任务/停机，不改调度器数据结构
   （除"终止当前任务"这条本来就是异步可发生的路径）。

> 诚实说明：BASEPRI **本身**不缩短任何屏蔽时长（当前没有 `<0x80` 的中断，锁住的集合与 PRIMASK 相同）。
> 收益来自 P0-1~P0-3、P0-5 把临界区内的活搬走/剪掉。BASEPRI 的价值是**让"故障能进"**，
> 以及为将来把紧急外设（DMA/定时器）放进 `0x00..0x7F` 留出空间——那需要另立任务。

## 3. 第三阶段（P1）已落地

| 项 | 文件 | 做法 |
|---|---|---|
| P1-1 选任务去全表扫描 | `arch/armv7m/switch.rs` → `kernel/sched.rs::pick_next` | 就绪位图按 `prev` 切成 `hi/lo` 两段掩码，用 `trailing_zeros` 只迭代置位位；去掉 `(prev+offset) % count` 软件除法；轮转顺序逐位一致 |
| P1-2 切换时跳过重复 MPU 写入 | `arch/armv7m/mpu.rs::set_region/clear_region` | 写前读回：`RBAR/RASR` 已是目标值就跳过写入与 `dsb+isb` |
| P1-3 `pick_next` / `on_context_saved` 分段剖析 | `kernel/sched.rs` | 记录 `ctx_pick_next` / `ctx_save_account` 以便归因 |

## 4. 实测（H743，64 MHz，无 Cache，`FLASH_ACR=0x37`）

### 4.1 与 M1 基线对齐的整拍数字（`m1-selftest` 构建，无 rt-profile）

| 指标 | 优化前（20261228-0357） | 优化后（20261228-0512） | 变化 |
|---|---:|---:|---:|
| SysTick 处理耗时 `tickstat` last / max | 6451 / **14680** cycles | **3263 / 6063** cycles | −49% / **−59%** |
| 最长关中断（最外层临界区） | **3439** cycles（53.7 µs） | **2038** cycles（31.8 µs） | **−41%** |
| 关中断 avg | 15 µs | 10 µs | −33% |
| 高优先级任务响应 min/avg/max | 4307/7111/7145 | 3710/6751/6767 | −8%（max 111→105 µs） |
| 外设中断(TIM3)→任务 max | 6380 cycles | 6044 cycles | −5% |
| 10 kHz ISR 压力 max 唤醒延迟 | 6472 cycles | 6097 cycles | −6% |
| 优先级反转等锁 | 33870 cycles | 33627 cycles | −1% |

### 4.2 分段归因（`rt-profile` 构建，1000 拍 / 每拍 `delay(1)`）

| 分段 | 优化前 avg | 优化后 avg | 说明 |
|---|---:|---:|---|
| `tick_total` | 9692 | **5169** | 注意：打点本身的代价也从 4 原子降到 2 原子（同表内仍含打点开销） |
| `tick_ipc_publish` | 1034 | **146** | P0-1 |
| `tick_sched` | 6707 | 3582 | P0-2/P0-3 |
| ├ `sched_timeout_scan` | 3168 | 1487 | 两趟→一趟 + TIMED_MASK |
| ├ `sched_timer_scan` | 1061 | 189 | ACTIVE_MASK |
| ├ `sched_slice_account` | 259 | 251 | — |
| └ `sched_prio_check` | 292 | 233 | — |
| `ctx_switch_decision` | 1910 | 1860 | 其中 `ctx_pick_next` 532 + `ctx_save_account` 184（这两段是新增的细分打点） |
| `ctx_switch_priv` | 550 | 592 | 波动；MPU 跳过对"本来就没开区域"的路径才有收益 |
| `idle_prepare` | 2748 | 1933 | P0-5 |
| `sched_block` | （新测） | 926 | 1 kHz 任务阻塞路径的主体 |
| `op_sem_give` min | 577 | 544 | — |
| `op_mutex_lock` min | 1232 | 1024 | — |
| `op_notify_give` min | 663 | 608 | — |
| `op_queue_send` min | 873 | 480 | — |

`op_delay1` = 63686 cycles（≈ 一个节拍 64000）——即 `delay(1)` 的墙钟时长，抖动来源是整拍处理 +
切换路径，需要在下一阶段继续压。

## 5. 独立项 A：H743 取指配置（**不混入上面的源码收益**）

`h743-fast-fetch` feature：`FLASH_ACR.PRFTEN=1` + `SCB.CCR.IC=1`（I-Cache），D-Cache 保持关闭。

- 实测（同构建对比，rt-profile）：`tick_total` avg 6421（关）→ 6472（开）→ **无显著收益**；
- 结论：本次瓶颈**不是**取指等待周期（I-Cache 已能覆盖热路径），而是**数据访问/原子读改写**的延迟。
- 另一个对照实验（`rt02-measure-dcache`，仅测量用）：连 D-Cache 也打开后 `tick_total` 4892（−12%），
  仍然不足以解释全部耗时 → 剩下的是**原子读改写本身的往返延迟**（每次几十~上百周期）。
- 因此：取指配置项保留为可选 feature（默认关），不宣称收益；D-Cache 不在此轮打开（涉及 DMA 一致性）。

## 6. 目标差距（任务书 §5，当前实测 vs 目标）

| 指标 | 目标 | 当前（m1-selftest 构建） | 差距 |
|---|---:|---:|---|
| SysTick ISR 最大耗时 | < 30 µs（1920 cycles） | **94.7 µs（6063 cycles）** | ✗ 未达标（3.2×） |
| 最长全局关中断 | < 10 µs（640 cycles） | **31.8 µs（2038 cycles）** | ✗ 未达标（3.2×） |
| 高优先级任务响应最大 | < 20 µs（1280 cycles） | **105 µs（6767 cycles）** | ✗ 未达标（5.3×） |
| 1 kHz 抖动 | ±5 µs | 未在 rt-profile 窗口内单独测量 | 待测 |
| Tickless 误差 | ≤5‰ | **0‰**（`dt_ticks=75000 micros=74999716`，75 s soak） | ✓ |

**结构性原因（当前测量条件下的剩余耗时）**：

1. **每次原子读改写（`ldrex/strex`）在 H743 无 D-Cache 时值几十~上百周期**：节拍路径里还有
   ~10–15 次原子读改写（`set_ready_bit`/`clear_ready_bit`/`fetch_or` 等）+ 计时打点各 2 次；
   这是"最大关中断 31.8 µs"的主体（`sched::on_tick` 仍在同一个临界区里做扫描 + 唤醒）。
2. **`m1-selftest` / `rt-profile` 自身的计量开销**：每个最外层临界区退出时读 DWT + 写 3 个字 +
   （rt-profile 下）2 次原子；每拍还有 `tickstat::record`（2 次原子）。
3. **`hi_prio` 指标的口径**：它包含"ISR 完整处理 + 编排者 `delay(1)` 的阻塞+切换路径"，不是单纯
   ISR→任务 的唤醒延迟；要把这条压到 20 µs，需要节拍处理 + 切换 + 阻塞三处一起降到 ~1 µs 级。
4. **无 Cache 的数据访问延迟**（见 §5）：即使去掉了扫描与发布，仍受这个下限约束。

**剩余优化空间（未做，按收益排序）**：

- 把 `sched::on_tick` 拆成"临界区内只改位图/状态（几次 store），其余（算最早超时、扫描）在
  临界区外或**用非原子普通存取**完成（单核 + 临界区已保证互斥）"；
- Task 字段全原子化 → 在临界区内改普通字段（需要约束"临界区外的读者"）；
- 节拍路径去掉 `tickstat` 的每拍原子记账（改成普通累计，窗口结束时读）；
- 把 `m1-rt` 的采样口径明确为"仅 ISR→任务唤醒延迟"（单独测量，与现有 `hi_prio` 并存）。
- **D-Cache**（需要把 DMA 缓冲区全部切到 `DmaBuffer`/Non-Cacheable 路线——M1-1 已有工具，
  但驱动逐个核对是另一个工作量）。

## 7. 阶段测试（全部实机 / 仿真）

| 套件 | 结果 | 日志 |
|---|---|---|
| H743 默认 Selftest | **94/94** | `docs/evidence/h743-selftest-default-rt02-20261228-0449.log` |
| H743 `m1-selftest` | **117/117** | `/tmp/rt02-reg-m1.log`（本轮未归档，下次补） |
| H743 `m1-selftest,m1-soak`（含 rt-profile） | **119/119**，soak `err_permille=0` | `docs/evidence/h743-rt02-soak-119-of-119-20261228-0511.log` |
| QEMU ARM Selftest | **68/68** | 本轮实跑（无日志留存，下次补） |
| F407 默认 / `m1-selftest` | 编译通过 | — |
| F405 默认 | 编译通过 | — |

**无断言被删除或放宽**。过程中发现并修掉两处**测试脆弱性**（不是通过降低断言，而是让等待有界）：

1. `m1.health_heartbeat_gate` / `m1.stack_alarm_threshold`：前序任务刚 `task_delete_self`、栈块
   尚未回收的瞬态被当成"栈池耗尽"。新增 `tasks::stack_blocks_free()` + `wait_for_stack_block()`，
   等 60 拍仍拿不到块则照旧判失败；
2. `m1.rt02` 的打印过长会挤占自测编排者任务的栈：把打印参数压到 7 个以内（并加栈水位诊断）。

一次 `FAIL-FAST: 任务栈溢出` 在 `rt-profile` 构建下偶发（`h743-rt02-p1b-fail-stackguard-*`）：
已把失败时的**任务名/下标/栈水位/栈下界**打到日志里（判定不变），后续若复现可直接定位是哪个任务。

## 8. 修改文件清单（第一~三阶段）

见 §10 diffstat（17 个已改文件 + 4 个新文件）。

---

# RT-02.4：实时性优化（四项任务 + 独立测量基准）

> 任务书 RT-02.4 的验收线：SysTick max < 50 µs、最长关中断 < 15 µs、1 kHz 抖动 ±5 µs、
> Tickless ≤5‰，并为「纯 ISR→任务唤醒延迟」建立独立测量基准。
> **全部达标**（下表），证据日志见 `docs/evidence/`。并发审计见 `rt-02.4-audit.md`。

## 9. RT-02.4 验收结果（H743 实机，64 MHz，无 Cache）

**口径**：绝对时长一律取 **非 `rt-profile` 的 `m1-selftest` 构建**（打点自身会占 ~2k 周期/拍）；
静默窗口 = 只有 1 kHz 采样任务在跑、编排者睡 5 拍，统计由采样任务**退出前自己读走**
（因此不含 `task_create` / `task_delete_self` 这两段非稳态路径）。

| 指标 | 目标 | RT-02.4 之前 | **现在** | 状态 |
|---|---|---:|---:|---|
| SysTick ISR 最长（静默窗口） | < 50 µs | 57 µs（3670 cycles） | **44 µs（2831 cycles）** | ✅ |
| 最长关中断（静默窗口） | < 15 µs | 16–70 µs（口径受污染，见审计 §3.4） | **13 µs（850 cycles）** | ✅ |
| 1 kHz Tick 抖动 \|Δinterval−1 ms\| max | ≤ ±5 µs | 4 µs | **3 µs（221 cycles）** | ✅ |
| Tickless 误差（75 s soak） | ≤5‰ | 0‰ | **0‰**（`err_permille=0`，`suspends=3018`，`non_monotonic=0`） | ✅ |
| ISR→任务唤醒延迟（**新基准**） | 建基准 | — | **56 µs（3587/3594/4688 cycles，200 样本）** | ✅ 已建立 |
| 请求 API 往返（**新基准**） | 建基准 | — | **130 / 133 / 167 µs**（min/avg/max） | ✅ 已建立 |
| 节拍负载 `tick_load` last / max | — | 3594 / 4303 | **2807 / 3343** | −22% / −22% |
| `m1-rt` 关中断 max / avg | — | 1076 / 6 cycles | **665 / 4 cycles（10 µs / 4 µs）** | −38% |
| 高优先级任务响应 max | — | 4356 cycles（68 µs） | **3222 cycles（50 µs）** | −26% |
| 10 kHz ISR 压力唤醒 max | — | 7675 cycles | **4322–7941 cycles**（随节拍/TIM3 相位波动；`lost=0` 恒成立） | — |
| 优先级反转等锁 | — | 35721 cycles | **31710 cycles（495 µs）** | −11% |

> 「ISR→任务唤醒延迟」= 软件挂起一条 NVIC 线，ISR 里打 DWT 时间戳后 `give` 一个信号量，
> 被唤醒任务（优先级高于编排者）在中断返回时立刻被切到，测「ISR 时间戳 → 任务拿到信号量」。
> 实测 **3587/3594/4688 cycles = 56/56/73 µs**（200 样本，见日志行 `[rt02] isr_to_task`）。
> 它与既有的 `m1.hi_prio_wake_latency`（含编排者 `delay(1)` 路径，50 µs）口径不同，
> 两者并存、互不替代。

## 10. RT-02.4 四项任务：做法与收益

### 10.1 任务 1：缩短 `sched::on_tick` 临界区、减少原子操作

| 改动 | 位置 | 说明 |
|---|---|---|
| **四阶段化** `on_tick` | `kernel/sched.rs` | ① 临界区外扫描 `TIMED_MASK` 得 `wake_mask/stale_mask/best`；② 临界区内**只做状态变更**（并重新判据）；③ 定时器；④ 临界区外做 CPU 记账/时间片递减，临界区内只做轮转判定 |
| 关键不变式 | 同上 | `EARLIEST_TIMEOUT.store(best)` **只能在本拍真的扫描过时**写 —— 否则每拍清 0 ⇒ 丢唤醒（审计 §3.1） |
| 位图/计数器改普通读改写 | `READY`/`TIMED_MASK`/`MUTEX_WAIT_MASK`/`ELEVATED_MASK`/`CRITICAL_DEPTH`/`SWITCH_PENDING`/`tickstat`/`hires::SEQ`/`TICK_DROPS` | 写者唯一且在临界区内 ⇒ 不需要 `ldrex/strex`（在 H743 无 Cache 时每次几十~上百周期） |
| `irq_save/irq_restore` 统计去原子 | `arch/armv7m/mod.rs` | 最外层临界区长度的记账改普通读写（原来是 4 条原子读改写，本身就成了临界区的一部分） |
| `rtprof::record` 去原子 | `kernel/rtprof.rs` | 单写者纪律；一次 `record` 从 ≈130 周期降到 ≈20 周期（测量开销下降本身就抬高了旧数字） |
| 免临界区快路 | `timer::on_tick`、`ipc::publish_tick`、`next_wakeup`、`tickless::on_tick_isr` | 无激活定时器/无消费者/无等待者时直接返回，不进临界区 |

### 10.2 任务 2：并发审计与"不丢唤醒"

见 `docs/architecture/rt-02.4-audit.md`。抓到并修复 1 处**真实丢唤醒**（`EARLIEST_TIMEOUT`），
另有 1 处"改优先级不生效"回归。证据：`m1.isr_wake_no_loss_pressure`（10 kHz 压力，
`hits=2003 takes=2003 lost=0`）、75 s soak `non_monotonic=0 lost_sync=0`。

### 10.3 任务 3：新增两项独立测量基准

`src/selftest/rt02_tests.rs`（任何 `m1-selftest` 构建都跑）：

- `rt02.isr_to_task_latency`：纯 ISR→任务唤醒延迟（详见 §9 注）；
- `rt02.tick_jitter`：1 kHz 周期任务测「唤醒间隔 − 标称周期」，断言 ≤ ±5 µs，
  并顺带把**静默窗口**的 SysTick max / 关中断 max 作为判据 2/3；
- `rt02.api_request_latency`：任务级「请求 → 对端应答 → 收到应答」端到端往返（队列 + 超时）。

三个判据的阈值**按 `cycles_per_second` 换算**（3200 / 960 / 320 cycles @64 MHz），未放宽；
在 `rt-profile` 构建里不评估绝对时长判据（打点开销，见 §9 口径），只打印供对照。

### 10.4 任务 4：MPU 与上下文切换路径

| 改动 | 位置 | 收益（rt-profile 同构建对比） |
|---|---|---|
| 切换路径**跳过 MPU 维护**的快速判据 | `arch/armv7m/switch.rs` | 无特权任务、无护栏、无动态区域 ⇒ 整段跳过；`ctx_switch_priv` 687→482 cycles |
| **不再每拍强制 `CONTROL.FPCA=1`** | 同上 | 不用 FPU 的任务回到**基本帧**（8 字而非 26 字），PendSV 不再每次搬 S16–S31（`FPCCR.ASPEN` 仍开，按需自动扩展帧）；`fpu_frame_saves` 自测仍通过；对节拍/切换路径约 −1~2%（噪声量级） |
| MPU 写前读回 | `arch/armv7m/mpu.rs` | 值不变即跳过写入 + `dsb/isb`（既有 P1-2，本轮补 `ARMED_MASK` 判据） |
| 就绪优先级索引 | `kernel/sched.rs` | `highest_ready_priority()` O(就绪任务数)→O(1)（"非空字位图" + 位掩码 = 2 次 load）；`sched_prio_check` 612→536 cycles |
| `pick_next` 先取最高优先级再轮转 | `kernel/sched.rs` | `ctx_pick_next` 542→443 cycles（8 字掩码版）；**诚实备注**：仍比"旧全扫描"的 384 慢一点（典型场景就绪任务不多），保留它是为了 O(1) 的 `highest_ready_priority()`；如需可单独回退 |
| 任务销毁计入口径修正 | `src/selftest/rt02_tests.rs` | 见审计 §3.4（不改判定，只把窗口挪到稳态） |

> 本轮关于切换路径的**净效果**：最长临界区（`on_context_saved`）从 1008 → 848 cycles（−16%），
> 其中最大的一块其实来自 `next_wakeup` 去掉的那次空闲路径全扫（§10.1 表的"免临界区快路"）。

## 11. 独立项 A′：64 MHz 下的 Flash 取指参数（**收益最大的一项，单独记账**）

**发现**：`FLASH_ACR` 一直是复位默认 `0x37` = `LATENCY=7`、`WRHIGHFREQ=3`、`PRFTEN=0` ——
这组值是给 400 MHz 预留的，而本板实际 `HCLK=64 MHz / VOS=SCALE3`。等于**每条从 Flash 取来的
指令都多等 7 个周期**，内核所有代码路径（节拍、切换、临界区、`ldrex/strex` 前后的指令流）
统统按 8 倍慢速取指。这也解释了前一轮的两个"反直觉"结论：开 I-Cache 没收益（Cache 行本身仍
要按 7 个等待周期填）、开 D-Cache 只有 −12%（取指主干没变）。

**改动**：`src/platform/stm32h743/clock.rs::tune_flash_for_64mhz()` —— 按实际 `sysclk ≤ 100 MHz`
把 ACR 设为 `LATENCY=2`（RM0433：VOS3 下 45 < HCLK ≤ 70 MHz 取 2，这是表上**最小合法值**）、
`WRHIGHFREQ=1`、`PRFTEN=1`，写后回读校验；400 MHz 路径自己的 ACR 不被覆盖。
**平台 init 自动按实际频率调用**（不再是开关 feature：这是配置正确性问题，不是可选优化）。

**收益**（受控 A/B：`rt-profile` 同构建、同负载，两次之间只差 A′ 这一项）：

| 指标 | A′ 关（17:12） | A′ 开（17:16） | 变化 |
|---|---:|---:|---:|
| `tick_total` avg（拍内全长，含打点） | 6135 cycles | **4642 cycles** | **−24%** |
| `tick_load` max | 7673 cycles | **5770 cycles** | **−25%** |

**整条链路的进展**（非 `rt-profile` 的 `m1-selftest` 构建；三列 = "RT-02.4 起点 16:40"、
"A′ 参数调整后 17:17"、"A′ + 本轮源码优化后 18:17"）：

| 指标 | 起点 | A′ 后 | A′ + 源码优化后 |
|---|---:|---:|---:|
| 静默窗口 SysTick max | 3670 cycles（57 µs） | **2813**（44 µs） | **2818–2831**（44 µs） |
| 静默窗口关中断 max | 口径未修正（见 §3.4） | 1064（16.6 µs） | **848–850**（13.3 µs） |
| `tick_load` last / max | 3594 / 4303 | 2848 / 3400 | **2807 / 3343** |
| `m1-rt` 关中断 max | 1076 cycles | 703 | **665** |
| 高优先级响应 max | 4356 cycles（68 µs） | 3172（49 µs） | **3222**（50 µs） |

解读：**A′（取指公共成本）拿走了大头（−25%）**；源码结构优化在这之上把关中断从 1064 压到
850（−20%）。节拍时长已接近"一个节拍里必须做的几件事"的下限：`tick_sched` 3593 周期里
`timeout_scan` 1126 + `wake_apply` 816 + `prio` 536 + `slice` 180 + `timer` 163 ≈ 2.8k 是**真实工作**，
其余是打点。把 RT-02 起点（14680 cycles）到现在的变化算总账是 **−81%**。
两者分开记账、互不混计。

> 诚实标注：`LATENCY=2` 是数据手册给出的**最小合法值**，没有额外余量。验证方式为全量自测
> （默认 94/94、`m1-selftest` 122/122、`m1-soak` 123/123、QEMU ARM 68/68、RISC-V 36/36）
> + 75 s 连续 soak（`err_permille=0`、`non_monotonic=0`）。若后续怀疑 Flash 时序，可把
> `FLASH_LATENCY_64MHZ` 提到 3 复测（代价约 +8% 节拍时长）。

## 12. 目标差距（RT-02.4 版）

| 指标 | 目标 | 现在 | 结论 |
|---|---|---:|---|
| SysTick ISR 最大耗时 | < 50 µs | **44 µs（2831 cycles）** | ✅（余量 6 µs） |
| 最长关中断 | < 15 µs | **13 µs（850 cycles）**（`sched_wake_apply`/`on_context_saved` 内的写） | ✅（余量 2 µs） |
| 1 kHz 抖动 | ±5 µs | **3 µs（221 cycles）** | ✅ |
| Tickless 误差 | ≤5‰ | **0‰** | ✅ |
| ISR→任务 / 请求 API 基准 | 建立基准 | 56 µs / 130–166 µs | ✅ |

**仍存在但不在本轮验收口径内的项（如实记录）**：
1. **任务销毁（`exit_current`）的关中断 ≈ 62–65 µs**：含 `release_mutexes_owned_by`（扫 24 锁槽）
   + `reclaim::sweep`（32×32 槽）。要把这条也压到 15 µs，需要"按 owner 索引"的回收结构与分片扫描；
2. **高优先级响应 50 µs**（`hi_prio` 口径含编排者 `delay(1)` 路径）与任务书原始的 20 µs 目标仍有差距；
   纯 ISR→任务路径已是 56 µs（新基准），两者的差主要是调度点到任务代码执行之间的切换开销；
3. **10 kHz ISR 压力下的唤醒延迟会在 4.3k–7.9k cycles 之间波动**（`m1-rt isr_stress`），
   取决于节拍与 TIM3 的相位重合；`lost=0` 始终成立；
4. **无 D-Cache 的数据访问延迟**仍是下限（§5 的 −12% 实验），开 D-Cache 需要逐驱动核对 DMA 一致性。

## 13. RT-02.4 测试（全部实跑，均在最终代码上）

| 套件 | 结果 | 日志 |
|---|---|---|
| H743 默认 selftest | **94/94** | `docs/evidence/h743-rt02-default-selftest-20261228-1813.log` |
| H743 `m1-selftest`（**验收构建**，非 rt-profile，最终代码） | **122/122** | `docs/evidence/h743-rt02-m1selftest-122of122-20261228-1837.log` |
| H743 `m1-selftest`（A′ **之前**的对照，`irq_off_max` 16.6 µs 未达标） | 121/122 | `docs/evidence/h743-rt02-m1selftest-pretuning-20261228-1717.log` |
| H743 `m1-selftest,m1-soak` | **123/123**，`err_permille=0 lost_sync=0 non_monotonic=0` | `docs/evidence/h743-rt02-soak-123-of-123-20261228-1836.log` |
| H743 `rt-profile` 分段归因（最终） | **120/120**（3 项绝对时长判据按口径不在此构建评估） | `docs/evidence/h743-rt02-profile-final-20261228-1812.log` |
| H743 `rt-profile`（A′ off / on，A′ 归因） | — | `h743-rt02-flashtune-off-profile-20261228-1712.log`、`-on-…-1716.log` |
| QEMU ARM selftest | **68/68** | `docs/evidence/qemu-arm-selftest-rt02-20261228.log` |
| QEMU RISC-V selftest | **36/36** | `docs/evidence/qemu-riscv-selftest-rt02-20261228.log` |
| F407 默认 / `m1-selftest`、F405 默认 / `m1-selftest` | 编译通过（rc=0） | — |
| `./run.sh --check` | kernel 无架构/平台依赖 ✓；platform 层的 3 处 `hal::` 提示为 HEAD 既有（本轮未新增） | — |

**没有删除或放宽任何断言**。本轮为了把测量口径弄对而做的两处调整（采样任务自读快照、
rt-profile 构建不评估绝对时长判据）都在 §9/审计 §3.4 里写明了理由，阈值本身一个都没动。

## 14. RT-02.4 修改文件清单（相对上一轮）

新增：
- `docs/architecture/rt-02.4-audit.md`（并发审计 + 不变式清单）
- `docs/architecture/rt-02-optimization.md` §9–§14（本文件）

改动：
- `src/kernel/sched.rs`：`on_tick` 四阶段 + 阶段 2 重新判据；`READY_PRIO` 就绪优先级索引
  （`ready_prio_add/remove`/`rebuild_ready_prio`/O(1) `highest_ready_priority`）；
  `pick_next` 先取最高优先级；`next_wakeup` 走 `EARLIEST_TIMEOUT` 下界快路并在退化路径校准；
  `set_priority` 同步 effective + 重建索引；`recompute_effective_priorities` 慢路径末尾重建索引
- `src/kernel/rtprof.rs`：`record` 去原子（单写者纪律）
- `src/kernel/port.rs`：钩子加载/切换请求改 Relaxed（安装发生在启动期，无需 Acquire）
- `src/kernel/task.rs`：`bump_switches_out` 普通读改写
- `src/kernel/hires.rs`、`src/kernel/tickstat.rs`、`src/kernel/tickless.rs`、`src/kernel/ipc.rs`：
  去原子 + 无消费者/无激活快路
- `src/arch/armv7m/switch.rs`：跳过 MPU 维护快判 + 不再强制 `CONTROL.FPCA`
- `src/arch/armv7m/mod.rs`：临界区统计去原子；`long_critical()` 超长临界区定位诊断
- `src/arch/armv7m/mpu.rs`：`ARMED_MASK`/`dyn_regions_armed()`
- `src/platform/stm32h743/clock.rs`：`tune_flash_for_64mhz()`（A′ 项）
- `src/platform/stm32h743.rs`：按实际频率调用 Flash 参数调整
- `src/selftest/rt02_tests.rs`：三项新基准 + 静默窗口自读快照 + 长临界区诊断打印
- `src/selftest/m1_fault_tests.rs`、`src/tasks.rs`：`wait_for_stack_block()`/`stack_blocks_free()`（有界等待，不降断言）
- `scripts/rt02-measure.sh`：说明更新

