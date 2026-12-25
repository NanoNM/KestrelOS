# STM32F4 / STM32H743 Platform 差异分析（ARCH-PORT-001）

> 日期：2026-12-25 ｜ 审查基线：`23e688e`（只读）｜ 证据等级：**源码审查 + 本次离线编译**
> 说明：**H7 的寄存器地址/位域在仓库里没有实现**，本文不给出未在仓库中出现的 H7 地址（避免
> "未经验证的地址当事实"）；需要时按 RM0433 核对并在 Phase 2 落地时记录到实验日志。

## 1. 两层代码的体量对比

| 项 | STM32F4 family | STM32H743 |
| --- | --- | --- |
| 核心文件 | `src/platform/stm32f4.rs`（119 行：`init`/`resolve`/`FLASH_MPU_*`/`TARGET_TICK_HZ`/`CONSOLE`/`cycles`/`core_clock_hz`/`reload_value`/`ARCH_DESCRIPTION`/`host_nanoseconds`） | `src/platform/stm32h743.rs`（157 行：同形子集） |
| 外设模块 | 10 个：`clock` 367、`rcc` 163、`pinmux` 126、`uart` 466、`i2c` 571、`spi` 490、`dma` 485、`timer` 289、`exti` 207、`iwdg` 247（共 3 411 行） | **无**（只有 `init`/`resolve`；其余外设在仓库中不存在） |
| HAL 适配器 | `src/hal/stm32f4.rs`（2 396 行，14 个句柄类型） | **无**（`src/hal/mod.rs:85-89` 只对 f405/f407 编译 `hal::stm32f4`） |
| Board | `boards/kestrel_f405`（606 行，5 文件） | **无**（`scripts/hw.sh:102-105` 明确拒绝 H743 `--app`） |
| 两平台共享 | `src/platform/mod.rs`（`Pin`/`Port`/`PinMap`/`resolve` 门面/`CONSOLE` 抽象/`cycles`）、`src/platform/gpio.rs`（299 行，按 `PinMap` 地址操作的通用 GPIO 原语）、`src/arch/armv7m/*`（启动/中断分发/MPU/FPU/上下文） | 同左 |

## 2. 逐项差异（按任务书 §3.1 的检查项）

| 项 | STM32F4（源码依据） | STM32H743（源码依据） | 判定 |
| --- | --- | --- | --- |
| 启动流程 | `stm32f4.rs:146-178`：`Peripherals::take` → 装 `install`/`install_in_isr` → `clock::init()`（HSE/PLL，失败回退 HSI）→ `set_ticks_per_second(1000)` → `enable_fpu` → `mpu::init` → `init_interrupt_priorities` → `enable_cycle_counter` → `init_tick_timer(reload)`（用运行期 `sysclk_hz` 算） | `stm32h743.rs:122-149`：同形，但**无 `clock::init()`**（固定 HSI 64 MHz），`reload_value()` 用编译期常量（`64_000_000/1000-1`） | 流程模式相同、时钟不同；**启动顺序已是共享契约**（钩子→频率→SysTick），可写进模板 |
| 时钟源/主频 | `clock.rs:25-40`：`HSI_HZ=16_000_000`、`HSE_HZ=8_000_000`、`PLL_M=8/PLL_N=336/PLL_P=2/PLL_Q=7`、`SYSCLK_PLL_HZ=168_000_000`、`HCLK=168M`、`PCLK1=42M`、`PCLK2=84M`、`FLASH_LATENCY_168MHZ=5`；`init()`/`init_with_timeout`（`clock.rs:234-316`）带 `ClockError`（`HseTimeout`/`PllTimeout`/…）并回退 HSI；`ClockInfo`/`ClockSource`/`sysclk_hz()`/`timer_clocks()` | `stm32h743.rs:35`：`CORE_CLOCK_HZ = 64_000_000`（HSI）；**不切 PLL、不配 Cache、无外部晶振路径**（`stm32h743.rs:8-10` 文档如实说明） | **必须独立实现**（寄存器完全不同）；可共享"有界等待 + 失败回退 + `ClockInfo` 形状"的设计模式 |
| RCC 门控/复位 | `rcc.rs:49-84` `Peripheral` 枚举 17 项（`Gpio(0..8)`、`Spi1..3`、`I2c1..3`、`Usart1..3`、`Dma1/2`、`Tim2..5`、`SysCfg`）；`enable/disable/is_enabled/reset`（`rcc.rs:112-150`）按 `(ENR, RSTR, mask)` 定位 | 无（H743 没有外设时钟门控实现） | **必须独立实现**（H7 的 RCC 寄存器布局与 F4 不同：GPIO 门控在 AHB4、外设门控分布在 AHB1/2/3/4 与 APB1/2/3/4） |
| GPIO 地址映射 | `stm32f4.rs:97-132`：`GPIO_BASE=0x4002_0000`、`GPIO_STRIDE=0x400`、`RCC_AHB1ENR=0x4002_3830`、`PORT_COUNT=9`（A..I） | `stm32h743.rs:73-108`：`GPIO_BASE=0x5802_0000`、`GPIO_STRIDE=0x400`、`RCC_AHB4ENR=0x5802_44E0`、`PORT_COUNT=11`（A..K） | 映射表必须各自写（P-20：结构可表驱动）；**寄存器偏移（MODER/OTYPER/PUPDR/IDR/ODR/BSRR）两平台一致**（`PinMap` 同形） |
| 通用 GPIO 原语 | `src/platform/gpio.rs`（299 行）：`init_output`/`init_input(Pull)`/`init_alt(pin, af, …)`/`init_output_open_drain`/`set_speed`/`deinit`/`read`/`write`/`toggle`/`read_output`，全部通过 `resolve(pin) -> Option<PinMap>` 取地址 | **同一份 `gpio.rs`**（`resolve` 由 `current` 提供） | **可复用**（已验证：不引用任何 F4 专有符号） |
| 引脚复用合法性/AF | `pinmux.rs`（126 行）：`Usart`/`Spi`/`I2c` 枚举 + `usart_pins`/`spi_pins`/`i2c_pins` 表（仅收录本仓库实际使用的 AF 组合）+ `af_for_usart/spi/i2c`（AF7/AF5/AF4 常量） | 无（H743 没有 pinmux 模块） | **必须各自实现**（AF 表是芯片数据手册事实，不能互相复用）；可复用"表 + 拒绝未收录组合"的**模式** |
| UART | `uart.rs`（466 行）：`Instance`（USART1..3）、`compute_brr`、`init`/`init_cfg`（8/9 位、校验、停止位）、`irq_rx_event`/`irq_tx_ready`/`irq_write_tx`/`irq_set_enables`、半双工 `set_half_duplex`、`set_dma`、`try_read_byte`/`read_byte_timeout`/`write`、`deinit`/`force_deinit` | 无 | **必须独立实现**（H7 USART 寄存器/时钟域/FIFO 与 F4 不同；H7 还有 FIFO 模式） |
| I2C | `i2c.rs`（571 行）：`Instance`（I2C1..3）、`timing(pclk1, speed_hz)`（F4 的 CCR/TRISE 公式）、`init`、`write`/`read`/`write_read`（repeated START）/`probe`/`recover`（SWRST）/`deinit` | 无 | **必须独立实现**（H7 的 I2C 用 TIMINGR 寄存器，分频/滤波模型不同；F4 的 `CCR/TRISE` 公式不适用） |
| SPI | `spi.rs`（490 行）：`Instance`（SPI1..3）、`Config{div_log2,cpol,cpha,loopback,bit_order,data_bits}`、`prescaler`、`init`、`transfer_word`/`transfer_byte`、`set_dma`、`deinit` | 无 | **必须独立实现**（H7 的 SPI 有 FIFO/16 位/多种时钟源；F4 的 `div_log2` 预设分频不适用） |
| DMA | `dma.rs`（485 行）：`DMA1_BASE=0x4002_6000`/`DMA2_BASE=0x4002_6400`、`Controller`/`Dir`/`Width`/`Priority`、`Stream::configure_ex`（流+通道+方向+宽度+循环）、`abort`/`abort_checked`/`wait_done`/`flags`/`mem_copy_words`、`in_ccm` | 无（H7 是 DMAMUX + 请求线模型，与 F4 的"流 + 通道选择"不同） | **必须独立实现**；`hal` 的 `MemCopy` trait 可复用于上层 |
| Timer | `timer.rs`（289 行）：`TICK_HZ=1_000_000`、`Instance`（TIM2..5，含 IRQ 号）、`Instance::max_period`、`init`（按 APB 定时器时钟算 PSC）、`configure`/`start`/`stop`/`enable_update_irq`/`clear_update`/`deinit` | 无 | **必须独立实现**（H7 定时器实例/时钟树/预分频位宽不同） |
| EXTI | `exti.rs`（207 行）：`Edge`、`irq_for_line`（线 0..4→IRQ 6..10、5..9→23、10..15→40）、`Exti::init(port, line, edge)`（写 SYSCFG 的 `EXTICR` 端口选择）、`enable/disable/clear_pending/is_pending/software_trigger`、`Drop` 屏蔽 | 无（H7 的 SYSCFG/EXTI 布局不同） | **必须独立实现**；`hal/irq.rs` 的 `Claim`/`Controller` 与 `arch/armv7m::irq` 分发器可复用 |
| IWDG | `iwdg.rs`（247 行）：`IWDG_BASE=0x4000_3000`（`KR/PR/RLR/SR`）、`LSI_HZ=32_000`、`Prescaler`、`timeout_ms`、`start/reload/status`、`reset_flags`/`reset_cause`/`clear_reset_flags`（`RCC_CSR` 的 `RMVF` 等，实测纠正记录在文档） | 无 | **必须独立实现**（H7 的 IWDG 基址、复位标志寄存器与 F4 不同） |
| 中断管理 | **共享** `src/arch/armv7m/irq.rs`（`__INTERRUPTS` 240 槽 → `kestrel_irq_dispatch` + `HANDLERS` 注册表）；平台只装 `install_in_isr(armv7m::irq::in_isr)`；`init_interrupt_priorities` 在 `arch` | 同左（`stm32h743.rs:133` 已装 `in_isr`，这是 M2 修过的真实缺陷：漏装会让 `in_isr()` 恒 false） | **完全复用**（同 ISA）；新 MCU 只要"装钩子 + 调 `init_interrupt_priorities`" |
| CPU 周期计数 | `cycles()` → `armv7m::cpu::cycles()`（DWT `CYCCNT`，由 `init` 启动） | 同左 | **复用** |
| 控制台 | `CONSOLE = Rtt`；`src/console.rs` 另外用 `cfg(platform-stm32f405/407/h743)` 选择 RTT 后端（P-18） | 同左 | 需统一（S1） |
| Flash/RAM 布局 | `build.rs:20-33` → `link/stm32f405/memory.x`（Flash 1024K/128K SRAM+64K CCM）与 `link/stm32f407/memory.x`（512K）；`FLASH_MPU_BYTES` 常量（`stm32f4.rs:60-63`） | `link/stm32h743/memory.x`（Flash 1024K/AXI SRAM 512K）；`FLASH_MPU_BYTES = 4 MiB`（`stm32h743.rs:46`） | 各自 memory.x；`build.rs` 加一行 |
| 节拍 | `TARGET_TICK_HZ = 1_000`（`stm32f4.rs:66`），reload 按运行期 SYSCLK 计算 | `TARGET_TICK_HZ = 1_000`（`stm32h743.rs:49`），reload 用常量 | 各自常量（P-01：应与 Board 声明统一） |

## 3. 哪些可以统一、哪些不能（结论）

**可以统一（共享同一份实现）**
- `src/platform/mod.rs` 的 `Pin`/`Port`/`PinMap`、`resolve` 门面、`ConsoleBackend` 抽象；
- `src/platform/gpio.rs` 全部 GPIO 原语（依赖 `PinMap` 地址，与 MCU 无关）；
- `src/arch/armv7m/*` 全部（启动、中断分发、MPU、FPU、上下文切换、SysTick 初始化）；
- `src/kernel/*` 全部；`src/runtime.rs`；
- `src/hal/*`（trait、锁、所有权、回收、mock）——**不含** `hal/stm32f4.rs` 适配器；
- `src/platform/config.rs` 中 MCU 无关的 `UartConfig`/`I2cConfig`/`TimerConfig`；
- E2E 测试框架（`selftest.rs` 的通用断言）与 mock（`hal/mock.rs`）。

**不能强行统一（必须独立实现，且不得为了"看起来一致"而抽象）**
- 时钟树（HSE/PLL/等待标志/超时/回退）；
- RCC 门控/复位位域；
- UART / I2C / SPI 寄存器与状态机（H7 的 I2C 是 `TIMINGR`、SPI 有 FIFO、USART 有 FIFO；
  F4 的 `CCR/TRISE`、`div_log2`、`BRR` 公式不适用于 H7）；
- DMA（F4 流+通道 ↔ H7 DMAMUX 请求线）；
- Timer 实例集合与时钟源；
- EXTI/SYSCFG 布局；
- IWDG 基址/寄存器/复位标志；
- `resolve` 常量表与 `pinmux` AF 表（数据手册事实）。

## 4. H743 若要达到 F4 同等能力，需要补的清单（Phase 2 候选，**本阶段不实施**）

1. `src/platform/stm32h7/`（或 `stm32h743.rs` 拆模块）：`clock`（HSI/HSE/PLL + Cache 可选）、`rcc`
   （AHB4/APB 门控）、`uart`、`i2c`（TIMINGR）、`spi`、`dma`（DMAMUX）、`timer`、`exti`、`iwdg`；
2. `src/hal/stm32h7.rs`（或把 `hal::stm32f4` 改名为 `hal::stm32` 并按 family 分模块）：实现
   `GpioOutput/GpioInput/Spi/I2c/Serial/DwtDelay/DmaMem2Mem/IrqLine/ExtiInput/HardwareTimer/Stm32f4Clock`
   同形句柄（**所有句柄都实现 `embedded_hal` trait 与 `HalError`**，这样 DPS310 驱动零改动）；
3. `boards/kestrel_h743`（Board 5 文件，照 §5 的集中配置设计可缩到 1–2 文件）；
4. Feature 接线（`Cargo.toml`、`lib.rs`、`platform/mod.rs` 互斥矩阵、`console.rs`、`hal/mod.rs`、
   `build.rs`、`scripts/hw.sh`）——这些正是 P-02/P-18 建议先收敛（S2）的原因；
5. `src/selftest.rs` 增加 H743 的平台断言门（或按 S2 把平台断言移到独立模块）。

## 5. 风险

- H7 的 I2C/SPI/USART/DMA 与 F4 差异大，**不能**沿用 `hal/stm32f4.rs` 的寄存器代码块（只能复用
  其"所有权/回收/错误映射"骨架）；若直接复制会带来两套不一致的语义（P-13）。
- H7 有 Cache/DMA 一致性、AXI SRAM 与 DTCM 的 DMA 可达性问题（`stm32h743.rs:20-22` 提到 DTCM
  不接 DMA）——在 Phase 2 实现前需要先做可行性验证，**本文不声称已解决**。
- 当前无实机：H743 的任何新实现只能到 L0/L1，实机验证要等下载器恢复（见
  `docs/architecture/port-001-hw-verification-checklist.md`）。
