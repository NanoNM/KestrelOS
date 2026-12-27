# Flight Readiness M1 — 代码审查与缺口清单

> 状态：**进行中**（2026-12-28 00:15）。本文件是 M1 任务书 §5.1「代码审查：输出当前实现、缺口和依赖关系」
> 的产出，并随后续实现滚动更新。凡未实机验证的条目一律标 `NOT VERIFIED`。

## 1. 平台与内存布局（M1-1 / M1-5 事实基础）

| 项 | 现状（已核对源码/实机读回） | 依据 |
| --- | --- | --- |
| H743 链接布局 | `FLASH 0x0800_0000 1024K`；`RAM = AXI SRAM 0x2400_0000 512K`；**不使用 DTCM** | `link/stm32h743/memory.x` |
| DTCM/ITCM | CPU 专用，**DMA1/DMA2 不可达**（RM0433 §2.5） | `platform::stm32h743::cache::dma_accessible` |
| D-Cache / I-Cache | **复位默认关闭，本端口未开启**（实机读回 `icache=false dcache=false`） | `[cache] icache=false dcache=false`（2026-12-28 00:14） |
| F407 布局 | FLASH 512K / RAM 128K SRAM / CCM 64K（RTT 缓冲在 CCM） | `link/stm32f407/memory.x` |

## 2. M1-1：H743 DMA 与 Cache 一致性

### 2.1 已有实现（复用）

- `platform::stm32h743::dma`：DMA1/DMA2 流 `Stream`（`start_periph` MemToPeriph、`wait_complete`、
  `disable`、`flags`、`set_request`）、`in_dtcm()`、**DMAMUX1 请求号表**（`Request`）。
- `hal::stm32h743::timer_dma::TimerDmaBinding`（TIM2 更新触发 DMA，写 `TIM2->CCR1`）——
  已在 H743 真机通过（`[dma-real] transfer=true ndtr=0 ccr1=400`）。
- `hal::dma::StreamClaim`：DMA 流独占占用/释放。

### 2.2 本轮新增（2026-12-28）

| 文件 | 内容 |
| --- | --- |
| `src/platform/stm32h743/cache.rs`（新） | `cache_state()`、`enable_icache_dcache()`、`clean_range`/`invalidate_range`/`clean_invalidate_range`（按 32 字节 Cache 行自动对齐扩展）、`dma_sync_for_device`/`dma_sync_after_device`、`dma_accessible()`（DTCM/ITCM 拒绝） |
| `src/hal/stm32h743/dma_buffer.rs`（新） | `DmaBuffer<N>`：32 字节对齐、**内部可变（UnsafeCell）保证落在 .bss/AXI SRAM**、`prepare_for_dma`/`finish_from_dma` 成对钩子 |
| `platform::stm32h743::dma` | 新增 `Stream::start_periph_rx`（PeriphToMem）、补全 DMAMUX1 请求号（SPI2/3、I2C2/3、USART3、TIM1/3/4/5/8）——全部按 ST 官方 `stm32h7xx_hal_dma.h` 核对 |
| `platform::stm32h743::spi` | **新增全双工 DMA 传输** `transfer_dma()`：`CFG1.RXDMAEN/TXDMAEN` → 清 `IFCR` → `CR2.TSIZE` → 启 RX 流 → 启 TX 流 → `CR1.CSTART` → 等 RX `TCIF`/`SR.EOT` → **无条件收尾**（清 CSTART、关流、清 DMA 使能、清 `CR2`/`IFCR`）；超时/错误返回 `Timeout`/`Hardware` |
| `hal::stm32h743::spi` | `Spi::transfer_dma(tx, rx, tx_stream, rx_stream)`：参数校验 + `dma_accessible` 校验 + 错误映射 |
| `src/selftest/m1_tests.rs`（新，feature `m1-selftest`） | `m1.h743_cache_and_region`、`m1.h743_spi3_dma_real`、`m1.h743_spi3_dma_recovery` |

### 2.3 本轮实机结果（H743）

| 日期 | 构建 | 结果 | 证据 |
| --- | --- | --- | --- |
| 2026-12-28 00:51 | `platform-stm32h743,hal,board-xh-h743,selftest,m1-selftest` | **97/97 通过**（含 `m1.h743_cache_and_region`、`m1.h743_spi3_dma_real`、`m1.h743_spi3_dma_recovery`） | `docs/evidence/h743-m1-spi3-dma-97-of-97-20261228-0051.log` |
| 2026-12-28 00:53 | `platform-stm32h743,hal,board-xh-h743,selftest`（默认） | **94/94 通过**（无退化） | `docs/evidence/h743-selftest-default-94-of-94-20261228-0053.log` |
| 2026-12-28 00:57 | QEMU ARM（`arch-armv7m,platform-qemu-mps2-an386,hal,board-qemu-mock,selftest`） | **68/68 通过**（无退化） | `docs/evidence/qemu-arm-selftest-68-of-68-20261228-0057.log` |
| 2026-12-28 00:55 | F407 编译 `platform-stm32f407,hal,board-kestrel-f405,selftest` | 编译通过；**未上板**（F407/405 未接线）→ 实机回归 `NOT VERIFIED` | `docs/evidence/f407-selftest-regression-attempt-20261228-0055-no-board.log` |

M1-1 三条断言的实测读数：

- `m1.h743_cache_and_region`：`icache=false dcache=false line=32B align32=true addr=0x2401dc00 in_axi_sram=true dma_accessible=true dtcm_rejected=true axi_accepted=true clean_kept=true`
- `m1.h743_spi3_dma_real`：轮询 ID `FF FF EF AA 21`、DMA ID `FF FF EF AA 21`（逐字节相同，含前 2 个 dummy 字节）；
  连续 64 次 DMA：`errors=0 mismatches=0 streams_off_after=true`
- `m1.h743_spi3_dma_recovery`：`spi_still_works=true same_as_baseline=true streams_off=true`

### 2.3b 调试中定位的 4 个真实缺陷（均已修，H743 实机验证）

1. **DMA stream 寄存器步长错**（`platform/stm32h743/dma.rs`）：原以为 stream n 在 `+0x10 + 0x20*n`，
   实为 **`+0x10 + 0x18*n`**（`FCR` 在 `+0x14`，`M1AR` 在 `+0x10`）。官方依据：CMSIS
   `stm32h743xx.h` 的 `DMA1_Stream{n}_BASE`。影响：stream 1/2/3 的 `PAR/MAR/NDTR/FCR` 全部错位
   （实机读回 `rx par=0x3430 mar=0x21c0 ndtr=37` 这类脏值）。stream 0 恰好不受影响 → 之前
   TIM2 DMA 测试能过，掩盖了这个 bug。
2. **`LISR/HISR` 标志位移错**（同文件 `flag_shift`）：H7 每组 4 个 stream 里 stream 2/3 的字段
   跳过 4 个保留位（`TCIF2=21`、`TCIF3=27`、`TCIF6=21`、`TCIF7=27`）。影响：stream 2/3 的
   `TCIF/TEIF/…` 读不到、也清不掉 → 传输永远超时。
3. **SPI v2 DMA 启动顺序错**（`platform/stm32h743/spi.rs`）：必须在 `SPE=0` 下按
   「启动 RX 流 → `CFG1.RXDMAEN` → 启动 TX 流 → `CR2.TSIZE` → `CFG1.TXDMAEN` → `SPE=1` →
   `CSTART`」，收尾按 `SPI_CloseTransfer`。原来先在 `SPE=1` 置 DMA 使能再启流，导致第二笔
   传输的 RX 流在 `CSTART` 之前被残留请求跑完（`rxndtr=0`、缓冲全 0），真数据留在 RX FIFO
   （`SR.RXWNE/RXPLVL`）→ 连续 64 次中出现全零读回。依据：ST `stm32h7xx_hal_spi.c` 的
   `HAL_SPI_TransmitReceive_DMA` / `SPI_CloseTransfer` 逐行核对。
4. **收尾写 `CR1=0` 触发 `MODF`**（同文件）：`SSM=1` 时 `SSI=0` 等效 NSS 被拉低，硬件清掉
   `CFG2.MASTER` 并置 `SR.MODF`（实机读回 `cfg2=0x04000000`）→ 之后所有传输超时。收尾只清
   `SPE`，保留 `SSI=1`。

另补：`IFCR_ALL` 原缺 `TIFREC`(bit8)/`SUSPC`(bit11)；收尾与启动前各加一次 RX FIFO 排空
（`SR.RXP` → 读 `RXDR`，有界 64 字节）。

### 2.3c M1-1 期间另一个真实陷阱（`DmaBuffer`）

第一版 `DmaBuffer<N>` 内部是 `[u8; N]`：全零的不可变 `static` 被编译器放进 **Flash（`.rodata`）**，
实机读回 `addr=0x08044d20 in_axi_sram=false`，DMA 写它会写 Flash，写 `*mut` 还会 MemManage
（实机 `FAIL-FAST: MemManage MMFAR=0x2000_0000 CFSR=0x82`）。改为 `UnsafeCell<[u8; N]>` 后
static 落在 `.bss`（`addr=0x2401dc00`，AXI SRAM）。规则见 `src/hal/stm32h743/dma_buffer.rs`。

### 2.3d 超时故障注入（新增 2026-12-28 01:35）

m1.h743_spi3_dma_timeout_injection：用与 SPI 无关的 DMAMUX 请求号（Request::Tim2Up）发起 DMA
（	ransfer_dma_injected / 平台层 	ransfer_dma_with_requests，仅 m1-selftest 构建）→ SPI 永不产生 DMA 请求 → Timeout
→ 收尾 → 轮询与正常 DMA 都能继续用。实机：	imeout=true streams_off=true dma_bits_off=true cr2_zero=true
recovered=true（docs/evidence/h743-m1-dma-timeout-injection-108-of-108-20261228-0135.log，**108/108**）。

### 2.4 M1-1 剩余缺口

- `transfer_dma` 的**超时**路径已做定向故障注入并实机通过（见 §2.3d）；**仍未做**：传输中途取消
  （传输中清 `CSTART`/`CSUSP`）与 `TEIF` 传输错误注入。
- DMA **中断模式**已实现（	ransfer_dma_irq + Stream::arm/wait/disarm_complete_irq）并实机通过：m1.h743_spi3_dma_irq（irq_hits 0->8、8 次连续一致）。仍未做：双缓冲、其它外设的 DMA 中断。
- Cache **默认仍未开启**；已做两级实机验证：窗口内 16 次 SPI DMA 全对（m1.h743_dcache_dma_consistency）
  与**跨 M1-2..M1-6 的 ~6 s 长窗口**（m1.h743_dcache_long_window，RTT 缓冲已加 Cache 写回，116/116）。
  **小时级长期运行、非 DMA 外设一致性仍未验证** → NOT VERIFIED。
- DMA 缓冲区未配 MPU Non-Cacheable 区域（等 Cache 打开后做）。
- 其它外设（SPI1/2、USART、I2C）的 DMA 通路未实测（本次只把 `transfer_dma` 做在 SPI1/2/3 上，
  实机只验证了 SPI3）。


## 3. M1-2：高精度时间系统

**已实现（2026-12-28）**：`src/kernel/hires.rs`（新）——`micros()` 微秒单调时间（节拍快照 +
`DWT_CYCCNT` 亚节拍）、`since_tick_micros()`（ISR→任务 延迟）、`PeriodMonitor`（执行时间/抖动/
漏拍统计）；在 `SysTick()` 入口（`time::on_tick()` 之前）打快照；H743/F4 平台 `init()` 调
`hires::init(sysclk_hz, armv7m::cpu::cycles)`；自测 `src/selftest/m1_time_tests.rs`（`m1-selftest`）。

**H743 实机（99/99，`docs/evidence/h743-m1-time-99-of-99-20261228-0106.log`）**：

| 指标 | 实测 |
| --- | --- |
| 微秒时间基 | 忙等 3 ms 窗口 176 次采样 `non_monotonic=0`；`el_us=3015` vs DWT `3034`（diff 19 µs，容差 80）；`lost_sync=0` |
| 1 kHz 执行时间（300 拍） | min/avg/max = 2205/2256/2254 cycles = **34/35/35 µs**（任务体含 20 µs 忙等） |
| 1 kHz 抖动（299 有效样本） | min/avg_abs/max = -3259/643/3259 cycles = **-51/+10/+51 µs**，`missed=0` |
| ISR→任务 唤醒延迟（300 样本） | min/avg/max = **127/133/179 µs** |
| 系统 Tick 精度（1500 拍） | 	ick_us=1,500,000 vs DWT 1,499,980 → **+13 ppm** |
| 微秒计时精度（1.5 s） | micros() 增量 1,500,001 µs vs DWT 1,499,980 µs → **<1‰** |
| 旁证：tick ISR 耗时 | `tickstat last=5907 (92 µs) max=11657 (182 µs)`，预算 64000 cycles，`overruns=0` |

**重要中间结论**：ISR→任务延迟 127–179 µs 与 tick ISR 自身 92–182 µs 吻合 →
**当前 SysTick 处理本身约 92–182 µs**，是 M1-3「高优先级响应/最大关中断时间」的主要来源。

**缺口**：F407 实机 `NOT VERIFIED`（板未接线）；小时级长时间无回退/溢出 `NOT VERIFIED`；
外部 IRQ→任务 延迟未测；`PeriodMonitor` 未接入调度器自动统计。

细节见 `docs/architecture/flight-readiness-m1-time.md`。

## 4. M1-3：实时调度与中断

**已实现（2026-12-28）**：`m1-selftest` 构建在 `arch::armv7m::cpu::irq_save/irq_restore` 对最外层
临界区打点（`cpu::irq_off_stats()`）；自测 `src/selftest/m1_rt_tests.rs`：`m1.irq_off_max_time`、
`m1.hi_prio_wake_latency`、`m1.priority_inversion_bounded`。文档
`docs/architecture/flight-readiness-m1-realtime.md`（含 ISR 禁止操作清单）。

**H743 实机（102/102，`docs/evidence/h743-m1-rt-102-of-102-20261228-0111.log`）**：

| 指标 | 实测 |
| --- | --- |
| 最大关中断时间 | **max=4316 cycles = 67 µs**，avg=18 µs，samples=1810（负载：300 次信号量 + 200 次 delay(1)） |
| 高优先级任务响应延迟（ISR→任务） | **min/avg/max = 4953/8264/8292 cycles = 77/129/129 µs**，samples=200（NVIC line 30 软件挂起 → ISR give 唤醒优先级 6 任务） |
| 优先级反转 | 高优先级等锁 **573 µs**（中优先级任务空转 2000 µs）→ 继承有效 |
| 外设中断→任务唤醒（TIM3 更新 ~2 ms） | **min/avg/max = 7670/7670/7679 cycles = 119/119/119 µs**，samples=200（`m1.periph_irq_wake_latency`，真实外设中断源） |
| ISR 唤醒无丢失压力（TIM3 ~10 kHz） | ISR 2009 次 / 消费 2009 次 / lost=0，高压下最大唤醒延迟 **111 µs**（m1.isr_wake_no_loss_pressure） |
| 中断优先级策略（已有） | SysTick/PendSV=0xFF；外设 0x80..=0xFF；PRIGROUP 未显式设置（**NOT VERIFIED**） |

**缺口**：F407 实机未测；**外部引脚信号→NVIC 的硬件传播延迟未测**（无信号源/示波器；已测的是软件挂 NVIC 与 TIM3 更新中断到任务的端到端值）；
未做最坏情况临界区扫描；ISR 唤醒无丢失未做压力测试。ISR 禁止操作清单已在文档 §3。

## 5. M1-4：故障处理与系统保护

**已实现（2026-12-28）**：
- `arch::armv7m::fault`：故障现场记录（kind/CFSR/HFSR/MMFAR/BFAR/**压栈 PC**）+ `last()/clear_record()`；
  `mpu::MemoryManagement` 非特权分支用 PSP 异常帧填 PC。
- `src/kernel/health.rs`（新）：关键任务心跳（8 静态槽位）+ 看门狗喂狗门控 `should_feed()`
  （要求所有已登记关键任务都在各自超时内打过心跳）。
- 自测 `src/selftest/m1_fault_tests.rs`：`m1.health_heartbeat_gate`、`m1.stack_watermark_report`、
  `m1.fault_record_api`。文档 `docs/architecture/flight-readiness-m1-fault.md`。

**H743 实机（107/107，`docs/evidence/h743-m1-iwdg-107-of-107-20261228-0130.log`，含 IWDG）**：

| 指标 | 实测 |
| --- | --- |
| 故障记录（T24 注入 MemManage） | `fault_kind=5(MemManage(task)) cfsr=0x00000082 mmfar=0x20000000 stacked_pc=0x0802403a` |
| 心跳门控 | 健康期 30/30 放行；`m1_orch` 停心跳后 tick 44 起 stale，60 拍中拒绝 46 次；另一任务 `b_beats=88` 未超时；空闲任务式喂狗对照 60/60 都会喂 |
| 栈水位 | `live_tasks=16 max_usage=33% worst=orch (520/1536 words) guard_all_ok=true` |
| **H743 IWDG1 实启 + 门控喂狗** | `started=true expect_ms=1000 pr_rb=3 rlr_rb=999 sr=0x0 health_gated_feeds=30/30 refused=0`，无意外复位；结论后 `iwdg_keepalive()` 持续喂狗 |

**故障注入（2026-12-28 02:25–02:27，专用破坏性构建，详见 `flight-readiness-m1-fault.md` §3b）**：
`m1-fault-inject-bus`（读 `0x6000_0000`）→ `CFSR=0x8200`、`BFAR=0x60000000`；
`m1-fault-inject-usage`（UDF）→ `CFSR=0x10000`；`m1-fault-inject-hard`（清 `USGFAULTENA` + UDF）→
`HFSR=0x40000000`（FORCED）。三个处理器均在实机被验证并停机。

**缺口 / NOT VERIFIED**：IWDG **停喂→硬件复位→`IWDG1RSTF` 读回**的破坏性验证（需单独固件模式）；
**故障时安全输出硬件路径未实现**（硬件/板级设计项）。


## 6. M1-5：内存管理（进行中）

| 项 | 现状 | 缺口 |
| --- | --- | --- |
| SRAM 区域/DMA 可达性 | ✅ 已建模（`cache::dma_accessible`、`dma::in_dtcm`）+ 实机断言 `m1.h743_cache_and_region` | — |
| DMA 缓冲区规则 | ✅ `DmaBuffer`（32B 对齐、UnsafeCell 强制进 AXI SRAM）+ 文档规则（见 `flight-readiness-m1-dma-cache.md` §5）；✅ **MPU Non-Cacheable** 路线（`NonCacheableDmaBuffer` + `cache::arm_non_cacheable`，实机 `m1.h743_mpu_non_cacheable_region`：`rasr=0x13080017 nc_survived=true cc_survived=false`） | `NonCacheableDmaBuffer` 尚未接到实际驱动；其余 DMA 使用点未强制 |
| 栈水位 | ✅ H743 实测 `max_usage=34%`（最差 orch 528/1536 words），`guard_all_ok=true`（`m1.stack_watermark_report`）；✅ 运行期阈值告警 `tasks::stack_alarms()`（90%）实机 `m1.stack_alarm_threshold`（hog 246/256=96% 被报出） | 采样时刻值，非最坏路径 WCET |
| 栈/堆边界 | 静态内存；应用栈池 7 块固定；无堆分配器 | 无「CPU 未使用区域」的写保护护栏（MPU 只用 8 区域，已给任务栈底护栏） |
| 分配失败处理 | `task_create` 返回 bool、栈池耗尽实测（本轮自测一度触发 → 已改为先回收再建任务） | — |
| 长时间无泄漏 | **NOT VERIFIED**（未做小时级运行） | — |
| 内存布局与占用报告 | ✅ `scripts/mem-report.py` 按 ELF 段表分区域汇总（2026-12-28 03:19 复测）：H743 FLASH 26.0% / AXI 31.4%；**F407 SRAM@0x20000000 已 90.5%（仅剩 12.5 KiB）**、CCM 81.2% | 仍无 `.map` 级"谁占了哪块"的明细；F4 余量已到危险边缘 |

## 7. M1-6：设备与驱动生命周期

**已实现（2026-12-28）**：`src/hal/device.rs`（新）——`DeviceState{Online,Degraded,Offline}` +
`DeviceMonitor`（`const fn` 静态放置、原子计数、无堆无锁）：`note_ok` / `note_error(HalError)` /
`should_recover` / `note_recovered(ok)` / `stats()`；超时单独计数。自测
`src/selftest/m1_dev_tests.rs::m1.device_health_state_machine`。文档
`docs/architecture/flight-readiness-m1-device.md`。

**H743 实机（106/106，`docs/evidence/h743-m1-device-106-of-106-20261228-0125.log`）**：
`stats(ok=3 err=4 timeout=2 consec=0 recover=1/2)`，状态迁移 Online→Degraded→Offline→
重初始化失败仍 Offline→成功回 Online→再错 Degraded→`note_ok` 清零，全部符合预期。

| 项 | 现状 | 缺口 |
| --- | --- | --- |
| SPI/I2C 所有权 | `PeripheralClaim`/`PinClaim`/`StreamClaim`；`SharedI2c`/`SharedSpiBus` 锁 | — |
| 并发访问 | `SharedI2c`/`SharedSpiBus`（锁超时统计） | — |
| 超时与总线恢复 | I2C `recover()`（F4 实机通过）；H743 SPI `transfer_dma` 超时返回 `Timeout` 且收尾 | H743 I2C recover 未做；SPI 超时恢复未做定向注入 |
| 设备掉线检测 / 重新初始化 | ✅ 统一状态机（本轮）；DPS310 驱动另有 `recover`/`Error`（F405 实机通过） | 真实拔插/掉线 `NOT VERIFIED`；驱动未全面接入新状态机 |
| DMA 资源释放 | ✅ `StreamClaim` + `DmaBuffer`；SPI DMA 成功/失败都收尾（实机 `streams_off=true`） | 其它外设未验证 |
| 统一设备错误/健康状态 | ✅ `hal::HalError` + `hal::device::DeviceMonitor` | 仅 API 层与自测，未接入各驱动 |

## 8. 依赖与风险（初步）

1. **H743 SPI3 DMA** 依赖 DMAMUX1 请求号（已按 ST 官方头核对：SPI3_RX=61、SPI3_TX=62）与板上 W25N01GV（已验证在板）。
2. **D-Cache 打开**会波及 RTT 日志与所有 DMA 使用点，必须一次性做完 clean/失效，否则出现间歇性错乱。
3. 实机验证受探针稳定性影响：H743 用 ST-Link V2（当前可用）；F407 板用 CMSIS-DAP，
   `halt()` 之后常需复位/重上电才能再烧录（2026-12-27 实测）；**本轮 F407 板未接线** →
   F407 实机回归一律 `NOT VERIFIED`。
4. `m1-selftest` 是**可选 feature**，不改默认 selftest（H743 默认 94/94、QEMU 68/68 已复跑确认；
   F407 默认仅在未接线前最后一次实测为 109/109，本轮只做了编译检查）。
5. 任务栈池只有 7 块（小 2 / 中 2 / 大 3）——`m1-selftest` 里的测量任务会占用它；本轮已遇到
   「关键任务 B 创建失败」和「后续 T39/T40 因栈块未归还而失败」两次，均已改为**等任务跑完
   再返回 + `reclaim_stack_blocks()`**。后续新增自测任务必须注意这一点。
6. ~~**tickless 批计量使 tick 派生时间比硬件时钟慢约 1%**~~ **已修复（2026-12-28 03:00）**：
   75 s soak 修复前 `err_permille=10`（tick 74.9997 s vs DWT 75.7755 s）；根因两处——
   `tick_reprogram()` 写 `CVR=0` 丢掉距节拍边界的相位、`SysTick` ISR 里 `tick_rearm()` 排在
   `publish_skipped()` 之后（每次批量到期漏 ~151 µs）；另 `tickless::resume()` 在正常批量
   到期时重复 `tick_rearm()`。修复后 75 s 窗口 `err_permille=0`（99 µs / 75 s），
   证据 `docs/evidence/h743-m1-soak-tickless-fixed-117-of-117-20261228-0259.log`，
   详见 `flight-readiness-m1-time.md` §3.1。**残留**：被外部中断提前唤醒时仍丢一次子拍相位
   （< 1 拍/次），长期累积未实测。
7. **外部硬件/板级依赖未完成**：F407/405 板未接线 → F407 全部实机断言 `NOT VERIFIED`；
   IWDG 停喂→复位→`IWDG1RSTF` 读回的破坏性验证需单独固件模式与授权；
   「故障时安全输出由独立于调度的硬件路径保障」是硬件/板级设计项，未实现。
