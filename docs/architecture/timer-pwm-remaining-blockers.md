# Timer/PWM 剩余阻塞项与依赖（TIMER-PWM-FINAL-001）

> 按任务书 §四（资料与硬件约束）、§六.3/§六.4：遇到阻塞**不停止**其它工作，但不得猜测、不得虚报。
> 本文列出当前所有阻塞项、已尝试的替代方案、以及需要什么才能解锁。

## 1. 硬件类阻塞

| 阻塞项 | 需要的条件 | 已做的替代 |
| --- | --- | --- |
| 示波器 8 档数值（50/400 Hz、1 kHz、20 kHz；脉宽与直流平均值） | 示波器 | 用 PSC/ARR/CCR 反算（误差 0‰）、8 档轮播固件就绪 |
| 占空比 0/25/50/75/100% 实际波形 | 示波器 | `pwm_duty_bounds` + 反算占空比读回 |
| 极性实际电平方向 | 示波器 | `CCxP` 位往返断言 |
| 中心对齐实际波形 | 示波器 | `CMS=01`、`ARR` 减半、反算 1000 Hz 断言 |
| 安全停止后 PA3 电平 | 示波器 | 使能掩码读回 0 |
| IC / PWM-Input 外部信号 | 跳线（如 PA3 输出 → PA0/TIM5_CH1 或 PA1/TIM5_CH2） | 句柄 + 寄存器配置断言 |
| Encoder 正反转计数 | 两路外部脉冲（PA0/PA1 = TIM5_CH1/CH2，均 AF2，已核对） | 句柄独占 + 配置断言 |
| OnePulse 引脚波形 | 示波器接 PA8（TIM1_CH1，AF1） | `OPM` 自动停 + UIF 断言 |
| 互补 PWM / 死区实际时间 | 示波器接 PA8/PA7 | `CCxNE`、`DTG` 读回断言 |
| Break 关断行为 | PA6（TIM1_BKIN，AF1）可被拉低 + 示波器 | `BKE/BKP/BKF` 位读回断言 |
| ~~Timer DMA 真实传输~~ | **已解除（2026-12-27）** | `timer.p4_dma_real_transfer` 真机通过：`Request::Tim2Up` 把 `[100,200,300,400]` 写进 `TIM2->CCR1`，`NDTR=0` `CCR1=400` |
| 中断：UP 已实现并真机通过（`hw_hits=8`）；CC/BRK/TRG_COM 仍未接线 | 需新增 handler 派发表与 trampoline | `DIER`/`SR` 位读写 + 断言 |
| F4 全部实机项 | F4 硬件板 | 编译通过（无实测） |

## 2. 资料类阻塞

1. ~~**F4 数据手册 AF 表 / ST open pin data XML**~~ **已解除（2026-12-27）**：
   已下载 ST **DS8626 Rev 12**（`%TEMP%\f405ds.pdf`，Table 9「Alternate function mapping」p64–66）
   与 ST open pin data `STM32F405RGTx.xml`（LQFP64 共 64 引脚）。据此完成
   `src/platform/stm32f4/pinmux.rs` 的 Timer AF 表与 `boards/kestrel_f405` 的 Timer 资源登记，
   并新增 F4 示例 `applications/examples/pwm_f4_app.rs`（均编译通过）。
   遗留：F4 无硬件，行为 **NOT VERIFIED**。
2. **DMAMUX 请求号表**：仓库仅有 `Tim2Ch1=18`、`Tim2Up=22` 两个已核对的常量。
   TIM1/TIM8/TIM3-5 的请求号无本地权威来源，未填。
   解锁：提供 `stm32h7xx_hal_dma.h`（`DMA_REQUEST_TIMx_*`）或 RM0433 的 DMAMUX 章节截图/文本。

## 3. 代码层未完成项（非阻塞，但本轮未做）

- ~~示例 `app-timer-ic` / `app-timer-encoder` / `app-timer-onepulse`~~ **已实现**（编译 rc=0，
  待真机取证）。
- ~~向下计数（`CR1.DIR`）~~ 已实现（`set_direction_down`/`counting_down` + 断言 `timer.count_direction`）；
  ~~时钟切换后的重算~~ 已实现（`PwmExt::resync_clock`）；SSR/OSSR 空闲电平策略仍**未做**。
- ~~中断 handler 注册模型~~ 已实现（`hal::timer` 派发表 + 两平台 `TimerUpdateIrq`），
  但 H743 真机上更新中断**尚未触发**（见 §1）。

## 4. Git 工作区状态

- 全部改动停留在本地工作区，**没有 commit、没有 merge、没有 push、没有 reset/clean**。
- 注意：`docs/evidence/results.jsonl` 与 `docs/evidence/h743-release-app-*.log` 是**项目负责人自己的日志**，
  进入工作区修改但非本轮写入，提交前需由负责人决定去留。

## 5. 合并前风险（给人看）

1. **未实测部分面积不小**：波形/外部信号/DMA 传输/F4 全部——合并前应明确“可接受 NOT VERIFIED 合并”。
2. **中断未接线**：若上层应用期望中断驱动的 IC/编码器，当前只能轮询。
3. **H7 写后读缓存行为**：所有“写配置-立即读回”的地方都已改为带重试；新增代码必须沿用该模式。
4. **`DMAR` 写后读回为 0** 已披露；若后续做 DMA burst，需要重新验证该行为。
5. **F4 无硬件**：F4 Timer 资源已按 DS8626 Table 9 逐列登记并编译通过，但**没有任何 F4 实机
   日志**；合并前必须明确接受「F4 = COMPILE PASS · NOT VERIFIED」。

## 更新（2026-12-26 22:32）

- **P1「时钟变化后的重新计算」落地**：`PwmExt` 新增 `resync_clock()`（按当前 `timer_clock_hz()`
  重算 `PSC`/`ARR`，保持请求频率与占空比；同实例其它通道仍使能 → `Busy`），两平台已实现。
- **P6 C 稳定性断言 `timer.pwm_reconfig_rollback`**：`set_frequency_hz(0)` 与 `reconfigure_period(0)`
  必须返回 `Err` 且 **`PSC`/`ARR` 保持不变**（失败不改硬件）；随后 `resync_clock()` 成功且频率仍 1000 Hz、
  `ARR` 不变。
- 编译：H743 selftest、F405 selftest rc=0；QEMU **67/67**（`qemu-arm-selftest-timer-pwm-20261226-2232.log`）。
- H743 真机仍未跑（ST-Link 仍被 `stlinkserver` PID 48372 占用，`probe-rs` 报 error 5，未杀该进程）。
  新增断言后 H743 预期 **91/91**，标记仍为 COMPILE PASS · NOT VERIFIED。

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


## 验收状态（2026-12-27 16:33）

项目负责人已接受“**波形/外部信号/F4 实机 = NOT VERIFIED**”合并（见
`timer-pwm-final-audit.md` 末尾“验收决定”）；上面 §1–§5 的条目依然成立，只是不再
作为合并前的强制门槛。**Git 提交/合并仍未授权**：工作区保持本地未提交。


## 更新（2026-12-27 19:15）—— F4 真机与驱动自测归类

- **F4 实机部分解除**：STM32F407、J-Link 真机 selftest 跑到 `通过=107 / 失败=0`，
  `timer.*` 21 条全部通过（`docs/evidence/f407-release-selftest-20261227-191017.log`）。
  F4 仍未验的只剩：引脚上的**实际波形**、IC/编码器的**外部脉冲**、死区实际时间、
  Break 关断行为、F4 侧 Timer DMA（`TimerDmaBinding` 仅 H7 实现）。
- **驱动级硬件自测不再是必需集的门槛**：`m34d.dps310_hw` 移入可选 feature
  `driver-hw-selftest`（`./scripts/hw.sh --chip f405 --selftest --driver-hw`）。
  F407 板无 DPS310 传感器时不会再因“器件不在”拿不到结论行。
  （F405 板上有 DPS310，想跑该断言时加 `--driver-hw`。）
