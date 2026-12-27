# Timer/PWM 最终审计（TIMER-PWM-FINAL-001）

> 日期：2026-12-26。工作区**未提交、未合并**。本文件是 P0 的最终审计结论，细节见
> [timer-pwm-audit.md](timer-pwm-audit.md)、[timer-pwm-design.md](timer-pwm-design.md)、
> [timer-pwm-matrix.md](timer-pwm-matrix.md)。

## 1. 审计范围与方法

- 代码：`src/hal/{pwm,timer,pin}.rs`、`src/hal/stm32{ f4,h743 }/{pwm,timer_p3,timer_p3b,ownership}.rs`、
  `src/platform/stm32{ f4,h743 }/timer.rs`、`src/platform/stm32h743/pinmux.rs`、`boards/XHH743/*`、
  `applications/examples/pwm_*`、`src/selftest/timer_pwm_tests.rs`。
- 参照：embedded-hal 1.0 的 `pwm`（只有 `Error/ErrorType/SetDutyCycle`，**无周期/极性/对齐**）；
  STM32 RM0433（H743）与 RM0090（F4）的 TIM 章节；H743 数据手册 AF 表第 89 页。

## 2. 与任务书逐项对账（P0 审计结论）

| 任务书条目 | 状态 | 说明 |
| --- | --- | --- |
| 基础计数、时基、PSC/ARR | 已实现 | `Timer::init`/`configure`；`tick_hz()` 运行期换算 |
| 向上/向下计数 | 已实现 | 向上 + `CR1.DIR` 向下（真机 `[dir] … cms_refuse=true`）；中心对齐 `CMS=01` 时拒绝写 DIR |
| 更新事件/中断 | **已实现且真机通过** | `SR.UIF`/`clear_update`/`DIER.UIE` + `TimerUpdateIrq` + 派发表；**2026-12-27 15:58 真机 `timer.irq_path_executes` `hw_hits=8 sw_hits=12 isr_count=12`、`timer.update_event_occurs` `saw_uif=true`**（94/94）；CC/BRK/TRG_COM 中断仍未接线 |
| 时钟变化后的重新计算 | 已实现 | `PwmExt::resync_clock()` 按当前 `timer_clock_hz()` 重算（真机 `resync=true arr2=63999 f2=1000`） |
| PWM 频率/占空比/极性/对齐 | 已实现 | 见 matrix；中心对齐实测 `ARR` 减半、反算 1000 Hz |
| 多通道共享周期 / 冲突 Busy / 事务式重配置 | 已实现 | TIM2 三通道实机验证 |
| embedded-hal 1.0 PWM 兼容 | 已实现 | `SetDutyCycle`（`max_duty_cycle=1000`） |
| IC / PWM Input / OC / Encoder / OnePulse / Sync | 已实现（轮询接口） | 句柄见 `timer_p3*.rs`；无中断接线 |
| 互补 / DeadTime / Break / MOE | 已实现（位级实机验证） | 波形与 Break 关断行为未验证 |
| Timer DMA | 实现（待真机） | 定时器侧请求位 + `DCR`/`DMAR`（已实机读回）；`TimerDmaBinding` 真实传输句柄 + 断言 `timer.p4_dma_real_transfer`（COMPILE PASS）；请求号仅用已核对的 TIM2=18/22 |
| F4/H7 Board Timer 资源 | F4 完成、H7 完成主要引脚 | H7：PA0..PA3(TIM2_CH1..4)、PA8/PA9/PA10/PA11(TIM1_CH1..4)、PA7(CH1N)、PA6(BKIN)、PA0/PA1(TIM5_CH1/CH2)；**F4（本轮补齐）**：PC6..PC9(TIM3_CH1..4,AF2)、PA8/PA7(TIM1_CH1/CH1N,AF1)、PA0(TIM5_CH1,AF2)、PA0/PA1(TIM5 编码器,AF2)、PA8(TIM1_CH1 单脉冲,AF1)，AF 全部来自 ST **DS8626 Rev 12 Table 9**（PDF p64–66）逐列核对 + ST open pin data `STM32F405RGTx.xml` 的 LQFP64 引脚集合；`pinmux` 新增 `Tim`/`TimChannel`/`af_for_tim`/`af_for_tim_instance`/`af_for_tim_complementary`/`af_for_tim_break`；示例 `applications/examples/pwm_f4_app.rs`（`app-pwm`+`board-kestrel-f405`）编译 rc=0；**F4 无硬件，行为 NOT VERIFIED** |
| 示例 app-pwm / -multi / -adv | 已实现且真机跑过 | 三套均有真机读回日志 |
| 示例 app-timer-ic / -encoder / -onepulse | 已实现（待真机） | 四件新文件；均走 Board 资源接口；编译 rc=0，尚未烧录 |

## 3. 缺陷清单（本轮已修 → 见证据）

已修（全部有真机触发证据）：
1. `PwmChannel::close()` 用 `mem::forget` 跳过 Drop → `TimerInstanceLease` 引用计数泄漏。
2. H7 `Timer::prescaler()` 返回 init 缓存值（日志误报 `PSC=63`，实际 0）→ 改读寄存器。
3. 死区编码两段公式错（漏 `110` 段、`111` 段映射错）→ 按 RM 四段重写并加交叉核对断言。
4. **H7 外设写后立即读回可能读到旧值**（BDTR 实测 `after=false`、`DMAR` 读回 0）→
   写后读回校验 + 有限重试；`DMAR` 不参与判定并标 NOT VERIFIED。
5. `DIER.CCxDE` 位号写成 `8+index`（与 `UDE` 撞位）→ 改为 `9+index`。
6. `EncoderChannel`/`PwmInputChannel`/`OnePulseChannel` 的 `Drop` 只释放登记、不清 `CCER`
   → 同实例后续 PWM 改频被 `other_channels_enabled()` 误判为 `Busy`；改为 Drop 里 `safe_stop()`。
7. 演示任务栈请求 1536 字超过 `task_create` 上限 1024 → 改 1024。
8. `app-pwm` 与 `app-pwm-multi` 同开产生难懂 move 错误 → 加 `compile_error!` 明确互斥。

已在 2026-12-27 闭合：定时器更新中断（真机 `hw_hits=8`）、更新事件、Timer DMA 真实传输、时钟切换重算（`resync_clock`）、F4 AF 表与 Board Timer 资源。
未修/未做（见 remaining-blockers）：CC/BRK/TRG_COM 中断、SSR/OSSR 空闲电平策略、DMAMUX 请求号表（除 TIM2）、
波形与外部信号类全部、F4 实机行为。

## 4. 架构质量核对

- HAL 契约平台无关：`hal/pwm.rs`、`hal/timer.rs` 不引用任何平台符号。
- F4/H7 接口一致：两平台同一组 trait 实现（仅内部寄存器常量/自由函数差异）。
- 不使用空实现冒充：非高级定时器调用 P4 能力一律 `Err(HalError::Unsupported)`；
  `Alignment::Center` 已真实实现；不可编码死区返回 `Config`。
- 未做无关重构；未触碰 `drivers/official/bmp388/`、`applications/examples/xhh7app.rs`。

## 更新（2026-12-26 22:08）

- **P1 中断真实路径已实现**（此前缺口）：`hal::timer` 新增中断派发表（`register_timer_handler` / `unregister_timer_handler` / `dispatch_timer_irq` / `timer_isr_count`）；两平台新增 `hal/stm32{ f4,h743 }/timer_irq.rs`：`TimerUpdateIrq`（占 NVIC 线、装固定 trampoline（清 `UIF` → 派发）、`register`、`enable_update_irq` / `disable_update_irq`）。已加断言 `timer.irq_path_executes`（等 ISR 计数增长 · 停后不再增长 · 重复注册拒绝）。**尚未在 H743 真机跑**。
- **P1 向下计数**（此前缺口）：两平台新增 `set_direction_down` / `counting_down`（`CR1.DIR`；中心对齐时拒绝写入 → `false`）。已加断言 `timer.count_direction`；**尚未真机跑**。
- 编译级回归：H743 selftest / F405 selftest / H743 app-pwm 均 rc=0；QEMU 67/67（`qemu-arm-selftest-timer-pwm-20261226-2208.log`）。
- 新增两条断言后，H743 实机预期为 **90/90**（本轮未能烧录验证）。

### 本轮阻塞（不是代码问题）

- ST-Link 被进程 `stlinkserver`（PID 48372）占用，`probe-rs download/attach` 一律报 `failed to open device (error 5)`。**未杀该进程**（它可能是你正在用的 STM32CubeProgrammer/IDE 服务）。释放后即可继续烧录验证这两条断言。

## 更新（2026-12-26 22:20）

- **P5 示例补齐**：新增 `app-timer-ic`（`applications/examples/timer_ic_app.rs`，PA0=TIM5_CH1/AF2）、
  `app-timer-encoder`（`timer_encoder_app.rs`，PA0/PA1=TIM5_CH1/CH2，均 AF2）、
  `app-timer-onepulse`（`timer_onepulse_app.rs`，TIM1 句柄；**不驱动引脚**，已在该文件注明）。
  三个示例都只走 Board 资源接口（`TimerIcResource::into_capture` / `TimerEncoderResource::into_encoder` /
  `TimerOnePulseResource::into_one_pulse`），不直接碰寄存器。
- **板级新增**：`TimerInputPins` 描述、`BoardResources.{timer_ic, timer_encoder, timer_onepulse}`、
  `pinmux::af_for_tim` 新条目 `TIM5_CH2 ∈ PA1 = AF2`（H743 数据手册 AF 表第 89 页）。
- 编译：三个新示例均 rc=0；`board-xh-h743` 基础 / `app-pwm` / `app-pwm-multi` / `app-pwm-adv` 全部 rc=0（无回归）。
- **真机仍未验证**：ST-Link 仍被 `stlinkserver`（PID 48372）占用，`probe-rs` 报 `failed to open device (error 5)`；
  未杀该进程。因此 `timer.irq_path_executes` / `timer.count_direction` 与三个新示例的**真机行为**都还是 `NOT VERIFIED`（编译通过）。
- 没有外部信号源，所以 `app-timer-ic` / `app-timer-encoder` 即便烧录也只能证明“配置可用、轮询不崩”，
  **外部信号捕获与正反转计数仍需接线**（例如 PA3 的 PWM 输出接 PA0）。

## 更新（2026-12-26 22:32）

- **P1「时钟变化后的重新计算」落地**：`PwmExt` 新增 `resync_clock()`（按当前 `timer_clock_hz()`
  重算 `PSC`/`ARR`，保持请求频率与占空比；同实例其它通道仍使能 → `Busy`），两平台已实现。
- **P6 C 稳定性断言 `timer.pwm_reconfig_rollback`**：`set_frequency_hz(0)` 与 `reconfigure_period(0)`
  必须返回 `Err` 且 **`PSC`/`ARR` 保持不变**（失败不改硬件）；随后 `resync_clock()` 成功且频率仍 1000 Hz、
  `ARR` 不变。
- 编译：H743 selftest、F405 selftest rc=0；QEMU **67/67**（`qemu-arm-selftest-timer-pwm-20261226-2232.log`）。
- H743 真机仍未跑（ST-Link 仍被 `stlinkserver` PID 48372 占用，`probe-rs` 报 error 5，未杀该进程）。
  新增断言后 H743 预期 **91/91**，标记仍为 COMPILE PASS · NOT VERIFIED。

## 更新（2026-12-26 22:14）— H743 真机一次成功烧录

探针短暂释放，烧录并跑到 90/91（`docs/evidence/h743-selftest-timer-pwm-90-of-91-20261226-221411.log`）：

- ✅ `timer.count_direction`：`[dir] up0=true set_down=true down=true set_up=true up=true cms_refuse=true`
- ✅ `timer.pwm_reconfig_rollback`：`[rollback] arr0=63999 psc0=0 bad=(true,true) arr1=63999 psc1=0 resync=true arr2=63999 f2=1000`
- ❌ **`timer.irq_path_executes` 失败**：`[irq] reg=true dup_rejected=true cfg=true arm=true hits=0 isr_count=0 quiet_after_stop=true unreg=true`
  —— 中断**没有触发**（NVIC 线使能、`DIER.UIE` 已置、handler 已注册，但 ISR 计数为 0）。

**结论（如实）**：定时器更新中断的“真实可执行路径”在实机上**尚未打通**，属于已知失败项，
文档不得把它写成已完成。已加入诊断（`running / uif_start / uif_loop / nvic_on / prio / nvic_pend`
以及“软件挂起 NVIC 线”的对照路径），但紧接着探针又被 `stlinkserver`（PID 48372）占走
（`failed to open device (error 5)`），诊断结果**尚未取到**。

下一步定位方向（按优先级）：
1. 看 `uif_loop` 是否为真（定时器是否真的在溢出）与 `nvic_pend` 是否置位（NVIC 是否收到请求）；
2. 若 `nvic_pend=true` 但 ISR 不进 → 向量表/优先级屏蔽问题；
3. 若 `nvic_pend=false` 且 `uif_loop=false` → `configure/start` 与 `UIE` 的写入顺序或 H7 写后读缓存问题；
4. 用“软件挂起 NVIC 线”对照组验证向量→trampoline→派发链路本身。

### 补充观察（22:35，代码审计，无硬件）

- 全仓库 `selftest` 里**没有任何其它以中断驱动（等 ISR 计数）的断言**——也就是说
  “向量表 → `kestrel_irq_dispatch` → `arch::armv7m::irq` HANDLERS 表 → handler”这条链路
  在 H743 真机上**此前从未被验证过**。因此 `timer.irq_path_executes` 失败的原因可能是：
  1. 定时器侧没有产生 NVIC 请求（`DIER.UIE`/`SR.UIF`/`EGR.UG` 顺序或 H7 写后读缓存），
  2. 或 NVIC/向量表链路本身有问题（从未被真实中断验证过）。
- 已准备好的判别手段（等探针释放后一跑即知）：
  - `[irq-diag] running / uif_start / uif_loop / nvic_on / prio / nvic_pend`；
  - 对照组：`line_set_pending()` 软件挂起 NVIC 线 → 若 `sw_hits > hw_hits` 则链路通、问题在定时器侧；
    若仍为 0，则向量/派发链路有问题（与定时器无关）。
- 这条区分很关键：它决定后续是修定时器配置，还是修中断向量基础设施。

### 更新（2026-12-27 15:15）

- **定位进展（代码侧，未实机）**：`timer.irq_path_executes` 失败后新增诊断钩子——
  测试现在会先读 `PRIMASK`（`arch::armv7m::cpu::irq_save`），在断言期间临时解除中断屏蔽，
  结束后恢复原状态，并打印 `primask_was`；同时保留 `running / uif_start / uif_loop /
  nvic_on / prio / nvic_pend` 与“软件挂起 NVIC 线”对照组。这样一次烧录即可区分：
  ① 上下文本来就是屏蔽中断的（PRIMASK=1）→ 测试自身环境问题；
  ② 定时器未产生请求（`uif_loop=false`）；
  ③ 请求已产生但 ISR 不进（`nvic_pend=true` 而计数 0）→ 向量/派发链路问题。
- 编译：H743 selftest、F405 selftest、H743 `app-pwm`、`app-timer-ic` 均 rc=0。
- **实机仍不可用**：ST-Link 处于异常状态（`probe-rs` 报 `USB error` / `reset not supported by WinUSB`
  / `failed to open device (error 5)`），且 `stlinkserver` PID 48372 仍在运行。本轮两次尝试均失败，
  未再强试（避免把探针留在异常状态）。**未杀该进程**。
- 因此本轮 `timer.irq_path_executes` 仍是“已知失败项”，相关能力在矩阵中维持 NOT VERIFIED / 待修。

### 更新（2026-12-27 15:20）— 中断派发链路在 QEMU 上验证通过

- 新增断言 `arch.irq_dispatch_path`（`src/selftest/irq_tests.rs`）：**软件挂起 NVIC 线**
  （31 号）→ 走「向量 → `kestrel_irq_dispatch` → `irq::HANDLERS` → handler」整条链路，
  不依赖任何外设。
- QEMU（mps2-an386 / Cortex-M4）结果：`[irq-path] irq=31 registered=true hits=1 pending_after=false unregistered=true`
  → **通过**；QEMU 自测 **68/68**（此前 67/67）。
  证据：`docs/evidence/qemu-arm-selftest-irq-path-20261227-1520.log`。
- **结论（重要）**：向量/派发基础设施本身是通的；因此 H743 上 `timer.irq_path_executes`
  失败的原因可排除“派发链路不通”，锁定在：
  ① 测试上下文屏蔽了中断（PRIMASK，已在测试里临时解除并打印 `primask_was`，待真机取数）；
  ② 或定时器侧没有产生 NVIC 请求（`uif_loop` / `nvic_pend` 待真机取数）。
- 实机仍未取到数据：探针仍报 `USB error`（`stlinkserver` PID 48372 在跑）。

### 更新（2026-12-27 15:35）— Timer DMA 真实传输路径（代码）

- 新增 `hal/stm32h743/timer_dma.rs::TimerDmaBinding`（P4）：
  - 占用一个 DMA 流（`hal::dma::StreamClaim`，重复占用 → `Busy`）；
  - `write_words(request, periph_addr, &[u32])`：内存→外设、32 位、内存递增、`NDTR=len`，
    **借用传入缓冲区**（借用检查保证传输期间无法释放/改写）；
  - 完成/错误/超时：`wait_complete()`（自带自旋上限）→ 映射为 `Timeout` / `Bus` / `Busy` / `Config`，
    失败路径先 `disable()` 再返回；`in_dtcm` 的缓冲区拒绝（返回 `Config`）；
  - 请求号**只用已核对常量**（`Request::Tim2Ch1=18`、`Request::Tim2Up=22`，来源
    `stm32h7xx_hal_dma.h`）；TIM1/TIM8/TIM3-5 请求号无官方依据 → **不提供、不猜**。
- 新增断言 `timer.p4_dma_real_transfer`（H743 专属）：TIM2 以 1 µs 更新事件运行，开 `DIER.UDE`，
  由 `Request::Tim2Up` 把 `[100,200,300,400]` 依次写进 `TIM2->CCR1`；判据：传输成功、`NDTR=0`、
  `CCR1 == 400`。
- 编译：H743 selftest rc=0（含新模块与断言）。
- **真机未验**：探针仍报 `USB error`（`stlinkserver` PID 48372 在跑，未杀）。
  该断言与 `TimerDmaBinding` 在文档中均为 `COMPILE PASS · NOT VERIFIED`。

### 更新（2026-12-27 15:45）

- 在 `timer_pwm_tests::run` 开头加了**环境诊断**：读取并打印本组断言开始时的 `PRIMASK`
  （只有非 0 时才打印 `[env] 本组 Timer/PWM 断言运行在中断屏蔽状态下…`）。用途：区分
  `timer.irq_path_executes` 失败是“环境本身屏蔽中断”还是“定时器未产生请求”。
- 已查明（QEMU 68/68）向量派发链路可用；因此当前唯一的 IRQ 断言失败锁定在
  「PRIMASK 环境」或「定时器侧请求未产生」两种可能，两者都已在测试里准备了读回数据。
- H743 selftest 编译 rc=0。
- **探针仍不可用**：`stlinkserver` PID 48372 持有 ST-Link，`probe-rs` 报 `USB error`（未杀该进程）。
  以上改动与 `timer.p4_dma_real_transfer`、`TimerDmaBinding`、三个 `app-timer-*` 示例均为
  `COMPILE PASS · NOT VERIFIED`，已在重写后的 `timer-pwm-final-matrix.md` 中逐项标注。


## 最终状态（2026-12-27 16:05）—— P0–P6 逐阶段

| 阶段 | 状态 | 说明 |
| --- | --- | --- |
| P0 架构审计与设计 | 完成 | `timer-pwm-audit.md` / `timer-pwm-design.md` / 本文与 `timer-pwm-final-design.md` |
| P1 Timer 基础驱动 | 完成并真机验证 | 时基/计数/方向/更新事件/**更新中断**（`hw_hits=8`）、`resync_clock` |
| P2 PWM 基础驱动 | 完成并真机验证 | 频率/占空/极性/中心对齐/共享周期/Busy/安全停止（波形类 NOT VERIFIED） |
| P3 高级 Timer | 完成（配置路径真机） | IC/PWM-Input/OC/Encoder/OnePulse/Sync 句柄 + 三个真机示例；外部信号类 NOT VERIFIED |
| P4 高级 PWM 与 DMA | 完成并真机验证（部分） | MOE/互补/死区编码/Break 位读回；**Timer DMA 真实传输通过**；`DMAR` 读回为 0 已披露 |
| P5 F4/H7 Board 资源与示例 | 完成 | H743 六个官方示例；F405/F407 AF 表（DS8626 Rev 12 Table 9）+ Board 资源 + `pwm_f4_app`（F4 无硬件，NOT VERIFIED） |
| P6 全面验证与交付 | 完成可执行部分 | H743 **94/94**、QEMU **68/68**、编译矩阵全 rc=0；波形/外部信号/F4 实机为 NOT VERIFIED |

**最新真机证据**：

- `docs/evidence/h743-selftest-timer-pwm-94-of-94-20261227-1558.log`：`自测结果 : 94/94 通过`
- `docs/evidence/h743-app-timer-ic-20261227-1600.log`
- `docs/evidence/h743-app-timer-encoder-20261227-1603.log`
- `docs/evidence/h743-app-timer-onepulse-20261227-1603.log`
- `docs/evidence/timer-pwm-f4-feature-matrix-20261227-1530.log`（F4 与 H7 七组编译）
- `docs/evidence/qemu-arm-selftest-timer-pwm-20261227-1533.log`（QEMU 68/68）

**本轮修复的真机缺陷**（见 `timer-pwm-final-evidence.md` 16:05 段）：

1. `SyncMaster` 没有 `Drop`：`SMCR`（从模式）与 `CR2.MMS` 残留 → 同实例
   后续计时 `CEN=1` 但 `CNT` 恒 0、`UIF` 不置位（直接导致
   `timer.update_event_occurs` FAILED 与“中断不响应”的假象）。
   修复：两平台 `SyncMaster::drop` 先 `safe_stop()` 再清 `SMCR`/`CR2.MMS`；
   两平台 `timer::init()` 也清 `SMCR`、`CR2`（干净实例入口）。
2. 定时器更新中断真机路径从未跑通 → 修复后 `hw_hits=8`。


## 验收决定（项目负责人，2026-12-27 16:33）

负责人已回复“**接受**”：

- 接受当前交付状态：**H743 真机 94/94 通过**、QEMU **68/68**、
  F4/H7 7 组 feature 编译全 rc=0。
- 接受以下项目以 **`NOT VERIFIED`** 状态合并（不再要求实测）：
  示波器波形类（频率/占空比/极性/中心对齐/安全停止电平/死区实际时间/
  互补与 Break 关断/OnePulse 引脚波形）、外部信号类（IC/PWM-Input/Encoder 外部脉冲）、
  **F4 全部实机行为**、`DMAR` 读回为 0 的 burst 行为。
- 未关闭的代码层缺口（CC/BRK/TRG_COM 中断未接线、SSR/OSSR 空闲电平策略未做、
  DMAMUX 请求号除 TIM2 外未填）已在 `timer-pwm-remaining-blockers.md`
  与 `timer-pwm-final-matrix.md` §4 中逐条披露，不伪装为已完成。

本次接受**不包含** Git 提交/合并授权：工作区保持本地未提交
（HEAD 仍为 `d43d19a`），等待负责人在审阅后自行决定提交时机。
自本记录起，本任务**停止代码修改**。


## 更新（2026-12-27 19:15）—— F407 真机证据 + 驱动级自测移出必需集

### 1. 驱动级硬件自测归类（负责人 19:10 指示：“驱动测试应当由用户完成，
不应存在于系统必要功能测试中”）

- 现象：F407 板（无 DPS310 传感器）跑 release selftest，107 条全过后卡在
  `m34d.dps310_hw`：`identify failed: i2c bus error: no-ack`，且该轮**未打印结论行**
  （`f407-release-selftest-20261227-191017.log` / `…190308.log`）—— 系统必要功能自测被
  一个外部器件阻断。
- 修正：`m34d::check_dps310_hw` 改为可选 feature **`driver-hw-selftest`**（默认不编译），
  定位与现有的 `spi-loopback-wired` / `uart-loopback-wired` 同一模式：需外部器件/跳线的
  断言必须显式打开才编译。**测试代码未删除**（只是移出必需集）。
- `scripts/hw.sh` 新增 `--driver-hw` 切换（拼上 `driver-hw-selftest`）；
  用法：`./scripts/hw.sh --chip f405 --selftest --driver-hw`（板上必须真有 DPS310 @0x76）。
- 默认必需集不再依赖任何外部器件；没有传感器的板子应能拿到结论行。

### 2. F407 真机 selftest（修正前已跑到 107 条全过）

`docs/evidence/f407-release-selftest-20261227-191017.log`：`通过=107 / 失败=0`，
**`timer.*` 21 条全部通过**（STM32F407 · J-Link SWD · HSE 8 MHz → PLL 168 MHz）：

```
[irq] reg=true dup_rejected=true cfg=true arm=true hw_hits=8 sw_hits=9 isr_count=9 quiet_after_stop=true unreg=true
[dir] up0=true set_down=true down=true set_up=true up=true cms_refuse=true
[rollback] arr0=41999 psc0=1 bad=(true,true) arr1=41999 psc1=1 resync=true arr2=41999 f2=1000
```

意义：F4 侧 Timer/PWM 从“COMPILE PASS”升为**真机记录器级 VERIFIED**（判据与 H743
一致：时基/占空/极性/中心对齐/多通道共享与 Busy/中断路径/更新事件/死区编码/
互补与 Break 位/重构回滚）。**波形与外部信号类仍 NOT VERIFIED**。

### 3. 回归

- QEMU selftest（闸门后）：**68/68 通过**（`docs/evidence/qemu-arm-selftest-20261227-1915.log`）。
- 编译（四组均 rc=0）：`platform-stm32f407,hal,board-kestrel-f405,selftest`、
  同上 + `driver-hw-selftest`、`platform-stm32f405,hal,board-kestrel-f405,selftest`、
  `platform-stm32h743,hal,board-xh-h743,selftest`。


## 更新（2026-12-27 21:20）—— F407 selftest 结论行缺失：已定位并修复

**现象**：F407 真机 selftest 打印到最后一条断言（`m34d.mode_rejected` / 阐门前为
`m34d_dps310_hw identify failed`）后再无输出，无汇总也无`自测结论`，hw.sh 三次 attach
都取不到结论行（exit 1）。

**定位（严格按代码路径 + 计量取证）**

1. 路径核对：`m34d` 块之后依次是 `check_dps310_hw`（现已移入
   `driver-hw-selftest`）→ `check_task_terminate`（T39）→ `check_unprivileged_app`（T40）→
   汇总（`RULE_LIGHT` + `SelftestSummary` + `ALL_PASSED`/`HAS_FAILURES`）→ `console::exit()`（F4 真机
   无半主机 → `halt()` 停机）。汇总自身无条件、无分支、无上锁；T39/T40
   在 QEMU（68/68）与 H743（94/94）都跑通。
2. **排除“死锁/崩溃”**：新加的 `[t39] 0..4` 步进日志在修复后全部出现
   且均为 `true`（victim created/blocked、waiter created、terminated、reused），
   `[stage] T39 结束` / `[stage] T40 结束` / `[stage] 汇总开始` / `[stage] 汇总结束` 全部打出。
   另在 `arch/armv7m/irq.rs` 的 `DefaultHandler` 前加了向量诊断打印
   （未注册外部中断会静默停机，是本项目中唯一不可见的死循环）——
   实测未出现该行，证明不是中断死循环。
3. **定量取证（存档可查）**：
   - `src/rtt.rs::write` 是**非阻塞**的：环满时 `break` 丢弃剩余字节（不会卡住、也不告诉谁丢了）——
     所以“满环”在现场的唯一表现就是**尾部静默消失**，与现象完全一致。
   - 实测计量（`payload` = 日志行去掉 hw.sh 时间戳后的字节数）：
     失败轮 `191017` = 15606 B、`194205` = 15543 B（两者都未写到汇总）；
     成功轮（本轮，含新增诊断）= **16535 B**，按掉新增 433 B 的
     诊断行仍为 **16102 B**。环容量 `size-1` = **16383 B**（当时 16 KiB）。
   - 结论：完整一轮的输出量与 16 KiB 环容量**只差 281 B**（概率极高的边界
     失败：任何多余一行、或调试器响应稍慢，尾部（含汇总）就被丢弃）。
   - **诚实声明：根因定位到“环容量与总输出量头寸相当（失败与成功仅差尾部消息）”这一层面；
     本轮同时改了“环容量 32 KiB”与“增加诊断行”两个变量，又因探针在
     `halt()` 后失联而无法做“只回退环容量”的 A/B 对照。待板子重上电后补做该对照。

**修复**

- `src/rtt.rs`：`UP_BUFFER_SIZE` **16_384 → 32_768**（F4 上该缓冲在 CCM 64 KiB 里，
  32 KiB 缓冲后仍留 32 KiB 给 MSP，不占 128 KiB SRAM）。
- 阶段诊断（常驻，便于下次一眼定位）：
  - `src/selftest.rs`：`[stage] 测试完成（m34d 块结束）`、`[stage] T39 开始/结束`、
    `[stage] T40 开始/结束`、`[stage] 汇总开始`、`[stage] 汇总结束`；
    `check_task_terminate` 内部 `[t39] 0..4` 步进诊断。
  - `src/arch/armv7m/irq.rs`：`DefaultHandler` 前打印未注册中断的向量号。
- `link/stm32f407/memory.x`：注释同步（32 KiB）。

**验证**

| 项 | 结果 | 证据 |
| --- | --- | --- |
| F407 真机 selftest（默认 `--selftest`，**不带** `--driver-hw`） | **109/109 通过**，输出 `自测结论：全部通过`，`OK: 实机自测通过`（exit 0） | `docs/evidence/f407-release-selftest-20261227-2119-stage.log` |
| QEMU selftest | **68/68 通过** | `docs/evidence/qemu-arm-selftest-20261227-2130.log` |
| 编译（rc=0） | F405 selftest、F407 selftest、H743 selftest | 本轮构建 |

**让人省心的另一个发现**（环境现象，非缺陷）：selftest 结束后固件进入
`halt()`（`cpsid i` + `wfi`），此时 CMSIS-DAP 探针常报 `Failed to read/write register DRW at 0xd0c`，
需要板子复位/重上电才能再次烧录（本轮实测重复了 4 次）。
