# Kestrel 架构说明（§1–§10 设计主体写于 M6；后续能力 K1–K17、实机端口、保护域与当前状态以 `STATUS.md`、`docs/known-issues.md` 为准）

> **M2 HAL & Platform 增强（2026-12-22，已收尾冻结）**：中断模型（`arch::armv7m::irq` 分发器 + 固定槽位 handler 注册表 + `kernel::port::in_isr`）、EXTI/Timer/RCC/pinmux、UART 中断环形缓冲、I2C repeated START 事务内核、DMA 外设 API、`deinit`/`close()` 与任务终止资源回收已实现并实测（边界：SPI 数据面、外设方向 DMA 数据面、I2C 数据相位、EXTI 真实边沿 = NOT VERIFIED）。分层职责见 [`docs/architecture/m2-07-platform-organization.md`](architecture/m2-07-platform-organization.md)；验证口径（L0 编译/L1 仿真/L2 实机内部自收/L3 真实外设）见 [`docs/architecture/m2-08-verification-system.md`](architecture/m2-08-verification-system.md)；设计与评审落实见 [`docs/architecture/m2-hal-platform-design.md`](architecture/m2-hal-platform-design.md)。当前状态与计数只看 `STATUS.md`。

> **架构重构 M1（2026-12-22）更新**：硬件分层目标与落地状态见 [`docs/architecture/architecture-spec.md`](architecture/architecture-spec.md)（Application → Board / Driver → HAL → Platform → Hardware；Kernel/Arch 独立）；现状调查见 [`docs/architecture/current-architecture.md`](architecture/current-architecture.md)。**已落地**：Board 层 `boards/kestrel_f405`（+ 仅仿真的 `boards/qemu_mock`）、Application 迁到 `applications/`（示例 `applications/examples/my_led.rs` 已于 2026-12-24 删除，现为仅 F405 的 `baro_logger.rs`）、Driver 层最小切片 `drivers/official/jedec_id.rs`、HAL 纯度与 Board/Driver/Application 纯度检查（`run.sh --check`）。**未落地**：Cargo Workspace 拆分、独立应用 Cargo 工程、H743 Board/HAL、中断驱动 I/O 等（均如实标 🕓/`NOT VERIFIED`）。本文 §1–§10 仍是内核/端口设计主体，与 M1 新文档互为补充。**M1.1（2026-12-22）**：Board feature 互斥/合法性由 `src/lib.rs` `compile_error!` 强制（规范 §7）；资源所有权审查见 [`docs/architecture/resource-ownership.md`](architecture/resource-ownership.md)（M1.1 时点快照）；多核架构约束（只加约束、不实现 SMP）见 [`docs/architecture/multicore-constraints.md`](architecture/multicore-constraints.md)。**M1.2（2026-12-22）资源所有权加固**：Board 全局唯一 `claim()` + `!Copy` + `split()` 资源包装；GPIO `GpioOutput/GpioInput` 分离 + `hal::pin` 引脚/外设实例占用位图；SPI 总线去 `Copy`、`CsSpiDevice` 独占或 `SharedSpiBus`+`SharedSpiDevice` 一总线多设备整段持锁；`SharedI2c` 固定地址句柄；UART `Serial: !Copy`；`DmaMem2Mem::claim`；`hal::irq::Claim`/`IrqLine`；`DeviceSlot<T>` 一次性句柄交接。规则见 [architecture-spec.md](architecture/architecture-spec.md) §8；审计/设计/实施对照见 [`docs/architecture/m1-2-resource-audit.md`](architecture/m1-2-resource-audit.md)、[`docs/architecture/m1-2-ownership-design.md`](architecture/m1-2-ownership-design.md)。

> 配套阅读：`KestrelOS_handover.md`（需求与历史）、`docs/logs/m5-m6-log.md`（实施记录与实测输出）、
> `docs/architecture.md`（本文）、`docs/ipc.md`、`docs/realtime.md`、`docs/porting-guide.md`。

## 1. 目标与边界（一句话版）

Kestrel 是面向单核 MCU 的 **Rust `no_std` 静态内存实时内核**：固定优先级抢占调度 +
有界异步 IPC；**通用内核代码一份，架构端口按 ISA 独立实现**。设计约束是"一人可持续
开发、调试、验证"：单仓库、单构建入口（`run.sh`）、每次只增加一类能力、结论必须有
可重复的 QEMU 实测输出。

**已实现 ≠ 已验证。** 只有构建成功且在模拟器/硬件上实际运行通过的组合才写进状态表。

## 2. 实际目录与图层

```text
KestrelOS/
├── Cargo.toml / Cargo.lock / build.rs / .cargo/config.toml
├── memory.x                      Cortex-M (mps2-an386) 内存布局
├── link-riscv32.x                RISC-V (QEMU virt) 链接脚本
├── run.sh                        唯一构建/运行/自测入口
├── src/
│   ├── lib.rs                    内核库根：模块导出、打印宏、panic handler
│   ├── bin/arm.rs                Cortex-M4 固件入口（#[entry] → runtime::boot）
│   ├── bin/riscv.rs              RISC-V RV32 固件入口（自有 _start → runtime::boot）
│   ├── runtime.rs                启动装配、M2 自检、spawn、start_scheduler、idle_entry
│   ├── kernel/timer.rs          软件定时器（K6）
│   ├── selftest.rs               自测套件（18 个静态任务 + task_create 用例；ARM 40 条 / RISC-V 32 条断言）
│   ├── demo.rs                   常驻演示（优先级 + 异步日志服务 + 节拍通道）
│   ├── console.rs                256 B 定长缓冲格式化输出；平台后端单选；exit()
│   ├── text/                     面向人的文本（mod/zh/en），叶子模块，只依赖 core
│   ├── kernel/                   架构无关内核核心（不许出现架构/平台标识符）
│   │   ├── mod.rs
│   │   ├── time.rs               单调 tick、换算、on_tick() 发布节拍事件
│   │   ├── task.rs               TCB、TaskState、WaitKind、WakeReason、TaskTable
│   │   ├── sched.rs              就绪位图、固定优先级 + 时间片轮转、阻塞/唤醒/延时
│   │   ├── ipc.rs                有界队列 Queue<CAP, WORDS>、超时、close、TICK_EVENTS
│   │   ├── sync.rs               计数信号量 Semaphore、带优先级继承的互斥锁 Mutex
│   │   └── port.rs               内核对端口的函数指针契约：switch / irq_save / irq_restore
│   ├── arch/
│   │   ├── mod.rs                架构 feature 单选 + 端口契约说明 + 中性 re-export
│   │   ├── armv7m/               Cortex-M4 端口（mod.rs / switch.rs / task.rs）
│   │   └── riscv32/              RV32IMAC 机器模式端口
│   └── platform/
│       ├── mod.rs                平台 feature 单选 + 公共访问器
│       ├── qemu_mps2_an386.rs    SysTick 25 MHz、200 Hz、半主机输出/时钟
│       └── qemu_virt_riscv32.rs  CLINT mtime 10 MHz、200 Hz、UART16550、syscon
├── docs/                         设计/实测记录（本目录）
├── KestrelOS_handover.md         交接文档（状态表随里程碑更新）
└── target/                       构建产物
```

依赖方向（严格单向）：

```text
bin ─▶ runtime ─▶ platform ─▶ arch ─▶ kernel ─▶ text
                      │          │
                      └──────────┴─▶ console（仅平台后端）
```

- `kernel` 需要 CPU 帮忙时（请求切换、关/开中断）只调用 `kernel::port` 中注册的**函数指针**，
  不知道实现者是谁（依赖倒置）。
- `arch` 可以调用 `kernel`（通知 tick、保存上下文后调用 `sched::on_context_saved`）。
- `kernel::tickstat`（K13）：节拍负载计量——ARM 在真实芯片上每次节拍处理记 `DWT_CYCCNT` 差值，`samples/max_cycles/overruns` 可读；`[profile.dev] opt-level=1` 让 debug 构建也能在 1 ms 内跑完一拍内核记账。
- 同步原语（`kernel::sync`）以 `static` 对象提供；自测套件现在注册 18 个静态任务（含 ARM 专属 `unpriv`/`unpriv_bad`）并用 `tasks::task_create` 再建任务（K5 起可自删除并复用槽位），ARM 37 条 / RISC-V 32 条断言；应用固件（`--app`）走 `src/tasks.rs` 的 FreeRTOS 风格 API，见 `docs/app-writing-guide.md`。
- `platform` 负责把端口钩子注册进 `kernel::port`，并提供时钟频率/重装值/控制台后端。
- `./run.sh --check` 机械扫描 `src/kernel/` 的架构/平台关键字（排除 `//!` 文档行）。

### 编译期单选（Cargo feature）

| feature | 作用 |
| --- | --- |
| `arch-armv7m`（默认） | Cortex-M 端口 + cortex-m/cortex-m-rt 依赖 |
| `arch-riscv32` | RV32 端口（零第三方依赖，自写启动/陷阱/串口） |
| `platform-qemu-mps2-an386`（默认） | 隐含 `arch-armv7m` |
| `platform-qemu-virt-riscv32` | 隐含 `arch-riscv32` |
| `lang-zh` / `lang-en` | 文本语言（互斥；不选即中文） |
| `selftest` | 固件启动即跑自测并自行退出；不选即常驻演示 |

同时启用两个架构或两个平台会被 `compile_error!` 拦截；每次构建只链接一个入口/向量表。

## 3. 任务模型

`Task`（TCB）静态驻留于 `TaskTable<MAX_TASKS=19>` 的槽位，`TaskStack` 静态分配。

| 字段 | 说明 |
| --- | --- |
| `id / name / priority` | 身份；优先级数值越大越高，固定不变 |
| `stack_lower / stack_upper` | 栈范围 `[lower, upper)`，用于边界诊断 |
| `context: AtomicUsize` | **不透明**上下文句柄，只有端口解释 |
| `state: AtomicU8` | `Dormant / Ready / Running / Blocked` |
| `wait_kind: AtomicU8` | `None / Delay / Send / Receive / Mutex / Notification`（决定谁能唤醒） |
| `wake_tick: AtomicU32` | 绝对截止 tick；0 表示无超时（无限等待） |
| `wake_reason: AtomicU8` | `None / Event / Timeout`，阻塞 API 恢复后读取并清零 |
| `slice: AtomicU32` | 当前时间片剩余 tick；`base_slice` 默认 2 |
| `effective_priority: AtomicU8` | 调度器实际比较的优先级 = max(基础优先级, 优先级继承提升)；初始等于 `priority` |
| `wait_owner: AtomicUsize` | 等待互斥锁时记录持有者下标（否则 `usize::MAX`），继承重算只依赖它 |

状态机：

```text
            首次被选中
 Dormant ─────────────▶ Running ──被更高优先级抢占──▶ Ready ──▶ Running
                         │  ▲
              block()    │  │ 事件唤醒 / 超时到期
                         ▼  │
                       Blocked
（yield：Running → Ready，但仍占用 CPU 直到切换边界）
```

## 4. 调度器不变量与算法（`kernel::sched`）

1. **`READY` 位图只记录 Ready 的任务；Running 的任务对应位必须为 0。**
2. `pick_next(prev)`：在所有 Ready 任务中取最高优先级；同优先级取从 `prev+1` 循环扫描
   遇到的第一个（轮转）。O(N)，N ≤ 8。
3. `on_context_saved(saved)`：
   - 保存 `saved` 到旧任务；
   - 旧任务若仍 `Running` → 置 `Ready` 并入位图（被抢占/时间片到期）；
   - 若已是 `Ready`（主动让出）→ 入位图；若 `Blocked` → 不入；
   - 选下一个：清其位、置 `Running`、重装时间片、更新 `CURRENT`，返回其上下文；
   - 可返回同一个上下文（当前任务仍最该跑），端口据此**不**计入真实切换。
4. `on_tick()`（时钟中断里）：扫描全部槽位唤醒到期超时者 → 当前任务时间片减一，
   到期时仅当存在同优先级就绪同伴才请求轮转 → 若有 Ready 任务优先级高于当前，请求抢占。
   返回 `bool`；端口决定何时真正进入切换边界。
5. 阻塞/唤醒/让出/延时都在 `port::critical` 内改状态；**请求切换在临界区外**，或由
   `port::critical` 最外层退出后延迟提交给端口钩子。

### 4.1 同步原语与优先级继承（`kernel::sync`，M7）

| 原语 | 语义 |
| --- | --- |
| `Semaphore::new(n)` / `try_take` / `take(Timeout)` / `give` | 计数通知；`give` 计数加一（饱和）并唤醒有效优先级最高的等待者；`take` 支持超时/永久/立即 |
| `Mutex::new()` / `lock` / `lock_timeout(Timeout)` / `try_lock` / `unlock` | 非递归共享锁（重复加锁 `fail_fast`）；K8 起可限时等待（`Err(Timeout)`，被定向移交优先于超时判定）；等待时对持有者做**优先级继承**；解锁**定向移交**给有效优先级最高的等待者 |
| `RecursiveMutex::new()` / `lock` / `lock_timeout` / `unlock` | 递归锁（K8）：同一任务可重复加锁、按层数解锁（`MAX_MUTEX_NESTING=8`，超限 `fail_fast`）；协议/继承/移交与 `Mutex` 共用 `MutexCore` |

- **有效优先级**：调度器所有比较（选下一个、抢占判断、同优先级轮转、等待者选择、时间片）
  统一使用 `effective_priority`。基础 `priority` 保持不变。
- **重算**：`sched::recompute_effective_priorities()` 从基础优先级出发，把所有
  `Blocked + WaitKind::Mutex` 任务的优先级沿 `wait_owner` 传播到持有者，迭代到不动点
  （最多 `MAX_TASKS` 轮）。因此链式继承自然成立。调用点：互斥锁阻塞、任意唤醒、解锁/移交。
  只在阻塞/唤醒边界发生（不在节拍中断里），复杂度 O(N²)，N ≤ 12。
- **定向移交**：解锁时在同一临界区把 `owner` 写成选中等待者、清其等待位并 `wake` 它；
  被唤醒者在 `lock()` 中看到 `owner == 自己` 直接认领返回。消除了"解锁后置空、等待者重新
  检查前被中间优先级任务抢走"的反转窗口，也避免把移交误判为递归加锁。
- **统一的无丢失唤醒模式**：队列、信号量、互斥锁都把"检查条件 + 登记等待位图 + 进入阻塞"
  放在**同一个 `port::critical`** 内；嵌套临界区只在最外层保存/恢复中断并提交挂起切换。
- 已知限制：`Mutex` 非递归（递归请用 `RecursiveMutex`）；仍**无**优先级天花板/死锁检测（KI-002 剩余；超时与递归已在 K8 落地）；继承只沿互斥锁等待链传播（不沿队列等待）；
  详见 `docs/logs/m7-sync-log.md` §7。

## 5. 内核 ↔ 端口契约（`kernel::port`）

```rust
kernel::port::install(switch: fn(), irq_save: fn() -> u32, irq_restore: fn(u32));
```

| 钩子 | Cortex-M 实现 | RISC-V 实现 |
| --- | --- | --- |
| `switch` | `SCB::set_pendsv()`（惰性，异常返回边界执行） | MIE=1 时 `ecall`（同步陷入）；MIE=0 时置挂起标志，由陷阱返回路径处理 |
| `irq_save/restore` | 读/写 `PRIMASK`（令牌化） | 读/写 `mstatus.MIE`（令牌化） |

`critical(f)`：保存中断状态 → 关中断 → 执行 `f` → 恢复状态；最外层退出时若临界区内有
挂起的切换请求才调用 `switch` 钩子。这保证切换永远不发生在中断被屏蔽的状态下。

## 6. 上下文格式（端口私有）

### Cortex-M4（`arch::armv7m`）
任务栈上每任务一张 16 字帧：软件保存 `R4–R11`（8 字）+ 硬件异常帧 `R0–R3,R12,LR,PC,xPSR`
（8 字）。`context` 指向 R4 槽。`PendSV` 裸汇编：`mrs r0, psp` → `stmdb r0!,{r4-r11}` →
`bl pendsv_switch` → `ldmia r0!,{r4-r11}` → `msr psp,r0` → `bx lr`。只有 `EXC_RETURN` bit2=1
（线程用 PSP）才切换；MSP 路径只计数。首次启动经 `SVC` 复位 PSP 后异常返回到任务入口。
入口捕获包装把 R4–R11 存入每任务独立的 `EntryRegs`，用于 M4 回归判据。

### RISC-V RV32（`arch::riscv32`，详见 `docs/riscv-port-log.md`）
机器模式；陷阱帧保存在任务自己的栈上，`context` 即帧基址；`mtvec` 指向裸汇编陷阱入口；
定时器中断与 `ecall` 都经 `sched::on_context_saved` 决定下一帧；`mret` 恢复。

## 7. 启动流程（`runtime::boot`）

1. 固件入口把 CPU 带入 Rust（Cortex-M：`cortex-m-rt` 复位序列；RISC-V：`_start` 设栈、清 bss）。
2. 打印横幅（平台名来自 `platform::ARCH_DESCRIPTION`）。
3. `platform::current::init()`：注册内核钩子 → 注入 tick 频率 → 配置优先级/定时器 → 使能。
4. M2 上电自检：平台提供宿主参考时钟（ARM 半主机）则比对 tick 周期；否则明确打印"跳过"。
5. `selftest::start()` 或 `demo::start()`：`runtime::spawn` 逐槽准备初始帧并注册为 Ready；
   `sched::start_first()` 选最高优先级就绪任务；`arch::task::start_first_task(ctx)` 永不返回。
6. 空闲任务（优先级 0，永远就绪）执行 `wfi`，保证任何时刻调度器都有可运行任务。

## 8. 验证矩阵与支持状态（诚实口径）

| 能力 | Cortex-M4 / QEMU mps2-an386 | RISC-V RV32 / QEMU virt |
| --- | --- | --- |
| 裸机启动 + 控制台输出 | 已验证（M1） | 已验证（M1 等价；UART16550 + syscon 退出） |
| 节拍源 + 内核时间语义 | 已验证（M2，200 Hz；宿主时钟交叉校验） | 已验证（200 Hz，CLINT `mtime` 10 MHz；无宿主参考时钟，跳过数值比对） |
| 静态任务栈/PSP/R4–R11 基线 | 已验证（M3/M4） | 已验证（静态栈 + 陷阱帧初始上下文 + `mret` 进入任务；无 PSP/R4–R11 概念） |
| 固定优先级抢占、阻塞/唤醒、延时/超时、同优先级时间片 | 已验证（`docs/logs/m5-m6-log.md`，14/14） | **已验证**（同一份 `src/selftest.rs`，debug + release 均 14/14，退出码 0；见 `docs/riscv-port-log.md`） |
| 有界异步 IPC（try/阻塞/超时/close/ISR 节拍事件/优先级唤醒） | 已验证（同上） | **已验证**（同上，同一套断言） |
| 异步日志服务（驱动任务雏形） | 演示固件已验证可运行 | 演示固件已验证可运行（见端口记录） |
| 同步原语（计数信号量、优先级继承互斥锁、定向移交、有效优先级重算、**链式继承 A→B→C**） | **已验证**（`docs/logs/m7-sync-log.md`；链式用例 `sync.mutex_chained_*`；当时 25/25） | **已验证**（当时：同一套断言 23/23，debug/release/英文均通过） |
| 真实硬件（STM32H743 / STM32F407 已实现；STM32F405、雅特力、真实 RISC-V 板未实现） | **部分验证**（当时 M6 时点）：两块板的应用/演示固件实机跑通；STM32F407 release 自测 25/25；实机 debug 自测停滞（KI-031）；当前见 `STATUS.md`；见 `docs/stm32h743-port-log.md`、`docs/stm32f407-port-log.md` | **未验证**（RISC-V 只在 QEMU） |
| FPU 上下文 | 未实现（目标未开 FPU；任务不得用浮点） | 未实现（无 F 扩展目标） |
| MPU / PMP（硬件护栏 + 越权捕获） | **部分实现**：实测 8 个区域（`MPU_TYPE=0x800`），MPU 默认开启（`PRIVDEFENA`），`arm_no_access_guard` + `MemoryManagement` 已负向实测（`./run.sh --neg mpu-guard`）；**非特权任务违规 → 终止该任务、调度器继续**（`m7.fault_terminates_unprivileged_task`）；特权/内核故障仍停机 | **部分实现**：`arch::riscv32::pmp` 的**锁定** NAPOT 条目（16 条，QEMU virt）+ `access fault` 分类（`mcause∈{1,5,7}`、`mtval`）已负向实测；**全程 M 模式、锁定不可撤、无按任务区域** |
| 用户态（ARM `nPRIV` / RISC-V U 模式）、系统调用门、权限句柄、按任务隔离 | **部分实现**：`Task::unprivileged` + PendSV 切 `CONTROL.nPRIV` + `SVCall` 门（`SYS_YIELD/SYS_EXIT/SYS_REPORT`，无指针参数）；自测 `m7.unprivileged_task_syscalls`（当时 23/23）、变异可判别；**无按任务动态区域、无通用 syscall、退出不清锁、故障仍停机**（KI-001） | 未实现（仅 M 模式，KI-001） |
| x86-64 / LoongArch / MIPS 端口 | 未实现 | 未实现 |
| 多核 SMP、动态加载、POSIX | 明确不在当前范围 | 同左 |

## 9. 常用命令

```bash
./run.sh --check --selftest            # ARM：纯度检查 + 自测（退出码 0 = 全部通过）
./run.sh --timeout 4                   # ARM：常驻演示跑 4 秒
./run.sh --release --selftest          # ARM：release 自测
./run.sh --lang en --selftest          # ARM：英文自测
./run.sh --arch riscv --selftest       # RISC-V：自测（同一份 src/selftest.rs）
./run.sh --arch riscv --timeout 4      # RISC-V：常驻演示
```
