# M5 固定优先级抢占调度 + M6 有界异步 IPC —— 实施记录（Cortex-M4 / QEMU 已通过）

> 日期：2026-12-18（延续 2026-11-14 的 M4 记录）
> 适用范围：`arch-armv7m` + `platform-qemu-mps2-an386`（已实测）；RISC-V 端口见 `docs/riscv-port-log.md`。
> 结论口径：**只有实际构建 + QEMU 运行输出验证过的能力才写成"已通过"**。
>
> **历史说明**：本记录写于 M5/M6 完成时，当时自测为 14 条、`MAX_TASKS = 8`、ARM 任务栈 512 字。
> 2026-12-18 第二轮新增同步原语后扩展到 **20 条 / 12 个任务 / ARM 栈 1024 字**，详见
> `docs/logs/m7-sync-log.md`；本文的 14 条断言全部保留并持续通过。

## 1. 结构演进：库 + 双固件入口

原来单 bin（`src/main.rs`）无法让同一内核在两个 ISA 上被验证。现在：

```text
src/lib.rs                  内核库 kestrel：kernel / text / arch(单选) / platform(单选) / runtime / selftest / demo / console
src/bin/arm.rs              Cortex-M 固件入口（只有 #[entry] → runtime::boot）
src/bin/riscv.rs            RISC-V RV32 固件入口（自有 _start → runtime::boot）
Cargo.toml                  feature 单选架构/平台/语言/运行模式
```

依赖方向：`bin → runtime → platform → arch → kernel → text`。
`kernel/` 不出现任何架构/平台标识符；内核需要 CPU 做的事（请求切换、开关中断）通过
`kernel::port` 注册的**函数指针钩子**完成（依赖倒置）。

自动化约束：`./run.sh --check` 机械扫描 `src/kernel/` 中的架构关键字（排除 `//!` 文档行）。

## 2. M5 调度器（`src/kernel/sched.rs`、`src/kernel/task.rs`）

| 设计点 | 实现 |
| --- | --- |
| 调度模型 | 单核、固定优先级（数值越大越高）、可抢占 |
| 就绪结构 | `u32` 位图，`MAX_TASKS = 8`；O(N) 选最高优先级，常数上界、无堆、无递归 |
| 不变式 | **正在运行的任务不在就绪位图中**；位图位置 1 ⇔ 状态 Ready 且可被选中 |
| 同优先级轮转 | 每任务时间片默认 2 tick；只有存在同优先级就绪同伴时才轮转；高优先级任务时间片到期不会被低优先级抢占 |
| 更高优先级就绪 | 无论由节拍超时还是 IPC/显式唤醒导致，立即请求抢占 |
| 阻塞 | `block_current(kind, timeout_ticks, obj)`：写等待信息 → Blocked → 临界区外请求切换 |
| 超时 | 每任务绝对截止 tick（0 = 无限）；`on_tick` 扫描 N≤8 个槽位，回绕安全比较 |
| 延时 | `delay(n)` / `delay_until(deadline)`：绝对截止 + 循环，被提前唤醒自动缩短剩余时间 |
| 让出 | `yield_now()`：Running → Ready（暂不入位图），切换时按轮转次序入位图 |
| 唤醒 | `wake(index)`、`wake_highest_waiter(mask)`、`wake_all(mask)` |

**TCB 新增字段**（`src/kernel/task.rs`）：`priority`、`base_slice`、`state` 增加 `Blocked`、
`wait_kind`（None/Delay/Send/Receive）、`wake_tick`、`wake_reason`（None/Event/Timeout）、
`wait_obj`（仅诊断）、`slice`。

**上下文切换判据**：`PendSV`/陷阱入口仍然"保存当前 → `sched::on_context_saved(saved)` →
恢复返回值"。M5 起 `on_context_saved` 可以返回同一个上下文（当前任务仍是最该跑的），
此时架构层不计入"真实切换次数"（`CONTEXT_SWITCHES` 仅在 `next != saved` 时自增）。
`PENDSV_ENTERED`/`entered_count` 仍统计入口次数。

## 3. 内核 ↔ 端口契约（`src/kernel/port.rs`）

三个函数指针：`switch: fn()`、`irq_save: fn() -> u32`、`irq_restore: fn(u32)`。
平台初始化时调用 `kernel::port::install(...)`。

- **请求切换是惰性的**：Cortex-M 为 `SCB::set_pendsv()`；RISC-V 为 `ecall`（立即陷入陷阱）。
- **临界区内请求切换会被延迟**：`port::critical` 维护嵌套深度；只有最外层恢复中断后
  才调用端口钩子。否则 RISC-V 会在 `MIE=0` 下切到新任务，导致"定时器再也不响"。
- 中断路径（节拍）不通过钩子：端口在中断返回前直接决定是否切换（Cortex-M 在
  `SysTick` 里 `if need { request_reschedule() }`；RISC-V 在陷阱返回前统一决策）。

Cortex-M 端口对应实现：`arch::armv7m::cpu::{request_switch, irq_save, irq_restore, idle}`；
`irq_save/restore` 直接读写 `PRIMASK`（令牌化、可嵌套）。

## 4. M6 有界异步 IPC（`src/kernel/ipc.rs`）

`Queue<const CAP: usize, const WORDS: usize>`：固定容量环形缓冲，消息为 `[u32; WORDS]`。

| API | 语义 |
| --- | --- |
| `try_send(&msg)` | 满 → `Err(Full)`，**不覆盖**；不阻塞；ISR 可用 |
| `try_receive(&mut out)` | 空 → `Err(Empty)`；ISR 可用 |
| `send(&msg, Timeout)` | 阻塞直到入队 / `Err(Timeout)`（消息未写入）/ `Err(Closed)` |
| `receive(&mut out, Timeout)` | 阻塞直到取到 / `Err(Timeout)` / `Err(Closed)` |
| `close()` | 幂等；唤醒全部等待者；之后操作返回 `Closed`（残留消息仍可取走） |
| `Timeout` | `Immediate` / `Ticks(n)` / `Forever` |
| 统计 | `full_events()`、`sent_count()`、`received_count()`、`len()` |

- 元数据与消息体访问都在 `port::critical` 内，临界区长度有界（一次拷贝 + 位图扫描 ≤ 8 位）。
- 入队/出队成功后用 `sched::wake_highest_waiter` 唤醒等待者中**优先级最高者**；若高于当前
  任务则立即抢占。
- 阻塞循环：条件不满足 → 登记等待位图 + `block_current`（在同一临界区内完成，避免丢失唤醒）
  → 被唤醒后摘除自己 → 重试；超时按绝对截止 tick 计算剩余时间。
- **内核自带节拍事件通道** `TICK_EVENTS: Queue<8, 1>`：`time::on_tick()` 里 `try_send(now)`；
  满则丢弃并 `tick_dropped()` 计数。这是 ISR → 任务的非阻塞 IPC 真实例子，两个 ISA 共用。

## 5. 控制台/文本层

- `src/console.rs`：256 B 栈上缓冲的 `fmt::Write`，按平台单选后端（ARM 半主机 `SYS_WRITE0`；
  RISC-V 16550 UART）。`exit(code)`：ARM 半主机 `SYS_EXIT`；RISC-V syscon test-finisher。
- `src/text/{mod,zh,en}.rs`：新增 `ArchName`、`TaskLine`、`SelftestResult`、`SelftestSummary`、
  `RrCounts`、`QueueStats`、`TickChannelStats`、`DelayAccuracy`、`IpcMessage` 等消息；
  新增断言/状态常量。`text` 仍是叶子层（只依赖 `core`）。

## 6. 运行时与自测套件

- `src/runtime.rs`：`boot()` = 横幅 → `platform::init()` → M2 计时自检（仅当平台提供宿主
  参考时钟）→ 分发到 `selftest::start()`（`--features selftest`）或 `demo::start()`。
  `spawn()` 准备静态栈并注册任务；`start_scheduler()` 调 `sched::start_first()` 后进入端口启动路径。
- `src/selftest.rs`：8 个静态任务（`orch` 优先级 7、`idle` 0、`pre_hi` 5、`pre_lo` 1、
  `rr_a/rr_b` 3、`resp` 2、`wakee` 6），14 条断言，见文件头注释。只使用中性端口 API，
  RISC-V 端口实现同名契约后**同一份文件**直接运行。
- `src/demo.rs`：常驻演示。5 个任务（task0 6 / pulse 4 / task1 3 / logger 2 / idle 0）：
  - 保留 M1–M4 基线输出（ARM 专属检查用 `cfg` 保留）；
  - `pulse` 消费 ISR 节拍通道，每整秒向有界 `LOG_Q` 投递心跳；
  - task0/task1 在周期点**非阻塞**投递一条日志请求（满则丢弃并计数）后，**再**直接打印
    一行周期状态报告 —— 后者是刻意保留的 M3/M4 回归诊断输出（含 PSP/水位/哨兵），
    不属于"实时路径"推荐做法；日志通道演示的是"实时任务不等待慢设备"的服务模型；
  - `logger` 是控制台服务的唯一所有者，阻塞接收日志请求并打印 —— M7 "驱动任务"的最小雏形。

## 7. 实测输出（Cortex-M4 / QEMU mps2-an386）

构建：`cargo +stable build --features selftest`（无 warning）。
运行（QEMU 直接调用，半主机退出码即进程退出码）：

```text
里程碑 M1：启动成功
里程碑 M2：节拍源已启动（200 Hz）
...
M2：重调度路径正常（tick=200, pendsv=200）
--------------------------------
自测套件
  [通过] sched.priority_order
  延时精度     : 实测 5 tick（期望 5）
  [通过] sched.delay_accuracy
  轮转观测     : A=43xxx B=47xxx，窗口内切换 N 次
  [通过] sched.round_robin_fairness
  [通过] sched.time_slice_preempts
  [通过] ipc.full_returns_full_without_overwrite
  [通过] ipc.empty_returns_empty
  [通过] ipc.immediate_timeout
  延时精度     : 实测 3 tick（期望 3）
  [通过] ipc.blocking_timeout_accuracy
  [通过] ipc.blocking_receive_woken_by_sender
  [通过] sched.wake_preempts_lower_priority
  节拍通道     : 取出 3 / 丢弃 0
  [通过] ipc.isr_tick_events
  [通过] ipc.blocking_send_woken_by_receiver
  [通过] ipc.close_wakes_blocked_receiver
  [通过] ipc.operations_on_closed_queue_fail
--------------------------------
  自测结果     : 14/14 通过
自测结论：全部通过
QEMU exit=0
```

（轮转 A/B 计数是每次运行的实测值，因宿主调度略有差异；判据是两者都 >0 且比值 ≤4。）

常驻演示（`./run.sh --timeout 3`）可观察到：M3/M4 基线（PSP、局部变量在栈内、R4–R11
已恢复、双栈分离）全部为真；五个任务按优先级运行；`logger` 打印出工作任务的异步日志与
`pulse` 的整秒心跳。

### 已知现象：M2 计时自检在宿主负载高时偶发 >2%

同一固件在空闲宿主上偏差 <=2%（"节拍时序正常"），并行构建/多个 QEMU 同时跑时可能出现
2.x% 的偏差被判"可疑"。这是宿主调度抖动，不是节拍配置回归（重新单独运行即恢复）。
`ReschedOk tick≈pendsv` 在调度启动前仍成立；调度启动后 PendSV 仅在需要时挂起（见 §2）。

## 8. 截至本节点的已知限制

1. 没有互斥锁/优先级继承/优先级天花板；队列本身不持锁运行用户代码，暂无反转路径；
2. 没有 `Suspended`/任务退出；所有任务静态、生命周期贯穿固件；
3. FPU 上下文未保存（目标 `thumbv7em-none-eabi` 未开 FPU；RISC-V 目标无 F 扩展）；
4. 没有 MPU/MMU 隔离、系统调用、权限/句柄对象；
5. 仅 QEMU 仿真通过；真实 STM32F405/H743/雅特力与真实硬件最坏时序均未验证；
6. x86-64 / LoongArch / MIPS 端口未开始；
7. IPC 无超时精度保证高于 1 tick；`Ticks` 超时误差受节拍周期限制。
