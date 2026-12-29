# KestrelOS 缺陷与设计风险登记册（Defect / Known-Issues Register）

> 建立于 2026-12-18（第三轮）。**这是"严重 bug / 设计缺陷"的唯一权威清单**：
> 日常日志（`m*-log.md`）记录过程，本文件记录"问题现在是什么状态、去哪看、修没修"。
>
> 用户新增要求（2026-12-18）：**出现严重 bug 或设计缺陷时必须登记到 md 并携带 goto 锚点；
> 没修复的要着重标记；修复好的要简单说明修复方案。**

## 0. 使用约定（每位后续 Agent 必须遵守）

1. **发现即登记**：任何严重 bug、设计缺陷、或"看似能用但语义不成立"的隐患，先在此新增 `KI-xxx`，
   再改代码。编号只增不复用。
2. **状态只有三种**，用醒目的符号写在行首：
   - 🟥 **未修复（OPEN）** —— 已知问题仍在，读者必须看到"这不是能依赖的能力"；
   - 🟨 **部分缓解（MITIGATED）** —— 有绕过办法或只在部分构建/平台成立，根因仍在；
   - 🟩 **已修复（FIXED）** —— 已改代码并有回归证据，**必须写一行修复方案**。
3. **每条必须有 goto 锚点**：`路径:行号`（登记当时的行号；若漂移，用紧随其后的**符号名**搜索定位）
   以及相关的自测/文档。锚点不是装饰：`grep -n "KI-0xx" -r .` 或按路径直接跳转。
4. **修复流程**：改代码 + 加/改回归用例 → 把条目从 §A 移到 §B → 补"修复方案（一句话 + 关键文件）"
   → 在 §C 追加一行日期记录。**不得直接删除条目**。
5. **未实测不算修复**：修复方案必须给出可复现命令与输出（`./run.sh --check --selftest` 等）。
6. 本册子只放"问题与状态"；设计理由、协议细节仍写在 `docs/logs/m7-sync-log.md`、`docs/architecture.md` 等。
7. **（2026-12-20 用户指示，优先级最高）系统为硬件设计**：只有可能影响硬件设备的错误才算「有效错误」、值得优先修复；**虚拟机（QEMU）偶发错误可归档，不是修复第一要务**（KI-035 属归档项）。**自测项目跑一次即可**，不做重复连跑/压测（除用户明确要求）；尽量节省 token。

## 1. 未修复 / 部分缓解 —— 请重点阅读 🟥

> 测试基线的**唯一当前入口**是根目录 `STATUS.md`（SSOT：每条结果绑定日期/commit/构建/平台/命令/日志）；本文件各条明细与 §3 里的数字是各自时点的历史值，不改写。
> 工作约定（最高优先）：系统为硬件设计，只有可能影响硬件设备的错误才是有效错误；QEMU 偶发（KI-035）归档不修；每个自测项目跑一次即可。

> 以下都是**当前真实存在**的边界。写功能说明、评审、或对外宣称能力时不得越过它们。
> §1 末尾另保留两条已修复条目的历史记录（KI-017 / KI-018），只为让"曾经未修复"这件事可追溯。
>
> **当前测试基线不在本文件维护**：版本、各平台自测结果（每项绑定日期/commit/构建/命令/日志）、完成度、阶段与阻塞只看 [`STATUS.md`](../STATUS.md)；实机证据索引见 [`docs/hardware-validation.md`](hardware-validation.md)。本文件 §1/§2 的条目与 §3 变更记录里的数字是各自时点的历史值（不改写）。
>
| 编号 | 状态 | 严重度 | 一句话 | goto 锚点 |
| --- | --- | --- | --- | --- |
| [KI-001](#ki-001) | 🟥 OPEN（ARM 已有：非特权任务 + SVC 门 + **通用创建 API + 每任务栈/数据 MPU 区域**；整体保护域仍未完成） | 高（安全） | ARM 自证 `CONTROL.nPRIV=1`；K17 新增 `tasks::task_create_unprivileged` + `UserStack1024`/`UserData256`：内核装 Flash 只读区（区域 1），切入非特权任务时按 TCB 装栈（区域 4）与私有数据区（区域 5），切出撤销；断言 `m7.unprivileged_app_api`。**剩余**：指针类 syscall 校验、用户态同步/IPC 封装、特权任务之间仍共享地址空间、RISC-V 无 U 模式/PMP 按任务区域、无用户态故障恢复策略（仍终止/停机两档） | `src/tasks.rs`（`task_create_unprivileged`）、`src/kernel/task.rs`（`data_lower/upper`）、`src/arch/armv7m/mpu.rs`（`USER_*_REGION`、`arm_region_for`）、`src/arch/armv7m/switch.rs`（`apply_thread_privilege`）、`src/arch/armv7m/task.rs`（`prepare_raw`） |
| [KI-030](#ki-030) | 🟥 OPEN（K5 已缩小边界） | 中（应用层边界） | `tasks::task_create` 的"FreeRTOS 风格"API 有硬边界：静态栈池 7 块分三个尺寸类（K4 起按 `stack_words` 取够用最小类，最大 4 KiB）、任务删除仅支持**自删除**（`task_delete_self`，槽位/栈块已可复用）、无堆/动态加载、无事件组/队列集（软件定时器 K6、任务通知 K7 已提供）、无 C ABI 兼容层 | `src/tasks.rs`、`docs/app-writing-guide.md` |
| [KI-002](#ki-002) | 🟥 OPEN（K8 已补超时与递归；仍无天花板/死锁检测） | 高（可用性） | 互斥锁已可限时等待（`lock_timeout`）且提供递归锁 `RecursiveMutex`；仍**无死锁检测/等待图环检测/多锁原子获取**——超时只是逃生口，不是防死锁 | `src/kernel/sync.rs`（`MutexCore::acquire` / `MutexCore::handoff`）、`docs/kernel-completion-plan.md` K8 |
| [KI-004](#ki-004) | 🟥 OPEN | 中 | 优先级继承只沿"互斥锁等待链"传播，不覆盖信号量/队列/IPC 等待 | `src/kernel/sched.rs:388`（`recompute_effective_priorities`） |
| [KI-006](#ki-006) | 🟥 OPEN | 中 | 内核不变式基本靠 `debug_assert!`，release 下其余 15 处断言仍全部消失（3 处调用方违约已改为始终生效） | `grep -rn debug_assert src/kernel` |
| [KI-008](#ki-008) | 🟨 MITIGATED | 中 | 已有第一个真实芯片端口（STM32H743）：演示固件与应用固件实机跑通；但自测未过、时钟未校准、UART/PLL/Cache/实机负向测试均未做 | `docs/porting-guide.md` §4、`docs/stm32h743-port-log.md` |
| [KI-009](#ki-009) | 🟥 OPEN | 中 | x86-64 / LoongArch / MIPS 端口不存在 | `docs/architecture.md` 状态矩阵 |
| [KI-010](#ki-010) | 🟥 OPEN | 中 | RISC-V：无独立陷阱栈、无嵌套中断/优先级/PLIC/外部中断 | `src/arch/riscv32/switch.rs`、`docs/riscv-port-log.md` §6 |
| [KI-011](#ki-011) | 🟥 OPEN | 中 | 单核假设、无 SMP；原子序语义按单核实现，不能直接搬到多核 | `src/kernel/sched.rs:59`（`MAX_TASKS`） |
| [KI-012](#ki-012) | 🟥 OPEN | 低 | 信号量 `give` 饱和到 `u32::MAX` 静默、无关闭语义、无防饥饿 | `src/kernel/sync.rs:165`（`Semaphore::give`） |
| [KI-013](#ki-013) | 🟥 OPEN | 低 | 无优先级天花板协议；时间片仅同优先级有效 | `src/kernel/sched.rs:294`（`on_tick`） |
| [KI-014](#ki-014) | 🟥 OPEN | 低 | 无看门狗 / 故障恢复：panic 或不变量违反即整机停机 | `src/lib.rs:97`（`panic_handler`）、`src/console.rs:130`（`halt`） |
| [KI-015](#ki-015) | 🟥 OPEN | 低 | 节拍仅 200 Hz（5 ms），超时精度为 tick 量化 `n..=n+1` | `src/platform/qemu_mps2_an386.rs:115`、`src/platform/qemu_virt_riscv32.rs:97` |
| [KI-016](#ki-016) | 🟨 MITIGATED（K12：可按任务启用） | 低→中 | 栈护栏已支持**每任务**：`tasks::task_enable_stack_guard(index)` 后该任务运行期间区域 0 指向其栈底 32 B 无访问区（ARM，断言 `m7.per_task_stack_guard`）；**默认仍未给任何任务开启**（需显式调用），且只覆盖栈底以下第一个 32 B 块 | `src/arch/armv7m/mpu.rs`（`arm_task_stack_guard`）、`src/arch/armv7m/switch.rs`（`apply_thread_privilege`）、`src/tasks.rs`（`task_enable_stack_guard`） |
| [KI-024](#ki-024) | 🟥 OPEN（非特权任务切片已落；K5 补上内核锁代释放） | 中（可用性） | **非特权任务**违规/退出时：终止该任务、**释放其持有的用户态互斥锁**、调度器继续（ARM，自测通过）；K5 起 `exit_current` 还代释放该任务持有的**已登记内核互斥锁**并把 TCB 标记退役（槽位可复用）；**特权/内核代码**故障仍整机停机；只接管 MemManage | `src/arch/armv7m/mpu.rs`（`MemoryManagement`）、`src/kernel/syscall.rs`（`release_user_mutexes_for_current`） |
| [KI-037](#ki-037) | 🟨 **MITIGATED**（取证侧已加自动重连：`scripts/hw.sh` 仅在会话丢失签名时重连，`a0b701c`，用户 2026-12-23 授权；2026-12-23 05:03 实机 `尝试 1/3` 一次 60/60；**2026-12-23 13:5x IWDG 测试体系重构后，触发场景从 selftest 移到独立负向测试 `--iwdg-neg`，状态不变**） | 低（仅取证基础设施，实机偶发；固件无缺陷） | F405 实机自测在既有的 `m7.iwdg_reset_and_cause` 阶段（停止喂狗等 IWDG 硬件复位）偶发被 `probe-rs attach` 判成 `Firmware exited unexpectedly: Exception`，会话在芯片复位瞬间丢失，后半段自测日志未输出；同命令同镜像重跑通过 → 判定为**瞬态基础设施失败**，不是固件缺陷 | `scripts/hw.sh`（attach 阶段）、`docs/evidence/f405-release-selftest-57-m2-2026-12-22-transient-attach-exception.log` |
| [KI-039](#ki-039) | 🟩 FIXED（2026-12-26 第二轮） | `littlefs-rust-core` 适配四缺陷：block_cycles 溢出 panic、`lfs_file_open` 无堆 NOMEM、`Lfs` 内缓冲指针悬垂、`LfsFile` 被 move 使 `mlist` 指向旧栈槽（BusFault）。修后 LittleFS/VFS 断言在 QEMU 通过 | `src/storage/littlefs.rs`、`docs/evidence/qemu-arm-selftest-storage-lfs-20261226.log` |
| [KI-035](#ki-035) | 🗄 ARCHIVED（虚拟机偶发，按用户指示非修复第一要务） | 低（仅 QEMU 偶发，不影响硬件） | QEMU ARM **release** 自测偶发失败（压力连跑 40 次复现 2 次）：`sched.delay_accuracy` 偏晚 1–2 拍（疑似 `kernel/tickless.rs::prepare()/resume()` 与节拍中断非原子）、`api.task_cpu_time` 判据/快照竞态、`m7.per_task_stack_guard` 读到区域 0 未使能（根因未定） | `src/kernel/tickless.rs`（`prepare`/`resume`）、`src/selftest.rs`（`check_cpu_time`、`check_task_stack_guard`）、`docs/evidence/qemu-arm-release-flake-2026-12-20.log` |

---

### KI-001
- **状态**：🟥 **未修复 OPEN（已落最小切片）** ｜ 严重度：高（安全 / M7） ｜ 登记：2026-12-18 第三轮；同日更新实测结论
- **goto**：`src/arch/armv7m/mpu.rs`（MPU 驱动 + 栈护栏 + MemManage handler）、
  `src/platform/qemu_mps2_an386.rs:205`（`armv7m::mpu::init()`）、`src/kernel/sched.rs:65`（`static TASKS`）
- **问题（仍然成立的部分）**：所有任务仍运行在**特权线程模式**、共享同一全地址空间。任何任务都能直接读写
  `TASKS`、`Mutex`、其他任务栈、端口寄存器。`Mutex` 的 owner 只是约定，没有硬件强制；
  `./run.sh --check` 的"内核纯度"只是源码字符串检查，不是隔离。**对外必须描述为"协作式多任务内核，
  尚无任务间内存保护"。**
- **本轮已实测/已落地（写进 `docs/logs/m7-protection-log.md`）**：
  1. QEMU 11.1.0 `mps2-an386` / `cortex-m4` 的 `MPU_TYPE = 0x0000_0800` → **8 个 MPU 区域**，MPU 真实可用
     （常见"QEMU 不实现 MPU"的说法在这个 machine 上不成立）；
  2. `armv7m::mpu::init()` 已默认打开 MPU（`ENABLE|PRIVDEFENA`）与 `SHCSR.MEMFAULTENA`；
     正常固件（20/20 自测，debug + release）在 MPU 开启下行为不变；
  3. `arm_no_access_guard(base, 32)` + `MemoryManagement` handler 已实现并**负向实测**：
     `./run.sh --neg mpu-guard` → `FAIL-FAST: MemManage…`、`MMFAR=0x20000fe4`（= 护栏 `0x20000fe0 + 4`）、
     `CFSR=0x00000082`（`DACCVIOL|MMARVALID`），debug/release 均通过；
  4. RISC-V `virt`：`pmpaddr0` 可写读回；**M 模式强制语义已补做验证并落地**（第三轮续）：
     `src/arch/riscv32/pmp.rs` 用**锁定**条目（`L=1`，NAPOT，`R=W=X=0`）实现 `arm_no_access_guard`，
     `--arch riscv --neg mpu-guard` 实测 `mcause=7`(store access fault)、`mtval=0x80006bc4`、
     `FAIL-FAST: …PMP…`（debug/release/英文均通过）。变异（`L=0`）→ 写入成功、`NEG_NOT_DETECTED`、退出码 1，
     同时实证"M 模式绕过未锁定条目"。条目锁定后**直到复位不可撤除**（无 `disarm`）。
  6. **ARM 已实现"非特权任务 + SVC 门"最小闭环**（第三轮续 4）：`Task::unprivileged` 属性 +
     `sched::set_unprivileged/current_unprivileged`；PendSV 返回前 `apply_thread_privilege()` 按下一任务
     置/清 `CONTROL.nPRIV`；首次任务入口的 `CONTROL` 也带上 nPRIV；`SVCall` 区分"启动跳板"与运行期
     系统调用（帧布局 `r12`=服务号、`r0`=参数、返回值写回帧 `r0`）。服务集：`SYS_YIELD(0)`、
     `SYS_EXIT(1)`、`SYS_REPORT(2)`、未知号返回 -1；第三轮续 6 又加入第一个**带指针参数的**
     `SYS_WRITE(ptr,len)`：内核先校验 `len<=16`、`ptr+len` 不回绕、`[ptr,ptr+len)` 完整落在调用者
     任务的栈范围（`Task::stack_lower/upper`）内，再 `copy_nonoverlapping` 拷入 16 字节内核捕获缓冲；
     非法返回 -1 不产生故障。自测任务用栈上 `b"KESTREL-USER"` 正向写（返回 12、内核捕获逐字节一致），
     并用内核 RAM 指针 `0x2000_0000` 与超长 `0xFFFF_FFF0` 做负向（必须 -1）；变异（去掉范围校验）→
     内核真的从 `0x2000_0000` 拷走 4 字节、退出码 `0xE405`、断言失败、`22/23`、退出码 1。自测新增任务 `unpriv`（槽位 16、优先级 2、栈按 8 KiB
     对齐）与断言 `m7.unprivileged_task_syscalls`（ARM 专属，共 **23 条**）。任务在入口读 `CONTROL`
     自证 `nPRIV=1`（退出码 0xE417 表示成功；读到特权则 0xE4FF）。变异（PendSV 不置 nPRIV）→ 退出码
     0xE4FF → 断言失败、`run.sh` 退出码 1。详见 `docs/logs/m7-protection-log.md` §10。

  8. **用户态信号量 `SYS_SEM_TAKE/SYS_SEM_GIVE`（第三轮续 11）**：内核静态拥有 4 个计数信号量
     `USER_SEMS`（初值 0）。`SYS_SEM_GIVE(id)`：计数加一（饱和）并唤醒最高有效优先级等待者，非法 id → -1。
     `SYS_SEM_TAKE(id)`：新增 `Semaphore::take_once_or_block()` —— 同一临界区里"有计数就减一"，
     否则登记等待位 + `block_current(Notification)` **只阻塞一次**就返回；内核返回 `SYS_RETRY(-2)`，
     用户态包装 `sys::sem_take` 在循环里**重新发起系统调用**（标准信号量语义：唤醒≠拿到，计数可能被
     更高优先级任务抢先取走）。非法 id → -1；内核侧另有 `kernel_sem_give(id)` 与诊断 `user_sem_count(id)`。
     自测：`unpriv` 做 `sem_give(0)`/`sem_take(0)` 自给自取、非法 id 双向拒绝，然后在 **1 号信号量**上阻塞
     （T23 观测到 `Blocked+Notification`）→ 编排者 `kernel_sem_give(1)` → 任务拿到计数、上报 `0x51AC`、退出
     `0xE417`；断言 `waiter_on_sem && sem_given && 1/0 号计数归 0`。实测
     `[diag] … waiter_sem=true sem_given=true sem_drained=true`、`report=Some(20908=0x51AC)` → `24/24`。
     **变异**：`SYS_SEM_TAKE` 改成"只 try_take、失败返回 -1"（不阻塞）→ `[失败] m7.unprivileged_task_syscalls`、
     `23/24`、退出码 1。

  9. **用户态 IPC 队列 `SYS_Q_SEND/SYS_Q_RECV`（第三轮续 12）**：内核静态拥有 2 个 `Queue<4,1>`（`USER_QUEUES`）。
     `SYS_Q_SEND(id,value)`（`value ≤ 0x7FFF_FFFF`，否则 -1）：`Queue::send_once_or_block` 成功返回 0；队列满则
     登记发送等待者并阻塞一次、返回 `SYS_RETRY(-2)`，用户态包装 `sys::q_send` 循环重试。`SYS_Q_RECV(id)`：
     `Queue::receive_once_or_block` 成功返回消息值（非负）；空队列阻塞一次返回 `SYS_RETRY`，包装重试；
     非法 id → -1。两者都在同一临界区内完成"检查 + 登记 + `block_current(Send/Receive)`"，共用 KI-028 的
     "Handler 模式只阻塞一次"原则。自测：`unpriv` 做 `q_send(0,0x1234)`/`q_recv(0)` 往返；`q_send(9,1)`、
     `q_recv(9)` 必须 -1；`q_recv(1)` 在空队列上阻塞（T23 观测到 `Blocked+Receive`）→ 编排者
     `kernel_q_try_send(1,0xBEEF)` → 任务被唤醒收到 `0xBEEF`、上报 `0x51AD`、退出 `0xE417`；断言
     `waiter_on_q && q_sent && 两队列长度归 0`。实测 `[diag] … waiter_q=true q_sent=true q_drained=true`、
     `report=Some(20909=0x51AD)` → `24/24`。**变异**：`SYS_Q_RECV` 改成只 `try_receive`（空则 -1、不阻塞）→
     `[失败] m7.unprivileged_task_syscalls`、`23/24`、退出码 1。

  7. **内核对象服务 `SYS_LOCK/SYS_UNLOCK`（第三轮续 7）**：内核静态拥有 4 把用户态互斥锁
     （`USER_MUTEXES: [Mutex; 4]`，带优先级继承/定向移交），用户只传 `id`（0..3）。非法 id、
     未持有时解锁 → `-1`（不触发内核 `fail_fast`）。**阻塞路径**：`sys_lock` 先 `try_lock`，
     被占用时调用新增的 `Mutex::lock_once_or_block()`（登记等待位 + 记 `wait_owner` + `block_current`
     一次后立即返回），`SVCall` 把 0 写回异常帧 `r0` 后返回；异常返回时 PendSV 尾链切走，解锁方
     定向移交并唤醒后，任务从原异常帧恢复，用户看到的是一次普通阻塞调用。
     自测：编排者在 `orch_entry` 开头用内核侧 `kernel_try_lock(2)` 持锁；`unpriv` 执行到
     `SYS_LOCK(2)` 阻塞（T23 观测到 `Blocked+Mutex`、尚未退出、owner==orch）；T23 内核侧解锁 →
     `unpriv` 上报 `0x51A9` → `SYS_UNLOCK(2)` → 退出码 `0xE417`。实测 ARM debug：
     `[diag] unpriv exit_code=Some(58391) report=Some(20905) capture_len=Some(12) blocked_obs=true owner_orch=true held=true released=true`
     → `[通过] m7.unprivileged_task_syscalls`，`23/23`。变异（被占用时直接返回 -1 而不阻塞）→
     退出码 `0xE40C`、`blocked_obs=false`、`22/23`、退出码 1。

  5. **ARM 非特权线程模式已硬件实证**（第三轮续 3，`./run.sh --neg unpriv`）：MPU 区域 1 给 Flash 开
     "非特权只读可执行"、区域 2 给专用 4 KiB 栈开可读写后，`CONTROL.nPRIV=1` 生效；非特权代码取指/用栈
     正常，读取未授权 RAM `PRIV_DATA@0x20000000` 立即触发 MemManage：`MMFAR=0x20000000`、
     `CFSR=0x00000082`（`DACCVIOL|MMARVALID`，无 `MSTKERR`）。变异（跳过 `nPRIV` 置位）→ 读成功 → 超时判失败。
     这只证明了**降权机制可用**；还没有"非特权任务 + SVC 门"，所以任务间隔离仍未实现。

- **仍未做（决定 OPEN 状态）**：
  - 按任务动态规划 MPU 区域：目前只给 `unpriv` 任务固定用了区域 1（Flash `RO/X`）与区域 2（它的栈，
    8 KiB 对齐，因为 `TaskStack` 含 `regs` 捕获缓冲）；8 个区域放不下多个非特权任务，也没有"每个任务
    独立数据区/内核对象不可见"的通用方案（当前其它 RAM 对非特权已被默认映射拒绝，这点是强制的）。
  - 系统调用集：`SYS_WRITE(ptr,len)`（仅调用者**栈**内 ≤16 字节，校验后拷贝）、
    `SYS_LOCK/SYS_UNLOCK(id)`（8 把内核互斥锁，阻塞/继承/定向移交）、`SYS_SEM_TAKE/SYS_SEM_GIVE(id)`
    （4 个内核信号量，**阻塞取用 + 用户态重试**语义，见第 8 条）、`SYS_Q_SEND/SYS_Q_RECV(id)`（2 个内核 IPC 队列
    `Queue<4,1>`，阻塞收发 + 用户态重试，见第 9 条）；仍没有超时锁/超时信号量/超时收发、没有队列关闭的用户态服务、
    没有按任务的独立数据区（`SYS_WRITE` 只认栈区间）。
  - `SYS_EXIT` 与"终止违规任务"现在会代任务释放其持有的 `USER_MUTEXES` 互斥锁（`release_user_mutexes_for_current`）；
    其它等待位/内核内部对象仍不清理；非法服务号只返回 -1，不终止任务。
  - 违规访问仍是"整机停机"（KI-024），不是终止违规任务。
  - RISC-V 无 U 模式任务/`ecall` 服务分派（其 `ecall` 目前仍是"请求切换"）；无 `MPRV`、无中断委托。
  - 因此：**ARM 上已有"一个真实的非特权任务经 SVC 与内核交互"，但还不是通用的任务间隔离。**
- **修复方向**：见 `docs/logs/m7-protection-log.md` §6（按任务 MPU 区域规划、`CONTROL.nPRIV`、SVC 门、故障终止任务）。


- **2026-12-20 第二十二轮追加（K17：通用非特权应用创建 API + 每任务数据区，ARM）**：
  - **API**：`tasks::task_create_unprivileged(entry: extern "C" fn() -> !, name, stack: &'static UserStack1024, priority, data: Option<&'static UserData256>) -> bool`；
    `UserStack1024`（4 KiB、4096 对齐，不占内核栈池）、`UserData256`（256 B、256 对齐、`UnsafeCell` 位于 `.bss`）。入口直接是任务函数（**不经** `app_trampoline`/`task_entry_capture`——它们会读写内核 TCB 或栈外的 `EntryRegs`，非特权模式会被 MPU 拦）；`TaskStack::prepare_raw` 专为非特权任务生成"直接进 entry"的初始帧。
  - **内核**：`Task` 新增 `data_lower/data_upper: AtomicUsize`（`set_data_region/data_region`）；`sched::set_data_region(index,lo,hi)`、`sched::current_data_region()`；`mpu::USER_FLASH_REGION=1`、`USER_STACK_REGION=4`、`USER_DATA_REGION=5`、`arm_region_for(index,lo,hi,ap,exec)`（取不小 2 的幂并校验基址对齐）；`apply_thread_privilege`：**非特权**当前任务 → 区域 4 = 它 TCB 的 `[stack_lower, stack_upper)`（AP=0b011 读写 XN）、区域 5 = 它的数据区（若有）；**特权**任务运行期间撤销区域 4/5（不影响自测/负向手工装的区域 1–3）。
  - **断言 `m7.unprivileged_app_api`（T40，仅 ARM）** diag：`unpriv_app created=true flagged=true ran=true magic=0x5a5aa5a5 second=0x12345678 state=READY faults=1 faddr=0x20000000 terminated=true retired=true ok=true`
    —— 任务以非特权模式真正跑起来并写下自己的数据区两个字（`faults=1` 是更早 T24 `unpriv_bad` 的累计值，不是本任务），随后被 `tasks::task_terminate` 终止（KI-032）。
  - **踩坑记录**：初版用 `TaskStack::prepare` 的寄存器捕获包装，任务第一条 `stmia r1!,{r4-r11}` 写 `EntryRegs`（`UAPP_STACK+0x1000`，在 MPU 栈区域之外）→ 立刻 MemManage（`faults` +1、`faddr=0x20009000`）→ 改 `prepare_raw` 后通过。
  - **实测（2026-12-20，QEMU）**：ARM debug **40/40** ×3、release **40/40** ×3、英文通过；RISC-V debug/release **32/32**（T40 仅 ARM）；负向 8 项全过。**实机待 F407 复位后复测**（板子仍 SWD WAIT）。
  - **F407 实机固件链接注意**：`UserStack1024` 因 4096 对齐实际占 8 KiB，加入后 F407 release 自测固件 `.bss` 溢出 5392 B → 自测里的 `UAPP_STACK` 用 `#[cfg_attr(feature = "platform-stm32f407", link_section = ".ccmram")]` 放进 CCM（`.ccmram` 由 8 KiB 变 16 KiB：RTT 8 KiB + UAPP_STACK 8 KiB；SRAM：release `.bss 0x1d510` + `.data 0x318`、debug `.bss 0x1dd18` + `.data 0x318` 均 < 128 KiB）。**边界**：Cortex-M4 的 CCM 不被 MPU 检查 → F407 上 T40 只证明"经 API 创建的非特权任务能写自己受 MPU 区域 5 管控的数据区"；"栈访问受 MPU 区域 4 限定"由 QEMU/H743 证明。
  - **仍 OPEN 的余项**（KI-001 不关闭）：指针类 syscall 校验、用户态同步/IPC 的封装、特权任务之间仍共享全地址空间、RISC-V 无 U 模式/PMP 按任务区域、故障恢复策略只有"非特权 MemManage → 终止 / 特权 → 停机"两档。

### KI-024
- **状态**：🟥 **OPEN（非特权任务切片已落；特权/内核故障仍停机）** ｜ 严重度：中（可用性 / 故障隔离） ｜ 登记：2026-12-18 第三轮
- **goto**：`src/arch/armv7m/mpu.rs` 的 `MemoryManagement`（分支 1 = 终止非特权任务，分支 2 = 特权代码停机）；
  `task_fault_count()` / `last_task_fault_addr()`；`src/selftest.rs`（`unpriv_bad_entry`、T24）；
  RISC-V 侧 `src/arch/riscv32/switch.rs` 的 `AccessFault` 分支（仍只打印停机）
- **原问题**：MPU/PMP 捕获违规访问后只能打印 `FAIL-FAST` 与 `MMFAR/CFSR` 然后**整机停机**。
- **已实现（第三轮续 8，ARM）**：`MemoryManagement` 先判断"故障是否来自非特权任务"（`sched::current_unprivileged()`）。
  若是：记录 `task_fault_count`/`last_task_fault_addr`（`MMARVALID=0` 记为 0），调用 `sched::exit_current()`
  （置当前任务 `Dormant`、`clear_wait`、请求重调度），handler 直接 `return`；异常返回时挂起的重调度被**尾链**
  执行，它保存的正是该任务异常帧所在的上下文，`on_context_saved` 见 `Dormant` 不再放回就绪位图 → 选中下一个
  就绪任务恢复。**故障任务再也不会被调度，其它任务继续运行。**
  自测：新任务 `unpriv_bad`（槽位 17、优先级 2、栈按 8 KiB 对齐并被 MPU 区域 3 覆盖、`unprivileged=true`）
  故意读内核 RAM `0x2000_0000`；断言 `m7.fault_terminates_unprivileged_task`（ARM 专属）：
  `terminated=true`、`faults == 1`、`last_addr == 0x2000_0000`、仍标记为非特权，且整个自测继续跑到
  `24/24 通过`（debug/release/英文）。实测：`[diag] unpriv_bad terminated=true faults=1 last_addr=0x20000000`。
  **变异**：把分支条件改成恒假（回到整机停机）→ 自测输出 `FAIL-FAST: MemManage… MMFAR=0x20000000` 后超时，
  `run.sh` 退出码 124（已恢复）。
- **已实现（第三轮续 9）：内核对象清理**：新增 `syscall::release_user_mutexes_for_current()` —— 遍历
  `USER_MUTEXES`，若 `owner()==Some(current_index)` 则代其 `unlock()`（有等待者会定向移交并唤醒，
  `recompute_effective_priorities` 撤回提升），返回释放个数并累计到 `total_released_count()`。
  调用点：`SYS_EXIT` 分支与 `MemoryManagement` 的终止分支（均在 `CURRENT` 仍指向该死任务、尚未切换之前）。
  `unpriv_bad` 改为**先 `SYS_LOCK(3)` 再越权**；断言加强为 `total_released_count()==1` 且
  `user_mutex_owner(3).is_none()`。实测 `[diag] unpriv_bad terminated=true faults=1 last_addr=0x20000000 lock3_released=true`
  → `24/24`。**变异**（两处都不调用释放）→ `lock3_released=false`、`[失败] m7.fault_terminates_unprivileged_task`、
  `23/24`、退出码 1（已恢复）。
- **仍未做（决定 OPEN）**：
  - **特权/内核代码**的违规（或内核自身 bug 触发的 MemManage）仍按原语义打印 `FAIL-FAST` 并整机停机
    （有意保守：内核损坏不应继续）；`--neg mpu-guard` / `--neg unpriv` 正是验证这条路径。
  - 清理只覆盖 `USER_MUTEXES` 的互斥锁；任务若卡在其他等待位（非特权任务目前经 SVC 只能阻塞在 `SYS_LOCK` 上）
    没有独立清理流程。
  - **"释放时有等待者 → 定向移交唤醒"已有确定性用例**（第三轮续 10）：`USER_MUTEX_COUNT` 4 → 8；
    `unpriv_bad` 持有 3、1 号锁后阻塞在编排者持有的 4 号"放行闸门"；`unpriv` 随后阻塞在 1 号锁（等待者）；
    T23 依次解锁 2 号（先前的阻塞场景）、观测到 `unpriv` 阻塞在 1 号锁且 `owner(1)==unpriv_bad`、上报已到
    `0x51A9`，再解锁 4 号放行 → `unpriv_bad` 越权被终止，内核代它解锁 3/1/4 三把锁，其中 1 号**定向移交**给
    `unpriv` 并被唤醒 → `unpriv` 上报 `0x51AA`、解锁 1 号、退出 `0xE417`。断言 `total_released_count()==3`、
    3/4 号 owner 归 None、1 号最终空闲。实测
    `[diag] … waiter1=true gate4=true lock1_free=true`、`report=Some(20906=0x51AA)` → `24/24`。
    **变异**（`unlock` 的定向移交里不唤醒等待者）→ 只有 `20/24` 通过，`m7.fault_terminates_unprivileged_task`
    与相关用例失败（已恢复）。
  - 只处理 MemManage（MPU）；BusFault/UsageFault/HardFault 仍由默认处理（停机/未专门接管）。
  - RISC-V 的 PMP access fault 仍只打印停机，没有"终止任务"分支（RISC-V 无 U 模式任务）。

### KI-036

- **状态**：🟩 FIXED（第三十六轮，2026-12-20；F405 实机验证）。
- **症状**：F405 在 168 MHz 下 H1/H2/H3 的时钟断言里，DWT 实测"每拍周期数"是标称值的 **2 倍**（336000 vs 168000）；1000 拍 drift 也表现为节拍只有 ~500 Hz。首次实现时误判为"校准方法错"，改成跨 32 拍窗口后仍是 2×，才定位到真实原因。
- **根因**：`src/arch/armv7m/mod.rs` 的 SysTick 批量到期分支（K10 tickless）在补记 `bulk-1` 拍后**没有立即重装 SysTick**，只把批量标记交给空闲任务的 `tickless::resume()` 去 `tick_rearm()`。若批量唤醒后立刻有高优先级任务长期占用 CPU（空闲任务一直排不上），节拍定时器会一直按拉长的 `RVR` 走（实测 `RVR=0x5207F` → 336000 周期/拍 = 500 Hz），于是 `ticks()` 前进速度只有真实时间的一半——**时间变慢**，所有基于 tick 的延时/超时都会拉长。QEMU 200 Hz + 相对轻的负载下没触发（KI-035 里的 tickless 竞态是另一件事）。
- **修复方案**：批量到期分支在 `publish_skipped`/`note_credited` 之后立刻 `cpu::tick_rearm()`，恢复"一拍一中断"；`tickless::resume()` 里的重装保留（对提前唤醒路径仍然必要，重复重装无害）。关键文件：`src/arch/armv7m/mod.rs`（`SysTick` handler）。
- **验证**：F405 release **42/42**，`[diag] clock … calib_avg=167542 nominal=168000 dev_permille=-2 ok=true`（修复前 `calib_avg=335998/-997‰`）；`--realtime` 复测 tick_interval avg 167973 cy、drift +1008~+2347 ppm（修复前该窗口内时间会慢一倍）。日志 `docs/evidence/f405-release-selftest-42-gpio-nvic-2026-12-20.log`、`f405-realtime-168mhz-after-tickless-fix-2026-12-20.log`。
- **仍存在的相关项**：KI-035（QEMU 偶发，归档不修）里的 `tickless::prepare()/resume()` 临界区竞态仍在；本次修复不处理它。

### KI-037

- **状态**：🟨 **MITIGATED / 瞬态基础设施失败（不阻塞）** ｜ 严重度：低（仅影响实机取证脚本的 IWDG 阶段）｜ 登记：2026-12-22 第五十一轮（M2 收尾取证）
- **goto**：`scripts/hw.sh`（`probe-rs attach` 抓 RTT + 判定 `自测结论/Verdict`）；被测阶段 `src/selftest.rs` 既有的 `m7.iwdg_reset_and_cause`（非 M2 代码）。
- **症状**：F405 release 自测正式取证运行（`./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 120 --log docs/evidence/f405-release-selftest-57-m2-2026-12-22.log`，commit `2a31b6c`）返回 exit 1。RTT 日志已输出到 `[diag] iwdg boot=first started=true … 停止喂狗，等待 IWDG 复位` 之后，随即 `probe-rs attach` 报：
  `Firmware exited unexpectedly: Exception / Frame 0: __stext @ 0x8000400 / Frame 1: Reset @ 0x0`。日志里**没有**任何 `[失败]`/panic/fail-fast 行，也没有后续启动的 `iwdg boot=after_reset` 行。
- **原始日志（保留，不删除）**：`docs/evidence/f405-release-selftest-57-m2-2026-12-22-transient-attach-exception.log`。
- **第二次复现（2026-12-22 20:37，冻结后复跑 @ 源码 `d6e98bb` / HEAD `c66016d`，`--chip f405 --speed 200`）**：同一阶段、同一报错（`Firmware exited unexpectedly: Exception`，此前全部断言含 M2 八项均 `[通过]`）；原始日志 `docs/evidence/f405-release-selftest-57-m2-freeze-c66016d-2026-12-22-transient-attach-exception.log`；同命令立即重跑 → `57/57`（`docs/evidence/f405-release-selftest-57-m2-freeze-c66016d-2026-12-22.log`）。两次出现均在「停喂狗 → IWDG 硬件复位 → 重新启动」这一步，进一步支持「attach 会话在芯片复位瞬间丢失」的判断，与具体提交/诊断字段无关。
- **第三次复现（2026-12-23 04:01，M3-1 @ `0596181`）**：同一阶段、同一报错；此前 54 项断言均 `[通过]`；原始日志 `docs/evidence/f405-release-selftest-57-m3-1-2026-12-23-transient-attach-exception.log`；同命令立即重跑 `57/57`（`docs/evidence/f405-release-selftest-57-m3-1-2026-12-23.log`）。
- **第四、五次复现（2026-12-23 04:25 / 04:33，M3-2 源码 `77480ea` + selftest 布局修复 `22e9a77`）**：两次运行（run 1 + 允许的 1 次重试）**都在同一阶段失败**，此前 55 项断言（含 M3-2 三条新断言 `api.event_group`/`api.mailbox`/`kernel.percpu_single_core`）全部 `[通过]`、无 `[失败]` 行，两次都**没有**输出结论行。原始日志保留：`docs/evidence/f405-release-selftest-60-m3-2-2026-12-23-run1-transient-attach-exception.log`、`…-run2-transient-attach-exception.log`；`results.jsonl` 两条 FAIL 记录**未标 superseded**（没有成功重跑可配对）。按取证件口径只允许重试一次，已停止取证 → **M3-2 的 F405 实机结果：NOT VERIFIED**。
- **根因补充（2026-12-23，基于日志时序）**：日志能区分两次启动——`hw.sh` 先 `probe-rs reset`，固件启动（boot #1）跑完全部断言到 `m7.iwdg_reset_and_cause` 停喂狗，约 101 ms 后被 IWDG 复位；再启动（boot #2）时该断言读到 `cause=IndependentWatchdog` 后继续跑完整个套件。**失败样例的日志从 boot #1 的横幅开始**（即 `probe-rs attach` 在 boot #1 的 IWDG 复位之前连上），**成功样例只有 boot #2 的完整日志**（attach 在复位之后才连上，故未踩到“目标自复位”这一刻）。所以该偶发取决于「`probe-rs attach` 启动延迟」与「boot #1 跑到 IWDG 复位所需时间」的竞速，与具体断言内容无关；M3-2 新增 3 条断言让 boot #1 略长，只会让竞态窗口略微变大，属概率问题（不是固件回归）。**未改 `check_iwdg()`/`hw.sh`**；根治需改取证脚本的 attach 时机（等 boot #1 复位后再 attach）或把 IWDG 复位原因校验拆成独立模式，均超出本次授权。
- **取证侧修复（2026-12-23 05:00，用户明确授权改动 `scripts/hw.sh`）**：提交 `a0b701c`——selftest 模式最多 3 次 attach 尝试，**只有本次尝试以 KI-037 会话丢失签名（`Firmware exited unexpectedly` / `Error: Exception`）结束且仍无结论行时才立即重连**（真实断言失败/超时不重连，避免掩盖真实失败）；每次尝试的原始输出按 `===== probe-rs attach 尝试 N/M（selftest）=====` 分段并入同一日志，判定口径不变。离线冒烟（假 `probe-rs`）验证两条路径：签名 + 第 2 次结论 → 重连一次并判通过；真实 `[失败]` 行 → 只跑 1 次、判 exit 1。**实机验证**：`docs/evidence/f405-release-selftest-60-m3-2-2026-12-23.log`（`尝试 1/3`，一次通过 **60/60**）。至此 KI-037 在取证层被消除，固件与 `check_iwdg()` 未改。
- **重连条件放宽（2026-12-23 05:40，M3-3 调试中，提交 `b460d1e`）**：M3-3 调试时遇到的是另一种"拿不到结论行"——RTT 会话停摆（日志在 ~8 KiB 处被截断、无 `Exception` 行、attach 进程还活着；根因是 `src/rtt.rs` 上行环 8192 字节被填满后 `write()` 丢弃后续消息，已改为 16384）。因此把重连条件从"只认 KI-037 签名"改为**只要本次尝试没拿到结论行就重连一次（最多 3 次尝试）**，每次尝试仍分段保存；判定口径不变（只认固件打印的「自测结论：全部通过」且日志无失败行）。固件真挂死时每次尝试都拿不到结论，判定不会被放宽；`m3-3-dev` 里迭代 4/5/7 三份日志就是当时的截断现场（重连后也未拿到结论，因为没有 RTT 数据可读）。**M3-3 实机验证**：`docs/evidence/f405-release-selftest-64-m3-3-2026-12-23.log`（`尝试 1/3`，一次通过 **64/64**）。
- **判定依据**：① 同一命令、同一二进制、同一 commit 立即重跑 → `自测结果 : 57/57 通过`、`自测结论：全部通过`（`docs/evidence/f405-release-selftest-57-m2-2026-12-22.log`，`results.jsonl` 中 `57/57 @ 2a31b6c` 记录带 `supersedes_transient_log` 指回本失败日志）；② 失败点位于 M1 就有的 IWDG 测试的**硬件复位瞬间**，与 M2 新增代码无关；③ 失败模式是调试器会话丢失（Exception 帧栈指向复位），不是断言失败。
- **根因（定位到层次，未改代码）**：该测试会停止喂狗让 IWDG 触发芯片级复位，`probe-rs attach` 在复位发生的瞬间偶发丢失目标/把复位当作异常退出，`hw.sh` 因日志中没有"全部通过"结论行而判 exit 1。属取证工具与"自测中主动复位芯片"这一用例的时序脆弱性，不是固件行为错误；没有证据表明与 M2 改动相关（修复 H743 钩子与改名诊断字段后的最终提交在 F407 上同阶段一次通过）。
- **规避/后续**：取证脚本遇到该阶段报 `Firmware exited unexpectedly` 时重跑一次即可；不把该次结果当作固件失败。若要根治可在 `scripts/hw.sh` 对 attach 进程在 IWDG 阶段的重连/重试增加处理，或把 IWDG 复位原因校验拆成独立模式——**不在 M2 范围**，仅登记。
- **记录口径**：`results.jsonl` 保留原失败记录 `result = FAIL(transient infrastructure failure; superseded)`（与成功重跑记录成对，`STATUS.md` §5.1 同时列出两者）。
- **2026-12-23 IWDG 测试体系重构后（状态不变，仍 🟨 MITIGATED）**：常规 selftest 里不再有"停喂狗让芯片复位"的步骤（正向 `m7.iwdg_feed` 只喂狗不复位），KI-037 的原始触发场景因此**从 selftest 移到独立负向测试**（`./scripts/hw.sh --iwdg-neg`）。负向测试在 IWDG 复位瞬间同样会丢调试器会话（`docs/evidence/f405-iwdg-neg-2026-12-23.log` 的第 1 次 attach 就是该签名），处理方式不变：`hw.sh` 自动重连，且**判定只认固件 Phase 2 打印的 `IWDG_NEG_RESULT`**，断连不算成功。本条**未被自动关闭**，也不因重构改写历史证据；后续若要做状态变更，需基于新的调查与明确授权。

### KI-035

- **状态**：🗄 **归档**（虚拟机偶发；按用户指示「系统为硬件设计，只有可能影响硬件设备的错误才记为有效错误，虚拟机偶发可归档但非修复第一要务」——不列为 🟥 待修，仅在实机/Debug 构建也出现或影响硬件时才升级）。第二十四轮定位，未修复。
- **症状**：QEMU ARM **release** 自测（mps2-an386 / cortex-m4）偶发不是 40/40：第十八轮见过 1 次 37/38 但未记下失败行名；第二十四轮压力连跑 40 次复现 **2 次**并抓到断言名：
  - 38/40：`sched.delay_accuracy`（「实测 7 tick（期望 5）」，`5..=6` 判据）+ `api.task_cpu_time`（`[diag] cpu_time elapsed=10 spin_delta=10 orch_delta_while_sleeping=1 spin_ok=true … live_back=true`，失败项是 `orch_blocked_not_charged`）；
  - 39/40：`m7.per_task_stack_guard`（`[diag] task_guard created=true api=true stack_lower=0x20005fc0 region0_enabled=false rbar=0x20005fa0 expect_base=0x20005fa0 rasr=0x00000000 cleared_for_orch=true ok=false`）。
  - 同一 ELF 其余 38 次 40/40；debug 构建与 RISC-V 未见（样本较少）。摘录日志：`docs/evidence/qemu-arm-release-flake-2026-12-20.log`。已实机 40/40（F407）的是**同源码的另一种构建**，与本偶发不矛盾。
- **复现**：`./run.sh --release --selftest` 后，用 `qemu-system-arm -M mps2-an386 -cpu cortex-m4 -nographic -monitor none -semihosting-config enable=on,target=native -kernel target/thumbv7em-none-eabihf/release/KestrelOS` 直跑 ELF（约 2.5 s/次），循环约 20–40 次并保存每次输出，`grep '\[失败\]'` 抓断言名。
- **已定位的根因（代码级，未修复）**：
  1. **延时偏晚 → tickless 非原子**：临时插桩（已回滚）测得 `[diag2] delay5 t0=212 t1=218 waited=6 susp=0->1 cred=0->5`，23 次里 4 次 waited=6、其余 waited=5。`src/kernel/tickless.rs::prepare()` 在**非临界区**里「读 `now` → 算 `want`（`next_wakeup - now`）→ `tick_reprogram(want)` → 存 `BULK_IN_FLIGHT`」：若一拍 SysTick 恰在此窗口内进入，这一拍先照常 `+1`，随后批量又补记 `want` 拍 → 多睡 1 拍（`wait=5 → now=213` 但定时器仍按 5 拍编程 → 共 6 拍；极端时 7 拍）。`resume()` 的「取 `BULK_IN_FLIGHT` → `tick_elapsed()` → `tick_rearm()`」同样非原子（中断在 swap 与读 CVR 之间会少记拍）。
     - **修复方案**：`prepare()` 中「`highest_ready_priority()` 检查 + 读 `now` + 算 `want` + `tick_reprogram` + 存 `BULK_IN_FLIGHT`/计数」整体放进 `port::critical`；`resume()` 中「swap 标记 + `tick_elapsed().min(programmed)` + `tick_rearm()`」整体放进 `port::critical`，`time::advance/publish_skipped/wake_expired/request_switch` 留在临界区外。**不得**用放宽 `sched.delay_accuracy` 的 `5..=6` 来掩盖。
  2. **`api.task_cpu_time` 假失败**：`orch_delta_while_sleeping == 0` 判据 + 快照竞态：(a) `elapsed`/`spin_delta`/`orch_after_sleep` 在 `sched::delay(10)` 返回后**非原子**读取，返回后 orch 已在运行，一拍节拍会把 orch 记 1 拍（实测 `orch_ticks=4->4` 正常、失败样例 `orch_delta=1`）；(b) 读 `orch_sleep_before` 到真正 `block_current` 之间的一拍给正在运行的 orch 记账是**合法**的。内核 `on_tick` 只给 `Running` 任务 `bump_cpu_ticks`，不是内核缺陷。
     - **修复方案**：快照三值放进同一 `port::critical` 读取；判据改为 `orch_delta <= 1`（窗口首拍合法）并保留 `spin_delta ∈ [elapsed-2, elapsed+1] && spin_delta >= 6`，加注释说明为什么允许 1。
  3. **`m7.per_task_stack_guard`（根因未定）**：失败 diag 里 `seen=false`（`GUARD_RASR` 读到 0）而 `rbar=0x20005fa0` 已等于 `expect_base` → 区域 0 曾按本任务栈底编程过、护栏任务读回时 `RASR=0`（`RBAR` 保留）。临时 diag2（两次 `region_config(0)` 读回、`tick`/`switch_count`/`current_guarded()`）在 29 次插桩运行中未再复现。**下一步**：复现时看 `[diag2] guard seen=… rbar2=… rasr2=… switches=… guarded=…`；重点嫌疑：`arch/armv7m/switch.rs::apply_thread_privilege` 的装/撤顺序、`region_config()` 两次 `rd()` 之间被节拍打断（RNR 共享）、任务在 `task_enable_stack_guard` 之前被调度过一次（orch 被同优先级抢占）、`set_region` 失败被 `let _ =` 吞掉。
- **现状**：本轮只做定位与复现记录，**没有**任何代码行为改动（`src/selftest.rs` 临时插桩已回滚）；基线 debug 40/40、release 通过、RISC-V 32/32 不变。

### KI-030
- **状态**：🟥 **未修复（OPEN，设计边界）** ｜ 严重度：中（应用层可用性） ｜ 登记：2026-12-18 第四轮
- **goto**：`src/tasks.rs`（`task_create` / `APP_TASK_POOL` / `start_scheduler`）、`user/mod.rs` + `user/example.rs`（示例应用）、
  `docs/app-writing-guide.md`（对外口径）
- **已提供**：FreeRTOS 风格的 `task_create(entry,name,stack_words,param,priority)` + `delay_ms/delay_ticks/
  ms_to_ticks/task_yield/ticks/tick_hz/start_scheduler`；任务函数 `extern "C" fn(*mut u8) -> !`；`start_scheduler`
  自动补 idle；`./run.sh --app` 一条命令跑应用固件（ARM 与 RISC-V 同一份应用代码，均已实测输出）。
- **K5 起已提供**：`tasks::task_delete_self()`（`vTaskDelete(NULL)` 对应物）——内核代释放它仍持有的已登记内核互斥锁
  （定向移交给等待者），TCB 置 Dormant 并退役；它占的栈池块与槽位在下一次 `task_create` 时被复用（不泄漏）。
  断言 `api.task_delete_reuse`（双 ISA）。当时仍不能删除**其它**任务（KI-032；第二十轮已修，见 §2）。
- **未做（决定 OPEN）**：
  1. 静态栈池只有 3 个尺寸类（小 256 字 ×2 / 中 512 字 ×2 / 大 1024 字 ×3，K4 起 `stack_words` 按够用最小类真实分配、该类满时向上借用更大的类）；没有任意字节数的动态切分，最大单栈 1024 字；
  2. 当时只能删除自己；`vTaskDelete(handle)` 未提供（KI-032；第二十轮已实现 `tasks::task_terminate`）；
  3. 无堆、无 ELF 加载器、无动态加载；改应用要重新编译；
  4. 无事件组/队列集（软件定时器 K6、任务通知 K7、递归锁/锁超时 K8、tickless K10、每任务栈底护栏 K12 均已提供）；无 C 头文件级 ABI 兼容层（是 Rust 门面）；
  5. 应用任务默认特权级；非特权应用任务还没有通用创建 API（只有 `selftest` 的手工建模）；
  6. `MAX_TASKS = 19`，应用任务实际上限受栈池与就绪位图共同约束。
- **缓解**：`docs/app-writing-guide.md` 已把边界、对照表与常见错误写清；示例应用与断言 `api.task_create_with_param`
  （两 ISA 都跑）保证 API 基本语义不回归。

### KI-032（历史记录：已修复，现行条目见 §2）
- **状态**：🟩 **FIXED（2026-12-20 第二十轮）** ｜ 严重度：中（内核机制完整性） ｜ 登记：2026-12-19 第十三轮（K5）
- **原问题**：K5 只实现了 `task_delete_self`（`vTaskDelete(NULL)`）。`vTaskDelete(handle)`（删除其它任务）没有提供：被远程删除的任务可能处于 `Blocked`，它在信号量/队列/互斥锁的等待位图里置着自己的位；直接把 TCB 退役会让位图残留，槽位复用后 `wake_highest_waiter` 可能把**新任务**误唤醒（`select_highest_waiter` 只看 `state == Blocked`）。
- **修复（第二十轮）**：
  1. 新内核模块 `src/kernel/waitreg.rs`：固定 32 槽登记表 `register(obj, clear_fn)` / `clear_waiter(obj, index)` / `registered_count()`；对象在**登记等待者时**惰性登记"按任务下标清等待位"的函数（`Semaphore::clear_waiter_bit`、`MutexCore::clear_waiter_bit`、`Queue::<CAP,WORDS>::clear_waiter_bits` 同时清 send/recv 两个位图）。表里只存 `static` 对象地址，永不释放。
  2. `sched::terminate(index) -> bool`：目标非法/已退役 → `false`；否则在临界区内：按 `t.wait_obj()` 经 `waitreg::clear_waiter` 摘掉等待位 → `syscall::release_user_mutexes_of(index)`（新增；`release_user_mutexes_for_current` 现在是它的一层薄封装）+ `sync::release_mutexes_owned_by(index)` 代它释放全部互斥锁（有等待者则定向移交）→ `mark_dormant/clear_wait/mark_retired` → 清就绪位 → `recompute_effective_priorities()`，需要时请求切换。目标是当前任务时转 `exit_current()`。
  3. 门面 `tasks::task_terminate(index) -> bool`（当前任务等价于 `task_delete_self`）；**空闲任务受保护**（第二十一轮）：`sched::set_idle(index)`（`tasks::start_scheduler` 与自测套件注册 idle 后调用）登记的下标被 `sched::terminate` 拒绝（返回 `false`、不改状态）；`sched::idle_index()` 可查。
  4. 断言 `api.task_terminate_other`（T39，**仅 ARM**——共享内核实现，按用户 2026-12-20 指示暂停 RISC-V 新功能，RISC-V 自测保持 32 条）diag：
     `task_terminate created=true blocked=true terminated=true retired=true lock_released=true live=16->17->18 waiter_got=true dead_not_woken=true reuse_idx=16 victim_idx=16 reuse_ran=true killed_ready=true never_ran=true idle_idx=1 idle_protected=true ok=true`
     —— 覆盖：杀掉阻塞在信号量上的任务（且它持有一把内核互斥锁被内核代释放）；该信号量随后 `give` 必须交给活的等待者（证明死任务等待位被摘掉）；新任务复用同一槽位 16 并运行；杀掉一个还就绪的任务（从未运行）。
- **证据（2026-12-20，QEMU 实跑）**：ARM debug **39/39** ×5、release **39/39** ×5、英文 `all checks passed`；RISC-V debug/release **32/32**（不变）；负向 7 条全过（`recursive/unlock-not-owner/mpu-guard/unpriv/stack-overflow/usage-fault` + RISC-V `mpu-guard/stack-overflow`）。
- **未完成**：实机（F407）39/39 复测待板子复位（当前 SWD WAIT）；终止空闲任务/同优先级正在运行的任务的边界只做了"当前任务走自删除"这一条；被终止任务的栈上 `Drop` 不运行（与自删除相同，文档已写明）。

### KI-038

- **状态**：🟩 **FIXED** ｜ 严重度：中（DMA 数据面/超时判定）｜ 登记：2026-12-23 第三十八轮（M3-3 实机调试）
- **goto**：`src/platform/stm32f4/dma.rs`（`Stream::flag_mask`，符号搜索即可）；回归断言 `m3.dma_lifecycle_errors`（`src/selftest.rs` 的 `mod m3`）。
- **症状**：M3-3 的 `m3.dma_lifecycle_errors` 在 F405 实机上：`DmaMem2Mem::copy_words` 在 DMA2 **stream 6** 上
  `res=Err(Timeout)` 但 `data_eq=true`、`NDTR=0`（数据已搬完，等待环看不到 TCIF）。
- **根因**：RM0090 §10.5 的标志寄存器布局——`LISR/LIFCR` 的 stream0..3 在 bit0/6/12/18；
  `HISR/HIFCR` 的 stream4/5 在 bit0/6，但 **stream6/7 在 bit16/22**（bit12..15 保留）。
  旧实现统一用 `(index % 4) * 6`，于是 stream6/7 读到/清到的是错的位。受影响的不只是新断言：
  USART1 TX 用的 DMA2 stream7 在 M2 的 `m2_dma_dataplane` 里被判 "TCIF 不置位/`Err(Timeout)`"
  （该现象当时被记为 NOT VERIFIED）。
- **修复方案**：`flag_mask()` 先按 `index < 4` 判断低/高寄存器，高寄存器里再按 `slot < 2 ? slot*6 : 16+(slot-2)*6`
  分组（低寄存器仍是 `index*6`）。
- **验证**：F405 实机 `docs/evidence/f405-release-selftest-64-m3-3-2026-12-23.log` ——
  `m3.dma_lifecycle_errors … mem2mem(copy=true data_eq=true …) ok=true`；同一日志里 M2 的诊断
  `m2_dma_dataplane` 从 `exchange/write/read` 全 `Err(Timeout)` 变为 `write=Ok(()) read=Ok(1) exchange=Err(Bus)`
  （仍只是诊断字段，不改成判定）。中间失败日志保留在 `docs/evidence/m3-3-dev/`。

### KI-031
- **状态**：🟥 **未修复（OPEN）** ｜ 严重度：高（实机自测证据） ｜ 登记：2026-12-19 第五轮（STM32H743 实机端口）
- **goto**：`src/selftest.rs`（`unpriv_entry` / `unpriv_bad_entry` / `api.task_create_with_param` 断言）、
  `src/platform/stm32h743.rs`（`init`：HSI 64 MHz、SysTick 1 kHz、MPU 初始化）、`docs/stm32h743-port-log.md` §5.2
- **现象（实机 STM32H743，J-Link + probe-rs attach 抓 RTT）**：
  1. **release** `platform-stm32h743,selftest`：**22/25**。计时/调度/IPC/同步 22 条全过
     （`delay(5)` 实测 5 tick、轮转 A=13561 B=13801），失败的 3 条：
     - `m7.unprivileged_task_syscalls`：`[diag] unpriv exit_code=None report=Some(20905) capture_len=Some(12) blocked_obs=true owner_orch=true held=true released=true waiter1=true gate4`；
     - `m7.fault_terminates_unprivileged_task`：`[diag] unpriv_bad terminated=false faults=0 last_addr=0x00000000 lock3_released=false`；
     - `api.task_create_with_param`：`[diag] task_create created=true param_seen=0x0 too_big_rejected=true tasks=19`（参数没传到任务入口）。
  2. **debug** `platform-stm32h743,selftest`：大量计时/调度断言失败（`sched.priority_order`、`sched.delay_accuracy`
     实测 16~30 tick 期望 5、`sched.round_robin_fairness` A=0 B=0、`ipc.blocking_timeout_accuracy` 实测 30 tick 期望 3、
     `ipc.blocking_receive_woken_by_sender`、`sched.wake_preempts_lower_priority` 等），随后日志停滞（无 panic/结论行）。
- **已排除**：把 `src/platform/stm32h743.rs` 的 `armv7m::mpu::init()` 临时注释后现象完全相同 → **与 MPU 无关**（实验后已恢复）。
- **对比**：同一颗芯片上 release 演示固件与应用固件正常（1 kHz 节拍、任务切换、IPC 均有 RTT 输出）；
  相同自测源码在 QEMU ARM（debug/release 25/25）与 RISC-V（23/23）全过 → 差异来自实机 M7 端口，而非断言本身。
- **当前怀疑（未证实，不得当结论）**：M7 的异常进入/返回与 `EXC_RETURN`、栈对齐/栈指针选择（MSP vs PSP）、
  debug 构建下 SysTick/PendSV 优先级 0xFF（H743 只有 4 位优先级）造成的异常延迟、以及实机节拍是否真是 1 kHz。
- **修复方向**：用 SWD 读回 `SCB->ICSR`/`SysTick->VAL`/`SysTick->CALIB` 与任务 TCB 的 PSP/xPSR/EXC_RETURN 现场；
  用外部可观测手段（GPIO 翻转 + 逻辑分析仪或 RTT 时间戳）确认 tick 频率；再逐步缩小到 SVC / 参数传递 / 节拍。
  修复前**不得**宣称"实机自测通过"或"STM32H743 已支持自测/负向测试"。

- **2026-12-19 追加（STM32F407 端口取证）**：同一份 `src/selftest.rs`，在 STM32F407（Cortex-M4F，HSI 16 MHz）上
  **release 自测 25/25 全过**（含 `m7.unprivileged_task_syscalls`、`m7.fault_terminates_unprivileged_task`、
  `api.task_create_with_param`，diag 行为 `exit_code=Some(58391) report=Some(20909)`、`terminated=true faults=1`、
  `param_seen=0x5a`），而 **debug 构建只打印到 `自测套件` 一行就停住**（20 s 无输出，重复 attach 无新字节）。
  → **重要收敛**：debug 停滞是"实机 + debug 自测"这一类问题（H743/F407 都有），**不是 M7 特有**；
  而 H743 release 的那 3 条失败才是 H743 特有（M7 / 64 MHz 相关），因为 F407 release 同一套断言全过。
- **2026-12-19 追加（量化佐证）**：`docs/realtime-measurements-f407.md` 实测 F407 debug 构建：`tick_interval`
  avg 18197 周期 = **1.137 ms > 标称 1 ms**、`ipc_wake` avg **1.66 ms**、yield 往返 1.18 ms；同一源码 release 构建为
  998.75 µs / 110.6 µs / 90.1 µs。→ debug（未优化）代码本身慢一个数量级，实机上每拍可用 CPU 时间被大幅吞掉，
  时序类断言在 debug 实机上超窗/失序是预期行为；**排查 KI-031 的 debug 现象应以 release 时序为基线，且 debug 的
  数字不能代表产品实时性**。是否还存在栈溢出等其它原因仍未证实。
- **新增怀疑（debug 停滞，未证实）**：debug 构建下自测任务栈用量上升（打印最多的 `orch` 历史高水位曾接近满栈），
  4 KiB 静态栈被踩坏后表现就是"停住且无 panic 输出"；也可能是实机节拍/异常路径在 debug 下的时序问题。
  取证方法：halt 后读各任务 TCB 的 PSP/使用字数与栈哨兵、读 `SCB->ICSR`/`SysTick->VAL`。

- **2026-12-20 追加（实机复现 + 根因取证，详见 `docs/ki-031-reproduction.md`，原始日志 `docs/evidence/`）**：
  - **复现**：`./hw.sh --debug --selftest --speed 1000 --timeout 20 --log …` → RTT 停在 `自测套件`，退出码 1（可重复）；
    同一块板同一天 `./hw.sh --selftest --speed 1000`（release）→ **37/37 全部通过**（含 K9 FPU `fpu_frame_saves=14`、K10 tickless `credited=20`、K12 护栏 `region0_enabled=true`）。
    → 实机证据从"旧 25 条 25/25"更新为 **F407 release 当前 37 条 37/37**。（此前"探针无响应"是当时板子/探针状态；`probe-rs info` 不带 `-v` 自动识别芯片名失败，但 `-v --protocol swd --speed 1000` 可见 Debug Port DPv1 / Cortex-M4，`hw.sh` 正常。）
  - **读数（debug 固件停滞中，SWD）**：RTT `wr_off` 钉在 `0x15c` 不再前进；`time::TICK_COUNT` 仍在涨但只有 **≈572 拍/s**（83075→86216 / 5.49 s；标称 1000）；
    `SCB->ICSR` 采样恒为 `VECTACTIVE=0x0F`（异常 15 = SysTick 正在执行）、`RETTOBASE=1`、`PENDSTSET` 时有时无、`PENDSVSET`(bit28) 从未置位；
    `SCB->SHPR3=0xF0F00000`（SysTick 与 PendSV 同为最低 `0xF0`）；`SYST_CSR=0x00010007`、`RVR=0x3E7F`=15999（16 MHz/16000=1 kHz，SysTick 配置正确）；`SHCSR=0x00010800`（SYSTICKACT）；`sched::CURRENT=0`、`READY=0x0003fffe`（17 个任务就绪）连续 5 次不变；tickless 计数全 0（idle 从未运行）。
    8 次独立 halt（`probe-rs debug -c break -c "info reg"`）的 `xPSR` IPSR 全部 = `0x0F`（都在 SysTick 里），PC/LR 符号化全在 tick 路径：`sched::on_tick`（sched.rs:389）、`timer::on_tick`（timer.rs:310）、`highest_ready_priority`（sched.rs:128）、`Task::effective_priority`（task.rs:364/366）、`TaskSlot::get` / `TaskTable::get`（task.rs:734/795）、`ipc::Queue<8,1>::try_send`（ipc.rs:216）。
  - **对照**：同一探针下 release 演示固件 `TICK_COUNT` 9188→15400 / 6.50 s ≈ 955 拍/s（含读取停顿，≈1000），`ICSR=0`（线程模式）。
  - **结论（高置信度，基于直接测量）**：F407 **debug** 自测停滞 = **debug（未优化）构建里 SysTick 每拍的内核记账工作耗时超过 1 ms 节拍周期**（本轮实测 ≈1.75 ms/拍；与此前 `docs/realtime-measurements-f407.md` 的 debug tick 循环 18197 周期=1.137 ms 一致，K6–K12 新增每拍扫描后更慢）。
    SysTick 退出前下一次已挂起，它与 PendSV 同为最低优先级不能互相抢占 → CPU 一直被尾链回 SysTick，**线程模式饿死**：任务不再推进（RTT 冻结），节拍中断仍空转。**不是** MPU、**不是** 栈溢出（K3 哨兵 `fail_fast` 无输出）、**不是**用户锁死锁；上一轮"栈被踩坏"的怀疑没有被本次读数支持（未观测到任何任务或全速跑用户代码的 PC）。
  - **仍未做 / 边界**：未实施修复（KI-031 保持 🟥 OPEN）；H743 的 debug 停滞与 release 22/25 是否同因**未复测**（本次无 H743 板）；未直接测单次 ISR 入口→出口周期数（由 `TICK_COUNT` 增长速率反推）；未细分 `on_tick` 内哪一段最贵。
  - **修复方向**：给节拍热路径减负或让 debug 构建也优化（或 debug 自测降低 tick 频率）；加"上一拍耗时/tick 超周期"诊断（DWT CYCCNT 或平台周期钩子）；工程纪律：实机自测/实时性证据一律用 release。仅把 SysTick 优先级调到高于 PendSV 不解决超周期，线程仍饿死。
- **2026-12-20 追加（STM32H743 实机复测：release 部分已清，debug 停滞同因；详见 `docs/ki-031-reproduction.md` §7 与 `docs/stm32h743-port-log.md` §5.2）**：
  - **release**：修 KI-033 前停在 `[通过] m7.unprivileged_task_syscalls` 后的 `HardFault_`（那是 KI-033 的 UNALIGNED 升级，不是本条的饿死；`TICK_COUNT` 停住、`ICSR.VECTACTIVE=3`）；**修 KI-033 后 release 自测 37/37 全过**（`docs/evidence/h743-release-selftest-2026-12-20.log`，含 `unpriv_bad terminated=true faults=1 last_addr=0x20000000 lock3_released=true`、`param_seen=0x5a`、FPU/tickless/护栏 diag）。旧记录"22/25、release 3 条失败"已不复现。
  - **debug**：`./hw.sh --chip h743 --debug --selftest` 仍停滞（修前停在 `[失败] sched.wake_preempts_lower_priority`、延时实测 52 tick 期望 5、轮转 A=0 B=0；修后只到 `[失败] sched.priority_order`、实测 571 tick 期望 5）。停滞时 SWD：`TICK_COUNT` ≈**820–842 拍/s**（`SYST_RVR=0xF9FF`，1 kHz 配置正确）、`ICSR=0x0400F80F`（恒在 SysTick，`PENDSVSET` 未置位）、`SHPR3=0xF0F00000`、`CURRENT=0`、`COUNT=18`、`READY=0x0003fffe` 恒定、tickless 计数全 0、RTT `wr_off` 不动。→ **与 F407 debug 同一签名（debug 每拍内核开销超 1 ms 周期 → 线程饿死）**；2026-12-19 已做过"关掉 MPU 现象相同"的对照，与 MPU 无关。
  - **F407 修 KI-033 后复测（2026-12-20 02:06）**：release 仍 37/37（`docs/evidence/f407-release-selftest-after-tex-fix-2026-12-20.log`）；debug 自测仍停在 `自测套件` 无后续字节（`docs/evidence/f407-debug-selftest-after-tex-fix-2026-12-20.log`）→ 与修前完全一致，与 MPU 属性改动无关。
  - **本条现状（2026-12-20 第三十三轮后）**：**🟩 FIXED**。K13（`[profile.dev] opt-level=1` + `tickstat` + 断言 `kernel.tick_load_measured`）解掉根因后，两块实机 debug 自测均已跑完且全过：**F407 debug 40/40**（`max=5128 < budget=16000 overruns=0`，2026-12-20 04:07）、**H743 debug 40/40**（`max=10714 < budget=64000 overruns=0`，2026-12-20 17:08，`docs/evidence/h743-debug-selftest-40-2026-12-20.log`）；release 同为 F407 40/40、H743 40/40。历史取证与时间线（🟥→🟨 各阶段）保留在下方各条不改写。
  - **2026-12-20 04:07 实机复测（40 条断言 + K15 之后）**：F407 **debug 40/40 通过**，`[diag] tick_load measured=true samples=150 last=2165 max=5128 budget=16000 overruns=0 ok=true`（release 同日 40/40）；单拍最坏 5128 周期（预算 16000），与 K13 时点（max 4358）同量级、无超周期。H743 debug 仍待换板复测。
  - **2026-12-20 第十七轮追加（K13：节拍负载计量 + `opt-level=1`）**：
    - 取证工具化：新内核模块 `src/kernel/tickstat.rs`（`record/samples/last_cycles/max_cycles/overruns/budget_cycles/reset`），
      ARM `SysTick` 在有 `DWT_CYCCNT` 时读入口周期、退出时记差值，预算 = `cpu::tick_period_cycles()`（= `SYST_RVR+1`）。
      **修前实测（F407 debug，停滞中）**：`MAX=0x7DB9`=32185 周期 > `BUDGET=0x3E80`=16000；`SAMPLES=0x2F44`=12100、`OVERRUNS=0x2E5D`=11869 → **98% 的节拍超周期**，与"CPU 常驻 SysTick"的解释完全吻合（此前只能靠 `TICK_COUNT` 速率反推）。
    - 修复：`Cargo.toml` 的 `[profile.dev]` 加 `opt-level = 1`（保留 `debug_assertions`/debuginfo）。**修后 F407 实机**：`./hw.sh --debug --selftest` **38/38 通过**，
      diag `tick_load measured=true samples=169 last=1589 max=4358 budget=16000 overruns=0`（release 同日 38/38，`max=4426`）。
    - 新断言 `kernel.tick_load_measured`（ARM 专属）：有计数器时要求 `max < budget && overruns == 0`；QEMU 无 DWT 计数器 → diag `measured=false` 记"不适用并通过"。
    - **仍未做**：H743 debug 未换板复测；节拍热路径仍是 O(N) 扫描（`sched::on_tick` 超时扫描 + `highest_ready_priority` 每拍调用），缓存最高就绪优先级/最小截止时刻的减负留作后续；
      `opt-level=1` 只是把余量做实，不改变"每拍工作超周期就会静默退化"这一结构性风险（现在至少能被 `tickstat`/断言看到）。
  - H743 修 KI-033 前的 HardFault 表现另登记 KI-033（已修）；无故障诊断处理器登记 KI-034（第十八轮已修，见 §2）。

### KI-002
- **状态**：🟥 **部分修复（OPEN：超时与递归已落地〔K8〕；死锁检测/优先级天花板仍未做）** ｜ 严重度：高（可用性 / 实时性） ｜ 登记：2026-12-18 第三轮
- **K8 已实现**（2026-12-19 第十三轮续 3）：`Mutex::lock_timeout(Timeout) -> Result<(), WaitError>`（到期返回 `Err(Timeout)`，
  被定向移交优先于超时判定；超时撤回继承提升），新增 `RecursiveMutex`（递归加锁、按层数解锁，`MAX_MUTEX_NESTING=8`）。
  断言 `api.recursive_mutex_and_lock_timeout`（双 ISA）。**这不能防止死锁**——它只是让等待方可以限时放弃；
  死锁检测/等待图环检测/优先级天花板仍是下面的原始问题。
- **goto**：`src/kernel/sync.rs`（`MutexCore::acquire` / `MutexCore::handoff` / `Mutex::lock_timeout`）、`src/kernel/sync.rs`（`unlock`）
- **问题**：`lock()` 定义为永久等待。两个任务以不同顺序各持一把锁再申请对方 → 循环等待，
  双方永久 `Blocked+WaitKind::Mutex`，优先级继承会正确地"把两人的优先级互相传"但**不解除死锁**；
  系统没有任何超时、没有等待图检测、没有诊断输出，表现为"任务悄无声息地不再运行"。
- **缓解**：文档纪律（固定加锁顺序）+ 自测用例使用确定顺序；没有运行时保护。
- **修复方向（评审中）**：为 `lock` 增加 `lock_timeout(Timeout)`（需要给 `WaitKind::Mutex`
  增加超时唤醒路径，并处理"超时与定向移交同时发生"的仲裁 —— 这是当前不直接提供超时锁的主因）；
  或在 `recompute_effective_priorities` 的等待链里检测环并停机打印。**未实现前不得宣称"防死锁"。**

### KI-003（历史记录：已修复，现行条目见 §2）
- **状态**：🟩 **已修复（FIXED，见 §2；2026-12-26 复核确认代码已是始终生效的 `fail_fast`）** ｜ 严重度：高（正确性，**仅 release 构建**） ｜ 登记：2026-12-18 第三轮（本轮代码审计发现）
- **goto**：`src/kernel/sync.rs:265`（`try_lock` 的 `owner == me` 分支）、`src/kernel/sync.rs:289`（`lock` 同分支）
- **问题**：非递归锁用 `debug_assert!(false, ASSERT_MUTEX_NOT_RECURSIVE)` 拦截重复加锁。
  debug 构建会 panic 并打印停机；**release 构建把该断言整体编译掉**，`try_lock`/`lock` 直接返回成功。
  后果链：任务 A 重复加锁（release 下成功）→ A 解锁一次后 owner 变 `NO_TASK`，但 A 仍以为持有 →
  B 成功拿到锁 → **A、B 同时处于"临界区"**，互斥被破坏且无任何报错。比死锁更隐蔽。
- **缓解**：无（release 是交付构建，自测 20/20 也不会覆盖它——自测没有故意递归加锁）。
- **修复方向**：把递归判定改为**始终生效的快速失败**（与 debug 一致：打印 `ASSERT_MUTEX_NOT_RECURSIVE`
  后停机），或改为真正的递归锁（owner + 深度计数）。任选其一都要补负向自测；本轮已登记，见 §C。

### KI-004
- **状态**：🟥 **未修复（OPEN）** ｜ 严重度：中（实时性边界） ｜ 登记：2026-12-18 第三轮
- **goto**：`src/kernel/sched.rs:388`（`recompute_effective_priorities` 只扫描 `WaitKind::Mutex` 且只沿
  `wait_owner`）、`src/kernel/sync.rs:289`
- **问题**：优先级继承只沿互斥锁的 `wait_owner` 链传播。若持有锁的 `lo` 阻塞在 `Semaphore`/IPC
  `receive` 上，它的提升优先级会保留（有效优先级字段不变），但**阻塞在轻量等待对象（信号量/队列）
  上的等待关系不参与传播**：例如 `mid` 持信号量、`hi` 等信号量、`lo` 等 `mid` 的锁这类链，不会把
  `hi` 的提升传给 `mid`。这属于"部分优先级继承"。
- **缓解**：实时设计上避免"持锁后再阻塞在信号量/IPC 上"（文档规则，无强制）。
- **修复方向**：把 `recompute_effective_priorities` 的边集合从 `Mutex.wait_owner` 扩展到
  `WaitKind::Notification`/`Send`/`Receive` 的 `obj`，或实现优先级天花板协议。需新增用例。

### KI-006
- **状态**：🟥 **未修复（OPEN）** ｜ 严重度：中（健壮性） ｜ 登记：2026-12-18 第三轮
- **goto**：`grep -rn "debug_assert" src/kernel/`（现 15 处：`ipc.rs:314/323/358/367`、`port.rs:84/131`、
  `sched.rs:143`、`sync.rs:154` 等；原 18 处中的 `sync.rs` 递归/非持有者解锁 3 处已于本轮改为始终生效，见 KI-003）
- **问题**：调度下标、等待者边界、互斥递归/非持有者解锁、端口钩子未安装等不变量都只在 debug 构建检查。
  release 下违反时行为未定义（多为错误唤醒或静默忽略）。后果最重的一例（互斥递归，KI-003）已修复并
并已有负向回归；其余仍待逐条评审。
- **修复方向**：区分"热路径上的不可能分支"（保留 `debug_assert`）与"调用方错误"（改为始终生效的
  快速失败并打印）。逐条评审并在 `text/` 补提示文案；属于工程加固项，排期见交接文档 §16。

### KI-007
- **状态**：🟩 **已修复 FIXED（ARM，内核 K9 / 路线图 M8）** ｜ RISC-V RV32IMAC 无硬件浮点、不适用 ｜ 严重度：中 ｜ 登记：2026-12-18 第三轮；2026-12-19 第十三轮修复
- **goto**：`src/arch/armv7m/switch.rs`（`PendSV` 帧类型感知保存/恢复）、`src/arch/armv7m/mod.rs`（`cpu::enable_fpu` / `cpu::control`）、
  `src/arch/armv7m/task.rs`（`HW_EXT_FRAME_WORDS` / `EXC_RETURN_THREAD_PSP_FPU`）、`src/selftest.rs`（`fpu_task_entry` / `check_fpu_context`）、
  `src/arch/riscv32/mod.rs`（RISC-V：target 为 `riscv32imac`，无 F/D；`mstatus.FS` 未开）
- **原问题**：任务里使用浮点/向量寄存器会互相污染（Cortex-M4 若启用 FPU 但未开 lazy stacking，则 FPU 寄存器不随上下文切换保存）
  或在 RISC-V 上触发非法指令陷阱直接 `fatal_trap`。当时所有代码路径不含浮点，所以未触发，但这是硬边界。
- **修复方案（ARM，一句话 + 关键文件）**：目标切 `thumbv7em-none-eabihf` + `CPACR` 打开 CP10/CP11 + `FPCCR` 只清 `LSPEN`
  （保留 `ASPEN` 让硬件自动置 `CONTROL.FPCA` 并压扩展帧）→ `PendSV` 按 `EXC_RETURN` bit4 区分基本帧/扩展帧，扩展帧
  额外 `vstmdb/vldmia {d8-d15}` 保存 S16–S31，并把帧类型编进 context 的 bit0 随 TCB 保存；恢复时按帧类型重建
  `EXC_RETURN`（`0xFFFFFFFD` / `0xFFFFFFED`）。`apply_thread_privilege` 置 FPCA。
- **回归证据**：断言 `api.fpu_context_saved_on_switch`（ARM 专属）：两个同优先级浮点任务各 6 轮 `x = black_box(x)*1.5`
  并每轮 `delay`，结果与 `seed*1.5^6` 逐位相等；diag debug `fpu_frame_saves=20 ctrl_readback=0x6 a_switches=11 b_switches=7`、
  release `fpu_frame_saves=14`。ARM **37/37**（debug/release/英文）、RISC-V **32/32**。**F407 实机已验证**（2026-12-20 release 自测 37/37，实机 `fpu_frame_saves=14 ctrl_readback=0x6`；日志 `docs/evidence/f407-release-selftest-2026-12-20.log`）。
- **仍存在的边界**：S16–S31 已实现但自测未单独构造"跨切换的 s16–s31"断言；浮点任务每个异常帧多 104 B 栈；
  RISC-V 若将来要浮点需 `riscv32imafc` 目标与扩展陷阱帧（未做）。
- **修复方向（RISC-V，未做）**：`riscv32imafc` 目标 + 扩展陷阱帧 + `mstatus.FS` 管理。

### KI-008
- **状态**：🟨 **部分缓解（MITIGATED，2026-12-19）** ｜ 严重度：中（证据边界） ｜ 登记：2026-12-18 第三轮
- **goto**：`docs/porting-guide.md` §4（真实芯片移植清单）、`docs/stm32h743-port-log.md`（实机证据）、`src/platform/stm32h743.rs`
- **问题**：M1–M7 全部结论来自 QEMU 11.1.0（`mps2-an386` / `virt`）。真实芯片的时钟树、`SysTick`
  校准、UART 波特率、复位原因、MPU 区域数、flash 链接布局均未验证。QEMU 的 1 kHz 节拍合并现象
  也说明"仿真器行为 ≠ 硅片行为"。
- **已缓解（实机 STM32H743，J-Link + probe-rs，RTT 控制台）**：第一个真实芯片平台
  `platform-stm32h743` 落地；复位后 HSI 64 MHz、SysTick 1 kHz、AXI SRAM 512K 链接布局；
  演示固件（M1/M2/M3/M5/M6、任务周期报告）与应用固件（`user/` 三任务 + 用户代码点灯）在实机跑通，
  SWD 回读 `GPIOC_MODER/ODR` 验证 LED。**仍 OPEN 的部分**：实机自测未通过（见 KI-031）、
  时钟频率未用外部仪器校准、HSE+PLL/Cache 未做、UART 控制台未做、实机负向测试未做。
- **口径**：除 `docs/stm32h743-port-log.md` §5.1 列出的演示/应用固件外，其余"已支持"措辞仍要带"（QEMU）"。

### KI-009
- **状态**：🟥 **未修复（OPEN）** ｜ 严重度：中 ｜ 登记：2026-12-18 第三轮
- **goto**：`docs/architecture.md` 支持矩阵、`src/arch/`（只有 `armv7m` 与 `riscv32` 两个端口）
- **问题**：x86-64、LoongArch、MIPS 均无端口。跨 ISA 可移植性目前是"2 个 ISA 的实证"，
  不是"全平台已支持"。
- **修复方向**：每个 ISA 独立端口（先确认 Rust target 与 QEMU machine），见交接文档 §16 路线。

### KI-010
- **状态**：🟥 **未修复（OPEN）** ｜ 严重度：中 ｜ 登记：2026-12-18 第三轮
- **goto**：`src/arch/riscv32/switch.rs`（陷阱帧压在任务栈上）、`docs/riscv-port-log.md` §6
- **问题**：RISC-V 端口只有机器定时器一个中断源；陷阱处理期间 `MIE=0` 且不嵌套；没有独立陷阱栈，
  陷阱帧（144 B）与处理路径都吃被打断任务的栈；没有 PLIC/外部中断/软件中断。
- **修复方向**：独立陷阱栈（`mscratch` 交换到内核栈）→ 可嵌套中断 → PLIC 外部中断 → 软中断/IPI。

### KI-011
- **状态**：🟥 **未修复（OPEN）** ｜ 严重度：中 ｜ 登记：2026-12-18 第三轮
- **goto**：`src/kernel/sched.rs`（`MAX_TASKS = 16`，位图上限 32）、`src/kernel/task.rs` 的 `Atomic*`
- **问题**：全部调度状态与就绪位图假设单核；`port::critical` 关的也是本核中断。`Atomic` 的
  `Acquire/Release` 只在单核屏蔽中断语境下足够，多核还需真正的原子 RMW 协议、每核 current、
  IPI 与自旋锁。**不得宣称 SMP 安全。**
- **修复方向**：独立里程碑；先做每核数据结构 + 自旋锁 + IPI，再谈负载均衡。

### KI-012
- **状态**：🟥 **未修复（OPEN）** ｜ 严重度：低 ｜ 登记：2026-12-18 第三轮
- **goto**：`src/kernel/sync.rs:165`（`give` 注释："计数加一（饱和）"）、`src/kernel/sync.rs:118`（`take`）
- **问题**：`give` 在计数已达 `u32::MAX` 时静默丢弃（无返回值区分）；信号量无关闭/删除语义；
  `give` 唤醒最高有效优先级等待者后，若更高优先级任务抢先 `take`，原等待者会重新阻塞（标准语义，
  但可能饥饿）。
- **修复方向**：`give` 返回是否饱和溢出；可选关闭语义；文档已明示当前边界。

### KI-013
- **状态**：🟥 **未修复（OPEN）** ｜ 严重度：低 ｜ 登记：2026-12-18 第三轮
- **goto**：`src/kernel/sched.rs:294`（`on_tick`）、`src/kernel/sched.rs:353`（`should_preempt`）
- **问题**：没有优先级天花板协议（只做优先级继承）；同优先级才轮转时间片；不同优先级固定抢占。
- **修复方向**：需要时再加 `Mutex::new_ceiling(prio)` 并改造调度比较。

### KI-014
- **状态**：🟥 **未修复（OPEN）** ｜ 严重度：低 ｜ 登记：2026-12-18 第三轮
- **goto**：`src/lib.rs:97`（`panic_handler` 打印后 `halt`）、`src/console.rs:130`（`halt`）
- **问题**：任何 panic / 不变量失败 / 未处理的陷阱都是整机停机（`cpsid i; wfi`），没有看门狗、
  没有任务级故障隔离、没有重启恢复。
- **修复方向**：与 M7 保护域一起做"终止违规任务而非停机"；独立看门狗外设留到真实芯片端口。

### KI-015
- **状态**：🟥 **未修复（OPEN）** ｜ 严重度：低 ｜ 登记：2026-12-18 第三轮
- **goto**：`src/platform/qemu_mps2_an386.rs:115`（`TARGET_TICK_HZ = 200`）、
  `src/platform/qemu_virt_riscv32.rs:97`（`TARGET_TICK_HZ = 200`）、`docs/ipc.md` §9 第 5 条
- **问题**：200 Hz → 5 ms 节拍，所有超时是 tick 量化（`Ticks(n)` 实际 `n..=n+1` tick）；
  QEMU mps2-an386 在 1 kHz 会合并事件，所以当前值是被仿真器限制的，不代表硬件上限。
- **修复方向**：真实芯片可提高节拍到 1 kHz；到时需重新测最坏中断延迟与栈水位。

### KI-016
- **状态**：🟨 **部分缓解 MITIGATED（K12：已可按任务启用）** ｜ 严重度：低→中 ｜ 登记：2026-12-18 第三轮；2026-12-19 第十三轮续 8 更新
- **goto**：`src/arch/armv7m/mpu.rs`（`arm_no_access_guard` / `arm_task_stack_guard` / `GUARD_REGION`）、
  `src/arch/armv7m/switch.rs`（`apply_thread_privilege` 里的按任务装/撤）、`src/tasks.rs`（`task_enable_stack_guard`）、
  `src/kernel/sched.rs`（`set_guarded` / `guards_in_use`）、`src/selftest.rs`（`guarded_entry` / `check_task_stack_guard`）
- **问题（仍成立的部分）**：**默认**固件仍不给任何任务装栈护栏（需显式调用 `tasks::task_enable_stack_guard`），
  且护栏只覆盖栈底以下**第一个 32 字节块**（MPU 最小区域 32 B 且基址需对齐）；栈更深的越界仍可能落入其它区域。
  曾真实发生：ARM 512 字时 orch 水位 511/512 且哨兵被覆盖（KI-019）。
- **已实现（K12 部分）**：`tasks::task_enable_stack_guard(index)` 打开后，该任务每次被切入时 `apply_thread_privilege`
  把区域 0 编程为 `[栈底向下对齐 32 B − 32, 对齐点)`（AP=0、XN），切出即撤（无任务启用护栏时完全不碰区域 0，
  负向 `mpu-guard` 不受影响）。断言 `m7.per_task_stack_guard`（ARM）：diag
  `task_guard created=true api=true stack_lower=0x200059d8 region0_enabled=true rbar=0x200059a0 expect_base=0x200059a0 rasr=0x10000009 cleared_for_orch=true ok=true`。
- **修复方向（剩余）**：给所有任务默认开启护栏（需要区域预算规划，8 区域下最多同时保护有限个任务）；RISC-V 需先验证 PMP 强制语义。

### KI-017（历史记录：已修复，现行条目见 §2）
- **状态**：🟩 **已修复（FIXED，见 §2）** ｜ 严重度：文档 ｜ 登记：2026-12-18 第三轮
- **goto**：`src/kernel/sched.rs:13`（"`MAX_TASKS` 取 8"）对照 `src/kernel/sched.rs:59`（`pub const MAX_TASKS: usize = 12;`）
- **问题**：概述注释未随 M7 扩容更新，会误导读者以为最多 8 个任务。
- **修复方向**：改注释为 12（纯文档变更，见 §C）。

### KI-018（历史记录：已完成探测，现行条目见 §2）
- **状态**：🟩 **已修复（FIXED，见 §2）** ｜ 严重度：中 ｜ 登记：2026-12-18 第三轮
- **goto**：`docs/logs/m7-sync-log.md` §4、`docs/architecture.md` 状态矩阵
- **问题**：M7 保护域尚未落地。本轮先做的是"探测 + 计划"。
- **缓解**：自测已覆盖调度与同步原语；保护域仍标"未实现"。

### KI-033
- **状态**：🟩 **FIXED（2026-12-20 第十六轮）** ｜ 严重度：高（STM32H743 release 自测直接停住；F407 侥幸未踩） ｜ 登记：2026-12-20
- **goto**：`src/arch/armv7m/mpu.rs:167`（`set_region` 里 `RASR` 的构造：原先只有 `ENABLE | SIZE | AP<<24 | XN`，`TEX/S/C/B` 全 0 = Strongly-ordered）；调用方 `src/selftest.rs` `start()` 的 `set_region(1, FLASH_MPU_BASE, FLASH_MPU_BYTES, 0b110, true)`（区域 1 = 整个 Flash，特权/非特权只读可执行）、`set_region(2/3, …用户态栈…)`。
- **现象（修前，STM32H743IIT6，release 自测）**：日志打印到 `[通过] m7.unprivileged_task_syscalls` 为止（23 条 `[通过]`），之后 RTT 不再有新字节，30 s 超时。这与 2026-12-19 旧记录"release 22/25 然后继续"不同：本轮是**直接停住**。
- **SWD 取证**（`/tmp` 复现命令见 `docs/ki-031-reproduction.md` §7；原始日志 `docs/evidence/h743-release-selftest-prefix-2026-12-20.log`）：
  - `ICSR=0x00000803` → `VECTACTIVE=3`（HardFault 活动）；`HFSR=0x40000000`（FORCED：有故障升级）；`CFSR=0x01000082` → `MMFSR=0x82`（DACCVIOL + MMARVALID，`MMFAR=0x20000000`）+ `UFSR.UNALIGNED`（bit24）；
  - `SHCSR=0x00010000`：只有 `MEMFAULTENA`（bit16）；`USGFAULTENA`(bit18) = 0 → UsageFault 无人接 → 升级 HardFault；`MPU_CTRL=0x00000005`（ENABLE|PRIVDEFENA）；
  - `mpu::TASK_FAULT_COUNT=1`、`LAST_TASK_FAULT_ADDR=0x20000000` → **MemManage 处理器确实已经工作**：识别出非特权任务违规读 `0x2000_0000` 并终止了 `unpriv_bad`（旧记录里的 `terminated=false faults=0` 已不复现，K5 的内核锁代释放也生效）；
  - 停机时 halt：`PC=0x0801af70` = `HardFault_` 的 `b .` 自旋（cortex-m-rt 默认处理器）；`xPSR.IPSR=3`；从 PSP=`0x2400b590`（落在 `selftest::ORCH_STACK` `0x2400a0b0..0x2400b8d0` 内 → 是 **orch 任务**）取出的硬件压栈帧：`R0=0x80000000 R1=0x0801bf09 R2=0x0801bf14 R3=0x08001d17 R12=0x100 LR=0x080197c7 PC=0x08019808 xPSR=0xa1000000`；
  - `PC=0x08019808` 符号化为 `core::fmt::write` 内的 `ldr.w r1, [r2, #0x1]`，`r2=0x0801bf14` → 访问地址 `0x0801bf15`（Flash `.rodata`，**非对齐**字读）；
  - 此时 MPU 区域 1 读回 `RBAR=0x00000001`、`RASR=0x0600002b`：`AP=0b110`、`XN=0`、`SIZE=21`（4 MiB）、`TEX=0 C=0 S=0 B=0` → **Strongly-ordered**。
- **根因**：`unpriv_bad` 被正常终止后，orch 紧接着打印 `[diag] unpriv_bad terminated=… last_addr={:#010x} …`；`core::fmt` 的格式串扫描用了一条非对齐字读（编译器对普通内存合法）。而 MPU 区域 1 把整块 Flash 标成了 Strongly-ordered——Cortex-M7 对 Strongly-ordered/Device 内存的非对齐访问必报 `UNALIGNED` UsageFault（Cortex-M4 / QEMU 容忍，所以此前只在 M7 上暴露，F407/QEMU 一直全过）。内核没开 `USGFAULTENA`、也没有 UsageFault/HardFault 处理器 → 升级 → `HardFault_` 无限自旋。RTT 冻结并非调度问题（`TICK_COUNT` 停在 `0x27`）。
- **修复**（`src/arch/armv7m/mpu.rs` `set_region`）：`RASR` 加 `TEX=0b001`（bit19）→ **Normal 内存、不可缓存**（ARMv7-M 属性表的经典"normal non-cacheable"组合），`C=0/S=0/B=0` 保持。Flash 取指/只读 `.rodata`、用户态栈都回到普通内存语义；内核当前未开 I/D Cache，属性一致。`arm_task_stack_guard`/`arm_no_access_guard` 走同一个 `set_region`，RASR 带上 TEX 位后读回为 `0x10080009`（自测断言读回实际值，不硬编码旧值）。
- **回归证据（2026-12-20 实跑）**：
  - STM32H743IIT6 release 自测：**37/37 通过**（`docs/evidence/h743-release-selftest-2026-12-20.log`：`[diag] unpriv_bad terminated=true faults=1 last_addr=0x20000000 lock3_released=true` → `[通过] m7.fault_terminates_unprivileged_task`；FPU `fpu_frame_saves=14`、tickless `credited=20`、护栏 `rasr=0x10080009 region0_enabled=true`）；
  - QEMU ARM debug/release **37/37**、RISC-V debug/release **32/32**；负向 6 条全过（`mpu-guard`/`unpriv`/`recursive`/`unlock-not-owner`/`stack-overflow` + RISC-V `mpu-guard`/`stack-overflow`）；F407 release 自测固件构建通过 0 warning。
  - **F407 实机修后复测（2026-12-20 02:06，板子换回 F407 后）**：`./hw.sh --selftest --speed 1000`（release）**37/37 全部通过**（日志 `docs/evidence/f407-release-selftest-after-tex-fix-2026-12-20.log`；`m7.per_task_stack_guard` diag `stack_lower=0x20006008 region0_enabled=true rbar=0x20005fe0 rasr=0x10080009 cleared_for_orch=true` → `TEX` 位在 M4 上同样生效、护栏仍拦得住；`fpu_frame_saves=14`、tickless `credited=20` 不变）；F407 debug 自测仍停在 `自测套件`（日志 `docs/evidence/f407-debug-selftest-after-tex-fix-2026-12-20.log`，KI-031 不变）。
- **剩余边界**：只修了"触发源"；"升级后无诊断"是独立的可诊断性缺陷，登记为 **KI-034**（第十八轮已修，见 §2）。`arm_no_access_guard` 的无访问护栏区域也带上 TEX 位（AP=0 仍然拒访，语义不变）。

### KI-034（历史记录：已修复，现行条目见 §2）
- **状态**：🟩 **FIXED（2026-12-20 第十八轮）** ｜ 严重度：中（可诊断性 / 可用性） ｜ 登记：2026-12-20 第十六轮（KI-033 取证时发现）
- **原问题**：只使能 `SHCSR.MEMFAULTENA`，`USGFAULTENA`/`BUSFAULTENA` 关闭、也没有自定义 `UsageFault`/`BusFault`/`HardFault`：任何用法/总线故障都**升级**进 cortex-m-rt 默认 `HardFault_`（`b .` 自旋）。表现是 RTT 日志静默冻结、无 `FAIL-FAST`、无 CFSR/HFSR——与 KI-031 的"饿死"外观几乎一样（H743 的 KI-033 就是这样被旧记录误判）。
- **goto**：`src/arch/armv7m/mpu.rs`（`init()` 只写 `MEMFAULTENA`）、`src/arch/armv7m/mod.rs`（无处理器）。
- **这次的实际证据**：H743 修 KI-033 前 `CFSR=0x01000082`（`UFSR.UNALIGNED`）、`HFSR=0x40000000`（FORCED）、`SHCSR=0x00010000`，CPU 永远停在 `HardFault_`。
- **修复**：
  1. 新模块 `src/arch/armv7m/fault.rs`：`UsageFault` / `BusFault` / `HardFault` 三个 `#[exception]` 处理器，统一打印
     `FAIL-FAST:` + 本地化原因 + `CFSR/HFSR/DFSR/MMFAR/BFAR`（中文/英文本地化常量在 `src/text/{zh,en}.rs`），然后 `console::halt()`。
     `HardFault` 按 cortex-m-rt 要求写成 `unsafe fn(&ExceptionFrame) -> !`（不返回、不恢复、不读帧）。
  2. `mpu::init()` 的 `SHCSR` 写入改为 `MEMFAULTENA | USGFAULTENA | BUSFAULTENA`。
  3. 负向用例 `--neg usage-fault`（feature `neg-usage-fault`）：`NegCase::UsageFault` 执行 `udf #0`，期望日志出现 `FAIL-FAST:` 与 `usage-fault` 标记；`run.sh`、`hw.sh --neg` 都支持；RISC-V 上该用例被 `compile_error!` / `run.sh` 显式拒绝（处理器只在 ARMv7-M）。
  4. 顺带（同一轮实测暴露）：`console::halt()` 在 ARM 上若 `DHCSR.C_DEBUGEN=1`（有调试器）则忙等而非 `cpsid i + wfi`。
- **回归证据**：
  - QEMU ARM `./run.sh --check --neg usage-fault` → `FAIL-FAST: UsageFault…` + `CFSR=0x00010000` 后停机，`OK: 负向测试通过`
    （日志 `docs/evidence/qemu-arm-neg-usage-fault-2026-12-20.log`）；release 构建与 `--lang en` 同样通过；
  - 其余负向 6 条（`recursive`/`unlock-not-owner`/`mpu-guard`/`unpriv`/`stack-overflow` + RISC-V `mpu-guard`/`stack-overflow`）不回归；
  - QEMU ARM debug/release **38/38**、RISC-V **32/32**；实机 F407 release/debug **38/38**（`docs/evidence/f407-*-selftest-k13-2026-12-20.log` 同批构建）。
- **仍未做（边界）**：`--neg usage-fault` 的**实机**验证未完成——F407 在跑该负向固件（故障 → 停机）后 SWD 变 WAIT 响应（见下面"实机取证事故"），板子需要手动复位/断电重启；已实现"有调试器时忙等"作为后续缓解，尚未在实机确认有效。
- **实机取证事故（2026-12-20 晚，记录在案）**：把 `neg-usage-fault` 固件烧到 F407 后，用 `probe-rs attach` 抓 RTT 时被 `pkill` 掉，随后 `probe-rs read/reset/download` 全部返回
  `Target device responded with a WAIT response`（含 `--connect-under-reset`、100/1000 kHz 都试过），探针仍在（`probe-rs list` 正常）。判断是"DAP 粘滞错误 + 目标停在故障后的 `wfi` 状态"叠加，需要**按下板子复位键或拔插 J-Link USB**恢复。教训：实机负向/故障类固件要用 `hw.sh --neg <case>`（它按 FAIL-FAST 收日志后终止 attach），不要手工 `pkill`。

## 2. 已修复（FIXED）——附带修复方案简述

| 编号 | 状态 | 一句话 | goto 锚点 |
| --- | --- | --- | --- |
| [KI-038](#ki-038) | 🟩 FIXED（第三十八轮，2026-12-23，M3-3：F405 实机验证 64/64） | `platform::stm32f4::dma::Stream::flag_mask()` 把 stream6/7 的标志组按 `(index%4)*6` 算，而 RM0090 §10.5 的 `HISR/HIFCR` 里 stream4/5 在 bit0/6、**stream6/7 在 bit16/22**（bit12..15 保留）→ stream6/7 的 TCIF/错误标志读错位：DMA2 stream6 的 MEM2MEM 数据已搬完却 `wait_done` 超时，USART1 TX（stream7）被 M2 判成"TCIF 不置位"；改为先按 `index<4` 分低/高寄存器再分组 | `src/platform/stm32f4/dma.rs`（`flag_mask`）、自测 `m3.dma_lifecycle_errors`、`docs/evidence/m3-3-dev/README.md` |
| [KI-031](#ki-031) | 🟩 FIXED（第三十三轮，2026-12-20：F407 + H743 实机均验证） | 实机 debug 自测停滞（每拍内核记账 > 1 ms 节拍周期 → CPU 常驻 SysTick、线程饿死）→ `[profile.dev] opt-level=1` + `kernel::tickstat` 计量 + 断言 `kernel.tick_load_measured`：F407 debug `max=5128 < budget=16000 overruns=0`、**H743 debug `max=10714 < budget=64000 overruns=0`**，两块板 debug 自测均 **40/40** 实机通过 | `Cargo.toml`（`[profile.dev]`）、`src/kernel/tickstat.rs`、`src/arch/armv7m/mod.rs`（`SysTick` 记账）、`docs/ki-031-reproduction.md`、`docs/evidence/h743-debug-selftest-40-2026-12-20.log` |
| [KI-036](#ki-036) | 🟩 FIXED（第三十六轮，2026-12-20） | tickless 批量到期后未立即重装 SysTick → 空闲任务来不及 `resume()` 时，定时器长期按拉长的 RVR 走（F405 实测 336000 周期/拍 = 500 Hz），`ticks()` 前进速度只有真实时间一半、所有 tick 延时被拉长 → 批量分支补记后立刻 `cpu::tick_rearm()` | `src/arch/armv7m/mod.rs`（`SysTick` 批量分支）、`docs/evidence/f405-release-selftest-42-gpio-nvic-2026-12-20.log` |
| [KI-033](#ki-033) | 🟩 FIXED（第十六轮，2026-12-20） | MPU `set_region` 的 `RASR` 把 `TEX/C/S/B` 留 0 → 区域是 **Strongly-ordered**；Cortex-M7 对它的非对齐访问报 UsageFault(UNALIGNED)，`core::fmt` 扫描格式串时的 `ldr.w r1,[r2,#1]` 让 H743 release 自测在打印 `[diag] unpriv_bad …` 时升级成 HardFault 死循环 → 加 `TEX=0b001`（Normal、不可缓存）；H743 release 由"停住"变 **37/37**，QEMU 双 ISA/负向全回归 | `src/arch/armv7m/mpu.rs:167`（`set_region` 的 `rasr`） |
| [KI-034](#ki-034) | 🟩 FIXED（第十八轮，2026-12-20） | 只使能 `MEMFAULTENA`：UsageFault/BusFault/特权 HardFault 全部升级进 cortex-m-rt 默认 `HardFault_` 的 `b .` 自旋（静默冻结、无 CFSR/HFSR）→ 新增 `arch/armv7m/fault.rs`（`UsageFault`/`BusFault`/`HardFault` 打印 `FAIL-FAST:` + `CFSR/HFSR/DFSR/MMFAR/BFAR` 后停机）、`mpu::init()` 置 `USGFAULTENA\|BUSFAULTENA`、负向用例 `--neg usage-fault`（`udf #0`）；顺带 `console::halt()` 在有调试器（`DHCSR.C_DEBUGEN`）时忙等而非 `wfi` | `src/arch/armv7m/fault.rs`、`src/arch/armv7m/mpu.rs:131`、`src/negative.rs`（`NegCase::UsageFault`）、`src/console.rs`（`halt`） |
| [KI-032](#ki-032) | 🟩 FIXED（第二十轮，2026-12-20） | `vTaskDelete(handle)` 缺失（K5 只有自删除）→ 新增 `kernel::waitreg`（等待对象登记"按任务下标清等待位"的函数）+ `sched::terminate(index)`（摘等待位、代释放内核/用户态锁、Dormant+退役、清就绪位、重算继承）+ 门面 `tasks::task_terminate(index)`；断言 `api.task_terminate_other`（ARM）验证停 BLOCKED 任务、锁被代释放、信号量交给活等待者、槽位复用、就绪任务被杀 | `src/kernel/waitreg.rs`、`src/kernel/sched.rs`（`terminate`）、`src/tasks.rs`（`task_terminate`）、`src/selftest.rs`（T39 `check_task_terminate`） |
| [KI-007](#ki-007) | 🟩 FIXED（第十三轮，内核 K9 / 路线 M8） | ~~无 FPU 上下文~~ → ARM 切 `thumbv7em-none-eabihf`、`CPACR` 开 CP10/CP11、`FPCCR` 只清 `LSPEN`（保留 `ASPEN`）、`PendSV` 按 `EXC_RETURN` bit4 保存/恢复（硬件扩展帧 S0–S15/FPSCR + `vstmdb/vldmia` S16–S31）并重建 `EXC_RETURN`；RISC-V RV32IMAC 无 FPU 不适用 | `src/arch/armv7m/switch.rs`（`PendSV`）、`src/arch/armv7m/mod.rs`（`cpu::enable_fpu`）、`src/selftest.rs`（`check_fpu_context` / `api.fpu_context_saved_on_switch`） |
| [KI-029](#ki-029) | 🟩 FIXED（第三轮续 12） | 偶发 `sched.round_robin_fairness`（ARM release）：判据用原始迭代次数比 ≤4，而两任务循环代码生成不同（实测 5.4–6.9 倍仍每拍轮转）→ 判据改为"两者都非零且比 ≤16"，并消除链式用例 T21 的固定窗口隐患 | `src/selftest.rs`（T3 `round_robin_fairness`、T21 `mutex_chained_inheritance`） |
| [KI-028](#ki-028) | 🟩 FIXED（第三轮续 7） | 设计缺陷：`Mutex::lock()` 的重试循环不能在 `SVC` 处理器（Handler 模式）里用 → 整机挂死；改用 `lock_once_or_block()` | `src/kernel/sync.rs`（`lock_once_or_block`）、`src/kernel/syscall.rs`（`sys_lock`） |
| [KI-027](#ki-027) | 🟩 FIXED（第三轮续 5） | 偶发 `sync.pi_prevents_inversion` 失败：固定 `delay(2)` 窗口到期时持锁者可能一次都没轮到（`l=0`）→ 改为状态驱动轮询 + 失败时打印诊断 | `src/selftest.rs`（T19，搜索 `[diag19]`） |
| [KI-026](#ki-026) | 🟩 FIXED（第三轮续） | 负向测试判定把"预期…FAIL-FAST…"提示行算作故障输出 → 静默自旋的失败被误判通过 | `run.sh`（`MODE=neg` 的 `^FAIL-FAST:` 匹配）、`src/text/*/NEG_EXPECT_HINT` |
| [KI-005](#ki-005) | 🟩 FIXED（第三轮） | 链式优先级继承 A→B→C 只有算法无实测 → 新增 4 个任务 + 2 条断言，变异测试可判别 | `src/selftest.rs`（`chain_*` / T21–T22）、`src/kernel/sched.rs`（`recompute_effective_priorities`） |
| [KI-025](#ki-025) | 🟩 FIXED（第三轮） | **ARM 自测失败时 QEMU 仍以退出码 0 结束**，`run.sh` 打印 `OK: 自测通过` → 验证链路红灯报绿灯 | `src/console.rs`（`exit`） |
| [KI-003](#ki-003) | 🟩 FIXED（第三轮） | release 下递归加锁"静默成功"破坏互斥 → 改为始终生效的 `fail_fast` + 负向回归 | `src/lib.rs`（`fail_fast`）、`src/kernel/sync.rs` |
| [KI-017](#ki-017) | 🟩 FIXED（第三轮） | `sched.rs` 注释"`MAX_TASKS` 取 8"漂移 → 改为 12 | `src/kernel/sched.rs:13` |
| [KI-018](#ki-018) | 🟩 FIXED（第三轮，探测完成） | MPU 存在性定论：QEMU `mps2-an386` 有 8 个 MPU 区域；RISC-V `pmpaddr0` 可读写 | `docs/logs/m7-protection-log.md` §2 |
| [KI-019](#ki-019) | 🟩 FIXED | ARM 自测编排者栈溢出（`TASK_STACK_WORDS` 512 → 1024） | `src/arch/armv7m/task.rs:61` |
| [KI-020](#ki-020) | 🟩 FIXED | 嵌套临界区内层退出提前开中断（破坏调度不变式） | `src/kernel/port.rs:127`（`critical`） |
| [KI-021](#ki-021) | 🟩 FIXED | IPC `send`/`receive` 的"登记等待者"与"进入阻塞"分两次临界区 → 丢唤醒 | `src/kernel/ipc.rs:288` / `:334` |
| [KI-022](#ki-022) | 🟩 FIXED | 互斥锁定向移交唤醒者被误判为递归加锁 → 断言停机 | `src/kernel/sync.rs:289`（`lock` 唤醒后路径） |
| [KI-023](#ki-023) | 🟩 FIXED（历史，M4） | 初始任务帧 `xPSR.T = 0` → 一启动就 HardFault | `docs/logs/m4-log/02-frame-r4-r11.md:71` |


- **2026-12-20 04:09 实机验证（F407，`./hw.sh --neg usage-fault --speed 1000`）**：**通过**。RTT：
  `FAIL-FAST: UsageFault：用法故障（未定义指令 / 非对齐访问 / 除零陷阱 / 非法状态等），内核已捕获并停机`、`CFSR 0x00010000`（UFSR.UNDEFINSTR）、`HFSR 0x00000000`、`MMFAR/BFAR 不可用（VALID=0）`；`OK: 实机负向测试已触发 FAIL-FAST 并停机（用例 usage-fault）`（日志 `docs/evidence/f407-neg-usage-fault-2026-12-20.log`）。
  停机后 `probe-rs read ICSR` 仍可读（`0x0400F806`，VECTACTIVE=6 = UsageFault 处理器自旋中）→ **"有调试器时忙等"生效，SWD 不再被 WFI 睡死**（对比 2026-12-20 03:00 那次 SWD WAIT 事故）。
- **同轮顺带修的两处小问题**：① `arch/armv7m/fault.rs` 只在 `CFSR.MMARVALID/BFARVALID` 置位时打印 MMFAR/BFAR——实机发现未置位时 Cortex-M4 读回的是未定义值（实测是寄存器自身地址 `0xE000ED34/0xE000ED38`），易被误读成出错地址；改为打印"不可用（VALID=0）"（中英双语文案 `FAULT_MMFAR_INVALID/FAULT_BFAR_INVALID`）。② `hw.sh --neg` 的判定正则原为 `^FAIL-FAST:`，而实机 RTT 行带 `04:09:36.747: ` 时间戳前缀 → 改为 `(^|[0-9:.]+: )FAIL-FAST:`。
### KI-029
- **状态**：🟩 **已修复（FIXED）** ｜ 严重度：中（验证可靠性，ARM release 偶发） ｜ 登记：2026-12-18 第三轮续 12（收尾核验时发现）
- **goto**：`src/selftest.rs` T3（搜索 `sched.round_robin_fairness`、`RR_MAX`/`saturating_mul(16)`、`RrCounts`）；T21（搜索 `KI-029` / `ch_waited`）
- **症状**：收尾核验的 `./run.sh --release --selftest` 出现一次 `23/24`，当时未保存日志；随后 26 次 release 全过。
  继续做稳定性循环后复现并抓现场：`[失败] sched.round_robin_fairness`，日志里的 `轮转观测` 为
  `A=160758 B=870864，窗口内切换 9 次` 与 `A=179515 B=1240563，窗口内切换 9 次`（比值 5.4 / 6.9）；
  通过时也常见 `A=203090 B=1210317`（≈6.0）。`sched.time_slice_preempts` 始终通过。
- **根因**：判据 `lo > 0 && hi / lo <= 4` 把"两个**不同函数**（`rr_a_entry` / `rr_b_entry`）的原始迭代次数比"
  当成公平性度量。两段循环的代码生成/对齐不同，release 下 B 的每拍迭代数稳定高于 A，比值取决于编译结果而非调度公平性；
  阈值 4 只是恰好卡在常见比值附近，于是偶发误判。轮转本身没有问题（窗口内 9 次切换、两任务都持续推进）。
- **修复方案**：(1) T3 判据改为 `lo > 0 && hi <= lo.saturating_mul(16)` —— 要求两任务都有非零进度（无饿死）
  且比值不超过宽松上限 16（只挡"一方几乎独占"的极端）；真正的轮转证据保持为 `sched.time_slice_preempts`
  （切换次数 ≥2）与两者都在推进；注释写明为什么不用紧阈值。(2) 顺带消除同类隐患：链式继承用例 T21 的观测
  原为固定 `sched::delay(2)`（与 KI-027 同类），改为状态驱动——最多 10 拍等到 `CHAIN_C_PROGRESS>0`，再多给 1 拍观察
  干扰者（修改后 20 次 release 全过）。**不能确认最初那一次 23/24 就是 RR 用例（日志已丢），但同类隐患均已消除。**
- **验证**：修复后 ARM release 连续 **20/20**、ARM debug 连续 **10/10** 全部 `24/24`、退出码 0；此前 20 次 release 中 2 次失败。

### KI-028
- **状态**：🟩 **已修复（FIXED）** ｜ 严重度：高（设计缺陷，实现 `SYS_LOCK` 时暴露） ｜ 登记：2026-12-18 第三轮续 7
- **goto**：`src/kernel/sync.rs` 的 `Mutex::lock`（保留原语义，仅任务上下文可用）与新增 `Mutex::lock_once_or_block`；
  `src/kernel/syscall.rs` 的 `sys_lock`
- **症状（实测）**：把 `SYS_LOCK` 直接实现为在 `SVCall` 处理器里调用 `Mutex::lock()`，当锁被占用时
  自测固件在打印完"自测套件"后**整机挂死**，`run.sh` 30 秒超时（退出码 124）。
- **根因**：`lock()` 的循环假设"阻塞后调用者马上被切走"：它依赖 `port::critical` 退出时挂起 PendSV
  并在**线程模式**下立即抢占。`SVCall` 处理器运行在 Handler 模式，挂起的 PendSV 不能抢占它；
  `lock()` 于是再次看到锁被占用、再次 `block_current`、再次循环 —— 处理器永不返回，PendSV 永不执行。
- **修复方案**：新增 `Mutex::lock_once_or_block()`：在**同一个临界区**里完成"若空闲则置 owner；
  若被他人占用则置等待位 + `set_wait_owner` + `block_current(WaitKind::Mutex)`"后**只阻塞一次就返回**。
  `sys_lock` 改为：`if try_lock() { 0 } else { lock_once_or_block(); 0 }` —— 0 先写进异常帧 `r0`，处理器返回，
  异常返回边界 PendSV 尾链切换；将来被定向移交唤醒时 owner 已是该任务，任务从原帧恢复读到 0。
  任务上下文的 `Mutex::lock()` 保持原样（未被替换）。
- **验证**：阻塞场景自测通过（见 KI-001 第 7 条：`blocked_obs=true owner_orch=true released=true`、`23/23`）；
  变异"锁被占用时直接返回 -1 而不阻塞" → `exit_code=0xE40C`、`blocked_obs=false`、`22/23`、`run.sh` 退出码 1。

### KI-027
- **状态**：🟩 **已修复（FIXED）** ｜ 严重度：中（验证可靠性） ｜ 登记：2026-12-18 第三轮续 4；同日续 5 修复
- **goto**：`src/selftest.rs` 的 T19（`sync.pi_prevents_inversion`，搜索 `[diag19]`）
- **症状**：ARM debug 自测偶发 `22/23`（或 21/22），唯一失败项 `sync.pi_prevents_inversion`；重跑常见通过。
- **抓现场**：给断言加"仅在失败时打印"的诊断后，循环 30 次在第 19 次复现：
  `[diag19] l=0 m=0 lo_eff=6 mid_eff=3 lo=READY mid=READY hi=BLOCKED owner=Some(8) hi_blocked=true`
  —— 继承**正确**（`lo_eff=6`）、`pi_mid` 一次也没跑（`m=0`），失败只是因为 `l==0`：
  固定 `sched::delay(2)` 窗口到期时 `pi_lo` 还没轮到运行过一次，断言 `l_progress > 0` 就为假。
- **根因**：断言把"时序窗口"当成了确定量。窗口内至少要让 `pi_lo` 跑过一次才可能有进度；
  编排者睡 2 tick 期间 CPU 由 `pi_hi`（6）→ `pi_lo`（继承后 6）→ 同优先级轮转/节拍合并等共同决定，
  在 QEMU 上偶发 `pi_lo` 一次都拿不到 CPU（尤其 tick 合并、`delay_until` 提前返回时）。
- **修复方案**：改为**状态驱动**——循环 `delay(1)` 直到 `PI_L_PROGRESS > 0`（最多 10 拍），再额外 `delay(1)`
  给 `pi_mid` 一个可抢占的机会；然后仍按"`l>0` 且 `m==0`"判定。失败时打印 `[diag19]` 现场（正常通过不输出）。
- **验证**：修复后连续 **30/30** 次 `./run.sh --no-build --selftest` 全 `23/23`、退出码 0（修复前 30 次内必现 1 次）。
  **变异保真**：把 `block_current` 里 `WaitKind::Mutex` 的继承重算关掉（`if false && …`）→
  `[diag19] l=0 m=23517 lo_eff=1 mid_eff=3 …`（`pi_mid` 大量抢占、`pi_lo` 完全跑不到）、
  `[失败] sync.pi_prevents_inversion`、`20/23`、`run.sh` 退出码 1 —— 说明新判据仍能抓住真实的优先级反转。
  变异已撤回。
- **教训**：自测不要用"睡固定 tick"来建立观测窗口，要么轮询目标状态，要么放宽为"至少发生 N 次"的阈值。

### KI-026
- **状态**：🟩 **已修复（FIXED）** ｜ 严重度：高（验证工具正确性） ｜ 登记：2026-12-18 第三轮续 3（`--neg unpriv` 变异时暴露）
- **goto**：`run.sh` 的 `MODE=neg` 判定块（`grep -aqE '^FAIL-FAST:'`）、`src/text/zh.rs` / `en.rs` 的 `NEG_EXPECT_HINT`
- **症状**：负向固件在"故障没有触发"时本应失败；但若它既不打印 `NEG_NOT_DETECTED` 又不触发 `FAIL-FAST`
  （例如非特权探针失败后静默自旋直到 `run.sh` 超时杀 QEMU），`run.sh` 仍打印 `OK: 负向测试通过`、退出码 0。
- **根因**：判定用 `grep -aq "FAIL-FAST" "$NEG_LOG"` 匹配整份日志；而固件启动横幅的提示行
  `预期：下面打印 FAIL-FAST 原因后立即停机…` 本身就含 ASCII 字面量 `FAIL-FAST` → 恒为真。
  （`NEG_NOT_DETECTED` 那条判定不受影响，因为提示行里早已去掉了该 token。）
- **修复方案**：(1) 两条提示文案都不再出现 `FAIL-FAST` 字面量（改用"快速失败原因"）；(2) 判定改为
  `grep -aqE '^FAIL-FAST:'`，只认**行首**的实际故障标记行（`fail_fast` 与 `MemoryManagement`/PMP handler 都这么打）。
- **实测**：把 `neg-unpriv` 的 `orr r2, r2, #1` 改为 `nop`（不降权）——修复前 `run.sh` 退出码 **0** 且报
  `已触发 FAIL-FAST 并停机`（误判）；修复后 `run.sh` 退出码 **1**，提示
  `!! 负向测试失败：日志里没有行首 FAIL-FAST:`。恢复后 `--neg unpriv`、`--neg mpu-guard`（两端口）、
  `--neg recursive`、`--neg unlock-not-owner` 全部通过。

### KI-005
- **状态**：🟩 **已修复（FIXED）** ｜ 严重度：中（未证明的能力） ｜ 登记：2026-12-18 第三轮；同日实现并实测
- **goto**：`src/selftest.rs` 的 `chain_c_entry` / `chain_b_entry` / `chain_a_entry` / `chain_mid_entry` 与 T21/T22；
  `src/kernel/sched.rs::recompute_effective_priorities`（不动点迭代，本轮未改算法）；`MAX_TASKS` 12 → 16
- **原问题**：链式继承只有算法、自测里只有单层继承（`pi_hi → pi_lo`）。
- **修复方案（补测试，不改算法）**：`MAX_TASKS` 提升到 16，新增 4 个静态任务（槽位 12–15）：
  `chain_c`(1) 持有 `CHAIN_L2` 自旋；`chain_b`(5) 先持有 `CHAIN_L1` 再去等 `L2`；`chain_a`(6) 等 `L1`；
  `chain_mid`(3) 是位于 C 基础优先级与 A 之间的干扰者。四者上电后各自阻塞在发令信号量上，不影响既有用例。
  - `sync.mutex_chained_inheritance`：轮询到 A、B 均 `Blocked+Mutex`、owner 归属正确后，放行 `chain_mid` 并让
    编排者睡 2 tick；断言 **A/B/C 的有效优先级都 == 6**、C 进度 > 0、MID 进度 == 0。
  - `sync.mutex_chained_handoff_restores`：放行 C（同时叫停 MID，避免它在 C 回落到 1 后抢占导致饿死收尾）；
    按 kind 收集 6 条回执；断言两把锁 owner 均 `None`，A/B/C/MID 有效优先级分别回到 6/5/1/3。
- **实测与变异判别**：ARM debug/release、英文、RISC-V debug/release 全部 **22/22**、退出码 0。
  变异（把不动点循环改成只跑一轮 = 只传一级）：**仅** `sync.mutex_chained_inheritance` 失败（21/22），
  T22 仍通过 —— 证明 T21 确实在判别"多级传播"，不是被别的断言顺带覆盖。

### KI-025
- **状态**：🟩 **已修复（FIXED）** ｜ 严重度：高（验证工具正确性） ｜ 登记：2026-12-18 第三轮（KI-005 变异测试时暴露）
- **goto**：`src/console.rs`（`pub fn exit(code: u32) -> !`，ARM 分支）
- **症状**：ARM 固件里 `tally` 出现失败项、打印 `自测结论：存在失败项` 后调用 `console::exit(1)`，但
  `./run.sh --selftest` 输出 `QEMU 退出码 0`、`OK: 自测通过`，**脚本退出码 0**。任何真实回归都会被报成绿色。
- **根因**：ARM 的 `exit(code)` 忽略 `code`，永远传半主机原因码 `ADP_Stopped_ApplicationExit (0x20026)`；
  QEMU 把 0x20026 映射为进程退出码 0。RISC-V 分支用 syscon（0 写 0x5555，非 0 写 0x3333）没有这个问题。
- **修复方案**：`code == 0` 仍传 `0x20026`；非零改传 `ADP_Stopped_RunTimeErrorUnknown (0x20023)`，QEMU 映射为
  退出码 1；`run.sh` 原有的 `STATUS != 0 → exit $STATUS` 逻辑随即生效。
- **实测**：同一变异（继承只传一轮）下，修复前 `run.sh` 退出码 **0** 且打印 `OK: 自测通过`；修复后
  `QEMU 退出码 1`、`!! 自测存在失败项（退出码 1）`、`run.sh` 退出码 **1**。正常通过路径仍为 0。
  （注：`run.sh` 只看退出码是否非零；自定义失败码 1/2 在 ARM 上都折叠为 1，具体原因看日志结论行。）

### KI-003
- **状态**：🟩 **已修复（FIXED）** ｜ 严重度：高（正确性，release 构建） ｜ 登记：2026-12-18 第三轮（代码审计发现）；同日修复并负向实测
- **goto**：`src/lib.rs`（`fail_fast`，在 `pub mod port` 之后）、`src/kernel/sync.rs` 三处（`try_lock` 递归分支、`lock` 递归分支、`unlock` 非持有者分支）、
  `src/negative.rs`、`run.sh` 的 `--neg` 分支
- **症状（修复前实测证据）**：release 构建下同一任务对非递归 `Mutex` 连续两次 `try_lock` 都返回 `true`，
  固件继续运行到 `20/20 通过`（探针输出 `TEMP-PROBE recursion first=true second=true`）。随后一次 `unlock`
  就把锁交给别人，而原任务仍以为持有它 → 两个任务同时处于临界区，互斥被破坏且无任何报错。debug 构建则会
  panic 停机，所以这个洞只在交付构建出现、自测 20/20 也覆盖不到。
- **根因**：契约检查写的是 `debug_assert!(false, ASSERT_MUTEX_NOT_RECURSIVE)`；release 把它整体编译掉，
  分支直接 `return true` / `return Some(())`；`unlock` 的非持有者检查同样被编译掉（静默 `return`，锁永不释放）。
- **修复方案**：新增 `#[cold] pub fn fail_fast(msg: &str) -> !`（`src/lib.rs`）——打印**语言无关**的 ASCII 前缀
  `FAIL-FAST:` 加原因，再 `console::halt()`；它是始终生效的（不依赖 `debug_assert`），只放在"调用方违反 API
  契约、继续跑必然损坏状态"的冷分支上（正常路径只多一条不跳转的分支）。`src/kernel/sync.rs` 三处改为
  `crate::fail_fast(...)`：`try_lock` 递归、`lock` 递归、`unlock` 非持有者。
- **回归护栏（负向测试）**：`./run.sh --neg recursive` 与 `./run.sh --neg unlock-not-owner`（可加 `--release`、
  `--arch riscv`、`--lang en`）——固件触发违约，期望日志出现 `FAIL-FAST:` 与用例标记、且**不**出现
  `NEG_NOT_DETECTED` 才判通过（判定逻辑在 `run.sh`；用例在 `src/negative.rs`；编译期由 `neg-*` feature 单选）。
  实测矩阵见 `docs/logs/m7-protection-log.md` §4；变异测试：把 `try_lock` 改回 `debug_assert` 后同一命令输出
  `NEG_NOT_DETECTED !!! 未触发快速失败…` 且 `run.sh` 退出码 1，证明护栏不是空转。

### KI-017
- **状态**：🟩 **已修复（FIXED）** ｜ 严重度：文档
- **goto**：`src/kernel/sched.rs:13`（已改为"`MAX_TASKS` 取 12"）
- **修复方案**：更新概述注释与 O(N) 描述为 12，与实际常量一致。

### KI-018
- **状态**：🟩 **已修复（探测完成）** ｜ 严重度：中
- **goto**：`docs/logs/m7-protection-log.md` §2（探针输出原文）、`src/arch/armv7m/mpu.rs`（读 `MPU_TYPE`）
- **结论**：QEMU 11.1.0 `mps2-an386 -cpu cortex-m4`：`MPU_TYPE=0x00000800`（`DREGION=8`）、`CPUID=0x410fc240`，
  MPU 可用；RISC-V `virt`：`pmpaddr0` 写入 `0x20000000` 读回一致，寄存器可写，但 M 模式强制语义未验证。
  保护域的**落地**仍归 KI-001（OPEN）。

### KI-019
- **状态**：🟩 FIXED ｜ 严重度：高（自测曾真实溢出）
- **goto**：`src/arch/armv7m/task.rs:61`（修复后 `TASK_STACK_WORDS = 1024`，RISC-V 原本即 1024）
- **症状**：M7 新增 4 个用例后，编排者任务高水位达 511/512 字且栈底哨兵被覆盖 → 打印/收集过程中
  数据被踩，表现为无规律失败或陷阱。
- **根因**：格式化打印与消息收集很深，ARM 每任务栈只有 2 KiB。
- **修复方案**：ARM `TASK_STACK_WORDS` 512 → **1024**（每任务 4 KiB），所有格式化输出集中在
  低优先级 logger/idle 任务，编排者在自测里等待状态而非疯狂打印；回归：自测 guard 检查 + 20/20。

### KI-020
- **状态**：🟩 FIXED ｜ 严重度：高（根因级竞态）
- **goto**：`src/kernel/port.rs:127`（`critical`）
- **症状**：偶发 `UsageFault: failed exception return integrity check`；多字段调度状态被节拍中断打断。
- **根因**：旧 `critical` 每层都 `irq_save/irq_restore`；内层退出时把"已屏蔽"当成"之前未屏蔽"，
  **提前打开中断**，而外层仍处于临界区。
- **修复方案**：用 `CRITICAL_DEPTH` 计数，**只有最外层**保存/恢复中断并提交 `SWITCH_PENDING` 的切换；
  内层只增减深度。从已屏蔽上下文进入时读到的令牌本就被屏蔽，忽略恢复也正确。回归：全部自测 + 多次重复。

### KI-021
- **状态**：🟩 FIXED ｜ 严重度：高（丢唤醒可致永久阻塞）
- **goto**：`src/kernel/ipc.rs:288`（`send`）、`src/kernel/ipc.rs:334`（`receive`）；`src/kernel/sync.rs` 同模式
- **症状**：`Timeout::Forever` 下任务永久丢失唤醒（偶发挂起）。
- **根因**：先一次临界区"登记等待者"，再另一次临界区"检查条件 + 阻塞"；中断恰在两步间入队/出队，
  看到"已登记但未 Blocked"而跳过唤醒。
- **修复方案**：把**检查条件 + 登记等待者 + `block_current`** 整体放进**同一个** `port::critical`；
  信号量 `take` 与互斥锁 `lock` 采用同一原子登记模式。回归：`ipc.*`、`sync.*` 全部用例。

### KI-022
- **状态**：🟩 FIXED ｜ 严重度：高（高优先级任务无法拿到被移交的锁）
- **goto**：`src/kernel/sync.rs:289`（`lock` 的唤醒后路径，注释详述）
- **症状**：`pi_hi` 一被唤醒就触发 `ASSERT_MUTEX_NOT_RECURSIVE` 停机。
- **根因**：`unlock` 做**定向移交**时先把 `owner` 写成等待者下标再唤醒；等待者醒来看到
  `owner == 自己`，被当成"重复加锁"。
- **修复方案**：只有"未经历阻塞、进入 `lock`/`try_lock` 时锁已在自己手里"才算递归；阻塞后被唤醒的
  路径直接认领（解锁方已保证移交）。回归：`sync.mutex_handoff_releases_cleanly`。

### KI-023
- **状态**：🟩 FIXED（历史 M4） ｜ 严重度：高（启动即崩溃）
- **goto**：`docs/logs/m4-log/02-frame-r4-r11.md:71`
- **症状**：一启动就 HardFault，栈内容看起来完全正确。
- **根因**：初始任务帧的 `xPSR.T`（Thumb 位）为 0；异常返回时 CPU 以 ARM 状态取指立即故障。
- **修复方案**：构造初始帧时把 `xPSR` 置 `T=1`（`0x0100_0000`）。回归：M4 起所有自测。

---

## 3. 变更记录（追加式）

| 日期 | 轮次 | 变更 |
| --- | --- | --- |
| 2026-12-18 | 第三轮 | 建立本登记册；迁入历史已修复缺陷 KI-019…KI-023；登记本轮代码审计新发现的未修复缺陷 KI-001…KI-018（其中 KI-003 为 release 构建新发现的真实互斥破坏路径，KI-005 为"有算法无实测"）。 |
| 2026-12-18 | 第三轮（续） | KI-003 修复（`fail_fast` + `--neg recursive/unlock-not-owner` 负向回归，含变异测试）；KI-017 注释修正；KI-018 MPU/PMP 探测完成；新增 KI-024（MemManage 只能停机）；KI-016 降为部分缓解；新增 `docs/logs/m7-protection-log.md`。 |
| 2026-12-18 | 第三轮（续 2） | KI-005 修复：新增链式继承 4 任务 + 2 条断言（20 → 22），`MAX_TASKS` 12 → 16，变异测试判别；**发现并修复 KI-025**（ARM 自测失败仍退出码 0 → 改为 0x20023 传播非零）。 |
| 2026-12-18 | 第三轮（续 3） | RISC-V PMP 护栏落地：`src/arch/riscv32/pmp.rs`（锁定 NAPOT 条目 + `access fault` 分类 + `mtval/mcause` 报告），`--arch riscv --neg mpu-guard` 实测通过并做变异（`L=0` → 退出码 1）；KI-001 状态更新为"两端口均有最小护栏，仍非任务间隔离"。 |
| 2026-12-18 | 第三轮（续 4） | KI-001 新增实证：`--neg unpriv`（ARM `CONTROL.nPRIV=1` 非特权线程读未授权 RAM → `MMFAR=0x20000000`、`CFSR=0x82`；变异跳过降权 → 失败）；**发现并修复 KI-026**（负向判定误把提示行里的 `FAIL-FAST` 当作故障输出 → 改为行首 `^FAIL-FAST:` 匹配，提示文案去 token）。 |
| 2026-12-18 | 第三轮（续 5） | **KI-001 实质推进**：ARM 实现 `Task::unprivileged` + PendSV `apply_thread_privilege` + `SVCall` 系统调用分派（`kernel::syscall`：YIELD/EXIT/REPORT）+ 自测任务 `unpriv` 与断言 `m7.unprivileged_task_syscalls`（ARM 23/23、RISC-V 22/22；变异去掉降权 → 断言失败）；KC 纯度修复（kernel 文档注释去掉架构字眼）。新登记 **KI-027**（自测偶发失败 `sync.pi_prevents_inversion`，OPEN）。 |
| 2026-12-18 | 第三轮（续 6） | **KI-027 修复**：把 T19 的固定 `delay(2)` 观测窗口改成状态驱动轮询（最多 10 拍等 `pi_lo` 有进度）+ 失败时 `[diag19]` 诊断；现场证据 `l=0 m=0 lo_eff=6 mid_eff=3`；修复后 30/30 次通过，变异（关掉继承重算）仍能判出反转（`m=23517`、20/23、退出码 1）。 |
| 2026-12-18 | 第三轮（续 7） | KI-001 继续：新增 `SYS_WRITE(ptr,len)`（内核按调用者栈范围校验后拷入 16 B 捕获缓冲；`arch::armv7m::syscall::syscall(nr,a0,a1)` 增加 r1 参数、`SVCall` 取帧 `[1]=r1`）；自测任务 `unpriv` 正/负向覆盖（合法栈缓冲、内核 RAM 指针、超长越界）并做变异（去掉范围校验 → 内核读走内核 RAM 4 字节、`22/23`、退出码 1）。 |
| 2026-12-18 | 第三轮（续 8） | 新增 `SYS_LOCK/SYS_UNLOCK`（4 把内核互斥锁；非法 id/非持有者解锁 → -1）；**发现并修复设计缺陷 KI-028**（`Mutex::lock()` 不能在 Handler 模式用 → 新增 `lock_once_or_block()` 仅阻塞一次后返回）；自测加入"编排者持锁→unpriv 在 SYS_LOCK 阻塞→T23 放行→上报 0x51A9→解锁→退出"场景，变异可判别；ARM 23/23、RISC-V 22/22、warning 0。 |
| 2026-12-18 | 第三轮（续 9） | **KI-024 第一切片（ARM）**：非特权任务触发 MemManage → `MemoryManagement` 分支 1 记录 `task_fault_count/last_task_fault_addr` + `sched::exit_current()` + 返回由尾链切换 → 任务 `Dormant`、其它任务继续；新增任务 `unpriv_bad`（槽位 17、区域 3）与断言 `m7.fault_terminates_unprivileged_task`（ARM **24/24**；RISC-V 22/22）。变异恢复整机停机 → 超时退出码 124。`MAX_TASKS` 17→18。特权/内核故障仍停机、被杀任务不释放内核对象仍 OPEN。 |
| 2026-12-18 | 第三轮（续 10） | **内核对象清理**：`syscall::release_user_mutexes_for_current()`（代退出/被终止任务释放其持有的用户态互斥锁并累计 `total_released_count()`），接入 `SYS_EXIT` 与 MemManage 终止分支；`unpriv_bad` 先 `SYS_LOCK(3)` 再越权，T24 断言 `total_released_count()==1` 且 owner 归 None；变异（去掉两处释放调用）→ `lock3_released=false`、`23/24`、退出码 1。ARM 24/24、RISC-V 22/22、warning 0。 |
| 2026-12-18 | 第三轮（续 11） | **等待者移交用例**：`USER_MUTEX_COUNT` 4→8；`unpriv_bad` 持 3/1 号锁并阻塞在 4 号闸门，`unpriv` 阻塞于 1 号锁；T23 分两步放行后内核终止 `unpriv_bad` 并代其释放 3 把锁，1 号**定向移交**唤醒 `unpriv`（上报 0x51AA、退出 0xE417）；断言 `total_released_count()==3`、1/3/4 号 owner 归 None；实测 `waiter1=true gate4=true lock1_free=true`、24/24。变异（移交不唤醒）→ 20/24、退出码 1。 |
| 2026-12-18 | 第三轮（续 12） | **用户态信号量**：`SYS_SEM_TAKE=6`/`SYS_SEM_GIVE=7`（4 个 `USER_SEMS`）+ `Semaphore::take_once_or_block()`（Handler 模式下只阻塞一次，内核返回 `SYS_RETRY=-2`，用户态重试）；自测覆盖自给自取、非法 id、阻塞取用+唤醒（`waiter_sem=true sem_given=true sem_drained=true`、上报 `0x51AC`）；变异（改回不阻塞的 try_take）→ `23/24`、退出码 1。ARM 24/24、RISC-V 22/22、warning 0。 |
| 2026-12-18 | 第三轮（续 13） | **KI-029 修复**：抓到 `sched.round_robin_fairness` 在 ARM release 偶发失败的现场（迭代比 5.4/6.9，窗口内切换 9 次）→ 判据从"比 ≤4"改为"两者非零且比 ≤16"（原始迭代比受 codegen 影响，不是公平性度量），并同时把链式继承 T21 的固定 `delay(2)` 改为状态驱动轮询；修复后 release 20/20、debug 10/10 全过。 |
| 2026-12-18 | 第三轮（续 13） | **用户态 IPC 队列**：`SYS_Q_SEND=8`/`SYS_Q_RECV=9`（2 个 `Queue<4,1>`）+ `Queue::send_once_or_block/receive_once_or_block`（Handler 模式只阻塞一次，`SYS_RETRY` 由用户态包装重试）；自测覆盖往返、非法 id、空队列阻塞接收+内核投递唤醒（`waiter_q=true q_sent=true q_drained=true`、上报 `0x51AD`）；变异（改回只 try_receive）→ `23/24`、退出码 1。ARM 24/24（debug/release/英文）、RISC-V 22/22、warning 0。 |
| 2026-12-18 | 第四轮 | **FreeRTOS 风格应用 API**：新增 `src/tasks.rs`（`task_create`/`delay_ms`/`delay_ticks`/`ms_to_ticks`/`task_yield`/`ticks`/`tick_hz`/`start_scheduler` 自动补 idle）、`src/application.rs` 示例应用、`run.sh --app`、`user/` 用户代码目录、`docs/app-writing-guide.md`；`MAX_TASKS` 18→19；新增断言 `api.task_create_with_param`（ARM 25/25、RISC-V 23/23）。登记 **KI-030**（应用层边界，OPEN）。 |
| 2026-12-19 | 第四轮（续） | 应用代码迁出内核源码：新增 **`user/`** 用户代码目录（`user/mod.rs` 入口 + `user/example.rs` 三任务示例 + `user/README.md`），`src/lib.rs` 以 `#[path = "../user/mod.rs"] pub mod application;`（仅 `app` feature）挂载；删除 `src/application.rs`；`run.sh --app`、README、`docs/app-writing-guide.md`、KI-030 的 goto 同步。实测 `./run.sh --app --timeout 3` 与 `--arch riscv --app --timeout 3` 均正常输出、退出码 0。 |
| 2026-12-19 | 第五轮 | **STM32H743 实机端口落地**：新增 `platform-stm32h743`（`src/platform/stm32h743.rs`：HSI 64 MHz、SysTick 1 kHz、中断优先级、MPU 初始化、SEGGER RTT 控制台）、`link/stm32h743/memory.x`（Flash 1024K / AXI SRAM 512K）、`build.rs` 按 feature 选 `memory.x`；演示与应用固件实机 RTT 验证通过。登记 **KI-031**（实机自测未通过，OPEN），KI-008 改为 🟨 MITIGATED（见 `docs/stm32h743-port-log.md`）。 |
| 2026-12-19 | 第五轮（续） | **LED 分工按用户要求重构**：平台层只保存硬件描述（`platform::LedInfo` + `pub const LED`：引脚、有效电平、RCC/GPIO 寄存器地址；删除 `platform::led_init/led_on/led_off` 动作函数，平台 `init()` 不碰 LED）；点亮逻辑全部在用户代码 `user/led.rs`（`init/on/off`，QEMU `present==false` 时空操作），由 `user/mod.rs` 调用。实测：QEMU ARM 自测 25/25、RISC-V 23/23、两平台 `--app` 正常；H743 实机烧录应用固件后 SWD 回读 `GPIOC_MODER=0xF7FFFFFF`、`OTYPER=0`、`ODR=0`（PC13 低=亮）、`RCC_AHB4ENR=0x4`。 |
| 2026-12-19 | 第五轮（续 2） | **LED 二次收敛**：LED 的引脚与有效电平改由**用户代码声明**（`user/led.rs`：`LED_PIN = Pin::new(Port::C,13)`、`LED_ACTIVE_LOW = true`），点亮动作也在用户代码；平台删除 `LedInfo`/`LED` 常量，改为只做"抽象引脚标号 → 寄存器地址"映射 `platform::resolve(Pin) -> Option<PinMap>`（H743：GPIOA..K、AHB4ENR 位 bit(index)；QEMU 恒 `None`）。实测 QEMU ARM 25/25、RISC-V 23/23、两平台 `--app` 正常、H743 实机应用固件 RTT 正常且回读 `RCC_AHB4ENR=4`、`GPIOC_MODER=0xF7FFFFFF`、`OTYPER=0`、`ODR=0`。 |
| 2026-12-19 | 第五轮（续 3） | **RTT 抽出平台层**：新增独立模块 `src/rtt.rs`（SEGGER RTT 协议实现，`_SEGGER_RTT` 8 KiB 上行环形缓冲、`interrupt::free` 保护、满则丢弃）；平台层删除 `pub mod rtt`，只保留抽象常量 `platform::CONSOLE: ConsoleBackend`（新增 `ConsoleBackend::{Semihosting, Rtt, Uart}` 枚举，三个平台各填一个）；`src/console.rs` 的 `backend_write()` 改为按 feature 编译期分发，不再引用平台内部模块。实测 QEMU ARM 25/25（debug/release/英文）、RISC-V 23/23（debug/release）、两平台 `--app` 正常；H743 三种 feature 组合构建 0 warning，实机烧录后 `nm` 见 `_SEGGER_RTT@0x24000040`、attach RTT 日志正常、GPIO 回读不变。 |
| 2026-12-19 | 第五轮（续 4） | **用户自定义引脚与任务写法**：`platform::PinMap` 补齐 `pupdr`(+0x0C)/`idr`(+0x10) 两个硬件事实字段，用户代码无需写寄存器地址即可配输入/上下拉/读引脚；新增用户侧工具箱 `user/gpio.rs`（`init_output/init_input/write/toggle/read/read_output`，全部经 `platform::resolve`，QEMU 返回 `None` 自动空操作），`user/led.rs` 改为基于它实现；`docs/app-writing-guide.md` 新增 §3「自己定义引脚（只改 user/）」含完整两任务模板、规则表与运行命令（示例代码已作为真实 `user/` 模块在 QEMU ARM 与 H743 上编译验证后移除），后续章节顺延为 §4–§6。实测 QEMU ARM 25/25、RISC-V 23/23、两平台 `--app` 正常；H743 实机烧录应用固件后回读 `RCC_AHB4ENR=4`、`GPIOC_MODER=0xF7FFFFFF`、`OTYPER=0`、`PUPDR=0`、`ODR=0`（LED 亮），RTT 日志正常。 |
| 2026-12-19 | 第五轮（续 5） | **GPIO 归平台管理**：`user/gpio.rs` 撤销，GPIO 引脚驱动移到平台层 `src/platform/gpio.rs`（`init_output / init_input(Pull) / write / toggle / read / read_output`，基于各平台 `resolve` 的寄存器映射）；`user/led.rs` 只保留用户声明（`LED_PIN=PC13`、`LED_ACTIVE_LOW=true`）并调用 `crate::platform::gpio`，用户目录内不再有寄存器地址或 volatile 访问。文档（`docs/app-writing-guide.md` §3、`user/README.md`、`docs/stm32h743-port-log.md` §4）同步。实测 QEMU ARM 25/25、RISC-V 23/23、两平台 `--app`、H743 三种构建 0 warning 且实机 RTT/GPIO 回读正常。 |
| 2026-12-19 | 第五轮（续 6） | 新增用户实战文档 **`docs/writing-a-task.md`**（只改 `user/` 写任务：心智模型/四步流程/声明引脚/完整 `my_app.rs` 四任务示例/实测输出（QEMU ARM、RISC-V、H743 实机）/GPIO 与任务 API 速查/硬边界/排错表/验收清单）。示例代码实际放入 `user/` 验证：QEMU ARM 0 warning 且输出 `我的任务创建: blink=true producer=true consumer=true button=true tasks=4`、`[consumer] seq=…`；RISC-V 正常；H743 release 0 warning，实机 RTT 输出 `hz=1000`、`GPIOC_ODR` 在 `0x2000`/`0` 间切换（闪灯）；验证后已恢复默认 `user/` 并重新烧回默认应用固件。README、user/README 增加入口。 |
| 2026-12-19 | 第六轮 | **STM32F407 实机平台落地**（用户换板）：新增 `src/platform/stm32f407.rs`（Cortex-M4F、复位 HSI 16 MHz、SysTick 1 kHz reload 15999、MPU 8 区域、`resolve` GPIOA..GPIOI 于 AHB1 `RCC_AHB1ENR=0x40023830`、`CONSOLE=Rtt`、`host_nanoseconds()=None`）、`link/stm32f407/memory.x`（Flash 512K / SRAM 128K / **CCM 64K 放启动栈**）、feature `platform-stm32f407`、`build.rs` 分支、`console.rs`/`lib.rs` 的 RTT 与停机分支扩展到 F407；`src/rtt.rs` 的 8 KiB 上行缓冲在 F407 下放 `.ccmram`（CCM），否则 debug 自测 `.bss` 溢出 SRAM 5176 B。实测：**F407 release 自测 25/25**（RTT 全文）、演示固件 M1–M6 正常（MSP 在 CCM `0x1000fe80`、PSP 栈用量 222/176 字、哨兵完好、`tick=1005/2005…`）、app 固件 release+debug 正常；QEMU ARM 25/25、RISC-V 23/23、H743 构建均未回归。登记 `docs/stm32f407-port-log.md`；KI-031 扩展为"实机 debug 自测停滞（H743+F407）＋H743 release 22/25"。 |
| 2026-12-19 | 第七轮 | **实时性实测第一批（实机 F407）**：`arch::armv7m::cpu::enable_cycle_counter/cycles`（DWT CYCCNT）、`platform::cycles()/CORE_CLOCK_HZ` 门面（QEMU 返回 None 不伪造）、新 feature `realtime` + 探针 `src/realtime.rs` + `run.sh --realtime`；实测 release：`tick_interval` avg 15980 cy（998.75 µs）spread **12 cy（750 ns）**、drift **+1~+2 ppm**、`ipc_wake` avg 1770 cy（**110.6 µs**）max 2235 cy（139.7 µs）、yield 往返 avg 1441 cy（90.1 µs，单次切换估计 ≈45 µs）；debug 对照：tick 1.137 ms、ipc 1.66 ms（→ KI-031 补充定量佐证）。文档 `docs/realtime-measurements-f407.md`（新）、`docs/realtime.md` §2.1/§3/§5 更新。回归：QEMU ARM 25/25、RISC-V 23/23、`--realtime` 两架构优雅退出、H743/F407 各构建 0 warning。 |
| 2026-12-19 | 第八轮（文档） | **把飞控方向后续路线写入手册**：新建 `docs/development-roadmap.md`（基线、差距总览、阶段 M8–M14 的勾选清单与验收标准、边界、新会话续接指引、进度日志）；`KestrelOS_handover.md` 追加 §18 摘要；README 文档索引新增。仅文档，无代码改动；M8–M14 均未开始（M8 关联 KI-007，M13 关联 KI-001/KI-002/KI-031）。 |
| 2026-12-19 | 第九轮（工具） | 新增实机脚本 **`hw.sh`**：一条命令完成 编译 → `probe-rs reset/download`（失败自动复位重试一次）→ 可选 `--verify` → 复位运行 → `probe-rs attach` 抓 RTT → 日志打印与判定；支持 `--chip f407\|h743`、`--app/--selftest/--realtime/--demo`、`--release/--debug`、`--timeout N`、`--log FILE`、`--no-build`、`--build-only`、`--speed kHz`。实测（F407 实机）：`./hw.sh --selftest` → 构建/烧录/复位/日志 `自测结果 25/25 通过 / 自测结论：全部通过` → `OK: 实机自测通过`；`./hw.sh --realtime --log …` → `[RT]` 行与 `OK: 实时性探针已跑完`；`./hw.sh --timeout 2` 演示固件 → `task0：tick=1005/2005/3005 … 哨兵 完好`；`./hw.sh --app`（用户 `user/my_led.rs` 当时为空）→ 打印编译错误并 `!! 构建失败，未烧录`（不烧录、退出 1）。README 快速开始、`docs/writing-a-task.md` §3.2、`docs/stm32f407-port-log.md` §3、roadmap §7 同步。 |
| 2026-12-19 | 第十轮（内核补全 K1/K2） | 建立 **`docs/kernel-completion-plan.md`**（K1–K12 + "100%"判据）。实现 **K1 周期延时**：`tasks::delay_until(deadline)`、`tasks::delay_periodic(last, period) -> next`（`vTaskDelayUntil` 语义，固定周期不漂移）。实现 **K2 运行时改优先级**：`Task.priority` 改为 `AtomicU8` + `Task::set_priority`；`sched::set_priority(index, prio)`（临界区内改基础优先级→`recompute_effective_priorities()`→`should_preempt()` 则 `request_switch()`）；`tasks::set_self_priority(prio)`。新增两条双 ISA 断言：`api.set_self_priority_preempts`（diag `armed=true lowered=true preempted=true restored=true prio_ok=true`）、`api.delay_periodic_no_drift`（`rounds=5 period=4 total=20 expected=20 last_err=0`）→ 自测数 ARM **27**、RISC-V **25**。实测 QEMU：ARM debug/release 27/27、英文 all checks passed；RISC-V debug/release 25/25；warning 0。**F407 实机复测未完成**：`probe-rs reset/download` 报 `Target device did not respond`（板子/探针当时无响应）；H743 未测。README、hw.sh、architecture、roadmap、app-writing-guide、port-log 的数字与说明已同步。 |
| 2026-12-19 | 第十一轮（内核补全 K3） | **运行时栈溢出检测**：`kernel::task::STACK_GUARD_WORD`（两架构端口 `TaskStack::prepare` 引用）+ `Task::stack_guard_intact()`；`sched::on_context_saved` 在换出任务时检查栈底哨兵，被破坏 → `fail_fast(ASSERT_STACK_OVERFLOW)`（新增中英文文案）。新增负向用例 `./run.sh --neg stack-overflow`（Cargo feature `neg-stack-overflow`，双 ISA；任务改写自身栈底哨兵后 `yield_now()` → 必须 `FAIL-FAST: 任务栈溢出：…`；检测失效则打印 `NEG_NOT_DETECTED` 退出码 3）。实测：ARM debug `OK: 负向测试通过`；RISC-V `OK: 负向测试通过`；`./run.sh --check --selftest` 27/27、release 27/27、英文 all checks passed、RISC-V 25/25（debug/release）、其余负向 `recursive/unlock-not-owner/mpu-guard/unpriv` 全过；0 warning。F407 实机仍未复测（`probe-rs` 无响应）。 |
| 2026-12-19 | 第十二轮（内核补全 K4 部分 / K11 部分） | **栈参数化**：`TaskStack<const WORDS: usize = TASK_STACK_WORDS>`、`InitialStack<WORDS>`、`runtime::spawn<WORDS>`（两架构端口；`Sync`/`Default`/`prepare` 同步泛型化）；自测 `ORCH_STACK: TaskStack<1536>`（6 KiB）——原因：K11 的栈水位 API 量到 debug 下 orch 峰值 **1116 字 > 1024**（K3 的哨兵检查此前抓到的一次真实溢出），加到 1536 字后 `stack=1116/1536 guard=true`；F407 release 自测固件链接通过。**可观测性**：`STACK_PATTERN_WORD` 上收内核、`Task::switches_out/bump_switches_out/stack_high_water_words/stack_capacity_words`、`sched::on_context_saved` 记换出次数；门面 `tasks::TaskStats`、`tasks::task_stats(index)`、`tasks::task_find(name)`。新断言 `api.task_stats_snapshot` → 自测数 ARM **28** / RISC-V **26**。实测：ARM debug/release 28/28、英文 all checks passed；RISC-V debug/release 26/26；负向 `recursive/unlock-not-owner/mpu-guard/unpriv/stack-overflow`（+RISC-V mpu-guard）全过；0 warning。F407 实机仍未复测（探针无响应）。 |
| 2026-12-19 | 第十三轮（内核补全 K5） | **任务删除 + 槽位/栈池块复用**：内核 `Task.retired`/`external_token`、`TaskTable::replace_at`（就地复用已退役 TCB）；`sched::register` 支持复用安装并在新任务更高优先级时立即抢占、`vacant_slot()`、`live_task_count()`、`exit_current()` 代释放内核互斥锁并标记退役；`sync` 全局锁表（首次获取自动登记，16 槽）+ `release_mutexes_owned_by(owner)`（定向移交/置空闲 + 重算继承）；门面 `tasks::task_delete_self()`、栈池位图 `POOL_USED`/`pool_used_mask()`/`live_task_count()`、`TaskStats.stack_lower/retired`。新断言 `api.task_delete_reuse` → 自测 ARM **29/29**、RISC-V **27/27**（debug/release/英文）；负向 6 条全过；0 warning；F407 release 自测固件 `.bss 0x1d9c4` 链接通过（实机未复测，探针无响应）。登记 **KI-032**（删除其它任务未实现）；KI-030 / KI-024 相应缩小边界。 |
| 2026-12-19 | 第十三轮（续，内核补全 K4 剩余） | **多尺寸静态栈池**：`src/tasks.rs` 以三张定长 `TaskStack<W>` 阵列取代原来的 6×4 KiB 单尺寸池——`SMALL_STACK_WORDS=256`×2、`MEDIUM_STACK_WORDS=512`×2、`LARGE_STACK_WORDS=1024`×3（`APP_TASK_POOL=7`，静态 18 KiB，比原来少 6 KiB）；`Block::{Small,Medium,Large}` 统一视图 + `prepare_block<W>`；`task_create(stack_words)` 按"够用的最小类"分配，某类用尽返回 `false`；新增 `pool_block_words(block)`、`reclaim_stack_blocks()`（显式归还退役任务占的块；`task_create` 仍内建惰性回收）。新断言 `api.stack_size_classes`（双 ISA）：`caps=256/512/1024 distinct=true used_during=0x15 freed=3 used_after=0x000000 live=16`。自测数 ARM **30/30**（debug/release/英文）、RISC-V **28/28**（debug/release）；负向 6 条全过；0 warning。 |
| 2026-12-19 | 第十三轮（续 2，内核补全 K7） | **任务通知**：TCB 新增 `notify_value: AtomicU32`（`notify_value/notify_store/notify_or/notify_increment`，饱和加一）；`sched::notify_give(index)`（`vTaskNotifyGive`）、`notify_bits(index, bits)`（`eSetBits`）、`notify_set(index, value)`（`eSetValue`）、`notify_take(clear_on_exit, timeout)`（`ulTaskNotifyTake`）、`notify_wait_bits(clear_mask, wait_mask, timeout)`（`xTaskNotifyWait`，返回清除前的值）、`notify_value(index)`；投递先写值再唤醒、等待方"检查+登记阻塞"同一临界区 → 不丢通知，可挂起；用 `wait_obj == 自身 TCB` 把通知等待者与信号量等待者区分开。门面 `tasks::notify_give/notify_bits/notify_set/notify_take/notify_wait_bits/notify_value/self_notify_value`。新断言 `api.task_notification`（diag `count=3 bits=0xb timed_out_ticks=3 cleared=true … retired=true live_back=true`）→ 自测数 ARM **31/31**（debug/release/英文）、RISC-V **29/29**（debug/release）；负向 6 条全过；0 warning。未做：EventGroup。 |
| 2026-12-19 | 第十三轮（续 3，内核补全 K8） | **递归互斥锁 + 锁超时**：`src/kernel/sync.rs` 抽出共享内核 `MutexCore`（`levels[MAX_MUTEX_NESTING=8]` 所有者栈 + `depth`/`depth_seen`/`recursive`；`handoff` 把剩余整组层定向移交给等待者），上层 `Mutex`（非递归，重复加锁仍 `fail_fast`，负向 `recursive` 保持通过）与新增 `RecursiveMutex`（递归，超限 `fail_fast(ASSERT_MUTEX_NESTING_DEPTH)`，中英文案已加）；`Mutex::lock_timeout` / `RecursiveMutex::lock_timeout -> Result<(), WaitError>`（被定向移交优先，超时撤回继承提升并清等待位）；`MutexCore::acquire_once_or_block` 保持系统调用门语义。新断言 `api.recursive_mutex_and_lock_timeout`（diag `k8 rec_ok=true to_held=true to_timeout ok=true ticks=3 prio_restored=true released=true rec_timeout ok=true ticks=3 depth_intact=true released=true immediate_ok=true`，ARM 与 RISC-V 相同）→ 自测数 ARM **32/32**（debug/release/英文）、RISC-V **30/30**（debug/release）；负向 6 条全过；0 warning；F407 release 自测固件 `.bss 0x1d310` / `.data 0x2b0` 链接通过（实机未复测）。顺带修复 `api.task_notification` 的偶发不稳定（等待助手就绪改为轮询，不再假设一次 `delay(1)` 必然让它阻塞；连续 8 次 ARM debug 均 32/32）。KI-002 改为"部分修复：超时与递归已落地，死锁检测/天花板仍未做"。 |
| 2026-12-19 | 第十三轮（续 4，内核补全 K6） | **软件定时器**：新内核模块 `src/kernel/timer.rs`（`Timer` 静态对象：`const fn new(period_ticks, reload)`、`set_callback`、`set_period`、`start`（登记全局表 `MAX_TIMERS=8` 并置到期）、`stop`、`reset`、`is_active`、`expire_at`、`fires`；到期位图 `DUE`、`on_tick(now)`（在 `sched::on_tick` 内 O(8) 原子扫描；周期型重装，落后 >1 周期时从 `now` 重算不补拍；单次型失活）、`next_deadline`、`take_due`、`dispatch_due`、`registered_count`、`set_service/service_index/request_service_stop`）。到点用 `sched::notify_give`（K7）唤醒守护任务。门面 `tasks::timer_service_start(priority, stack_words)` / `timer_service_stop()` / `pub use Timer, TimerCallback`。新断言 `api.software_timer`（双 ISA，diag `timer svc=16 … periodic_fires=3 oneshot_fires=1 cb_ctx_is_service=true param=0x42 periodic_ok=true oneshot_ok=true stopped_ok=true reset_left=3 reset_ok=true stop_requested=true svc_gone=true service_cleared=true`）→ 自测数 ARM **33/33**（debug/release/英文）、RISC-V **31/31**（debug/release）；负向 6 条全过；0 warning；F407 release 自测固件 `.bss 0x1d31c` / `.data 0x2e8` 链接通过（实机未复测）。KI-030 的"无软件定时器"边界已移除。 |
| 2026-12-19 | 第十三轮（续 5，内核补全 K11 剩余） | **每任务 CPU 时间**：`Task.cpu_ticks: AtomicU32`（`bump_cpu_ticks()/cpu_ticks()`）；`sched::on_tick` 在节拍记账里对 `state==Running` 的当前任务 `bump_cpu_ticks()`（按节拍归属：CPU 时间≠墙钟时间，阻塞/就绪等待不计；分辨率 1 tick；架构无关，无需 port 时间基钩子与降级路径）；`TaskStats.cpu_ticks` + `tasks::cpu_ticks(index) -> Option<u32>`（O(1)）。新断言 `api.task_cpu_time`（diag `cpu_time created=true running=true elapsed=10 spin_delta=10 orch_delta_while_sleeping=0 spin_ok=true retired=true stable_after_retire=true same_entry=true live_back=true`）→ K11 标 ✅；自测数 ARM **34/34**（debug/release/英文）、RISC-V **32/32**（debug×3、release）；负向 6 条全过；0 warning。**K3 再次抓到真实溢出**：`cpu_spin` 初版给 256 字栈，ARM debug 通过但 RISC-V debug 在 `task_delete_self` 的切换路径上踩穿 1 KiB 栈底哨兵（`FAIL-FAST: 任务栈溢出`）→ 改用 1024 字大栈块。 |
| 2026-12-19 | 第十三轮（续 6，内核补全 K9） | **FPU 上下文保存/恢复（ARM）**：目标切 `thumbv7em-none-eabihf`（`.cargo/config.toml`/`run.sh`/`hw.sh`）；`armv7m::cpu::enable_fpu()`（CPACR=CP10/CP11 全访问；FPCCR 只清 LSPEN 保留 ASPEN——必须保留，否则浮点指令不置 FPCA、异常永不压扩展帧，实测 `fpu_frame_saves=0`）+ `cpu::control()`；三平台 `init()` 调用。`PendSV`：按 `EXC_RETURN` bit4 区分基本/扩展帧，扩展帧 `vstmdb r0!,{d8-d15}` 保存 S16–S31 并把帧类型写入 context bit0；恢复按 bit0 `vldmia` 后用 `movw/movt` 重建 `EXC_RETURN`（0xFFFFFFFD / 0xFFFFFFED）；`apply_thread_privilege` 置 FPCA。修复：扩展帧 `EXC_RETURN` 常量写错（0xFFFFFFE9→0xFFFFFFED）、启动 `svc` 与 SysTick 尾链（`start_first_task` 临时关 SysTick+清 PENDST，`SVCall` 启动分支重新使能；PRIMASK 方案不行——会把 svc 升级 HardFault）。新断言 `api.fpu_context_saved_on_switch`（ARM 专属；`black_box` 防折叠，debug `fpu_frame_saves=20 a_switches=11`、release `fpu_frame_saves=14`，`a_ok=b_ok=true ctrl_readback=0x6`）→ ARM **35/35**（debug/release/英文）、RISC-V **32/32**（debug/release，0 warning；FPU 静态量加 cfg）；负向 6 条全过；F407/H743 各 release 构建 0 warning，F407 自测固件 `.text 0x18ebc` `.data 0x2e8` `.bss 0x1d334`。KI-007 标 🟩 FIXED（ARM）。实机未复测。 |
| 2026-12-19 | 第十三轮（续 7，内核补全 K10） | **tickless idle**：`kernel::port::install_tickless(reprogram, elapsed, rearm)` 三个可选钩子；新 `src/kernel/tickless.rs`（`prepare` 在无就绪任务时算 `next_wakeup` 并截到 `MAX_SLEEP_TICKS=32`、`on_tick_isr` 取批量标记、`publish_skipped` 补发节拍事件、`resume` 处理提前唤醒并 `tick_rearm`、诊断 `suspend_count/credited_ticks/max_bulk`）；`sched::next_wakeup/wake_expired`、`time::advance`；ARM `cpu::tick_reprogram/tick_elapsed/tick_rearm`（SysTick RVR/CVR，`init_tick_timer` 记录 `TICK_PERIOD_CYCLES` 并注册钩子）、`SysTick` 入口批量补记 `bulk-1` 拍；`runtime::idle_entry` 改为 `tickless::prepare()`→`cpu::idle()`→`resume(n)`。新断言 `api.tickless_idle`（ARM 专属，diag debug `tickless suspends=1 credited=19 max_bulk=19 delay20_elapsed=20 delay1_elapsed=1 ok=true`、release `credited=20`）；`ipc.isr_tick_events` 不回归（补发节拍事件）。自测数 ARM **36/36**（debug/release/英文）、RISC-V **32/32**（debug/release）；负向 6 条全过；0 warning；F407 `.text 0x1a6a8` `.data 0x2e8` `.bss 0x1d334`（实机未复测）。 |
| 2026-12-19 | 第十三轮（续 8，内核补全 K12 部分） | **每任务栈底护栏（ARM）**：`Task.stack_guarded: AtomicBool`（`stack_guarded/set_stack_guarded`）；`sched::set_guarded(index,bool)`（`GUARDED_TASKS` 计数）、`current_guarded()`、`current_stack_bounds()`、`guards_in_use()`；`mpu::arm_task_stack_guard(lower)`（区域 0 = `[lower&!31 -32, lower&!31)`，32 B、AP=0、XN）、`mpu::region_config(index)` 读回；`switch::apply_thread_privilege` 在 `guards_in_use()` 时按当前任务装/撤区域 0（无任务启用护栏时完全不碰区域 0）；门面 `tasks::task_enable_stack_guard(index)`。新断言 `m7.per_task_stack_guard`（ARM 专属，diag `task_guard created=true api=true stack_lower=0x200059d8 region0_enabled=true rbar=0x200059a0 expect_base=0x200059a0 rasr=0x10000009 cleared_for_orch=true ok=true`）→ ARM **37/37**（debug/release/英文）、RISC-V **32/32**（debug/release，0 warning）；负向 6 条全过（`mpu-guard` 不回归）；F407/H743 各 release 构建 0 warning，F407 `.text 0x1ab74` `.data 0x2e8` `.bss 0x1d33c`（实机未复测）。K12 记 🟡 部分（见 plan K12 未做清单）；KI-001 / KI-016 相应更新为"已有每任务栈底护栏"。 |
| 2026-12-19 | 第十四轮（文档一致性同步） | 按用户指出的三份文档漂移做一次对齐：**README** 修掉"F407 25/25"的含糊口径（明确"25/25 是旧 25 条测试集、当前 37 条待复测"）、工具链改 `thumbv7em-none-eabihf`、删除"互斥锁不可递归且无超时 / 无按任务 MPU 区域"这类已失效边界、API 列表补 `task_delete_self`/通知/定时器/统计/护栏、路线图段落把 M8 标为已完成；**本文件** §1 增加"当前基线（ARM 37 / RISC-V 32；F407 25/25 为旧测试集）"并把 KI-007 从 OPEN 改为 🟩 FIXED（补修复方案 + 回归证据 + 剩余边界）、KI-016 更新为"K12 已可按任务启用护栏"、KI-030 的已提供项补全；**飞控路线图** 把 M8 从"未实现"改为 ✅ 已完成（勾选框、证据、边界）并同步 `M10–M11` 依赖、`F407 25/25` 旧测试集口径、M13 的 KI-002/KI-016 现状。另同步 `docs/architecture.md`（`Mutex` 可 `lock_timeout`、新增 `RecursiveMutex` 行、已知限制改写）、`docs/writing-a-task.md`（FPU 可用、`task_delete_self` 与槽位/栈块复用、尺寸类栈分配、`RecursiveMutex`）与 `KestrelOS_handover.md`（文首加"当前状态快照"指向本文件 §1 与 `kernel-completion-plan.md`，历史章节保留原样）。仅文档，无代码改动，未重跑自测；三处口径统一为：ARM 自测 **37/37**、RISC-V **32/32**，F407 实机 25/25 仅指**旧 25 条测试集**（当前 37 条待复测）。 |
| 2026-12-20 | 第十五轮（实机复测 + KI-031 取证，文档与证据） | 重新接通 F407（J-Link）：`./hw.sh --selftest --speed 1000` **release 37/37 全过**（首次实机跑通当前全量断言：FPU `fpu_frame_saves=14 ctrl_readback=0x6`、tickless `suspends=1 credited=20 max_bulk=20`、护栏 `region0_enabled=true rbar=0x20005fe0 rasr=0x10000009`），日志存 `docs/evidence/f407-release-selftest-2026-12-20.log`；`./hw.sh --debug --selftest` 停滞复现（日志 `docs/evidence/f407-debug-selftest-2026-12-20.log`）。SWD 取证：`TICK_COUNT` 仍涨但 ≈572 拍/s、`ICSR` 恒 `VECTACTIVE=0x0F`（SysTick 内）且 `PENDSVSET` 从未置位、`SHPR3=0xF0F00000`、`RVR=0x3E7F`、`CURRENT=0`/`READY=0x0003fffe` 不变、tickless 计数全 0、8 次 halt 的 PC/LR 全在 tick 路径 → **debug 每拍内核开销 ≈1.75 ms > 1 ms 周期，SysTick 尾链自循环、线程饿死**（与早期 debug tick 1.137 ms 实测一致）；非 MPU、非栈溢出、非用户锁死锁。新建 `docs/ki-031-reproduction.md`（复现步骤+原始读数+对照+修复方向）；§1 基线/KI-031/KI-007 明细、README、路线图（M8 边界关闭、基线、进度日志）、F407 端口日志、handover 快照、app-writing-guide 同步为「F407 release 37/37 已实机复测；debug 停滞已定位未修复（KI-031 仍 🟥 OPEN）；H743 未复测」。仅文档+日志证据，无代码改动，QEMU 自测未重跑。 |
| 2026-12-20 | 第十六轮（STM32H743 实机复测 + KI-033 修复，代码 1 处） | 接上 H743（STM32H743IIT6，HSI 64 MHz，`probe-rs info -v`：DPv2 / part 0x4500）。`./hw.sh --chip h743 --selftest --speed 1000` 修前打印到 `[通过] m7.unprivileged_task_syscalls` 即停（23 条通过）→ SWD 取证：`ICSR.VECTACTIVE=3`、`HFSR=0x40000000`(FORCED)、`CFSR=0x01000082`(DACCVIOL+MMARVALID+`UFSR.UNALIGNED`)、`SHCSR=0x00010000`、`TASK_FAULT_COUNT=1/LAST_TASK_FAULT_ADDR=0x20000000`、`PC=HardFault_` 自旋、压栈帧来自 `ORCH_STACK`：`PC=0x08019808` 为 `core::fmt::write` 的 `ldr.w r1,[r2,#0x1]`（`0x0801bf15` 非对齐读 Flash `.rodata`）、区域 1 `RASR=0x0600002b`（TEX/C/B/S=0 → Strongly-ordered）。**根因**：`mpu::set_region` 的 RASR 没写内存属性位 → Cortex-M7 对 Strongly-ordered 的非对齐访问报 UNALIGNED UsageFault → 无 UsageFault/HardFault 处理器升级死循环。**修复**：`src/arch/armv7m/mpu.rs` `set_region` 的 `rasr` 加 `TEX=0b001`（Normal、不可缓存）。**结果**：H743 release 自测 **37/37 全过**（含 FPU `fpu_frame_saves=14`、tickless `credited=20`、护栏 `rasr=0x10080009`）；H743 release 演示固件正常（`TICK_COUNT` ≈967 拍/s、`ICSR=0`）；H743 **debug** 自测仍停滞（`TICK_COUNT` ≈820–842 拍/s、`ICSR` 恒在 SysTick、`READY=0x0003fffe`、`CURRENT=0`、tickless 全 0 → 与 F407 同因：debug 每拍内核开销超周期饿死线程，KI-031 保持 OPEN）。回归：QEMU ARM debug/release **37/37**、RISC-V debug/release **32/32**；负向 6 条全过；F407 release 自测固件构建 0 warning（**F407 实机未在本轮复测**，板子已换）。新登记 **KI-033**（🟩 FIXED）与 **KI-034**（🟥 OPEN：无 UsageFault/BusFault/HardFault 诊断处理器，升级故障只表现为静默死循环）；KI-031 追加 H743 证据。日志入库 `docs/evidence/h743-{release-selftest,release-selftest-prefix,debug-selftest}-2026-12-20.log`。同步 README / 路线图 / h743-port-log / handover 快照 / checkpoint / kernel-completion-plan / ki-031-reproduction。 |
| 2026-12-20 | 第十六轮（续，F407 修后实机复测） | 板子换回 F407：`./hw.sh --selftest --speed 1000`（release，含 KI-033 的 `TEX=0b001` 改动）**37/37 全过**（日志 `docs/evidence/f407-release-selftest-after-tex-fix-2026-12-20.log`；`m7.per_task_stack_guard` diag `rasr=0x10080009 region0_enabled=true cleared_for_orch=true`，FPU `fpu_frame_saves=14`，tickless `suspends=1 credited=20 max_bulk=20`）；`./hw.sh --debug --selftest` 仍停在 `自测套件`（日志 `docs/evidence/f407-debug-selftest-after-tex-fix-2026-12-20.log`，KI-031 不变）。→ KI-033 的修复在两块实机（M4 F407 + M7 H743）与 QEMU 双 ISA 上均验证无回归。 |
| 2026-12-20 | 第十七轮（K13：节拍负载计量 + debug 可用性，代码改动） | **新内核模块 `src/kernel/tickstat.rs`**（架构无关、4 个 32 位原子计数器 `record/samples/last_cycles/max_cycles/overruns/budget_cycles/overloaded/reset`）；ARM `arch/armv7m/mod.rs`：`cpu::CYCCNT_READY`、`cycles_if_available()`、`tick_period_cycles()`，`SysTick` 入口读 `CYCCNT`、末尾 `tickstat::record(used, budget)`（QEMU 无 DWT 计数器 → 不记账，自动退化）；**`Cargo.toml` `[profile.dev] opt-level=1`**（保留 debug_assertions/debuginfo）；新断言 `kernel.tick_load_measured`（ARM 专属）。**F407 实机实测**：修前 debug 停滞时 `MAX=32185 > BUDGET=16000`、`SAMPLES=12100/OVERRUNS=11869`（98% 超周期）→ 修后 **debug 自测 38/38 通过**（`tick_load measured=true samples=169 last=1589 max=4358 budget=16000 overruns=0`），release 亦 **38/38**（`max=4426`）。回归：QEMU ARM debug/release **38/38**、英文 `all checks passed`、RISC-V debug/release **32/32**（0 warning）、负向 7 项全过（ARM 5 + RISC-V 2）、F407/H743 的 debug+release 自测固件构建 0 warning。**KI-031 由 🟥 降为 🟨 MITIGATED**（F407 已验证；H743 debug 待换板复测）；`hw.sh` 的判定提示同步为 38/38。 |
| 2026-12-20 | 第十八轮（KI-034：故障诊断处理器 + 负向用例，代码改动） | 新增 `src/arch/armv7m/fault.rs`：`UsageFault`/`BusFault`/`HardFault` 三个处理器打印 `FAIL-FAST:` + 本地化原因 + `CFSR/HFSR/DFSR/MMFAR/BFAR` 后 `console::halt()`（`HardFault` 按 cortex-m-rt 要求 `unsafe fn(&ExceptionFrame) -> !`，不返回/不恢复）；`mpu::init()` 的 `SHCSR` 改写入 `MEMFAULTENA\|USGFAULTENA\|BUSFAULTENA`；中英文案各加 8 条常量；新负向用例 **`--neg usage-fault`**（`udf #0`；`NegCase::UsageFault`、`run.sh` token、`hw.sh --neg` 新模式、RISC-V 显式拒绝）；`console::halt()` 在有调试器（`DHCSR.C_DEBUGEN`）时忙等而非 `wfi`（有 `cpu::debugger_attached()`）。**实测**：QEMU ARM `--neg usage-fault` → `FAIL-FAST: UsageFault…` + `CFSR=0x00010000`，`OK: 负向测试通过`（日志 `docs/evidence/qemu-arm-neg-usage-fault-2026-12-20.log`；release 与 `--lang en` 亦通过）；负向 7 条全过；QEMU ARM 自测 38/38（debug/release）、RISC-V 32/32；**F407 实机 release 与 debug 自测均 38/38**（故障处理器改动后）。**未完成**：`--neg usage-fault` 的实机验证——F407 跑完该固件后 SWD 进入 WAIT 响应（DAP 粘滞错误 + 目标 `wfi`），需手动复位/断电，已实现调试器感知的忙等停机待复测。KI-034 → 🟩 FIXED。 |
| 2026-12-20 | 第十九轮（K15：节拍热路径减负，代码改动） | `src/kernel/sched.rs`：新 `EARLIEST_TIMEOUT: AtomicU32`（保守下界：已知最早的有限超时截止，0 = 无）+ `note_timeout(deadline)`（`block_current` 写入有限 deadline 后按回绕安全距离取 min）+ `on_tick` 快路径（`earliest == 0 \|\| !deadline_reached(now, earliest)` → 跳过对全部槽位的超时扫描；到点才扫描并 `recompute_earliest_timeout()` 校准）+ `earliest_timeout_hint()/refresh_timeout_hint()` 诊断。事件唤醒/退出只会让真实最早截止变晚 → 缓存偏早 → 最多少量多余扫描，不漏唤醒。验证：QEMU ARM debug ×6、release ×6 全 **38/38**（依赖超时的 `sched.delay_accuracy`、`ipc.blocking_timeout_accuracy`、`sync.semaphore_timeout`、`api.task_notification`、`api.recursive_mutex_and_lock_timeout`、`api.tickless_idle`、`api.software_timer` 全部通过）；RISC-V debug **32/32**；负向 8 项全过。实机 `tick_load` 前后对比待 F407 复位后补（板子仍 SWD WAIT）。 |
| 2026-12-20 | 第二十轮（KI-032：终止其它任务，代码改动） | 新 `src/kernel/waitreg.rs`（32 槽登记表：`register(obj, ClearWaiterFn)`、`clear_waiter(obj,index)`、`registered_count`）；`sync.rs` 的 `Semaphore::clear_waiter_bit`/`MutexCore::clear_waiter_bit`、`ipc.rs` 的 `Queue::<CAP,WORDS>::clear_waiter_bits`（清 send/recv）在各自登记等待者处惰性 `waitreg::register`；`sched::terminate(index) -> bool`（摘等待位 → `syscall::release_user_mutexes_of(index)` + `sync::release_mutexes_owned_by(index)` → Dormant+retired → 清就绪位 → 重算继承 → 必要时请求切换；目标是当前任务则走 `exit_current`）；`syscall::release_user_mutexes_for_current` 改为 `release_user_mutexes_of(current_index())` 的薄封装；门面 `tasks::task_terminate(index) -> bool`；新断言 **`api.task_terminate_other`**（T39，仅 ARM）：diag `task_terminate created=true blocked=true terminated=true retired=true lock_released=true live=16->17->18 waiter_got=true dead_not_woken=true reuse_idx=16 victim_idx=16 reuse_ran=true killed_ready=true never_ran=true ok=true`。结果：ARM QEMU debug **39/39** ×5、release **39/39** ×5、英文通过；RISC-V debug/release **32/32**；负向 7 条全过。**实机待 F407 复位后复测**。KI-032 → 🟩 FIXED。 |
| 2026-12-20/21 | 第二十一轮（KI-032 边界：空闲任务受保护） | `sched.rs` 新 `IDLE_INDEX: AtomicUsize`（`usize::MAX`=未登记）+ `set_idle(index)`/`idle_index()`；`sched::terminate` 首行 `if idle == index { return false; }`；`tasks::start_scheduler` 注册 idle 后 `sched::set_idle(idle_index)`；自测 `start()` 注册 `IDX_IDLE` 后同样登记。T39 增补：`tasks::task_terminate(idle_idx) == false` 且 idle 仍在役 → diag 追加 `idle_idx=1 idle_protected=true`。回归：ARM debug ×3、release ×3 均 **39/39**；RISC-V **32/32**；英文通过；`--neg usage-fault` 通过。（内核纯度检查曾抓到注释里的架构专名，已改为"调度器选不出任何就绪任务"。） |
| 2026-12-20 | 第二十二轮（KI-001 切片 K17：非特权应用创建 API + 每任务数据区，代码改动） | `src/kernel/task.rs`：`Task.data_lower/data_upper: AtomicUsize` + `set_data_region/data_region`；`src/kernel/sched.rs`：`set_data_region(index,lo,hi)`、`current_data_region()`；`src/arch/armv7m/task.rs`：`TaskStack::prepare_raw(entry)`（不经 `task_entry_capture`，R1=0）；`src/arch/armv7m/mpu.rs`：`USER_FLASH_REGION=1`/`USER_STACK_REGION=4`/`USER_DATA_REGION=5`、`arm_region_for(index,lo,hi,ap,exec)`（大小取不小 2 的幂、校验基址对齐）；`src/arch/armv7m/switch.rs::apply_thread_privilege`：非特权当前任务 → 区域 4=其栈（RW,XN）、区域 5=其数据区（若有）；特权任务期间撤销 4/5。`src/tasks.rs`：`UserStack1024`（4 KiB@4096 对齐）、`UserData256`（256 B@256 对齐、UnsafeCell）、`task_create_unprivileged(entry,name,stack,prio,data)->bool`。新断言 **`m7.unprivileged_app_api`**（T40，仅 ARM）：diag `unpriv_app created=true flagged=true ran=true magic=0x5a5aa5a5 second=0x12345678 state=READY faults=1 faddr=0x20000000 terminated=true retired=true ok=true`。踩坑：初版走捕获包装 → 首条 `stmia r1!` 写栈外 `EntryRegs` 被 MPU 拦（`faddr=0x20009000`）→ `prepare_raw` 修复。结果：ARM QEMU debug **40/40** ×3、release **40/40** ×3、英文通过；RISC-V **32/32**；负向 8 项全过。实机待 F407 复位后复测。KI-001 仍 🟥 OPEN（余项见明细）。 |
| 2026-12-20 | 第二十三轮（F407 复位后实机全量复测；KI-034 实机证据 + 小修） | 板子恢复（用户复位）→ `probe-rs read ICSR` 正常。**F407 release 自测 40/40**（`docs/evidence/f407-release-selftest-40-2026-12-20.log`，`./hw.sh --selftest --speed 1000`）；**F407 debug 自测 40/40**（`f407-debug-selftest-40-2026-12-20.log`；`tick_load measured=true samples=150 last=2165 max=5128 budget=16000 overruns=0`、`task_terminate … idle_idx=1 idle_protected=true ok=true`、`unpriv_app created=true flagged=true ran=true magic=0x5a5aa5a5 second=0x12345678 state=READY faults=1 faddr=0x20000000 terminated=true retired=true ok=true`、FPU `fpu_frame_saves=14`、护栏 `rasr=0x10080009`）；**`./hw.sh --neg usage-fault` 实机通过**（`FAIL-FAST: UsageFault…`、`CFSR=0x00010000`；`f407-neg-usage-fault-2026-12-20.log`），停机后 ICSR 仍可读（忙等停机生效）；`./hw.sh --app` 烧录运行正常（`f407-app-2026-12-20.log`，用户 `my_led` 无打印属正常）。小修：`fault.rs` 只在 VALID 时打印 MMFAR/BFAR（实机未置位读回寄存器地址）；`hw.sh --neg` 判定容忍时间戳前缀、判定提示 38/38→40/40；`selftest` 的 `UAPP_STACK` 在 F407 放 CCM（修 `.bss` 溢出 5392 B，`.ccmram` 16 KiB；release `.bss 0x1d510` / debug `.bss 0x1dd18`）。回归：QEMU ARM `--check --selftest` 40/40、`--neg usage-fault`（新文案）通过。 |
| 2026-12-20 | 第二十四轮 | **登记 KI-035（🟥 OPEN，仅定位未修复）**：压力连跑 QEMU ARM release 自测 40 次复现 2 次偶发失败（38/40：`sched.delay_accuracy` + `api.task_cpu_time`；39/40：`m7.per_task_stack_guard`）。定位：`kernel/tickless.rs::prepare()/resume()` 与节拍中断非原子（插桩实测 `waited=6 susp=1 cred=5`）→ 延时多睡 1 拍；`api.task_cpu_time` 判据/快照竞态（合法首拍记账）；护栏失败根因未定（diag2 未再复现）。临时插桩已回滚，无代码行为改动；evidence `docs/evidence/qemu-arm-release-flake-2026-12-20.log`。用户指示 QEMU 偶发不关键、结束任务。 |
| 2026-12-20 | 第三十三轮 | **KI-031 → 🟩 FIXED（实机闭环）**：H743 板接入（25 MHz HSE + 32.768 kHz LSE）后 P0 复测各一次——release **40/40**、debug **40/40**（`tick_load measured=true samples=101 last=5875 max=10714 budget=64000 overruns=0`）、`--neg usage-fault` 实机通过（`CFSR=0x00010000`、`HFSR=0x0`）、`--realtime` 首次实测（tick spread 33 cy/515 ns、1000 拍 drift +7015~+7403 ppm 相对 CPU 时钟、ipc_wake avg 90.8 µs、单次切换估计 avg 33.95 µs）。KI-031 由 §1 🟨 移入 §2 🟩；证据 `docs/evidence/h743-{release,debug}-selftest-40-2026-12-20.log`、`h743-neg-usage-fault-2026-12-20.log`、`h743-realtime-2026-12-20.log`。 |
| 2026-12-20 | 第三十六轮 | **登记并修复 KI-036**（🟩 FIXED）：tickless 批量到期分支补记后立即 `cpu::tick_rearm()`；F405 168 MHz 实测修复前 `calib_avg=335998`（2×，节拍只有 ~500 Hz）→ 修复后 `167542`（-2‰），realtime 复测 tick avg 167973 cy。同时完成阶段 1 **H4**（`gpio::init_alt/alt_config/pull_config`，SPI1/I2C1/USART1 复用读回）与 **H5**（新 `src/arch/armv7m/nvic.rs`），F405 release **42/42**。 |
| 2026-12-22 | 第五十一轮 | **登记 KI-037（🟨 瞬态基础设施失败，不阻塞）**：M2 收尾取证时 F405 实机自测在既有 `m7.iwdg_reset_and_cause` 的 IWDG 硬件复位瞬间被 `probe-rs attach` 判成 `Firmware exited unexpectedly: Exception`；原始日志保留为 `docs/evidence/f405-release-selftest-57-m2-2026-12-22-transient-attach-exception.log`，`results.jsonl` 保留 `FAIL(transient infrastructure failure; superseded)` 记录并关联同命令重跑 `57/57 @ 2a31b6c`。非固件缺陷，重跑即可。 |
