# KestrelOS Middleware 设计指南

## 1. 设计目标

Middleware 是运行在操作系统之上的通用软件组件层，为 Application 提供可复用的系统服务。

设计目标：

- Middleware 与具体 OS 解耦。
- KestrelOS 可以使用其他 Middleware。
- KestrelOS Middleware 可以移植到其他 OS。
- Middleware 核心逻辑不依赖具体硬件和 Kernel 内部 API。
- 优先使用成熟、可复用的设计，避免重复实现底层基础设施。

## 2. 总体架构

```text
Applications
     |
Middleware API
     |
Middleware Core
     |
    OSAL
     |
OS Adapter
     |
Operating System
     |
Hardware
```

各层职责：

| 层级 | 职责 |
|---|---|
| Application | 应用逻辑 |
| Middleware API | 向应用提供统一服务接口 |
| Middleware Core | 实现中间件核心功能 |
| OSAL | 定义跨 OS 的基础能力抽象 |
| OS Adapter | 将 OSAL 接口映射到具体 OS |
| OS | 任务调度、同步、时间、IPC 等基础机制 |
| Hardware | MCU、外设及其他硬件资源 |

## 3. 核心架构原则

### 3.1 双向可替换

必须同时满足两个方向：

**Middleware 可替换 OS**

同一套 Middleware Core 可以运行在不同 OS 上，只需要提供对应的 OS Adapter。

**OS 可替换 Middleware**

KestrelOS 不得依赖某个特定 Middleware。可以接入其他 Middleware，而不需要修改 Kernel。

### 3.2 依赖方向

允许：

- Middleware Core 依赖 OSAL。
- OS Adapter 依赖具体 OS 的公共接口。
- Application 依赖 Middleware API。
- Middleware 内部模块依赖其他明确公开的 Middleware 接口。

禁止：

- Middleware Core 直接依赖 KestrelOS Kernel 内部模块。
- Kernel 依赖 Middleware。
- Middleware 直接访问具体 OS 的私有数据结构。
- Application 为使用 Middleware 而直接操作 Kernel 内部机制。

### 3.3 职责边界

Kernel 提供基础机制。

OSAL 提供跨 OS 抽象。

Middleware 实现通用系统服务。

Application 实现具体应用逻辑。

不得将 Middleware 的业务功能下沉到 Kernel。

## 4. OSAL

OSAL（Operating System Abstraction Layer）是 Middleware 与 OS 之间的接口契约。

### 4.1 职责

统一封装：

- Task：任务管理。
- Sync：同步原语。
- Time：单调时钟、延时和超时。
- IPC：基础消息队列。
- Critical：临界区及中断上下文判断。
- Atomic：原子操作能力约定。
- Memory：内存与资源管理抽象。
- Diagnostics：系统诊断能力。

### 4.2 设计要求

- 优先支持 `no_std`。
- 不强制依赖动态内存。
- 使用统一错误类型和超时语义。
- 句柄不得暴露具体 OS 内部类型。
- 明确 ISR 与任务上下文的使用边界。
- 可选能力必须明确声明。
- 不支持的能力不得伪装成已支持。

### 4.3 Adapter

每种 OS 提供自己的 Adapter。

例如：

- KestrelOS Adapter
- FreeRTOS Adapter
- Zephyr Adapter

Adapter 负责将 OSAL 接口映射到底层 OS。

Middleware Core 不得包含针对具体 OS 的实现分支。

OSAL 的详细接口规范见 OSAL 设计文档。

## 5. Middleware 功能规划

### M1：Message Bus

提供进程内或任务间的统一消息发布与订阅机制。

功能：

- Topic 管理。
- Publisher。
- Subscriber。
- 消息缓冲。
- 订阅通知。
- 多发布者与多订阅者。
- 消息覆盖策略。

约束：

- 不直接依赖 Kernel IPC。
- 通过 OSAL 使用任务同步和基础 IPC 能力。
- Topic 和消息分发属于 Middleware，不属于 Kernel。

验收：

- 多发布者和多订阅者测试。
- 并发安全测试。
- 消息覆盖测试。
- 消息延迟测试。

### M2：Device Manager

提供统一设备注册与访问管理。

功能：

- 设备注册。
- 设备查找。
- 设备实例管理。
- 设备生命周期管理。

约束：

- 不替代 HAL。
- 不直接操作硬件寄存器。
- 与具体驱动实现解耦。

验收：

- IMU、BMP388 等设备能够通过统一机制注册和访问。
- 设备不存在、重复注册等错误能够正确处理。

### M3：Work Queue

提供统一工作项管理与执行机制。

功能：

- 工作项注册。
- 工作队列管理。
- 工作项调度。
- 执行时间统计。

约束：

- 使用 OSAL 提供的任务与同步能力。
- 不直接依赖 Kernel 调度器内部实现。

验收：

- 多工作项运行测试。
- 队列隔离测试。
- 执行时间统计测试。

### M4：Parameter System

提供统一参数管理。

功能：

- 参数定义。
- 参数读取和更新。
- 参数范围校验。
- 参数存储接口。

约束：

- 参数核心逻辑与具体存储介质解耦。
- 不强制绑定 Flash、文件系统或特定硬件。

验收：

- 参数读写测试。
- 参数范围校验测试。
- 持久化接口测试。

### M5：Time Service & Health Monitor

提供统一时间服务和系统健康监控。

功能：

- 时间服务。
- 周期性任务监控。
- 系统状态监控。
- 健康状态统计。

约束：

- 基础时间能力来自 OSAL。
- 不重复实现 OS 时钟机制。
- 监控功能不得影响系统关键实时任务。

验收：

- 时间精度测试。
- 任务状态监控测试。
- 异常状态检测测试。

## 6. 目录规划

```text
middleware/
├── guide.md
│
├── OSAL/
│   ├── Cargo.toml
│   └── src/
│       ├── lib.rs
│       ├── types.rs
│       ├── error.rs
│       ├── timeout.rs
│       ├── priority.rs
│       ├── task.rs
│       ├── sync.rs
│       ├── time.rs
│       ├── ipc.rs
│       ├── critical.rs
│       ├── memory.rs
│       └── diagnostics.rs
│
├── message_bus/
├── device_manager/
├── work_queue/
├── parameter/
└── health/
```

说明：

- 当前优先建设 OSAL。
- 其他 Middleware 模块按研发阶段逐步建立。
- 目录规划不代表所有模块必须立即创建。
- 各模块应具有清晰的公共 API 和独立职责。
- 是否拆分独立 Crate，根据实际依赖和复用需求决定。

## 7. 研发顺序

| 阶段 | 工作内容 | 目标 |
|---|---|---|
| O1 | OSAL Core | 建立统一抽象接口 |
| O2 | KestrelOS Adapter | 对接现有 Kernel |
| O3 | Middleware 基础框架 | 建立模块公共接口 |
| M1 | Message Bus | 消息发布订阅 |
| M2 | Device Manager | 设备统一管理 |
| M3 | Work Queue | 工作项调度 |
| M4 | Parameter System | 参数管理 |
| M5 | Time Service & Health Monitor | 时间和健康监控 |
| O4 | 第二个 OS Adapter | 验证跨 OS 移植能力 |

每个阶段应先确定接口，再实现功能，最后进行独立测试和集成测试。

## 8. 质量与约束

所有 Middleware 模块应遵循：

1. 优先支持 `no_std`。
2. 明确资源占用和容量上限。
3. 明确线程安全和并发规则。
4. 明确错误处理机制。
5. 避免不必要的动态内存分配。
6. 不允许绕过 OSAL 直接调用具体 OS API。
7. 公共接口与内部实现分离。
8. 每个模块具备独立测试。
9. 不将硬件驱动实现混入通用 Middleware。
10. 不为追求抽象而增加不必要的复杂度。

## 9. 总体验收目标

Middleware 架构最终必须满足：

- OS 与 Middleware 双向解耦。
- Middleware Core 不依赖具体 OS。
- OS 不依赖具体 Middleware。
- OSAL 能够适配不同 OS。
- Middleware 模块可以独立使用和替换。
- Application 不需要了解底层 OS 内部实现。
- 不影响 KestrelOS Kernel 的独立性。

**核心原则：Kernel 提供基础机制，OSAL 统一操作系统接口，Middleware 提供通用服务，Application 实现业务功能。**