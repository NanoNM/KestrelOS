# Kestrel IPC 设计说明（M6 第一版）

> 实现：`src/kernel/ipc.rs`；实测：`docs/logs/m5-m6-log.md` 与 `docs/riscv-port-log.md`。
> 2026-12-18 第二轮补充：阻塞 `send/receive` 已改为"检查 + 登记 + 阻塞"整体位于**同一个临界区**
> （修复了原先两步之间的丢唤醒窗口）；信号量与优先级继承互斥锁见 `src/kernel/sync.rs` 与
> `docs/logs/m7-sync-log.md`。自测套件已由 14 条扩展到 20 条，本文引用的 IPC 断言全部保留通过。

## 1. 定位

Kestrel 的 IPC 以**固定容量异步消息队列**为主。这里的"异步"首先指：**发送者提交消息
后可以继续执行**，不要求引入 Rust `async fn`/Future 执行器。消息被复制进队列的定长
环形缓冲，接收者在之后任意时刻取走。

第一版优先选择"容易证明正确、执行时间有界、单人可维护"，而不是无锁或通用对象系统。

## 2. 类型与内存布局

```rust
pub struct Queue<const CAP: usize, const WORDS: usize> { /* ... */ }
pub static Q: Queue<4, 2> = Queue::new(); // 4 条消息，每条 2 个 u32 字
```

- 消息 = `[u32; WORDS]`，值语义复制；无堆、无引用计数、无生命周期问题。
- 环形缓冲：`head`（最旧消息下标）、`count`（当前条数）；写入位置 `(head + count) % CAP`。
- 状态全部为原子量，但**多字段一致性由临界区（`kernel::port::critical`）保护**：
  入队/出队/关闭/等待位图更新都在临界区内；临界区内只做一次定长拷贝与常数次原子操作。
- 等待者用 `u32` 位图表示（bit i = 任务槽位 i 正在等待），当前调度器 `MAX_TASKS = 12`；
  超过 32 个任务需要扩展位图（当前编译期上限 8，不会触发）。

## 3. API 与精确语义

| API | 成功 | 失败/边界 |
| --- | --- | --- |
| `try_send(&msg)` | 入队（FIFO 尾部） | `Full`：队列满，**消息未写入、不覆盖旧消息**；`Closed` |
| `try_receive(&mut out)` | 取走最旧一条写入 `out` | `Empty`：队空且未关闭；`Closed`：队空且已关闭（关闭后残留消息仍可取走） |
| `send(&msg, timeout)` | 返回 `Ok(())` 时消息已入队 | `Err(Timeout)`：**消息未被写入**，调用方仍持有原值；`Err(Closed)` |
| `receive(&mut out, timeout)` | 返回 `Ok(())` 时 `out` 已写入一条消息 | `Err(Timeout)`：`out` 未被修改；`Err(Closed)` |
| `close()` | 幂等；唤醒全部等待者；之后发送一律 `Closed` | 队列中已入队的消息仍可被 `try_receive` 取走 |
| `len()/is_empty()/is_full()/is_closed()` | 近似/当前快照（无临界区读，仅诊断） | — |
| `full_events()/sent_count()/received_count()` | 诊断计数 | — |

`Timeout`：

- `Immediate`：不阻塞；满/空立即返回 `Err(Timeout)`（等价于 `try_*` 的失败语义）；
- `Ticks(n)`：最多等待 `n` 个系统节拍；在 `n == 0` 时立即失败；
- `Forever`：一直等待直到事件发生或队列关闭。

## 4. 阻塞/唤醒协议（无丢失唤醒）

发送（接收完全对称）的循环：

```text
loop {
    try_send
      ├─ Ok / Closed        → 返回
      └─ Full
           ├─ Immediate     → Err(Timeout)
           ├─ 已到 deadline → Err(Timeout)
           └─ 在同一个临界区里：
                  send_waiters |= (1 << current)
                  sched::block_current(WaitKind::Send, remaining, queue)
              （临界区退出时端口提交切换；任务在此处被换出）
              被唤醒后：send_waiters &= ~(1 << current)；回到 loop 顶部重试
}
```

关键点：

1. **登记等待者与进入阻塞在同一个临界区内完成**。若分成两步，中断可能正好在两步之间
   腾出空位并"唤醒等待者"，而此时本任务尚未进入 Blocked，导致唤醒丢失、白白睡到超时。
2. **入队/出队成功才唤醒**一个等待者：优先选择等待位图里**优先级最高**的任务
   （同优先级取下标小者），由 `sched::wake_highest_waiter` 完成。被唤醒者若优先级高于
   当前任务，调度器立即请求抢占（Cortex-M：挂起 PendSV；RISC-V：`ecall` 或陷阱挂起标志）。
3. **阻塞 API 带重试循环**：被唤醒后重新检查条件（防止多条消息被更高优先级接收者先取走
   之类的伪唤醒）；依据绝对截止 tick 计算剩余等待时间，`delay` 同理，所以不会因重试而
   累积漂移。
4. **唤醒原因**记录在 TCB 的 `wake_reason`（Event/Timeout），阻塞 API 读取后清零；当前
   阻塞循环主要依据"条件是否满足 + 截止时间是否已到"作判断，原因字段供诊断与后续扩展。
5. 超时精度受系统节拍限制：`Ticks(n)` 实际等待为 `n..=n+1` tick（量化 + 中断调度抖动）。

## 5. 并发模型与 ISR 规则

- 单核；生产者/消费者可以是任意任务，或中断上下文（节拍事件就是 ISR 生产、任务消费）。
- **ISR 中只允许**：`try_send` / `try_receive` / `close` / 只读计数访问。
  它们有界、不阻塞、不分配、不调用用户代码。
- **ISR 中禁止**：`send(.., Ticks/Forever)`、`receive(.., Ticks/Forever)`、打印、无限循环。
- ISR 的 `try_send` 可能唤醒更高优先级任务并请求切换：Cortex-M 上这是在中断里挂起
  PendSV，等所有中断/异常返回后由 PendSV 完成切换；RISC-V 上在陷阱上下文（`MIE=0`）
  只置挂起标志，由陷阱返回路径统一调用 `sched::on_context_saved`。
- 临界区长度：一次 `WORDS` 字拷贝 + 若干原子操作 + 最多 8 位等待位图扫描。
  不持锁执行任何外部代码。

## 6. 节拍事件通道：`TICK_EVENTS`

```rust
pub static TICK_EVENTS: Queue<8, 1> = Queue::new();
```

- `kernel::time::on_tick()` 每个节拍调用 `ipc::publish_tick(now)` → `TICK_EVENTS.try_send(&[now])`；
- 队列满时**显式丢弃并计数**（`ipc::tick_dropped()`），绝不阻塞中断、不覆盖未消费事件；
- 任何任务都可以用 `TICK_EVENTS.receive(&mut buf, Timeout::Forever)` 阻塞等待下一拍；
- 自测 `ipc.isr_tick_events`：清空积压后 `delay(3)`，应取到 3（允许 3..=4，取决于清空与
  延时之间是否恰有一拍到达）条、且丢弃计数不增加；
- 演示固件 `pulse` 任务持续消费该通道并按整秒产生心跳日志。这证明"ISR 非阻塞发布 →
  任务阻塞消费 → 优先级唤醒"的完整链路在两个 ISA 上语义一致。

容量 8 @200 Hz 约 40 ms 的突发吸收能力；长期消费不足表现为 `tick_dropped()` 增长 ——
这是可观测的过载信号。

## 7. 消息大小、拷贝成本与容量选择

- 单条消息 `WORDS` 个字，入队/出队各一次拷贝（编译器对定长小数组通常展开为 load/store）。
- 容量 `CAP` 与字长 `WORDS` 均在编译期决定，队列实例静态分配；RAM 占用 = `CAP*WORDS*4` 字节 + 元数据。
- 发送路径最坏执行时间与队列当前长度无关（O(1)）；唤醒路径 O(MAX_TASKS) = O(8)。
- 建议：事件/命令用 `Queue<N, 1..=4>`；大块数据传指针/索引（所有权与生命周期需上层协议保证），
  不要在实时消息里复制大缓冲。

## 8. 优先级与实时性

- 唤醒选择最高优先级等待者，而不是 FIFO 等最久者：保证高优先级消费者醒来即可抢占。
- 队列本身不持锁执行用户代码，因此不存在"持有 IPC 锁被低优先级任务阻塞"的经典反转路径。
- 若将来引入互斥锁，需要另行设计并测试优先级继承/天花板（交接文档 §13.4）；当前**没有**
  互斥锁，也没有相关承诺。

## 9. 已知限制（第一版明确不做）

1. 没有权限检查、句柄、对象生命周期管理（交接文档 §13.6 明确推迟）；队列都是 `static`。
2. 没有通知计数（信号量）语义；可用容量 1 的队列表达，但多一次拷贝。
3. 没有零拷贝/共享内存通道；没有广播（一个接收者消费一条消息）。
4. 消息按 `u32` 字传输，字节序/对齐由调用方约定（当前两个目标均为小端 32 位）。
5. 关闭后的"排空语义"是"残留可读、空则 Closed"；不提供强制丢弃 API。
6. 超时精度等于节拍分辨率；没有高分辨率超时。
7. 未做形式化验证；正确性依据是临界区协议、不变量与 QEMU 上确定性的行为测试。

## 10. 自测对照（`src/selftest.rs`）

| 断言名 | 覆盖点 |
| --- | --- |
| `ipc.full_returns_full_without_overwrite` | 容量 4：装满、第 5 次 `try_send` 与 `send(Immediate)` 均失败；最旧消息仍为 0 号；腾位后新消息排尾；合计 FIFO 1,2,3,4 |
| `ipc.empty_returns_empty` | 空队列 `try_receive` → `Empty` |
| `ipc.immediate_timeout` | `Immediate` 在满/空时立即 `Err(Timeout)` |
| `ipc.blocking_timeout_accuracy` | `receive(Ticks(3))` 返回 `Timeout`，实测 3..=4 tick |
| `ipc.blocking_receive_woken_by_sender` | 低优先级响应者阻塞接收；高优先级编排者发送后被唤醒并取到 42 |
| `sched.wake_preempts_lower_priority` | 优先级 2 的发送者唤醒优先级 6 的接收者后，"发送返回后立即读计数器"已被加一 —— 证明唤醒立即抢占 |
| `ipc.isr_tick_events` | ISR 节拍事件可被任务取走、无丢弃 |
| `ipc.blocking_send_woken_by_receiver` | 容量 2 预填 2 条；发送者第 3 条阻塞；接收者取走后被唤醒完成发送；总序列 1,2,10,20,30 |
| `ipc.close_wakes_blocked_receiver` | `close()` 唤醒 Forever 阻塞接收者，返回 `Closed` |
| `ipc.operations_on_closed_queue_fail` | 关闭后 `try_send`/`try_receive` 返回 `Closed` |
