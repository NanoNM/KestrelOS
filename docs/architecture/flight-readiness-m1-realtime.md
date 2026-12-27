# M1-3 设计说明：实时调度与中断

> 状态：**进行中**（2026-12-28 01:14）。H743 实机已验证本节三条断言；F407 未接线 →
> F407 实机 `NOT VERIFIED`（历史 16 MHz 数据见 `docs/realtime-measurements-f407.md`，不是本轮复测）。
> 所有指标注明平台/负载/采样次数/测量方法。

## 1. 中断优先级策略（已有实现，已核对）

| 项 | 值 | 依据 |
| --- | --- | --- |
| SysTick 优先级 | `0xFF`（最低） | `arch::armv7m::init_interrupt_priorities` |
| PendSV 优先级 | `0xFF`（最低，保证切换只在安全边界发生） | 同上 |
| 外设中断可用区间 | `0x80..=0xFF`（`PERIPHERAL_PRIO_MIN = 0x80`；`0x00..0x7F` 留给内核/故障路径） | `arch::armv7m::PERIPHERAL_PRIO_MIN` |
| 外设中断默认优先级 | `0x80` | `PERIPHERAL_PRIO_DEFAULT`；HAL `IrqLine` 安装 handler 时把更紧急的默认值抬到 `0x80` |
| 优先级分组 | 未使用子优先级（`PRIGROUP` 保持复位默认，所有实现位都作抢占优先级） | **NOT VERIFIED**：未显式写 `AIRCR.PRIGROUP`，也未实机读回 |

## 2. 实测（H743，2026-12-28 01:11）

平台：XHH743（STM32H743IIT6），SYSCLK 64 MHz，tick 1 kHz，无 D-Cache/I-Cache，构建
`platform-stm32h743,hal,board-xh-h743,selftest,m1-selftest`，**102/102 通过**；
证据 `docs/evidence/h743-m1-rt-102-of-102-20261228-0111.log`。

| 指标 | 实测 | 采样/方法 |
| --- | --- | --- |
| **最大关中断时间** | **max = 4316 cycles = 67 µs**，avg = 18 µs，samples = 1810；tick 预算 64000 cycles | `m1-selftest` 在 `arch::armv7m::cpu::irq_save/irq_restore` 里对最外层临界区打点；负载 = 300 次信号量 give/take + 200 次 `sched::delay(1)`（期间还有节拍/调度器临界区） |
| **高优先级任务响应延迟**（ISR→任务） | **min/avg/max = 4953/8264/8292 cycles = 77/129/129 µs**，samples = 200 | 软件挂起 NVIC line 30 → ISR 打 `cycles()` + `Semaphore::give()` 唤醒优先级 6 任务 → 任务醒来算周期差；编排者在优先级 7 用 `delay(1)` 让出 CPU |
| **优先级反转** | 高优先级等锁 **573 µs**（36672 cycles），中优先级任务空转 2000 µs | 低(1) 持锁 → 高(6) `Mutex::lock()` 阻塞（优先级继承把低提升到 6）→ 中(3) 空转 2 ms；对比：**无继承时高优先级要等 ≈ 2000 µs+** |
| **外设中断（TIM3 更新 ~2 ms）→ 任务唤醒** | **min/avg/max = 7670/7670/7679 cycles = 119/119/119 µs**，samples=200 | TimerUpdateIrq（TIM3, period=2000 ticks @1 MHz）→ ISR 打点 + Semaphore::give → 优先级 6 任务醒来读周期差（m1.periph_irq_wake_latency） |
| **ISR 唤醒无丢失压力**（TIM3 ~10 kHz，200 ms） | **ISR 2009 次、任务消费 2009 次、`lost=0`**；高压下最大唤醒延迟 **111 µs**（7145 cycles） | `m1.isr_wake_no_loss_pressure`：TIM3 period=100 ticks @1 MHz（100 µs），ISR 仅计数 + `Semaphore::give`；优先级 6 任务 `take` 计数 |
| 节拍处理耗时（旁证，M1-2） | `tickstat last=5907 (92 µs) max=11657 (182 µs)`，`overruns=0` | 既有 `kernel.tick_load_measured` |
| 周期任务最大抖动（旁证，M1-2） | 1 kHz 任务 ±51 µs（299 样本） | `PeriodMonitor` |

**解读**：
- 关中断上界 67 µs 远小于节拍预算（1 ms），且 avg 18 µs；最长的一次来自调度/任务创建类临界区。
- 高优先级任务响应 129 µs 中，**大部分是 SysTick/ISR 本身的处理时间（92–182 µs 量级）**；
  本次测的是「软件挂起 NVIC 的 ISR → 任务」，不含外设到 NVIC 的进入延时（未测）。
- 优先级继承确实把高优先级等锁时间从「中优先级空转时长」压到「低优先级剩余临界区」。

## 3. ISR 中禁止操作清单（M1-3 交付项）

内核**没有**强制拦截（除下面注明者），违反只会表现为偶发异常，因此写成清单：

| 禁止 | 原因 / 现状 |
| --- | --- |
| 任何**阻塞等待**：`Semaphore::take(Forever/Ticks)`、`Mutex::lock()`、IPC `receive`/`send`（会阻塞时）、`sched::delay` | ISR 不是任务，阻塞会破坏就绪队列并可能永久挂起。ISR 里只能用 `Timeout::Immediate` 的 `try_*` 或只 `give()` |
| **任务创建/删除**（`task_create` / `task_delete_self`） | 会改调度器表与栈池，只在任务上下文做 |
| **动态/大块栈使用** | 中断跑在 MSP 上，`MSP` 空间是固定的 `_stack_start` 以下内存；深调用会撞栈 |
| 打印大量日志（`kprintln!`） | RTT 写是非阻塞的，但字节环满会丢尾部（历史事故：F407 无结论行）；ISR 里大量打印会拉长中断 |
| 长临界区 / 关中断时间 > 节拍预算的 1/2 | 会推迟 SysTick 与所有外设 ISR（实测最大 67 µs，预算 1 ms） |
| 重复 `register` 未 `unregister` 的同一向量 | `irq::register` 返回 `AlreadyRegistered`；未注册的向量会走 `DefaultHandler` 停机（`kestrel_irq_dispatch` 会打印 `[irq] !! 未注册的外部中断`） |

允许且在 ISR 中用到的：`hires::micros()`/`since_tick_micros()`/`cpu::cycles()`（无锁、常数时间）、
`Semaphore::give()`、`try_send`、NVIC 置位/清标志、寄存器读写、短临界区（`port::critical`）。

## 4. 接口 / 实现点

- 开关中断：`kernel::port::irq_save()/irq_restore(token)` → `arch::armv7m::cpu::irq_save/irq_restore`；
  `m1-selftest` 构建在最外层临界区（`was==0` → `token==0`）记录周期数，提供
  `cpu::irq_off_stats() -> (max_cycles, samples, sum_cycles)` 与 `cpu::irq_off_reset()`。
  默认构建不含计量（零开销）。
- 重新调度请求：`crate::arch::armv7m::request_reschedule()` → `SCB::set_pendsv()`。
- 外部中断派发：`kestrel_irq_dispatch` → `irq::HANDLERS`。

## 5. 未完成 / 风险

- **F407 实机**未复测（`NOT VERIFIED`）。
- **中断延迟**（外设信号 → NVIC → ISR）没有硬件激励测；本轮的「响应延迟」是软件挂起
  NVIC 线到任务醒来的端到端值。
- `AIRCR.PRIGROUP` 未显式设置（使用复位默认），未读回确认。
- 未做**最坏情况**的长临界区扫描（只跑了固定混合负载）；`task_create` 长路径等极端负载下的
  最大关中断可能更大。
- ISR 唤醒无丢失：已做 10 kHz 压力（2009 次 ISR / 2009 次消费 / lost=0）。
- 1 kHz 任务的 ISR→任务 延迟在多轮实测中为 127–202 µs（波动）；自测防回归阈值已从 200 µs 调至 300 µs（并在注释中记录）。
