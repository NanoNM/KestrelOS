# M3-2 Kernel 成熟化（PerCpu / 统一等待模型 / Event & Mailbox）

> 日期：2026-12-23 ｜ 基线：`refactor/architecture-m1` ｜ 阶段：M3-2
> 前置：`docs/architecture/m3-kernel-audit.md`（审计）、`m3-1-peripheral-config.md`。

## 1. 改动

### 1.1 PerCpu 抽象（N=1，公开 API 不变）

- 新模块 `src/kernel/percpu.rs`：`PerCpu<T>`（`const fn new`、`get()`、`get_for(cpu)`）、
  `MAX_CPUS = 1`、`cpu_id()`（默认 0；端口可用 `install_cpu_id` 安装真实来源）。
- 迁移"语义上每核一份"的全局单例到 `PerCpu<T>`：
  - `sched`：`TASKS`、`READY`、`CURRENT`、`COUNT`、`GUARDED_TASKS`、`IDLE_INDEX`；
  - `port`：`CRITICAL_DEPTH`、`SWITCH_PENDING`。
- 所有公开函数签名/行为不变（`sched::current_index()` 等仍是无参访问器；内部走 `PerCpu::get()`）。
- 未迁移的全局单例（`time::TICK_COUNT`、`timer::SLOTS`、`hal::reclaim` 表等）保留原有形态并记录为
  多核前待办（见 §4）；M3 不实现 SMP（任务书 §8）。

### 1.2 统一等待/唤醒/超时模型

- 新模块 `src/kernel/wait.rs`：`deadline_of(timeout)`、`remaining_ticks(deadline)`、
  `arm_wait(bitmap, obj, clear, kind, timeout_ticks)`、`disarm_wait`、`wake_one`、`wake_all`。
- `ipc::deadline_of` 改为委托 `wait::deadline_of`（超时换算唯一实现）；既有 `Queue`/`Semaphore`/`Mutex`
  的等待纪律保持原样（新原语在 `wait.rs` 之上实现，不重写已验证子系统）。
- `WaitKind` 增 `Event`；`WaitKind`/`WakeReason`/`WaitError`/`Timeout` 仍是统一类型。
- 规则（写入 `wait.rs` 模块文档）：检查条件→登记等待位图→阻塞 必须在同一 `port::critical` 内；
  等待位图为任务下标位图并由 `waitreg` 登记清除函数；唤醒按有效优先级最高者；恢复后先清位再重试；
  超时用绝对 tick；ISR 只做非阻塞操作。

### 1.3 Event（事件组）与 Mailbox（邮箱）

- `src/kernel/event.rs`：`Event`（`set`/`set_from_isr`/`clear`/`get`/`get_and_clear`/`satisfied`/
  `try_wait`/`wait(mask, wait_all, clear_on_exit, timeout)`/`waiter_count`/`wakes`）。
  共享对象语义：多任务等待同一事件组；`set` 置位并唤醒等待者；等待者重试条件保证虚假唤醒安全。
- `src/kernel/mailbox.rs`：`Mailbox<WORDS>`（单槽，不覆盖）：`try_post`/`try_take`/`post`/`take`/
  `is_full`/`counters`；满/空分别 `SendError::Full`/`RecvError::Empty`，阻塞超时 `WaitError::Timeout`。
  等待/唤醒/超时复用 `wait.rs` 与 `WaitKind::{Send,Receive}`。
- 未改动 `Queue`/`Semaphore`/`Mutex` 的实现；未引入静态块内存池（按授权暂不实现）。

## 2. 验证

| 环境 | 结果 |
| --- | --- |
| QEMU ARM（`./run.sh --selftest`） | **44/44**（原 41 + 3 条新断言，含纯度检查） |
| QEMU RISC-V（`./run.sh --arch riscv --selftest`） | **35/35**（原 32 + 3） |
| F405 实机 release selftest | ✅ **60/60**（`自测结果 : 60/60 通过`、`自测结论：全部通过`；三条新断言 `api.event_group`/`api.mailbox`/`kernel.percpu_single_core` 实机 `[通过]`），`docs/evidence/f405-release-selftest-60-m3-2-2026-12-23.log`；日志头 `尝试 1/3`（第 1 次 attach 即成功）。**此前两次 KI-037 瞬态失败（run 1 + 唯一重试）原始日志保留**：`docs/evidence/f405-release-selftest-60-m3-2-2026-12-23-run{1,2}-transient-attach-exception.log`（同阶段 IWDG 复位瞬间 attach 丢会话，无固件失败行）；用户授权后在 `scripts/hw.sh` 加了仅针对该签名的自动重连（`a0b701c`），随后一次通过 |

> 另：M3-2 新增断言后 F405/F407 release 的 `.bss` 曾溢出 1316 B，修复方式是把只被轮转公平性测试任务使用的 `RR_A_STACK`/`RR_B_STACK`（不参与任何 DMA）在 F4 平台下放进 `.ccmram`（提交 `22e9a77`），DMA 缓冲区仍在 SRAM；release 链接通过（`.bss` 止于 `0x2001e4fc`，RAM 上限 `0x20020000`）。

新增断言（双 ISA）：`api.event_group`、`api.mailbox`、`kernel.percpu_single_core`。

## 3. 风险 / 兼容性

- `PerCpu::get()` 每次访问会读一次 `cpu_id()` 钩子（未安装时为常量 0，1 次原子读）；对调度热路径
  的影响在实机自测中体现为仍通过（未做周期级对比）。
- `PerCpu<T>` 仅在"每核一份"语义上抽象了存放；SMP 仍需 PerCpu 多槽、跨核锁与 IPI（M3 未实现）。
- `Event::set` 唤醒所有等待者（条件满足者在返回前清位）；大量等待者时唤醒开销 O(n)，符合当前任务上界 19。
- Mailbox 是单槽非覆盖；需要多消息缓冲请用 `Queue`。

## 4. 未做 / 后续（M3 外）

- 其余全局单例（`time::TICK_COUNT`、`timer` 槽表、`tickless`/`tickstat` 计数、`hal::reclaim` 表）的
  PerCpu 化：多核设计时统一处理（见 `docs/architecture/multicore-constraints.md` §2）。
- 静态块内存池：按授权不在 M3 实现。
- `Mutex`/`Semaphore`/`Queue` 改为复用 `wait.rs` 的严格化重构：本阶段不重写已验证子系统。
