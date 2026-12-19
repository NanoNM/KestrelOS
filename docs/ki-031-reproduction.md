# KI-031 复现与取证记录（2026-12-20，STM32F407 实机）

> 对应登记：[`docs/known-issues.md`](known-issues.md) KI-031（🟥 OPEN，未修复）。
> 本文只记录**可重复的复现步骤、原始读数和据此得出的判断**；判断写明了证据边界。
> 原始 RTT 日志：[`docs/evidence/f407-release-selftest-2026-12-20.log`](evidence/f407-release-selftest-2026-12-20.log)、
> [`docs/evidence/f407-debug-selftest-2026-12-20.log`](evidence/f407-debug-selftest-2026-12-20.log)。

## 0. 结论速览

- **复现成功**：F407 上 `debug` 自测固件打印到 `自测套件` 一行后**再无任何 RTT 输出**（20 s 超时，`hw.sh` 返回 1）；
  同一份 `src/selftest.rs` 的 `release` 自测固件在同一块板上 **37/37 全部通过**（含本轮新增的 FPU / tickless / 每任务栈底护栏断言）。
- **核心没有死机**：SWD 读回 `TICK_COUNT` 仍在增长，但速率只有 **≈572 拍/s**（标称 1000 拍/s）；
  每次 halt 采样都落在 **SysTick 异常（IPSR=15）** 里；`PendSV` 处于挂起，`CURRENT` 恒为 0，`READY=0x0003fffe`（17 个任务就绪却一个也没被调度上 CPU）；tickless 计数全 0（idle 从未运行）。
- **判断（基于上述直接测量，高置信度）**：`debug`（未优化）构建里 **SysTick 每拍的内核记账工作耗时超过了 1 ms 节拍周期**。
  SysTick 退出前已再次被挂起，而它与 `PendSV` 同为最低优先级 `0xF0`、不能互相抢占 → CPU 一直被尾链回 SysTick 处理函数，
  **线程模式饿死**：任务不再推进（RTT 冻结），但节拍中断仍在按"每次结束时已被重新挂起"的节奏空转。
  这与早期 `docs/realtime-measurements-f407.md` 的实测一致（debug 下 tick 循环 18197 周期 = **1.137 ms @16 MHz > 1 ms**）；
  K6–K12 又在每拍路径上加了工作（定时器 8 槽扫描、CPU 时间记账、就绪扫描），本次实测已退化到 **≈1.75 ms/拍**。
- **不是** MPU（此前已排除）、**不是** 任务栈溢出（K3 的栈底哨兵 `fail_fast` 没有触发任何输出）、**不是** 用户态死锁。
- **状态不变**：KI-031 仍 🟥 OPEN；本次只做到"可重复复现 + 根因取证"，没有改任何代码，debug 实机自测仍未通过。

## 1. 复现步骤

环境：J-Link（`1366:0101:000000123456`）+ 通电的 STM32F407VE + probe-rs 0.32.0；仓库根目录执行。

```bash
probe-rs list                               # 应列出 [0]: J-Link -- 1366:0101:000000123456 (J-Link)
probe-rs info --protocol swd --speed 1000 -v # 加 -v 才能看到 Debug Port: DPv1 … Cortex-M4（自动识别芯片名会失败，见 §4 备注）

# 对照：release 自测 → 37/37，退出码 0
./hw.sh --selftest --speed 1000 --timeout 25 --log f407-release-selftest.log

# 复现 KI-031：debug 自测 → 打印到「自测套件」后停住，20 s 超时，退出码 1
./hw.sh --debug --selftest --speed 1000 --timeout 20 --log f407-debug-selftest.log
```

本次两条命令的实际收尾：

```
# release
01:26:55.917:   自测结果     : 37/37 通过
01:26:55.917: 自测结论：全部通过
OK: 实机自测通过（release 构建应显示 37/37；debug 构建在实机上有停滞问题，见 KI-031）
hw_rc=0

# debug
01:26:09.873: 自测套件
!! 实机自测未通过或没有结论行（看上面日志；exit 1）
hw_rc=1
```

> 备注：开机后第一次 `probe-rs info`（自动选芯片）报 `The connected chip could not automatically be determined`，
> `hw.sh` 的 `download` 首次也可能报 `Target device did not respond` 并自动复位重试一次；之后同一次会话内一直稳定。
> 之前"探针无响应"是当时的板子/探针状态，不是永久故障。

## 2. release 自测（37/37）——首次在 F407 实机跑通当前全量断言

关键 `[diag]` 行（完整日志见 `docs/evidence/f407-release-selftest-2026-12-20.log`）：

| 断言 | 实机 diag 摘要 |
| --- | --- |
| `api.task_create_with_param` | `param_seen=0x5a too_big_rejected=true tasks=18` |
| `api.task_delete_reuse` | `slot_reused=true stack_reused=true pool_bits=2 live_now=18` |
| `api.stack_size_classes` | `caps=256/512/1024 found=3 distinct=true used_during=0x000015 freed=3 used_after=0x000000 live=16` |
| `api.task_notification` | `count=3 bits=0xb timed_out_ticks=3 cleared=true retired=true live_back=true` |
| `api.recursive_mutex_and_lock_timeout` | `rec_ok=true to_held=true to_timeout ok=true ticks=3 prio_restored=true rec_timeout ok=true ticks=3 depth_intact=true` |
| `api.software_timer` | `periodic_fires=3 oneshot_fires=1 stopped_ok=true reset_left=3 stop_requested=true svc_gone=true` |
| `api.task_cpu_time` | `elapsed=10 spin_delta=10 orch_delta_while_sleeping=0 retired=true stable_after_retire=true` |
| `api.fpu_context_saved_on_switch` | `fpu_frame_saves=14 ctrl_readback=0x6 a_switches=6 b_switches=6` → **FPU 上下文（K9/M8）实机通过** |
| `api.tickless_idle` | `suspends=1 credited=20 max_bulk=20 delay20_elapsed=20 delay1_elapsed=1` → **tickless 实机通过** |
| `m7.per_task_stack_guard` | `stack_lower=0x20006008 region0_enabled=true rbar=0x20005fe0 expect_base=0x20005fe0 rasr=0x10000009 cleared_for_orch=true` → **每任务护栏实机通过** |

→ **实机证据更新**：STM32F407 release 自测 **37/37**（不再只是旧 25 条的 25/25）；H743 仍是旧的 22/25，本次未接 H743 板。

## 3. debug 固件停滞时的 SWD 取证

方法：debug 自测固件烧录复位后运行，用 `probe-rs read b32 <地址> <字数>` 读内存映射寄存器/静态量；
用 `probe-rs debug --chip STM32F407VE --protocol swd --speed 1000 -c "break" -c "info reg" -c quit <debug ELF>` halt 后读寄存器与 PC，
再用 `c` 恢复。地址取自 `target/thumbv7em-none-eabihf/debug/KestrelOS` 的 `llvm-nm`。

### 3.1 静态量与系统寄存器读数

| 量 | 地址 | 读数（debug 固件运行中） | 含义 |
| --- | --- | --- | --- |
| RTT 上行 `wr_off` | `0x20000184` | 固定 `0x0000015c`（间隔 1 s 以上多次读取不变） | 固件不再写任何日志字节；不是 attach 丢包 |
| `time::TICK_COUNT` | `0x20002004` | `83075 → 86216`，5.49 s 内 +3141 = **≈572 拍/s**（后续样本 87004 / 89373 / 91727 / 94061 / 96432 仍在涨） | 节拍中断仍在发生并完成，但速率只有标称 1000 的 ~57% |
| `sched::CURRENT` | `0x2001f918` | `0`，连续 5 次采样不变 | 当前任务始终是 0 号，没有发生切换 |
| `sched::READY` | `0x2001f324` | `0x0003fffe`，连续 5 次不变 | 位 1..17 共 **17 个任务就绪**，却没人运行 |
| `sched::COUNT` | `0x2001f320` | `0x12`（18） | 18 个槽在用 |
| `SCB->ICSR` | `0xE000ED04` | `0x0400F80F` / `0x0000080F` 交替 | `VECTACTIVE=0x0F`（异常 15 = SysTick）**每次都正在 SysTick 里**；`RETTOBASE=1`（bit11）；`PENDSTSET`(bit26) 时有时无；**`PENDSVSET`(bit28) 从未置位** |
| `SCB->SHPR3` | `0xE000ED20` | `0xF0F00000` | SysTick 优先级 `0xF0`、PendSV `0xF0`：**同优先级、最低** |
| `SCB->SHPR2` | `0xE000ED1C` | `0x00000000` | SVCall 优先级 `0x00`（最高） |
| `SCB->SHCSR` | `0xE000ED24` | `0x00010800` | SYSTICKACT 置位（与 ICSR 一致） |
| `SYST_CSR / RVR / CVR` | `0xE000E010` / `14` / `18` | `0x00010007`（ENABLE\|TICKINT\|CLKSOURCE）、`0x3E7F`=15999、CVR 每次不同 | 16 MHz / 16000 = 1 kHz，SysTick 本身配置正确、在跑 |
| tickless 计数（`BULK_IN_FLIGHT/CREDITED/MAX_BULK/SUSPENDS`） | `0x200069ec`..`f8` | 全 0 | 空闲任务从未运行，未进入 tickless |

### 3.2 halt 后的寄存器（8 次独立采样）

`xPSR` 的 IPSR 低 8 位全部是 `0x0F`（15）：**8 次 halt 全部落在 SysTick 处理函数内**。SP 在 CCM 的 MSP（`0x1000fbxx–0x1000fcxx`）。
PC / LR 符号化（`llvm-symbolizer`）全部在节拍处理调用图里：

| # | PC | PC 符号 | LR（调用点）符号 |
| --- | --- | --- | --- |
| 0 | `0x0800151c` | `Atomic<usize>::load` | `timer::on_tick::{closure}`（timer.rs:310） |
| 1 | `0x08015fd2` | `TaskSlot::get`（task.rs:734） | `sched::on_tick::{closure}`（sched.rs:389） |
| 2 | `0x0800e082` | `<usize as SliceIndex<[TaskSlot]>>::get` | `[TaskSlot]::get::<usize>`（经 `TaskTable::get`） |
| 3 | `0x08005b92` | `ipc::Queue<8,1>::try_send::{closure}`（ipc.rs:216） | `Atomic<bool>::load` |
| 4 | `0x08015aa8` | `Task::effective_priority`（task.rs:366） | `sched::highest_ready_priority`（sched.rs:128） |
| 5 | `0x080084d2` | `Option<u8>::map_or::<bool, highest_ready_priority::{closure}>` | `sched::on_tick::{closure}` |
| 6 | `0x08001ede` | `atomic_load::<u8>` | `Atomic<bool>::load` |
| 7 | `0x08015a98` | `Task::effective_priority`（task.rs:364） | `sched::on_tick::{closure}` |

→ 观察到的全部是 **tick 路径**（`sched::on_tick` 的超时唤醒扫描、`highest_ready_priority`、`timer::on_tick`）在反复执行；
没有任何任务入口（`orch_entry` / 各测试任务）或空闲循环的 PC。

## 4. 对照测量（同一块板、同一探针）

| 固件 | `TICK_COUNT` 地址 | 读数 | 速率 | `ICSR` 采样 |
| --- | --- | --- | --- | --- |
| F407 **debug** 自测（停滞中） | `0x20002004` | `83075 → 86216`（5.49 s） | **≈572 拍/s**（≈1.75 ms/拍） | 每次都在 SysTick（`VECTACTIVE=15`） |
| F407 **release** 演示固件（调度正常） | `0x20000904` | `9188 → 15400`（6.50 s） | **≈955 拍/s**（含两次 SWD 读取停顿，≈1000） | 采样时 `0x00000000` = 线程模式 |

历史独立证据（`docs/realtime-measurements-f407.md`，本轮之前实测）：
同一平台 debug 构建 `tick_interval` 平均 **18197 周期 = 1.137 ms @16 MHz**（release 构建 998.75 µs）——debug 每拍开销已经超过 1 ms；
本轮在 18 个任务 + K6–K12 新增的每拍工作（软件定时器扫描、CPU 时间记账等）之后进一步恶化到 ≈1.75 ms/拍。

## 5. 判断与边界

**能下的结论**（有直接测量支撑）：

1. F407 debug 自测停滞可重复复现；RTT 冻结不代表 CPU 停了：节拍中断仍在跑，只是比标称慢。
2. 停滞时 CPU 处于 SysTick 异常上下文，`PendSV` 挂起但拿不到 CPU，没有任何任务被调度；`READY` 有 17 个任务就绪。
3. SysTick 与 PendSV 同为最低优先级 `0xF0`；SysTick 每拍实际耗时（≈1.75 ms）> 节拍周期（1 ms），退出前下一次已挂起 →
   同优先级下 `PendSV`（异常号 14）**不能抢占正在执行的 SysTick**，只能等它返回；而它每次都"立刻又有新的 SysTick 在等"。
4. release 构建同一颗芯片、同一份自测源码 37/37 通过，release 演示固件的 tick 速率正常（≈1000 拍/s）且在采样时处于线程模式。

**不能下的结论（未取证）**：

- H743 的 debug 停滞与 release 22/25（非特权任务 3 条失败、`param_seen=0x0`）是否同因：本次没有 H743 板，未复测；
- 没有直接测量"单次 SysTick 处理函数入口到出口的周期数"，每拍耗时是由 `TICK_COUNT` 增长速率反推（≈1/572 s）；
- 没有单独证明 18 个任务的 `sched::on_tick` 里哪一段最贵（`effective_priority` / `highest_ready_priority` / `TaskSlot::get` 都被采样到）；
- 未实施任何修复。

## 6. 修复方向（可选，均未实施）

- **工程纪律（立即生效）**：实机自测/实时性证据一律用 **release**；debug 构建只用于功能调试，且当前 1 kHz 节拍 + 18 个任务下
  debug 内核每拍工作已超周期，`debug` 自测在实机上**必然**停滞（不是偶发）。
- **减负**：精简 `sched::on_tick` 的每拍扫描（例如维护就绪位图缓存最高优先级，避免每拍对 19 个槽反复 `TaskSlot::get` / `effective_priority`）；
  或给节拍处理加 `#[inline(always)]` / `opt-level` 覆盖仅内核热路径（`[profile.dev.package]` 之类）让 debug 构建也够快。
- **可观测性**：给节拍处理加"上一拍耗时"诊断（DWT `CYCCNT` 或平台周期钩子），超周期时在 diag 里计数/打印 `tick_overrun`；
  本次是靠 halt + 读内存才看出来的，内核自身没有报警。
- **不要**只把 SysTick 优先级调到高于 PendSV：那只会让 SysTick 抢走原本能留给线程的残片时间，线程仍然饿死；根因是超周期。
- **对 H743**：拿到板后先按 §1 跑 `release`/`debug` 两种自测，再用 §3 的同一套读法确认是否同因。
