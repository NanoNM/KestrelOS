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

## 8. 修改文件清单

见 §10 diffstat（17 个已改文件 + 4 个新文件）。
