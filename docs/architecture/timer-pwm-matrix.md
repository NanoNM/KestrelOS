# Timer/PWM 能力矩阵（初版，2026-12-26）

> 阶段审查说明（交负责人）：[timer-pwm-review-p2.md](timer-pwm-review-p2.md)
>
> 状态词沿用项目口径：`IMPLEMENTED`（有代码）/ `COMPILE PASS` / `NOT VERIFIED`（无实机证据）/
> `PARTIAL` / `NOT IMPLEMENTED` / `BLOCKED`。本表在 P1–P6 每阶段结束时更新。

| 能力 | STM32F405/F407 | STM32H743 | 证据 / 备注 |
| --- | --- | --- | --- |
| 时基计数、单次/周期、更新中断（TIM2..5） | IMPLEMENTED · COMPILE PASS · 历史实机 selftest 通过 | IMPLEMENTED · COMPILE PASS | `platform/*/timer.rs`、`hal/*/timer.rs`；H7 侧历史上无 Timer 实机断言 |
| 实例独占（`PeripheralClaim::Timer`） | IMPLEMENTED | IMPLEMENTED | `hal/pin.rs` |
| **通道级独占（`ChannelClaim`）** | IMPLEMENTED · COMPILE PASS（无行为测试） | 同左 | P1：`hal/pin.rs` 新增 `ChannelClaim::claim(inst, ch)`（实例×4 通道位图）、`is_channel_claimed`、`claimed_channel_count`；Drop 释放登记位、不碰硬件 |
| **Timer 引脚/AF 表（按引脚核对）** | NOT IMPLEMENTED | **PARTIAL · COMPILE PASS** | P2c：`platform/stm32h743/pinmux.rs::af_for_tim` 已按 H743 数据手册 AF 表第 89 页核对并登记 **PA3=TIM2_CH4/AF1、TIM5_CH4/AF2、TIM15_CH2/AF4**，以及 PA0..PA2 的 TIM2_CH1..3/AF1；表外引脚一律返回 None（宁缺勿猜）。F4 侧仍未做 |
| PWM 模式 1（单通道，频率+占空比） | IMPLEMENTED · COMPILE PASS · **NOT VERIFIED** | IMPLEMENTED · COMPILE PASS · **NOT VERIFIED** | `platform/*/timer.rs::configure_pwm`；无示波器/回环证据。P1 起时钟按实例取（TIM1/TIM8 用 APB2），高级定时器自动置 BDTR.MOE |
| `embedded_hal::pwm::SetDutyCycle` | IMPLEMENTED | IMPLEMENTED | `hal/*/pwm.rs` |
| 同实例多通道共享周期 | IMPLEMENTED · COMPILE PASS · **NOT VERIFIED** | 同左 | P2b：`TimerInstanceLease`（引用计数）+ `ChannelClaim`；`PwmChannel::new` 对同实例第二通道只写本通道（`configure_channel_only`），频率不同返回 `Busy` |
| 改频率前检查其它通道（禁静默影响） | IMPLEMENTED · COMPILE PASS · **NOT VERIFIED** | 同左 | P2b：`PwmExt::set_frequency_hz` 同实例有其它使能通道 → `Err(Busy)`；`reconfigure_period` 要求实例所有通道停输出（事务式，§5.4）；**无**无条件强改接口（§5.3） |
| PWM 极性 | IMPLEMENTED · COMPILE PASS · **NOT VERIFIED** | 同左 | P2b：`CCER.CCxP`（`set_polarity`/`polarity`） |
| PWM 中心对齐 | **IMPLEMENTED · COMPILE PASS · NOT VERIFIED（波形）** | **IMPLEMENTED · 实机寄存器 PASS · NOT VERIFIED（波形）** | `Alignment::Center` 的 `set_alignment` 明确返回 `Err(Unsupported)`（不冒充）；边沿对齐为默认 |
| 安全停止 / 关闭顺序 | IMPLEMENTED · COMPILE PASS · **NOT VERIFIED** | 同左 | P2b：`safe_stop()` = 清所有 `CCxE` → 停 `CEN` → `EGR.UG` → 清高级定时器 `MOE`；`emergency_stop()`/`close()` 走它；`Drop` 只关自己的通道 |
| Output Compare | **PARTIAL · COMPILE PASS · NOT VERIFIED**（平台原语） | 同左 | P3a：`configure_output_compare(ch, active_on_match)`（`OCxM=001/011`+`OCxPE`）、`compare_pending`、`clear_compare`；无 HAL trait、未实机 |
| Input Capture | **PARTIAL · COMPILE PASS · NOT VERIFIED**（仅平台层原语） | 同左 | P3 第一段：两平台 `timer` 增 `configure_input_capture(ch, rising)`（`CCxS=01`+`CCER.CCxE/CCxP`）、`capture_raw`、`capture_pending`（`SR.CCxIF`）、`clear_capture`；**HAL trait 未写、未接板引脚、未实机** |
| PWM Input | **PARTIAL · COMPILE PASS · NOT VERIFIED**（平台原语） | 同左 | P3a：`configure_pwm_input()`（`CC1S=01`/`CC2S=10`/`CC1P=0`/`CC2P=1`/`SMCR.TS=101,SMS=100` 复位模式）+ `pwm_input_period_raw/pulse_raw`；未实机、无 HAL trait |
| Encoder | **PARTIAL · COMPILE PASS · NOT VERIFIED**（平台原语） | 同左 | P3a：`configure_encoder(invert)`（`SMCR.SMS=001`、`CC1S/CC2S=01`）+ `encoder_position()`；未实机、无 HAL trait、未接两路输入引脚 |
| One Pulse（真单脉冲） | **IMPLEMENTED · 实机配置路径 PASS · NOT VERIFIED（波形）** | 同左 | P3：`arm_one_pulse(ticks)`/`one_pulse_finished()`；H743 实机断言 `timer.one_pulse_completes`（1 ms 单脉冲在有限时间内完成、CEN 自动清）通过（80/80）。**输出波形/引脚未测** |
| Timer 同步（主从/TRGO） | **PARTIAL · COMPILE PASS · NOT VERIFIED** | 同左 | P3b：平台 `set_master_trgo(MMS)`/`set_slave_sync(TS,SMS)`/`trigger_pending/clear_trigger`；HAL 小 trait `TimerSync` + 句柄 `SyncMaster`（`hal/timer.rs` 新增 `TrgoSource`/`TriggerSource`/`SlaveMode`）；断言 `timer.p3b_handles`（**仅编译，未实机**）；ITR0..3 与实例对应未按手册核对 |
| 高级定时器 TIM1/TIM8（实例/RCC/时钟/MOE 门控） | IMPLEMENTED · COMPILE PASS · **NOT VERIFIED** | IMPLEMENTED · COMPILE PASS · **NOT VERIFIED** | P1：两平台 `rcc::Peripheral` 增 Tim1/Tim8（APB2ENR bit0/1）；`timer::Instance` 增 Tim1(idx4)/Tim8(idx5)、基址 0x4001_0000/0x4001_0400、更新 IRQ 25/44、`is_advanced()`、`timer_clock_hz()`（APB2）；`configure_pwm` **不再**打开 MOE（§P2.5），改由 `set_main_output(true)` 显式开（`BDTR.MOE|OSSR|OSSI`，偏移 0x44）。**未实机验证**；BRK/TRG_COM/CC 三条中断、死区/互补/Break 字段未做（P4） |
| 互补 PWM | **PARTIAL · COMPILE PASS · NOT VERIFIED** | **PARTIAL · 实机 TIM1 跑通 · NOT VERIFIED（波形）** | P4：`configure_complementary(ch, duty, CCxP, CCxNP)`（CCMR PWM1+预装载、`CCxE|CCxNE`）、`set_complementary_output(ch, en)`；HAL 小 trait `Complementary`（非高级定时器 → `Err(Unsupported)`） |
| 死区（DTG） | **PARTIAL · COMPILE PASS · NOT VERIFIED** | **PARTIAL · 实机 DTG 读回通过 · NOT VERIFIED（实际时间）** | P4：`encode_dead_time`（四段公式，不可编码返回 `None`，不近似）、`set_dead_time_encoded/ticks`、`dead_time_encoded`；HAL 小 trait `DeadTime`；纯函数断言 `timer.p4_dead_time_encoding` |
| Break 安全关断 | **PARTIAL · COMPILE PASS · NOT VERIFIED** | **PARTIAL · 实机 BDTR 位读回 PASS · NOT VERIFIED（关断行为）** | P4：`configure_break(en, BKP, BKF)`（**不动 MOE**）、`break_pending`/`clear_break`/`main_output_off_by_break`；HAL 小 trait `BreakInput`；断言 `timer.p4_advanced_gating`（**仅编译，未实机**） |
| Timer DMA（CCR/ARR 更新、触发） | **PARTIAL · COMPILE PASS · NOT VERIFIED** | **PARTIAL · 实机寄存器位 PASS · NOT VERIFIED（传输）** | P4：两平台 `set_dma_update`/`set_dma_compare`（`DIER.UDE=8`/`CCxDE=9..12`）、`configure_dma_burst`（DCR/DMAR）；HAL 小 trait `TimerDma`（实现在 `PwmChannel`）；断言 `timer.p4_dma_bits`（H743 84/84） |
| H7 `TIMxSEL` 内核时钟选择器 | — | NOT IMPLEMENTED（用 APB1 timer clock ×2 规则） | 审计 §1 |
| Board Timer 资源登记 | NOT IMPLEMENTED | **PARTIAL**（PA0/PA1/PA2/PA3 = TIM2_CH1..CH4，`PwmResource::into_channel`） | P2c：XHH743 登记 PA3=TIM2_CH4/AF1；`into_channel(freq, duty)` 先按 pinmux 复核 AF，再配 GPIO AF1，再建 `PwmChannel`；**2026-12-26 20:44 实机已出波**（负责人目测） |
| 示例应用（PWM 多通道/互补+死区+Break/IC/编码器/OnePulse/DMA） | NOT IMPLEMENTED | **PARTIAL**（PA3 单通道轮播 + TIM2 三通道共享周期） | P2c：`applications/examples/pwm_pa3_app.rs`（`app-pwm`，8 档 × 10 s 无限轮播）；其余场景 P5 待做 |
| 实机测量：50 Hz、400 Hz、1 kHz、20 kHz（寄存器反算） | **NOT VERIFIED** | **PARTIAL**（负责人目测：有输出、频率/档位与请求一致；**无示波器数值**） | 见文末 20:44 记录 |
| 实机测量：占空比 0/25/50/75/100% | **NOT VERIFIED** | **NOT VERIFIED** | 同上 |
| 多通道独立占空比 / 周期冲突 | NOT IMPLEMENTED · NOT VERIFIED | 同左 | P2 + P6 |
| IC / Encoder / OnePulse 实机 | NOT VERIFIED | NOT VERIFIED | 需接线 |
| 互补/死区/Break 实机 | NOT VERIFIED | NOT VERIFIED | 需 TIM1/TIM8 引脚与接线 |
| DMA 更新实机 | NOT VERIFIED | NOT VERIFIED | 需接线/配置 |

## 硬件/仪器前提（如实）

- 当前可用的实机只有 **XH-H743（STM32H743IIT6）+ ST-Link**；**没有 F4 硬件**，也没有示波器/逻辑分析仪。
- 因此「示波器测量结果」本环境无法产出。替代方案（需项目负责人确认）：
  1. **片内回环**：PWM 输出脚接另一个定时器的输入捕获脚，用 IC 定时测量周期/高电平宽度并打印（仪器级测量，但**不是示波器**）；
  2. 由项目负责人用示波器测量后提供数值，我按要求写进证据日志。

> P2 第二批（2026-12-26）：`hal/stm32f4/pwm.rs`、`hal/stm32h743/pwm.rs` 已重写为共享周期模型；P2.6 自动化测试**仍未写**；PA3 Board 资源/示例应用/示波器验收 = P5/P6 待做。

> P2.6（2026-12-26）：新增 `src/selftest/timer_pwm_tests.rs`，7 条寄存器级断言（通道独占/越界、实例租赁引用计数、多通道共享周期+频率冲突 Busy+安全停止、第二通道频率不一致 Busy、占空比边界、close 释放）；**只编译过、尚未在实机上跑**（标 COMPILE PASS · NOT VERIFIED）。

> **2026-12-26 20:28 实机（H743 + ST-Link）**：`selftest` 78/78 通过（新增 7 条 `timer.*` 断言全绿）。
> 证据：`docs/evidence/h743-selftest-timer-pwm-78-20261226-202830.log`。
> 过程中实机抓到并修掉一个真 bug：`PwmChannel::close()` 用 `core::mem::forget(self)` 跳过 Drop 时，
> `TimerInstanceLease` 引用计数没有递减（`timer.pwm_close_releases` 失败）→ 改为 close 前显式 `take()` 两个占用。
> 第一次实机跑是 75/78：另外两条失败是**测试自身写法错**（`.is_ok()` 立刻丢掉 `ChannelClaim`/租约，等于没占用），已改。
> 注意：这证明的是「寄存器行为 + 所有权状态机」；**波形正确性仍待示波器**（NOT VERIFIED）。

> **2026-12-26 20:32 实机（H743）**：`selftest` **79/79 通过**，新增 `timer.p3_config_primitives`
> （Output Compare / PWM Input / Encoder 的寄存器配置与读回在真机上成立）。
> 证据：`docs/evidence/h743-selftest-timer-pwm-79-20261226-203251.log`。
> 注意：这只证明**寄存器配置路径**；IC/OC/PWM-Input/Encoder 的**实际信号行为仍 NOT VERIFIED**
> （需要外部输入信号/接线，未做）。

> **2026-12-26 20:34 实机（H743）**：`selftest` **80/80 通过**，新增 `timer.one_pulse_completes`
> （`arm_one_pulse(1_000)` 后硬件在有限时间内自动停计数并置 UIF）。
> 证据：`docs/evidence/h743-selftest-timer-pwm-80-20261226-203458.log`。
> 仍未验证：OnePulse 的**引脚波形**（未接输出脚）；示波器 8 档读数仍未收到。

> **2026-12-26 20:44 实机（H743）+ 项目负责人示波器初测**：`app-pwm`（PA3 = TIM2_CH4 / AF1）实测**有输出**，
> 且档位切换可见且与请求一致 —— 负责人回报「50 Hz 10%」「400 Hz 50%」，对应 §十 第 3、5 档。
> 证据：`docs/evidence/h743-pwm-pa3-scope-1to8-20261226-204327.log`（寄存器读回：
> MODER=复用、AFRL=1（AF1）、CR1=0x85（CEN|URS|ARPE）、CCER=0x8（CC4E）、PSC=0、ARR=1279999、CCR=64000 → 50 Hz / 50‰）。
> **「PA3 无输出」的根因是演示固件行为、不是硬件**：上一版跑完 8 档（每档 3 s）后调 `emergency_stop()` 停表并常驻 idle，
> 24 s 后必然无波；已改**无限轮播**、每档 10 s、打印「第 N 档/8」。
> 同时修掉一个真 bug：H7 `Timer::prescaler()` 原返回 `init` 时缓存的字段，日志误报 `PSC=63`（实际 `PSC=0`，反算频率侥幸正确）→ 改为读 `PSC` 寄存器。
> 仍 **NOT VERIFIED**：8 档周期/脉宽/直流平均值的**数值**读数、极性、安全停止后 PA3 电平。

> **2026-12-26 20:50 编译（未实机）**：P3 第二批 HAL 句柄（`EncoderChannel`/`PwmInputChannel`/`OnePulseChannel`/`SyncMaster`，各平台 `hal/*/timer_p3b.rs`）与 P4 高级定时器原语（互补/死区/Break）+四个 HAL 小 trait（`MainOutput`/`DeadTime`/`Complementary`/`BreakInput`）已完成；断言 `timer.p3b_handles`/`timer.p4_dead_time_encoding`/`timer.p4_advanced_gating` 已加入 selftest（H743/F405 selftest 静态编译 rc=0）。
> **本轮没有烧录运行 selftest**（负责人正在示波器测 PA3，不打断），因此这三条断言与上述能力均为 `COMPILE PASS · NOT VERIFIED`。

> **2026-12-26 21:06 实机（H743）**：`selftest` **83/83 通过**，新增 `timer.p3b_handles`（同步/编码器/PWM 输入/单脉冲句柄）与
> `timer.p4_dead_time_encoding`、`timer.p4_advanced_gating`（TIM1 为高级定时器：MOE 默认关、显式开后读回为真、DTG 可读回；TIM4 上调用中的高级能力调用均失败）全绿。
> 证据：`docs/evidence/h743-selftest-timer-pwm-83-20261226-210610.log`。
> **实机发现两个真问题（均已修）**：
> 1. 死区编码函数（平台 + HAL 各一份）原来写错了两段：`110` 段漏了（`256..=504`）、`111` 段对应关系也错（应 `DT=(32+DTG[4:0])*16`，`512..=1008`，步进 16）。
>    现已按参考手册四段重写，并加了 「平台层 vs HAL 层」交叉核对的断言（实机通过）。
> 2. **H743 外设写后立即读可能读到旧值**：实测 `set_main_output(true)` 后第一次 `main_output_enabled()` 返回 `false`，
>    紧接的下一次读就是 `true`（BDTR 读回 `0x00008C80`）。现改为写后**读回校验（重试）**，仅确认位真正改变才返回 `true`。
>    （以后写这类“配置 + 读回”断言时必须带重试，否则会假失败。）
> 仍 NOT VERIFIED：互补/死区/Break 的**引脚波形**（未接 TIM1/TIM8 引脚）、编码器/IC/PWM-Input 的**外部信号行为**、Timer DMA、示波器数值读数。

> **2026-12-26 21:14 实机（H743）**：`selftest` **84/84 通过**，新增 `timer.p4_dma_bits`
> （定时器侧 DMA 请求位：`DIER.UDE`与`CC1DE`能置能清、`DCR` 能写能读回）。
> 证据：`docs/evidence/h743-selftest-timer-pwm-84-20261226-211420.log`。
> **实机发现的两个真问题**：
> 1. `set_dma_compare` 的位编号写错成 `8 + index`（与 `UDE` 撞在 bit8）；`DIER` 实际为
>    `UDE=bit8, CC1DE=bit9 .. CC4DE=bit12`。实机读回 `dier_on=0x0100`（只有 UDE）暴露了它。已修为 `9 + index`，修后 `dier_on=0x0300`。
> 2. `DMAR`（0x4C）写 `0x4000_0034` 后立即读回仍是 0（实测）。因此本断言**不**校验 DMAR 读回；DMAR 是否真的生效
>    需要真实 burst 传输验证。另：H7 外设写后立即读可能读到旧值（BDTR/DMA 位都中招），
>    已统一改为写后读回重试。
> 仍 NOT VERIFIED：**真实 DMA 传输**（需绑流 + DMAMUX 请求号；仓库里只有 TIM2 的已核对常量，
> TIM1/TIM8 等请求号未按手册核对，本模块不猜）、BRK/TRG_COM 中断接线。

> **2026-12-26 21:18 实机（H743）**：P5 多通道演示 `app-pwm-multi`（PA0/PA1/PA3 = TIM2_CH1/CH2/CH4，
> `applications/examples/pwm_multi_app.rs`）在真机跑通：三通道共享同一时基（`PSC=0 ARR=63999`），
> CCR 各自不同（6400 / 19200 / 32000 = 10% / 30% / 50%）；有其它通道使能时 `set_frequency_hz` 返回 **`Busy`**（§5.3）；
> 三通道仍使能时 `reconfigure_period` 返回 **`Busy`**（§5.4）；全部 `emergency_stop` 后 `reconfigure_period(2000)` 返回 `Ok`，
> 恢复后 `ARR=31999`、`enabled_mask=0xB`（CH1|CH2|CH4）、CCR 按旧占空比重算为 3200/9600/16000。
> 证据：`docs/evidence/h743-pwm-multi-tim2-20261226-211828.log`。
> 过程中修一个演示自身的错：`task_create` 栈上限 1024 字，之前请求 1536 被拒（任务创建失败）。
> **仍 NOT VERIFIED**：三路引脚的实际波形（PA0/PA1 从未接试波器确认；只验证了寄存器与行为）。

> **2026-12-26 21:20 回归**：QEMU（mps2-an386, cortex-m4）`selftest` **67/67 通过**（`--features selftest`），
> 说明本轮 Timer/PWM 改动没有破坏非硬件路径；证据 `docs/evidence/qemu-arm-selftest-timer-pwm-20261226-2120.log`。
> 另测：`platform-stm32h743,hal,app,board-xh-h743`、`...app-nand,storage-nand`、`platform-stm32f405,hal,app,board-kestrel-f405`
> 均编译 rc=0；`app-pwm` 与 `app-pwm-multi` 同时开现已加 `compile_error!` 明确拒绝（不再是难懂的 move 错误）。

> **2026-12-26 21:24 实机（H743）**：P5 高级定时器演示 `app-pwm-adv`（TIM1_CH1=PA8/CH1N=PA7，均 AF1，
> `applications/examples/pwm_adv_app.rs`）实机跑通：建通道后 **MOE=false**（§P2.5 不无条件开主输出）、
> 互补使能后 **`CCxNE` 读回 true**、死区 128 ticks 写入后 **`BDTR.DTG=128` 读回**、死区 129（步进空隙）返回
> **`Config`**（不近似）、显式 `set_main_output(true)` 后 **`MOE=true`**；`20 kHz / 50%` 下 `ARR=3199 CCR=1600`。
> 证据：`docs/evidence/h743-pwm-adv-tim1-20261226-212500.log`。
> 顺带补一个读回 API：平台 `complementary_output_enabled(ch)` + HAL `Complementary::complementary_enabled()`
> （之前只能读 `CCxE` 掩码，分不清 `CCxNE` 是否真开）。
> **仍 NOT VERIFIED**：PA8/PA7 的波形、死区实际时间（需示波器 + 接线）、Break 输入（未接引脚，朤示不开 BKE）。

> **2026-12-26 21:27 P6 编译矩阵回归**（8 个 feature 组合全部 rc=0）：
> `platform-stm32h743,hal` / `+selftest` / `+app,board-xh-h743` / `+app-pwm` / `+app-pwm-multi` / `+app-pwm-adv`、
> `platform-stm32f405,hal,selftest`、`platform-stm32f405,hal,app,board-kestrel-f405`。
> 证据：`docs/evidence/timer-pwm-feature-matrix-20261226-212729.log`。
> （本轮未再烧录：最后一次实机为 21:24 的 `app-pwm-adv`；断言总数仍 84/84。）

> **2026-12-26 21:31 实机（H743）**：`selftest` **85/85 通过**，新增 `timer.pwm_center_alignment`：
> `Alignment::Center` 已实现（平台 `configure_pwm_center`：`CR1.CMS=01` + `ARR` 减半 + 重算 CCR），
> 实测 `edge_arr=63999` → `center_arr=31999`，`pwm_frequency_hz()` 仍读回 **1000 Hz**，切回 Edge 后 `ARR` 恢复 63999。
> 证据：`docs/evidence/h743-selftest-timer-pwm-85-20261226-213140.log`。
> 注：该断言一开始用 TIM4 失败，原因是前面的输入捕获/编码器断言在 TIM4 上留了 `CC1E/CC2E`，
> `other_channels_enabled()` 为真 → `Busy`（行为正确，是测试用例选错实例），改用 TIM3 后通过。
> 仍 NOT VERIFIED：中心对齐的**波形**（需示波器）。

> **2026-12-26 21:33 实机（H743）**：`selftest` **86/86 通过**，新增 `timer.pwm_polarity_roundtrip`：
> 极性可切换（ActiveHigh ↔ ActiveLow，`CCER.CCxP`）、`disable()` 后 CCxE 清零（`enabled_mask=0x0`）、
> `enable()` 后恢复（`0x2` = CH2）。证据：`docs/evidence/h743-selftest-timer-pwm-86-20261226-213340.log`。

> **2026-12-26 21:40 引脚 AF 表扩充**（均按 H743 数据手册 AF 表第 89 页逐列核对，未列出的引脚一律 `None`）：
> `TIM5_CH1` ∈ PA0 = AF2、`TIM1_CH2/CH3/CH4` ∈ PA9/PA10/PA11 = AF1、
> 新增 `af_for_tim_break`：`TIM1_BKIN` ∈ PA6 = AF1。
> 这些条目目前只有寄存器/表格依据，**尚未被任何演示或断言使用**（本轮仅编译通过）。

> **2026-12-26 21:35 实机（H743）**：`selftest` **87/87 通过**，新增 `timer.p4_break_config`：
> TIM1 上 `configure_break(true, true, 3)` 后 `BDTR` 读回 `0x3CB0`（`BKE=bit12`、`BKP=bit13`、`BKF=bits6:4=3`），
> 关闭后恢复 `0xC80`（保留之前的 DTG=0x80 与 OSSR/OSSI）。
> 证据：`docs/evidence/h743-selftest-timer-pwm-87-20261226-213550.log`。
> 仍 NOT VERIFIED：Break 引脚（PA6/TIM1_BKIN）的实际关断行为（未接线）。

> **2026-12-26 21:38 QEMU 复测**（在中心对齐、极性断言、Break 断言与引脚 AF 扩充之后）：
> QEMU（mps2-an386）`selftest` 仍 **67/67 通过**；证据 `docs/evidence/qemu-arm-selftest-timer-pwm-20261226-2138.log`。
> 同日 21:35 H743 实机为 **87/87**（`h743-selftest-timer-pwm-87-20261226-213556.log`）。

> **2026-12-26 21:38 实机（H743）**：`selftest` **88/88 通过**，新增 `timer.pwm_frequency_sweep`
> （1 Hz / 50 Hz / 400 Hz / 1 kHz / 20 kHz / 200 kHz 六个点，请求与由 PSC/ARR 反算值误差均 **0‰**）：
> 实测 `1 Hz → ARR=63999999`、`200 kHz → ARR=319`，说明频率公式在跨 5 个数量级时仍准确。
> 证据：`docs/evidence/h743-selftest-timer-pwm-88-20261226-213850.log`。
> **这条断言先失败一次并暴露一个真缺陷**：`EncoderChannel`/`PwmInputChannel`/`OnePulseChannel` 的 `Drop`
> 只释放占用登记、**不清 `CCER`**，于是同一实例上后续 `set_frequency_hz` 被 `other_channels_enabled()`
> 误判为真而返回 `Busy`（实测 1 Hz 失败）。已改为 Drop 里调 `safe_stop()`（清全部 `CCxE`、停 `CEN`、
> 高级定时器清 `MOE`），修后全部通过。
