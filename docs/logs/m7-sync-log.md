# M7 同步原语：计数信号量 + 优先级继承互斥锁 —— 实施与实测记录

> 日期：2026-12-18（第二轮）
> 范围：架构无关内核 `src/kernel/sync.rs` + 调度器优先级继承 + 自测扩展；Cortex-M4 与 RISC-V RV32 两个端口均验证。
> 结论：**两个 ISA 的 debug / release / 英文自测均 20/20 通过，QEMU 退出码 0，构建零 warning。**

## 1. 做了什么（对照交接文档 §13.4 / §13.7）

交接文档要求："优先级反转处理（例如优先级继承）需在互斥锁引入后单独设计和测试。"
本轮把**锁协议**与**优先级语义**一起设计、一起实现、一起验证，并顺带完成计数信号量：

| 原语 | API | 要点 |
| --- | --- | --- |
| `Semaphore` | `new(initial)`、`try_take() -> bool`、`take(Timeout) -> Result<(), WaitError>`、`give() -> Option<usize>`、`count()` | 计数通知；give 计数加一（饱和到 u32::MAX）并唤醒**有效优先级最高**的等待者；take 支持 Immediate / Ticks(n) / Forever |
| `Mutex` | `new()`、`lock()`、`try_lock() -> bool`、`unlock()`、`owner() -> Option<usize>`、`has_waiters()` | **非递归**、无超时、带优先级继承；解锁**定向移交**给有效优先级最高的等待者，避免"解锁后被中间优先级任务抢走" |

两者都是 `const fn new()`，可直接 `static`；都在 `port::critical` 内完成状态迁移，不分配内存。

## 2. 调度器改动：有效优先级与继承重算（`src/kernel/sched.rs`、`task.rs`）

- TCB 新增 `effective_priority: AtomicU8`（初值=基础优先级）与 `wait_owner: AtomicUsize`
  （等待互斥锁时记录持有者任务下标，否则 `usize::MAX`）。
- **调度器所有优先级比较改用有效优先级**：`highest_ready_priority`、`pick_next`、
  `start_first`、时间片同优先级判断、`should_preempt`、`wake_highest_waiter`/`select_highest_waiter`。
  基础 `priority()` 保留用于显示与重算基准。
- `recompute_effective_priorities()`：每次从基础优先级出发，反复扫描所有
  `Blocked + WaitKind::Mutex` 的任务并把其有效优先级传播给 `wait_owner`，单调上升到不动点
  （最多 `MAX_TASKS` 轮；N ≤ 12，O(N²) 有界）。因此**链式继承**（H 等 M 的锁、M 等 L 的锁）
  自然被覆盖；重算只在阻塞/唤醒/解锁边界发生，不在节拍中断路径。
- 调用点：`block_current` 在 `kind == Mutex` 标记阻塞后；`wake` / `wake_all` /
  `wake_highest_waiter` 唤醒后；`Mutex::unlock` 移交/释放后。
- `MAX_TASKS` 从 8 提到 **12**（u32 位图支持到 32）：自测现在有 8 个调度/IPC 任务 +
  4 个同步任务同时驻留。

## 3. Mutex 协议细节

```text
lock:
  owner == NONE      → owner = me；返回（未阻塞路径）
  owner == me        → 协议错误（非递归）：debug_assert 后返回
  否则               → waiters |= bit(me)；TCB.wait_owner = owner；
                       sched::block_current(Mutex, timeout=0, obj=self)
                       （block_current 内重算：owner 有效优先级 ≥ me 的）
  被唤醒后           → 清自己的等待位；若 owner == me 直接认领返回；否则重试

unlock（仅 owner；非 owner 被忽略并 debug_assert）:
  waiters != 0 → w = select_highest_waiter(waiters)
                 owner = w；清 w 的等待位；sched::wake(w)（定向移交）
  waiters == 0 → owner = NONE
  重算继承优先级（撤回自己的提升；链式靠不动点）
```

- **定向移交**（handoff）与"解锁后让等待者抢"的区别：后者存在窗口，中间优先级任务可能在
  等待者重新检查前 `try_lock` 成功，导致本应拿到锁的高优先级任务再次阻塞。前者在解锁的
  同一临界区里把 `owner` 直接写成选中者；等待者被调度回来后**看到 owner == 自己必须直接
  认领**（这曾经是实现中的一个真实 bug：最初把这条路径误判为"递归加锁"，一唤醒就触发
  `ASSERT_MUTEX_NOT_RECURSIVE` 停机；已修复并保留注释与用例）。
- **非递归**互斥锁：同任务重复加锁属于协议错误。
- 等待超时未提供（锁等待是永久等待）；需要超时请用信号量/队列。已知限制见 §7。

## 4. 本轮发现并修复的三个真实内核缺陷（重要，防止回归）

> 2026-12-18 第三轮补充：以上缺陷与后续新缺陷统一迁入 **`docs/known-issues.md`**（KI-019…KI-022），
> 并由第三轮新增的 `--neg` 负向测试骨架守护（`./run.sh --neg recursive` 等）。其中"递归加锁在 release
> 下静默成功"的新发现与修复见该册 KI-003；`docs/logs/m7-protection-log.md` 记录 M7 保护域第一切片。

### 4.1 嵌套临界区提前开中断（`src/kernel/port.rs`）

旧实现每一层 `critical` 都 `irq_save()`/`irq_restore(token)`：内层进入时中断已被外层屏蔽，
内层 `irq_save` 返回"已屏蔽"令牌；内层退出时按该令牌"恢复"，等于**在仍处于外层临界区时
重新打开了中断**。原来的 IPC 临界区嵌套层次浅、未暴露；引入同步原语后（take/lock 的
外层临界区里调用 `block_current`，后者内部又进临界区）触发了破坏不变式的竞态，表现为
`UsageFault: failed exception return integrity check`。

修复：只有**最外层**临界区保存/恢复中断状态并提交挂起的切换；内层只增减深度。

### 4.2 IPC 阻塞路径的丢失唤醒窗口（`src/kernel/ipc.rs`）

旧 `send`/`receive` 先 `register_waiter()`（一次临界区）→ 再 `block_current()`（另一次临界区）。
若中断恰好在这两者之间入队/出队并尝试唤醒，会看到等待位已置但任务尚未 Blocked（被
`wake_highest_waiter` 跳过），随后任务才睡下；`Timeout::Forever` 下即永久丢失唤醒。
文档原先声称"同一临界区"，但代码并非如此 —— 本轮已把"检查条件 + 登记等待者 + 阻塞"
整体放进**一次** `port::critical`（信号量与互斥锁同样遵循该模式），并更新注释；14 条旧断言
全部保持通过。

### 4.3 ARM 自测编排者栈溢出（`src/arch/armv7m/task.rs`）

新增用例后 orch 的栈水位达到 511/512 字、栈底哨兵被覆盖（`high_water_words()` 直接观测到），
导致随后切换时帧损坏。将 ARM `TASK_STACK_WORDS` 从 512 提到 **1024**（4 KiB/任务；12 个任务
约 48 KiB，QEMU RAM 4 MiB 足够）。RISC-V 端口原本就是 1024 字。**教训**：格式化输出很吃栈；
哨兵与高水位是发现这类问题的有效工具；该常量仍未经过真实最坏路径标定。

## 5. 新增自测用例（`src/selftest.rs`：14 → 20 条）

新增 4 个任务（槽位 8–11）上电后先阻塞在各自的"发令信号量"上，不干扰前 14 条：

| 槽位 | 名字 | 优先级 | 角色 |
| --- | --- | --- | --- |
| 8 | `pi_lo` | 1 | 互斥锁持有者，持锁自旋并计数，等待 `PI_RELEASE` |
| 9 | `pi_hi` | 6 | 高优先级求职者：锁被占时阻塞（触发继承），被移交后回执并解锁 |
| 10 | `pi_mid` | 3 | 中优先级忙任务：继承失效时它会抢占持锁者 —— 关键对照 |
| 11 | `sem_taker` | 2 | 先 `take(Ticks(2))` 验超时，再阻塞等待 `give` 唤醒 |

| # | 断言 | 判据 |
| --- | --- | --- |
| 15 | `sync.semaphore_timeout` | `take(Ticks(2))` 返回 `Timeout`，实测耗时 2 或 3 tick |
| 16 | `sync.semaphore_give_wakes` | 轮询确认等待者已 `Blocked + Notification` → `try_take()` 为 false → `give()` 返回该等待者下标并唤醒它；等待者成功取走计数后回报 `count == 0` |
| 17 | `sync.semaphore_counting` | 连续两次 `give`（无等待者）计数为 2；`try_take` 两次 true 后 `count` 依次 1→0；第三次 false |
| 18 | `sync.mutex_inherits_priority` | 观测窗口内：`pi_lo` 有效优先级 == 6（= `pi_hi` 基础优先级）、`pi_hi` 为 `Blocked + Mutex`、`owner == pi_lo`、第三者 `try_lock()` 失败 |
| 19 | `sync.pi_prevents_inversion` | 同一窗口内 `pi_lo` 自旋进度 > 0，而中优先级 `pi_mid` 进度 **== 0**（若继承失效，`pi_mid` 会抢占 `pi_lo` 并留下非零进度） |
| 20 | `sync.mutex_handoff_releases_cleanly` | 放行后收到 H_LOCKED/H_DONE/L_DONE/M_DONE 四个回执；所有权最终为空；`pi_lo` 有效优先级恢复为 1；`pi_mid` 放行后确实运行（进度 > 0）；编排者可重新 `try_lock` 并在解锁后 owner 为空 |

确定性说明：用例 16 采用**状态轮询**（最多 8 tick）而不是固定 `sleep(1 tick)`，因为若
下一拍恰好立刻到来，编排者会被提前唤醒而等待者尚未重新阻塞（RISC-V 上实际观察到该竞态）。
用例 18/19 的观测窗口是"编排者睡 2 tick"：期间 `pi_hi` 先运行并阻塞在锁上，`pi_lo` 以提升
后的优先级自旋，`pi_mid` 虽已就绪但优先级 3 < 6 从未获准运行。

## 6. 实测结果（2026-12-18）

| 配置 | 命令 | 结果 |
| --- | --- | --- |
| ARM Cortex-M4 / QEMU mps2-an386 debug | `./run.sh --check --selftest` | 纯度检查 OK；**20/20 通过**；QEMU 退出码 0；连续 3 次稳定 |
| ARM release | `./run.sh --release --selftest` | **20/20 通过**；退出码 0 |
| ARM 英文 | `./run.sh --lang en --selftest` | **20/20 passed**；退出码 0 |
| RISC-V RV32IMAC / QEMU virt debug | `./run.sh --arch riscv --selftest` | **20/20 通过**；退出码 0；连续 3 次稳定 |
| RISC-V release | `./run.sh --arch riscv --release --selftest` | **20/20 通过**；退出码 0 |
| RISC-V 英文 | `./run.sh --arch riscv --lang en --selftest` | **20/20 passed**；退出码 0 |
| 构建 warning | ARM default/selftest、RISC-V selftest | 0（`grep -c warning` 无输出） |

实测输出摘录（ARM debug）：

```text
  轮转观测     : A=44768 B=49474，窗口内切换 9 次
...
  [通过] sync.semaphore_timeout
  [通过] sync.semaphore_give_wakes
  [通过] sync.semaphore_counting
  [通过] sync.mutex_inherits_priority
  [通过] sync.pi_prevents_inversion
  [通过] sync.mutex_handoff_releases_cleanly
--------------------------------
  自测结果     : 20/20 通过
自测结论：全部通过

== 自测结束：QEMU 退出码 0 ==
OK: 自测通过
```

实测输出摘录（RISC-V debug）：

```text
  轮转观测     : A=11156 B=23056，窗口内切换 9 次
...
  [通过] sync.semaphore_timeout
  [通过] sync.semaphore_give_wakes
  [通过] sync.semaphore_counting
  [通过] sync.mutex_inherits_priority
  [通过] sync.pi_prevents_inversion
  [通过] sync.mutex_handoff_releases_cleanly
--------------------------------
  自测结果     : 20/20 通过
自测结论：全部通过

== 自测结束：QEMU 退出码 0 ==
OK: 自测通过
```

（轮转/延时具体数值每次运行略有波动，判据为区间/比值；两条 ISA 均连续多次通过。）

## 7. 已知限制（本轮新增原语的边界）

1. 互斥锁非递归、无超时、无优先级天花板、无死锁检测；等待者按有效优先级排序，非 FIFO。
2. 优先级继承只覆盖互斥锁等待链；若持锁者阻塞在队列/信号量上，提升不会沿该等待继续传播。
3. `recompute_effective_priorities` 为 O(N² × MAX_TASKS) 扫描，仅在阻塞/唤醒/解锁边界执行；
   N=12 时开销很小，但任务容量很大时需换成按持有者链增量维护。
4. 信号量不区分"计数通知"与二进制事件；没有关闭/所有权语义。`give` 在已有等待者时先加
   计数再唤醒一个等待者，被唤醒者重试取用；若中间有更高优先级任务抢先 `take`，原等待者会
   重新阻塞（标准信号量允许的"抢占式取用"）。自测保证了可判定场景，未证明无饥饿。
5. 没有覆盖链式继承的自测（算法按不动点实现；本轮仅单层继承有确定性用例）。
6. 全部验证仍只在 QEMU 仿真环境；无真实硬件时序/延迟数据。

## 8. 如何回归

```bash
cd ~/projs/KestrelOS
./run.sh --check --selftest
./run.sh --release --selftest
./run.sh --lang en --selftest
./run.sh --arch riscv --selftest
./run.sh --arch riscv --release --selftest
./run.sh --arch riscv --lang en --selftest
```

预期：每个命令最后输出 `20/20 …`、`全部通过`/`all checks passed`、`QEMU 退出码 0`、`OK: 自测通过`。

---

## 9. 第三轮补充：链式继承用例与验证工具缺陷（2026-12-18）

- **链式继承已实测**（KI-005 关闭）：`MAX_TASKS` 12 → 16，新增 `chain_c/chain_b/chain_a/chain_mid`（槽位 12–15）
  与两条断言（`sync.mutex_chained_inheritance`、`sync.mutex_chained_handoff_restores`），自测 20 → **22 条**，
  双 ISA debug/release/英文全部通过。变异测试（不动点只跑一轮）**只**让 T21 失败 → 用例确实判别多级传播。
  设计细节、时序处理（轮询状态而非固定 sleep；放行 C 时同时叫停 MID 以免 C 回落后被抢占）见
  `docs/known-issues.md` KI-005 与 `KestrelOS_handover.md` §16.5。
- **验证工具缺陷 KI-025**：ARM 固件 `console::exit(1)` 曾被映射成 QEMU 退出码 0（半主机原因码永远 0x20026），
  使失败自测被 `run.sh` 报成通过。已修复为 0x20026 / 0x20023 区分，失败现在传播为脚本退出码 1。
  详见登记册 KI-025。**含义：本轮之前"自测通过"的日志结论行必须结合退出码一起看；退出码判定现已可信。**
- 已知限制（§7）不变：互斥锁无超时/无死锁检测、继承不沿信号量/IPC 等待链（KI-002 / KI-004）。

