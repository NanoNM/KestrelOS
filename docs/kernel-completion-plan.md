# 内核补全计划（把 KestrelOS 内核做到 "1.0 可用"）

> 目标（用户指令："将 os 内核完善到 100%"）：把 **内核层**（`src/kernel/` + 架构端口里与内核语义相关的部分 +
> `src/tasks.rs` 门面）补齐到与成熟小型 RTOS 内核同等的机制完整度，并为每一项给出**可复现的实测证据**
> （QEMU ARM/RISC-V 自测断言或负向测试；真实芯片可复测时再补实机）。
>
> 范围边界：**不包含** HAL/外设驱动（SPI/I2C/定时器…）、中间件（文件系统/网络/CLI）、C ABI —— 那些在
> `docs/flight-controller-roadmap.md` 的 M10–M14 与长期生态项里。本清单只解决"内核机制缺什么"。
>
> 规则照旧：每次只加一类能力；每项完成 = 代码 + 自测/负向断言 + QEMU 双 ISA 回归 + 文档（本文件勾选 +
> 下表进度 + `docs/known-issues.md` §3 追加 + README 数字同步）。未验证的不写成已完成。

## 0. "100%" 的定义

当且仅当下列 K1–K12 全部勾选 ✅、且以下回归同时成立：

```bash
./run.sh --check --selftest && ./run.sh --release --selftest && ./run.sh --lang en --selftest
./run.sh --arch riscv --selftest && ./run.sh --arch riscv --release --selftest
./run.sh --neg recursive && ./run.sh --neg unlock-not-owner && ./run.sh --neg mpu-guard
./run.sh --arch riscv --neg mpu-guard && ./run.sh --neg unpriv && ./run.sh --neg stack-overflow   # 后者 K3 引入
./hw.sh --selftest        # F407 release 实机通过（板子/探针可用时）
```

## 1. 清单与状态

### K1 — 周期延时 API（`vTaskDelayUntil` 对应物）✅
- `tasks::delay_until(deadline)`（绝对节拍、回绕安全）与 `tasks::delay_periodic(last_wake, period) -> next`。
- 断言 `api.delay_periodic_no_drift`（双 ISA）：周期 4 tick × 5 轮，每轮唤醒落在期望 ±1 tick 内、总耗时 ≤ 20+1 tick。
- 证据：ARM QEMU 27/27、RISC-V QEMU 25/25（debug/release/英文）。

### K2 — 运行时修改优先级（`vTaskPrioritySet` 对应物）✅
- `Task.priority` 改为原子量；新增 `Task::set_priority`、`sched::set_priority(index, prio)`（临界区内改基础优先级 →
  重算有效优先级（继承量按新基础重算）→ 若就绪任务应抢占则 `request_switch`）、`tasks::set_self_priority(prio)`。
- 断言 `api.set_self_priority_preempts`（双 ISA）：复用 `app_param` 任务（优先级 2，阻塞在 `PRIO_GO` 信号量）；
  orch（7）唤醒它后把自己降到 1 → 必须立即被抢占（助手置位 `PRIO_HELPER_RAN`）→ 恢复 7 并校验
  `priority()==effective_priority()==7`。diag：`armed=true lowered=true preempted=true restored=true prio_ok=true`。

### K3 — 运行时栈溢出检测（切换时检查哨兵 → 快速失败）✅
- `kernel::task::STACK_GUARD_WORD = 0xDEAD_BEEF` 成为内核层唯一常量，两个架构端口的 `TaskStack::prepare`
  都引用它写入栈底哨兵；新增 `Task::stack_guard_intact()`（volatile 读 `stack_lower` 一个字并比较）。
- `sched::on_context_saved` 在每次任务被换出（保存上下文）时检查该任务的哨兵：被破坏 →
  `crate::fail_fast(text::ASSERT_STACK_OVERFLOW)`（中文/英文两套文案都已加），正常路径只多一次 volatile 读+比较。
- 负向测试 `./run.sh --neg stack-overflow`（双 ISA）：测试任务把自身栈底哨兵改写为 `0x41414141` 后
  `yield_now()` 触发切换 → 必须 `FAIL-FAST: 任务栈溢出：…` 停机。若检查失效，任务会打印 `NEG_NOT_DETECTED` 并以非零码退出。
- 实测：`./run.sh --neg stack-overflow`（ARM debug）`OK: 负向测试通过`；`./run.sh --arch riscv --neg stack-overflow`
  `OK: 负向测试通过`；其余四条负向用例与 27/27、25/25 自测全部不回归。限制：只能发现"写到栈底最低一个字"的溢出
  （宽跳过的写入可能漏报；MPU 栈护栏是更严格的做法，见 K12）。

### K4 — 每任务可配置栈大小与栈池弹性 ⬜
- 现状：应用任务来自 6 块固定 4 KiB 静态栈，`stack_words` 只校验。目标：`task_create` 真正按 `stack_words` 从
  静态栈池切分（或提供多个尺寸的池槽），并导出每任务栈高水位 API 给用户。
- 断言：创建小栈任务（如 256 字）成功且高水位接近 256；超大请求仍被拒绝；应用任务数不回归（≥6）。

### K5 — 任务删除与槽位/栈池复用（`vTaskDelete` 对应物）⬜
- `tasks::task_delete_self() -> !`（清理内核对象/持有的锁、TCB 置 Dormant、归还栈槽与槽位）。
- 断言：创建→退出→再创建复用同一槽位/栈块不泄漏；删除时仍持有的互斥锁被内核代释放（参考非特权任务终止路径）。

### K6 — 软件定时器（守护定时器任务 + `Timer` API）⬜
- `Timer::new(period, oneshot/reload)`、`start/stop/reset`；守护任务由 tick 驱动到期唤醒；回调在守护任务上下文执行。
- 断言：单次/周期到期时间准确（±1 tick）、停止后不再触发、回调中不能用阻塞 API 的约定写入文档。

### K7 — 任务通知 / 事件组（轻量同步）⬜
- `tasks::notify(task_idx)` / `tasks::wait_notification(timeout)`（计数或位掩码语义），或 `EventGroup`（位等待/设置/清除）。
- 断言：ISR 投递的 tick 事件类场景能从阻塞中唤醒；超时语义正确；不使用动态内存。

### K8 — 互斥锁增强：递归 + 超时（KI-002 部分）⬜
- `Mutex::lock_timeout(Timeout)`（超时/被定向移交的仲裁）、可选递归计数（同一持有者重复加锁）。
- 断言：超时返回 `Timeout` 且不破坏继承链；递归 N 层需 N 次解锁才释放；非持有者解锁仍 fail_fast。

### K9 — FPU 上下文保存/恢复（KI-007；也是飞控路线 M8）⬜
- 目标切 `thumbv7em-none-eabihf`、`CPACR`、PendSV 惰性/显式保存 FPU 寄存器、初始 `EXC_RETURN` 语义。
- 断言：浮点任务交替运行结果逐位正确；现有断言不回归。

### K10 — tickless idle / 低功耗节拍 ⬜
- 空闲时根据下一个截止时刻重编程 SysTick（或平台提供的低功耗定时器）并在唤醒时补偿 tick；平台抽象一个 `tick_reprogram` 钩子。

### K11 — 运行时统计与可观测性 ⬜
- 每任务 CPU 周期/时间占用、上下文切换次数、栈高水位导出（`tasks::task_stats(index)`）；可选 `realtime` 探针显示。
- 注意：内核不得引用平台/架构标识符；通过 `kernel::port` 的抽象钩子取时间基（QEMU 可为空）。

### K12 — 保护域补全：按任务 MPU 区域 + 故障隔离策略（KI-001 剩余）⬜
- 每任务一组可配置 MPU 区域（或至少"非特权应用的通用创建 API" + 每任务栈护栏）；
- 特权故障的可配置降级（`fail_fast` 之外的策略需用户明确要求，默认仍停机）。

## 2. 不在本清单（另见 roadmap）

- HAL/驱动（SPI/DMA/UART/PWM/IWDG…）→ `docs/flight-controller-roadmap.md` M10/M11/M13
- C ABI、POSIX 层、shell、文件系统、网络栈、OTA → 长期生态项（README「对照成熟 RTOS」讨论）
- 优先级天花板/死锁检测、多核 SMP、动态内存：**明确不做**（见 roadmap §5）

## 3. 进度日志（追加式）

| 日期 | 项 | 结果 / 证据 |
| --- | --- | --- |
| 2026-12-19 | 计划建立 | 定义 K1–K12 与"100%"判据。 |
| 2026-12-19 | K3 | 栈底哨兵常量上收内核（`STACK_GUARD_WORD`）+ `Task::stack_guard_intact()` + `on_context_saved` 换出检查 → `fail_fast(ASSERT_STACK_OVERFLOW)`；新增负向用例 `--neg stack-overflow`（ARM debug 与 RISC-V QEMU 均 `OK: 负向测试通过`）；自测 27/27、25/25 与其余负向全部不回归。实机（F407）未复测（探针仍无响应）。 |
| 2026-12-19 | K1 + K2 | 实现 `tasks::delay_until/delay_periodic`、`Task.priority` 原子化 + `Task::set_priority` + `sched::set_priority` + `tasks::set_self_priority`；新增断言 `api.set_self_priority_preempts`、`api.delay_periodic_no_drift`。QEMU：ARM debug **27/27**、release 27/27、英文 all checks passed；RISC-V debug **25/25**、release 25/25；warning 0。**F407 实机复测未完成**（`probe-rs` 报 `Target device did not respond`，板子/探针当时无响应）；H743 未测。 |
