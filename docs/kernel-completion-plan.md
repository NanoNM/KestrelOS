# 内核补全计划（把 KestrelOS 内核做到 "1.0 可用"）

> 目标（用户指令："将 os 内核完善到 100%"）：把 **内核层**（`src/kernel/` + 架构端口里与内核语义相关的部分 +
> `src/tasks.rs` 门面）补齐到与成熟小型 RTOS 内核同等的机制完整度，并为每一项给出**可复现的实测证据**
> （QEMU ARM/RISC-V 自测断言或负向测试；真实芯片可复测时再补实机）。
>
> 范围边界：**不包含** HAL/外设驱动（SPI/I2C/定时器…）、中间件（文件系统/网络/CLI）、C ABI —— 那些在
> `docs/flight-controller-roadmap.md` 的 M10–M14 与长期生态项里。本清单只解决"内核机制缺什么"。
>
> 规则照旧：每次只加一类能力；每项完成 = 代码 + 自测/负向断言 + QEMU 双 ISA 回归 + 文档（本文件勾选 +
> 下表进度 + `docs/known-issues.md` §3 追加 + README 数字同步）。未验证的不写成已完成。

## 0. "100%" 的定义

当且仅当下列 K1–K12 全部勾选 ✅、且以下回归同时成立：

```bash
./run.sh --check --selftest && ./run.sh --release --selftest && ./run.sh --lang en --selftest
./run.sh --arch riscv --selftest && ./run.sh --arch riscv --release --selftest
./run.sh --neg recursive && ./run.sh --neg unlock-not-owner && ./run.sh --neg mpu-guard
./run.sh --arch riscv --neg mpu-guard && ./run.sh --neg unpriv && ./run.sh --neg stack-overflow   # 后者 K3 引入
./hw.sh --selftest        # F407 release 实机通过（板子/探针可用时）
```

## 1. 清单与状态

### K1 — 周期延时 API（`vTaskDelayUntil` 对应物）✅
- `tasks::delay_until(deadline)`（绝对节拍、回绕安全）与 `tasks::delay_periodic(last_wake, period) -> next`。
- 断言 `api.delay_periodic_no_drift`（双 ISA）：周期 4 tick × 5 轮，每轮唤醒落在期望 ±1 tick 内、总耗时 ≤ 20+1 tick。
- 证据：ARM QEMU 27/27、RISC-V QEMU 25/25（debug/release/英文）。

### K2 — 运行时修改优先级（`vTaskPrioritySet` 对应物）✅
- `Task.priority` 改为原子量；新增 `Task::set_priority`、`sched::set_priority(index, prio)`（临界区内改基础优先级 →
  重算有效优先级（继承量按新基础重算）→ 若就绪任务应抢占则 `request_switch`）、`tasks::set_self_priority(prio)`。
- 断言 `api.set_self_priority_preempts`（双 ISA）：复用 `app_param` 任务（优先级 2，阻塞在 `PRIO_GO` 信号量）；
  orch（7）唤醒它后把自己降到 1 → 必须立即被抢占（助手置位 `PRIO_HELPER_RAN`）→ 恢复 7 并校验
  `priority()==effective_priority()==7`。diag：`armed=true lowered=true preempted=true restored=true prio_ok=true`。

### K3 — 运行时栈溢出检测（切换时检查哨兵 → 快速失败）✅
- `kernel::task::STACK_GUARD_WORD = 0xDEAD_BEEF` 成为内核层唯一常量，两个架构端口的 `TaskStack::prepare`
  都引用它写入栈底哨兵；新增 `Task::stack_guard_intact()`（volatile 读 `stack_lower` 一个字并比较）。
- `sched::on_context_saved` 在每次任务被换出（保存上下文）时检查该任务的哨兵：被破坏 →
  `crate::fail_fast(text::ASSERT_STACK_OVERFLOW)`（中文/英文两套文案都已加），正常路径只多一次 volatile 读+比较。
- 负向测试 `./run.sh --neg stack-overflow`（双 ISA）：测试任务把自身栈底哨兵改写为 `0x41414141` 后
  `yield_now()` 触发切换 → 必须 `FAIL-FAST: 任务栈溢出：…` 停机。若检查失效，任务会打印 `NEG_NOT_DETECTED` 并以非零码退出。
- 实测：`./run.sh --neg stack-overflow`（ARM debug）`OK: 负向测试通过`；`./run.sh --arch riscv --neg stack-overflow`
  `OK: 负向测试通过`；其余四条负向用例与 27/27、25/25 自测全部不回归。限制：只能发现"写到栈底最低一个字"的溢出
  （宽跳过的写入可能漏报；MPU 栈护栏是更严格的做法，见 K12）。

### K4 — 每任务可配置栈大小与栈池弹性 ✅
- ✅ 已完成：`arch::current::task::TaskStack` 与 `InitialStack` 改为**按栈字数参数化** `TaskStack<const WORDS: usize = TASK_STACK_WORDS>`；
  `runtime::spawn<const WORDS: usize>` 接受任意大小的静态栈。自测编排任务 `ORCH_STACK: TaskStack<1536>`（6 KiB，其余任务仍 1024 字/4 KiB）。
  动因：debug 构建下 orch 的格式化打印栈峰值实测达到 **1116 字**（>1024，K3 的哨兵检查当场抓住一次真实溢出）；加大后 `stack=1116/1536 guard=true`。
  F407 release 自测固件仍能装进 128 KiB SRAM（`.bss` 链接通过）。
- ✅ **应用层按 `stack_words` 真实分配（第十三轮续）**：`tasks.rs` 的静态栈池改为**三个尺寸类**——
  `SMALL_STACK_WORDS = 256` 字（1 KiB）×2、`MEDIUM_STACK_WORDS = 512` 字（2 KiB）×2、`LARGE_STACK_WORDS = 1024` 字（4 KiB）×3，
  共 `APP_TASK_POOL = 7` 块、静态占用 18 KiB（此前 6×4 KiB = 24 KiB，反而省 6 KiB）。
  `task_create(stack_words)` 选"够用的最小类"（≤256 → 小；≤512 → 中；否则大），该类占满时**向上借用更大的类**
  （`pool_acquire` 的候选区间按小→大排序；大块装小块永远安全），三类全满才返回 `false`；`pool_block_words(block)`、`reclaim_stack_blocks()`、`pool_used_mask()` 供诊断。
  遗留任务（`app_param`、K5 的对照任务）退役后归还的块在 `task_create` 里被惰性回收。
- 断言（第十二轮新增 `api.task_stats_snapshot`）：当前任务 `stack_capacity_words == 1536` 且 `used < capacity`、`guard=true`。
- 断言（第十三轮新增 `api.stack_size_classes`，双 ISA）：以 `stack_words` = 200 / 400 / 1024 创建三个探针任务，读回
  `stack_capacity_words` = **256 / 512 / 1024**；三者都在自己的栈上真的运行过（`PROBE_SEEN` 三位齐）；占用位图精确是
  "小 1 + 中 1 + 大 1"（`used_during=0x15`）；置位后三者各自 `task_delete_self()`，`reclaim_stack_blocks()` 归还 3 块、
  `used_after=0x000000`、`live_task_count()` 回落到基线 16；同时把 T25 的 `app_param` 与 T29 的存活对照任务也删除并归还其大栈块。

### K5 — 任务删除与槽位/栈池复用（`vTaskDelete` 对应物）✅（自删除；删除其它任务见下）

- **内核**（`src/kernel/task.rs`）：`Task.retired: AtomicBool` + `Task::is_retired()/mark_retired()`；
  `Task.external_token: AtomicUsize`（外部资源令牌，内核只保管不解释；门面用来记"这个任务占了哪块栈池"）；
  `TaskTable::replace_at(index, Task)` / `TaskSlot::replace`——**就地**把新 TCB 写进已退役槽位
  （`installed` 标志与存储位置不变，旧引用不悬垂；只在临界区内、目标已退役时允许）。
- **调度器**（`src/kernel/sched.rs`）：`register(index, task)` 现在接受两种安装——`index == COUNT` 追加，
  或 `index < COUNT` 且该槽位 TCB 已退役（就地复用，`COUNT` 不变）；新就绪任务优先级高于当前任务时
  立即抢占。新增 `vacant_slot() -> Option<usize>`（最低退役槽位，否则 `COUNT`；跳过 `CURRENT`）、
  `live_task_count()`。`exit_current()`（`SYS_EXIT` / 违规非特权任务终止 / `task_delete_self` 的统一出口）
  现在还会：① 调用 `sync::release_mutexes_owned_by(cur)` 代释放持有的内核互斥锁；② 标记退役。
- **同步**（`src/kernel/sync.rs`）：互斥锁首次成功获取时自动登记进全局表 `TRACKED`（16 个槽位）；
  `release_mutexes_owned_by(owner) -> u32` 对每把登记过且 `owner == 该任务` 的锁执行与正常解锁
  相同的移交协议（有等待者 → 定向移交给有效优先级最高者并唤醒；无等待者 → 置空闲），随后重算
  优先级继承（撤回死者的提升）。`Mutex::unlock` 的移交体抽出为 `Mutex::handoff`。诊断
  `sync::tracked_mutex_count()`。
- **门面**（`src/tasks.rs`）：`tasks::task_delete_self() -> !`；栈池改为**可回收**：
  `POOL_USED` 位图（`pool_used_mask()`、`tasks::live_task_count()`）；`task_create` 在一次临界区内完成
  "回收退役任务的栈块（按 TCB 上的外部令牌归还，归还后清令牌保证只还一次）→ `vacant_slot()` 选槽位
  （优先复用退役槽位）→ 取空闲栈块并 `prepare` → `register`"；任何失败路径不泄漏栈块。
  `TaskStats` 增加 `stack_lower`（验证栈块复用）与 `retired` 字段。
- **断言 `api.task_delete_reuse`（双 ISA）**（`check_task_delete`，独立栈帧）：创建 param=1 助手 →
  它 `try_lock(DEL_LOCK)` 后 `task_delete_self()` → 轮询到 `state=DORMANT && retired=true` →
  校验 `DEL_LOCK.owner()==None`（内核代释放）、`sync::tracked_mutex_count()` +1、
  `live_task_count()` 回到基线；再创建 param=2 存活任务 → 必须落在**同一槽位下标**、`stack_lower`
  **同一地址**、且真的运行（`DEL_SURVIVOR_SEEN==2`）；`pool_used_mask().count_ones()` 只比基线多 1
  （无泄漏）。实测 diag（ARM debug）：
  `delete created=true lock_taken=true exited=true slot=17 lock_released=true tracked=8->9 live=17->17 reuse_create=true reuse_slot=17 slot_reused=true stack_reused=true pool_bits=2 live_now=18`；
  RISC-V：`... tracked=3->4 ...`（其余相同）。ARM **29/29**、RISC-V **27/27**。
- **顺带的语义增强**：`m7.fault_terminates_unprivileged_task` 终止的 `unpriv_bad`（槽位 17）现在也被标记退役，
  因此上面的 `slot=17` 正是它的槽位被回收再利用的现场证据；在役任务数 `live=17→17→18` 自洽（创建助手 +1、自删除 −1、再创建 +1）。
- ⬜ **未做（如实边界）**：只提供 `vTaskDelete(NULL)`（删除自己）。`vTaskDelete(handle)`（删除其它任务）
  未提供：被远程删除的任务若处于 `Blocked`，它在信号量/队列/互斥锁等待位图里的位没有统一回收路径
  （槽位复用后残留的等待位可能误唤醒新任务）——需要先给等待对象加"按任务下标清除等待位"的接口，见 KI-032。
- 另：任务代码里局部变量的 `Drop` 不会运行（`-> !`），需要释放的资源请用内核对象。



### K6 — 软件定时器（守护定时器任务 + `Timer` API）✅

- **内核**（新模块 `src/kernel/timer.rs`）：`pub struct Timer`（静态对象，`const fn new(period_ticks, reload)`）+ `set_callback(cb, param)` /
  `set_period` / `start()`（登记进全局表并置到期时刻）/ `stop()` / `reset()` / `is_active()` / `expire_at()` / `fires()`；
  全局表 `SLOTS: [AtomicUsize; MAX_TIMERS=8]`、到期位图 `DUE: AtomicU32`、守护任务下标 `SERVICE`、退出请求 `SERVICE_STOP`；
  `on_tick(now) -> u32` 在节拍中断里 O(8) 扫描（原子操作、不调用用户代码）、周期型重装（落后一个以上周期则从 `now` 起算，
  **不连续补拍**，避免一次唤醒里跑多次用户代码）、单次型失活；`next_deadline()`（诊断与将来 K10 tickless 用）、
  `take_due()`、`dispatch_due() -> u32`、`registered_count()`、`set_service()/service_index()`、`request_service_stop()`。
- **唤醒路径**：`kernel::sched::on_tick` 里调用 `timer::on_tick(now)`；到点则 `sched::notify_give(守护任务)`（K7 任务通知，
  可挂起、不丢）→ 守护任务在自己的上下文里 `dispatch_due()` 逐个调用回调。
- **门面**（`src/tasks.rs`）：`tasks::timer_service_start(priority, stack_words)` 起名为 `timer_svc` 的守护任务并注册；
  `tasks::timer_service_stop()`（请求退出 → 自删除并回收槽位/栈块）；`pub use` 了 `Timer`/`TimerCallback`。
- **断言 `api.software_timer`（双 ISA，`check_software_timers` 独立栈帧）**：周期型 4 tick + 单次型 3 tick，`delay(14)` 后
  `periodic_fires=3`（在 2..=4 内、且 `fires()` 与回调计数一致）、`oneshot_fires=1` 且 `!is_active()`；回调上下文
  `current_index == timer_svc(16) != orch`、`param=0x42` 原样回传；`stop()` 后 10 tick 内计数不变；`reset()` 后
  `expire_at - now = 3`（在 2..=4 内）；`timer_service_stop()` 后守护任务 `retired=true`、`live_task_count()` 回基线、
  `service_index()==None`。diag（ARM debug）：
  `timer svc=16 svc_registered=true registered=true p_started=true o_started=true periodic_fires=3 oneshot_fires=1 cb_ctx_is_service=true param=0x42 periodic_ok=true oneshot_ok=true stopped_ok=true reset_left=3 reset_ok=true stop_requested=true svc_gone=true service_cleared=true`。
- **回调的约定（写进文档）**：回调运行在守护任务上下文，因此**可以**调用阻塞 API（这一点与"中断里不能阻塞"相反）；
  但不要在回调里停止/删除守护任务自己，也不要长时间忙等（会推迟同批其它定时器的回调）。

### K7 — 任务通知 / 事件组（轻量同步）✅（任务通知；EventGroup 未提供，见下）

- **内核**（`src/kernel/task.rs` + `src/kernel/sched.rs`）：TCB 新增 `notify_value: AtomicU32`（任务自带的 32 位通知字，
  不需要先创建同步对象）与 `notify_value()/notify_store()/notify_or()/notify_increment()`（饱和加一）。
  `sched` 新增四个原语：`notify_give(index)`（`vTaskNotifyGive`，计数 +1）、`notify_bits(index, bits)`（`xTaskNotify(eSetBits)`，按位或）、
  `notify_set(index, value)`（`eSetValue`）、`notify_value(index)`（诊断读）；等待方 `notify_take(clear_on_exit, timeout) -> Result<u32, WaitError>`
  （`ulTaskNotifyTake`：清空取走整个计数 / 取走 1）与 `notify_wait_bits(clear_mask, wait_mask, timeout) -> Result<u32, WaitError>`
  （`xTaskNotifyWait`：返回**清除前**的值并按 `clear_mask` 清位；超时不清任何位）。全部返回 `false`/`Err(Timeout)` 处理非法或已退役下标。
- **不丢通知**：投递方先写值再唤醒（同一临界区）；等待方"检查条件 `value & wait_mask != 0` + 登记阻塞"也在同一个临界区里完成。
  通知可以**挂起**（先投递、后等待也能收到）。等待原因复用 `WaitKind::Notification`，并用 `wait_obj == 自己的 TCB 地址` 与计数信号量的等待者区分
  （信号量登记的是信号量对象地址），所以投递只会唤醒真正等通知的任务。
- **门面**（`src/tasks.rs`）：`notify_give / notify_bits / notify_set / notify_take / notify_wait_bits / notify_value / self_notify_value`。
- 断言 `api.task_notification`（双 ISA，`check_notifications` 独立栈帧）：助手任务先阻塞在 `notify_take(true, Forever)`；orch 连投 3 次 `notify_give`
  （其间不让出，助手看不到中间态）→ 助手一次拿到 **3**；再连投 `notify_bits` 0b0001/0b0010/0b1000 → 助手等 0b1010，醒来看到清除前的 **0b1011**；
  随后 `notify_take(false, Ticks(3))` 超时且实测 **3 tick**；`Immediate` 位等待立即失败（位已清）；非法下标返回 `false`/`None`；助手 `task_delete_self()` 后
  `retired=true`、`live_task_count()` 回到基线。diag（ARM debug）：
  `notification created=true armed=true count=3 bits=0xb timed_out_ticks=3 cleared=true done=true invalid_ok=true retired=true live_back=true`。
- ⬜ **未提供**：FreeRTOS 的 `EventGroup`（多任务等待同一组位）；当前用"每任务通知位 + 需要时广播若干 `notify_bits`"即可表达同类场景。
  中断上下文投递：`notify_*` 只做临界区内的原子操作与 `wake`（ISR 安全路径，与 `Semaphore::give` 相同），但自测只在任务上下文验证。

### K8 — 互斥锁增强：递归 + 超时（KI-002 部分）✅（优先级天花板/死锁检测仍未做）

- **内核**（`src/kernel/sync.rs`）：锁协议抽成共享内核 `MutexCore`（`#[repr(C)]`，两个上层类型的**唯一字段**），
  两个类型只在递归策略上不同：`Mutex`（非递归，重复加锁仍 `fail_fast`，保留 KI-003 与负向 `recursive`）与
  新增 `RecursiveMutex`（同一任务可重复加锁，`MAX_MUTEX_NESTING = 8` 层，超限 `fail_fast(ASSERT_MUTEX_NESTING_DEPTH)`）。
- **所有者栈**：`levels[0..depth]` 逐层记录持有者（`owner` 与 `levels[0]` 保持一致）+ `depth: AtomicU8` + 诊断
  `depth_seen`（历史最大层数）。为什么不能只记"持有者 + 计数"：被删除的持有者会把**剩余的整组层**定向移交给
  等待者，移交前的层数必须原样跟着新持有者走，而不是把旧计数绑到新持有者。
- **超时**：`Mutex::lock_timeout(Timeout)` / `RecursiveMutex::lock_timeout(Timeout)` → `Result<(), WaitError>`。
  仲裁规则：被唤醒时**先看 owner 是否已是自己**——是则成功返回（移交可能恰好与超时同时发生），否则再判断是否到期；
  到期返回 `Err(Timeout)` 且不持有锁、不残留等待位，并立刻 `recompute_effective_priorities()` 撤回自己曾给持有者
  带来的继承提升。`Timeout::Immediate` 等价于非阻塞尝试。
- `release_mutexes_owned_by`（K5）现在按 `MutexCore` 处理，自然覆盖递归锁的"多层代释放"（剩余层整体转交等待者）。
- 断言 `api.recursive_mutex_and_lock_timeout`（双 ISA，`check_recursive_and_timeout` 独立栈帧）：递归 3 层
  `depth()==3`、解 2 次后仍 `depth()==1 && owner()==orch`、第 3 次才归零；非递归锁被 orch 持有时助手
  `lock_timeout(Ticks(3))` 返回 `Err`、实测 **3 tick**、锁仍由 orch 持有且其有效优先级回到基础值；递归锁持有 2 层时
  助手超时后 `depth()` 仍为 2（超时方没有破坏持有者层数），两次解锁才释放；`Immediate` 对空闲递归锁立即成功。
  diag（ARM debug）：`k8 rec_ok=true to_held=true to_timeout ok=true ticks=3 prio_restored=true released=true
  rec_timeout ok=true ticks=3 depth_intact=true released=true immediate_ok=true`。
- **顺带修掉一条不稳定断言**（K7 的 `api.task_notification`）：原先"创建助手后只 `delay(1)` 一次就检查它是否已阻塞"，
  在节拍恰好落在"orch 已阻塞、切换还没执行"的窗口时会读到 `READY`（`on_tick` 先把 orch 唤醒并置就绪，orch 以更高
  优先级直接恢复，助手还没轮到运行）。改为轮询最多 10 tick 直到它真正 `Blocked + Notification`——同一现象也是
  T31/T32 类断言写成"一次 `delay(1)` 就够了"的通用陷阱（见 `docs/known-issues.md` KI-031 的时序说明）。
- ⬜ 仍未做：优先级天花板（KI-013）、死锁检测/多锁原子获取。

### K9 — FPU 上下文保存/恢复（KI-007；也是飞控路线 M8）✅（ARM；RISC-V 无 FPU）

- **目标切换**：`.cargo/config.toml` / `run.sh` / `hw.sh` 的 ARM 目标由 `thumbv7em-none-eabi` 改为 `thumbv7em-none-eabihf`（硬件单精度浮点，rustup 已装 `rust-std` 组件）。
- **启动**：三个 ARM 平台 `init()` 调 `armv7m::cpu::enable_fpu()`：`CPACR |= 0xF<<20`（CP10/CP11 完全访问）、`FPCCR` **只清 `LSPEN`(bit30)** 做急切换、**保留 `ASPEN`(bit31)=1**（它才是"浮点指令自动置 `CONTROL.FPCA`、异常自动压扩展帧"的开关；实测清掉 ASPEN 后 `fpu_frame_saves` 恒为 0）。新增 `cpu::control()` 读 CONTROL。
- **帧类型随任务走**（核心）：`EXC_RETURN` bit4=1 基本帧（8 字）／=0 扩展帧（26 字：S0–S15 + FPSCR + 保留 + R0..xPSR）。`PendSV` 保存时：`tst lr,#0x10` 基本帧跳过；扩展帧再 `vstmdb r0!, {d8-d15}`（S16–S31，AAPCS 被调用者保存、硬件不管）并把 r0 的 bit0 置 1。`pendsv_switch` 把这个带标志的 context 原样存进 TCB（内核不解释），返回下一个任务的带标志 context。恢复时：按 bit0 先 `vldmia`（若有）再 `ldmia r4-r11`，并用 `movw/movt lr,#0xFFFD/#0xFFED` 重建 `EXC_RETURN`（基本 0xFFFFFFFD / 扩展 0xFFFFFFED）。`apply_thread_privilege` 同时置 `CONTROL.FPCA`。
- **启动跳板**：初始帧仍是**基本帧**（任务首次执行浮点指令后硬件自动置 FPCA，之后它的异常帧才变扩展帧）。期间实测踩到两个坑并修复：① 扩展帧的 `EXC_RETURN` 是 `0xFFFFFFED`（我最初写成 `0xFFFFFFE9`，bit2=0 变成"MSP" → INVSTATE）；② `svc` 启动跳板与 SysTick 尾链：`svc` 期间若有挂起节拍，SVCall 改写 PSP 后异常返回会尾链到 SysTick 把帧压到被改写的 PSP 上（`-d int`：`tailchaining to pending exception 15` → 跳到 0x00000000）。修法：`start_first_task` 在 `svc` 前临时关 `SYST_CSR.ENABLE` 并清 `PENDST`，`SVCall` 启动分支改写 PSP 后重新使能（不能改用它法：PRIMASK 屏蔽会把 `svc` 升级成 HardFault，实测 cfsr 报 FORCED）。
- **断言 `api.fpu_context_saved_on_switch`（ARM 专属）**：两个同优先级(5)浮点任务 `fpu_a`(种子3.0)/`fpu_b`(7.0)，各 6 轮 `x = black_box(x)*1.5; delay_ticks(1)`（每轮真正执行 `vmul.f32`；debug/release 均不被折叠），轮转共用 FPU 寄存器；结束与 `black_box(seed)*11.390625`（1.5^6，二进制精确）按 `to_bits()` 逐位比较。diag：debug `fpu_frame_saves=20 ctrl_readback=0x6 a_switches=11`；release `fpu_frame_saves=14 ctrl_readback=0x6 a_switches=6 b_switches=6`，均 `a_ok=true b_ok=true`。`fpu_frame_saves>=8` 证明扩展帧路径真的被走到。
- **边界（如实）**：S0–S15/FPSCR 的保存/恢复由逐位结果直接验证；S16–S31 的 `vstmdb/vldmia` 与保存/恢复对称、已实现，但自测里编译器把累乘值主要分配在 S0–S15，未单独构造"s16–s31 跨切换"断言。浮点任务栈需求更大（每个异常帧多 104 B），小栈类(256 字)不适宜放浮点任务。RISC-V `rv32imac` 无 FPU（编译期不会生成硬件浮点，任务里用 `f32` 走软浮点库），该断言 ARM 专属。

### K10 — tickless idle / 低功耗节拍 ✅（ARM SysTick；RISC-V 自动退化）

- **端口钩子**（`src/kernel/port.rs`）：`install_tickless(reprogram, elapsed, rearm)` 三个可选钩子；
  `tickless_installed()`、`tick_reprogram(ticks) -> Option<u32>`、`tick_elapsed() -> u32`、`tick_rearm()`。
  未注册钩子的端口（RISC-V）→ `prepare()` 返回 `None`，空闲照旧逐拍节拍，行为不变。
- **内核**（新模块 `src/kernel/tickless.rs` + `sched::next_wakeup`/`sched::wake_expired` + `time::advance`）：
  `prepare() -> Option<u32>`：只有"没有任何就绪任务（`highest_ready_priority().is_none()`）"时才把
  `next_wakeup()`（所有 `Blocked` 任务的 `wake_tick` 与 `timer::next_deadline()` 取最早）换算成"还要睡多少拍"，
  截到 `MAX_SLEEP_TICKS = 32`；< 2 拍不折腾；`port::tick_reprogram(want)` 成功后记 `BULK_IN_FLIGHT` 并计数 `suspend_count`。
  `on_tick_isr()`：节拍中断入口取走批量标记；`publish_skipped(first, n)`；`resume(programmed)`：清标记、
  若被**提前**唤醒（不是定时器到期）则 `port::tick_elapsed()` 补记已过拍数 + `wake_expired()` + `request_switch()`，
  最后 `tick_rearm()` 恢复逐拍。
- **ARM 端口**（`src/arch/armv7m/mod.rs`）：`init_tick_timer` 记 `TICK_PERIOD_CYCLES = reload + 1` 并注册钩子；
  `cpu::tick_reprogram`（`RVR = n*period - 1`、写 `CVR=0` 重启，24 位上限截断并返回实际拍数）、`cpu::tick_elapsed`
  （`(RVR+1-CVR)/period`）、`cpu::tick_rearm`（`RVR = period-1`、`CVR=0`）。`SysTick` 入口：先 `tickless::on_tick_isr()`，
  批量到期时 `time::advance(bulk-1)` + `publish_skipped(first, bulk-1)` + `note_credited(bulk)`，再照常 `time::on_tick()`（+1）→ 合计 `bulk` 拍。
  `runtime::idle_entry`：`prepare()` → `arch::cpu::idle()`（wfi）→ `resume(n)`。
- **语义不变量**：所有基于绝对 tick 的延时/超时不变——`delay(20)` 醒来 `ticks()` 恰好前进 20 拍；被跨过的拍仍发布节拍事件
  （`ipc.isr_tick_events` 断言不回归：3 拍窗口内事件数仍 3..=4、无丢弃）。
- **断言 `api.tickless_idle`（ARM 专属，`check_tickless` 独立栈帧）**：`delay(20)` 期间
  `tickless::suspend_count()` 增加 **1**、`credited_ticks()` 增加 **19**（debug，release 为 20）、`max_bulk()=19/20 >= 2`，
  `delay20_elapsed=20`、随后 `delay1_elapsed=1`。diag（ARM debug）：
  `tickless suspends=1 credited=19 max_bulk=19 delay20_elapsed=20 delay1_elapsed=1 ok=true`。
- **边界（如实）**：实现的是"SysTick 重编程 + 补记"的 tickless（不进入深度睡眠/STOP 模式，也不关外设时钟——
  真正的低功耗模式属平台功耗管理，本内核只做节拍层面的省中断）；RISC-V 未实现钩子；提前唤醒依赖读 `CVR` 反推已过拍数。

### K11 — 运行时统计与可观测性 ✅
- ✅ 已完成（可观测性快照 API）：`kernel::task::STACK_PATTERN_WORD` 上收内核（两架构 `TaskStack::prepare` 引用）；`Task::switches_out()/bump_switches_out()`
  （`sched::on_context_saved` 每换出一次 +1）、`Task::stack_high_water_words()`（volatile 扫填充图案）、`Task::stack_capacity_words()`；
  用户门面 `tasks::TaskStats { index, name, state, priority, effective_priority, stack_used_words, stack_capacity_words, stack_guard_ok, switches_out }`、
  `tasks::task_stats(index) -> Option<TaskStats>`、`tasks::task_find(name) -> Option<usize>`。
- 断言 `api.task_stats_snapshot`（双 ISA）：`app_param` → `state=BLOCKED prio=2 eff=2 stack=167/1024 guard=true switches_out=2`；
  当前任务 orch → `state=RUNNING prio=7 eff=7 stack=1116/1536 guard=true switches_out=48+`（ARM debug 实测值）；越界返回 `None`。
- ✅ **每任务 CPU 时间**（第十三轮续 5）：`Task.cpu_ticks: AtomicU32`，在 `sched::on_tick` 的节拍记账里
  把 **1 tick 记给当时 `state == Running` 的那个任务**（`Task::bump_cpu_ticks/cpu_ticks`）。这是 **CPU 时间**而不是
  墙钟时间：阻塞/就绪等待不计；分辨率 1 tick（QEMU 200 Hz → 5 ms，H743 1 kHz → 1 ms）。选择"按节拍归属"而不是
  "读周期计数器"的理由：它**架构无关**（同一份代码在 ARM/RISC-V、QEMU 无周期计数器的环境都能给出正确数字，无需
  `kernel::port` 新增时间基钩子、无需优雅降级路径），代价是粒度只有 1 tick。门面 `TaskStats.cpu_ticks` 与
  `tasks::cpu_ticks(index) -> Option<u32>`（O(1)）。`cpu_ticks / elapsed_ticks` 即粗略 CPU 占用率。
- 断言 `api.task_cpu_time`（双 ISA，`check_cpu_time` 独立栈帧）：创建优先级 2 的自旋任务 `cpu_spin`（`spin_loop`，
  1024 字栈——最初给 256 字：ARM debug 通过，但 RISC-V **debug** 下它在 `task_delete_self` 的切换路径上
  先踩穿 1 KiB 栈，被 K3 的哨兵检查当场抓住 `FAIL-FAST: 任务栈溢出`，遂改用大栈块；这是 K3 再次抓到真实溢出），
  orch `delay(10)`；期间自旋任务独占 CPU → 其 `cpu_ticks` 增量 **10**（== 窗口 `elapsed=10`），
  而 orch 在阻塞期间被记 **0** 拍；自旋任务自删除后再等 5 tick，其 `cpu_ticks` 不再增长；两个入口同源；越界 `None`。
  diag（ARM debug）：`cpu_time created=true running=true elapsed=10 spin_delta=10 orch_delta_while_sleeping=0 spin_ok=true retired=true stable_after_retire=true same_entry=true live_back=true`。

### K12 — 保护域补全：按任务 MPU 区域 + 故障隔离策略 🟡 部分（每任务栈底护栏已落地）

- **已落地（ARM，第十三轮续 8）**：**每任务栈底护栏**
  - `src/kernel/task.rs`：`Task.stack_guarded: AtomicBool` + `stack_guarded()/set_stack_guarded()`；
  - `src/kernel/sched.rs`：`set_guarded(index, bool)`（维护 `GUARDED_TASKS` 计数）、`current_guarded()`、`current_stack_bounds()`、`guards_in_use()`；
  - `src/arch/armv7m/mpu.rs`：`arm_task_stack_guard(lower)` —— 把区域 0（`GUARD_REGION`，最高优先级）编程为
    `[aligned-32, aligned)`（`aligned = lower & !31`；MPU 区域基址须 32 字节对齐而栈底只保证 8 字节对齐），AP=0b000 不可访问、XN；
    `region_config(index) -> Option<(RBAR, RASR)>` 读回（诊断/自测）；
  - `src/arch/armv7m/switch.rs::apply_thread_privilege`（每次切换都调用）：若 `sched::guards_in_use()`，则对启用护栏的当前任务
    `arm_task_stack_guard(lower)`，否则 `clear_region(GUARD_REGION)`；**没有任何任务启用护栏时完全不碰区域 0**（负向 `mpu-guard` 手工装的区域 0 不受影响）；
  - 门面 `tasks::task_enable_stack_guard(index) -> bool`。
- **断言 `m7.per_task_stack_guard`（ARM 专属，双 ISA 里 RISC-V 端口无操作）**：创建优先级 5 的任务并启用护栏 → 它运行期间读回区域 0：
  `region0_enabled=true rbar=0x200059a0 expect_base=0x200059a0 rasr=0x10000009`（基址 == 对齐后栈底 − 32、RASR bit0=1、AP=0）；
  它自删除后 orch 运行：区域 0 已撤（`cleared_for_orch=true`）。diag：
  `task_guard created=true api=true stack_lower=0x200059d8 region0_enabled=true rbar=0x200059a0 expect_base=0x200059a0 rasr=0x10000009 cleared_for_orch=true ok=true`。
- **仍未做（决定"部分"）**：
  1. **通用非特权应用任务创建 API**：`tasks::task_create(..., unprivileged)` 之类的封装还不存在——非特权任务仍只能像 `selftest` 那样手工建模（`sched::set_unprivileged` + 手工 MPU 区域 + SVC 门）；
  2. **每任务数据区/只读区**：只有一个动态区域（区域 0）用于栈护栏；每个任务的代码/数据访问范围仍共享全地址空间（特权任务之间无隔离）；
  3. **RISC-V**：没有 U 模式、没有按任务 PMP 区域（`tasks::task_enable_stack_guard` 在该端口为无操作）；
  4. **故障隔离策略**：仍是"非特权任务 MemManage → 终止并释放用户态锁、调度器继续（KI-024）"与"特权故障 → 整机停机"两档，没有可配置降级策略（用户未要求，默认保持停机）。
- 护栏仍只覆盖栈底以下**第一个 32 字节块**（MPU 最小区域 32 B 且基址需对齐）；越过它更远的写入可能落入其它区域——与 KI-016 的说明一致。

### K13 — 节拍负载计量与 debug 构建可用性（KI-031）🟢 已落地（ARM 实机验证）

- **背景**：KI-031 的实机停滞根因是"debug（未优化）构建里 SysTick 每拍的内核记账耗时超过 1 ms 节拍周期"。
  取证时只能靠 SWD 读 `TICK_COUNT` 的增长速率反推（≈572 拍/s ⇒ ≈1.75 ms/拍），内核自己看不见这件事。
- **已落地**：
  1. 新内核模块 `src/kernel/tickstat.rs`（架构无关、纯整数原子记账）：`record(used_cycles, budget_cycles)`、`samples()`、
     `last_cycles()`、`max_cycles()`、`overruns()`、`budget_cycles()`、`overloaded()`、`reset()`。
  2. ARM 端口的节拍入口（`arch/armv7m/mod.rs::SysTick`）在**有周期计数器时**读一次 `DWT_CYCCNT`、处理结束时记差值，
     预算取 `cpu::tick_period_cycles()`（= `SYST_RVR + 1`）；`cpu::cycles_if_available()` 由 `enable_cycle_counter()`
     置的 `CYCCNT_READY` 决定。QEMU `mps2-an386` 没有 DWT 计数器 → 钩子不生效，`samples()=0`（自动退化，不需要 cfg 分支）。
  3. `[profile.dev] opt-level = 1`（保留 `debug_assertions` 与 debuginfo）：把 debug 构建的内核热路径编译成"够快但可调试"的代码。
  4. 新断言 `kernel.tick_load_measured`（ARM 专属）：有计数器时要求 `max_cycles() < budget_cycles()` 且 `overruns() == 0`；
     没有计数器（QEMU）记"不适用并通过"，diag 写 `measured=false`。
- **实测（F407，HSI 16 MHz，1 kHz 节拍 = 16000 周期预算）**：
  - 修前（`opt-level=0`，停滞中）：`MAX=0x7DB9`（32185 周期）、`BUDGET=0x3E80`（16000）、`OVERRUNS=0x2E5D` / `SAMPLES=0x2F44`
    → **98% 的节拍都超周期**，CPU 常驻节拍中断，线程饿死（自测停在 `自测套件`）。
  - 修后（`opt-level=1`）：`./hw.sh --debug --selftest` → **38/38 通过**；diag
    `tick_load measured=true samples=169 last=1589 max=4358 budget=16000 overruns=0 ok=true`。
    release 同样 38/38：`samples=144 last=1347 max=4426 budget=16000 overruns=0`。
- **边界**：H743 的 debug 构建**未换板复测**（预期同因同解）；`opt-level=1` 不消除"每拍工作超周期时静默退化"的可能，
  只是把 CI/实机可见的余量做实；节拍热路径本身仍是 O(N) 扫描（`sched::on_tick` 的超时扫描 + `highest_ready_priority`），
  进一步减负（缓存最高就绪优先级、最小截止时刻）留作后续优化。

### K14 — 故障诊断处理器：UsageFault / BusFault / HardFault（KI-034）🟢 已落地（ARM）

- **背景**：`mpu::init()` 只置 `SHCSR.MEMFAULTENA`；其它故障全部升级进 cortex-m-rt 默认 `HardFault_`（`b .` 自旋），日志静默冻结、无 `CFSR/HFSR`。
- **已落地**（`src/arch/armv7m/fault.rs`）：
  - `#[exception] fn UsageFault()` / `BusFault()` / `unsafe fn HardFault(&ExceptionFrame) -> !`：统一打印
    `FAIL-FAST:` + 本地化原因（`text::USAGE_FAULT_DETECTED` 等，中英双语）+ `CFSR/HFSR/DFSR/MMFAR/BFAR` 后 `console::halt()`；不返回、不恢复；
  - `mpu::init()`：`SHCSR = MEMFAULTENA | USGFAULTENA | BUSFAULTENA`；
  - 负向用例 `--neg usage-fault`（feature `neg-usage-fault`，`NegCase::UsageFault` 执行 `udf #0`）；`run.sh --neg usage-fault`、`hw.sh --neg <case>` 都支持；RISC-V 上显式拒绝；
  - `console::halt()`：ARM 上若 `DHCSR.C_DEBUGEN=1`（有调试器）则忙等而不是 `cpsid i + wfi`，保持 SWD 可读。
- **证据**：QEMU ARM `--neg usage-fault` → `FAIL-FAST: UsageFault…`、`CFSR=0x00010000`、`OK: 负向测试通过`（debug/release/英文；日志 `docs/evidence/qemu-arm-neg-usage-fault-2026-12-20.log`）；其余负向 6 条不回归；QEMU ARM debug/release 38/38、RISC-V 32/32；F407 实机 release/debug 38/38。
- **未完成**：`--neg usage-fault` 的**实机**复测（F407 跑该固件后 SWD 变 WAIT 响应，需手动复位；已加"有调试器时忙等"待实机确认）。

### K15 — 节拍热路径减负：超时扫描按"最早截止"缓存跳过 🟢 已落地（QEMU 回归通过；实机 tickstat 复测待板子恢复）

- **动机**：KI-031 的 `tickstat` 实测显示 debug 修前每拍 2.2~3.2 万周期。`sched::on_tick` 每拍对全部槽位做超时扫描（`TASKS.get(i)` + `state()` + `wake_tick()`，debug 下是重活），但绝大多数拍里没有任何任务到期。
- **做法**（`src/kernel/sched.rs`）：
  - 新静态 `EARLIEST_TIMEOUT: AtomicU32`（0 = 无有限超时等待），语义是"已知最早有限超时的**保守下界**"；
  - `block_current` 写入有限 `deadline` 后调用 `note_timeout(deadline)`：按距 `now` 的回绕安全距离取 min；
  - `on_tick`：`let earliest = EARLIEST_TIMEOUT.load(); if earliest != 0 && deadline_reached(now, earliest) { 全表扫描；扫描后 recompute_earliest_timeout(); }`——没到点就跳过 O(N) 扫描；
  - `recompute_earliest_timeout()`（只在超时真正触发、扫描完成后跑）重扫全表得到新的最早有限截止（0 = 无）；
  - 事件唤醒/任务退出只会让真实最早截止变**晚** → 缓存偏早 → 最多少量多余扫描，**不会漏唤醒**（`deadline_reached` 与扫描同一判定）。
  - 诊断/测试接口：`sched::earliest_timeout_hint()`、`sched::refresh_timeout_hint()`。
- **验证**：QEMU ARM debug ×6、release ×6 全部 **38/38**（超时相关断言：`sched.delay_accuracy`、`ipc.blocking_timeout_accuracy`、`sync.semaphore_timeout`、`api.task_notification` 的 `timed_out_ticks=3`、`api.recursive_mutex_and_lock_timeout`、`api.tickless_idle` 的 `delay20_elapsed=20/delay1_elapsed=1`、`api.software_timer` 等全部依赖该路径）；RISC-V debug **32/32**；负向 8 项全过。
- **未验证**：实机 `tickstat` 前后对比（F407 板子当前 SWD WAIT 待手动复位）；缓存对"每拍周期数"的实际下降幅度下次接板后用 `tick_load` diag 读取。

### K16 — 终止任意其它任务（KI-032，`vTaskDelete(handle)`）🟢 已落地（QEMU ARM 39/39；实机待复位后复测）

- `src/kernel/waitreg.rs`（32 槽等待对象登记表：`register(obj, ClearWaiterFn)`、`clear_waiter(obj,index)`、`registered_count`）；`Semaphore`/`MutexCore`/`Queue` 在登记等待者处惰性登记自己的"清等待位"函数；
- `sched::terminate(index) -> bool`：摘等待位 → `syscall::release_user_mutexes_of(index)` + `sync::release_mutexes_owned_by(index)` → `Dormant`+`retired` → 清就绪位 → `recompute_effective_priorities()` → 必要时请求切换；`index == current` 走 `exit_current()`；
- 门面 `tasks::task_terminate(index) -> bool`；**空闲任务受保护**（`sched::set_idle/idle_index`，`terminate(idle)` 返回 `false`）；
- 断言 `api.task_terminate_other`（T39，仅 ARM）diag：`task_terminate created=true blocked=true terminated=true retired=true lock_released=true live=16->17->18 waiter_got=true dead_not_woken=true reuse_idx=16 victim_idx=16 reuse_ran=true killed_ready=true never_ran=true idle_idx=1 idle_protected=true ok=true`。
- 结果：QEMU ARM debug **39/39** ×5、release **39/39** ×5、英文通过；RISC-V **32/32**；负向 7 条全过。实机复测待 F407 复位。

### K17 — KI-001 切片：通用非特权应用创建 API + 每任务数据区（ARM）🟢 已落地（QEMU ARM 40/40；实机待复位后复测）

- `src/kernel/task.rs`：`Task.data_lower/data_upper: AtomicUsize` + `set_data_region(lower,upper)/data_region()`（内核只存两个数字，不解释地址）。
- `src/kernel/sched.rs`：`set_data_region(index,lo,hi)`、`current_data_region()`。
- `src/arch/armv7m/mpu.rs`：`USER_FLASH_REGION=1`、`USER_STACK_REGION=4`、`USER_DATA_REGION=5`、`arm_region_for(index,lo,hi,ap,exec)`（大小取不小于长度的 2 的幂，基址不对齐则拒绝）。
- `src/arch/armv7m/task.rs`：`TaskStack::prepare_raw(entry)`——初始帧直接进 `entry`，不经 `task_entry_capture`（那条包装会写栈外 `EntryRegs`，非特权模式会被 MPU 拦）。
- `src/arch/armv7m/switch.rs::apply_thread_privilege`：非特权当前任务 → 区域 4 = 它 TCB 的 `[stack_lower, stack_upper)`（AP=0b011 读写、XN），区域 5 = 私有数据区（若有，同上）；特权任务运行期间撤销区域 4/5（不影响手工装的区域 1–3 自测/负向用例）。
- `src/tasks.rs`：`UserStack1024`（4 KiB、4096 对齐）、`UserData256`（256 B、256 对齐、`UnsafeCell` 位于 `.bss`）、`task_create_unprivileged(entry,name,stack,prio,data)->bool`（先装 Flash 只读可执行区域 1）。
- 断言 `m7.unprivileged_app_api`（T40，仅 ARM）diag：`unpriv_app created=true flagged=true ran=true magic=0x5a5aa5a5 second=0x12345678 state=READY faults=1 faddr=0x20000000 terminated=true retired=true ok=true`。
- 证据：QEMU ARM debug **40/40** ×3、release **40/40** ×3、英文通过；RISC-V debug/release **32/32**；负向 8 项全过。**未做**：实机复测（F407 仍 SWD WAIT）；KI-001 余项（指针类 syscall 校验、用户态 IPC/同步封装、特权任务间隔离、RISC-V U 模式/PMP、故障恢复策略）。

## 2. 不在本清单（另见 roadmap）

- HAL/驱动（SPI/DMA/UART/PWM/IWDG…）→ `docs/flight-controller-roadmap.md` M10/M11/M13
- C ABI、POSIX 层、shell、文件系统、网络栈、OTA → 长期生态项（README「对照成熟 RTOS」讨论）
- 优先级天花板/死锁检测、多核 SMP、动态内存：**明确不做**（见 roadmap §5）

## 3. 进度日志（追加式）

| 日期 | 项 | 结果 / 证据 |
| --- | --- | --- |
| 2026-12-19 | K12（部分：每任务栈底护栏） | `Task.stack_guarded` + `sched::set_guarded/current_guarded/current_stack_bounds/guards_in_use` + `mpu::arm_task_stack_guard/region_config` + `apply_thread_privilege` 按任务编程/撤销 MPU 区域 0 + 门面 `tasks::task_enable_stack_guard`。新断言 `m7.per_task_stack_guard`（ARM 专属；diag `task_guard created=true api=true stack_lower=0x200059d8 region0_enabled=true rbar=0x200059a0 expect_base=0x200059a0 rasr=0x10000009 cleared_for_orch=true ok=true`）→ ARM **37/37**（debug/release/英文）、RISC-V **32/32**（0 warning）；负向 6 条全过（`mpu-guard` 不回归）；F407 `.text 0x1ab74` `.data 0x2e8` `.bss 0x1d33c`。K12 记 🟡 部分：非特权应用创建 API / RISC-V PMP 按任务区域 / 可配置故障降级策略未做。 |
| 2026-12-19 | K10（tickless idle） | `kernel/port::install_tickless/tick_reprogram/tick_elapsed/tick_rearm`；新 `kernel/tickless.rs`（`prepare/resume/on_tick_isr/publish_skipped/note_credited` + 诊断计数）；`sched::next_wakeup/wake_expired`、`time::advance`；ARM `cpu::tick_reprogram/tick_elapsed/tick_rearm` + `init_tick_timer` 注册钩子 + `SysTick` 入口批量补记；`runtime::idle_entry` 走 prepare→wfi→resume。新断言 `api.tickless_idle`（ARM 专属；debug `suspends=1 credited=19 max_bulk=19 delay20_elapsed=20 delay1_elapsed=1`，release credited=20）→ ARM **36/36**（debug/release/英文）、RISC-V **32/32**（自动退化，0 warning）；负向 6 条全过；F407/H743 构建 0 warning，F407 `.text 0x1a6a8` `.data 0x2e8` `.bss 0x1d334`。 |
| 2026-12-19 | K9（FPU 上下文） | ARM 目标切 `thumbv7em-none-eabihf`；`cpu::enable_fpu()`（CPACR、清 LSPEN 保留 ASPEN）+ `cpu::control()`；`PendSV` 按 `EXC_RETURN` bit4 识别基本/扩展帧，扩展帧额外 `vstmdb/vldmia {d8-d15}` 保存 S16–S31 并把帧类型编进 context bit0，恢复时重建 `EXC_RETURN`（0xFFFFFFFD / 0xFFFFFFED）；`apply_thread_privilege` 置 FPCA；修掉启动 `svc` 与 SysTick 尾链（启动前临时关 SysTick、SVCall 里恢复）。新断言 `api.fpu_context_saved_on_switch`（ARM 专属）→ ARM **35/35**（debug/release/英文）、RISC-V **32/32**；负向 6 条全过；0 warning。F407 `.bss 0x1d334` 链接通过。KI-007 在 ARM 上关闭。 |
| 2026-12-19 | K11 剩余（每任务 CPU 时间） | `Task.cpu_ticks: AtomicU32`（`bump_cpu_ticks/cpu_ticks`），`sched::on_tick` 每拍记给 `state==Running` 的任务（CPU 时间≠墙钟时间，架构无关，分辨率 1 tick）；`TaskStats.cpu_ticks` + `tasks::cpu_ticks(index) -> Option<u32>`。新断言 `api.task_cpu_time`（`elapsed=10 spin_delta=10 orch_delta_while_sleeping=0 …`）→ 自测数 ARM **34** / RISC-V **32**。K11 标 ✅。 |
| 2026-12-19 | K6（软件定时器） | 新内核模块 `src/kernel/timer.rs`：`Timer`（静态对象；`new(period,reload)`/`set_callback`/`start`/`stop`/`reset`/`fires`）、全局表 `MAX_TIMERS=8`、到期位图 `DUE`、`on_tick(now)`（在 `sched::on_tick` 内 O(8) 原子扫描，周期型落后一个以上周期时从 now 重算不补拍，单次型失活）、`next_deadline`、`dispatch_due`；到点用 `sched::notify_give` 唤醒守护任务。门面 `tasks::timer_service_start/timer_service_stop` + `pub use Timer`。新断言 `api.software_timer` → 自测数 ARM **33** / RISC-V **31**。实测见下方证据栏。 |
| 2026-12-19 | K8（递归锁 + 锁超时） | `sync.rs` 锁协议抽成共享 `MutexCore`（`levels[MAX_MUTEX_NESTING]` 所有者栈 + `depth`/`depth_seen`/`recursive`），新增 `RecursiveMutex`（递归加锁，8 层上限，超限 `fail_fast(ASSERT_MUTEX_NESTING_DEPTH)`，中英文案）；`Mutex::lock_timeout`/`RecursiveMutex::lock_timeout`（`Result<(), WaitError>`；被定向移交优先于超时判定；超时撤回继承提升）；`Mutex::depth()`；K5 的代释放按新的 core 处理。新断言 `api.recursive_mutex_and_lock_timeout` → 自测数 ARM **32** / RISC-V **30**。顺带把 K7 的 `api.task_notification` 前置等待改成轮询（修掉偶发 `[失败]`）。实测：见下方"证据"栏。未做：优先级天花板、死锁检测。 |
| 2026-12-19 | K7（任务通知） | TCB 加 `notify_value: AtomicU32` + `notify_or/notify_increment/notify_store`；`sched::notify_give/notify_bits/notify_set/notify_value/notify_take/notify_wait_bits`（临界区内"检查+登记阻塞"，投递先写值再唤醒，不丢通知）；门面 `tasks::notify_*`。新断言 `api.task_notification` → 自测数 ARM **31** / RISC-V **29**。实测：ARM debug/release 31/31、英文 all checks passed；RISC-V debug/release 29/29；负向 6 条全过；0 warning。未做：EventGroup。 |
| 2026-12-19 | K4 剩余（多尺寸静态栈池） | `tasks.rs` 栈池改为三类静态阵列：`SMALL_STACK_WORDS=256`×2、`MEDIUM_STACK_WORDS=512`×2、`LARGE_STACK_WORDS=1024`×3（`APP_TASK_POOL=7`，静态 18 KiB，比原 6×4 KiB 少 6 KiB）；`task_create(stack_words)` 按够用最小类分配（`Block::{Small,Medium,Large}` 统一视图 + `prepare_block<W>`），该类满时向上借用更大的类，三类全满才返回 `false`；新增 `pool_block_words`、`reclaim_stack_blocks`（显式惰性回收）。新断言 `api.stack_size_classes`（200→256 / 400→512 / 1024→1024、三类位图 `0x15`、退役后 `freed=3 used_after=0x000000 live=16`）→ 自测数 ARM **30** / RISC-V **28**。实测：ARM debug/release 30/30、英文 all checks passed；RISC-V debug/release 28/28；负向 6 条全过；0 warning。 |
| 2026-12-19 | K5 | **任务删除 + 槽位/栈池块复用**。内核：`Task.retired`/`mark_retired`/`is_retired`、`Task.external_token`、`TaskTable::replace_at`（就地复用已退役 TCB）；`sched::register` 支持复用安装并在新任务更高优先级时立即抢占、`vacant_slot()`、`live_task_count()`、`exit_current()` 代释放内核互斥锁并标记退役；`sync` 全局锁表（首次获取自动登记，16 槽）+ `release_mutexes_owned_by(owner)`（定向移交/置空闲 + 重算继承）。门面：`tasks::task_delete_self()`、栈池位图 `POOL_USED`/`pool_used_mask()`、`live_task_count()`、`TaskStats.stack_lower/retired`，`task_create` 在一次临界区内"回收→选槽→取栈→注册"。新断言 `api.task_delete_reuse` → 自测数 ARM **29** / RISC-V **27**。实测：ARM debug/release 29/29、英文 all checks passed；RISC-V debug/release 27/27；负向 `recursive/unlock-not-owner/mpu-guard/unpriv/stack-overflow`（+RISC-V mpu-guard/stack-overflow）全过；0 warning；F407 release 自测固件 `.bss 0x1d9c4`、`.data 0xa8`（链接通过，实机未复测）；H743/F407 各构建 0 warning。未做：删除其它任务（KI-032）。 |
| 2026-12-19 | 计划建立 | 定义 K1–K12 与"100%"判据。 |
| 2026-12-19 | K4（部分）+ K11（部分） | `TaskStack<WORDS = 1024>`/`InitialStack<WORDS>` 参数化 + `runtime::spawn<WORDS>`；自测 orch 栈改为 `TaskStack<1536>`（debug 峰值 1116 字，原先会踩穿 4 KiB 栈底并被 K3 抓住）。内核上收 `STACK_PATTERN_WORD`；新 API `tasks::task_stats/task_find/TaskStats` + `Task::switches_out/stack_high_water_words/stack_capacity_words`。新断言 `api.task_stats_snapshot`。自测数 ARM **28** / RISC-V **26**：ARM debug/release 28/28、英文通过；RISC-V debug/release 26/26；负向 5 条（双 ISA）+ RISC-V mpu-guard 全过；F407 release 自测固件链接通过（0 warning）。实机未复测（探针无响应）。 |
| 2026-12-19 | K3 | 栈底哨兵常量上收内核（`STACK_GUARD_WORD`）+ `Task::stack_guard_intact()` + `on_context_saved` 换出检查 → `fail_fast(ASSERT_STACK_OVERFLOW)`；新增负向用例 `--neg stack-overflow`（ARM debug 与 RISC-V QEMU 均 `OK: 负向测试通过`）；自测 27/27、25/25 与其余负向全部不回归。实机（F407）未复测（探针仍无响应）。 |
| 2026-12-19 | K1 + K2 | 实现 `tasks::delay_until/delay_periodic`、`Task.priority` 原子化 + `Task::set_priority` + `sched::set_priority` + `tasks::set_self_priority`；新增断言 `api.set_self_priority_preempts`、`api.delay_periodic_no_drift`。QEMU：ARM debug **27/27**、release 27/27、英文 all checks passed；RISC-V debug **25/25**、release 25/25；warning 0。**F407 实机复测未完成**（`probe-rs` 报 `Target device did not respond`，板子/探针当时无响应）；H743 未测。 |
| 2026-12-20 | 实机验证（非新 K 项） | F407 `./hw.sh --selftest --speed 1000`（release）**37/37 全过**：K1–K11 与 K12 的每任务栈底护栏全部在真实芯片（Cortex-M4F @ HSI 16 MHz）上通过，日志 `docs/evidence/f407-release-selftest-2026-12-20.log`。同板 debug 自测停滞复现并取证为"debug 每拍内核开销超 1 ms 周期 → SysTick 饿死线程"（`docs/ki-031-reproduction.md`；KI-031 仍 OPEN，不影响 release）。H743 未复测；K12 未做清单不变。 |
| 2026-12-20 | 实机验证（非新 K 项）+ KI-033 | STM32H743 release 自测复测：修前停在 `HardFault_`（取证见 KI-033：MPU `set_region` 区域属性为 Strongly-ordered → M7 的 `core::fmt` 非对齐字读报 UNALIGNED UsageFault → 无处理器升级死循环）；`src/arch/armv7m/mpu.rs` RASR 加 `TEX=0b001`（Normal 不可缓存）后 **H743 release 37/37 全过**（含 K9 FPU、K10 tickless、K12 护栏）。QEMU ARM 37/37、RISC-V 32/32、负向 6 条全过；F407 release 固件构建 0 warning（实机未复测）。H743/F407 debug 自测仍停滞（KI-031，debug 每拍开销超周期）；KI-034（无 UsageFault/HardFault 诊断处理器）OPEN。 |
| 2026-12-20 | 实机验证（F407 修后复测） | 板子换回 F407：含 KI-033 `TEX=0b001` 改动的 release 自测 **37/37 全过**（`docs/evidence/f407-release-selftest-after-tex-fix-2026-12-20.log`；`m7.per_task_stack_guard` diag `rasr=0x10080009 cleared_for_orch=true`）。debug 自测仍停在 `自测套件`（KI-031）。 |
| 2026-12-20 | K13（节拍负载计量 + debug 可用性） | 新 `src/kernel/tickstat.rs`（`record/samples/last_cycles/max_cycles/overruns/budget_cycles/reset`）；ARM `SysTick` 在 `DWT_CYCCNT` 可用时记每拍耗时，预算取 `SYST_RVR+1`；`cpu::cycles_if_available()/tick_period_cycles()`；`[profile.dev] opt-level=1`；新断言 `kernel.tick_load_measured`（ARM 专属，无计数器时记不适用）。**实测 F407 实机**：修前 debug 停滞时 `MAX=32185 > BUDGET=16000`、`OVERRUNS=11869/12100`（98% 超周期）→ `opt-level=1` 后 debug 自测 **38/38 通过**、`tick_load measured=true samples=169 last=1589 max=4358 budget=16000 overruns=0`；release 38/38（`max=4426`）。回归：QEMU ARM debug/release **38/38**、英文通过、RISC-V debug/release **32/32**、负向 7 项全过、F407/H743 debug+release 构建 0 warning。H743 debug 未换板复测。KI-031 由 🟥 降为 🟨 MITIGATED（F407 已验证）。 |
| 2026-12-20 | K14（故障诊断处理器，KI-034） | 新 `src/arch/armv7m/fault.rs`（`UsageFault`/`BusFault`/`HardFault` 处理器，打 `FAIL-FAST:` + `CFSR/HFSR/DFSR/MMFAR/BFAR` 后停机）；`mpu::init()` 开 `USGFAULTENA\|BUSFAULTENA`；新负向用例 `--neg usage-fault`（`udf #0`）+ `hw.sh --neg`；`console::halt()` 调试器感知忙等。实测：QEMU `--neg usage-fault`（debug/release/英文）通过，`CFSR=0x00010000`；负向 7 条全过；QEMU ARM 38/38、RISC-V 32/32；F407 实机 release/debug 38/38。**实机负向用例待复测**（板子当前 SWD WAIT，需手动复位）。KI-034 → 🟩 FIXED。 |
| 2026-12-20 | K15（节拍热路径减负：最早截止缓存） | `sched.rs` 新 `EARLIEST_TIMEOUT` + `note_timeout(deadline)`（`block_current` 受限超时后取 min）+ `on_tick` 快路径（未到最早截止就跳过全表超时扫描，到点扫描后 `recompute_earliest_timeout()` 校准；事件唤醒只会让缓存偏早，不漏唤醒）+ 诊断 `earliest_timeout_hint()/refresh_timeout_hint()`。验证：QEMU ARM debug ×6 + release ×6 均 **38/38**、RISC-V debug **32/32**、负向 8 项全过；QEMU 无周期计数器，实机 `tickstat` 前后对比待 F407 复位后补。 |
| 2026-12-20 | K16（终止其它任务，KI-032） | 新 `kernel/waitreg.rs` + `sched::terminate` + `syscall::release_user_mutexes_of` + `tasks::task_terminate` + 断言 `api.task_terminate_other`（T39，仅 ARM）。ARM QEMU debug **39/39** ×5、release **39/39** ×5、英文通过；RISC-V **32/32**；负向 7 条全过。实机待 F407 复位后复测。KI-032 → 🟩 FIXED。 |
| 2026-12-20 | K17（KI-001 切片：非特权应用 API + 每任务数据区） | `Task.data_lower/upper` + `sched::set_data_region/current_data_region` + `mpu::{USER_FLASH_REGION,USER_STACK_REGION,USER_DATA_REGION,arm_region_for}` + `TaskStack::prepare_raw` + `apply_thread_privilege` 按任务装撤区域 4/5 + `tasks::{UserStack1024,UserData256,task_create_unprivileged}` + 断言 `m7.unprivileged_app_api`（T40，仅 ARM）。ARM QEMU debug **40/40** ×3、release **40/40** ×3、英文通过；RISC-V **32/32**；负向 8 项全过。实机待复位；KI-001 仍 OPEN（余项见登记册）。 |
| 2026-12-20 | 实机验证（F407 复位后全量） | release **40/40**、debug **40/40**（`tick_load max=5128 < budget=16000 overruns=0`；`task_terminate idle_protected=true`；`unpriv_app … ok=true`）；`--neg usage-fault` 实机通过（`CFSR=0x00010000`），停机后 SWD 仍可读；`--app` 正常。日志 `docs/evidence/f407-*-40-2026-12-20.log`、`f407-neg-usage-fault-2026-12-20.log`。→ KI-034 实机闭环；KI-031 的 F407 侧在 40 条断言下再次确认；K17/KI-032/K15 实机验证完成。H743 仍待换板。 |
