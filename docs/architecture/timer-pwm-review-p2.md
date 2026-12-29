# Timer/PWM 建设：P1–P5 阶段审查说明（交项目负责人）

> 日期：2026-12-26。**未提交、未合并**，等待负责人批准。
> 阅读顺序：[timer-pwm-audit.md](timer-pwm-audit.md)（现状审计）→
> [timer-pwm-design.md](timer-pwm-design.md)（设计）→
> [timer-pwm-matrix.md](timer-pwm-matrix.md)（能力矩阵与逐条证据）→ 本文（审查要点）。

## 1. 交付物一览（代码）

| 层次 | 文件 | 内容 |
| --- | --- | --- |
| HAL 契约 | `src/hal/pwm.rs` | `Polarity`/`Alignment`/`PwmExt`（**无强制改频接口**，§5.3）；P4 四个独立小 trait `MainOutput`/`DeadTime`/`Complementary`/`BreakInput`；死区纯函数 `encode_dead_time_ticks` |
| HAL 契约 | `src/hal/timer.rs` | `InputCapture`/`OutputCompare`/`Encoder`/`PwmInput`/`OnePulse`/`TimerSync`/`TimerDma` 与 `TrgoSource`/`TriggerSource`/`SlaveMode` |
| HAL 所有权 | `src/hal/pin.rs` | P1 新增 `ChannelClaim`（通道级独占）与 `TimerInstanceLease`（实例共享租约引用计数） |
| HAL 实现 | `src/hal/stm32h743/pwm.rs`、`src/hal/stm32f4/pwm.rs` | 共享周期模型、冲突 → `Busy`、事务式重配置、`close()` 释放占用、`embedded_hal::pwm::SetDutyCycle` |
| HAL 实现 | `src/hal/stm32h743/timer_p3.rs`、`src/hal/stm32f4/timer_p3.rs` | `CaptureChannel`/`CompareChannel` |
| HAL 实现 | `src/hal/stm32h743/timer_p3b.rs`、`src/hal/stm32f4/timer_p3b.rs` | `EncoderChannel`/`PwmInputChannel`/`OnePulseChannel`/`SyncMaster` |
| 平台 | `src/platform/{stm32h743,stm32f4}/timer.rs` | TIM1/TIM8 高级定时器、时钟按实例取、P2/P3/P4 全部寄存器原语（PWM/IC/OC/PWM-Input/Encoder/OnePulse/TRGO/BDTR/DMA） |
| 平台 | `src/platform/stm32h743/pinmux.rs` | 按引脚核对的 TIM AF 表：PA0..PA3=TIM2_CH1..4/AF1（PA3 另有 TIM5_CH4/AF2、TIM15_CH2/AF4）、PA8=TIM1_CH1/AF1、PA7=TIM1_CH1N/AF1 |
| 板级 | `boards/XHH743/{pins,peripherals,mod}.rs` | PA0/PA1/PA2/PA3 = TIM2_CH1..CH4；`PwmResource::into_channel`；`PwmAdvResource`（TIM1_CH1/CH1N） |
| 应用 | `applications/examples/pwm_pa3_app.rs`（`app-pwm`）、`pwm_multi_app.rs`（`app-pwm-multi`）、`pwm_adv_app.rs`（`app-pwm-adv`） | 单通道 8 档轮播、TIM2 三通道共享周期 + 冲突 `Busy`、TIM1 互补 + 死区 + MOE 门控 |
| 自测 | `src/selftest/timer_pwm_tests.rs` | 17 条 `timer.*` 断言（见 §2） |

## 2. 真机证据（H743 + ST-Link；日志在 `docs/evidence/`）

- `h743-selftest-timer-pwm-84-20261226-211428.log`：selftest **84/84 通过**，含 17 条 `timer.*`：
  `channel_claim_exclusive`、`channel_claim_bounds`、`instance_lease_refcount`、`pwm_multi_channel_and_conflict`、
  `pwm_second_channel_freq_mismatch_busy`、`pwm_duty_bounds`、`pwm_close_releases`、`one_pulse_completes`、
  `p3_config_primitives`、`p3b_handles`、`p4_dead_time_encoding`、`p4_advanced_gating`、`p4_dma_bits`。
- `h743-pwm-multi-tim2-20261226-211834.log`：TIM2 三通道共享 `ARR=63999`，三路 CCR 分别 10/30/50%；
  其它通道使能时 `set_frequency_hz` = **Busy**、`reconfigure_period` = **Busy**；全停后重配成功（`ARR=31999`、`enabled_mask=0xB`）。
- `h743-pwm-adv-tim1-20261226-212509.log`：TIM1 建通道后 `MOE=false`；互补使能后 `CCxNE=true`；
  死区 128→`DTG=128`，死区 129→`Config`；显式开主输出后 `MOE=true`。
- `h743-pwm-pa3-scope-1to8-20261226-204327.log`：PA3 寄存器读回（MODER=AF、AFRL=1、CCER=0x8、PSC=0、ARR=1279999、CCR=64000）。
- `qemu-arm-selftest-timer-pwm-20261226-2120.log`：QEMU 67/67（改动未破坏非硬件路径）。
- `h743-selftest-timer-pwm-85-20261226-213143.log`：85/85；新增 `timer.pwm_center_alignment`（中心对齐：
  `edge_arr=63999` → `center_arr=31999`，`pwm_frequency_hz()` 读回 1000 Hz，切回 Edge 恢复 63999）。

## 3. 实机过程中修掉的真 bug（都是硬件行为，不是纸上推演）

1. `PwmChannel::close()` 用 `mem::forget` 跳过 Drop，`TimerInstanceLease` 引用计数不释放 → 先 `take()` 再 forget。
2. H7 `Timer::prescaler()` 返回 init 缓存值（日志误报 `PSC=63`，实际 0）→ 改读 `PSC` 寄存器。
3. 死区编码两段写错（漏 `110` 段；`111` 段公式错）→ 按 RM 四段重写，并加平台/HAL 交叉核对断言。
4. **H7 外设写后立即读回可能读到旧值**（BDTR 实测 `after=false` 下一次读就是 `0x8C80`）→
   `set_main_output` / DMA 请求位改成「写后读回校验 + 有限重试」，只在确认位真的改变后返回成功。
5. `DIER.CCxDE` 位号写成 `8 + index`（与 `UDE` 撞位，实测 `dier_on=0x0100`）→ 改为 `9 + index`。
6. 演示栈请求 1536 字超过 `task_create` 上限 1024 → 改 1024。

## 4. 明确 NOT VERIFIED（没有仪器/接线，不做假结论）

- 示波器数值：8 档的周期/脉宽/直流平均值（负责人已口头确认「有输出、档位随请求变化、50 Hz 5/7.5/10%、400 Hz 50/75%、1 kHz 50%、20 kHz 50%」，但**无仪器读数**）。
- PA0/PA1/PA8/PA7 的引脚波形（排线未接）。
- 互补/死区/Break 的实际波形与死区时间。
- IC / PWM-Input / Encoder / OnePulse 的**外部信号行为**（句柄与寄存器行为已验证，但没有信号源）。
- 真实 Timer DMA 传输（DMAR 读回实测为 0；DMAMUX 请求号除 TIM2 外**未按手册核对**，代码里不做猜测）。
- F4 侧全部项：**没有 F4 硬件**，只有编译通过。
- 中断接线（BRK/TRG_COM/CC 静态 handler）未做——当前 P3 句柄都是**轮询**接口，`overflow_count()` 恒 0。

## 5. 需要负责人确认的三件事

1. **P2 审查**：是否接受当前 P2 行为（冲突 → `Busy`、事务式重配置要求全实例停输出、`close()` 释放占用）。
2. **测量/接线**：若要推进波形类验证，需要 PA0/PA1/PA7/PA8/PA11 或任意 IC 输入脚的接线与示波器；否则这些项会一直停在 `NOT VERIFIED`。
3. **F4 是否纳入实机**：当前 F4 全部为 `COMPILE PASS · NOT VERIFIED`；若要实机验证需 F4 板。

## 5.1 更新（2026-12-26 21:31–21:39）

- 中心对齐（`Alignment::Center`）已实现并在 H743 实机通过（见 §2）；波形仍 `NOT VERIFIED`。
- P6 编译矩阵 8 个 feature 组合全 rc=0（`timer-pwm-feature-matrix-20261226-212729.log`）。
- 新增并实机通过的断言：`pwm_center_alignment`、`pwm_polarity_roundtrip`、`p4_break_config`、`pwm_frequency_sweep`（六个频率点误差 0‰）。
- **此轮又修一个真缺陷**：P3 句柄（`EncoderChannel`/`PwmInputChannel`/`OnePulseChannel`）的 `Drop` 只释放占用登记、
  不清 `CCER`，导致同实例后续 PWM 改频率被 `other_channels_enabled()` 误判 → `Busy`；已改为 Drop 里 `safe_stop()`。
- H743 实机为 **88/88**（`h743-selftest-timer-pwm-88-20261226-213902.log`）；QEMU 仍 67/67。

## 6. 下一步（尚未做）

- P5 剩余示例：IC / 编码器 / OnePulse 演示（需要接线）。
- F4 板级 Timer 引脚 AF 表（需 F4 数据手册核对，本环境**没有** F4 数据手册，故未做，避免按实例统一推断）。
- P6：全量 feature 矩阵回归、文档收尾。
