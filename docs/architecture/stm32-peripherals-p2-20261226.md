# STM32F4/H7 外设补齐：PWM / ADC / RTC（1.0 P2，2026-12-26）

> 任务书 §四「STM32F4 / STM32H7 全层级完善」的缺口补齐。全部**未实机验证**（无探针、无模拟输入、
> 无 LSE 晶振、无 PWM 负载），只有**编译通过**（组合 05/06/07/08/09 等，日志见 `docs/evidence/compile-logs/`）。

## 1. 新增文件与层级

| 层 | 文件 | 内容 |
| --- | --- | --- |
| Platform（F4） | `src/platform/stm32f4/timer.rs`（扩） | `Channel{Ch1..Ch4}` + `configure_pwm/set_duty_permille/set_duty_raw/duty_raw/channel_enabled/disable_channel`（PWM 模式 1：`OCxM=110`、`OCxPE=1`、`CCER.CCxE`、`CCRx`、`PSC/ARR`） |
| Platform（H7） | `src/platform/stm32h743/timer.rs`（扩） | 同上（H7 的 TIM2..TIM5 寄存器布局与 F4 相同；`PSC` 用 `clock::timer_clocks()` 的运行期读数） |
| HAL（F4） | `src/hal/stm32f4/pwm.rs`（新） | `PwmChannel` 实现 `embedded_hal::pwm::SetDutyCycle`（`max_duty_cycle=1000` 千分比）+ `new/set_frequency_hz/disable/enable/close` |
| HAL（H7） | `src/hal/stm32h743/pwm.rs`（新） | 同上（模板同构，平台路径不同） |
| Platform（F4） | `src/platform/stm32f4/adc.rs`（新） | ADC1：`SR/CR1/CR2/SMPR1/SMPR2/SQR1/SQR3/DR` + `ADC123_COMMON.CCR.ADCPRE`；12 位、单通道、单次/连续、轮询 |
| Platform（H7） | `src/platform/stm32h743/adc.rs`（新） | ADC1：`ISR/CR/CFGR/SMPR1/SMPR2/SQR1/DR` + `ADC12_COMMON.CCR`（同步时钟 `CKMODE/PRESC`）；退 `DEEPPWD` → `ADVREGEN` → `ADEN` 等 `ADRDY` |
| HAL（F4/H7） | `src/hal/stm32f{4,743}/adc.rs`（新） | `Adc1`（`new/read_once/read_millivolts/start_continuous/read_continuous/stop/close`，`VREF_MV_NOMINAL=3300` 名义值） |
| Platform（F4/H7） | `src/platform/stm32f{4,743}/rtc.rs`（新） | RTC v2：`init(clock)`（LSI/LSE + `BDCR` + `PRER=32768 分频` + 初始化模式）、`datetime()`、`set_datetime()`、`DateTime`（BCD 解码） |
| HAL（F4/H7） | `src/hal/stm32f{4,743}/rtc.rs`（新） | `Rtc`（`new(clock)/datetime/set_datetime/bdcr/isr/close`）；`Drop` **不**关备份域时钟 |
| HAL 公共 | `src/hal/pin.rs`、`src/hal/mod.rs` | 新增 `PeripheralKind::{Adc, Rtc}`（占用位图从 4 类扩到 6 类）；`impl embedded_hal::pwm::Error for HalError` |
| Platform（F4） | `src/platform/stm32f4/rcc.rs`（扩） | `Peripheral::{Adc1, Adc2, Adc3}`（APB2ENR bit8/9/10） |
| Platform（H7） | `src/platform/stm32h743/rcc.rs`（扩） | `Peripheral::{Adc1, Adc2}`（AHB1ENR bit5，共用一位 → `Bus::Ahb1`） |

## 2. 寄存器事实来源

| 事实 | 来源 | 备注 |
| --- | --- | --- |
| F4 ADC 位域/基址 | ST CMSIS `stm32f405xx.h` | `ADC1_BASE=0x4001_2000`（APB2）；`ADC123_COMMON=0x4001_2300`；`SR/EOC=1`、`CR1/RES=24`、`CR2/{ADON 0,CONT 1,ALIGN 11,EXTSEL 24,EXTEN 28,SWSTART 30}`、`SQR1/L=20`、`SQR3/SQ1=0`、`SMPR1=SMP10..`、`SMPR2=SMP0..`、`CCR.ADCPRE=16:17`、`RCC_APB2ENR.ADC1EN=8` |
| H7 ADC 位域/基址 | ST CMSIS `stm32h743xx.h` | `ADC1_BASE=0x4002_2000`（**D2/AHB1**）；`ADC12_COMMON.CCR=公共块+0x08`（`CKMODE=17:16`、`PRESC=21:18`）；`CR/{ADEN 0,ADSTART 2,ADSTP 4,BOOST 8:9,ADVREGEN 28,DEEPPWD 29}`；`ISR/{ADRDY 0,EOC 2,OVR 4}`；`CFGR/{RES 2:4,EXTEN 10:11,OVRMOD 12,CONT 13}`；`SQR1/{L 0:3,SQ1 6:10}`；`SMPR1=SMP0..9`、`SMPR2=SMP10..19`；`RCC_AHB1ENR.ADC12EN=5` |
| H7 ADC 同步时钟 | ST HAL `stm32h7xx_hal_adc.h`（`ADC_CLOCK_SYNC_PCLK_DIV{1,2,4}`） | 用 `CKMODE≠0` 的同步 AHB 时钟 + `PRESC`，不配置 `D3CCIPR.ADCSEL` |
| RTC v2 位域/基址 | ST CMSIS `stm32f405xx.h` + `stm32h743xx.h` | F4：`RTC 0x4000_2800`、`RCC 0x4002_3800`、`PWR 0x4000_7000`（`PWR_CR.DBP=bit8`，需 `APB1ENR.PWREN=28`）、`BDCR=RCC+0x70`（`LSEON 0`、`RTCSEL 9:8`、`RTCEN 15`）、`CSR=RCC+0x74`（`LSION 0`/`LSIRDY 1`）。H7：`RTC 0x5800_4000`、`RCC 0x5802_4400`（`BDCR` **同为 +0x70**）、`PWR 0x5802_4800`（`PWR_CR1.DBP=bit8`）、**无 PWREN 门控位** |
| RTC 寄存器偏移 | 两芯片相同（RTC v2） | `TR 0x00`、`DR 0x04`、`CR 0x08`、`ISR 0x0C`、`PRER 0x10`、`WPR 0x24`；`CR.INIT=7`、`ISR.RSF=5`、`ISR.INITF=6`、`WPR` 键 `0xCA`/`0x53` |
| PWM（TIM2..TIM5） | RM0090/RM0433 的 TIM 寄存器（与既有 F4 `platform/stm32f4/timer.rs` 头注一致） | `CCMR1 0x18`/`CCMR2 0x1C`：每通道 8 位（`CCxS=00`、`OCxPE=bit3`、`OCxM=bits 6:4` = `110` PWM1）；`CCER 0x20`：`CCxE=0/4/8/12`；`CCR1..4 = 0x34/0x38/0x3C/0x40`；`PSC 0x28`、`ARR 0x2C`、`EGR 0x14`、`CR1.ARPE=7` |

## 3. 能力与**明确限制**

### 3.1 PWM（`PwmChannel`）
- 一个通道独占**整个定时器实例**（`PeripheralClaim::Timer` 按实例占用）；同实例第二个通道
  拿不到句柄（`PeripheralClaim` 冲突 → `Err(Config)`）。多通道要拆到不同 TIM 实例。
- 只做 **PWM 模式 1**、**单端输出**、**高有效**；**没有**互补/死区（TIM1/TIM8 的 BDTR）、
  **没有**输入捕获、**没有**刹车、**没有**中断。
- `max_duty_cycle() = 1000`（千分比）；`set_duty_cycle` 超过 1000 会被夹到 1000。
- 频率计算用 `PSC`（0..=0xFFFF）与 `ARR`（按实例位宽）搜索：`f = timer_clk / ((PSC+1)(ARR+1))`，
  选不出合法组合返回 `Err(Config)`。
- **未实机验证**：无示波器/负载证据；`CCMR` 位域按手册与既有平台注释写，没有寄存器读回的实测记录。

### 3.2 ADC（`Adc1`）
- 只做 **ADC1、单通道、12 位（H7 数据寄存器未右移）、轮询**；**没有** DMA、中断、看门狗、
  注入组、多重模式、差分；**引脚模拟模式不在这里配**（板级引脚未声明；调用方先用 `platform::gpio`）。
- F4：`ADCCLK = PCLK2 / {2,4,6,8}`，选第一个 ≤ 36 MHz 的；`EXTSEL=SWSTART(0b1110)`、`EXTEN=01`。
  H7：`ADCCLK = AHB / {1,2,4}`（同步 `CKMODE=00`），选第一个 ≤ 50 MHz 的；`EXTEN=00`
  （只靠 `ADSTART` 软件触发），**不声明** `EXTSEL` 的软件触发编码语义（未离线核对 RM0433 的
  EXTSEL 值表，因此显式写 0）。
- H7 的电压调节器启动用**有界自旋近似**（`4000` 次 `spin_loop`，手册要求 ≥ 4 µs），不是由时钟
  算出的精确延时 —— 时钟不同可能导致等待不足；如实记录。
- `read_millivolts()` 按 `VREF_MV_NOMINAL = 3300` 换算，**未校准**（没有 VREFINT 校准读数）。
- **未实机验证**：没有接任何模拟输入。

### 3.3 RTC（`Rtc`）
- 只做**日历读写**：`init(Lsi|Lse)`、`datetime()`、`set_datetime()`、`bdcr()`/`isr()` 诊断。
- **没有**闹钟/唤醒/时间戳/侵入检测/校准（`CALR` 不动）/亚秒；**没有** LSE 失败后的自动切换与重试。
- `PRER` 固定为 `async=127, sync=255` → `(127+1)×(255+1) = 32768` → 32.768 kHz 输入得 1 Hz；
  **LSI 未校准**（F4 LSI 标称 ~32 kHz ±5% 量级），所以这路日历"能走但不准"。
- `set_datetime` **不**推导星期（由调用方给 1..=7）；字段越界返回 `Invalid`。
- `Drop`/`close` **不**关 BDCR/RTC 时钟（关掉会丢日历）。
- **未实机验证**：没有 LSE 晶振、没有实机走时记录。

## 4. 验证

| 组合 | 结果 | 日志 |
| --- | --- | --- |
| 05 F405 app | rc=0 | `docs/evidence/compile-logs/05-f405-app.log`（P6 统一刷新） |
| 06/07 F405/F407 selftest | rc=0 | 同上 |
| 08/09 H743 app/selftest | rc=0 | 同上 |
| PWM 频率/占空比、ADC 读数、RTC 走时 | **NOT VERIFIED** | 无硬件 |

> 上面的组合在 P2 提交时已单独 `cargo check` 验证 `errors=0`；P6 会统一重跑并落日志。
