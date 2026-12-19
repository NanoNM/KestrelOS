# RISC-V RV32IMAC（机器模式 / QEMU `virt`）第二 ISA 端口 —— 实施与实测记录

> 日期：2026-12-18
> 范围：`arch-riscv32` + `platform-qemu-virt-riscv32`，目标 `riscv32imac-unknown-none-elf`，
> QEMU 11.1.0 `qemu-system-riscv32 -M virt -bios none -kernel`，rustc/cargo 1.99.1（`+stable`）。
> 口径：**只有实际构建 + QEMU 运行输出验证过的能力才写成"通过"**。本记录里的每条输出都是从
> 本次会话的真实终端输出里摘的；没测到的写在第 10、11 节。

## 0. 一句话结论

同一份 `src/kernel/`（M5 固定优先级抢占调度 + M6 有界异步 IPC）、同一份 `src/selftest.rs`
（**一行未改**）、同一份 `src/runtime.rs` / `src/demo.rs` / `src/console.rs` / `src/text/`，
只换掉架构端口（`src/arch/riscv32/`）与平台适配（`src/platform/qemu_virt_riscv32.rs`）后，
在 QEMU `virt`（RV32IMAC，机器模式）上 **debug / release / 英文 三种构建均 14/14 通过、QEMU 退出码 0**，
常驻演示稳定运行（task0/task1 周期报告、logger 打印 IPC 消息、心跳、哨兵完好）。

**共享代码零改动**：`src/kernel/`、`src/runtime.rs`、`src/selftest.rs`、`src/demo.rs`、`src/console.rs`、
`src/text/`、`src/arch/mod.rs`、`src/platform/mod.rs`、`Cargo.toml`、`.cargo/config.toml`、`build.rs`
都没有被本端口修改（`Cargo.toml` 的 `[[bin]] KestrelOS-riscv`、feature、`.cargo/config.toml` 的
`linker = "rust-lld"` 与 `-Tlink-riscv32.x` 是主 Agent 预置好的，直接可用，**无需微调**）。

## 1. 新建 / 修改的文件

| 文件 | 状态 | 内容 |
| --- | --- | --- |
| `src/arch/riscv32/mod.rs` | 新建 | 端口总览：契约对照表、与 Cortex-M 的根本差别、调度路径图、限制 |
| `src/arch/riscv32/cpu.rs` | 新建 | `idle`/`irq_save`/`irq_restore`/`request_switch`；`init_trap_vector`/`init_timer`/`enable_timer_interrupt`/`enable_global_interrupts`；`rearm_timer`（含 64 位 `mtime`/`mtimecmp` 的 RV32 读写协议） |
| `src/arch/riscv32/switch.rs` | 新建 | 裸汇编 `trap_entry`（`mtvec` 入口）、`restore_context`（恢复 + `mret`）；Rust 决策 `rust_trap_handler`；计数 `entered_count`/`switch_count`/`timer_trap_count` |
| `src/arch/riscv32/task.rs` | 新建 | `TaskStack`（1024 字 = 4 KiB，16 字节对齐，填充图案/哨兵/水位）、`TrapFrame`（36 字 = 144 字节）、`prepare`、`InitialStack`、`start_first_task`、`current_stack_pointer`、`task_exit_trap` |
| `src/arch/riscv32/console.rs` | 新建 | 16550 UART0 轮询发送 `write_byte`（等 `LSR.THRE` 再写 `THR`）+ UART 地址常量 |
| `src/platform/qemu_virt_riscv32.rs` | 新建 | `ARCH_DESCRIPTION`、`TARGET_TICK_HZ = 200`、`TIMEBASE_HZ = 10 MHz`、CLINT/UART/syscon 地址事实、`init()`、`host_nanoseconds() -> None` |
| `src/bin/riscv.rs` | 新建 | `_start`（`global_asm!`：`lla sp, _stack_top` → 清零 `[__sbss, __ebss)` → `call rust_main`）、`rust_main → kestrel::runtime::boot()` |
| `link-riscv32.x` | 新建 | RAM `0x8000_0000` 起 16 MiB；`.text`（`.text._start` 最前）/`.rodata`/`.data`；`.bss (NOLOAD)` 含 `.sbss`/COMMON，导出 `__sbss`/`__ebss`；16 KiB 引导栈导出 `_stack_bottom`/`_stack_top`；链接期 `ASSERT` 防溢出 |
| `docs/riscv-port-log.md` | 新建 | 本文件 |
| 其他（`src/kernel/**` 等） | **未动** | 见第 0 节 |

第三方 crate：**零**（`arch-riscv32 = []`）。启动、陷阱、串口、`mtime` 读写全部是本项目自己的代码；
只用 `core::arch::asm!` / `naked_asm!` / `global_asm!`。

## 2. 实现结构

```text
src/bin/riscv.rs ──_start(asm)──▶ rust_main ─▶ runtime::boot()
                                                 │
                     platform::qemu_virt_riscv32::init()
                       ├─ kernel::port::install(cpu::request_switch, cpu::irq_save, cpu::irq_restore)
                       ├─ time::set_ticks_per_second(200)
                       ├─ cpu::init_trap_vector()      mtvec ← trap_entry（direct，4 字节对齐）
                       ├─ cpu::init_timer(mtime, mtimecmp0, 50_000)   ← 地址/间隔由平台给
                       ├─ cpu::enable_timer_interrupt()  mie.MTIE = 1
                       └─ cpu::enable_global_interrupts() mstatus.MIE = 1
                                                 │
               selftest::start() / demo::start() ─┤ 每个任务：TaskStack::prepare(entry) → Task::new(ctx,…)
                                                 ▼
                                   runtime::start_scheduler()
                                     sched::start_first() → arch::riscv32::task::start_first_task(ctx)
                                       → switch::restore_context(帧) → mret → 任务入口

中断/陷阱： mtvec ─▶ switch::trap_entry（裸汇编）
                       → rust_trap_handler(frame) → 返回 next_frame
                       → switch::restore_context(next_frame) → mret
```

依赖方向与 ARM 端口完全一致：`bin → runtime → platform → arch → kernel → text`；
`arch/riscv32` 只向下引用 `kernel`（`time::on_tick`、`sched::on_context_saved`、`sched::on_tick`）
与 `text`（断言消息），**不引用 `platform`**（UART/CLINT 的地址由平台以参数/常量转发方式给出，
见 `arch/riscv32/console.rs` 与 `cpu::init_timer` 的文档）。

## 3. 陷阱帧布局（36 字 = 144 字节，16 字节对齐）

RISC-V 陷入机器模式时**硬件不压栈**；以下是 `trap_entry` 在被打断者自己的栈上写出的帧。
`context`（内核里的不透明句柄）指向偏移 0。槽号 = 寄存器号，偏移 = 槽号 × 4。

```text
 帧内偏移  槽            内容
    0     regs[0] (x0)   未用（x0 恒零，从不恢复）
    4     regs[1] (ra)   返回地址                 ← 初始帧 = task_exit_trap
    8     regs[2] (sp)   陷入时的 sp（仅诊断；恢复时 sp = 帧地址 + 144，不读此槽）
   12     regs[3] (gp)   全局指针（原样保存/恢复；本端口不依赖 gp 放松）
   16     regs[4] (tp)   线程指针
   20     regs[5] (t0)   ┐
   24     regs[6] (t1)   │ 调用者保存
   28     regs[7] (t2)   ┘
   32     regs[8] (s0)   ┐
   36     regs[9] (s1)   │ 被调用者保存（初始帧填特征值：x_i → i×0x0101_0101）
   40     regs[10] (a0)  │  ← 也是初始/恢复路径里的"帧指针"中转
   44     regs[11] (a1)  │
   ...    x12..x17       │ a2–a7, s2–s11, t3–t6 全部逐槽保存（共 x1、x3–x31）
  124     regs[31] (t6)  ┘
  128     mepc            陷入时的 PC（初始帧 = 任务入口；ecall 时处理函数把它 +4）
  132     mstatus         陷入时的 mstatus（含 MIE/MPIE/MPP）
  136     _pad[0]         对齐填充
  140     _pad[1]         对齐填充
```

- **为什么连调用者保存寄存器也存**：上下文切换不是函数调用。任务 A 在 `t0`/`a0` 里的中间值若不被
  还原，A 回来会看到 B 改过的值而 PC/SP 全对 —— 最隐蔽的一类错误。所以保存全部 x1、x3–x31，不分
  caller/callee。
- **为什么 `mepc`/`mstatus` 必须在帧里**：`mret` 从 `mstatus.MPIE` 恢复 `MIE`、从 `MPP` 恢复特权级。
  这两个 CSR 会被下一个任务的恢复路径覆盖，因此必须是每任务一份 → 随帧保存/恢复。这对应 Cortex-M
  把返回状态编码在 `EXC_RETURN`（`lr`）里的做法。
- **为什么有 `mscratch`**：要把寄存器存到栈上必须先有基址寄存器，而 x1–x31 全是活值。`mscratch` 是
  机器模式留给陷阱入口的暂存 CSR：入口第一条 `csrw mscratch, sp`，随后把 `mscratch` 写进槽 2。
  它是**瞬态**的，恢复路径不看它，任务切换不会因残留值出错。
- **为什么不需要额外对齐**：栈顶 16 字节对齐（`#[repr(align(16))]` + 1024 字），帧 144 = 9×16 是 16
  的倍数，所以 `sp − 144` 仍 16 对齐，满足 RISC-V psABI 的调用对齐要求。
- 结构体 `TrapFrame`（`#[repr(C)]`）与汇编写死的偏移由 `const _: () = assert!(offset_of!(…) == …)`
  钉在一起；任何一边改动，构建立即失败而不是运行期错位。

初始帧（`prepare`）：`mepc = entry`、`mstatus = 0x1880`（MPP=11 机器模式、MPIE=1、MIE=0）、
`ra = task_exit_trap`、`sp = upper_bound`、`s0/s1/s2–s11 = 寄存器号 × 0x0101_0101`（仅诊断）、
其余 0。`mret` 时 `MIE ← MPIE = 1` 与跳转是同一条指令原子完成的，中间没有"已开中断但还没进任务"
的窗口。`context() = upper_bound − 144`，落在 `[lower_bound, upper_bound]` 内。

## 4. 关键设计

### 4.1 两条进入切换边界的路径

```text
① 定时器中断（mcause = 0x8000_0007）
   trap_entry 压帧
   → rust_trap_handler:
        cpu::rearm_timer()          // 先把 mtimecmp 推到未来，清 MTIP（电平，不是可清标志）
        time::on_tick()             // tick+1；publish_tick → TICK_EVENTS.try_send
        let need = sched::on_tick() // 超时唤醒 / 同优先级时间片 / 更高优先级抢占
        let pending = cpu::take_switch_pending()
        if need || pending { ENTERED+=1; next = sched::on_context_saved(frame);
                             if next != frame { SWITCHES+=1 }; return next }
        else { return frame }       // 不调用 on_context_saved，不计数

② ecall（mcause = 11，来自 M 模式线程；内核 request_switch 钩子的实现）
   trap_entry 压帧
   → rust_trap_handler:
        frame.mepc += 4             // 关键：ecall 的 mepc 指向 ecall 自身
        ENTERED+=1; next = sched::on_context_saved(frame);
        if next != frame { SWITCHES+=1 }; return next
```

### 4.2 为什么 `mstatus.MIE = 0` 时绝不能 `ecall`，只能置挂起标志

`ecall` 是**同步异常**，不管 `MIE` 是多少都会立刻陷入。若在定时器陷阱处理函数里（`MIE` 已被硬件清 0）
再执行 `ecall`：

1. 同一叠栈上再压一张帧，`mscratch` 被第二次覆盖；
2. 硬件把第二次陷入的 `MPIE` 记成 `0`（因为第一次陷入后 `MIE=0`）→ 第二次 `mret` 回到第一个处理
   函数时中断仍是关的 → "定时器再也不响"；
3. 第二次 `mret` 只能回到第一次处理函数内部的 `ecall` 之后，**切换并没有真正发生**，却会被计成一次
   切换。

所以 `cpu::request_switch()` 先读 `mstatus`：

- `MIE = 1`（任务上下文，或 `port::critical` 最外层已恢复中断的延迟提交）→ 直接 `ecall`；
- `MIE = 0`（陷阱内部）→ 只 `SWITCH_PENDING.store(true, Release)` 并返回；由当前陷阱返回前的
  `on_timer_trap` 里 `take_switch_pending()`（`swap(false, AcqRel)`）统一做一次决策。

`kernel::port::critical` 已经保证"临界区内请求的切换延迟到最外层 `restore_fn` 之后才调用钩子"，
所以任务里到达钩子时总是 `MIE=1`；`MIE=0` 分支实际服务于**陷阱内部**的唤醒（见 4.3 的实测证据）。

### 4.3 为什么切换计数只在 `next != saved` 时自增

`sched::on_context_saved(saved)` 在当前任务仍是最该跑的（tick 到来但没有更高优先级就绪者、时间片
到期却没有同优先级竞争者、`yield_now` 时没有别人就绪、或阻塞/唤醒后内核又选了同一个上下文）时
**原样返回 `saved`**。此时 `restore_context` 恢复的就是刚保存的那张帧 —— 寄存器一个都没换，只是
`mret` 回原地。把它算进 `switch_count` 会让判据变成噪声：

- `sched.time_slice_preempts` 要求窗口内**真实**同优先级轮转切换 ≥ 2；
- `sched.round_robin_fairness` 依赖同优先级任务**真的**被换着跑。

所以 `switch_count` 只在 `next != saved` 时加一（与 ARM 端口 `pendsv_switch` 一字不差的规则）。
`entered_count` 的语义（本端口自行定义并在此写清）：**端口调用 `sched::on_context_saved` 做重新调度
决策的次数**，含"定时器判定需要重调度"与"ecall 主动请求"两类。它**不**包含"进了定时器陷阱但无事
可做"的拍子，因此 `entered_count ≤ tick 数 × 2` 而不是 ARM 上 `entered ≈ tick` 的关系
（ARM 的 PendSV 是硬件每个 tick 都异步拉起一次）。演示里 `entered_count ≈ 2 × tick`
（每拍：定时器唤醒 `pulse` 一次决策 + `pulse` 重新阻塞的 `ecall` 一次决策），见第 5.3 节实测。
另有诊断量 `switch::timer_trap_count()`（定时器陷阱总次数，不属于端口契约）可与 `time::ticks()`
对照。

### 4.4 `mtime` / `mtimecmp` 的 RV32 读写协议

- `mtimecmp` 64 位、RV32 一次写 32 位：**先写高字 `0xFFFF_FFFF` → 写低字 → 写高字**。若"先低后高"，
  中间的"旧高 + 新低"组合值可能远小于 `mtime`，`MTIP` 立刻置起造成伪中断。
- 读 `mtime`：读高 → 读低 → 再读高，两次高一致才采纳（防低 32 位进位撕裂；10 MHz 下约 429.5 s
  一次）。`mtime` 只读，重读无副作用。
- 重装基准取"当前 `mtimecmp` + interval"（不漂移）；若已 ≤ `now`（中断被屏蔽超过一拍）则从
  `now + interval` 重启，积压的拍子不补 —— 等价于 Cortex-M 上 SysTick pending 位只能记一次的合并语义。
- `MTIP` 是**电平**：`mtime ≥ mtimecmp` 即为 1。所以 `rearm_timer()` 是定时器处理函数的**第一件事**，
  否则 `mret` 一开中断立刻再次陷入（中断风暴）。实测未出现（每次 tick 恰好一次陷阱，见 5.3 的
  `pendsv = entered` 与 tick 的比例关系）。

### 4.5 时钟、平台与中断模型

| 项 | 值 | 说明 |
| --- | --- | --- |
| `TIMEBASE_HZ` | 10 000 000 | QEMU `virt` 的 `VIRT_CLINT_TIMEBASE_FREQ`，**不是** CPU 主频 |
| `TARGET_TICK_HZ` | 200 | 平台设计选择（5 ms / tick） |
| `TIMER_INTERVAL_TICKS` | 50 000 | `10 MHz / 200`，编译期 `assert` 整除性 |
| `MTIME_ADDR` | `0x0200_BFF8` | CLINT + `0xBFF8` |
| `MTIMECMP0_ADDR` | `0x0200_4000` | CLINT + `0x4000`（hart0） |
| UART0 | `0x1000_0000` | 16550A：THR 偏移 0、LSR 偏移 5、THRE = `0x20` |
| syscon | `0x0010_0000` | `console::exit` 写 `0x5555`/`0x3333`，QEMU 据此退出 |
| RAM | `0x8000_0000` 起，链接器只用 16 MiB | `-bios none -kernel` 从这里开始执行 |

没有 PLIC、没有外部中断、没有软中断、没有中断优先级；陷阱处理期间 `MIE=0`，**不嵌套**。

## 5. 实测记录（全部为本次实际运行输出）

工具链：`rustc 1.99.1 (58cf8f9c3 2026-10-13)`、`cargo 1.99.1`、`QEMU emulator version 11.1.0`。
所有命令都在 `/Users/wang/projs/KestrelOS` 下执行。

### 5.1 验收 1 —— 自测 debug，重复 5 次 + 官方入口

```bash
cargo +stable build --target riscv32imac-unknown-none-elf --no-default-features \
      --features platform-qemu-virt-riscv32,selftest
for i in 1..5; do
  qemu-system-riscv32 -M virt -bios none -kernel \
    target/riscv32imac-unknown-none-elf/debug/KestrelOS-riscv -nographic -monitor none
  echo "exit=$?"
done
```

| 次 | QEMU 退出码 | 摘要 | 轮转观测（A/B，窗口内切换） |
| --- | --- | --- | --- |
| 1 | 0 | `14/14 通过` / `全部通过` | A=30184 B=31136，9 次 |
| 2 | 0 | `14/14 通过` / `全部通过` | A=29559 B=34242，9 次 |
| 3 | 0 | `14/14 通过` / `全部通过` | A=27950 B=39405，9 次 |
| 4 | 0 | `14/14 通过` / `全部通过` | A=35356 B=34111，9 次 |
| 5 | 0 | `14/14 通过` / `全部通过` | A=27753 B=38713，9 次 |

（计数每次不同是调度时序的自然抖动，判据 `hi/lo ≤ 4` 与 `switches ≥ 2` 都满足；轮转切换数稳定为 9。）

稳定性追加：同一 debug 自测固件又顺序跑了第 6–10 次（全部 exit=0、`14/14 通过`；轮转切换数仍均为 9，
A/B 计数如 19932/22517、27801/29590、26744/31867、30940/36088、29341/35800），并**并发**启动 3 个
QEMU 实例同跑（人为制造 CPU 竞争）：3 个都 exit=0、`14/14 通过`（轮转 14400/26301、23606/18759、
18713/27134，切换数均 9；延时仍实测 5 tick 与 3 tick）。全部自测日志里 grep 不到
`RISCV TRAP` / `panic` / `[失败]`。至此 debug 自测连续 **10 次顺序 + 3 次并发**通过，未出现一次失败或抖动导致的误判。

完整输出（第 1 次运行，原样）：

```text
================================
Kestrel RTOS
架构：RISC-V RV32IMAC / QEMU virt (M-mode)
里程碑 M1：启动成功
================================
里程碑 M2：节拍源已启动（200 Hz）
M2：本平台无宿主参考时钟，跳过时序数值对比（节拍源已启动）
--------------------------------
自测套件
  [通过] sched.priority_order
  延时精度     : 实测 5 tick（期望 5）
  [通过] sched.delay_accuracy
  轮转观测     : A=30184 B=31136，窗口内切换 9 次
  [通过] sched.round_robin_fairness
  [通过] sched.time_slice_preempts
  [通过] ipc.full_returns_full_without_overwrite
  [通过] ipc.empty_returns_empty
  [通过] ipc.immediate_timeout
  延时精度     : 实测 3 tick（期望 3）
  [通过] ipc.blocking_timeout_accuracy
  [通过] ipc.blocking_receive_woken_by_sender
  [通过] sched.wake_preempts_lower_priority
  节拍通道     : 取出 3 / 丢弃 0
  [通过] ipc.isr_tick_events
  [通过] ipc.blocking_send_woken_by_receiver
  [通过] ipc.close_wakes_blocked_receiver
  [通过] ipc.operations_on_closed_queue_fail
--------------------------------
  自测结果     : 14/14 通过
自测结论：全部通过
exit=0
```

官方入口（也已实际跑通）：

```text
$ ./run.sh --arch riscv --selftest --check
== kernel 架构解耦检查（应无输出）==
OK: kernel 无架构/平台依赖
...
  轮转观测     : A=28404 B=35158，窗口内切换 9 次
...
  自测结果     : 14/14 通过
自测结论：全部通过

== 自测结束：QEMU 退出码 0 ==
OK: 自测通过
run.sh exit=0
```

### 5.2 验收 2 —— 自测 release

```bash
cargo +stable build --release --target riscv32imac-unknown-none-elf \
      --no-default-features --features platform-qemu-virt-riscv32,selftest
qemu-system-riscv32 -M virt -bios none -kernel \
  target/riscv32imac-unknown-none-elf/release/KestrelOS-riscv -nographic -monitor none
```

手动直接跑 release 固件 3 次：**退出码均为 0，均 `14/14 通过` / `自测结论：全部通过`**。
轮转计数量级变为百万（release 循环被优化得更紧，属预期；比值仍满足判据）。
另外 `./run.sh --arch riscv --selftest --release` 也输出 `自测结果 : 14/14 通过` /
`QEMU 退出码 0` / `OK: 自测通过`（exit=0）。

### 5.3 验收 3 —— 常驻演示（运行约 4 秒后终止）

```bash
cargo +stable build --target riscv32imac-unknown-none-elf --no-default-features \
      --features platform-qemu-virt-riscv32
qemu-system-riscv32 -M virt -bios none -kernel \
  target/riscv32imac-unknown-none-elf/debug/KestrelOS-riscv -nographic -monitor none
# 观察约 4 秒后 Ctrl+C / kill（本次用 kill -INT）
```

启动与诊断部分（原样节选）：

```text
架构：RISC-V RV32IMAC / QEMU virt (M-mode)
里程碑 M1：启动成功
里程碑 M2：节拍源已启动（200 Hz）
M2：本平台无宿主参考时钟，跳过时序数值对比（节拍源已启动）
--------------------------------
M3 任务建立
  栈范围       : 0x8000ef60..0x8000ff60（4096 B）
  初始 SP      : 0x8000fed0
  8 字节对齐   : true
  TCB 已安装   : true
  TCB          : id=0 name=task0 state=就绪 stack=4096 B
  TCB 交叉核对 : 一致
  已注册任务数 : 5
--------------------------------
M5 固定优先级抢占调度
  [0] task0 优先级 6 状态 就绪
  [1] task1 优先级 3 状态 就绪
  [2] idle 优先级 0 状态 就绪
  [3] logger 优先级 2 状态 就绪
  [4] pulse 优先级 4 状态 就绪
--------------------------------
M6 有界异步 IPC
M3：正在切换到 PSP
--------------------------------
--------------------------------
M3：任务已运行（在 PSP 上）
  PSP          : 0x8000fde0
  局部变量地址 : 0x8000fe3c
  变量在栈内   : true
M3：PSP 栈正常（局部变量位于任务栈内）
--------------------------------
```

周期运行部分（原样节选，约 4 秒）：

```text
  IPC 消息     : 值 65281（累计发送 1 / 接收 1）
task0：tick = 210, 毫秒 = 1050, pendsv = 398, 切换 = 398, psp = 0x8000fde0, 栈用量 = 409/1024 字, 哨兵 完好
task1：tick = 212, 毫秒 = 1060, pendsv = 401, 切换 = 400, psp = 0x80010de0, 栈用量 = 313/1024 字, 哨兵 完好
  IPC 消息     : 值 0（累计发送 3 / 接收 2）
  IPC 消息     : 值 3（累计发送 3 / 接收 3）
  IPC 消息     : 值 65282（累计发送 4 / 接收 4）
task0：tick = 412, 毫秒 = 2060, pendsv = 803, 切换 = 802, psp = 0x8000fde0, 栈用量 = 409/1024 字, 哨兵 完好
  IPC 消息     : 值 3（累计发送 5 / 接收 5）
task1：tick = 413, 毫秒 = 2065, pendsv = 808, 切换 = 807, psp = 0x80010de0, 栈用量 = 465/1024 字, 哨兵 完好
  IPC 消息     : 值 0（累计发送 6 / 接收 6）
  IPC 消息     : 值 65283（累计发送 7 / 接收 7）
task0：tick = 612, 毫秒 = 3060, pendsv = 1208, 切换 = 1207, psp = 0x8000fde0, 栈用量 = 409/1024 字, 哨兵 完好
  IPC 消息     : 值 2（累计发送 8 / 接收 8）
task1：tick = 613, 毫秒 = 3065, pendsv = 1213, 切换 = 1212, psp = 0x80010de0, 栈用量 = 465/1024 字, 哨兵 完好
  IPC 消息     : 值 1（累计发送 9 / 接收 9）
  IPC 消息     : 值 65284（累计发送 10 / 接收 10）
task0：tick = 812, 毫秒 = 4060, pendsv = 1613, 切换 = 1612, psp = 0x8000fde0, 栈用量 = 409/1024 字, 哨兵 完好
  IPC 消息     : 值 5（累计发送 11 / 接收 11）
task1：tick = 813, 毫秒 = 4065, pendsv = 1618, 切换 = 1617, psp = 0x80010de0, 栈用量 = 465/1024 字, 哨兵 完好
  IPC 消息     : 值 6（累计发送 12 / 接收 12）
qemu-system-riscv32: terminating on signal 2 from pid ... (<unknown process>)
```

`./run.sh --timeout 3 --arch riscv` 也正常：`== 运行 3s 结束 ==`、exit=0，同样看到 task0/task1 的
周期报告与 IPC 消息。

对这份演示输出的解读（都可由上面的数字直接核对）：

- **tick 与毫秒一致**：tick 210 ↔ 1050 ms、412 ↔ 2060 ms、812 ↔ 4060 ms（200 Hz），说明
  `set_ticks_per_second(200)` + `mtime` 间隔 50 000 配对正确；
- **心跳**：`IPC 消息 : 值 65281/65282/65283/65284…` = `0xFF01/0xFF02/…`，是 `pulse` 任务消费节拍事件后
  每秒向日志队列投递的心跳（`0xFF00 | 秒数`）；与 `task0/task1` 的日志消息（值 0、1、2、3… = `seq ^ from`）交替出现；
- **`pendsv`/`切换`（`entered_count`/`switch_count`）≈ 2 × tick，两者相差 0–1**：每拍两次决策 ——
  定时器陷阱里 `publish_tick` 的 `try_send` 唤醒了阻塞在 `TICK_EVENTS` 上的 `pulse`，内核在**陷阱上下文
  （MIE=0）**里调用 `request_switch()` → 走 `SWITCH_PENDING` 路径 → `on_timer_trap` 返回前提交切换；
  `pulse` 消费完事件再次阻塞 → `ecall` 路径。这是 4.2 节 `MIE=0` 分支被真实高频使用的直接证据，
  也是"ISR → 任务 非阻塞 IPC → 唤醒即抢占"链路在 RISC-V 上的实测；
- **`psp` 字段其实是 `sp`**：`TaskReport` 的消息字段名与文案沿用 ARM 端口的 "PSP"（`src/text/` 是共享
  文本，本端口不改）；在 RISC-V 上 `arch::task::current_stack_pointer()` 返回的是 `sp`。数值
  `0x8000fde0` 落在 `task0` 栈 `0x8000ef60..0x8000ff60` 内，`task1` 的 `0x80010de0` 在它自己的栈里，
  `M3：PSP 栈正常（局部变量位于任务栈内）` 的 `变量在栈内 : true` 证明任务确实跑在自己的栈上。
  同理 "M3：正在切换到 PSP / 在 PSP 上" 在 RISC-V 上应读作"已切到任务栈 / 在任务栈上运行"；
- **栈用量**（`high_water_words`）：`task0` 409/1024 字（≈1.6 KiB，含 36 字初始帧 + 陷阱帧 + 打印
  格式化缓冲），`task1` 313–465/1024，`哨兵 完好` = `guard_intact() == true`。1024 字（4 KiB）的定值
  有余量；这也是把 RISC-V 栈定为 ARM 端口两倍的原因（陷阱帧与处理函数都在任务栈上）；
- 全程无 panic、无致命陷阱行（`RISCV TRAP:` 未出现）。

### 5.4 验收 4 —— 英文文本（`,lang-en`）

```bash
cargo +stable build --target riscv32imac-unknown-none-elf --no-default-features \
      --features platform-qemu-virt-riscv32,selftest,lang-en
```

构建成功；直接跑固件 2 次，退出码均 0。输出（第 1 次，原样节选关键行）：

```text
Architecture: RISC-V RV32IMAC / QEMU virt (M-mode)
Milestone M1: BOOT OK
Milestone M2: TICK SOURCE STARTED (200 Hz)
M2: no host reference clock on this platform; numeric timing comparison skipped (tick source is running)
--------------------------------
Self-test suite
  [PASS] sched.priority_order
  delay accuracy: 5 ticks (expected 5)
  [PASS] sched.delay_accuracy
  round-robin   : A=28611 B=24832, 9 switches in window
  ...
  tick channel  : got 3 / dropped 0
  ...
  selftest      : 14/14 passed
Verdict: all checks passed
```

`./run.sh --arch riscv --selftest --lang en` 同样得到 `14/14 passed` / `Verdict: all checks passed` /
`QEMU 退出码 0` / `OK: 自测通过`。RISC-V 英文常驻演示也能构建（`...,platform-qemu-virt-riscv32,lang-en`）。

### 5.5 验收 5 —— 默认 ARM 构建未受影响

```text
$ cargo +stable build
   Compiling KestrelOS v0.1.0 (/Users/wang/projs/KestrelOS)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.98s
```

顺手回归：`./run.sh --selftest`（ARM）仍 `14/14 通过`、`自测结束：QEMU 退出码 0`、`OK: 自测通过`。
也确认了 RISC-V 的 release 演示固件、英文演示固件都能构建。

### 5.6 链接与反汇编核对（证明"帧布局/入口对齐"不是口头约定）

`llvm-objdump -h`（debug 自测镜像）：

```text
Idx Name          Size     VMA      Type
  1 .text         0000de4c 80000000 TEXT
  2 .rodata       00002424 8000de4c DATA
  3 .data         00000000 80010270 DATA
  4 .bss          00008430 80010270 BSS
  5 .boot_stack   00004000 800186a0 BSS
 11 .riscv.attributes ...              （非分配段，不占 RAM）
```

无孤立段：没有 `.got`/`.data.rel.ro` 残留（`.data` 为 0 字节），`.riscv.attributes`/`.debug_*`/
`.comment` 非分配。`llvm-size`：debug 自测 `text 66160 / data 0 / bss 50224`
（bss 含 8×4096 字节任务栈 + 16 KiB 引导栈；`.boot_stack` 是 NOBITS，被 `llvm-size` 计入 bss）。
release 自测镜像核对结果相同类型的段集合：`.text 0x7998 @0x80000000`、`.rodata 0x810`、
`.data 0`、`.bss 0x8420`、`.boot_stack 0x4000`，`llvm-size` 为 `text 33192 / data 0 / bss 50208`；
`_start = 0x80000000`、`trap_entry = 0x800000d0`（`%4 == 0`）、`_stack_top = 0x800145d0`（`%16 == 0`）。

关键符号（debug 自测）：

```text
_start           = 0x80000000  addr%4=0  addr%16=0     ← 镜像第一条指令（RAM 基址）
trap_entry       = 0x80008d70  addr%4=0  addr%16=0     ← mtvec 目标，direct 模式要求的 4 字节对齐成立
restore_context  = 0x80008cdc  addr%4=0
__sbss           = 0x80010270  addr%16=0
__ebss           = 0x800186a0  addr%16=0
_stack_top       = 0x8001c6a0  addr%16=0               ← 引导栈顶（初始 sp）
```

`llvm-objdump -d` 核对 `trap_entry` 实际编码（节选）：

```text
80008d70 <trap_entry>:
80008d70: 34011073  csrw mscratch, sp
80008d74: 7175      addi sp, sp, -0x90          # -144 字节
80008d76: c206      sw ra, 0x4(sp)
80008d78: c60e      sw gp, 0xc(sp)
...
80008db0: defe      sw t6, 0x7c(sp)             # x31 → 偏移 124
80008db2: 340022f3  csrr t0, mscratch
80008db6: c416      sw t0, 0x8(sp)              # 槽 2 = 被打断者的 sp
80008db8: 341022f3  csrr t0, mepc
80008dbc: c116      sw t0, 0x80(sp)             # mepc → 偏移 128
80008dbe: 300022f3  csrr t0, mstatus
80008dc2: c316      sw t0, 0x84(sp)             # mstatus → 偏移 132
80008dc4: 850a      mv a0, sp
80008dc6: 00000097  auipc ra, 0x0
80008dca: 28a080e7  jalr 0x28a(ra) <rust_trap_handler>
80008dce: f0fff06f  j 0x80008cdc <restore_context>
```

`restore_context` 的收尾三条与设计一致：

```text
80008d5e: 09028113  addi sp, t0, 0x90    # sp = 帧 + 144
80008d62: f9812503  lw a0, -0x68(sp)     # 帧偏移 40（a0）− 144
80008d66: f8412283  lw t0, -0x7c(sp)     # 帧偏移 20（t0）− 144
80008d6a: 30200073  mret
```

（注意 `+c` 下多数指令被压缩成 2 字节，但每条语义与源码里的 `sw xN, 4*N(sp)` 一一对应。）
`-d` 全文中 `gp` 只出现在 `trap_entry` 的 `sw gp` 与 `restore_context` 的 `lw gp` 各一处，
**没有任何 gp 相对寻址**：不需要 `-C relocation-model=static`、不需要初始化 `gp`、
`.cargo/config.toml` 与 `build.rs` 的 RISC-V 部分**原样可用、未作任何微调**。

### 5.7 一次性的"初始陷阱帧 → 寄存器恢复"探针（证据保留，代码已撤）

ARM 端口有 R4–R11 入口特征值捕获来直接证明恢复路径正确。本端口没有把这类捕获做进产品代码
（共享 `demo.rs`/`selftest.rs` 不读它），而是做过一次**临时探针**：把 `src/bin/riscv.rs` 的
`rust_main` 临时换成"准备一个任务入口为裸函数的任务 → `start_first_task` → 入口第一条指令把
`s0/s1/s2/sp/mstatus/mepc` 存进静态量 → 打印后 syscon 退出"。运行输出（原样）：

```text
PROBE: 检查初始陷阱帧 → 寄存器恢复路径
PROBE ctx=0x80004eb0 align16=true guard=true
PROBE expect s0=0x08080808 s1=0x09090909 s2=0x12121212
PROBE s0=0x08080808 s1=0x09090909 s2=0x12121212
PROBE sp=0x80004f40 mstatus=0x00000088 mepc=0x800001c8
PROBE entry_addr=0x800001c8 stack=[0x80003f40,0x80004f40] sp_in_stack=true
PROBE mstatus.MIE=1 MPIE=1 MPP=0
exit=0
```

结论：`s0/s1/s2` 恰好等于 `prepare()` 写进初始帧的特征值（`x8/x9/x18 × 0x0101_0101`）→ 初始帧
→ 寄存器确实经过 `restore_context` 的 `lw` 路径；`sp` 等于栈顶 `upper_bound` 且在栈内；`mepc`
恰好是入口地址；`mret` 之后 `mstatus.MIE=1`（从 `MPIE` 复制成功）。`MPP` 变为 0 是 `mret` 把
`MPP` 置为"最低支持特权级"的正常行为（只影响下一次 `mret` 前的状态，不影响 M 模式执行与 MIE）。
探针代码随后已从 `src/bin/riscv.rs` 完全移除（`grep -c 'PROBE\|probe' src/bin/riscv.rs` → `0`），
重新构建后自测仍 14/14、exit=0。**当前交付的 `src/bin/riscv.rs` 里没有任何探针残留。**

### 5.8 其它绕过的尝试 / 遇到的问题（如实记录）

1. **编译错误 E0133（首次构建）**：`prepare()` 里在 `unsafe` 块之外调用 `ptr.add(...)`（裸指针运算
   本身是 unsafe）。把帧地址计算移进 `unsafe`，并把 `entry as usize` / `task_exit_trap as usize`
   改成 `as *const () as usize` 消除 `function_casts_as_integer` 警告。之后一次通过，**没有**
   遇到 gp 重定位错误、没有遇到链接脚本丢段、没有出现中断风暴。
2. **`timeout` 命令在 macOS 上不存在**（`exit=127`）：改用"后台启动 QEMU → `sleep` → 需要时
   `kill -INT`"的方式控制观察时长；自测固件自己经 syscon 退出，不需要外部超时。
3. **共享文件的一条编译警告（未修改，仅报告）**：`src/console.rs:62`（`backend_write` 的
   `arch-riscv32` 分支）`unsafe { ...write_byte(byte) }` 触发 `unused_unsafe` 警告 —— 因为
   `write_byte` 是安全函数。按约束本端口未改 `src/console.rs`；这不影响构建结果或运行行为，
   如需清零警告，可由主 Agent 去掉那一层 `unsafe`。除此之外 RISC-V 构建零警告。
4. **没有改动 `.cargo/config.toml` / `build.rs` / `Cargo.toml`**：`linker = "rust-lld"` +
   `-C link-arg=-Tlink-riscv32.x` + `build.rs` 已有的 `rustc-link-search` 直接就够用。
5. 观察到一个**非问题**的现象：演示里 `task0` 的 `栈用量` 首报 369/1024、后续稳定 409/1024
   （第一次报告路径比后续多经过一层格式化打印）；`task1` 在 313–465 之间波动（取决于它跑的时候
   是否有陷阱嵌套在其打印路径上）。都属于水位统计的正常含义（历史峰值、含陷阱帧）。

## 6. 已知限制（不要外推）

1. **无 FPU / 向量扩展**：目标 `riscv32imac`（I+M+A+C，无 F/D/V）。内核与自测/演示都不用浮点；
   任务里若出现浮点指令会因非法指令陷入陷阱 → `fatal_trap` 打印 `mcause/mepc/mstatus` 后停机
   （不会静默污染别的任务，但也**没有**浮点上下文保存）。
2. **无 S-mode / U-mode / MMU / MPU(PMP)**：任务与内核都在机器模式、同一物理地址空间、同一特权级；
   没有任务隔离、没有按任务的页表。任务能直接写任何地址（包括别的任务的栈）。
3. **无嵌套中断、无中断优先级、无 PLIC**：只有机器定时器一个中断源；陷阱处理期间 `MIE=0`，
   最长响应延迟取决于最长的临界区/陷阱处理时间（打印在任务上下文里做，UART 轮询是慢设备，
   但控制台只由最低优先级非空闲任务 `logger` 与启动阶段使用）。
4. **无独立陷阱栈**：陷阱帧（144 B）与 `rust_trap_handler` 的调用深度都压在被打断任务的栈上。
   任务栈必须同时容纳自身调用深度 + 一层陷阱帧 + 处理路径；1024 字是实测有余量的选择，但
   **没有**经过最坏路径的正式标定，也没有硬件栈保护（只有软件哨兵 `guard_intact`）。
5. **单 hart、单核**：只启动 hart0，`mscratch` 当单核暂存；无 SMP、无核间中断、无自旋锁。
   `AtomicU32` 等原子量靠 `+A` 扩展可用，但协议都是单核假设。
6. **定时器时基是 QEMU virt 的 10 MHz `mtime`**（`VIRT_CLINT_TIMEBASE_FREQ`），CLINT 地址
   `0x0200_0000`/`0x1000_0000` 的 UART、`0x0010_0000` 的 syscon 全是 QEMU virt 的事实。
   真实芯片/板子的 timebase 来自设备树或 SoC 手册，必须重新核实；把这里的
   `TIMEBASE_HZ`/`TIMER_INTERVAL_TICKS`/地址照搬过去会得到全系统时间按比例错的结果。
7. **控制台只轮询发送、无接收、无中断/DMA**，未做 UART 初始化（波特率/FIFO/线路控制）；
   QEMU virt 的 16550 复位即可写 THR。真实板子必须先配波特率分频等。
8. **`host_nanoseconds()` 返回 `None`**：没有 RISC-V 版的"读宿主时钟"（`rdtime` 读的就是被测对象
   `mtime` 自己，属同义反复）；因此 M2 的"tick 周期 vs 宿主纳秒"数值比对在 RISC-V 上**被明确跳过**，
   不能声称已在该端口验证过数值级的 tick 周期精度。间接证据：自测里 `delay(5)` 实测 5 tick、
   `delay(3)` 实测 3 tick、`delay(8)` 的窗口里轮转计数稳定、演示 tick 与毫秒换算一致。
   同样，`runtime::timing_check` 的 `ReschedOk`（tick ≈ pendsv）判据只在 ARM 上执行。
9. **`entered_count` 语义与 ARM 不同名同义**（第 4.3 节）：它是"重新调度决策次数"而不是"tick 级
   异常进入次数"。共享代码只在演示打印与（ARM 才执行的）M2 判据中使用它，不影响任何自测判据；
   但比对两个端口的该数字时要知道口径差别。
10. **`psp` / "PSP" 字样**：`demo.rs` 与 `text/` 里沿用 ARM 术语，在 RISC-V 上这个字段是 `sp`。
11. **没有任务退出/Suspended/优先级继承/锁**：与 ARM 端口相同，属内核当前边界而非本端口特有。
12. **启动假设**：依赖 QEMU `-bios none` 的复位状态（PC=`0x8000_0000`、M 模式、`MIE=0`）；
    没有解析设备树、没有从 SBI/OpenSBI 引导、没有多阶段加载。

## 7. 未验证事项（诚实清单）

- **任何真实 RISC-V 硬件/开发板**（如 ESP32-C3、CH32V、GD32VF103、K210、HiFive、各种 RV32 核）：
  完全未验证。CLINT 地址、timebase、UART、内存布局、复位行为都假定 QEMU virt。
- **RV64**、其他扩展组合（无 C 的 rv32ima、带 F/D 的 rv32gc、V 扩展、Zicsr 之外的新扩展）：未验证；
  代码里的 64 位处理只针对 `mtime`/`mtimecmp`（两个 32 位访问拼成 64 位）。
- **S-mode/U-mode 与 PMP 隔离、页表、任务间内存保护**：未实现、未验证。
- **真实外部中断（PLIC）与嵌套中断**：未实现、未验证；没有第二中断源，也就没有验证过
  "ISR 里 `try_send` 唤醒更高优先级任务"在**外设中断**里的行为（只有定时器中断里的
  `publish_tick` 唤醒 `pulse` 这一条真实路径）。
- **长时间运行**：只观察了秒级。200 Hz 下 `u32` tick 约 248 天回绕；`mtime` 低 32 位约 429.5 s
  进位一次，`read_mtime` 的三读协议在理论上覆盖了它，但**没有**跑过跨越 429.5 s 边界的实测。
- **`high_water_words` 水位是否在最坏路径（最深嵌套打印 + 陷阱）下留足**：只观察到实测峰值
  （演示 task0 409/1024、task1 最高 465/1024），未做最坏路径分析。
- **mtimecmp 重装路径里的 `next <= now` 分支**（中断被屏蔽超过一拍）：代码路径存在，但没有
  构造过"屏蔽超过 5 ms"的实测来触发它。
- **`fatal_trap` 打印路径**：没有故意触发非法指令/越界访问去实测其输出（只有正常路径的观测）。
- **release 下 `mtimecmp` 读写顺序**：由源码顺序 + `write_volatile` 保证，没有在真实硬件上
  用逻辑分析仪/示波器核对过；QEMU 上未出现伪中断。

## 8. 复现命令速查

```bash
cd /Users/wang/projs/KestrelOS

# 自测（debug）：应看到 "14/14 通过"、"自测结论：全部通过"，QEMU 退出码 0
cargo +stable build --target riscv32imac-unknown-none-elf --no-default-features \
      --features platform-qemu-virt-riscv32,selftest
qemu-system-riscv32 -M virt -bios none -kernel \
      target/riscv32imac-unknown-none-elf/debug/KestrelOS-riscv -nographic -monitor none
echo "exit=$?"

# 自测（release）：加 --release，路径换 release/
# 英文：features 追加 ,lang-en
# 常驻演示：去掉 ,selftest，观察几秒后 Ctrl+C
# 官方单入口：./run.sh --arch riscv --selftest [--release] [--lang en] [--check]
#             ./run.sh --arch riscv --timeout 3
# ARM 回归：cargo +stable build ；./run.sh --selftest
```
