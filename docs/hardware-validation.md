# 实机验证记录（F407 / H743 证据索引）

> 本文件只记录**实机**（真实芯片 + J-Link/probe-rs + RTT）的证据与实机边界；**当前测试基线与完成度只在 [`STATUS.md`](../STATUS.md)**。
> 每条证据绑定：日期 / commit（被测源码）/ 构建 / 命令 / 日志路径。原始日志只追加不改写，放 `docs/evidence/`。
> QEMU 结果不写入本文件（QEMU 见 `STATUS.md` §3/§4 与 `run.sh`）。

## 1. 硬件事实（不是测试结果）

| 项 | STM32F407 | STM32H743 |
| --- | --- | --- |
| 芯片 | STM32F407（Cortex-M4F；`probe-rs --chip STM32F407VE`） | STM32H743IIT6（Cortex-M7；`--chip STM32H743ZI`） |
| 复位默认时钟 | HSI 16 MHz（未切 PLL；**实测已切 HSE 8 MHz → PLL 168 MHz**，见 §3.5） | HSI 64 MHz（复位默认）；**2026-12-25 已实测切到 HSE 8 MHz → PLL1 → 64 MHz**（`m7h.clock_hse_pll`） |
| 板载晶振（用户 2026-12-20 确认） | **8 MHz = HSE（系统时钟源）**；**32.768 kHz = LSE（RTC 低速）** | **8 MHz = HSE**（用户 2026-12-25 更正：当前板载晶振是 8 MHz，早期记的 25 MHz 不适用）；**32.768 kHz = LSE（RTC 低速）** |
| 节拍 | 1 kHz SysTick（HSI 16 MHz / 16_000） | 1 kHz SysTick（64 MHz / 64_000） |
| 控制台 | SEGGER RTT（`src/rtt.rs`；8 KiB 上行缓冲，F407 放 CCM） | 同（RTT） |
| 周期计数器 | DWT CYCCNT（`platform::cycles()`） | 同 |
| Flash / SRAM | 512 K / 128 K SRAM + 64 K CCM | 1024 K / 512 K AXI SRAM |
| 链接注意 | `UAPP_STACK`/`UserStack1024` 放 `.ccmram`（CCM 不受 MPU 检查，也不能 DMA） | 无 CCM 布局差异 |
| 调试器 | J-Link（`1366:0101:000000123456`）、probe-rs 0.32.0 | 同 |

## 2. F407 证据索引

| 日期 | commit | 构建 | 命令 | 结果 | 日志 |
| --- | --- | --- | --- | --- | --- |
| 2026-12-20 04:11 | 3ceb818 | release | `./scripts/hw.sh --selftest --speed 1000 --timeout 25` | **40/40** 通过 | `docs/evidence/f407-release-selftest-40-2026-12-20.log` |
| 2026-12-20 04:07 | 3ceb818（早于 fault.rs 文案小修） | debug（`opt-level=1`） | `./scripts/hw.sh --debug --selftest --speed 1000 --timeout 25` | **40/40**；`tick_load samples=150 last=2165 max=5128 budget=16000 overruns=0` | `docs/evidence/f407-debug-selftest-40-2026-12-20.log` |
| 2026-12-20 04:09 | 3ceb818 | release | `./scripts/hw.sh --neg usage-fault --speed 1000 --timeout 10` | 负向通过：`FAIL-FAST: UsageFault…`、`CFSR=0x00010000`、`HFSR=0x0`、`MMFAR/BFAR 不可用（VALID=0）`；停机后 `ICSR=0x0400F806` 仍可读 | `docs/evidence/f407-neg-usage-fault-2026-12-20.log` |
| 2026-12-20 | 3ceb818 | release | `./scripts/hw.sh --app --speed 1000 --timeout 6` | 烧录运行正常（日志仅横幅；`user/my_led` 无打印） | `docs/evidence/f407-app-2026-12-20.log` |
| 2026-12-20 02:06 | 修 KI-033 后 | release | `./scripts/hw.sh --selftest --speed 1000` | 37/37（当时断言数） | `docs/evidence/f407-release-selftest-after-tex-fix-2026-12-20.log` |
| 2026-12-20（更早） | K13 时点 | release / debug | `./scripts/hw.sh --selftest` | 38/38（当时断言数） | `docs/evidence/f407-{release,debug}-selftest-k13-2026-12-20.log` |
| 2026-12-19 | M8 后 | release | `./scripts/hw.sh --realtime` | DWT 统计：节拍抖动 12 周期（750 ns）、IPC 唤醒 avg 110.6 µs / max 139.7 µs | `docs/realtime-measurements-f407.md` |

## 3. H743 证据索引（板子已于 2026-12-20 18:26 被替换为 F405，后续 H743 结果需再换板）

| 日期 | commit | 构建 | 命令 | 结果 | 日志 |
| --- | --- | --- | --- | --- | --- |
| 2026-12-20 01:59 | 修 KI-033 后 | release | `./scripts/hw.sh --chip h743 --selftest --speed 1000` | 37/37 通过（当时断言数） | `docs/evidence/h743-*.log`、`docs/stm32h743-port-log.md` §5.2 |
| 2026-12-20 更早 | 修 KI-033 前 | release / debug | 同上 | 停在 `unprivileged_task_syscalls` 后 HardFault（`CFSR=0x01000082`、`MMFAR=0x20000000`、`SHCSR` 只有 `MEMFAULTENA`） → 修 `TEX=0b001` | `docs/evidence/h743-release-selftest-prefix-2026-12-20.log` |
| 2026-12-20 17:08 | cc26aef | release | `./scripts/hw.sh --chip h743 --selftest --speed 1000 --timeout 30` | **40/40** 通过 | `docs/evidence/h743-release-selftest-40-2026-12-20.log` |
| 2026-12-20 17:08 | cc26aef | debug（`opt-level=1`） | `./scripts/hw.sh --chip h743 --debug --selftest --speed 1000 --timeout 30` | **40/40**；`tick_load measured=true samples=101 last=5875 max=10714 budget=64000 overruns=0 ok=true` | `docs/evidence/h743-debug-selftest-40-2026-12-20.log` |
| 2026-12-20 17:09 | cc26aef | release | `./scripts/hw.sh --chip h743 --neg usage-fault --speed 1000 --timeout 15` | 负向通过：`FAIL-FAST: UsageFault…`、`CFSR=0x00010000`、`HFSR=0x0`、`MMFAR/BFAR 不可用（VALID=0）` | `docs/evidence/h743-neg-usage-fault-2026-12-20.log` |
| 2026-12-26 06:45 | 工作树（XH-H743 导出 `HAL_DELAY`/`HalDelay`；bmp388 驱动新版接入 app） | release | `./scripts/hw.sh --chip h743 --selftest` | **71/71** 通过：`[diag] h7_hal … board_delay_ok=true delay_cycles=64068 delay_nominal=64000 ok=true`（`HAL_DELAY.delay_ms(1)` 用 DWT 实测 64068 周期 ≈ 标称 64000） | `docs/evidence/h743-release-selftest-20261226-064515.log` |
| 2026-12-26 07:23 | 工作树（`bmp388` 驱动 v2 + `Config` 默认 **X4/X2 @ 50 Hz**，`validate()` 按手册校验 `meas_t < ODR 周期`） | release | `./scripts/hw.sh --chip h743 --app` | **应用周期采样成功**：`[baro] BMP388 @0x76 目标配置: Config { pressure_osr: X4, temperature_osr: X2, rate: Hz50, filter: Coeff3, mode: Normal, poll: PollPolicy { max_attempts: 100, interval_us: 100 } }` → `[baro] BMP388 识别成功 CHIP_ID=0x50` → `[baro] 温度: 14.87 °C | 气压: 103477.05 Pa`（约 1 s 间隔共 4 笔，温度 14.87–15.20 °C、气压 103473–103477 Pa） | `docs/evidence/h743-release-app-20261226-072313.log` |
| 2026-12-26 07:02 | 同上（**临时诊断注入**：直写 `PWR_CTRL=0x23`，测后已还原） | release | `./scripts/hw.sh --chip h743 --app` | 失败根因取证（旧默认 `X8`/`X2` @ 50 Hz 非法）：`after-init: err=0x04 status=0x10 pwr=0x03 osr=0x0b odr=0x02 cfg=0x04`，200 ms 内 `status` 恒 `0x10`（DRDY 不置位）；写 `PWR_CTRL=0x23` 后 `status=0x70`、`sample()` 输出 `温度 30.93 °C | 气压 103623.84 Pa` | `docs/evidence/h743-release-app-20261226-070240.log` |
| 2026-12-26 06:47 | 同上 | release | `./scripts/hw.sh --chip h743 --app` | 应用横幅 + `[baro] BMP388 @0x76 目标配置: Config { pressure_osr: X8, temperature_osr: X2, rate: Hz50, filter: Coeff3, mode: Normal, poll: PollPolicy { max_attempts: 100, interval_us: 100 } }`（驱动 `Bmp388::new(dev, HAL_DELAY, cfg)` 构造成功；此时尚未采样） | `docs/evidence/h743-release-app-20261226-064730.log` |
| 2026-12-26 05:31 | 工作树（`xhh7app` 最小应用：BMP388 校准块转储 + `from_bytes` 解析） | release | `./scripts/hw.sh --chip h743 --app` | `[xhh7app] chip_id=0x50 rev_id=0x03 … status=0x10(CMD_RDY) pwr_ctrl/osr/odr/config=0x00`；`calib_raw=[29,6d,03,4b,f6,68,01,a7,f9,23,00,6b,63,3f,74,f3,f6,be,42,0c,c4]`；14 个系数与手册 double 参考实现**逐位一致**（见 `docs/bmp388-calibration-check.md`） | `docs/evidence/h743-release-app-20261226-053143.log` |
| 2026-12-26 05:19 | 工作树（HAL 公共抽取：`hal/ownership`、`hal/delay`、`hal/serial::IoState`） | release | `./scripts/hw.sh --chip h743 --selftest` | **71/71** 通过（无新增断言；`[diag] h7_hal gpio_ok=true dup_reject=true i2c_ok=true dup_i2c_reject=true probe=ok chip_id=0x50 ok=true`） | `docs/evidence/h743-release-selftest-20261226-051913.log` |
| 2026-12-26 05:13 | 工作树（`hal::stm32h743` 最小适配：GPIO + I2C + DwtDelay；Board 改用 HAL 句柄） | release | `./scripts/hw.sh --chip h743 --selftest` | **71/71** 通过（+`m7h.hal_stm32h743`）：`[diag] h7_hal gpio_ok=true dup_reject=true i2c_ok=true dup_i2c_reject=true probe=ok chip_id=0x50 ok=true`；`board_driver board=true(xh-h743 …) ok=true` | `docs/evidence/h743-release-selftest-20261226-051312.log` |
| 2026-12-26 04:39 | 工作树（`board-xh-h743` 最小板级 Board，只做 I2C1） | release | `./scripts/hw.sh --chip h743 --selftest` | **70/70** 通过：`[diag] board_driver board=true(xh-h743 (STM32H743IIT6, 8 MHz HSE -> PLL1 64 MHz, RTT console)) … ok=true`，`h7_i2c_transfer … device=true ident=0x50 data_ok=true ok=true` | `docs/evidence/h743-release-selftest-20261226-043931.log` |
| 2026-12-26 04:39 | 同上 | release | `./scripts/hw.sh --chip h743 --app` | 烧录并运行到应用横幅 `应用目录：applications/   板级：xh-h743 (STM32H743IIT6, 8 MHz HSE -> PLL1 64 MHz, RTT console)`（**应用体 `applications/examples/xhh7app.rs` 仍为空文件，用户自填**） | `docs/evidence/h743-release-app-20261226-043952.log` |
| 2026-12-26 04:01 | 工作树（H743 I2C **阶段二**：probe/write/read/write_read/recover） | release | `./scripts/hw.sh --chip h743 --selftest` | **70/70** 通过（+`m7h.i2c_transfer`）：`probe=ok write=ok write_read=ok read=ok recover=ok burst_ok=true counts=10,10 device=true ident=0x50 data_ok=true op_ok=true clean_ok=true recover_ok=true isr_after=0x00000001,0x00000001 ok=true`；`[diag] h7_i2c_data addr=0x76 reg=0x00 rd=[0x50, 0x03]`（**0x76 = 用户确认的板载气压计 BMP388**，CHIP_ID=0x50 与手册一致）。SCL 频率示波器实测 `NOT VERIFIED` | `docs/evidence/h743-release-selftest-20261226-040137.log` |
| 2026-12-26 03:19 | 工作树（H743 I2C 阶段一：`stm32h743/{gpio,pinmux,i2c}.rs` + `clock::i2c_kernel_hz`） | release | `./scripts/hw.sh --chip h743 --selftest` | **69/69** 通过（+`m7h.i2c_config`）：`[diag] h7_i2c inst=i2c1 scl=PB6 sda=PB7 af=4 kernel_hz=64000000 timingr_100k=0x1095a49e timingr_400k=0x009a3859 cr1_100k=0x00000001 cr1_400k=0x00000001 isr_100k=0x00000001 isr_400k=0x00000001 init_ok=true cfg_ok=true idle_ok=true clock_ok=true distinct_ok=true ok=true`；时钟树同时复验 `src=HsePll sysclk=64000000 dev_permille=-12 ok=true`。空闲电平双证：`IDR` 回读高 + **用户实测 PB6/PB7 = 3.3 V 正常**；动态波形（上升/下降时间、t_LOW/t_HIGH）`NOT VERIFIED`（阶段一无事务） | `docs/evidence/h743-release-selftest-20261226-031957.log` |
| 2026-12-26 00:58 | 工作树（H743：HSE→PLL 64 MHz + `rcc` 外设门控映射） | release | `./scripts/hw.sh --chip h743 --selftest` | **68/68** 通过（`m7h.clock_hse_pll`：`src=HsePll sysclk=64000000 hserdy=true pllrdy=true sws_pll=true pllsrc_hse=true divm1=1 divn1=31 divp1=3 avg=63663 nominal=64000 dev_permille=-5 ok=true`；默认方案仍是 64 MHz） | `docs/evidence/h743-release-selftest-20261226-005820.log` |
| 2026-12-26 01:01 | 工作树（**临时**把默认时钟切到 400 MHz 方案做验证，测后已恢复 64 MHz） | release | `./scripts/hw.sh --chip h743 --selftest` | **67/68 FAIL**（仅 `m7h.clock_hse_pll` 失败）：`h7_vos d3cr_before=0x00006000 d3cr_after=0x0000c000 vosrdy_wait=false` → PWR VOS 写 `SCALE1` 后 `VOSRDY` 不置位 → 高频路径前置条件失败 → **安全回退 HSI 64 MHz**（`src=HsiFallback`，未做任何部分升频）。结论：当时**误用 libopencm3 的 VOS 枚举**（把 `0b11` 当 SCALE1；按 ST HAL `SCALE0=0b11`/`SCALE1=0b10`/`SCALE2=0b01`/`SCALE3=0b00`）。实机读回 `PWR_D3CR=0x6000`（VOS=0b01）= **SCALE2**。**第 2 次尝试**已改为写 `SCALE1=0b10`，但探针 USB 异常（烧录 RAM 校验失败 / `SwdDpFault` / `JtagGetIdcodeError`）**未能上机 → NOT VERIFIED**；默认方案保持 64 MHz | `docs/evidence/h743-release-selftest-20261226-010154.log` |
| 2026-12-25 21:50 | 工作树（H743 HSE 适配） | release | `./scripts/hw.sh --chip h743 --selftest` | **68/68** 通过（+`m7h.clock_hse_pll`）：`src=HsePll sysclk=64000000 hserdy=true pllrdy=true sws_pll=true pllsrc_hse=true divm1=1 divn1=31 divp1=3 rge=3 divp1en=true cr=0x03034025 cfgr=0x1b pllckselr=0x12 pllcfgr=0x0001000c pll1divr=0x0101061f fallback=true restored=true avg=63651 nominal=64000 dev_permille=-5 ok=true`（DWT 实测 64 MHz ≈ 64000 周期/拍；回退探针通过） | `docs/evidence/h743-release-selftest-20261225-215016.log` |
| 2026-12-25 18:01 / 18:42 | 3dd3f32 | release | `./scripts/hw.sh --chip h743 --selftest` | 67/67 通过 ×2（S1 后：+`m1.clock_spec_validation`） | `docs/evidence/h743-release-selftest-20261225-180130.log`、`docs/evidence/h743-release-selftest-20261225-184203.log` |
| 2026-12-20 17:09 | cc26aef | release | `./scripts/hw.sh --chip h743 --realtime --speed 1000 --timeout 20` | 首次实时性实测（HSI 64 MHz）：tick_interval n=200 min 63953 / avg 63975 / max 63986 cy，spread **33 cy（515 ns）**；drift dt=1000 tick 偏差 **+7403 / +7016 / +7015 ppm**（相对 CPU 时钟）；`ipc_wake` n=200 min 5778 / avg 5811 / max 7992 cy（90.8 / 124.9 µs）；`yield_round_trip` n=200 min 4322 / avg 4347 / max 6746 cy（67.9 / 105.4 µs）；单次切换估计 avg 2173 cy（33.95 µs）/ max 3373 cy（52.70 µs） | `docs/evidence/h743-realtime-2026-12-20.log` |

## 3.5 STM32F405（当前接入的板子；2026-12-20 18:26 用户告知「现在是 h405」）

| 项 | 事实 | 来源 |
| --- | --- | --- |
| 探针 | J-Link `1366:0101:000000123456`；`probe-rs info -v`：DPv1、Cortex-M4 TPIU/ETM，ROM Table Designer ST | 2026-12-20 18:2x 实测 |
| CPUID (`0xE000ED00`) | `0x410FC241` = Cortex-M4 r0p1 | SWD 读取 |
| DBGMCU_IDCODE (`0xE0042000`) | `0x10076413` → DEV_ID **0x413**（F405/F407/F415/F417 共用，probe-rs 无法自动识别具体型号） | SWD 读取 |
| RCC_CR (`0x40023800`) | `0x00001F2E` → HSION=1、HSIRDY=1、HSICAL=0x00、HSITRIM=0x1F、**HSEON=0** → 复位后仍运行在 **HSI 16 MHz**，未切 PLL、未开 HSE | SWD 读取 |
| Flash size / UID 寄存器 | `0x1FFF7A20/22` 读回 0（运行中读取不可靠；`0x1FFF7A14..1C` 有非零 UID）→ 型号与容量待用户看芯片丝印确认 | SWD 读取 |
| 芯片型号（待确认） | 用户称 F405；需芯片丝印，例：`STM32F405RGT6`（1 MB Flash / 192 KB RAM：128 KB SRAM + 64 KB CCM） | — |
| 板载晶振 | **HSE = 8 MHz**（用户 2026-12-20 确认，已启用：PLLM=8/N=336/P=2/Q=7 → 168 MHz）；LSE 未确认/未使用 | 用户确认 + `f405-release-selftest-41-clock-2026-12-20.log` |
| 平台支持 | ✅ `platform-stm32f405`（2026-12-20 新增）：与 F407 共享 `src/platform/stm32f4.rs`（F407/F405 模块为薄包装），差异仅 memory.x（FLASH **1024K** / RAM 128K / CCMRAM 64K）与 `FLASH_MPU_BYTES=1 MiB`；`scripts/hw.sh --chip f405`（probe-rs 芯片名 `STM32F405RG`） | 代码 + `docs/evidence/f405-release-selftest-40-2026-12-20.log` |
| 2026-12-20 19:00 | a499db9（+时钟源码） | release | `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 30` | **41/41** 通过（H1/H2/H3）：`clock src=HsePll sysclk=168000000 h=168000000 p1=42000000 p2=84000000 hserdy=true pllrdy=true sws_pll=true latency=5 cr=0x03037f83 pllcfgr=0x07405408 cfgr=0x0000940a acr=0x00000705 fallback_ok=true restored=true calib_avg=168001 nominal=168000 dev_permille=0 ok=true`；`tick_load max=4460 budget=168000 overruns=0` | `docs/evidence/f405-release-selftest-41-clock-2026-12-20.log` |
| 2026-12-22 02:15 | 9c18547（+HAL `SpiDevice` 源码） | release | `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 45 --log docs/evidence/f405-release-selftest-49-spidev-2026-12-22.log` | **49/49** 通过（HAL `SpiDevice` 段）：`[diag] hal_mock spi=true spidev=true i2c=true uart=true gpio=true delay=true dma_irq=true delay_ns=2250000 ok=true`、`[diag] hal_stm32f4 gpio=true serial=true spi=true spidev=true i2c=true delay=true(dt=168024) dma=true nvic=true ok=true`、`[diag] iwdg boot=after_reset cause=IndependentWatchdog csr_flags=0x3e000000 cause_ok=true … ok=true`。实机 spidev：SPI1（/16，5.25 MHz）+ **PA4** 软件片选，`[Write(0x9F), DelayNs(2000), TransferInPlace([0x33,0x44])]` 事务 `Ok`、`transactions=1 cs_asserts=1 cs_deasserts=1`、事务后 PA4 ODR 读回高 | `docs/evidence/f405-release-selftest-49-spidev-2026-12-22.log` |
| 2026-12-21 02:13 | 77ab44d（+HAL 实机断言修正源码） | release | `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 45 --log docs/evidence/f405-release-selftest-49-hal-2026-12-21.log` | **49/49** 通过（HAL 门面实机绑定 + mock）：`[diag] hal_mock spi=true i2c=true uart=true gpio=true delay=true dma_irq=true delay_ns=2250000 ok=true`、`[diag] hal_stm32f4 gpio=true serial=true spi=true i2c=true delay=true(dt=168029) dma=true nvic=true ok=true`、`[diag] iwdg boot=after_reset cause=IndependentWatchdog csr_flags=0x34000000 … ok=true`。调试记录：首跑日志停在 `m7.dma_mem2mem` 后 → 加阶段诊断定位为 NVIC 段"先使能再置挂起"使无 handler 的 IRQ 37 进入 DefaultHandler 自旋；改为禁用态挂起/清除后通过。SPI 段曾把 `Config::mode0(3)`（/8 → 10.5 MHz）当 /16，改 `mode0(4)` 后 `clock_hz=5_250_000`。两处均为自测断言错误，驱动未改 | `docs/evidence/f405-release-selftest-49-hal-2026-12-21.log` |
| 2026-12-20 22:48 | 94d0404（+H10/H11 源码） | release | `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 40 --log docs/evidence/f405-release-selftest-47-iwdg-2026-12-20.log` | **47/47** 通过（H10 IWDG + H11 复位原因）：一次自测两次启动——boot1 打印 `[diag] iwdg boot=first started=true expect_timeout_ms~101 … fed=5 survived_ms=…`（喂狗 5 次每次约 40 ms，存活约 200 ms > 超时约 101 ms；该行在复位后被 RTT 日志覆盖，未保留在归档文件里）→ 停止喂狗 → 芯片被 IWDG 复位；boot2 `[diag] iwdg boot=after_reset cause=IndependentWatchdog csr_flags=0x34000000 cause_ok=true flags_after=0x00000000 flags_cleared=true ok=true`。**实测发现：`RCC_CSR.RMVF` 在 bit24（`0x0100_0000`）而非常见文档的 bit2**（候选位 2/8/16 写入后 `RCC_CSR` 仍为 `0x3E000000`，写 bit24 才清零）；此前一轮因按 bit2 写导致 `flags_after` 非零未通过。`software_reset()` 软复位 `NOT VERIFIED` | `docs/evidence/f405-release-selftest-47-iwdg-2026-12-20.log` |
| 2026-12-20 22:39 | d41508f（+H9 源码） | release | `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 30` | **46/46** 通过（H9 DMA2 MEM2MEM）：`[diag] dma in_sram=true copy_ok=true equal=true ndtr=0 en_off=true dma1_rejected=true cr=0x00025690 par=0x2001b40c m0ar=0x2001b3ec ok=true`；`[diag] uart … sent=4 recv=0 wired=false ok=true`（配置/发送通过；PA9–PA10 已不短接） | `docs/evidence/f405-release-selftest-46-dma-2026-12-20.log` |
| 2026-12-20 22:33 | d41508f（+H8 源码） | release | `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 30` | **45/45** 通过（H8 I2C1，无器件）：`[diag] i2c timing_ok=true cr1=0x0401 cr2=0x002a ccr=210 trise=43 scl_high=true sda_high=true probe_3c=NoAck sr1=0x0000 sr2=0x0000 ok=true`；`write/read` 未接器件 `NOT VERIFIED` | `docs/evidence/f405-release-selftest-45-i2c-2026-12-20.log` |
| 2026-12-20 22:22 | d41508f（+H7 源码） | release | `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 30` | **44/44** 通过（H7 SPI 配置/发送通路）：`[diag] spi cr1=0x035c br=3 clock_hz=5250000 (pclk2/16=5250000) sent=4 idle_ok=true no_errors=true sr=0x0002 wired=false ok=true`；**自收未验证**（PA7–PA6 未短接） | `docs/evidence/f405-release-selftest-44-spi-2026-12-20.log` |
| 2026-12-20 22:19 | d41508f | release | 同上（首次，含 `m7.spi_loopback` 强判） | 43/44：`sent=0 got=0x00…`（BIDIMODE/BIDIOE 下接收端不装载 RDR）→ 断言按"是否接线"拆分 | `docs/evidence/f405-release-selftest-44-spi-2026-12-20.log`（同文件后半段） |
| 2026-12-20 19:32 | 2f7f67a（+H6 源码） | release | `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 30` | **43/43** 通过（H6 UART1 环回，PA9–PA10 短接）：`[diag] uart baud=115200 brr=729(expect 729) eff=115226 err_permille=0 cr1=0x200c sent=4 recv=4 got=0x55,0xaa,0x5a,0xa5 tc_ok=true no_errors=true sr=0x00c0 ok=true` | `docs/evidence/f405-release-selftest-43-uart-2026-12-20.log` |
| 2026-12-20 19:09 | d5ef104（+H4/H5 源码） | release | `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 30` | **42/42** 通过；`[diag] gpio_nvic spi1_af5=true i2c1_af4_od=true usart1_af7=true bad_af_rejected=true nvic_pending_set=true pending_clr=true enable=true disable=true prio_rb=0x80 prio_restored=true ok=true`；`[diag] clock … calib_avg=167542 nominal=168000 dev_permille=-2 ok=true` | `docs/evidence/f405-release-selftest-42-gpio-nvic-2026-12-20.log` |
| 2026-12-20 19:1x | d5ef104 | release | `./scripts/hw.sh --chip f405 --realtime --speed 1000 --timeout 20`（KI-036 修复后复测） | tick_interval avg 167973 cy（-27）、spread 37 cy（220 ns）；drift +1009 / +2347 / +1008 ppm；ipc_wake avg 2261 cy（13.46 µs）/ max 3057（18.2 µs）；yield 往返 avg 1852 cy；单次切换估计 avg 926 cy（5.51 µs）/ max 1333（7.93 µs） | `docs/evidence/f405-realtime-168mhz-after-tickless-fix-2026-12-20.log` |
| 2026-12-20 19:01 | a499db9 | release | `./scripts/hw.sh --chip f405 --realtime --speed 1000 --timeout 20` | 168 MHz 实测（KI-036 修复前）：tick_interval n=200 min 167938 / avg 167973 / max 167975 cy，spread 37 cy（220 ns）；drift dt=1000 拍 +1015 / +2945 / +1015 ppm；ipc_wake avg 2270 cy（13.5 µs）；yield_round_trip avg 1888 cy（11.2 µs）；单次切换估计 avg 944 cy（5.6 µs） | `docs/evidence/f405-realtime-168mhz-2026-12-20.log` |
| debug / 负向 / `--app` | `NOT VERIFIED`（F405 上未跑） | — |

## 3.7 M2 HAL & Platform 增强取证（2026-12-22）

| 日期 | commit | 板/构建 | 命令 | 结果摘要 | 日志 |
| --- | --- | --- | --- | --- | --- |
| 2026-12-22 18:23 | `2a31b6c` | F405 release | `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 120 --log …` | **瞬态基础设施失败（保留原始记录，KI-037）**：RTT 输出到既有 `m7.iwdg_reset_and_cause`（停止喂狗等 IWDG 硬件复位）后，`probe-rs attach` 报 `Firmware exited unexpectedly: Exception`（`Frame 1: Reset @ 0x0`），无 `[失败]`/panic 行；`hw.sh` exit 1 | `docs/evidence/f405-release-selftest-57-m2-2026-12-22-transient-attach-exception.log` |
| 2026-12-22 18:30 | `2a31b6c` | F405 release | 同上（重跑） | **57/57 通过**；M2 八项 `[通过]`（IRQ/EXTI(SWIER)、TIM2、UART 中断环 HDSEL、SPI 配置与帧握手、I2C NACK/recover、DMA 流管理、任务终止回收、共享总线并发）；该版诊断含占位字段 `ds_ok=true`（已在 `d6e98bb` 删除） | `docs/evidence/f405-release-selftest-57-m2-2026-12-22.log` |
| 2026-12-22 18:46 | `d6e98bb` | F407 release（板子由 F405 换回 F407 后） | `./scripts/hw.sh --chip f407 --selftest --speed 1000 --timeout 120 --log …` | **55/55 通过**；同一 M2 断言集合（F407 比 F405 少 2 项既有断言）；`ds_effective=false`、`m2_spi_dma_fact res=Err(Bus) (data-plane NOT VERIFIED)`、`m2_dma_dataplane (… NOT VERIFIED, diagnostic only, not asserted) exchange=Err(Timeout)` | `docs/evidence/f407-release-selftest-m2-h743fix-2026-12-22.log` |
| 2026-12-22 18:49 | `d6e98bb` | F407 release | `./scripts/hw.sh --chip f407 --app --speed 1000 --log …` | `ran`（仅启动横幅，应用层无打印） | `docs/evidence/f407-app-m2-h743fix-2026-12-22.log` |

M2 实机结论分级（细则见 `docs/architecture/m2-08-verification-system.md` §2/§4）：

- **L2 实机内部自收/握手级（可宣称）**：IRQ 注册表 + EXTI 软件触发（SWIER）、TIM2 单次/周期、UART 中断环（`CR3.HDSEL` 内部半双工自收）、SPI 配置与帧握手、I2C 地址相位 NACK/`recover`/`close`、DMA 流管理与 MEM2MEM、任务终止回收、`close()` 语义、共享总线互斥。
- **NOT VERIFIED（不得宣称，等外部硬件）**：SPI 数据面（`BIDIMODE/BIDIOE` 内部不回送 → `Err(Timeout)`；`CR2.DS` 写后读回 0）、SPI1 DMA 数据面（`Err(Bus)`，TX `TEIF`）、USART1 DMA 数据面（TX `TCIF` 不置，仅 `HTIF`、`NDTR=0` → `Err(Timeout)`；RX 观测跨次不稳定）、I2C 数据相位（ACK 之后、repeated START 成功后）、EXTI 真实引脚边沿。
- **未覆盖**：H743 仅 `cargo check`（`install_in_isr` 补装无实机证据）；F405 在 `d6e98bb` 上未重跑（板子已换下，两次 `probe-rs download` 超时，无 RTT 日志）。

## 3.8 IWDG 正负向测试体系重构取证（2026-12-23，M3 后续质量改进）

| 日期 | commit | 板/构建 | 命令 | 结果摘要 | 日志 |
| --- | --- | --- | --- | --- | --- |
| 2026-12-23 13:59 / 14:00 / 14:01 | `87e0f20` | F405 release | `./scripts/hw.sh --chip f405 --selftest --speed 200 --timeout 40 --log …`（**同一固件连续三轮**） | **三轮全部 64/64 通过**（`PASS_1 && PASS_2 && PASS_3`）；每轮单次启动、**无复位**；正向断言 `m7.iwdg_feed started=true expect_timeout_ms~101 feeds=5 survived_ms=200 unexpected_reset=false reset_flags=0x00000000 no_new_reset=true marker_ok=true rlr_rb=100 pr_rb=3 ok=true` | `docs/evidence/f405-selftest-round{1,2,3}.log` |
| 2026-12-23 13:55 | `87e0f20` | F405 release | `./scripts/hw.sh --chip f405 --iwdg-neg --speed 200 --timeout 20 --log …`（**独立破坏性负向测试**，不进常规 selftest） | **PASS**：Phase 1 `IWDG_NEG_PHASE1_WRITE`/`PHASE1_ARMED`（写标记 + 启动 IWDG + 停止喂狗）→ 真实 IWDG 硬件复位（会话在复位瞬间丢失；KI-037 签名）→ `hw.sh` 重连 → Phase 2 `reset_flags=0x24000000 cause=IndependentWatchdog iwdg_flag=true marker_ok=true cleared=true flags_cleared=true` → `IWDG_NEG_RESULT: PASS` | `docs/evidence/f405-iwdg-neg-2026-12-23.log` |

说明：

- 三轮连续 selftest 是任务书 §16 的**明确要求**（"必须连续执行三次、同一固件、各自独立日志"），
  与 §4 的"一次测试记录一次、不做重复连跑（用户约定）"的例外：本次由用户书面要求三轮。
- 负向测试的复位是**硬件 IWDG 超时复位**：代码里没有 `software_reset()`、没有 panic/fail_fast/异常路径；
  Phase 2 的判据是 **标记有效 ∧ `RCC_CSR.IWDGRSTF` 置位**；标记在但无 IWDG 标志 → FAIL。
  复位标志 `0x24000000` = `IWDGRSTF(bit29) | PINRSTF(bit26)`（PIN 来自烧录前的 `probe-rs reset`，
  标志是累积的；`reset_cause()` 按 IWDG 优先级最高给出 `IndependentWatchdog`）。
- 调试中间记录保留：`docs/evidence/iwdg-neg-dev-before-phase1-window-2026-12-23.log`（首次负向运行
  attach 晚于复位，只抓到 Phase 2）、`docs/evidence/f405-selftest-round{1,2,3}-pre-phase1window.log`
  （`87e0f20` 之前那三轮，固件仅负向 Phase 1 的打印时机不同）。
- KI-037 的历史证据与状态**未改**（见 `docs/known-issues.md`）：重构后常规 selftest 不再触发 IWDG 复位，
  原先的触发场景移到独立负向测试；负向测试在复位瞬间同样会丢调试器会话，由 `hw.sh` 重连与
  "只认 `IWDG_NEG_RESULT`" 的判定处理。

## 3.9 M3-4-C Driver 基础设施取证（2026-12-23，`0c570a6`）

| 日期 | commit | 构建 | 命令 | 结果 | 日志 |
| --- | --- | --- | --- | --- | --- |
| 2026-12-23 16:02 | `0c570a6` | release | `./scripts/hw.sh --chip f405 --selftest --speed 200 --timeout 60` | **73/73** 通过（轮 1/3）；新增 9 条断言：`m34_lock_timeout … timeouts=1 contention=1 released=true reacquired=true ok=true`、`m34_shared_slot … child_saw=true ok=true`、`m34_device_health … ok=true`、`m34_spi_cs_orphan … orphan1=true hist1=true ok=true`、`m34_spi_lock_timeout … timed_out=true no_cs_effect=true counted=true ok=true`、`m34_i2c_recover rec1=true state1=true fail1=true fail2=true rec2=true state2=true lock_free=true tx_ok=true ok=true`、`m34_board_devices devices=0 empty=true shape_ok=true ok=true`、`m34_i2c_recover_hw rec1=true rec2=true busy_clear=true ccr_ok=true lock_free=true ok=true`（真实 I2C1）、`m34_spi_cs_orphan_hw spi2=ok cs_orphan_recovered=true ok=true`（真实 SPI2 + PB1）；`m7.iwdg_feed … ok=true` | `docs/evidence/f405-selftest-c-round1.log` |
| 2026-12-23 16:05 | `0c570a6` | release | 同上（轮 2/3） | **73/73** 通过 | `docs/evidence/f405-selftest-c-round2.log` |
| 2026-12-23 16:07 | `0c570a6` | release | 同上（轮 3/3） | **73/73** 通过（三轮连续全部通过） | `docs/evidence/f405-selftest-c-round3.log` |
| 2026-12-23 16:09 | `0c570a6` | release | `./scripts/hw.sh --chip f405 --iwdg-neg --speed 200 --timeout 20` | `IWDG_NEG_RESULT: PASS`（`reset_flags=0x24000000 cause=IndependentWatchdog iwdg_flag=true marker_ok=true cleared=true flags_cleared=true`） | `docs/evidence/f405-iwdg-neg-c-2026-12-23.log` |

- 计数变化：F405 selftest 64 → **73**（+9 条 `m34.*`）；QEMU ARM 45 → **51**（+6；`m34.board_devices` 只在真实 Board 下编译）；RISC-V 35 不变（自测不启用 `hal`）。
- 仍然 `NOT VERIFIED`（不变）：I2C 数据相位、SPI 数据面、外设方向 DMA 数据面、`SharedI2c` 多设备实机并发；SPI 总线级恢复 `NOT IMPLEMENTED`。

## 3.10 M3-4-D DPS310 首个真实传感器驱动取证（2026-12-23，`eaef34a`）

硬件事实（用户确认，非本次探测）：DPS310XTSA1 接 **I2C1**，**SCL=PB8 / SDA=PB7**，SDO 经 10 kΩ 下拉到 GND
→ 7 位地址 **0x76**；无 DRDY/IRQ 连线。

| 日期 | commit | 构建 | 命令 | 结果 | 日志 |
| --- | --- | --- | --- | --- | --- |
| 2026-12-23 20:08 | `eaef34a` | release | `./scripts/hw.sh --chip f405 --selftest --speed 200 --timeout 60` | **89/89** 通过（轮 1/3）；`m34d_dps310_hw prod_id=0x00 rev_id=0x01 c0=199 c1=-255 c00=78232 c10=-49510 tmp_mc=[8798,8886] prs_pa=[102317,102317] samples=8 stalls=0 fuse32=0x02 id_ok/init_ok/coef_ok/spread_ok/recover_ok 全 true`；`m34d.reset`、`m34d.mode_rejected` 等 15 条 `m34d.*` 断言通过；`m34_board_devices devices=1 one_ok=true` | `docs/evidence/f405-selftest-d3-round1.log` |
| 2026-12-23 20:09 | `eaef34a` | release | 同上（轮 2/3） | **89/89** 通过；`tmp_mc=[8242,8364] prs_pa=[102321,102323] stalls=0` | `docs/evidence/f405-selftest-d3-round2.log` |
| 2026-12-23 20:10 | `eaef34a` | release | 同上（轮 3/3） | **89/89** 通过（三轮连续全过）；`tmp_mc=[7727,7870] prs_pa=[102322,102323] stalls=0` | `docs/evidence/f405-selftest-d3-round3.log` |
| 2026-12-23 20:11 | `eaef34a` | release | `./scripts/hw.sh --chip f405 --iwdg-neg --speed 200 --timeout 20` | `IWDG_NEG_RESULT: PASS` | `docs/evidence/f405-iwdg-neg-d-2026-12-23.log` |
| 2026-12-23 20:11 | `eaef34a` | release | `./scripts/hw.sh --chip f405 --app --speed 200 --timeout 8` | `ran`：RTT 有 **39 笔** `[baro]` 样本，`身份 PROD_ID=0x00 REV_ID=0x01 (0x0D=0x10)`、真实校准系数、`T≈8.95..9.14 C`、`P=102323 Pa`，无错误/恢复行 | `docs/evidence/f405-app-dps310-2026-12-23.log` |

- 计数变化：F405 selftest 73 → **89**（+16：13 条 mock/算法 + `m34d.reset` + `m34d.mode_rejected` + 实机 `m34d.dps310_hw`）；QEMU ARM 51 → **66**（+15，实机断言不在 QEMU 编译）；RISC-V 35 不变（自测不启用 `hal`）。
- **期间发生过真实偶发失败（如实保留）**：`7cc6f5b` 三轮里第 2 轮 **86/87**、`8fe0500` 三轮里第 2 轮 **87/88**，现象为 `m34d.dps310_hw` 等 `TMP_RDY` 超时，现场读回 `MEAS_CFG=0xC0`（控制位 0 = 目标模式未生效）。修复（`eaef34a`）：`MEAS_CFG` 两次写间隔 1 ms + 回读控制位校验（不一致重试一次 → `Error::ModeRejected`）+ 官方处置 `Dps310::reset()`（0x0C=0x09 → 15 ms → init）+ 实机断言记录 `stalls`/`stall_meas`。完整记录见 `docs/evidence/f405-selftest-d-round2-anomaly-2026-12-23.md`（其中也记录了**轮 2 原始日志被同名覆盖**的取证失误：只保留转录的终端诊断行，未伪造日志）。
- 器件读数按官方判据属于合理范围：产品字段 0x00（DPS310）、`0x32` bit1=1（该芯片已带温度修正，无需写未公开修正序列）、温度 7.7–10.3 °C、气压约 102 300 Pa（≈1023 hPa）、8 次采样温度极差 ≤ 0.15 °C、压力极差 ≤ 3 Pa。
- **应用示例清理（2026-12-24，`0a5b827`）**：删除 `my_led` 示例后 **F405 实机未复测**（`probe-rs list` → 无探针 → NOT VERIFIED）；本轮只有 QEMU ARM `66/66`、QEMU RISC-V `35/35` 与 QEMU `--app` 横幅后 idle 的证据（`docs/evidence/qemu-arm-selftest-my-led-removed-2026-12-24.log` 等）。
- **仍然 `NOT VERIFIED`**：实机侧的 I2C 故障注入（无真实 NACK/超时器件可安全制造 → 由 mock 断言 `m34d.bus_error`/`m34d.not_ready`/`m34d.timeout` 覆盖）；DRDY/中断、FIFO、SPI 模式、其他 DPS3xx 器件；`apply_temperature_correction()` 未在本机触发（无需）。

## 3.11 ARCH-PORT-001 S1 待实机项（2026-12-25，`416e79f`；**本轮无实机证据**）

> 本轮 `probe-rs list` → `No debug probes were found`：**下面全部是待验证项，不是结果**。本轮实际做到的只有编译级与 QEMU 仿真级验证（见 `STATUS.md` §3/§4 与 `docs/architecture/port-001-s1-report.md`）。

| 平台 | 待验证项 | 期望 | 命令 | 依据 |
| --- | --- | --- | --- | --- |
| F405 | release 自测（时钟事实源改为 Board `CLOCK` 后） | **90/90**（= `89/89` + `m1.clock_spec_validation`） | `./scripts/hw.sh --chip f405 --selftest` | 历史 `89/89` @ `eaef34a`（`docs/evidence/f405-selftest-d3-round3.log`） |
| F407 | release 自测 | **56/56**（= `55/55` + 1） | `./scripts/hw.sh --chip f407 --selftest` | 历史 `55/55` @ `d6e98bb`（`docs/evidence/f407-release-selftest-m2-h743fix-2026-12-22.log`） |
| F405 | 时钟树实测（PLL 锁定、`sysclk=168 MHz`、节拍 1 kHz 与 DWT 校准一致） | 与改造前一致 | selftest 的 `m7.clock_tree_hse_pll` / H3 项 | `docs/evidence/f405-realtime-168mhz-2026-12-20.log` |
| F405 | IWDG 独立负向 | `IWDG_NEG_RESULT: PASS` | `./scripts/hw.sh --chip f405 --iwdg-neg` | `docs/evidence/f405-iwdg-neg-d-2026-12-23.log` |
| H743 | 编译通过即止（平台仍为桩实现，无 HAL 适配器/Board） | — | `cargo check --no-default-features --features platform-stm32h743,hal,selftest` | `STATUS.md` §6 |

取证约定：`hw.sh` 未指定 `--log` 时本轮起会自动把日志落到 `docs/evidence/<chip>-<profile>-<mode>-<ts>.log` 并记录真实路径；`scripts/status.sh` 会拒绝 `log="(临时日志，未保存)"` 的 `results.jsonl` 记录（P-21）。

## 4. 实机边界（不得越过）

- **F407 的 T40（非特权应用）**只证明**数据区**（SRAM，MPU 区域 5）受控；该任务栈在 CCM，CCM 不受 MPU 检查 → 栈隔离由 QEMU/H743 证明。
- **debug 构建不代表实时性能**：K13 前 debug 每拍开销 > 1 ms 周期导致线程饿死（KI-031）；`opt-level=1` 后两块实机 debug 自测均能跑完并全过（K13 时点 F407 `max=5128`、H743 `max=10714`，均低于各自一拍预算；当前计数见 `STATUS.md`）→ KI-031 🟩 FIXED。H743 的 drift +0.7% 来自 HSI RC 未校准（±1%），不是调度抖动（spread 33 cy）。
- H743 时间数据来自空载 `--realtime` 单次运行（2026-12-20 17:09，当时为 HSI 64 MHz）；2026-12-25 已切到 HSE 8 MHz → PLL1 → 64 MHz（频率仍 64 MHz），**切换后的实时性 `--realtime` 未重测（NOT VERIFIED）**。
- **HSI ±1%** 相对绝对时间未校准；M9 切 8 MHz HSE → PLL 168 MHz 后才有可校准基准（未做）。
- 单次运行中 `probe-rs read` 结果不可靠（halt 后读才准）；`download` 偶报 `Target device did not respond` → 先 `reset` 重试一次。
- **SWD `WAIT` 恢复手册**：见 `docs/stm32f407-port-log.md` §8（不要 `pkill probe-rs attach`；用 `./scripts/hw.sh --neg`/`--selftest` 正规收尾）。
- 一次测试记录一次即可，不做重复连跑（用户约定）。

## 5. 待补的实机证据（配合路线图）

1. ~~H743：K13 后 release/debug 各一次 + `--neg usage-fault` + `realtime`~~ → ✅ 2026-12-20 17:08–17:09 完成（见 §3）。~~H743 `--app` 与 H743 的 HSE/PLL 时钟~~ → ✅ 2026-12-25 时钟（68/68）、2026-12-26 `--app` 已跑到 `[baro] BMP388 … 采样成功`（见 §3 的 `h743-release-app-20261226-072313.log`）。
2. ~~F407/F405：168 MHz 下的 `realtime` 测数~~ → ✅ F405 2026-12-20 19:00–19:01 完成（H1/H2/H3）；F407 待接回后复测（代码同一份）。
3. ~~F407：SPI / I2C / UART 各一次~~ → 🟨 M2（2026-12-22）已在 F407 上实机跑到 L2（配置/握手、NACK/恢复、HDSEL 内部自收）；**真实器件数据相位仍需外部硬件**（见 §3.7 与 `docs/architecture/m2-08-verification-system.md`）。
4. F407/H743：外部中断延迟、最长关中断、最长临界区、高负载最坏切换（M12）。
