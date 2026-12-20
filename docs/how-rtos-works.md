# RTOS 是怎么跑起来的 —— 以 Kestrel 为实例的通读指南

> **2026-12-18 状态注记**：本文写成时项目完成到 M3（M4 尚为设计）。此后 M4（PendSV 切换）、
> M5（固定优先级抢占）、M6（有界 IPC）均已在 Cortex-M4/QEMU 上验证，RISC-V RV32/QEMU virt
> 第二 ISA 端口也已用同一份内核与自测源码通过；2026-12-18 第二轮加入同步原语后为 20/20，第三轮加入链式继承用例后为 **22/22**。阅读本文时请把 §4/§5 当作"原理讲解"，
> 实际 API/行为/状态以 `docs/architecture.md`、`docs/logs/m5-m6-log.md`、`docs/ipc.md`、
> `docs/riscv-port-log.md` 与源码注释为准；§10 已更新为当前边界。

> 目的：让你在**读自己的代码**时能回答"此刻 CPU 在干什么、栈上有哪些字、下一条指令为什么是它"。
> 不是 ISA 手册的替代品，而是一张把这些细节串起来的地图。
>
> 对应代码状态：M1/M2/M3 已实现并验证（QEMU `mps2-an386`，Cortex-M4）。
> 文中标注 **【已实现】** 的部分都能在运行输出里找到证据；标注 **【M4/M5 设计】** 的部分是
> 下一步要写的东西，写成了伪代码/骨架，避免你在没有地图的情况下动汇编。

---

## 0. 先把 RTOS 压缩成一句话

> **RTOS = 一个"保存现场 → 决定下一个跑谁 → 恢复现场"的循环，加上一个能定时打断你的硬件。**

CPU 本身只会做一件事：从 PC 取指、执行、PC 前进。它**不知道**什么叫"任务"。
所谓多任务，只是有人在某个时刻把 CPU 的寄存器（尤其是 PC 和 SP）换成了另一组值。
那一组值就是**上下文（context）**。

所以写 OS 的全部难点可以拆成四问：

| 问题 | 谁负责 | 本项目落点 |
| --- | --- | --- |
| 1. 上下文存在哪、长什么样？ | 架构层 | [src/arch/armv7m/task.rs](../src/arch/armv7m/task.rs) |
| 2. 什么时候换？ | 架构层（异常） + 内核（决策） | [SysTick](../src/arch/armv7m/mod.rs#L273) + `request_reschedule` |
| 3. 换谁？ | 内核 | `kernel::task`（M3 只有一个），M5 加就绪队列 |
| 4. 换的瞬间怎么不把 CPU 弄坏？ | 架构层 | PendSV + `EXC_RETURN` |

**先记住这张表。** 后面所有细节都是它的展开。

---

## 1. 硬件免费送的三件礼物

Cortex-M 把 OS 最脏的三件事做进了硅片里。理解它们，M4 的切换代码就只有 10 行。

### 1.1 双栈：MSP 与 PSP

Cortex-M 有两个栈指针：

| 指针 | 谁用 | 说明 |
| --- | --- | --- |
| **MSP**（Main SP） | 复位后默认；**所有 Handler（异常/中断）永远用 MSP** | 内核栈 |
| **PSP**（Process SP） | 特权或非特权**线程模式**可选使用 | 任务栈 |

用 `CONTROL.SPSEL`（bit1）切换线程模式用哪个：

```text
CONTROL = 0b10  →  nPRIV=0（仍特权）、SPSEL=1（线程模式用 PSP）
```

【已实现】本项目在 [enter_first_task](../src/arch/armv7m/task.rs#L469) 里就是写这个值：

```asm
msr psp, r0
movs r1, #2
msr control, r1
isb
```

**为什么双栈是 OS 的地基**：中断进来时硬件用 MSP，所以**中断永远不会写坏任务的栈**。
这意味着任务栈的大小只由任务自己决定，中断嵌套深度由 MSP（内核栈）吸收 —— 两件事解耦了。

> 反例：某些 8 位 MCU 只有一条栈，中断和任务抢同一块内存，栈大小的估算就变成"最坏情况下
> 任务深调用 + 中断嵌套"，极难标定。Cortex-M 帮你省掉了这一课。

### 1.2 异常的"自动压栈 / 自动出栈"

当任何异常（包括 SysTick、PendSV、SVC）发生，或线程被中断打断时，硬件自动把这 8 个字
压到**被打断时正在用的那个栈**上：

```text
高地址  xPSR
        PC      ← 被打断的下一条指令
        LR
        R12
        R3
        R2
        R1
低地址  R0      ← 压完后 SP 指向这里
```

异常返回（`bx lr`，且 `lr` 是 `EXC_RETURN`）时，硬件**精确地**把它们弹回去。

这就是为什么"启动一个从未运行过的任务"= "在它的栈上伪造这 8 个字，然后假装异常返回"。
【已实现】[TaskStack::prepare](../src/arch/armv7m/task.rs#L221) 就是在做这件事。

**只保存 8 个字**是硬件偷懒的结果：R4–R11 是"被调用者保存"寄存器，编译器保证跨函数调用
它们会被保存，所以 CPU 认为中断只需保存"被调用者可能改坏而无人负责"的那部分。
**但任务切换不是函数调用** —— 另一个任务会用同一批 R4–R11，没人替你保存。这就是 M4 的全部内容。

### 1.3 `EXC_RETURN`：一个值编码了"从哪个栈、回到哪种模式、有没有 FPU 帧"

从异常返回时，`lr` 里不是地址，而是一个特殊值：

| 值 | 含义 | 用哪个栈 | 典型场景 |
| --- | --- | --- | --- |
| `0xFFFFFFF1` | 返回 Handler 模式 | MSP | PendSV 嵌套在其他异常里 |
| `0xFFFFFFF9` | 返回线程模式 | MSP | 还没切到 PSP 时被打断 |
| `0xFFFFFFFD` | 返回线程模式 | **PSP** | 任务被抢占 ← 绝大多数量 |
| `0xFFFFFFE1/F9/ED` | 同上三档，但带 **FPU 扩展帧**（17 个字） | 对应栈 | 用过浮点指令之后 |

差 **bit4** 就是浮点帧；差 bit3/bit2 是模式与栈的选择。

**致命陷阱**（本项目 M3 真踩过）：`EXC_RETURN` **只在 Handler 模式**被识别为异常返回。
在线程模式里 `bx 0xFFFFFFFD` 是普通分支，目标地址去掉 bit0 得 `0xFFFF_FFFC`，
取指立刻 Prefetch Abort（`CFSR.IACCVIOL`）。

> **口诀：异常返回不是"跳到某个魔法值"，而是"在异常上下文里执行 `bx lr`"。**
> 所以任何"第一次进入任务"都必须先制造一次异常（本项目借 `svc 0`）。

---

## 2. 从复位到 task0 跑起来 —— 逐帧慢放

这一节把 [src/main.rs](../src/bin/arm.rs) 的启动路径按 CPU 视角重播一遍。每一步都标了
"此刻 SP 指向哪、CONTROL 是什么值"。

### 2.1 上电：硬件只做两件事

```text
MSP ← *(0x0000_0000)     ; = _stack_start & 0xFFFFFFF8 = 0x2040_0000（4 MiB RAM 顶端）
PC  ← *(0x0000_0004)     ; = Reset
模式 = Handler（特权）
```

【已实现】向量表由 `link.x` 放在 FLASH 起始（`memory.x` 让 FLASH 从 0x0 开始）。
`llvm-objdump -s -j .vector_table` 看到的前 64 字节就是它。

### 2.2 `Reset`（`cortex-m-rt` 提供，不是我们的代码）

```text
bl __pre_init      ; 默认空（可用来关看门狗，必须在 RAM 初始化前）
.bss 清零          ; 循环 stm r0!, {r2=0}
.data 拷贝         ; ldm/stm 从 __sidata 复制到 __sdata
（仅 -eabihf 目标）置 SCB.CPACR 开 FPU
bl main            ; ← 我们的 #[entry]
udf #0             ; main 若返回则炸
```

**要点**：`.bss` 清零发生在这里。所以 `static TASK0_STACK: TaskStack = TaskStack::new()`
（全 0，无初始化数据）在 `main` 里看到时已经是干净的 —— 但 `prepare()` 仍会重新填图案，
因为它需要"哨兵 + 水位图案"，而不只是 0。

**要点 2**：本目标 `thumbv7em-none-eabi` **不是** `-eabihf`，CPACR 从未置位。
所以任务里执行任何浮点指令 = `UsageFault`。这不是 bug，是与"FPU 上下文未实现"配套的
安全默认值。换成 `-eabihf` 之前，必须先写好扩展帧保存。

### 2.3 `main`：装配（MSP、线程模式、仍无中断）

```rust
platform::current::init();   // take → 注入 hz → 优先级 → 启动 SysTick
```

四步顺序**不可换**，每一步的理由都在 [platform::init 的文档](../src/platform/qemu_mps2_an386.rs#L178) 里。
返回时 `CONTROL = 0`（线程模式、特权、用 MSP），SysTick 已每 5 ms 置一次 `PENDSVSET`。

### 2.4 `prepare()`：在任务栈上伪造一个"刚被中断"的现场

从下往上看这块栈内存（写作时 `TASK_STACK_WORDS = 512`，即 2 KiB；2026-12-18 已因自测编排者真实栈溢出提升为 1024 字 = 4 KiB，布局原理不变）：

```text
upper_bound(0x...828，8 字节对齐)
  ┌──────────────────────────┐
  │ xPSR = 0x0100_0000       │ bit24 T=1，Thumb。为 0 → INVSTATE UsageFault
  │ PC   = task_entry | 1    │ bit0=1 是 Thumb 位；函数指针本来就带，但显式置位
  │ LR   = task_exit_trap    │ 入口若 return 会 panic，而不是跳 0 地址
  │ R12  = 0                 │
  │ R3   = 0                 │
  │ R2   = 0                 │
  │ R1   = 0                 │
  │ R0   = 0                 │ ← prepare() 返回的 sp 就指向这里（= upper - 32）
  ├──────────────────────────┤
  │ 0xC0FF_EE00 ...          │ 填充图案：事后扫"哪里不再是图案"= 历史最高水位
  │ ...                      │
  ├──────────────────────────┤
  │ 0xDEAD_BEEF              │ 栈底哨兵（必须在填图案之后写）
  └──────────────────────────┘ lower_bound（#[repr(align(8))]）
```

三个自检在 `debug_assert` 里：`sp % 8 == 0`、`sp + 32 == upper`、`sp >= lower`。

> **为什么一定要真的走一次异常返回，而不是直接 `bx task_entry`？**
> 直接跳也能跑，但那样就绕过了帧格式校验。走异常返回时，字段顺序错一位，PC 或 xPSR
> 立刻是垃圾值 → 立刻 HardFault。"任务能跑起来"本身就是"帧格式正确"的证明。

### 2.5 `start_first_task`：唯一不可逆的一步

```text
FIRST_STACK_POINTER.store(sp)      ; 外层 Rust：naked 函数里连 store 都不能写
enter_first_task(sp):
  msr psp, r0        ; SP 视角：PSP = upper-32，但线程模式此刻仍用 MSP
  movs r1, #2
  msr control, r1    ; ← 从这条起，线程模式的栈变成 PSP
  isb
  svc 0              ; → Handler 模式；硬件把当前线程现场压到 PSP-32（安全，见下）
```

### 2.6 `SVCall`：改写 PSP，然后"异常返回"到从未被调用过的函数

```text
SVCall（Handler 模式，MSP）:
  push {r7, lr}                  ; lr = EXC_RETURN = 0xFFFF_FFFD
  bl   <impl>                    ; psp::write(FIRST_STACK_POINTER)
  pop  {r7, pc}                  ; pc ← 0xFFFF_FFFD → 硬件解释为异常返回
                                 ; 于是从 PSP 弹 8 字：PC = task_entry, xPSR.T = 1
```

此刻状态：**线程模式、特权、SP = PSP 指向任务栈、PC = task_entry**。
`main` 的栈帧还躺在 MSP 上，但再也没有任何路径回到它。

**为什么 `msr control` 到 `svc` 之间不需要关中断**：
若 SysTick 恰好在此窗口到来，硬件把线程现场压到 `PSP - 32`（任务栈里、初始帧下方），
返回后 PSP 复原，`svc` 继续执行。Handler 本身用 MSP，不受影响。窗口安全。

> 什么时候**必须**关中断？当你要改"PSP 的值 + 当前任务身份"这对状态，而另一个上下文
> 可能看到它们不一致时。M4 的 PendSV 通过"异常不可再入"天然获得了这个保护。

### 2.7 稳态：任务在 PSP 上跑，中断在 MSP 上进

```text
task_entry (PSP)
  loop {
    wfi()                     ; 睡眠等中断
    → SysTick (MSP) → on_tick() → ticks+=1 → set_pendsv()
    → PendSV  (MSP) → 【M3】只 fetch_add 计数，什么都不切
  }
```

【已实现】运行输出的 `tick ≈ pendsv` 持续增长，就是这条链路的证据。
`MSP(0x203ff...)` 与 `PSP(0x20000...)` 分处两段，是双栈真的分开的证据。

---

## 3. 时间怎么变成调度

### 3.1 三层的分工

```text
硬件 SysTick ──中断──> arch::armv7m::SysTick()   （只做两件机械动作）
                          │
                          ├─ kernel::time::on_tick()      语义：时间前进 1 tick
                          └─ arch::request_reschedule()   语义：请在不安全边界之后再调度
                                     │
                                     └─ SCB::set_pendsv()  （实现细节，内核不知道）
```

内核**只知道**"时间前进了"和"请重调度"，不知道 SysTick、PendSV、NVIC 的存在。
这就是 [kernel 模块](../src/kernel/mod.rs) 里那条 `grep` 检查要守的边界。

### 3.2 为什么调度决策不立刻、不在这里做

SysTick handler 可能嵌套在别的中断里。若在此直接切任务，会"把当前中断的返回路径和新任务的
进入路径搅在一起"，`EXC_RETURN` 与栈帧极易错。正确做法是**挂起一个最低优先级的异常**
（PendSV），等所有中断都退完、只剩线程模式时，CPU 才进 PendSV —— 那时栈状态干净。

**这就是 PendSV 必须最低优先级的原因**，不是为了"礼貌"，而是为了获得
"切换只在安全边界发生"的语义。

---

## 4. M4：上下文切换到底在保存什么 【设计】

### 4.1 任务 A → B 的完整数据流

假设 A 正在跑，SysTick 打断它，PendSV 随后执行。

**第一步：硬件已经替我们保存了 8 个字**

```text
A 的栈（PSP 指向）：
  ┌──────────┐
  │ xPSR     │  硬件入栈
  │ PC       │
  │ LR       │
  │ R12      │
  │ R3       │
  │ R2       │
  │ R1       │
  │ R0       │ ← 此时 PSP 在这里
  ├──────────┤
  │ A 更早用过的栈内容 …
```

**第二步：PendSV 手动补 R4–R11（这是唯一的"手写"部分）**

```text
  ┌──────────┐
  │ R11      │
  │ R10      │
  │ R9       │  手动 stmdb
  │ R8       │
  │ R7       │
  │ R6       │
  │ R5       │
  │ R4       │ ← PSP 现在的值就是 A 的"上下文句柄"
  ├──────────┤
  │ xPSR … R0│  硬件入栈
  └──────────┘
```

**注意顺序**：硬件先压 8 字，我们后压 R4–R11。所以
`A 的 context = 指向 R4 的那个地址`，恢复时要先 `ldmia` 出 R4–R11，再让硬件弹剩下 8 字。

> **一致性陷阱（最容易漏）**：`prepare()` 构造初始帧时只写了 8 个字。一旦 PendSV 开始
> 保存 R4–R11，**新任务的初始帧必须同时预置 R4–R11 的 8 个槽位**，且 `context()` 要指向
> R4 而不是 R0。否则新任务第一次被恢复时，`ldmia` 会读到栈里随机的填充图案
> （`0xC0FF_EE00`），R4–R11 变成垃圾 —— 而 R0–R3/PC 都是对的，**它能跑起来，只是行为诡异**。
> 这类错误极难查。

### 4.2 PendSV 骨架

```rust
// arch/armv7m/switch.rs（M4 新建）
#[unsafe(naked)]
#[no_mangle]
pub unsafe extern "C" fn PendSV() {
    naked_asm!(
        // r0 ← 被抢占任务当前的 PSP（硬件在异常入口把它留在这里没动）
        "mrs r0, psp\n",
        // 把这 8 个寄存器压到任务栈上，r0 随之下移 32 字节
        // 注意：stmdb 是"先减后存"，所以 r0 最终指向 R4（最低地址）
        "stmdb r0!, {{r4-r11}}\n",
        // 保存 r3 与 lr 到 MSP：bl 会把 lr 改成返回地址，而 lr 里原本正是
        // EXC_RETURN，丢了这个值就没法返回线程模式；r3 是调用者保存寄存器，
        // 跨 bl 不可依赖（这里保留它只是为了将来能把"要存哪个 TCB"一起传下去）。
        // 用 push/pop 默认操作 MSP，不会碰 r0 指向的任务栈。
        "push {{r3, lr}}\n",
        "bl   schedule_next\n",   // Rust: extern "C" fn(psp: u32) -> u32
        "pop  {{r3, lr}}\n",
        // 新任务的 context → 恢复 R4–R11，PSP 上移到硬件帧起点
        "ldmia r0!, {{r4-r11}}\n",
        "msr psp, r0\n",
        // lr 里的 EXC_RETURN 决定硬件回到线程模式、从 PSP 弹剩下的 8 字
        "bx  lr\n",
    )
}
```

Rust 侧只负责决策，不碰任何寄存器：

```rust
#[no_mangle]
extern "C" fn schedule_next(psp: u32) -> u32 {
    let prev = CURRENT;                    // 当前任务
    prev.set_context(psp);                 // 记账：存档
    let next = pick_highest_ready();       // 决策（M5：就绪队列位图）
    next.context()                         // 交给汇编去恢复
}
```

**为什么要 `push {r3, lr}`**：`bl` 会覆盖 `lr`，而 `lr` 里正是 `EXC_RETURN`；r3 用来
告诉 Rust 侧"把存档写到哪个任务的 TCB"（也可以省掉 r3，让 Rust 侧自己读全局 CURRENT）。
压栈用 MSP 是因为此刻 PSP 已被"借用"为任务栈、不能乱动。

> **符号覆盖尚未验证**：`#[exception] fn PendSV()` 覆盖 `link.x` 的
> `PROVIDE(PendSV = DefaultHandler)` 已在 M3 实测有效；但"把 `PendSV` 直接写成
> `#[no_mangle] extern "C"` 裸符号"这一条**没有在 QEMU 上验证过**。
> 保底方案是保留 `#[exception] fn PendSV()` 作为普通 Rust 函数，在它内部调用一个
> naked 的 `pendsv_switch()`；代价是多一层正常的函数调用（handler 用 MSP，安全）。
> 第一次改的时候用 objdump 确认 `PendSV` 符号地址指向的确实是你的裸汇编。

### 4.3 不能只处理 `0xFFFFFFFD`

- 若 PendSV 是在**另一个异常内部**被触发的 → `EXC_RETURN = 0xFFFFFFF1`（返回 Handler）；
- 若被打断的线程还在用 MSP（启动早期） → `0xFFFFFFF9`；
- 若任务用过浮点 → `0xFFFFFFE1`（bit4=0），硬件帧是 **17 个字**。

**M4 最小安全做法**：先只支持 `0xFFFFFFFD`，但在 PendSV 入口显式检查
`(lr & 0xF) == 0xD`，不匹配就 panic。**明确失败 > 静默错位。**
FPU 帧的完整支持建议推迟到 M5 之后单独一个里程碑，因为 lazy stacking 会让
"栈上到底有没有扩展帧"变成运行期状态。

### 4.4 怎么验证"真的切了"

不要用"日志交错"当判据（打印是慢操作，交错很容易伪造）。可靠判据：

1. 两个任务的 PSP 在切换后**互为对方上次的值**（打印出来对着看）；
2. 各自的局部变量地址始终落在自己的栈区间内；
3. 各自的独立计数器单调递增，且**不共享**寄存器残值（比如每个任务维护一个
   `r4` 风格的长生命周期值 —— 用 `static mut` 不行，要在函数内保持跨越 `wfi` 的变量）；
4. 一次切换前后 dump 两个栈的顶部 16 字，人工核对帧布局。

---

## 5. M5：调度器本体 【设计】

### 5.1 最小可用结构

```text
就绪位图 ready_bitmap: u32          // bit N = 优先级 N 有就绪任务
每个优先级一个单链表/静态数组槽位   // 同优先级轮转用
当前任务 current: &'static Task
```

`pick_highest_ready()` = `31 - ready_bitmap.leading_zeros()`，**O(1)，无循环，可预测**。
这正是"硬实时"要求的东西：调度决策的执行时间是常数。

### 5.2 任务状态机

```text
        create
  Dormant ──→ Ready ⇄ Running
                 │        │
                 │        └─ 阻塞/延时 → Blocked ──超时或事件──→ Ready
                 └─────────────── 删除 ──────────→ Terminated
```

**每条边都要回答两个问题**：谁改状态？改完要不要 `request_reschedule()`？
经验规则：**任何让"最高优先级就绪任务"变了的操作，都必须请求重调度。**

### 5.3 Tick 要做的事（顺序很重要）

```rust
fn SysTick() {
    time::on_tick();
    let expired = kernel::timeouts::advance();      // 哪些延时到期 → 置 Ready
    if current_should_be_preempted() || expired {
        request_reschedule();
    }
}
```

不要在 `advance()` 里直接切任务；不要在里面打印；保持常数时间或明确的 O(log n)/O(1)。

### 5.4 阻塞/唤醒的最小实现

- `Blocked` 任务不在就绪位图里；
- 延时用"有序链表 / 时间轮"（单人项目建议简化为按 tick 排序的静态数组）；
- **唤醒 = 置 Ready + 请求重调度**，由 tick 或 IPC 触发；
- 每个等待都必须有超时路径，否则一次丢事件会让任务永久失踪。

---

## 6. 故障对照表（把调试时间从小时降到分钟）

| 症状 | 大概率根因 | 怎么确认 |
| --- | --- | --- |
| 停在 `M3: SWITCHING TO PSP` 之后，`-d int` 显示 Prefetch Abort @ `0xfffffffc`、`IACCVIOL` | 在线程模式 `bx EXC_RETURN` | 必须借 `svc` 进 Handler |
| `BusFault` `BFSR.STKERR` | `svc` 前没装 PSP（或装错） | `msr psp, r0` 必须是第一条 |
| 一启动就 HardFault，栈内容看着都对 | `xPSR.T = 0` | 检查初始帧最后一个字是不是 `0x0100_0000` |
| 任务能跑但 `local in stack: false` | PSP 指向了别处 / TCB 栈范围传错 | 对比 `psp` 与 `stack range` |
| 中断后卡死、日志停止 | 某个异常落到了 `DefaultHandler`（死循环） | objdump 向量表，看目标地址；`#[exception]` 名字拼错 |
| tick 不增长 | SysTick 没启动 / 优先级被屏蔽 / `PRIMASK=1` | 读 `SysTick.CTRL`、`SCB.ICSR` |
| 切换后任务行为诡异但 PC 正确 | R4–R11 初值没预置（见 §4.1 的一致性陷阱） | dump 新任务栈顶 16 字 |
| 时间整体偏 N 倍 | 时钟频率常量错（真片 vs QEMU） | 用外部 trace 或已知延时测 |
| 打印到一半卡死 | 任务栈太小 / `hprintln!` 深调用 | 看 `high_water_words()` 是否贴近上限 |

**调试命令**（QEMU）：

```bash
# 异常进出、EXC_RETURN、故障寄存器
qemu-system-arm -M mps2-an386 -cpu cortex-m4 -nographic -monitor none \
  -semihosting-config enable=on,target=native \
  -d int,guest_errors -D /tmp/qemu-int.log \
  -kernel target/thumbv7em-none-eabi/debug/KestrelOS

# 看定时器事件频率（区分"配置错"与"仿真器交付限制"）
qemu-system-arm ... -trace enable=systick_timer_tick

# 反汇编自己的函数，确认裸汇编没被改动
llvm-objdump -d --no-show-raw-insn target/thumbv7em-none-eabi/debug/KestrelOS \
  | awk '/<enter_first_task>:/,/^$/'
```

---

## 7. 自己动手的顺序（每步都能独立验收）

> 单人开发的核心纪律：**一次只加一个能被观测否证的东西。**

| 步骤 | 改什么 | 验收判据 | 不许做的事 |
| --- | --- | --- | --- |
| 1 | `prepare()` 增加 R4–R11 槽位，`context()` 改为指向 R4 | 单任务仍正常跑；打印 context 比之前低 32 字节 | 不要同时动 PendSV |
| 2 | 增加 `CURRENT: AtomicUsize`，PendSV 里保存/恢复同一个任务 | tick 继续涨；**PSP 每次切换后小幅移动但收敛** | 不要引入第二个任务 |
| 3 | 加空闲任务（优先级最低，只 `wfi`） | 两个任务交替：task0 日志出现，空闲时 PSP 不同 | 不要做优先级 |
| 4 | 加就绪位图 + 优先级 | 高优先级任务持续抢占低优先级；打印切换次数 | 不要做阻塞 |
| 5 | 加 `delay(n)` → Blocked | 阻塞期间 PSP 落在空闲任务区间 | 不要做 IPC |
| 6 | 加固定容量消息队列（非阻塞 `try_send/try_receive`） | 满/空返回明确错误 | 不要在 ISR 里阻塞 |

每一步做完：`./run.sh --check` + 跑 5 秒看日志 + 记下"已知限制"。

---

## 8. 写 OS 时反复要问自己的四个问题

1. **这块内存谁在写？** 线程？中断？两者都可能？
   → 两者都可能时，要么用原子量（单字），要么关中断当临界区，要么证明不可能并发。
2. **这条路径的最坏执行时间是多少？** 中断里禁止无界循环、禁止遍历链表、禁止等待。
3. **如果我在这里被任何中断打断，会发生什么？**
   → 这就是"临界区在哪"的定义方式，比事后加锁可靠。
4. **失败了怎么被观测到？** 每个新机制都要配一个可打印的计数器或断言。
   `PENDSV_ENTERED` 就是这个原则的样板。

---

## 9. 名词速查

| 名词 | 一句话 |
| --- | --- |
| **上下文** | 一组寄存器值（本项目中 = 指向任务栈上保存帧的 SP） |
| **TCB** | 任务的账本：身份、状态、栈范围、上下文句柄 |
| **PSP / MSP** | 任务栈指针 / 内核（异常）栈指针 |
| **EXC_RETURN** | 异常返回时 `lr` 里的编码值，告诉硬件回哪个栈、哪种模式 |
| **PendSV** | 最低优先级的"可挂起"异常，用来推迟上下文切换 |
| **SysTick** | Cortex-M 内置的 24 位递减定时器，本项目用作 tick 源 |
| **tick** | 一次时钟中断代表的时间单位；本项目 200 Hz = 5 ms |
| **抢占** | 高优先级任务就绪时立即打断低优先级任务 |
| **上下文切换** | 保存当前上下文 + 恢复另一个上下文的那段代码 |
| **临界区** | 不允许被中断/抢占打断的一段代码 |
| **就绪位图** | 用 u32 的每一位表示某优先级是否有就绪任务，`clz` 取最高优先级 |
| **FPU 扩展帧** | 用过浮点后硬件入栈从 8 字变 17 字，`EXC_RETURN` bit4 = 0 |

---

## 10. 本项目当前的真实边界（别记错；2026-12-18 更新）

> 历史说明：本文 §4、§5 成文于 M4 之前，那时 PendSV 切换与调度器还是【设计】。现在它们
> **已经实现并通过 QEMU 自测**（M4 轮转 → M5 固定优先级抢占 + 阻塞/超时/时间片 →
> M6 有界异步 IPC → 第二 ISA RISC-V 端口）。下文描述的原理仍然成立，具体实现以源码与
> `docs/architecture.md`、`docs/logs/m5-m6-log.md`、`docs/ipc.md`、`docs/riscv-port-log.md` 为准。

**已验证（QEMU 仿真）**

- Cortex-M4 / QEMU mps2-an386：裸机启动（M1）、SysTick 200 Hz + 宿主时钟交叉校验（M2）、
  静态任务栈与 PSP 双栈（M3）、PendSV 保存/恢复 R4–R11 与多任务轮转（M4）；
- Cortex-M4：固定优先级抢占调度、阻塞/唤醒、延时与超时、同优先级时间片轮转（M5，自测通过）；
- Cortex-M4：固定容量异步消息队列、try/阻塞/超时/close、ISR 节拍事件、优先级唤醒（M6，同上）；
- 两个 ISA：计数信号量与带优先级继承的互斥锁（M7 同步原语；含链式继承用例，现 22/22，见 `docs/logs/m7-sync-log.md`）；
- RISC-V RV32IMAC / QEMU virt：同一份内核与同一套自测的结果见 `docs/riscv-port-log.md`。

**仍未实现 / 未验证**

- 任何真实硬件（STM32F405/H743、雅特力、真实 RISC-V 板）上的端口、时序与功耗；
- FPU 上下文、MPU/MMU 保护、用户态/系统调用、权限与句柄对象、互斥锁/优先级继承；
- x86-64 / LoongArch / MIPS 端口、多核 SMP、动态加载；
- 真实硬件上的 WCET/中断延迟等硬实时指标测量（见 `docs/realtime.md`）。

**下一步**：见交接文档 §14 与各 `docs/*.md`。仍然坚持：每次一类改动，一条可复制的验收命令。
