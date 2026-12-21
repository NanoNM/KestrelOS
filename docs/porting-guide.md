# Kestrel 移植指南（新增 ISA 端口 / 新增芯片平台 / 新增 Board）

> **架构重构 M1（2026-12-22）**：新增/改板的分层步骤见 [`architecture/board-design.md`](architecture/board-design.md) §3（Board）、[`architecture/platform-design.md`](architecture/platform-design.md) §5（Platform/HAL Adapter）、[`architecture/driver-design.md`](architecture/driver-design.md) §4（Driver）；分层规范见 [`architecture/architecture-spec.md`](architecture/architecture-spec.md)。下方 §0–§? 是原 ISA/平台移植手册，仍然有效。

> 目标：让"同一份内核 + 同一套自测"在一个新端口上原样跑通。凡是端口相关的知识都留在
> `src/arch/<isa>/` 与 `src/platform/<platform>.rs`，不得渗入 `src/kernel/`。

## 0. 先分清你要加的是哪一层

| 层 | 例子 | 需要写的东西 |
| --- | --- | --- |
| **架构端口** `arch/*` | Cortex-M4（已有）、RV32IMAC（已有）、x86-64、LoongArch、MIPS | 启动/首次进入任务、上下文初始化与保存/恢复、切换边界、临界区原语、CPU 空闲指令、端口私有定时器/中断入口寄存器操作 |
| **平台/芯片** `platform/*` | QEMU mps2-an386（已有）、QEMU virt（已有）、STM32F405、STM32H743、某型号雅特力 | CPU 时钟频率与 tick 重装值、定时器选择与启动、NVIC/中断控制器优先级、控制台后端、`ARCH_DESCRIPTION`、可选宿主参考时钟、内存布局/链接脚本、时钟树/启动代码 |

同一个 ISA 端口可服务多个芯片平台（例如 Cortex-M4 端口服务 F405、某些雅特力型号、MPS2），
但 **Cortex-M4 与 Cortex-M7 的 FPU/Cache/TCM 差异、不同芯片的定时器选择必须由平台/能力配置
显式表达**，不得仅凭"都是 Cortex-M"直接照搬。Cortex-M 与 Cortex-A/R 不是同一个端口；
RISC-V RV32 与 RV64 也应是不同端口（寄存器宽度、调用约定、`mstatus` 细节不同）。

## 1. 端口契约（`src/arch/mod.rs` 与两个现有端口）

新增 `src/arch/<name>/`，在 `src/arch/mod.rs` 增加对应 feature 的 `pub mod` + `pub use ... as current`。
必须提供（同名同义）：

```rust
// ---- task ----
pub struct TaskStack { /* 静态栈，内部可变（UnsafeCell），unsafe impl Sync */ }
impl TaskStack {
    pub const fn new() -> Self;
    pub fn lower_bound(&self) -> usize;       // 栈最低地址（含）
    pub fn upper_bound(&self) -> usize;       // 栈最高地址（不含），准备前可为空栈上界
    pub fn capacity_words(&self) -> usize;    // 容量，与 high_water_words 同单位
    pub fn high_water_words(&self) -> usize;  // 历史峰值使用量（自测/演示打印用）
    pub fn guard_intact(&self) -> bool;       // 栈底哨兵是否完好
    pub fn prepare(&'static self, entry: extern "C" fn() -> !) -> InitialStack;
}
pub struct InitialStack { /* ... */ }
impl InitialStack { pub fn context(&self) -> usize; } // 不透明句柄，须落在 [lower, upper] 内

pub unsafe fn start_first_task(context: usize) -> !; // 恢复初始上下文并进入任务，永不返回
pub fn current_stack_pointer() -> usize;             // 诊断用（任务当前栈指针）

// ---- switch ----
pub mod switch {
    pub fn entered_count() -> u32; // 进入切换边界的次数（诊断/演示）
    pub fn switch_count() -> u32;  // 真正切换到不同上下文的次数（自测时间片判据依赖）
}

// ---- cpu ----
pub mod cpu {
    pub fn idle();                         // wfi / hlt 等：睡到下一个中断
    pub fn irq_save() -> u32;              // 关中断并返回旧状态令牌（可嵌套）
    pub fn irq_restore(token: u32);        // 恢复旧状态
    pub fn request_switch();               // 线程上下文：请求立即在安全边界切换；陷阱/ISR 上下文：只挂起标志
}
```

- `src/arch/mod.rs` 已经 `pub use current::task::{TaskStack, InitialStack};`，共享代码通过
  `crate::arch::TaskStack`、`crate::arch::current as arch` 使用。
- 可选（Cortex-M 基线打印用）：`task::read_psp/read_msp/thread_uses_psp/entry_signature_ok`；
  其他端口不必实现，`demo.rs` 中这些打印在 `#[cfg(feature = "arch-armv7m")]` 内。
- 新增端口无需了解 `kernel::sync`（信号量/互斥锁/优先级继承）或 `kernel::ipc` 的内部：它们只用
  `port` 钩子与 `sched` API，是架构无关的。
- `src/console.rs` 的平台后端按 `cfg(feature=...)` 分派：新 ISA 需实现自己的字节输出函数
  （ARM 是半主机 `SYS_WRITE0`；RISC-V 是 UART16550）以及 `console::exit` 的结束方式。

## 2. 与内核交互的规则（最容易出错的地方）

1. **切换永远发生在异常/陷阱边界**。内核只在 `kernel::port::critical` 之外调用端口的
   `request_switch` 钩子；而 `critical` 会把临界区内产生的切换请求延迟到最外层恢复中断之后。
2. **钩子安装顺序**：`platform::init()` 一开始就 `kernel::port::install(cpu::request_switch,
   cpu::irq_save, cpu::irq_restore)`，然后才注入 tick 频率、使能定时器中断。
3. **节拍中断路径**（端口自己的定时器 ISR/陷阱处理里）：
   ```text
   time::on_tick();                         // tick 计数 + 发布节拍事件（可能唤醒任务 → 置挂起）
   let need = sched::on_tick();             // 超时唤醒 / 时间片 / 更高优先级抢占判断
   if need || pending_switch {              // pending 可能由 on_tick 内部唤醒设置
       next = sched::on_context_saved(saved_frame);
       if next != saved_frame { switch_count += 1; }
   }
   ```
   `entered_count` 语义由端口定义（建议：每次进入与调度有关的定时器中断/同步切换请求 +1），
   但 `switch_count` 必须**只在 `next != saved_frame`** 时自增（同优先级轮转自测依赖它 ≥ 2，
   而"没有真正换任务"时不应虚增）。
4. **同步让出/阻塞**：线程上下文调用内核 API → `block_current/yield_now` → `request_switch`。
   Cortex-M 用 PendSV 惰性挂起；RISC-V 在 MIE=1 时用 `ecall` 同步陷入。若你的端口在陷阱/
   中断上下文（中断被屏蔽）中收到请求，**绝不能**直接再陷入/切换（会嵌套或让新任务继承
   `MIE=0`/屏蔽状态），必须只置挂起标志，由陷阱退出路径统一调用 `on_context_saved`。
5. **上下文句柄**对内核不透明；必须满足 `[stack_lower, stack_upper]`（闭区间）的 debug 断言。
   初始上下文与切换保存的上下文必须是**同一种格式**（新任务第一次恢复走的是同一条恢复路径）。
6. **每个任务一份入口寄存器捕获缓冲**（若实现类似 Cortex-M 的 R4–R11 验证）；至少不能
   共享可变捕获区导致互相覆盖。
7. 栈对齐按 ABI：Cortex-M AAPCS 8 字节；RV32/Linux/x86-64 SysV 16 字节。静态栈 `#[repr(align(N))]`。
8. 不要在端口/平台层打印日志以外的业务逻辑；更不要在中断里打印（半主机/UART 轮询都极慢）。

## 3. 新增一个架构端口的检查清单

- [ ] Cargo feature `arch-<name>`（如需要第三方运行时 crate 则作为可选依赖仅在该 feature 启用）。
- [ ] `src/arch/mod.rs` 接入 `pub mod` / `pub use ... as current`；与其它 `arch-*` 互斥
  （现有 `compile_error!` 已检查 armv7m/riscv32 同时启用；新模式请扩展检查）。
- [ ] `src/arch/<name>/`：`TaskStack`（填充图案 + 哨兵 + 高水位 + `prepare` 初始帧）、
  `start_first_task`、切换入口/返回、`switch` 计数、`cpu::{idle, irq_save, irq_restore, request_switch}`。
- [ ] 初始帧：入口地址、栈指针、状态字（如 xPSR.T / mstatus.MPP+MPIE）、返回地址设停机陷阱。
- [ ] 保存/恢复**全部**调用者可能依赖的寄存器（被调用者保存 + 特殊返回状态；异常帧硬件保存部分别重复/漏掉）。
- [ ] 新端口专用的定时器/中断控制器初始化（或交给 platform）。
- [ ] `console` 输出后端、`exit` 机制（自测退出码）。
- [ ] 链接脚本/启动代码：向量表或陷阱入口地址、入口符号、bss/data 初始化、栈顶符号、对齐。
- [ ] 构建：`cargo +stable build --target <triple> --no-default-features --features platform-<...>,selftest`。
- [ ] 跑同一套 `src/selftest.rs`：**22/22 通过**且 QEMU/模拟器退出码 0（至少 debug + release 各一遍）。
- [ ] 静态栈大小按端口可调（ARM 目前每任务 1024 字 = 4 KiB；RISC-V 同为 1024 字）。新增任务时注意自测全部任务同时驻留；用 `high_water_words()`/哨兵确认不溢出。
- [ ] 跑常驻演示几秒无 panic、报告与 IPC 日志正常。
- [ ] 在 `docs/<port>-log.md` 记录：帧布局、关键汇编说明、实测输出、已知限制、未验证事项。
- [ ] 更新 `docs/architecture.md` 状态表与 `KestrelOS_handover.md` 支持状态；**未跑过的不写成已支持**。

### 3.1 第二 ISA 的现成范例：RISC-V RV32IMAC（QEMU virt）

详见 `docs/riscv-port-log.md`。可直接复用的经验：

- RV32 裸机工具链：`rustup +stable target add riscv32imac-unknown-none-elf`；
  `.cargo/config.toml` 指定 `linker = "rust-lld"`、`-Tlink-riscv32.x`；
- 机器模式直启（`-bios none`），RAM `0x8000_0000`，CLINT `mtime` 10 MHz，`mtimecmp` 先写高半
  再写高/低避免误触发；UART16550 `0x1000_0000`；syscon test-finisher `0x0010_0000`；
- 陷阱入口是裸汇编：先 `addi sp` 再逐寄存器 `sw`（硬件不压栈），保存 `mepc/mstatus`，调用
  Rust 处理函数返回"下一帧指针"，恢复 `mepc/mstatus` → 恢复通用寄存器 → `sp = frame + size` → `mret`；
- `request_switch` 在 M 模式线程里是 `ecall`，在 `MIE=0` 的陷阱里只置挂起标志（见 §2.4）。

## 4. 新增一个芯片/板级平台（以 STM32F405 为例——尚未实现，仅路线）

1. 新建 `src/platform/stm32f405.rs` 与 feature；可复用 `arch-armv7m` 端口（异常/PendSV/PSP/
   SysTick 配置代码），但以下全部是**新事实**，必须查参考手册/数据手册确认，不得照抄 QEMU 常量：
   - 时钟树：HSE/HSI → PLL → SYSCLK/HCLK；SysTick 用 HCLK 还是 HCLK/8；实际频率与重装值；
   - Flash/RAM 地址与大小（F405 典型 Flash 1 MiB @ `0x0800_0000`，SRAM 192 KiB 分块 @ `0x2000_0000` 等——以具体型号手册为准）；
   - 链接脚本：向量表偏移、`memory.x`、`_stack_start`；启动文件（`cortex-m-rt` 的 `memory.x` 适配）；
   - 中断优先级位数（`NVIC_PRIO_BITS`）、SysTick/PendSV 最低优先级设置；
   - 调试控制台：UART 外设 + 引脚/波特率/时钟使能；或先保留 RTT/半主机（真实板无半主机）。
2. `platform::init()`：安装端口钩子 → `time::set_ticks_per_second(HZ)` → 配置优先级 → 启动定时器。
3. `console.rs` 增加该平台的字节输出后端；`host_nanoseconds()` 真实板返回 `None`（跳过宿主时钟比对）。
4. 验证：先只启动 + 打印（M1 等价）→ SysTick/tick（M2 等价，用 GPIO 翻转示波器或调试器验证周期）
   → 跑完整自测 → 真实硬件实时性测量（`docs/realtime.md` §3）。
5. 更新状态表：STM32F405 只有在实板或可信仿真通过后才写"已验证"。

### 4.1 STM32H743 / Cortex-M7 额外注意（未实现）

- FPU：若开启 FPU/任务可能用浮点，必须处理扩展异常帧（`EXC_RETURN` bit4）、`FPCCR` lazy stacking
  配置，并验证上下文保存；在实现并测试前应**编译期或启动期明确禁用**浮点任务，而不是静默破坏状态。
  当前 `thumbv7em-none-eabi`（无 `hf`）与 RISC-V 无 F 扩展目标都未启用 FPU。
- I/D-Cache、TCM（ITCM/DTCM）、AXI SRAM、外部 RAM 与 DMA 一致性：属于平台/驱动层，不得进入内核；
  DMA 缓冲需按 MPU/cache 属性做 clean/invalidate 或配置非缓存区域。
- MPU 区域保护（栈溢出隔离、用户态）：**ARM 已落第一切片**（MPU 默认开启 + `arm_no_access_guard` +
  `MemoryManagement` 捕获；见 `docs/logs/m7-protection-log.md`，负向用例 `./run.sh --neg mpu-guard`）；
  完整任务隔离仍**未实现**（`docs/known-issues.md` KI-001）。
  **RISC-V 侧也已实现并负向实测**（`src/arch/riscv32/pmp.rs`：锁定 NAPOT 条目、access fault 分类、
  `mtval`/`mcause` 报告；M 模式下必须 `L=1`，且锁定后到复位不可撤除）。
  新端口接入时：先读 `MPU_TYPE`/PMP 能力并写进平台记录，再谈护栏；负向测试统一走 `./run.sh --neg <case>`
  骨架（一个用例一次启动，判定 `FAIL-FAST` 出现且 `NEG_NOT_DETECTED` 不出现），用例加在 `src/negative.rs`。
- **任何严重 bug / 设计缺陷都要登记到 `docs/known-issues.md`**（`KI-xxx`、goto 锚点、🟥 OPEN 着重标记、
  修复写方案）；新端口发现的硬件差异同样登记。

### 4.2 雅特力（Artery）MCU

- 不同系列可能使用 Cortex-M0/M0+/M3/M4/M7 等不同内核、FPU/Cache/时钟树/启动流程各异；
  **不能假定全是 Cortex-M4**，也不能在没有具体型号资料时编写寄存器地址。
- 先确认具体系列/型号与内核，再选择/扩展架构端口与芯片平台；当前仅保留 Cortex-M 通用机制的解耦。

### 4.3 x86-64 / LoongArch / MIPS

- 各自需要独立端口：启动环境（UEFI/Multiboot/QEMU 直启等）、异常/中断模型、上下文帧
  （x86-64 `iretq` 帧/16 字节栈对齐；LoongArch CSR/异常；MIPS CP0 等）、定时器与串口。
- 先确认 Rust 稳定工具链目标与核心库支持、QEMU 机器，再动手；不要因为"都有 Rust target"
  就认为一个端口设计能覆盖。当前**均未开始**。

## 5. 端口常见故障速查

| 症状 | 可能原因 |
| --- | --- |
| 启动后毫无输出 | 向量表/入口符号错、链接脚本丢 `.text._start`、串口未初始化、`mtvec` 未对齐 |
| 第一个任务刚恢复就 HardFault/异常 | 初始帧格式与切换恢复格式不一致；xPSR.T / mstatus.MPP/MPIE 错；栈未对齐 |
| 任务能跑但定时器不再触发 | 切换时继承了 `MIE=0`/`PRIMASK=1`（在临界区/陷阱里直接切换了） |
| 唤醒不生效、任务睡到超时 | 登记等待者与阻塞不在同一临界区；唤醒位图/任务状态不一致 |
| 高优先级任务没有立即抢占 | `request_switch` 被延迟但未提交；端口只在 tick 边界检查需要切换 |
| 同优先级两任务只有一个在跑 | `pick_next` 轮转起点错；时间片到期未把当前任务放回就绪位图；`switch_count` 语义错 |
| 计时偏差 25 倍/10 倍 | 平台时钟频率/重装值与真实值不符（QEMU 25 MHz 不是 STM32 168 MHz） |
| `./run.sh --check` 报 kernel 有架构符号 | 把寄存器名/类型写进了 `src/kernel/`；改为通过 `kernel::port` 钩子请求 |
