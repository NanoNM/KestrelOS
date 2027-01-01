# OSAL 设计文档（KestrelOS Middleware 契约层）

> **文档定位**：本文是 `guide.md` §4.3 末句"OSAL 的详细接口规范见 OSAL 设计文档"所指的那份
> 规范，是 OSAL 的**权威接口契约**。`middleware/OSAL/src/` 的代码是本文的实现形态；
> 二者冲突时以本文为准，并把代码改回来。
>
> **适用范围**：阶段 **O1（OSAL Core）**。阶段 O2（KestrelOS Adapter）尚未实现——
> 本文 §7 是它必须遵守的映射规范，不是"已完成"的说明。
>
> **状态口径**：沿用 `PROJECT_INDEX.md` §7 的分级（IMPLEMENTED / COMPILE PASS /
> QEMU PASS / HW PASS / NOT VERIFIED）。本文所有状态都按此标注。

---

## 0. 当前状态（先说清楚，避免误读）

| 项 | 状态 | 证据 |
| --- | --- | --- |
| OSAL 契约（类型 + 8 个能力 trait + 聚合 `Osal`） | **IMPLEMENTED** | `middleware/OSAL/src/*.rs` |
| 契约自洽性：值类型语义 + 能力声明诚实性审计 | 宿主机测试 **29 项通过**（`cargo test --manifest-path middleware/OSAL/Cargo.toml --target x86_64-pc-windows-gnu`；20 单元 + 9 集成）——**不是** `PROJECT_INDEX.md` §7 的 QEMU/实机级别 | `middleware/OSAL/tests/contract.rs`、`middleware/OSAL/evidence/o1-verification-20270102.log` |
| 契约 crate 交叉编译 | **COMPILE PASS** | 同上证据日志（第 2、3 项，`exit_code=0`） |
| KestrelOS 根 crate 在加入 `kestrel-osal` 依赖后仍可构建 | **COMPILE PASS** | 同上证据日志（第 4、5 项，`exit_code=0`） |
| KestrelOS Adapter（O2） | **NOT IMPLEMENTED** | — |
| Middleware 模块（M1–M5） | **NOT IMPLEMENTED** | `middleware/guide.md` §6 |
| QEMU / 实机证据 | **NOT VERIFIED** | 本阶段不涉及运行期行为 |

> 说明：上面的"宿主机测试"用的是 `tests/contract.rs` 里的**测试适配器**（`MockOs`）。
> 它只证明"契约能被实现、且自身自洽"，**不是** OS 实现，也不能当作 OS 级验收证据。
>
> **状态口径**：本表是 O1 交付时的证据快照；**当前状态与测试统计的权威记录在 `STATUS.md`**
> （§2 测试基线、§3 编译验收、§11 Middleware 进度）。两者不一致时以 `STATUS.md` 为准，
> 并回来修正本表。

---

## 1. 目标与非目标

### 1.1 目标（来自 `guide.md` §4.1）

统一封装八项能力：Task、Sync、Time、IPC、Critical、Atomic、Memory、Diagnostics，
使得同一份 Middleware Core 只需换一个 Adapter 就能跑在另一个 OS 上，
且 KestrelOS 也能接入别的 Middleware（双向可替换，`guide.md` §3.1）。

### 1.2 非目标（本阶段明确不做）

| 不做 | 归属 | 理由 |
| --- | --- | --- |
| Topic/发布订阅/消息覆盖策略 | Middleware M1 Message Bus | 指南 §5 明确要求 Topic 与分发属于 Middleware |
| 设备注册/驱动实例管理 | Middleware M2 Device Manager | 且不替代 HAL |
| 工作队列/执行时间统计 | Middleware M3 Work Queue | — |
| 参数定义/校验/持久化 | Middleware M4 Parameter System | — |
| 健康监控阈值/告警判断/周期监控 | Middleware M5 | OSAL 只提供"事实"（任务状态、统计），不提供"判断" |
| 软件定时器对象（周期回调） | 待定，见 §10 Q3 | 内核定时器的回调上下文/重入语义跨 OS 不统一；M5 可用 Task+Time 组合 |
| 任务通知（notify）/邮箱（mailbox） | 不进入契约 | 是 KestrelOS 内核专有能力，跨 OS 语义不统一；需要时由 Middleware 用 Semaphore/Event 组合表达 |
| 调度策略（抢占/时间片/同优先级轮转） | OS | OSAL 只约束"优先级数值越大越高" |
| 优先级自动映射算法 | Adapter | 各 OS 级数不同，算法是移植决策 |
| 硬件/寄存器/外设相关任何概念 | HAL/Platform | 指南 §8.9 |

---

## 2. 定位与不变量

```text
Application
     ↓
Middleware API / Core        ← 只认识 kestrel_osal（本文契约）
     ↓
OSAL（middleware/OSAL）      ← 契约边界：零依赖、no_std、无动态内存
     ↓
OS Adapter                   ← KestrelOS Adapter（src/osal/）/ FreeRTOS / Zephyr
     ↓
Kernel 公共接口（src/tasks.rs、src/kernel/*） + Hardware
```

五条不变量（违反即视为设计变更，必须回到本文评审）：

1. **零依赖**：`middleware/OSAL/Cargo.toml` 的 `[dependencies]` 恒为空。
   引入任何依赖都会把某个 OS/生态绑进契约层。
2. **无泄露**：句柄、错误、时间、统计都是 OSAL 自有类型。内核对象指针、内核下标、
   内核错误码、架构概念一律不得进入公共接口。
3. **无堆可用**：全部能力都能在没有动态内存的前提下工作；需要内存的接口是可选能力
   （`Capabilities::MEMORY`），且**默认不支持**（KestrelOS 当前就是不支持）。
4. **能力诚实**：声明支持 ⇒ 可用；声明不支持 ⇒ 返回 `NotSupported`。
   由 `conformance::audit` 机械对账（§6.3）。
5. **语义统一**：错误用 `OsalError`、超时用 `Timeout`（时长而非 tick 数）、
   时间用 `Instant`（微秒），不使用任何 OS 专有单位或类型。

依赖方向（`guide.md` §3.2 的落地形态）：

```text
Middleware Core ──▶ OSAL ◀── OS Adapter ──▶ Kernel 公共接口
```

- Kernel **不**依赖 OSAL，也不需要知道 OSAL 存在（`src/kernel/` 未引用本 crate；
  根 crate 的 `[dependencies]` 只服务 Adapter，见 §7.1）。
- OSAL 不依赖 Middleware，也不依赖 Kernel。
- 依赖图里"Kernel → OSAL"和"OSAL → Kernel"两条边都不存在。

---

## 3. 契约形态

### 3.1 一个聚合 trait + 若干能力 trait

```rust
pub trait Osal:
    CapabilityOps + TaskOps + TimeOps + SyncOps + IpcOps
    + CriticalOps + MemoryOps + DiagnosticsOps {}
```

Middleware 的签名只写 `fn f<O: Osal>(osal: &O)`，一个 bound 就涵盖全部能力；
适配器不需要手写 `impl Osal`（blanket impl 自动成立）。

**为什么能力可选性用 `Capabilities` 表达，而不是拆成"实现哪几个 trait 就支持哪几个"？**
因为那会让 Middleware 的类型签名随能力组合爆炸（`O: TimeOps + SyncOps + IpcOps + …`，
15 种组合），而移植时同一个 Adapter 往往只有部分能力强弱不同。声明式能力 + 运行期分支
是范式极少、且与"双向可替换"直接对应的方案：同一份 Middleware 代码在两种 OS 上都编译，
差别只在 `capabilities()` 的返回值。

代价：适配器必须**实现全部** trait，不支持的部分写一行 `Err(OsalError::NotSupported)`。
本阶段实测 MockOs 约 600 行（含测试语义）；这个代价值得。

### 3.2 方法命名与单位

- 方法名统一 `<对象>_<动作>`：`mutex_lock`、`semaphore_take`、`queue_send`、`task_create`。
- 时间类参数一律 `Duration`（`Timeout::Finite(Duration)`、`TimeOps::delay(Duration)`），
  适配器负责向下换算（换算取整方向见 §4.2）。
- 返回"成功拿到数据"的操作返回数据本身（`queue_receive -> Result<usize, _>` 是字节数），
  返回"成功"的操作为 `Result<(), OsalError>`。

### 3.3 分发方式（含一处刻意的让步）

| trait | 可 `&dyn`？（对象安全） | 原因 |
| --- | --- | --- |
| `CapabilityOps` | ✓ | 只有 `&self -> Capabilities` |
| `TimeOps` | ✓ | 方法无泛型 |
| `SyncOps` | ✓ | 方法无泛型 |
| `IpcOps` | ✓ | 方法无泛型 |
| `MemoryOps` | ✓ | 方法无泛型 |
| `DiagnosticsOps` | ✓ | 方法无泛型 |
| `TaskOps` | ✗ | `task_exit(&self) -> !`（"不返回"要是编译期事实） |
| `CriticalOps` | ✗ | `critical<R, F: FnOnce() -> R>(&self, f: F) -> R`（见下） |
| `Osal` | ✗ | 继承上面两个 ✗ |

`CriticalOps` 为什么必须是闭包形式（这是设计里最关键的一个让步，理由必须写清）：
KestrelOS 的临界区不是"关中断/开中断"两个动作，而是 `kernel::port::critical(f)`——
它同时做**嵌套深度计数**和**最外层退出时提交延迟的上下文切换**（`src/kernel/port.rs`）。
若 OSAL 定义成 `enter_critical()/exit_critical()` 两个调用，适配器只能绕过内核直接用
架构级关中断，那就会破坏"延迟切换必须由最外层临界区提交"这条不变式（表现为极难复现的
丢切换/优先级反转问题）。闭包形式与内核接口 1:1，适配器一行即可映射、语义零损耗。

因此 OSAL 的立场是：**静态分发优先**（嵌入式常态，零虚表、零额外 RAM）；
允许 `&dyn` 的六个 trait 足够给 Middleware 做多态工具（日志 sink、统计收集器、
可换的时间源）；任务与临界区必须走泛型。`tests/contract.rs::optional_traits_are_object_safe`
把这条承诺钉成回归测试。

---

## 4. 公共语义

### 4.1 错误：`OsalError`

| 变体 | 精确含义 | 可重试 |
| --- | --- | --- |
| `InvalidParameter` | 尺寸 0、超上限、对齐非 2 的幂、`max < initial` | ✗ |
| `InvalidHandle` | 槽位越界/已释放/代号不匹配/`ObjectHandle::INVALID` | ✗ |
| `ResourceExhausted` | OS 支持该能力但固定池已满 | ✓ |
| `Timeout` | 阻塞操作在超时内未完成，**操作没有发生** | ✓ |
| `WouldBlock` | 非阻塞操作当前无法完成（满/空/条件未满足/锁被占） | ✓ |
| `Closed` | 对象已关闭：等待者被唤醒，后续操作继续失败 | ✗ |
| `NotSupported` | 本 OS/适配器不支持该能力，必须与 `Capabilities` 一致 | ✗ |
| `WrongContext` | 当前上下文不允许该调用（ISR 里做阻塞等待等） | ✗ |
| `PermissionDenied` | 非持有者解锁、非特权调用 | ✗ |
| `Deadlock` | 必然自锁（重复加非递归锁、等待自己） | ✗ |
| `Internal` | 适配器内部不变式被破坏（缺陷信号，不是正常控制流） | ✗ |

规则：

1. **失败 ⇒ 操作没有发生**：超时不写消息、加锁失败不持锁、取信号量失败不减一。
2. 适配器**不得**新增"仅本 OS 有意义"的变体；底层错误必须归一化到上表。
3. 编程错误（`NotSupported`/`WrongContext`/`InvalidParameter`/`InvalidHandle`）**永不重试**；
   `OsalError::is_retryable()` 给出这一判断，Middleware 的重试循环只对 `true` 重试。
4. `NotSupported` 与 `Capabilities` 必须一致 —— §6.3 机械对账。

### 4.2 超时：`Timeout`

```rust
pub enum Timeout { NoWait, Finite(Duration), Forever }
```

- `Finite(Duration::ZERO)` **等价于** `NoWait`；适配器必须先 `normalized()`。
- `Finite` 表示一次操作的等待预算，不是严格的墙钟返回上限；事件先到时允许提前成功。
- Tick 换算**向上取整，正时长至少 1 拍**（`Timeout::to_ticks(hz)`），因此 Tick 驱动的阻塞区间
  可能比预算多不到一个 Tick，另外还可能叠加调度延迟；高分辨率适配器可以提供更紧的边界。
- 适配器必须以单调时钟建立一次绝对截止时间；被唤醒后若条件仍不满足，只能按剩余预算继续等待，
  **不得每次重试都重新等待完整的 Finite 时长**。
- `ticks_per_second == 0` 对有限正时长返回 `InvalidParameter`，不得伪装成超长等待；
  `NoWait` 与 `Forever` 不依赖 Tick 频率。

### 4.3 优先级：`Priority`

`u8`，**数值越大越高**（与 KestrelOS 内核 `0..=255` 完全一致，与 FreeRTOS/Zephyr 习惯一致）。
低优先级级数的 OS 由适配器映射，越界必须 `InvalidParameter`，**不得静默接受**。
不提供 `Default`（默认优先级是策略不是契约），不提供 OS 专属常量。

### 4.4 时间：`Instant` 与 `TimeOps`

- `Instant` = `u64` 微秒，原点由适配器定义（一般为启动）；单调不减；`u64` 微秒 ≈ 584 世纪，
  不考虑回绕。
- `resolution()` 是**名义分辨率**不是精度保证（抖动由 OS 的节拍/tickless 行为决定）。
- `delay_until(deadline)` 用于周期任务消除累积漂移：每周期加固定 `period` 到目标时刻，
  而不是每次都 `delay(period)`。
- Middleware **不得**用 `Duration` 累加估计时间：tickless idle、节拍补偿、休眠都会让它漂移。

### 4.5 上下文规则

见 `src/lib.rs` 顶部的完整矩阵（该矩阵是规范的一部分，改代码时同步）。
要点：**阻塞类 API 在 ISR 中必须返回 `WrongContext`**，而不是默默阻塞住中断。
`in_isr()` 本身的可靠性由 `Capabilities::ISR_CONTEXT_DETECT` 声明（§7.2）。

### 4.6 临界区规则

1. 短且有界：只改几个原子量或定长内存；
2. 内部**不得**调用阻塞类 OSAL 接口（关着中断等事件 = 把自己等死）；
3. 内部不得日志输出（会拉高最坏中断延迟）；
4. 退出最外层临界区后 OS **可能立即发生任务切换**（KestrelOS 在此提交延迟切换），
   临界区之后的代码不得假设"还是同一时间点"。

---

## 5. 对象模型与句柄

### 5.1 句柄

```rust
pub struct ObjectHandle { index: u32, generation: u32 }   // 不透明
```

- `index`：适配器内部槽位号，**不承诺**与内核下标/地址同义；
- `generation`：槽位代号，**释放时自增**，用于识别陈旧句柄 → `InvalidHandle`；
- 强类型包装（`TaskHandle`/`MutexHandle`/`SemaphoreHandle`/`EventHandle`/`QueueHandle`）
  防止把锁句柄传给队列接口（编译期拦下）；
- `ObjectHandle::INVALID` 是哨兵，任何接口收到它必须返回 `InvalidHandle`。

`HandleTable<N>` 是 OSAL 提供的**参考实现**（可选，适配器可自建等效表）：
固定容量、无堆、`const fn new()` 可直接写 `static`、全原子操作（任务/ISR 都可调用）。
实现细节里有一条容易写错的时序，已固化并有回归测试：**释放时先自增 generation（槽位
仍标记占用），再清占用位**；反过来会让并发 `acquire` 抢到槽位却读到旧代号，
拿到一个"立刻失效"的句柄。

### 5.2 容量与生命周期

- 对象由**适配器创建**（`mutex_create`/`queue_create`/`task_create`…），Middleware 只能
  转交自己收到的句柄，不得伪造。
- 容量是适配器的静态资源规划：池满 ⇒ `ResourceExhausted`（可重试），
  当前用量与容量通过 `DiagnosticsOps::system_stats()` 暴露。
- 生命周期操作（创建/删除/关闭）**只在任务上下文**做（ISR 里创建任务属未定义）。
- 销毁对象时，适配器必须先把等待者唤醒为 `Closed`（对齐 KestrelOS `Queue::close` 语义）。

### 5.3 IPC 消息模型

**定长槽 + 变长载荷**：创建时声明 `slot_bytes`（单条载荷上限），发送要求
`msg.len() <= slot_bytes`，接收返回实际字节数并要求 `out.len() >= slot_bytes`
（不能悄悄截断）。适配器负责长度记账。
队列满时 `send` **不覆盖**旧消息（要么阻塞，要么 `WouldBlock`）；
覆盖/丢弃策略属于 Middleware M1。

---

## 6. 能力声明与一致性审计

### 6.1 能力矩阵

"前置能力"列由代码里的唯一来源 `Capabilities::DEPENDENCIES` 定义，声明了某能力就必须同时
声明它的前置能力（见 §6.2 不变式 5）。

| 标志 | 含义 | 必需 | 前置能力 |
| --- | --- | --- | --- |
| `TASK` | `task_create` | **必需** | — |
| `TIME_MONOTONIC` | `now()` 单调 | **必需** | — |
| `TIME_DELAY` | `delay`/`delay_until` | **必需** | — |
| `CRITICAL` | `critical`/`in_isr` 可用 | **必需** | — |
| `DIAG_LOG` | `log` 有输出通道 | **必需** | — |
| `TASK_EXTERNAL_DELETE` | 删除别的任务 | 可选 | `TASK` |
| `TASK_PRIORITY_SET` | 运行期改优先级 | 可选 | `TASK` |
| `MUTEX` / `SEMAPHORE` / `EVENT` | 三类同步原语 | 可选 | — |
| `MUTEX_PRIORITY_INHERITANCE` | 互斥锁带优先级继承（Middleware 不得依赖它保时序） | 可选 | `MUTEX` |
| `IPC` | 队列（含阻塞收发） | 可选 | — |
| `IPC_FROM_ISR` | 队列可在 ISR 非阻塞收发 | 可选 | `IPC` |
| `IPC_CLOSE` | 队列支持关闭语义（唤醒等待者，句柄仍有效） | 可选 | `IPC` |
| `IPC_DELETE` | 队列支持删除语义（回收对象，句柄失效） | 可选 | `IPC` |
| `MEMORY` | 动态分配 | 可选（**当前所有目标均不支持**） | — |
| `DIAG_TASKS` | 任务枚举/单任务快照 | 可选 | — |
| `DIAG_INTERNAL_TASKS` | 能解析 OS 内部任务（空闲/守护）——`DIAG_TASKS` 的**加强能力** | 可选 | `DIAG_TASKS` |
| `ATOMIC_U64` | 目标支持真 64 位原子（**平台属性**，非实现选择） | 可选 | — |
| `ISR_CONTEXT_DETECT` | `in_isr()` 判别可信 | 可选 | — |

`IPC_CLOSE` 与 `IPC_DELETE` **互不蕴含**：关闭只是让队列不再传递消息（句柄仍可查状态），
删除是回收对象（句柄失效）。静态分配队列的 OS（KestrelOS）只能关闭、不能删除。

`IPC_FROM_ISR` **不强制依赖** `ISR_CONTEXT_DETECT`：前者是"队列存在 ISR 安全的非阻塞路径"，
后者是"能判别当前上下文"，两件事相互独立（KestrelOS RISC-V 端口没有判别钩子，但内核确有
ISR 安全的 `try_send`）。二者只建议一致，不是硬约束。

"必需"的判定依据：任一 Middleware 模块都至少需要任务、时间、延时、临界区与日志；
缺一项，OSAL 就给不出"可预测的最小可用集合"。缺失属于适配器缺陷（审计会报失败），
不是"移植差异"。

### 6.2 不变式

1. 声明支持 ⇒ 可用（失败只能是参数/资源/超时类原因）；
2. 未声明 ⇒ 必须 `NotSupported`（`tasks()` 例外：返回 0 条）；
3. 声明在运行期恒定，不随上下文变化；
4. `ATOMIC_U64` 是平台事实，必须如实上报（32 位 MCU 的 `AtomicU64` 可能不是真原子）；
5. **依赖闭合**：声明 `cap` 必须声明 `Capabilities::DEPENDENCIES` 中对应的前置能力
   （`IPC_CLOSE`/`IPC_FROM_ISR`/`IPC_DELETE` → `IPC`；`MUTEX_PRIORITY_INHERITANCE` → `MUTEX`；
   `DIAG_INTERNAL_TASKS` → `DIAG_TASKS`；`TASK_PRIORITY_SET`/`TASK_EXTERNAL_DELETE` → `TASK`）。
   违规集合由 `Capabilities::dependency_violations()` 给出，并由 `conformance::audit` 检查。

### 6.3 机械审计：`conformance::audit`

`audit(&adapter) -> Report` 做**不改变对象数量、不阻塞**的探针检查：
必需能力齐全；**能力依赖闭合**（`dependency_violations().is_empty()`）；
`in_isr()==false`（须在任务上下文调用）；时钟两次采样不倒退；`resolution()` 非零；
`MEMORY` 双向对账（声明了就必须真能分配并归还，未声明必须 `NotSupported`）；
`IPC`/`MUTEX`/`SEMAPHORE`/`EVENT`/`TASK` 未声明时创建必须 `NotSupported`；
`TASK_EXTERNAL_DELETE` 未声明时删除必须拒绝；`DIAG_TASKS` 未声明时 `tasks()` 必须返回 0；
`capabilities()` 两次调用一致。

`Report` 固定大小（无堆），最多记住 8 条失败原因 + 计数。

**副作用口径**：审计不改变对象数量、不阻塞、不改任务状态；唯一的资源动作是 `MEMORY`
对账时的一次**成对** `alloc`+`free`（净占用为零），它可能推进适配器的内存统计计数器
（`used_bytes`/`peak_bytes`/`alloc_failures`），不要把这些计数器当作"只有业务代码会改"的量。

**它不检查什么**（诚实标注）：已声明能力的**功能正确性**（阻塞/唤醒/超时/优先级继承）
需要真实任务并发，属 O2 的集成测试与实机自测，不是一次快照审计能覆盖的。
结构性不可审计的能力：`IPC_FROM_ISR`、`MUTEX_PRIORITY_INHERITANCE`（需 ISR/并发上下文）、
`ATOMIC_U64`、`ISR_CONTEXT_DETECT`（平台属性）——对这些能力审计只能保证"依赖闭合"，
不能保证"行为属实"。
`tests/contract.rs` 已证明这个审计**能抓出撒谎的适配器**（负向测试 `audit_catches_capability_lie`），
以及**能抓出依赖不闭合的声明**（`audit_reports_capability_dependency_violations`）。

---

## 7. KestrelOS Adapter 映射规范（阶段 O2 的输入）

本节是**设计**，不是实现现状。所有引用的内核符号均已核对当前源码。

### 7.1 适配器落点与依赖方向

- 落点：`src/osal/`（KestrelOS 一侧），由根 crate 的 `kestrel-osal` 依赖 + 一个 `osal`
  feature 控制（`[dependencies] kestrel-osal = { path = "middleware/OSAL" }` 已加入根
  `Cargo.toml`）。
- 依赖方向：`src/osal/` → `kestrel_osal`（契约） + `crate::tasks`/`crate::kernel`（内核公共接口）。
  **`src/kernel/` 不得引用 `kestrel_osal`**，也不得引用 `crate::osal`——
  `src/lib.rs` 的分层编译约束与 `./run.sh --check` 的纯度检查必须继续覆盖这一点
  （加 O2 时要同步扩展 `--check` 的检查范围，见 §9.2）。
- Middleware Core 不放在 `src/`：它是"OS 之上的组件"，入口由应用组合，不进入内核。

### 7.2 上下文判别（含一处如实上报的缺口）

- `kernel::port::in_isr()` 依赖端口注册的判别钩子：**ARMv7-M 端口已注册**（可信），
  **RISC-V 端口当前未注册** → `in_isr()` 恒返回 `false`。
- 因此 `ISR_CONTEXT_DETECT` 在 STM32 / QEMU ARM 构建声明为**支持**，
  在 RISC-V 构建**不声明**，且该构建下 `in_isr()` 保持恒 `false`。
- 这也意味着 KestrelOS 在 RISC-V 上**无法**把"ISR 里调阻塞 API"识别成 `WrongContext`
  —— 这是必须写进已知问题（`docs/known-issues.md`）的真实限制，不能靠"假装支持"掩盖。
  代码层面 O2 可以选择在 RISC-V 上补一个判别钩子（解决了再声明该能力），
  那属于内核端口工作，不在 O1 范围。

### 7.3 Time

| OSAL | KestrelOS | 说明 |
| --- | --- | --- |
| `now()` | `kernel::hires::micros()`（可用时）+ 不可用时 `ticks()/tick_hz()` 扩展 | 必须输出**单调 `u64` 微秒** |
| `resolution()` | hires 可用 → 1 µs；否则 `1000/tick_hz()` ms | 名义分辨率，不是精度保证 |
| `delay(d)` | `tasks::delay_ms` / `sched::delay(ticks)` | 取整走 `Timeout::to_ticks`；有限正时长要求 Tick 频率非零 |
| `delay_until(t)` | `tasks::delay_until(deadline_ticks)` | 绝对截止，无累积漂移 |

必须吸收的退化形态：

1. `kernel::time::ticks()` 是 `u32`，1 kHz 下约 **49.7 天**回绕 → 适配器用回绕安全差值
   （`elapsed_ticks` 语义）扩展成 64 位微秒，**不得**把回绕泄漏给 Middleware；
2. `kernel::hires` 有 `lost_sync()` 计数（高分辨率计数器与节拍失去同步）→
   计入 `SystemStats::time_lost_sync`；
3. 观察到非单调时计入 `SystemStats::time_monotonic_violations`，并按 §4.4 保证
   `elapsed_to` 不退化成"看起来过了很久"。

### 7.4 Task

| OSAL | KestrelOS | 说明 |
| --- | --- | --- |
| `task_create(name, entry, arg, prio, stack_bytes)` | `tasks::task_create(trampoline, name, stack_words, param, prio)` | `stack_bytes → 字`向上取整到内核的可用档位（256/512/1024 字）；返回 `false` ⇒ `ResourceExhausted` |
| `entry: fn(usize)` | 需要跳板转成 `extern "C" fn(*mut u8) -> !` | 跳板从适配器表里取 `(entry, arg)`；`entry` 返回后走 `tasks::task_delete_self()`（落实"返回即结束"） |
| `task_exit()` | `tasks::task_delete_self() -> !` | 1:1 |
| `task_delete(h)` | `tasks::task_terminate(index)` | `TASK_EXTERNAL_DELETE`；内核会释放它持有的互斥锁并唤醒等待者 |
| `task_self()` | 反查 `sched::current_index()` → 句柄 | 内核内部任务（idle、timer 服务）无 OSAL 句柄 ⇒ `None` |
| `task_yield()` | `tasks::task_yield()` | |
| `task_priority(h)` | `sched::task_at(i)` 的 `priority()` | 读**基础**优先级 |
| `task_set_priority(h, p)` | `sched::set_priority(index, p)` | `TASK_PRIORITY_SET` |

约束与失败语义（Adapter 必须遵守）：

- 内核栈池只有 **7 块**（小 2×1 KiB、中 2×2 KiB、大 3×4 KiB，`tasks::APP_TASK_POOL`），
  且 `task_create` 会向上借用更大档位；池满 ⇒ `ResourceExhausted`（不是 `InvalidParameter`）。
- `stack_bytes > 1024 字（4 KiB）` 或 `0` ⇒ `InvalidParameter`（内核直接拒绝，不悄悄给小块）。
- **ISR 中创建任务 ⇒ `WrongContext`**（适配器必须在调用内核前用 `in_isr()` 拦下）。
- 任务句柄 ←→ 内核下标（`u16`）的映射由适配器表负责；槽位复用必须换 generation。
- 内核任务创建是整段在临界区里做的，适配器不需要额外加锁（但需要自己的表项登记）。

### 7.5 IPC（最需要设计的一段）

内核队列是**编译期定长**的 `Queue<const CAP: usize, const WORDS: usize>`
（消息为 `[u32; WORDS]`，`send(msg: &[u32; WORDS], timeout)`），而 OSAL 队列是运行期
`capacity`/`slot_bytes`。这个缺口必须用一个明确方案填上，二者择一：

- **方案 A（推荐）**：适配器持有一组"队列类型槽"（例如 `WORDS ∈ {1,2,4,8}` × 每类若干
  实例的静态数组），`queue_create` 把请求的 `slot_bytes` 向上取整到最近的 `WORDS*4`，
  长度记账用**首字存长度**（则有效载荷上限 = `WORDS*4 - 4`）。优点：语义完整；
  代价：容量档位有限，越界 ⇒ `InvalidParameter`。
- **方案 B（退化，O2 可先做）**：需要能力声明。OSAL 允许"定长消息"语义的适配器，
  即 `slot_bytes` 就是唯一消息长度，接收恒返回 `slot_bytes`。它会限制 Middleware
  （M1 的消息必须是定长槽），因此**必须在设计文档与能力声明里写明**，
  不能让 Middleware 以为变长可用。

其余映射：

| OSAL | KestrelOS |
| --- | --- |
| `queue_send(q, msg, t)` | `Queue::send(&words, t_kernel)`；`t=NoWait` → `kernel::ipc::Timeout::Immediate`；`Finite` → `Ticks(n)`（`Timeout::to_ticks`）；`Forever` → `Forever` |
| `queue_try_send` | `Queue::try_send`；`Full` → `WouldBlock`，`Closed` → `Closed` |
| `queue_receive` / `try_receive` | 对应 `receive`/`try_receive`；`Empty` → `WouldBlock` |
| `queue_close` | `Queue::close()`（声明 `IPC_CLOSE`） |
| `queue_delete` | **不支持**（内核队列是静态对象，只能关闭）⇒ **不声明 `IPC_DELETE`**，实现返回 `NotSupported` |
| `queue_len` / `capacity` / `queue_stats` | `len()`/`capacity()`/`full_events()`/`sent_count()`/`received_count()`/`is_closed()` |
| ISR 路径 | 只有 `queue_try_send` 可在 ISR 使用，且需声明 `IPC_FROM_ISR`；内核侧可用 `can_accept_fast()` 做"值得一试"的快速判据 |

注意：`Queue::send` 在 `Ticks(0)`（`Immediate`）与 `Timeout::Finite(ZERO)` 归一化后等价，
适配器必须**先** `normalized()` 再换算，否则"零时长"会变成"永远等"或"立即超时"的分歧。

### 7.6 Sync

| OSAL | KestrelOS | 能力 |
| --- | --- | --- |
| `mutex_create/lock/try_lock/unlock` | `kernel::sync::Mutex::{new, lock_timeout, try_lock, unlock}` | `MUTEX` + `MUTEX_PRIORITY_INHERITANCE`（内核互斥锁带优先级继承，可如实声明） |
| `semaphore_create/…` | `kernel::sync::Semaphore::{new, take, give, count}` | `SEMAPHORE` |
| `event_*` | `kernel::event::Event::{new, set, set_from_isr, clear, get, wait, try_wait, get_and_clear}` | `EVENT` |

- 内核互斥锁**不可递归**（嵌套由 `RecursiveMutex` 单独提供）；OSAL 不暴露递归锁，
  Middleware 不得嵌套加锁。互斥锁的 lock/unlock 都只允许任务上下文，ISR 不得解锁。
  内核 `Mutex::lock_timeout` 支持超时；`lock()`（无限）对应 `Timeout::Forever`。
- 内核 `Semaphore::give` 在 ISR 可用；OSAL 契约同样允许。
- 内核 `Event::wait(mask, wait_all, clear_on_exit, timeout)` 与 OSAL
  `event_wait(bits, mode, clear_on_exit, timeout)` 一一对应（`WaitMode::All` ⇔ `wait_all=true`）。
- 内核互斥锁的 `unlock` 由非持有者调用时内核行为未定义；适配器应在表里记录持有者，
  提前返回 `PermissionDenied`。这属于 OS 能力差异，不是可以"假装已检测"的项目。

### 7.7 Critical

`critical<R, F>(f)` → `kernel::port::critical(f)`（一行），`in_isr()` → `kernel::port::in_isr()`。

### 7.8 Memory

KestrelOS **没有堆分配器**（`src/` 中无 `extern crate alloc`/`global_allocator`）⇒
不声明 `MEMORY`，`alloc` 返回 `NotSupported`，`stats()` 返回全 0 并累计 `alloc_failures`
（用于发现"以为有堆"的 Middleware）。`MemBlock` 因此永远不会被构造。

### 7.9 Diagnostics

| OSAL | KestrelOS |
| --- | --- |
| `log` | `console::_println`/`text::*`（可在 ISR 中被裁剪为丢弃） |
| `system_stats` | `tasks::live_task_count()`、`sched::task_count()`/`capacity()`、各类对象表用量、`hires::lost_sync()` |
| `tasks(out)` | 遍历 `tasks::task_stats(index)`（`DIAG_TASKS`）：`state`/`priority`/`effective_priority`/栈水位/`cpu_ticks`/`retired` |
| `task_info(h)` | 同上，单条 |
| `reset_stats` | 清累计型计数器（如 `hires::lost_sync` 类不可清的对象则文档标注为 no-op） |

`TaskStats::stack_used_words` 是**扫描栈**得到的（O(栈字数)）— 适配器把 `tasks()` 文档中
"勿放高频路径"的警告落到实处。`DIAG_INTERNAL_TASKS` 在内核上可以支持（idle 与
timer 服务任务可见），建议 O2 声明。

### 7.10 能力声明（KestrelOS Adapter 目标值）

| 能力 | 预期声明 | 备注 |
| --- | --- | --- |
| `TASK` `TIME_MONOTONIC` `TIME_DELAY` `CRITICAL` `DIAG_LOG` | ✔ | 必需组 |
| `TASK_EXTERNAL_DELETE` `TASK_PRIORITY_SET` | ✔ | `tasks::task_terminate` / `sched::set_priority` |
| `MUTEX` `MUTEX_PRIORITY_INHERITANCE` `SEMAPHORE` `EVENT` | ✔ | |
| `IPC` `IPC_CLOSE` | ✔ | 静态队列：只支持关闭 |
| `IPC_DELETE` | **✘** | `queue_delete` 不支持（内核队列是编译期静态对象）⇒ 必须不声明，实现返回 `NotSupported` |
| `IPC_FROM_ISR` | ✔（ARM）；RISC-V 视上下文判别缺口决定 | 不强制依赖 `ISR_CONTEXT_DETECT`（只是建议一致，见 §6.1） |
| `MEMORY` | ✘ | 无堆 |
| `DIAG_TASKS` `DIAG_INTERNAL_TASKS` | ✔ | |
| `ISR_CONTEXT_DETECT` | ARM ✔ / RISC-V ✘ | §7.2 |
| `ATOMIC_U64` | 按目标如实上报 | Cortex-M4/M7 与 RV32 上需实测确认，不得假定 |

---

## 8. Middleware 使用规则（契约的对侧义务）

Middleware Core 必须：

1. 只通过 `O: Osal`（或 `&dyn` 支持的六个 trait）接触 OS，**不得** `use kestrel::kernel::*`
   或任何 OS 私有路径（指南 §3.2、§8.6）；
2. 不因某个能力"应该有"而假设它可用：构造时读 `capabilities()`，不可用则返回
   `NotSupported` 给上层，而不是编译期硬依赖；
3. 不做堆依赖：需要内存时接受调用方提供的静态缓冲；`MemoryOps` 只当优化；
4. 不依赖优先级继承保时序（`MUTEX_PRIORITY_INHERITANCE` 只是声明，不是保证）；
5. 不估计时间：只信 `now()`；周期任务用 `delay_until`；
6. 不在临界区内阻塞/打印；不在 ISR 里调用阻塞 API；
7. 每个模块提供独立测试（指南 §8.8），测试用 `&dyn` 或泛型注入假实现即可，
   不需要真 OS；
8. 不把硬件驱动实现混入 Middleware（指南 §8.9）。

---

## 9. 验收与证据计划

### 9.1 分级（沿用 `PROJECT_INDEX.md` §7）

| 级别 | O1（本阶段） | O2 | M1–M5 |
| --- | --- | --- | --- |
| IMPLEMENTED | ✔ 契约代码 | ✔ Adapter | ✔ 各模块 |
| COMPILE PASS | ✔ 契约 crate 两目标 + 根 crate 默认目标 | 待做 | 待做 |
| 宿主机测试（§7 分级之外，仅作开发期回归） | ✔ 29 项 | 待做（适配器纯逻辑可用 host 桩） | 待做 |
| QEMU PASS | — | 待做 | 待做 |
| HW PASS | — | 待做 | 待做 |

### 9.2 测试计划

- **T1 值语义**（已做，`#[cfg(test)]`）：`Priority` 比较、`Timeout` 归一化与取整、
  `Instant` 单调/饱和、`ObjectHandle` 类型隔离、`HandleTable` 分配/失效/耗尽/越界、
  `Capabilities` 位集、`OsalError::is_retryable`。
- **T2 契约可满足性 + 能力诚实性**（已做，`tests/contract.rs`）：`MockOs` 满足全部八个能力 trait；`audit` 对 full/minimal 通过、对撒谎适配器失败；`&dyn` 分发成立；
  非声明能力返回 `NotSupported`；显式无效句柄返回 `InvalidHandle`；统一超时语义；
  ISR 上下文返回 `WrongContext`。
- **T3 Adapter 单元测试（O2）**：每个映射表逐行一个小用例（纯函数部分，如
  ticks 换算、栈字节取整、句柄表映射）。
- **T4 Adapter 一致性审计（O2）**：`selftest` 里加一项常驻断言 = `audit(&adapter).is_ok()`，
  绑定 QEMU ARM / RISC-V / F407 / H743。
- **T5 并发语义（O2）**：真任务下的阻塞/超时/唤醒/关闭唤醒全部等待者/优先级继承
  （仅声明了 `MUTEX_PRIORITY_INHERITANCE` 的目标跑）、ISR→任务唤醒路径。
- **T6 Middleware 集成（M1..M5）**：按 `guide.md` §5 各模块验收项。

`./run.sh --check` 的纯度检查在 O2 要加一条：`src/kernel/`、`src/arch/` 不得出现
`kestrel_osal`/`crate::osal`（今天成立，因为 O2 未实现；加代码时必须同时加检查）。

---

## 10. 未决问题与决策点

| # | 问题 | 现状 | 建议 |
| --- | --- | --- | --- |
| Q1 | O2 的 IPC 长度记账用方案 A（首字存长度）还是方案 B（定长消息）？ | 未定 | 先 A 覆盖 M1 的变长消息；槽类型集合 × 实例数要进静态资源规划 |
| Q2 | Adapter 是 `src/osal/` 的 `osal` feature，还是独立 crate？ | 倾向 feature | feature 省一次跨 crate 依赖；但要注意 `kestrel-osal` 依赖不应进入内核模块路径 |
| Q3 | 软件定时器（周期回调）是否进入契约？ | 不进入 | M5 先用 Task+Time 组合；若被迫要多处重复，再评估 `TimerOps`（可选能力） |
| Q4 | RISC-V 上下文判别缺口怎么收口？ | 未解决 | 补端口钩子 → 再声明 `ISR_CONTEXT_DETECT`；期间写进 `docs/known-issues.md` |
| Q5 | `MockOs` 是否提升为 crate 的 `mock` feature？ | 暂放 `tests/` | O3 建 Middleware 时再提升（M1 需要 host 侧测试替身） |
| Q6 | 契约版本与 Adapter 的绑定方式 | 仅常量 | O2 可加 `const` 断言或 `CapabilityOps` 里带版本号 |

---

## 11. 文件清单（含相对 `guide.md` §6 目录规划的偏差）

```text
middleware/OSAL/
├── Cargo.toml          # 零依赖；edition 2024；lib name = kestrel_osal
├── guide.md            # 上级设计指南（未改动）
├── design.md           # 本文（权威接口规范）
├── src/
│   ├── lib.rs          # crate 文档、契约版本、Osal 聚合 trait、重导出
│   ├── types.rs        # 句柄/HandleTable/Instant/TaskState
│   ├── error.rs        # OsalError
│   ├── timeout.rs      # Timeout + to_ticks
│   ├── priority.rs     # Priority
│   ├── capabilities.rs # 能力声明（偏差：见下）
│   ├── task.rs         # TaskOps
│   ├── sync.rs         # SyncOps（互斥锁/信号量/事件组）
│   ├── time.rs         # TimeOps
│   ├── ipc.rs          # IpcOps
│   ├── critical.rs     # CriticalOps
│   ├── memory.rs       # MemoryOps（可选，默认不支持）
│   ├── diagnostics.rs  # DiagnosticsOps
│   └── conformance.rs  # 能力诚实性审计（偏差：见下）
└── tests/
    └── contract.rs     # 测试适配器 MockOs + 契约一致性测试（偏差：见下）
```

相对 `guide.md` §6 规划的三处**新增**（均属契约层必要件，不是多余抽象）：

1. `capabilities.rs`：指南 §4.2 要求"可选能力必须明确声明"，需要类型载体；
   放进 `diagnostics.rs` 或 `lib.rs` 都会让职责错位。
2. `conformance.rs`：指南 §4.2 要求"不支持的能力不得伪装成已支持"，
   需要一个可执行的对账机制；只有声明没有对账等于没有这条约束。
3. `tests/contract.rs`（含 `MockOs`）：指南 §8.8 要求每模块独立测试；
   契约层的测试对象就是"一个适配器"，没有它无法证明契约可满足。

`guide.md` §6 规划的其余文件（`lib`/`types`/`error`/`timeout`/`priority`/`task`/`sync`/
`time`/`ipc`/`critical`/`memory`/`diagnostics`）全部按规划建立，无删减。

---

## 12. 与其它文档的接口

- `guide.md`（上级）：§4 本节，§5 后续模块，§7 阶段表，§8 质量与约束。
- `PROJECT_INDEX.md`：已加入 `middleware/` 行与本文链接（导航入口）。
- `docs/architecture/module-boundaries.md`：O2 落地时需补 `src/osal/` 一行依赖边界。
- `docs/known-issues.md`：§7.2 的 RISC-V 上下文判别缺口应在 O2 立项时登记。
- `docs/testing.md`：O1 的宿主机测试命令见本文 §0 证据列（`cargo test --target x86_64-...`）。
