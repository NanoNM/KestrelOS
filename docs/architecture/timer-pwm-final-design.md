# Timer/PWM 最终设计（TIMER-PWM-FINAL-001）

> 与 [timer-pwm-design.md](timer-pwm-design.md)（设计基线）和其中「P1–P6 实际落地偏差」一章配合阅读。
> 本文只列**最终状态**的分层、契约、所有权与不做的事。

## 1. 分层

```
applications/  ── 示例（app-pwm / app-pwm-multi / app-pwm-adv）
boards/XHH743  ── Board 资源（PwmResource / PwmAdvResource，引脚 AF 复核 + PinClaim）
boards/kestrel_f405 ── Board 资源（PwmResource / PwmAdvResource / TimerIcResource /
                        TimerEncoderResource / TimerOnePulseResource，同样复核 AF + PinClaim）
hal/{pwm,timer,pin}          ── 平台无关契约
hal/stm32{f4,h743}/*         ── 句柄：PwmChannel(pwm.rs)、CaptureChannel/CompareChannel(timer_p3.rs)、
                                EncoderChannel/PwmInputChannel/OnePulseChannel/SyncMaster(timer_p3b.rs)
platform/stm32{f4,h743}/timer.rs ── 寄存器原语（含 P4 高级定时器与 DMA 位）
platform/stm32{ f4,h743 }/pinmux.rs ── 按引脚核对的 AF 表
                                （H743：DS12110 AF 表 p89；F4：DS8626 Rev 12 Table 9 p64–66）
```

## 2. HAL 契约（每个 trait 保持小而聚焦）

- `embedded_hal::pwm::{ErrorType, SetDutyCycle}` —— 标准基础接口。
- `hal::pwm::PwmExt`：`frequency_hz / duty_permille / set_frequency_hz / reconfigure_period /
  set_polarity / polarity / set_alignment / alignment / enable / disable / emergency_stop`。
  **没有无条件强制改频接口**（§5.3）。
- `hal::pwm::{MainOutput, DeadTime, Complementary, BreakInput}` —— P4 四个独立小 trait。
- `hal::timer::{InputCapture, OutputCompare, Encoder, PwmInput, OnePulse, TimerSync, TimerDma}`。
- 纯函数：`hal::pwm::encode_dead_time_ticks(u32) -> Option<u8>`（RM 四段公式，不可编码返回 None）。

## 3. 所有权与生命周期

- 实例：`TimerInstanceLease`（引用计数，`holders(inst)`）；`PeripheralClaim::Timer` 用于独占者
  （编码器/PWM 输入/单脉冲/OnePulse 句柄）。
- 通道：`ChannelClaim::claim(inst, ch)` 位图独占，Drop 释放登记位。
- 引脚：`PinClaim`（Board 侧在 `into_channel` 里申请）。
- `PwmChannel`：Drop 只关自己的通道；`close(mut self)` 先 `take()` 三个占用再 `mem::forget(self)`。
- P3 句柄：Drop 调用 `safe_stop()`（清全部 `CCxE` → 停 `CEN` → 高级定时器清 `MOE`）。
- 冲突语义：通道被占 / 实例被独占 → `HalError::Busy`；参数非法 → `HalError::Config`；
  能力不适用于该实例 → `HalError::Unsupported`。

## 4. 关键行为约定

- 共享周期：同实例首通道写 PSC/ARR；后续通道只写自己的 CCMR/CCER/CCR；请求频率不同 → `Busy`。
- 改频率：`set_frequency_hz` 在其它通道使能时 → `Busy`；`reconfigure_period` 要求整个实例无通道使能。
- 安全停止顺序：清 `CCxE` → 停 `CEN` → `EGR.UG` 装影子 → 清 `MOE`。
- 高级定时器：`configure_pwm` **不**打开 MOE；必须显式 `set_main_output(true)`。
- 外设写后读回校验必须带重试（H7 实测写后立即读会读到旧值）。
- 死区：`0`、`1..=127`、`128..=254`（步进 2）、`256..=504`（步进 8）、`512..=1008`（步进 16，
  `DTG=224..=255`）；其它值返回 `None`/`Config`，不近似。

## 5. 明确不做（避免误读为“已具备”）

- 外部时钟模式 2、从模式除 Reset/Trigger/Gated/Encoder1/ExternalClock 之外的组合。
- 中断 handler 只接了**更新事件（UP）**一条（`hal::timer` 派发表 + 两平台 `TimerUpdateIrq`）；
  CC/BRK/TRG_COM 中断尚未接线；`overflow_count()` 语义仍为轮询计数。
- SSR/OSSR 空闲电平策略未实现。
- DMAMUX 请求号表（除 `Tim2Ch1=18`、`Tim2Up=22` 外未核对，代码不猜；其它 TIM 请求号不提供）。
- **F4 无实机验证**：F4 板级 Timer 资源与 AF 表已按 DS8626 Rev 12 Table 9 登记并编译通过，
  但没有任何 F4 真机日志（能力矩阵一律 `NOT VERIFIED`）。

### 5.1 早期版本列出、现已补齐的项

- 向下计数（`CR1.DIR`）：`set_direction_down` / `counting_down` + 断言 `timer.count_direction`。
- 时钟切换后的重算：`PwmExt::resync_clock()`。
- 中断真实路径：`TimerUpdateIrq`（H743 真机上**尚未触发**，见 blockers）。
- F4 板级 Timer 引脚 AF 表：`platform::stm32f4::pinmux` 的 `Tim`/`af_for_tim*`。
