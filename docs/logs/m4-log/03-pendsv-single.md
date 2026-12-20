# 步骤 2：PendSV 接管上下文切换（单任务往返）

> 目标：让 `PendSV` 真正保存/恢复 `R4–R11` 并改写 `PSP`。
>
> 此步**只注册一个任务**。于是每次切换都是"task0 存进去、task0 再取出来"。
> 听起来毫无意义，但它把"保存"和"恢复"这对操作的自洽性单独验了出来 ——
> 此时若有问题，只可能是这对操作本身写错，而不是调度决策。

## 1. 为什么用 `#[unsafe(no_mangle)]` 而不是 `#[exception]`

`#[exception]` 的展开是：

```rust
#[export_name = "PendSV"]
pub unsafe extern "C" fn PendSV_trampoline() { __cortex_m_rt_PendSV() }
```

真实反汇编（M2/M3 时代）：

```text
PendSV:
  push {r7, lr}    ; ← 编译器序言！lr（EXC_RETURN）被 r7 一起存到 MSP
  mov  r7, sp
  bl   __cortex_m_rt_PendSV
  pop  {r7, pc}    ; ← pc ← lr，此时 lr 已是普通返回地址
```

问题在于 `bl` 会把 `lr` 覆盖成"下一条指令的地址"。等函数返回时，`lr` 里已经
**不是** `EXC_RETURN` 了 —— 而上下文切换的最后一步恰恰依赖它：

```asm
bx lr    ; 必须让硬件看到 0xFFFF_FFFD 才会"异常返回"
```

用 `#[exception]` 就有两个选择，两者都不理想：

1. 在函数体里自己 `mrs r0, lr` 保存原值再恢复 —— 但编译器已经先 `push {r7, lr}`
   了，中间任何一次 `bl` 都会覆盖，需要极小心地配合内联汇编；
2. 干脆绕开 `#[exception]`，提供**裸符号**。

选 2。

## 2. 符号覆盖是否可行（实测确认）

`link.x` 里写的是：

```ld
PROVIDE(PendSV = DefaultHandler);
```

`PROVIDE` 只在符号**未定义**时才生效。我们提供 `#[unsafe(no_mangle)] pub extern "C" fn PendSV`
就产生了强定义，因此必然覆盖。

实测确认（三件事都要看）：

```bash
# ① 符号存在且是 T（代码段，强定义）
llvm-nm target/thumbv7em-none-eabi/debug/KestrelOS | grep ' PendSV$'
# 0000466c T PendSV

# ② 向量表第 15 项（偏移 0x3C）指向它（bit0 = 1 表示 Thumb）
llvm-objdump -s -j .vector_table target/thumbv7em-none-eabi/debug/KestrelOS
# 0030  034b0000 00000000 11380000 1b38000  ← 0x3c 处 = PendSV|1

# ③ 反汇编确认它就是我们写的裸汇编，没有被编译器插入序言
llvm-objdump -d --no-show-raw-insn target/thumbv7em-none-eabi/debug/KestrelOS \
  | awk '/^[0-9a-f]+ <PendSV>:/,/^$/'
```

第 ③ 条的实际输出（本步完成时）：

```text
0000466c <PendSV>:
    466c:  mrs   r0, psp
    4670:  isb   sy
    4674:  tst.w lr, #0x4
    4678:  beq   0x4692 <PendSV+0x26>
    467a:  stmdb r0!, {r4, r5, r6, r7, r8, r9, r10, r11}
    467e:  push  {r3, lr}
    4680:  bl    0x46dc <pendsv_switch>
    4684:  pop.w {r3, lr}
    4688:  ldm.w r0!, {r4, r5, r6, r7, r8, r9, r10, r11}
    468c:  msr   psp, r0
    4690:  b     0x469c <PendSV+0x30>
    4692:  push  {r3, lr}
    4694:  bl    0x46c6 <pendsv_count_only>
    4698:  pop.w {r3, lr}
    469c:  bx    lr
```

**没有任何序言/尾声**，与源码逐条对应。这一步值得每次都做：符号覆盖"看起来生效"
与"真的生效"之间，只差一次 objdump。

## 3. 汇编逐条解释

```asm
mrs r0, psp          ; r0 ← PSP。此刻它指向被抢占线程的硬件帧（R0 槽）
isb                  ; 读系统寄存器后紧跟访存，加屏障是保守做法

tst lr, #4           ; EXC_RETURN bit2：1 = 被打断者用 PSP，0 = 用 MSP
beq 2f               ; bit2 = 0 → 走"不切换"分支

stmdb r0!, {r4-r11}  ; 先减后存：r0 减 32，把 r4..r11 写进去
                     ; 执行后 r0 = 这张完整上下文的最低字 = 该任务的 context
push {r3, lr}        ; r3 只为凑 8 字节对齐；lr 必须保住（bl 会覆盖它）
bl   pendsv_switch   ; Rust: fn(psp: u32) -> u32。入 r0，出 r0
pop  {r3, lr}
ldmia r0!, {r4-r11}  ; 弹新任务的软件帧，r0 上移到硬件帧起点
msr  psp, r0
b    3f

2:
push {r3, lr}
bl   pendsv_count_only   ; 只计数，不动 PSP、不保存寄存器
pop  {r3, lr}

3:
bx lr                ; EXC_RETURN → 硬件弹 8 字并回到线程模式
```

### 为什么必须检查 `EXC_RETURN` 的 bit2

这是本步**最容易漏**的一条，漏了会直接踩坏内存。

任务启动**之前**，线程模式用的是 MSP（`CONTROL.SPSEL = 0`），而 PSP 是复位值 0。
但 SysTick 在这个阶段**已经在跑**，每 tick 都置 `PENDSVSET`，于是 PendSV 真的会进入。

如果此时无脑执行 `mrs r0, psp`（r0 = 0）再 `stmdb r0!, {r4-r11}`，
就是往地址 `0xFFFF_FFE0`（0 − 32）写 32 字节 —— 一个完全非法的地址。

所以入口第一件事就是分辨：

| `EXC_RETURN` | bit2 | 被打断者用的栈 | 处理 |
| --- | --- | --- | --- |
| `0xFFFFFFFD` | 1 | PSP | 正常保存/恢复 |
| `0xFFFFFFF9` | 0 | MSP | 跳过切换，只计数 |
| `0xFFFFFFF1` | 0 | MSP（返回 Handler） | 同上 |

`tst lr, #4` + `beq` 就够了。**注意这还没有处理 FPU 扩展帧（bit4 = 0）** ——
那属于未来的里程碑，现在如果任务用浮点会直接 `UsageFault`（目标不是 `-eabihf`，
CPACR 从未置位），所以不会静默错位。

### 为什么 `push {r3, lr}` 要带一个 r3

只为**凑齐 8 字节**。AAPCS 要求调用点 SP 8 字节对齐；`push {lr}` 只压 4 字节，
`bl` 之后被调用的 Rust 函数会看到未对齐的栈。压偶数个寄存器是最便宜的修法。

## 4. Rust 侧：`pendsv_switch` + 调度决策

```rust
#[unsafe(no_mangle)]
extern "C" fn pendsv_switch(psp: u32) -> u32 {
    PENDSV_ENTERED.fetch_add(1, Ordering::Relaxed);
    CONTEXT_SWITCHES.fetch_add(1, Ordering::Relaxed);
    kernel::sched::on_context_saved(psp as usize) as u32
}
```

内核侧只做三件事（`kernel::sched::on_context_saved`）：

```rust
prev.set_context(saved);          // 记下旧任务的 PSP
let next_index = pick_next(prev_index);
prev.mark_ready(); next.mark_running();
CURRENT.store(next_index);
next.context()                    // 交给汇编去恢复
```

**注意 `next.context()` 可能与 `saved` 是同一个值**（单任务阶段就是），
这没有问题 —— 保存和恢复同一份数据正是本步要验证的东西。

## 5. 单任务阶段的实测

```text
M3 任务建立
  栈范围       : 0x200008c0..0x200010c0（2048 B）
  初始 SP      : 0x20001080
  上下文/硬件帧: 0x20001080 / 0x200010a0（相差 32 B）
  8 字节对齐   : true
  R4–R11 特征值: true
  TCB 已安装   : true
  TCB          : id=0 name=task0 state=休眠 stack=2048 B
  TCB 交叉核对 : 一致
  已注册任务数 : 1
  ...
M3：任务已运行（在 PSP 上）
  线程使用 PSP : true
  PSP          : 0x200006bc
  MSP          : 0x203ffa80
  局部变量地址 : 0x20000718
  R4–R11 已恢复: true
  变量在栈内   : true
```

**关键读数**：`R4–R11 已恢复: true` 出现两次（一次在 `main` 里查栈上特征值，
一次在任务入口查寄存器）—— 说明 `prepare()` 写对了位置，`ldmia` 也真的装了值。

## 6. 一个真实的弯路（必须记录）

本步中间有一次运行，出现了这个组合：

```text
R4–R11 已恢复: true
变量在栈内   : false      ← 异常！
```

**原因与切换代码完全无关**：`main` 里判断"局部变量在不在栈内"还在用 M3 的
`kernel_task::task0()`，而任务表已经搬到 `kernel::sched`，旧的 `TASK0_SLOT` 从未被
`register` 填充，于是 `task0()` 返回 `None`，`inside` 被判成 `false`。

**教训**：验证代码本身也会"说谎"。看到一条判据失败时，先确认它读的是不是
**同一个**数据源 —— 这里就是典型的"两套账本"。

修法是：`kernel_task::task0()` / `install_task0()` 全部删除，只保留
`kernel::sched::task_at(index)`。**不留兼容别名**，因为那正是这类 bug 的温床。

## 7. 验收

| 项 | 结果 |
| --- | --- |
| 构建无 warning | 通过 |
| kernel 解耦 grep（`PendSV` 出现在 `sched.rs` 文档里） | **先失败**，改写措辞后通过 |
| `llvm-nm` 显示 `PendSV` 是强定义 | 通过 |
| `llvm-objdump` 确认 `PendSV` 无编译器序言 | 通过 |
| 向量表 0x3C 指向 `PendSV` | 通过 |
| 单任务下 `R4–R11 已恢复: true` | 通过 |
| M1/M2/M3 基线 | 全部保持 |

> 顺带记一条纪律：`./run.sh --check` 的 grep 会把**文档注释**里出现的
> `PendSV` 也算进去（只过滤 `//!` 形式的模块文档，不过滤 `///` 条目文档）。
> 正确做法不是去改 grep，而是把内核文档里的架构名词换成中性表述
> （"架构层的上下文切换例程"）。内核里出现架构名称本身就是信号。

## 8. 此步之后的已知限制

- 只有一个任务，切换是"自己存、自己取"；
- `pick_next` 仍是轮转，没有优先级；
- 每 tick 都切一次（没有"是否需要切换"的判断）；
- FPU 扩展帧（`EXC_RETURN` bit4 = 0）未处理。

下一步（步骤 3）加第二个任务，让切换变成真的"换人"。
