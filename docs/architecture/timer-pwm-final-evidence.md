# Timer/PWM 最终证据索引（TIMER-PWM-FINAL-001）

> 全部日志在 `docs/evidence/`，均为本轮实际运行产生；未产生日志的能力一律不列入已验证。
> 硬件：XH-H743（STM32H743IIT6）+ ST-Link V2（probe-rs 0.32.0，RTT console）。无示波器、无 F4 板。

## 1. H743 真机 selftest（递增证据链）

| 日志 | 结果 | 新增断言 |
| --- | --- | --- |
| `h743-selftest-timer-pwm-75-of-78-20261226-202522.log` | 75/78 | 首次上机（2 条测试自身写法错） |
| `h743-selftest-timer-pwm-78-20261226-202830.log` | 78/78 | 修 `close()` 引用计数泄漏 |
| `h743-selftest-timer-pwm-79-20261226-203251.log` | 79/79 | `timer.p3_config_primitives` |
| `h743-selftest-timer-pwm-80-20261226-203458.log` | 80/80 | `timer.one_pulse_completes` |
| `h743-selftest-timer-pwm-83-20261226-210610.log` | 83/83 | `p3b_handles`、`p4_dead_time_encoding`、`p4_advanced_gating` |
| `h743-selftest-timer-pwm-84-20261226-211428.log` | 84/84 | `p4_dma_bits` |
| `h743-selftest-timer-pwm-85-20261226-213143.log` | 85/85 | `pwm_center_alignment` |
| `h743-selftest-timer-pwm-86-20261226-213340.log` | 86/86 | `pwm_polarity_roundtrip` |
| `h743-selftest-timer-pwm-87-20261226-213556.log` | 87/87 | `p4_break_config` |
| `h743-selftest-timer-pwm-88-20261226-213902.log` | **88/88** | `pwm_frequency_sweep`（六频率点误差 0‰）+ 修 P3 句柄 Drop 不清 CCER |

**17 条 `timer.*` 断言清单**：`channel_claim_exclusive`、`channel_claim_bounds`、
`instance_lease_refcount`、`pwm_multi_channel_and_conflict`、`pwm_second_channel_freq_mismatch_busy`、
`pwm_duty_bounds`、`pwm_close_releases`、`one_pulse_completes`、`p3_config_primitives`、
`p4_dead_time_encoding`、`p4_advanced_gating`、`p4_dma_bits`、`p3b_handles`、`pwm_center_alignment`、
`pwm_polarity_roundtrip`、`p4_break_config`、`pwm_frequency_sweep`。

## 2. H743 真机应用日志

| 日志 | 结论 |
| --- | --- |
| `h743-pwm-pa3-scope-1to8-20261226-204327.log` | PA3=TIM2_CH4：MODER=AF、AFRL=1、CCER=0x8、PSC=0、ARR=1279999、CCR=64000 → 50 Hz/50‰ |
| `h743-pwm-pa3-scope-8steps-20261226-205831.log` | 8 档轮播（负责人目测 50/400/1k/20k 与 5/7.5/10/50/75%） |
| `h743-pwm-multi-tim2-20261226-211834.log` | TIM2 三通道共享 `ARR=63999`；冲突 → Busy；全停后 `reconfigure_period(2000)` Ok，`ARR=31999`、`enabled_mask=0xB` |
| `h743-pwm-adv-tim1-20261226-212509.log` | TIM1：MOE 默认 false；`CCxNE` true；`DTG=128`；死区 129 → Config；`set_main_output(true)` → MOE true |

## 3. 回归

| 日志 | 结果 |
| --- | --- |
| `qemu-arm-selftest-timer-pwm-20261226-2138.log` | QEMU（mps2-an386）**67/67** |
| `timer-pwm-feature-matrix-20261226-212729.log` | 8 个 feature 组合 **rc=0** |

## 4. 证据边界（重要）

- 以上全部是**寄存器读回**与**应用打印**证据，**不是波形测量**。任务书 §四.5 明确：
  寄存器读回不能代替真实波形测量 → 所有波形类条目在矩阵中保持 `NOT VERIFIED`。
- 负责人示波器目测（“有输出、档位随请求变化”）记录在 `timer-pwm-matrix.md`，标为 PARTIAL，无数值。
- 未产生任何 F4 实机日志（无硬件）。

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

### 更新（2026-12-27 15:35）—— F405/F407 Timer AF 表 + Board 资源 + F4 PWM 示例

**资料获取（ST 官方，全部本地留档于 `%TEMP%`）**

1. `STM32F405xx/STM32F407xx` 数据手册 **DS8626 Rev 12**（`%TEMP%\f405ds.pdf`，2 792 056 字节，
   206 页），`Table 9. Alternate function mapping` 在 PDF **第 64–66 页**（Port A / Port B / Port C），
   表头 AF 列含义：AF1 = TIM1/TIM2、AF2 = TIM3/4/5、AF3 = TIM8/9/10/11。
2. ST open pin data `STM32F405RGTx.xml`（`%TEMP%\f405rg.xml`，23 077 字节，LQFP64）用于确认
   **封装实际引出的引脚集合**（64 引脚：PA0..PA15、PB0..PB15、PC0..PC13、PD2）。
3. 两个来源交叉使用：AF 号一律以 DS8626 Table 9 逐列核对，引脚存在性以 pin data XML 为准；
   **未做任何 AF 猜测**，表外一律 `None`。

**代码改动**

- `src/platform/stm32f4/pinmux.rs`：新增 `Tim`（Tim1/2/3/4/5/8）、`TimChannel`、`af_for_tim`、
  `af_for_tim_instance`、`af_for_tim_complementary`、`af_for_tim_break`；文件头以表格形式列出
  每个已登记引脚的数据手册行（DS8626 Rev 12 Table 9）。
- `boards/kestrel_f405/pins.rs`：新增 `PWM_TIM3_CH1..CH4`(PC6..PC9)、`PWM_ADV_TIM1_CH1`(PA8)、
  `PWM_ADV_TIM1_CH1N`(PA7)、`TIMER_IC_CH1`(PA0)、`TIMER_ENC_A/B`(PA0/PA1)。
- `boards/kestrel_f405/peripherals.rs`：新增 `PwmPins`/`AdvPwmPins`/`TimerInputPins` 与
  `BOARD_PERIPHERALS` 的 `pwm_pc6..pwm_pc9`、`pwm_adv_tim1`、`timer_ic`、`timer_encoder`、
  `timer_onepulse`。
- `boards/kestrel_f405/mod.rs`：`BoardResources` 增加对应 8 项资源包装；`PwmResource::into_channel`、
  `PwmAdvResource::into_channel`、`TimerIcResource::into_capture`、`TimerEncoderResource::into_encoder`、
  `TimerOnePulseResource::into_one_pulse` 全部**先复核 pinmux AF 再配引脚**，引脚占用走
  `hal::pin::PinClaim`（重复占用 → Busy），实例/通道占用由 HAL 句柄负责。
- `applications/examples/pwm_f4_app.rs`（新）：F405 板的 TIM3 四通道演示（共享周期、Busy 冲突、
  占空比 0/25/50/75/100%、频率 50/400/1k/20k Hz、中心对齐），全部经 Board 资源接口。
- `applications/mod.rs`：`board-kestrel-f405` + `app-pwm` 时启动 `pwm_f4_app`（否则保持原
  `baro_logger` 路径）。

**编译证据**：`docs/evidence/timer-pwm-f4-feature-matrix-20261227-1530.log`

| features | rc | 备注 |
| --- | --- | --- |
| `platform-stm32f405,hal,board-kestrel-f405` | 0 | |
| `platform-stm32f405,hal,board-kestrel-f405,app,app-pwm` | 0 | touch pinmux 强制重编 15.33 s |
| `platform-stm32f407,hal,board-kestrel-f405,app,app-pwm` | 0 | touch pinmux 强制重编 14.98 s |
| `platform-stm32f407,hal,board-kestrel-f405,app` | 0 | 原 baro 路径未受影响 |
| `platform-stm32f405,hal,board-kestrel-f405,selftest` | 0 | |
| `platform-stm32h743,hal,board-xh-h743,app,app-pwm` | 0 | H7 未退化 |
| `platform-stm32h743,hal,board-xh-h743,app,app-pwm-multi` | 0 | H7 未退化 |

**QEMU 回归**：`docs/evidence/qemu-arm-selftest-timer-pwm-20261227-1533.log`
（`--no-default-features --features arch-armv7m,platform-qemu-mps2-an386,hal,board-qemu-mock,selftest`）
→ **`自测结果 : 68/68 通过`**，与上一轮一致，未退化。

**真机（H743）**：本轮**未取到新数据**。`probe-rs reset` 报
`Failed to open probe ... USB error`；`stlinkserver`（PID 48372）仍持有 ST-Link V2，
`probe-rs list` 能看到探针但打不开。因此：

- `timer.irq_path_executes` 仍未定位（诊断代码已在 selftest 里，等上板）；
- `timer.update_event_occurs`、`timer.p4_dma_real_transfer`、三条 `app-timer-*` 示例仍未实测；
- **F4 全部 Timer 行为（PWM/IC/Encoder/OnePulse/互补/死区/Break/DMA）= `COMPILE PASS · NOT VERIFIED`**。


### 更新（2026-12-27 16:05）—— H743 真机 **94/94** + 中断缺陷定位与修复

**探针释放后的真机结果**（`docs/evidence/h743-selftest-timer-pwm-94-of-94-20261227-1558.log`）：
`自测结果 : 94/94 通过`。关键读回：

```
[irq-diag] running=true uif_start=false uif_loop=false nvic_on=true prio=0x80 nvic_pend=false
[irq] reg=true dup_rejected=true cfg=true arm=true hw_hits=8 sw_hits=12 isr_count=12 quiet_after_stop=true unreg=true
[irq] primask_was=0x0（恢复原状态）
[uev] cfg=true saw_uif=true clear_works=true | cnt 0→28 psc=63 arr=64 cr1=0x5 sr=0x1F
[dma-real] cfg=true transfer=true ndtr=0 ccr1=400 (期望 400)
```

说明：

1. **`timer.p4_dma_real_transfer` VERIFIED**：`TimerDmaBinding` 用 `Request::Tim2Up` 把
   `[100,200,300,400]` 真实写进 `TIM2->CCR1`，`NDTR=0`、`CCR1=400`。
2. **`timer.update_event_occurs` 与 `timer.irq_path_executes` 的根因同一个**（不是
   NVIC、不是中断掩盖）：定时器**根本没在计数**。定位过程（逐次上板取数）：
   - 第一轮：`[irq-diag] uif_loop=false nvic_pend=false` + `[uev] saw_uif=false`
     → 只能是“定时器侧没产生更新”；
   - 第二轮：`[uev] cnt 0→0（psc=63 arr=64 cr1=0x5 sr=0x0）` → `CEN=1` 但 `CNT` 不动；
   - 第三轮：同一代码 `[uev2] idx=0（TIM2）cnt 0→53 changes=35105 sr=0x1F`、
     `idx=1（TIM3）cnt 0→0 changes=0 sr=0x0` → 只有 TIM3 被“锁住”；
   - 第四轮：`LENR=0x1`（TIM2）/ `LENR=0x2`（TIM3） → 时钟门控都已开，排除 RCC；
   - 对照日志定位到测试 11（`p3b_handles`）用 `SyncMaster::new(TIM3)` +
     `set_slave_trigger(Itr1, SlaveMode::Reset)` 把 `TIM3.SMCR` 定成从模式后 drop，
     而 **`SyncMaster` 没有 `Drop`** → `SMCR`（SMS）与 `CR2.MMS` 留在硬件里；
     同实例后续被 `init()` 抿去计时时，定时器只按触发输入走，
     于是 `CNT` 恒 0、`UIF` 永不置位（与之前 `EncoderChannel` Drop 漏清
     `CCER` 属同一类生命周期缺陷）。

3. **修复**（两个平台一致）：
   - `hal/stm32{f4,h743}/timer_p3b.rs`：新增 `impl Drop for SyncMaster`：先 `safe_stop()`
     （`CEN=1` 时不要改 `SMS`），再 `set_slave_sync(0, 0)` 与 `set_master_trgo(0)`。
   - `platform/stm32{f4,h743}/timer.rs::init()`：额外 `wr(SMCR, 0)` 与 `wr(CR2, 0)`，
     让 `init()` 交出的实例在从模式/TRGO 上也是干净的。
   - 修复后重跑：`hw_hits=8`（硬件定时器中断真的进来）、
     `saw_uif=true`、`94/94`。

**三个 `app-timer-*` 示例的真机运行**（无外部信号，只验证配置与轮询路径）：

| 日志 | 关键行 |
| --- | --- |
| `docs/evidence/h743-app-timer-ic-20261227-1600.log` | `[timer-ic] PA0/TIM5_CH1 输入捕获已配置(上升沿)，pin = PA0` |
| `docs/evidence/h743-app-timer-encoder-20261227-1603.log` | `[encoder] TIM5 编码器模式 1 已配置：PA0(TI1)/PA1(TI2)` + `位置保持 0（未检测到脉冲）` |
| `docs/evidence/h743-app-timer-onepulse-20261227-1603.log` | `[one-pulse] TIM1 单脉冲句柄就绪（板级登记引脚 PA8 = TIM1_CH1/AF1；本句柄不驱动它）` |

三个示例均在真机上跑到了配置路径；**外部脉冲/外部方波类行为仍
`NOT VERIFIED`**（没有信号源/跳线）。

**生命周期类缺陷累计修复 3 处**（都是真机暴露的）：`PwmChannel::close()`
路由漏拉 lease、`EncoderChannel` 等句柄 Drop 漏清 `CCER`、`SyncMaster` Drop 漏清
`SMCR`/`CR2`。共同教训：**句柄 Drop 必须把实例恢复到“可被下一个使用者当作干净实例”的状态**。


### 更新（2026-12-27 19:15）—— F407 真机 107 过 + 驱动级自测移出必需集

- 真机日志（用户自行跑）：`docs/evidence/f407-release-selftest-20261227-191017.log`
  —— STM32F407 / J-Link SWD，`通过=107 / 失败=0`，`timer.*` **21 条全部通过**
  （`[irq] hw_hits=8、[dir] cms_refuse=true、[rollback] resync=true f2=1000`）。
  该日志在 `m34d.dps310_hw`（无 DPS310）后无结论行 → 理由见下。
- **修正**（负责人指示：驱动测试由用户完成，不在系统必要功能测试中）：
  - `src/selftest.rs`：`m34d::check_dps310_hw` 的定义与调用均加 `feature = "driver-hw-selftest"`。
  - `Cargo.toml`：新增 feature `driver-hw-selftest`（带用法注释）。
  - `scripts/hw.sh`：新增 `--driver-hw`（拼 `driver-hw-selftest`）；`bash -n` 通过。
  - **测试代码未删除**：只是移出默认必需集，与 `spi-loopback-wired` /
    `uart-loopback-wired` 同一模式（需外部器件的断言显式打开才编译）。
- 回归：QEMU selftest **68/68**（`docs/evidence/qemu-arm-selftest-20261227-1915.log`）；
  四组 F4/H7 selftest 编译 rc=0（含开/关 `driver-hw-selftest` 两种）。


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
3. **定量取证*：
   （详见 `timer-pwm-final-audit.md` 同日段落；根因 = 环容量 16 KiB 与总输出量 16102 B 头寸相当，尾部（汇总/结论行）被丢弃；
   本轮同时改了环容量与诊断行两个变量，A/B 对照待探针恢复后补做。）
旧描述：
   - `src/rtt.rs::write` 是非阻塞的：环满时 `break` 丢弃剩余字节（不会卡住、也不会告诉谁丢了）。
   - 实测计量：F407 这轮完整输出为 **16535 字节**（含新增诊断 433 字节；
     无诊断时 16102 字节），而环可用容量只有 **16383 字节**（`size-1`）。
   - 故障日志止于 **15543 字节**：16383 − 840（此前已被读走的 RdOff）= 15543——
     两者精确对得上，证明“环在那一刻满了，`T39/T40/汇总`（~580 B）全被丢弃”。
   - 也就是说：奖励断言全部通过，只是“结论行”被日志管道吃掉了。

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
