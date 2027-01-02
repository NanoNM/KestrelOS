# KestrelOS Adapter 设计文档

**版本：** 0.1.0  
**状态：** 设计阶段  
**所属项目：** KestrelOS

## 1. 设计目标

实现 KestrelOS 的 OSAL 适配层，将 OSAL 定义的标准接口映射到 KestrelOS Kernel 提供的内核能力。

核心目标：

- Middleware 通过 OSAL 使用操作系统能力，不直接依赖 Kernel。
- Adapter 负责 OSAL 与 KestrelOS Kernel 之间的转换。
- 统一管理内核对象与 OSAL 句柄。
- 支持静态资源分配，满足 `no_std` 环境。
- 保持实现简单，不引入当前不需要的通用化机制。

## 2. 架构关系

```text
        Middleware
             |
             v
           OSAL
       (Trait 接口)
             |
             v
     KestrelOS Adapter
             |
      +------+------+
      |      |      |
     Task   Sync   IPC ...
      |      |      |
      +------+------+
             |
             v
       KestrelOS Kernel
```

### 依赖原则

1. Middleware 依赖 OSAL，不直接依赖 KestrelOS Kernel。
2. KestrelOS Adapter 依赖 OSAL Trait 和 KestrelOS Kernel。
3. Kernel 不依赖 OSAL 或 Middleware。
4. Adapter 不承载 Middleware 业务逻辑。
5. OSAL 公共接口不得暴露 KestrelOS 内核专有类型。

## 3. 核心设计

### 3.1 单一 Adapter 实例

系统运行时使用唯一的 `KestrelAdapter` 实例。

由系统启动流程负责初始化和提供访问入口。

设计要求：

- 不支持运行时切换 OS。
- 不支持多个 Adapter 实例。
- 不引入动态 Adapter 注册。
- 不引入通用 Backend 抽象。
- 初始化顺序必须明确，确保 Kernel 已具备对应运行条件。

单一实例不代表自动具备并发安全，内部共享资源仍需使用适当的同步机制。

### 3.2 模块职责

| 模块 | 职责 |
|---|---|
| `adapter.rs` | 定义并聚合唯一的 KestrelAdapter |
| `resources.rs` | 管理 OSAL 句柄与 Kernel 对象的映射 |
| `task.rs` | 实现 OSAL TaskOps |
| `time.rs` | 实现时间、延时及系统时钟接口 |
| `sync.rs` | 实现 Mutex、Semaphore、Event 等同步接口 |
| `ipc.rs` | 实现 Queue 等进程间通信接口 |
| `memory.rs` | 实现 OSAL 内存管理接口 |

各功能模块由 Adapter 统一组织，共享资源管理基础设施。

### 3.3 资源管理

`resources.rs` 是 Adapter 的共享资源管理模块。

负责：

- OSAL 句柄分配与回收。
- 句柄有效性检查。
- Generation 校验。
- OSAL 对象与 Kernel 对象之间的映射。
- 对象生命周期管理。

设计约束：

- 优先使用固定容量资源表。
- 支持静态分配。
- 不允许仅凭句柄有效性检查就认为对象在后续操作期间始终有效。
- 必须处理并发访问、对象删除及句柄复用问题。
- 不同功能模块不得各自维护互不协调的对象生命周期。

资源表负责身份和槽位管理；实际对象访问的同步与生命周期保护由 Adapter 实现。

## 4. 功能适配要求

### Task Adapter

实现 OSAL 的任务接口：

- 创建任务。
- 删除任务。
- 当前任务查询。
- 主动让出 CPU。
- 查询任务优先级。
- 修改任务优先级。
- 任务退出。

要求：

- 负责 OSAL 参数到 Kernel 参数的转换。
- 统一任务优先级语义。
- 处理任务入口函数及参数传递。
- 明确任务结束后的资源回收行为。
- 强制删除任务不保证执行 Rust Drop。

### Time Adapter

实现：

- 系统时间查询。
- 延时。
- 超时处理。
- 时间单位转换。

要求：

- 统一使用 OSAL 定义的时间单位。
- 处理时间转换溢出。
- 不允许 Middleware 直接依赖 Kernel 时钟实现。

### Sync Adapter

实现：

- Mutex。
- Semaphore。
- Event。

要求：

- 明确阻塞、超时和错误返回语义。
- 处理对象删除期间的等待者。
- 保证句柄与内核对象生命周期一致。

### IPC Adapter

实现：

- Queue 创建与删除。
- 消息发送。
- 消息接收。
- 阻塞与超时操作。

要求：

- 明确队列容量及消息大小限制。
- 明确满队列、空队列的处理语义。
- 统一 OSAL 与 Kernel 的错误转换。

### Memory Adapter

实现 OSAL 内存接口。

要求：

- 优先支持静态分配。
- 明确内存分配、释放和对齐约束。
- 不向 Middleware 暴露 Kernel 内部内存管理类型。
- 不擅自引入动态分配依赖。

## 5. 错误处理

Adapter 负责将 Kernel 错误转换为 OSAL 定义的 `OsalError`。

要求：

- 不直接向 Middleware 返回 Kernel 专有错误类型。
- 保留足够的错误语义。
- 不允许静默忽略错误。
- 无效句柄必须返回明确错误。
- 对不支持的操作返回明确错误，不得伪装成功。

## 6. 初始化与运行

建议启动流程：

1. 初始化 KestrelOS Kernel。
2. 初始化必要的内核资源。
3. 初始化 Adapter 共享资源管理器。
4. 建立唯一的 `KestrelAdapter` 实例。
5. 向 Middleware 提供 OSAL 接口。
6. 启动 Middleware。

Adapter 不负责启动 Kernel，也不负责 Middleware 的业务初始化。

## 7. 目录结构（已落地：独立 lib crate）

```text
middleware/
└── Kestrelos-adapter/
    ├── Cargo.toml                ← 独立 package：依赖 kestrel-osal + kestrel（OS lib）
    ├── guide.md                  ← 本设计文档
    ├── evidence/                 ← 构建矩阵与 QEMU 实跑日志
    ├── conformance/              ← 装配 crate：把 Adapter 链进固件并实跑 Conformance
    │   ├── Cargo.toml
    │   ├── build.rs              ← memory.x / device.x 准备
    │   └── src/{lib.rs, bin/arm.rs, bin/riscv.rs}
    └── src/
        ├── lib.rs                ← crate 入口（#![no_std]），模块声明与公共导出
        ├── adapter.rs            ← 唯一 KestrelAdapter、能力声明、CriticalOps
        ├── resources.rs          ← 句柄表（槽位 + generation）与静态内核对象池
        ├── task.rs               ← TaskOps（入口跳板、内核下标反查）
        ├── time.rs               ← TimeOps（u64 微秒扩展、超时换算）
        ├── sync.rs               ← SyncOps（Mutex / Semaphore / Event）
        ├── ipc.rs                ← IpcOps（静态类型槽队列、首字长度编码）
        ├── memory.rs             ← MemoryOps（未声明 MEMORY）
        └── diagnostics.rs        ← DiagnosticsOps（日志 / 系统统计 / 任务枚举）
```

依赖方向（无环）：

```text
Middleware ──▶ kestrel-osal（契约）◀── kestrelos-adapter ──▶ kestrel（OS lib，根 package）
```

- 根 package（`KestrelOS`，lib 名 `kestrel`）**不引用** OSAL，也不引用 Adapter：`Cargo.toml`
  无 `kestrel-osal` 依赖、无 `osal` feature；`src/lib.rs` 无 `#[path]` 挂载。
- 本 package 依赖 `kestrel-osal`（`path = "../OSAL"`）与 `kestrel`（`package = "KestrelOS"`,
  `path = "../.."`, `default-features = false`）。平台/架构通过本 crate 的 feature 转发到
  `kestrel`（`arm-qemu` / `riscv-qemu`，用于独立构建验证；装配 crate 可用
  `default-features = false` 并自行选择平台/Board）。
- 本 crate 是 lib（无 bin）。要把它链进固件，需要一个同时依赖 `kestrel` 与
  `kestrelos-adapter` 的装配 crate（按上述方向，仍然无环）。
- `diagnostics.rs` 是为 OSAL `DiagnosticsOps` 新增的模块（§3.2 的模块表写于该 trait 出现之前）。

## 8. 实施步骤

### P0：基础结构

- 确认 OSAL crate 的名称和依赖路径。
- 确认 Kernel crate 的依赖路径。
- 建立 Adapter 入口及模块边界。
- 确定唯一实例的初始化方式。
- 审查 OSAL 公共接口契约。

### P1：核心功能

按以下顺序实现：

1. Resources。
2. Task Adapter。
3. Time Adapter。
4. Sync Adapter。
5. IPC Adapter。
6. Memory Adapter。

### P2：验证

- 验证所有 OSAL Trait 均有对应实现。
- 验证句柄分配、回收及重复使用。
- 验证并发访问和对象生命周期。
- 验证超时、阻塞及错误转换。
- 验证静态分配。
- 验证 Middleware 不依赖 Kernel 专有类型。

## 9. 验收标准

1. Adapter 能够完整实现已确定的 OSAL Trait。
2. Middleware 只通过 OSAL 使用操作系统能力。
3. Adapter 能正确调用 KestrelOS Kernel。
4. 系统只存在一个有效 Adapter 实例。
5. 句柄管理不存在明显的生命周期和并发漏洞。
6. 支持静态资源分配。
7. 不引入不必要的动态注册、多 OS Backend 或运行时切换机制。
8. Adapter 与 Kernel 保持单向依赖。
9. 通过 OSAL Conformance 测试及对应硬件验证。

## 10. 当前设计边界

本阶段只实现 KestrelOS Adapter。

暂不实现：

- FreeRTOS Adapter。
- Zephyr Adapter。
- 多 OS 运行时切换。
- 动态 Adapter 注册。
- 通用 OS Backend 框架。
- Middleware 业务功能。

**最终原则：OSAL 定义契约，KestrelOS Adapter 实现契约，Kernel 提供底层能力，Middleware 使用契约。**

## 11. 实现状态（P1/P2 落地记录）

### 11.1 能力声明

已声明：MANDATORY（TASK / TIME_MONOTONIC / TIME_DELAY / CRITICAL / DIAG_LOG）+
TASK_EXTERNAL_DELETE、TASK_PRIORITY_SET、MUTEX、MUTEX_PRIORITY_INHERITANCE、SEMAPHORE、
EVENT、IPC、IPC_FROM_ISR、IPC_CLOSE、DIAG_TASKS、DIAG_INTERNAL_TASKS，以及按
`cfg!(target_has_atomic = "64")` 如实上报的 ATOMIC_U64。

不声明：MEMORY（无堆）、IPC_DELETE（内核队列只能 close、不能删除）、
ISR_CONTEXT_DETECT（RISC-V 端口未注册上下文钩子，同一份 Adapter 不能对两端口都保证；
按契约 `CriticalOps::in_isr()` 因此恒返回 `false`，Adapter 内部的 `WrongContext`
判定仍用内核钩子 `port::in_isr()`，在无钩子端口退化为不判定）。

依赖闭合与强制集由 `adapter.rs` 的编译期 `const` 断言检查（`Capabilities::DEPENDENCIES`）。

### 11.2 静态容量（编译期常量，均在 `resources.rs` / `ipc.rs`）

| 对象 | 容量 |
| --- | --- |
| OSAL 任务句柄 | 8（`TASK_SLOTS`；内核应用栈池 7 块） |
| 互斥锁 / 信号量 / 事件组 | 各 8（内核对象终生存在，槽位不回收） |
| IPC 队列 | 12（`CAP ∈ {1,4,8}` × `WORDS ∈ {2,4,8,16}`，每档 1 个；载荷 4/12/28/60 B） |

### 11.3 已知边界

- 同步对象与队列没有 OSAL "删除"接口，内核对象也无法重建，因此这些槽位**一次性**；
  用尽返回 `ResourceExhausted`。
- 任务槽位在退出/被删除时回收并自增 generation；陈旧句柄返回 `InvalidHandle`。
- `DiagnosticsOps::reset_stats` 只清 Adapter 自己的"时间戳倒退"计数；内核计数器
  （队列统计、`hires::lost_sync`）没有清零接口，保持累计。
- `DiagnosticsOps::tasks` 不列出已退役任务（与 `tasks_alive` 口径一致）。
- 超时换算按节拍向上取整，实际阻塞可能比预算多不到一个节拍（OSAL `Timeout` 契约允许）。
- 运行期 Conformance 审计入口为 `kestrelos_adapter::adapter::conformance_audit()`（任务上下文
  调用）。根 package 不挂载 Adapter，审计由装配 crate
  `middleware/Kestrelos-adapter/conformance/`（`kestrelos-adapter-conformance`，同时依赖
  `kestrel` + `kestrelos_adapter` + `kestrel-osal`）发起：它在 QEMU 上实跑审计与 73 项
  功能检查，**ARM（mps2-an386）与 RISC-V（virt）均 73/73 PASS、退出码 0**（证据：
  `evidence/conformance-qemu-{arm,riscv}.log`）。
- 实跑发现并已修复的问题：
  1. `queue_close` 后内核 `try_receive` 仍可取走缓冲内残留消息，与 OSAL "关闭后收发都返回
     `Closed`" 不一致 ⇒ Adapter 在 `queue_send/queue_try_send/queue_receive/queue_try_receive`
     入口显式判 `is_closed()` 并返回 `Closed`。
  2. 栈档位：OSAL `stack_bytes` 是最小值语义（内核按 256/512/1024 字档位向上取整）。
     RISC-V **debug** 构建调用帧更大：1 KiB 档位的 OSAL 子任务会溢出（`stack_guard_intact`
     FAIL-FAST），装配固件把请求提到 4 KiB 档、并把检查任务栈提到 8 KiB、dev profile 设
     `opt-level = 1`（与根包一致）。Middleware 侧应据此给出足够的 `stack_bytes`。