# Timer/PWM HAL 建设 —— P0 架构审计（2026-12-26）

> 任务：《KestrelOS Timer/PWM HAL 完整建设任务书》P0「架构审计和设计」。
> 本文只写**代码文件里能核对到的事实**（行号对应当前 `release/1.0-completion` 工作树 HEAD `d43d19a`），
> 不写期望状态。设计与分层见 [`timer-pwm-design.md`](timer-pwm-design.md)。

## 1. 现有 Timer/PWM 相关代码清单（审计结论）

| 层 | 文件 | 现有能力 | 缺口 |
| --- | --- | --- | --- |
| Platform F4 | `src/platform/stm32f4/timer.rs`（433 行） | TIM2..TIM5；`init`（1 µs 基准，PSC=timer_clk/1 MHz−1）、`configure`（ARR/OPM）、`start/stop/is_running`、更新中断（UIE）、`configure_pwm`（PWM 模式 1、OCxPE、ARPE、EGR.UG）、`set_duty_permille/raw`、`disable_channel`、`deinit`、`force_deinit`、`clear_update_flag`、`clock_enabled/peripheral_enabled` | **只有 TIM2..5**（无 TIM1/TIM8 高级定时器，无 TIM9..14）；无输入捕获、无输出比较其它模式、无编码器、无单脉冲（OPM 只有字段）、无同步、无 BDTR（死区/互补/Break）、无 DMA 触发、无通道级占用、无极性/对齐配置、无引脚复用（timer 引脚 AF 完全没建模） |
| Platform H7 | `src/platform/stm32h743/timer.rs`（364 行） | TIM2..TIM5（32 位，APB1LENR bit0..3，IRQ 28/29/30/50）；`init` 为**自由函数**（`timer::init(inst)`）而非方法；同样有 `configure_pwm/set_duty_permille/disable_channel` | 同上；H7 还有 TIM1/TIM8（高级，APB2）、TIM12..17（APB1/APB2）未建模；H7 的 TIM 内核时钟选择器（`RCC_D2CCIP1R.TIMxSEL`）未建模，只用了 APB1 timer clock |
| HAL 抽象 | `src/hal/timer.rs`（44 行） | `trait Timer`（`resolution_hz/start_oneshot/start_periodic/stop/is_running/fires/counter`）+ `ErrorType` + `validate_ticks` | 只覆盖时基；注释明确写「通道/CCR 属于后续扩展（当前未实现）」 |
| HAL 实现 | `src/hal/stm32f4/timer.rs`、`src/hal/stm32h743/timer.rs` | `HardwareTimer` 实现 `hal::timer::Timer`（ISR 计数 `fires()`）、`TrackedResource`、`Drop` | 无通道/无中断注册以外的能力 |
| HAL PWM | `src/hal/stm32f4/pwm.rs`（137 行）、`src/hal/stm32h743/pwm.rs`（159 行） | `PwmChannel::new(inst, channel, freq_hz, duty_permille)`；实现 `embedded_hal::pwm::{ErrorType, SetDutyCycle}`；`PWM_MAX_DUTY=1000`；`instance/channel/frequency_hz/duty_permille/disable/enable/close` | **一个 `PwmChannel` 独占整个实例**（`PeripheralClaim::Timer` 按实例登记，同实例第二个通道 `Err(Config)`）→ 不能多通道独立占空比；无极性、无对齐、无 `set_period`（改频率只能重建）；`SetDutyCycle` 只是接口实现，语义未含共享周期协商 |
| 资源占用 | `src/hal/pin.rs` | `PinClaim`（端口/引脚位图）、`PeripheralClaim`（`PeripheralKind::{Spi,Usart,I2c,Timer,Adc,Rtc}`，按**实例**）；`is_peripheral_claimed`/`claimed_count` | **没有通道级占用**（TIM 的 4 个通道无法分别登记）；没有 timer 实例数的统一上限定义 |
| 引脚复用 | F4 `pinmux.rs`、H7 `pinmux.rs` | 只建模 SPI / USART / I2C 的引脚集合与 AF（AF 号） | **TIM 的引脚/AF 完全没建模**：任何 PWM/IC 引脚都无法做合法性校验；任务书要求「GPIO AF 按引脚核对」目前无法满足 |
| 中断 | `src/arch/armv7m/irq.rs` | `register/unregister/take_handler/is_registered/registered_count/in_isr`（静态 handler 表，统一分发器） | 现有 Timer 只在 HAL 内部注册「更新中断计数」handler；无通道事件中断（CCxIE）、无 Break 中断、无捕获中断框架 |
| DMA | F4 `platform/stm32f4/dma.rs`、H7 `platform/stm32h743/dma.rs`、`hal/dma.rs` | 内存到内存（`MemCopy`）；H7 `Request` 枚举只列了 `Mem2Mem=0`、`Tim2Ch1=18`、`Tim2Up=22`、I2C1/SPI1/USART1 等少量 | **无 TIM 的 CCR/ARR DMA 突发（`TIMx_DIER.UDE/CCxDE`）**；F4 只有 MEM2MEM，无外设方向 DMA（历史缺口 KI） |
| 板级 | `boards/kestrel_f405`、`boards/XHH743` | 只有 I2C1（H7）、SPI1/USART1/I2C1/LED/按键（F405）、H7 SPI3（本轮新增） | **没有任何 Timer/PWM 资源登记**（无引脚、无实例、无通道） |
| 应用/自测 | `src/selftest.rs`（`m7.hal_timer`、`m7h.hal_stm32h743`）、`applications/` | 时基/中断计数断言；无 PWM 行为断言 | 无 PWM 频率/占空比断言、无冲突/安全停止断言、无示波器或捕获测量 |

## 2. 与任务书条款的差距（逐条）

| 任务书要求 | 现状 | 判定 |
| --- | --- | --- |
| 复用已有 Clock/GPIO/DMA/Interrupt/Resource | `clock::timer_clocks()`、`platform::gpio::init_alt`、`hal::pin::*Claim`、`arch::armv7m::irq`、`hal::dma` 都在，可直接复用 | 满足（设计上复用） |
| 内核自研、驱动在 Platform、资源映射在 Board | 分层方向已确立（`run.sh --check` 纯度门禁） | 满足 |
| embedded-hal PWM 基础接口 + KestrelOS 扩展 | 只有 `SetDutyCycle`；扩展 trait 不存在 | **缺** |
| 不得塞进一个巨型 trait | `hal::timer::Timer` 尚小；但没有拆分设计 | 需设计（见设计文档 §3） |
| Timer 实例独占 / Channel 独占 | 实例独占有（`PeripheralClaim`）；**通道独占没有** | **缺** |
| 同一 Timer 的 PWM Channel 共享周期 | 现在做不到（同实例只能有一个 `PwmChannel`） | **缺** |
| 改频率前检查其他 Channel，禁止静默影响 | 无协商机制（改频率=重建实例） | **缺** |
| GPIO AF 按引脚核对 | timer 引脚 AF 表不存在 | **缺** |
| F4/H7 各自 RCC 时钟计算与寄存器 | 有 `timer_clocks()`；H7 的 `TIMxSEL` 未建模；高级定时器时钟（APB2 timer）未用于任何实例 | 部分 |
| 动态时钟变化 / 溢出 / 预装载 / 中断并发 / 安全关断 | 仅 PWM 用了 ARPE + EGR.UG；无时钟变化重算、无溢出处理、无 Break 安全关断 | **缺** |
| 50 Hz/400 Hz/1 kHz/20 kHz + 0/25/50/75/100% 实机测量 | 从未在实机上测量过 PWM（无示波器证据） | **NOT VERIFIED** |
| IC/Encoder/OnePulse/互补/死区/Break/DMA 实机 | 功能都不存在 | **NOT IMPLEMENTED** |

## 3. 硬件可用资源（审计到的实例与中断）

| 芯片 | 已建模实例 | 未建模但芯片有 | 备注 |
| --- | --- | --- | --- |
| STM32F405/F407 | TIM2..TIM5（APB1） | TIM1/TIM8（高级，APB2，带 BDTR/互补/Break）、TIM6/TIM7（基础）、TIM9..TIM14（APB2，部分带 1 通道） | F4 的 `Peripheral` 枚举没有 Tim1/Tim8/Tim6/7/9..14，RCC 位与 IRQ 都未登记 |
| STM32H743 | TIM2..TIM5（APB1LENR bit0..3） | TIM1/TIM8（高级）、TIM6/TIM7/TIM15/TIM16/TIM17/TIM12/TIM13/TIM14 | H7 的 `Peripheral` 枚举同样只到 TIM2..5 |

> 高级定时器（TIM1/TIM8）是互补 PWM / 死区 / Break 的唯一载体，两个平台都必须先补实例、RCC 与 IRQ。

## 4. 复用点清单（实施时直接用，不重写）

1. 时钟：`platform::stm32f4::clock::timer_clocks()`、`platform::stm32h743::clock::timer_clocks()`（含 APB 预分频 ×2 规则）。
2. 引脚：`platform::{stm32f4,stm32h743}::gpio::init_alt(pin, af, AltDrive, Pull, OutputSpeed)`。
3. 占用：`hal::pin::{PinClaim, PeripheralClaim, PeripheralKind}` + `hal::reclaim::{track, TrackedResource}`。
4. 中断：`arch::armv7m::irq::{register, unregister, take_handler}` + `arch::armv7m::nvic`。
5. DMA：`hal::dma::{MemCopy, StreamClaim}`、平台 DMA 的 `Request` 表（需补 TIM 相关请求号）。
6. 板级：`boards/*/peripherals.rs` 的纯描述结构（实例 + 引脚 + 默认配置）+ `mod.rs` 的资源包装（`!Copy`、消费式初始化）。

## 5. 结论

- 现有代码只能算**时基 + 单通道 PWM 骨架**，任务书要求的 7 个能力域里只有第 1、2 项有部分实现。
- 三个结构性缺口必须先解决，否则后续无处落地：**①通道级占用模型 ②Timer 引脚 AF 表 ③高级定时器实例/RCC/IRQ**。
- P0 设计见 [`timer-pwm-design.md`](timer-pwm-design.md)；实施顺序按任务书 P1→P6，每一阶段都要能单独编译通过且不改坏既有功能。
