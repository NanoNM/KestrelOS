# 步骤 3：多任务轮转（task0 / task1 / idle）

> 目标：让上下文切换变成真的"换人"。三个任务、三个栈、三份捕获缓冲区，
> 由 PendSV 每 tick 轮转一次。

## 1. 加了什么

| 位置 | 改动 |
| --- | --- |
| `kernel/task.rs` | 新增 `TaskTable<N>`（N 个 `TaskSlot` 的静态数组） |
| `kernel/sched.rs` | **新文件**：`MAX_TASKS`、`CURRENT`、`COUNT`、`register`、`on_context_saved`、`pick_next` |
| `arch/armv7m/switch.rs` | **新文件**：PendSV 裸汇编 + `pendsv_switch` |
| `arch/armv7m/mod.rs` | 删除旧的占位 `PendSV`，`pendsv_entered_count()` 转发到 `switch` |
| `main.rs` | 三个栈、三份 `EntryRegs`、三个入口、`task_body` 公共实现 |
| `text/*` | 新增 `TaskCount` / `SwitchStats` / `RestoreOk` / `FramePointers` / `SignatureOk`；`TaskReport` 增加 `task` 与 `switches` 字段 |

## 2. `TaskTable<N>`：为什么用 const 泛型

```rust
pub struct TaskTable<const N: usize> {
    slots: [TaskSlot; N],
}
```

表长度是**调度器策略参数**（"最多几个任务"），不是 TCB 模块的实现细节。
用 const 泛型让调用方决定，`kernel::task` 不需要知道那个数字，也不需要为了
改上限而修改类型定义。

初始化用 `[const { TaskSlot::empty() }; N]` —— `TaskSlot::empty()` 是 `const fn`，
但在数组重复表达式里需要 `const {}` 块才能在内联 const 上下文中求值。

## 3. `EntryRegs` 必须每任务一份

步骤 1 里它还是全局单例。这一步必须拆开，理由是**验证的正确性**：

```text
task0 入口：stmia r1!, {r4-r11}  → 写入 ENTRY_REGS0
task1 入口：stmia r1!, {r4-r11}  → 写入 ENTRY_REGS1
```

若共用一块，`task0` 之后读到的会是 `task1` 留下的值。而两者的初值本来就相同，
**所以这个 bug 不会立刻暴露** —— 它会安静地让验证变成假阳性，直到某个任务的
初值不同（比如 M5 支持带参数的入口）才突然失败。

`prepare()` 因此多了一个参数：

```rust
pub fn prepare(
    &'static self,
    entry: extern "C" fn() -> !,
    regs: &'static EntryRegs,
) -> InitialStack
```

`regs.as_ptr()` 被写进初始硬件帧的 **R1**；`task_entry_capture` 用 `stmia r1!`
直接写这个地址。**没有全局静态量参与**，所以"哪个任务写哪块"由 `prepare` 的
参数在编译期就定死。

## 4. 三个任务的入口为什么不能带参数

入口是从异常返回"跳"进去的，没有调用者，也就没有参数传递。`prepare()` 能塞进
寄存器的两个位置已被占用：

| 寄存器 | 用途 |
| --- | --- |
| R0 | 真正的任务入口（`bx r0`） |
| R1 | 该任务的 `EntryRegs` 地址（`stmia r1!`） |

所以区分身份只能靠"每个任务有自己的入口函数"：

```rust
extern "C" fn task0_entry() -> ! { task_body(0, "task0", &TASK0_STACK, &ENTRY_REGS0) }
extern "C" fn task1_entry() -> ! { task_body(1, "task1", &TASK1_STACK, &ENTRY_REGS1) }
extern "C" fn idle_entry()  -> ! { task_body(2, "idle",  &IDLE_STACK,  &ENTRY_REGS_IDLE) }
```

这是静态任务系统的正常代价，换来的是零参数、零分配、地址在链接期确定。

### `task_body` 为什么收"任务自己的"栈引用而不是从内核查

栈水位与哨兵检查必须针对**本任务**的栈。若用 `sched::current_task()` 去查，
在切换瞬间（PendSV 已改了 `CURRENT`，但本任务还没真正换出去）会读到别人的栈，
打印出来的水位毫无意义。

传静态引用则完全不受调度影响 —— 这个选择让"输出的每一行都属于打印它的那个任务"
成为一条结构性保证，而不是靠同步去凑。

## 5. 空闲任务为什么现在就加

轮转调度每次 PendSV 都换任务。若只有"干活的任务"，它们会一直互相切换，
每个 tick 做两次完整的 16 字保存/恢复 —— 在真实硬件上是纯浪费。

空闲任务的意义是"没有活干时 CPU 该待在什么地方"：它只执行 `wfi`。
现在它是轮转里平等的一员（M4 不实现优先级），所以仍会被切出去；M5 引入优先级后
它会变成最低优先级，只在没有别的就绪任务时运行。

**现在加而不是 M5 加**，是因为它同时提供了一个额外的验证维度：三个任务的 PSP
应当分别落在三个不同的栈区间。判据从"两个值互为对方上次的值"升级成
"三个值循环轮转"，更难被巧合满足。

## 6. `pick_next`：从 `prev + 1` 开始

```rust
fn pick_next(prev: usize) -> usize {
    let count = COUNT.load(Ordering::Acquire);
    if count == 0 { return prev; }
    let mut i = prev + 1;
    while i != prev {
        if i >= count { i = 0; if i == prev { break; } }
        if TASKS.get(i).is_some() { return i; }
        i += 1;
    }
    prev
}
```

**为什么从 `prev + 1` 而不是 0 开始**：若从 0 开始，`prev = 0` 时永远选中 0，
切换不会发生 —— 那正是 M3 的状态，但它会让"切换次数"这个判据失去意义。

复杂度 O(N)，N ≤ 4，常数上界、无堆、无递归，符合硬实时对"调度决策执行时间可预测"
的要求。M5 用就绪位图 + `clz` 可做到 O(1)。

## 7. 实测输出

```bash
./run.sh --check --timeout 4
```

```text
== kernel 架构解耦检查（应无输出）==
OK: kernel 无架构依赖

================================
Kestrel RTOS
架构：ARM Cortex-M4
里程碑 M1：启动成功
================================
里程碑 M2：节拍源已启动（200 Hz）
--------------------------------
M2 计时校验
  经过节拍数   : 200
  宿主纳秒数   : 1001484000
  节拍周期     : 5007420 ns（目标 5000000 ns）
  偏差         : 0.14%
  累计节拍数   : 200
  PendSV 次数  : 200
M2：节拍时序正常（偏差 <= 2%）
M2：重调度路径正常（tick=200, pendsv=200）
--------------------------------
M3 任务建立
  栈范围       : 0x200008c0..0x200010c0（2048 B）
  初始 SP      : 0x20001080
  上下文/硬件帧: 0x20001080 / 0x200010a0（相差 32 B）
  8 字节对齐   : true
  R4–R11 特征值: true
  TCB 已安装   : true
  TCB          : id=0 name=task0 state=休眠 stack=2048 B
  TCB 交叉核对 : 一致
  已注册任务数 : 3
  切换前 MSP   : 0x203ff9ec
  线程使用 PSP : false
M3：正在切换到 PSP
--------------------------------
M3：任务已运行（在 PSP 上）
  线程使用 PSP : true
  PSP          : 0x20000ebc
  MSP          : 0x203ff9e0
  局部变量地址 : 0x20000f14
  R4–R11 已恢复: true
  变量在栈内   : true
M3：PSP 栈正常（局部变量位于任务栈内）
  双栈已分离   : true
--------------------------------
task1：tick = 404, 毫秒 = 2020, pendsv = 404, 切换 = 202, psp = 0x200016bc, 栈用量 = 212/512 字, 哨兵 完好
idle：tick = 405, 毫秒 = 2025, pendsv = 405, 切换 = 203, psp = 0x2000067c, 栈用量 = 212/512 字, 哨兵 完好
task0：tick = 406, 毫秒 = 2030, pendsv = 406, 切换 = 204, psp = 0x20000ebc, 栈用量 = 296/512 字, 哨兵 完好
task1：tick = 604, 毫秒 = 3020, pendsv = 604, 切换 = 403, psp = 0x200016bc, 栈用量 = 340/512 字, 哨兵 完好
idle：tick = 605, 毫秒 = 3025, pendsv = 605, 切换 = 404, psp = 0x2000067c, 栈用量 = 340/512 字, 哨兵 完好
task0：tick = 609, 毫秒 = 3045, pendsv = 609, 切换 = 408, psp = 0x20000ebc, 栈用量 = 340/512 字, 哨兵 完好
```

### 怎么读这些数字

**① 三个 PSP 分处三块栈**（这是"真的在换人"最硬的证据）：

| 任务 | PSP | 对应的栈区间 |
| --- | --- | --- |
| idle | `0x2000067c` | `0x20000028..0x20000828`（IDLE_STACK） |
| task0 | `0x20000ebc` | `0x200008c0..0x200010c0`（TASK0_STACK） |
| task1 | `0x200016bc` | `0x200010c8..0x200018c8`（TASK1_STACK） |

三个值**互不相同、且各自落在自己的区间内**，并且每秒重复打印时保持稳定
（任务从同一深度的调用点打印，所以 PSP 落在同一位置）。

**② `tick ≈ pendsv ≈ 切换`**：三者同步增长，说明"每 tick 一次切换"如设计。
注意首次统计里 `切换` 比 `pendsv` 少 200 左右 —— 那是任务启动**之前**的 PendSV
（走 `beq 2f` 的"不切换"分支），正好对应 M2 阶段那 200 次。

**③ 三个任务的栈用量各自独立增长**：`task0 = 296/512`、`task1/idle = 212/512`。
若恢复路径写错（R4–R11 没恢复），它们的局部变量与调用链会互相踩，水位会异常。

**④ `哨兵 完好`**：三块栈都没有溢出。

**⑤ M1/M2/M3 基线全部保持**：线程在 PSP 上、局部变量在栈内、双栈分离、
计时偏差 0.14%。

## 8. release 构建同样通过

```bash
./run.sh --release --timeout 3
```

```text
task0：tick = 402, 毫秒 = 2010, pendsv = 402, 切换 = 201, psp = 0x20000f98, 栈用量 = 99/512 字, 哨兵 完好
task1：tick = 403, 毫秒 = 2015, pendsv = 403, 切换 = 202, psp = 0x20001798, 栈用量 = 48/512 字, 哨兵 完好
idle：tick = 404, 毫秒 = 2020, pendsv = 404, 切换 = 203, psp = 0x20000798, 栈用量 = 48/512 字, 哨兵 完好
```

release 下栈用量明显更低（debug 的格式化代码很吃栈），但三个 PSP 依然互不相同、
落在各自区间 —— 这是**相对性质**，与构建配置无关。

> **注意**：不要拿 release 与 debug 的绝对地址互相比较。链接器在不同优化等级下
> 排布静态变量，`TASK0_STACK` 的地址会变。只有"差值""包含""互不相同"这类
> 相对性质才可靠。

## 9. 验收表

| 项 | 结果 | 判据 |
| --- | --- | --- |
| 构建无 warning（debug / release） | 通过 | — |
| kernel 不引用架构符号 | 通过 | `./run.sh --check` 无输出 |
| `PendSV` 是强符号、无编译器序言 | 通过 | `llvm-nm` + `llvm-objdump` |
| 向量表 0x3C → `PendSV` | 通过 | `llvm-objdump -s -j .vector_table` |
| M1 / M2 / M3 基线 | 通过 | 计时偏差 0.14%，PSP 栈判据全 true |
| 首次启动恢复 R4–R11 正确 | 通过 | `R4–R11 已恢复: true` |
| 三个任务真的交替运行 | 通过 | 日志按 task1 → idle → task0 轮转 |
| 三个 PSP 互不相同且各在自己栈内 | 通过 | 见 §7 表格 |
| 三块栈都无溢出 | 通过 | 三次 `哨兵 完好` |
| `tick ≈ pendsv ≈ 切换` | 通过 | 三者同步增长 |
| 可复现 | 通过 | 多次重启，相对判据一致 |

## 10. 此步之后的已知限制（M4 的边界）

1. **没有优先级**：三个任务严格轮转，空闲任务与工作任务的地位相同。
   → M5 的就绪位图 + 固定优先级抢占。
2. **每 tick 无条件切换**：没有"是否需要切换"的判断（例如"最高优先级就绪任务
   就是当前任务 → 不切"）。真实调度器会省掉这类切换，代价是判断逻辑；
   M4 阶段省掉它，是为了让"切换次数"这个判据保持干净。
3. **没有时间片概念**：轮转粒度恒等于 tick。同优先级时间片属 M5。
4. **FPU 扩展帧未处理**：`EXC_RETURN` 只处理了 bit2，没看 bit4。当前目标不是
   `-eabihf`，CPACR 未置位，任务用浮点会 `UsageFault`，所以不会静默错位 ——
   但这意味着**任务里绝不能有浮点代码**。
5. **`0xFFFFFFF1` / `0xFFFFFFF9` 只做"跳过"**：PendSV 若嵌套在其他异常里被触发
   （`0xFFFFFFF1`），会走"不切换"分支。当前 SysTick/PendSV 都是最低优先级，
   不会出现这种嵌套，但这是依赖配置的隐含前提。
6. **任务不能退出、不能阻塞**：入口是 `-> !`；`Blocked` 状态还没有调用者。
7. **`pick_next` 是 O(N) 扫描**：N ≤ 4，可接受；M5 换位图后变 O(1)。
8. **仍只在 QEMU mps2-an386 上验证**。
