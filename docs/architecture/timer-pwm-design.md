# Timer/PWM HAL 设计（P0 设计，2026-12-26）

> 配套审计：[`timer-pwm-audit.md`](timer-pwm-audit.md)。本文件只定义**接口契约与所有权规则**，
> 实现按任务书 P1→P6 推进。所有未在实机验证的路径在能力矩阵里标 `NOT VERIFIED`。

## 1. 分层与文件布局（不破坏既有层）

```
src/platform/{stm32f4,stm32h743}/timer.rs    寄存器级：实例表、RCC、PSC/ARR、CCMR/CCER/BDTR/SMCR/DMA 触发
src/platform/{stm32f4,stm32h743}/pinmux.rs   新增：TIM 引脚/通道 → AF（按引脚核对，不是按实例推断）
src/hal/timer.rs                             hal::timer::Timer（时基，保持现有语义不改签名）
src/hal/pwm.rs                               新增：KestrelOS PWM 扩展 trait（极性/对齐/共享周期/多通道）
src/hal/stm32f4/pwm.rs / stm32h743/pwm.rs    实现 embedded_hal::pwm::SetDutyCycle + hal::pwm 扩展
src/hal/pin.rs                               PeripheralClaim（已有） + 新增 ChannelClaim（实例×通道位图）
boards/{kestrel_f405,XHH743}/                 纯描述：TimerPins（实例、通道、引脚、默认频率/极性）、TimerResource
applications/examples/timer_*.rs              示例应用（PWM 多通道、互补+死区+Break、IC、编码器、OnePulse、DMA）
src/selftest*.rs                              行为断言（不依赖示波器的那部分）
docs/architecture/timer-pwm-{audit,design,matrix}.md  审计/设计/能力矩阵
```

## 2. 能力域与 trait 划分（避免「巨型 trait」）

每个能力域一个独立 trait，由一个**能力句柄类型**实现；不让 `hardware timer` 实现全部。

| 能力域（任务书） | Trait / 类型 | 说明 |
| --- | --- | --- |
| 时基、计数、更新中断 | `hal::timer::Timer`（已有） | 不变 |
| PWM 输出（基础） | `embedded_hal::pwm::{ErrorType, SetDutyCycle}` | 只用 1.0 标准接口（1.0 只有 `SetDutyCycle`，没有周期/极性） |
| PWM 扩展：频率/极性/对齐/使能 | `hal::pwm::{PwmExt, Polarity, Alignment}` | `set_frequency_hz(&mut self, hz) -> Result<(), Self::Error>`、`set_polarity`、`set_alignment`、`enable/disable`、`period_hz()` |
| 共享周期协商 | `hal::pwm::SharedPeriod` | `claim_channel()`、`set_period(hz) -> Result<PeriodChange, HalError>`：若同实例还有别的通道在输出则 **`Err(HalError::Busy)`**，不静默改别人周期；`force_set_period` 显式覆盖并把其它通道置为占空比 0（安全默认） |
| Output Compare | `hal::timer::OutputCompare` | `set_ccr_raw`、`set_compare(mode, ccr)`、事件计数 |
| Input Capture | `hal::timer::InputCapture` | 边沿选择、`latest_capture() -> Option<u32>`、溢出/捕获计数 |
| PWM Input | `hal::timer::PwmInput` | 组合 IC1/IC2 测量（H7/F4 同样用 TI1 两通道） |
| Encoder | `hal::timer::Encoder` | `position()`、`direction()`、`clear()`（SMS=001/010/011） |
| One Pulse | `hal::timer::OnePulse` | `arm(ticks)`、`finished()`（OPM=1，单次后停） |
| 同步 | `hal::timer::Sync` | 主从触发（TRGO 输出/TS 输入枚举，有限组合） |
| 互补 PWM | `hal::timer::Complementary` | 仅 TIM1/TIM8；`enable_complementary(channel, dead_time_ns)`、`disable` |
| 死区 | `hal::timer::DeadTime` | DTG 字段编码（按 DTG 表分段计算，范围外返回 `Err(Config)`） |
| Break 安全关断 | `hal::timer::BreakInput` | `configure_break(polarity, filter)`、`break_active()`、`clear_break()`（写 BIF 清） |
| Timer DMA | `hal::timer::TimerDma` | 绑定 DMA 通道（CCR/ARR 更新、触发），仅声明能力+绑定，不搬数据 |

`hal::pwm` 的扩展 trait 带 `Error = <Self as embedded_hal::pwm::ErrorType>::Error`，统一映射到 `HalError`
（`Config`/`Busy`/`Timeout`），不新增错误枚举。

## 3. 所有权与冲突规则（硬约束，落到代码）

1. **实例独占**：`PeripheralClaim::claim(PeripheralKind::Timer, inst)` 不变（同一实例第二个 `claim` → `Err(HalError::Config)`）。
2. **通道独占**：新增 `ChannelClaim::claim(inst, channel)`（`hal::pin` 内位图，实例 0..N × 通道 0..3）。
   同通道第二个句柄 → `Err(HalError::Config)`；Drop 释放（与现有 `PinClaim` 一致，但**不**碰硬件）。
3. **一实例多通道共享周期**：`PwmGroup::new(inst, freq_hz) -> Result<(PwmGroup, PwmChannelHandle...)>` 或
   `PwmChannel::new` + `SharedPeriod::claim_channel`。设计取后者（改动最小）：
   - `PwmChannel::new(inst, ch, freq, duty)`：占实例（若未占）+ 占通道；若实例已被**本进程**其它 `PwmChannel` 占用则不报错，
     而是加入同实例的「通道表」（静态表 4 项）；只有真正被别的子系统（`PeripheralClaim` 脏位）占用才 `Err`。
   - **改频率**：`PwmChannel::set_frequency_hz(hz)` 检查该实例通道表里其它通道 → 有 enabled 的别的通道就
     `Err(HalError::Busy)`；全部禁用/未使能才写 PSC/ARR。`force_set_period` 显式把其它通道占空比置 0（写 CCR=0）后改周期。
   - 通道句柄只写自己的 `CCRx`/`CCMRx` 字段，**禁止**写别的通道字段（F4/H7 寄存器文档注释里已按此实现）。
4. **引脚**：`PwmChannel::new_with_pins(inst, ch, sck…)` 或 Board 层 `TimerResource::into_pwm(channel, cfg)` 负责
   `gpio::init_alt(pin, af, …)`；AF 来自 `pinmux::tim_pin(inst, ch, pin) -> Option<u8>`（按引脚核对）。
   引脚已被 HAL 登记占用 → `Err(HalError::Config)`（走 `PinClaim`）。
5. **时钟变化**：`timer_clocks()` 每次配置时重读；`rebase_after_clock_change()` 显式重算 PSC/ARR（保留频率），
   由调用方在改 SYSCLK/PLL 后调用；不提供隐式全局钩子（内核不依赖 HAL）。
6. **溢出/预装载**：ARR/CCR 写用 ARPE=1 + 预装载；`configure` 等 UG 后再清 UIF；32 位实例（H7 TIM2/TIM5、F4 TIM2/TIM5）
   允许 >16 位 ARR；16 位实例超限返回 `Err(Config)`，不截断。
7. **中断并发**：每实例一个 IRQ handler（`arch::armv7m::irq::register`），内部用 `AtomicU32` 计数（UIF/CCxIF/BRK），
   ISR 内只做有界操作；不用锁、不分配；handler 卸载在 `close()`。
8. **安全关断**：
   - `PwmChannel::disable()`：清 `CCER.CCxE`（输出回到 GPIO 空闲态）；
   - `PwmChannel::emergency_stop()`（或 `Close`）：先清 CCxE 再停表（CEN=0），写 EGR.UG；
   - Break：硬件 `BDTR.BKE`+`BKP`，Break 触发后 MOE 清零 → PWM 引脚由硬件强制为无效电平（不依赖软件）。
   - 关闭顺序：先停输出再关时钟/RCC，避免悬空高电平。
9. **DMA**：`TimerDma::bind(channel, dma_ch)` 只登记（`StreamClaim` 已有），实际搬运由调用方/平台 DMA 完成；
   W25N 那次的经验：未实测的 DMA 路径必须标 `NOT VERIFIED`。

## 4. 高级定时器（TIM1/TIM8）落地点

- 实例枚举：`platform::stm32f4::timer::Instance` / `stm32h743::timer::Instance` 增 `Tim1`（F4/H7）与 `Tim8`（H7；F4 可只做 Tim1），
  基址 F4：TIM1 0x4001_0000、TIM8 0x4001_0400；H7：TIM1 0x4001_0000、TIM8 0x4001_0400；RCC（F4 APB2ENR bit0/bit1；
  H7 APB2ENR bit0/bit1）；IRQ：TIM1_BRK/TIM1_UP/TIM1_TRG_COM/TIM1_CC = 24/25/26/27（H7 同）；TIM8 同 43..46（F4）/44..47（H7，待核对手册）。
- 寄存器新增：`BDTR +0x44`（DTG[7:0]、LOCK[9:8]、OSSI[10]、OSSR[11]、BKE[12]、BKP[13]、AOE[14]、MOE[15]）、
  `CCMRx.OCxM` 支持 0b110/0b111（PWM1/2）、`CCER.CCxNP`（互补通道）、`DCR`/`DMAR`（DMA 突发）。
- 这些寄存器位置按 F4 RM0090 / H7 RM0433 核对后再写（**未核对前不得猜**，实现文件注释要写依据）。

## 5. 实施顺序（对应任务书 P1–P6，每阶段独立可编译）

| 阶段 | 内容 | 验证 |
| --- | --- | --- |
| P1 | 实例/通道占用模型、pinmux TIM AF 表、基础计数/时基/中断整理（保持既有 API 兼容） | 编译 + QEMU 自测 + 既有实机 selftest 不退化 |
| P2 | PWM 多通道共享周期 + 频率/极性/对齐 + 冲突检查 + 安全停止 | 编译 + 寄存器级断言；需示波器/回环实测 |
| P3 | IC/PWM Input/OC/Encoder/OnePulse/Sync | 同上 |
| P4 | TIM1/TIM8 互补/死区/Break + TIM DMA | 同上；Break 需硬件拉低 BKIN 或软件强制 |
| P5 | Board 资源（F405/H743）+ 示例应用 | 编译 + 实机跑通示例打印 |
| P6 | 全量回归 + 实机测量（50/400 Hz、1 kHz、20 kHz；占空比 0/25/50/75/100%）+ 文档/矩阵 | 见下 |

## 6. 验证手段与诚实边界

- **没有示波器**：50 Hz/400 Hz/1 kHz/20 kHz 与占空比 0/25/50/75/100% 的「示波器测量结果」本环境无法产出。
  可选替代（需用户确认接线）：
  1. **片内回环**：PWM 输出引脚（如 PA8）用杜邦线接到另一 TIM 的输入捕获引脚（如 PA0/TIM2_CH1），
     固件用 IC 测周期与高电平宽度并打印 → 这是**仪器级测量**（误差 = 定时器分辨率），可写进证据；
     ≠ 示波器，能力矩阵里如实写「自测回环，非示波器」。
  2. 用户自己用示波器测并给数值，我写进文档。
- **无 F4 硬件**（当前只有 H743 + ST-Link）：F4 的 Timer/PWM 只能是 `COMPILE PASS` + `NOT VERIFIED`。
- 所有 P1–P6 的实机结果只引用真实日志（`docs/evidence/*.log`），未跑过的项一律 `NOT VERIFIED`。

## 7. 风险

1. TIM1/TIM8 的 IRQ 号、BDTR 位域、DTG 编码在 F4/H7 有差异 → 必须按手册核对后再写（本轮审计未核对，标 TODO）。
2. H7 的 `TIMxSEL` 内核时钟选择器未建模：如果时钟初始化改成 PLL2/PLL3 供 TIM，需要补选择器读取；当前用 APB timer clock（×2 规则）。
3. 片内回环测量需要额外接线，可能与其他板级资源冲突（PA0/PA8 是否可用要用户确认）。
4. 周期共享的「同实例多通道」需要静态通道表（4 项/实例），会增加 RAM 与锁；需保证不引入内核依赖（hal 层不碰 kernel）。

---

## P1–P6 实际落地偏差（接口与本文设计的差异，2026-12-26）

写在这里只为了不让后续维护者把“设计意图”当成“已实现事实”：

1. **中心对齐的实现方式**：未改 `configure_pwm` 算法，而是在 `configure_pwm_center`
   里先按边沿算出时基、再写 `CR1.CMS=01` 并把 `ARR` 减半、重算 CCR（实测
   `edge_arr=63999 → center_arr=31999`、反算仍 1000 Hz）。属性上是“后置修正”而不是重写时基求解。
2. **P3 句柄只有轮询接口**（`poll()`），没有中断接线，`overflow_count()` 恒为 0（更新事件未使能）。
3. **编码器/PWM输入/OnePulse 句柄独占整个实例**（`PeripheralClaim::Timer`），与 PWM 的共享租约
   不混用；编码器仅支持 `SMS=001`（非 4 倍频）。
4. **高级定时器能力拆成 4 个小 trait**（`MainOutput`/`DeadTime`/`Complementary`/`BreakInput`），均由 `PwmChannel`
   实现；非高级定时器调用返回 `Err(HalError::Unsupported)`（不伪装成功）。
5. **Timer DMA**：只实现定时器侧位与 `DCR`、`DMAR` 写入（`TimerDma` trait）；`DMAR` 实测写后立即读回为 0，
   真实 DMA 传输与 DMAMUX 请求号（除 TIM2 已有常量外）**未按手册核对，代码里不猜**。
6. **H7 外设写后立即读可能读到旧值**（BDTR/DMA 位实测都中招）——
   写配置后读回校验必须带重试，否则断言会假失败。
7. **F4 板级 Timer 引脚 AF 表未做**：本环境没有 F4 数据手册/pin data XML，按「不得按实例统一推断」的硬约束，
   宁可缺失也不填写未核对的 AF 值。
