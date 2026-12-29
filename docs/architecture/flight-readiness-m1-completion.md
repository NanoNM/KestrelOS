# KestrelOS Flight Readiness M1 —— 完成报告

> 版本：2026-12-28 03:18（第 14 轮结束时）
> 状态：**M1 未全部完成**——M1-1/M1-2/M1-3 已实现并在 H743 实机验证；M1-4/M1-5/M1-6 部分实现；
> 见 §2 未完成项与 §6 结论。**未提交、未合并**（HEAD `d43d19a`，本地改动/新增见
> `docs/evidence/m1-changed-files-20261228.txt`）。
> 所有未见实机证据的条目一律标 `NOT VERIFIED`。

## 1. 已完成项

### M1-1 H743 DMA 与 Cache 一致性（H743 实机，含 `m1-selftest`）

- 新增 `platform::stm32h743::cache`：`cache_state()`、`clean/invalidate/clean_invalidate_range`
  （按 32 B Cache 行向外扩展）、`dma_sync_for_device/after_device`、`dma_accessible()`（拒绝 DTCM/ITCM）。
- 新增 `hal::stm32h743::dma_buffer::DmaBuffer<N>`：32 B 对齐、`UnsafeCell` 强制落 AXI SRAM。
- 新增 `platform::stm32h743::spi::Spi::transfer_dma`（+ HAL 包装）：全双工 SPI DMA，成功/失败统一收尾。
- 修复 4 个实机缺陷：DMA stream 步长 `0x18`（非 `0x20`）、`LISR/HISR` 标志位移（stream 2/3 跳 4 位）、
  SPI v2 DMA 启动顺序（照 ST HAL）、收尾写 `CR1=0` 触发 `MODF`（改为只清 `SPE`）。
- 实机断言：`m1.h743_cache_and_region`、`m1.h743_spi3_dma_real`（轮询==DMA==`FF FF EF AA 21`，
  连续 64 次 0 错误 0 不一致，流全部关闭）、`m1.h743_spi3_dma_recovery`。
- **MPU Non-Cacheable 路线**（2026-12-28 03:10，`m1.h743_mpu_non_cacheable_region`）：
  `mpu::DMA_NONCACHE_REGION=6` + `cache::arm_non_cacheable/non_cacheable_region` +
  `hal::stm32h743::dma_buffer::NonCacheableDmaBuffer`（4 KiB 对齐）；实机
  `rasr=0x13080017 attr_ok=true base_ok=true nc_survived=true cc_survived=false`（不可缓存数据在
  `clean_invalidate_all` 后仍在；对照组用 invalidate-only 被丢弃 → 方法有区分度），收尾撤销区域并关 Cache。
  证据：`docs/evidence/h743-m1-mpu-noncache-117-of-117-20261228-0310.log`。
- 证据：`docs/evidence/h743-m1-spi3-dma-97-of-97-20261228-0051.log`；
  文档：`docs/architecture/flight-readiness-m1-dma-cache.md`。

### M1-2 高精度时间系统（H743 实机 99/99）

- 新增 `kernel::hires`：`micros()`（节拍快照 + `DWT_CYCCNT` 亚节拍）、`since_tick_micros()`、
  `PeriodMonitor`（执行时间/抖动/漏拍）；SysTick 入口打快照；H743/F4 `init()` 接线。
- 实机：微秒时间基 176 次采样 `non_monotonic=0`（`el_us=3015` vs DWT `3034`，diff 19 µs）；
  1 kHz 周期任务 **执行 34/35/35 µs**、**抖动 -51/+10/+51 µs**（299 样本，0 漏拍）；
  **ISR→任务 127/133/179 µs**；旁证 tick ISR 92–182 µs。
- **75 s soak**（`m1-soak` 构建，`m1.hires_soak_75s`）：75 采样全单调、`lost_sync=0`、
  跨 `DWT_CYCCNT` 32 位回绕（`cyccnt_wrap_compensated=1`）。
- **修复 tickless 批计量的 ~1% 时间偏差**（本轮发现并修掉）：
  - 修复前 `dt_ticks=75000 micros_us=74999699 dwt_us=75775455 err_permille=10`；
  - 根因：`tick_reprogram()` 写 `CVR=0` 丢掉相位；`SysTick` ISR 里 `tick_rearm()` 排在
    `publish_skipped()` 之后（每次批量到期漏 ~151 µs）；`tickless::resume()` 在正常批量
    到期时重复 `tick_rearm()`；
  - 修复后 `dt_ticks=75000 micros_us=74999693 dwt_us=75006957 err_permille=0`
    （99 µs / 75 s ≈ 0.1‰），`tickless: suspends=3018 credited_ticks=75093 max_bulk=32`。
- 证据：`docs/evidence/h743-m1-time-99-of-99-20261228-0106.log`、
  `docs/evidence/h743-m1-soak-117-of-117-20261228-0240.log`（修复前）、
  `docs/evidence/h743-m1-soak-tickless-fixed-117-of-117-20261228-0259.log`（修复后）；
  文档：`docs/architecture/flight-readiness-m1-time.md`。

### M1-3 实时调度与中断（H743 实机 102/102）

- `m1-selftest` 构建下在 `cpu::irq_save/irq_restore` 统计最长关中断：**max 67 µs**（avg 18 µs，
  1810 段）；**高优先级任务响应 77/129/129 µs**（200 次）；**优先级反转：高优先级等锁 573 µs**
  （中优先级空转 2000 µs）。ISR 禁止操作清单已写进文档。
- 证据：`docs/evidence/h743-m1-rt-102-of-102-20261228-0111.log`；
  文档：`docs/architecture/flight-readiness-m1-realtime.md`。

### M1-4 故障处理与系统保护（H743 实机 105/105，含 IWDG 后 107/107）

- `arch::armv7m::fault` 故障现场记录（类型/CFSR/HFSR/MMFAR/BFAR/压栈 PC）+ `last()/clear_record()`；
  实机注入证据 `fault_kind=5(MemManage(task)) cfsr=0x82 mmfar=0x20000000 stacked_pc=0x0802403a`。
- `kernel::health`：关键任务心跳 + 看门狗喂狗门控 `should_feed()`；实机证明「停心跳后门控拒绝喂狗
  （60 拍拒 46 次），而空闲任务式喂狗 60/60 都喂」。栈水位报告 `max_usage=33%`、`guard_all_ok=true`。
- **H743 IWDG1 实启 + 健康门控喂狗**（`m1.h743_iwdg_health_gated_feed`）：
  `started=true expect_ms=1000 pr_rb=3 rlr_rb=999 sr=0x0 health_gated_feeds=30/30 refused=0`，
  300 ms 窗口内无意外复位；**结论打印后固件进入 `iwdg_keepalive()`（每 50 ms 经门控喂狗）不再停机**
  ——这是 IWDG 一旦启动不可软件停止的必然结果，与 F4 的 `iwdg_test::keepalive` 一致。
- 证据：`docs/evidence/h743-m1-fault-105-of-105-20261228-0119.log`、
  `docs/evidence/h743-m1-iwdg-107-of-107-20261228-0130.log`；
  文档：`docs/architecture/flight-readiness-m1-fault.md`。

### M1-5 内存管理（部分）

- DMA 可达/对齐规则 + 实机断言（见 M1-1）；栈水位/栈哨兵报告（见 M1-4）。
- 新增 `scripts/mem-report.py`（解析 ELF 段表按区域汇总），**2026-12-28 03:19 复测**：
  - H743（默认 selftest）：FLASH 272 548 / 1 048 576 B = **26.0%**；AXI SRAM 164 392 / 524 288 B = **31.4%**
    （`docs/evidence/m1-5-mem-report-h743-20261228-0319.log`）。
  - F407（默认 selftest）：FLASH 341 672 B；SRAM@0x20000000 118 556 / 131 072 B = **90.5%**；
    CCM 53 248 / 65 536 B = **81.2%**（`docs/evidence/m1-5-mem-report-f407-20261228-0319.log`）。
  - **风险升级**：F4 的 0x20000000 区域从 85.9%（01:28）涨到 **90.5%**（仅剩 12.5 KiB），
    本轮 M1 新增的内核静态量（`hires`/`health`/`fault` 记录/`device` 等）都落在这里。
    继续加功能前必须先做 F4 的静态内存预算表，否则会出现"加一条自测就放不下"。
  - `m1-selftest` 构建另有 ~8 KiB .bss（自测用的两块 4 KiB 缓冲区 `NonCacheableDmaBuffer` +
    `DmaBuffer`），只在 H743 自测构建里，默认固件不受影响。

### M1-6 设备与驱动生命周期（部分）

- 新增 `hal::device`：`DeviceState{Online,Degraded,Offline}` + `DeviceMonitor`
  （`note_ok/note_error(HalError)/should_recover/note_recovered/stats`，超时单独计数）。
- H743 实机 106/106：`m1.device_health_state_machine` 通过；证据
  `docs/evidence/h743-m1-device-106-of-106-20261228-0125.log`；文档
  `docs/architecture/flight-readiness-m1-device.md`。

### 回归

| 目标 | 结果 | 证据 |
| --- | --- | --- |
| H743 默认 selftest | **94/94**（03:12 复跑，MPU/tickless 改动后） | `docs/evidence/h743-selftest-default-94-of-94-20261228-0314-after-mpu-noncache.log` |
| H743 + `m1-selftest` | **117/117**（03:10，含新增 `m1.h743_mpu_non_cacheable_region`）；再加 `m1-soak` = **118/118**（75 s soak，`err_permille=0`） | `docs/evidence/h743-m1-mpu-noncache-117-of-117-20261228-0310.log`、`docs/evidence/h743-m1-soak-118-of-118-20261228-0314.log` |
| QEMU ARM | **68/68**（03:15 复跑，含 `api.tickless_idle`） | `docs/evidence/qemu-arm-selftest-68-of-68-20261228-0315-after-mpu-noncache.log` |
| F407 编译（默认 / +`m1-selftest`） | 编译通过 | 实机 **NOT VERIFIED**（板未接线） |
| F405 编译（+`m1-selftest`）、QEMU 编译（+`m1-selftest`） | 编译通过 | 仅编译 |

> 复跑期间修掉一处 F407 回归：`m1_rt_tests.rs` 的两条 TIM3 断言（`m1.periph_irq_wake_latency`、
> `m1.isr_wake_no_loss_pressure`）直接引用 `platform::stm32h743::timer` / `hal::stm32h743::TimerUpdateIrq`，
> 未加 cfg 门 → F407 + `m1-selftest` 构建 24 个编译错误。已按本仓库既有做法（`m1_time_tests.rs` /
> `m1_fault_tests.rs`）加 `#[cfg(feature = "platform-stm32h743")]` 门住函数与调用点；
> 因此 **F407 + `m1-selftest` 的断言数比 H743 少 2 条**（那两条是 H743 专用外设中断测试）。

## 2. 未完成项（`NOT VERIFIED` 标在每项后面）

| # | 项 | 现状 |
| --- | --- | --- |
| 1 | F407 **实机**全部 M1 断言 | 板未接线 → 全部 `NOT VERIFIED`（历史 16 MHz 数据见 `docs/realtime-measurements-f407.md`，非本轮复测） |
| 2 | 小时级长期开着 D-Cache/I-Cache 运行 | 已验证两级：窗口内 16 次 DMA 全对、**跨 M1-2..M1-6 的 ~6 s 长窗口全部通过**（RTT 已加 Cache 写回）；小时级与非 DMA 外设一致性未做 → NOT VERIFIED |
| 3 | DMA 中途取消 / 传输错误（TEIF）注入 | **超时已定向注入并实机验证**（`m1.h743_spi3_dma_timeout_injection`：错误请求号 → `Timeout` → 收尾 → 恢复）；中途取消、TEIF 注入未做 → `NOT VERIFIED` |
| 4 | DMA 双缓冲、FIFO burst 调优、SPI1/2 与 USART/I2C 的 DMA 通路 | DMA **中断模式**已实现并实机验证（m1.h743_spi3_dma_irq）；其它外设通路与双缓冲未做 → NOT VERIFIED |
| 5 | 长时间（小时级）单调无回退/溢出、无泄漏 | 已做到 **75 s soak**（`m1.hires_soak_75s`，`m1-soak` 构建）：75 采样全单调、`lost_sync=0`、跨 `DWT_CYCCNT` 32 位回绕（`wraps=1`），`err_permille=0`（tick 与 DWT 一致到 0.1‰，tickless 相位丢失缺陷本轮已修）；小时级仍未做 → NOT VERIFIED |
| 6 | 外部引脚信号→NVIC 的硬件传播延迟 | 已测：软件挂 NVIC→任务（139–202 µs）、TIM3 更新→任务 119 µs、**10 kHz 压力 2009 次 0 丢失、最大延迟 111 µs**；未测外部引脚到 NVIC 硬件传播延迟 → NOT VERIFIED |
| 7 | H743 IWDG 停喂→硬件复位→IWDG1RSTF 读回 | 已验证「实启 + 健康门控喂狗 300 ms 无意外复位 + PR/RLR/SR 读回」（m1.h743_iwdg_health_gated_feed）；**停喂导致真实复位仍未做**（需单独固件模式）→ NOT VERIFIED |
| 8 | **故障时安全输出由独立于调度的硬件路径保障** | **未实现**（硬件/板级设计项） |
| 9 | 真实设备掉线/重初始化、H743 I2C `recover()` | 未做（需人工拔插）→ `NOT VERIFIED` |
| 10 | 统一 `DeviceMonitor` 接入各驱动 | 已接入 **W25N01GV 真实通路**（`m1.device_monitor_w25n01gv`：ok=71 err=1 timeout=1 后状态 Online）；DPS310/I2C 等其它驱动未接入 |
| 11 | 最坏路径栈水位 | 已实现运行期阈值告警 `tasks::stack_alarms()`（90%）并实机验证（m1.stack_alarm_threshold：hog 246/256 被报）；仍无最坏路径（WCET）栈水位证明 → NOT VERIFIED |
| 12 | `AIRCR.PRIGROUP` 显式设置与读回 | 使用复位默认，未读回 |

## 3. 阻塞项

1. **F407/405 板未接线**——F407 实机回归无法执行（用户已说明）；需要接板或提供替代环境。
2. **H743 IWDG 复位验证是破坏性的**（停喂后芯片复位，且 IWDG 一旦启动不可软件停止），
   需要用户同意在单独固件模式（类似 F4 的 `iwdg-negative`）下跑。
3. **故障时安全输出硬件路径**依赖硬件/板级设计，软件无法单方面完成。

## 4. 已知风险

1. **F4 SRAM 90.5% / CCM 81.2% 占用**余量很紧（SRAM 只剩 12.5 KiB；F4 端 M1 未实测，
   风险未暴露）。本轮 M1 新增的内核静态量继续吃这块区域，**下一轮任何新增功能都要先算内存**。
2. **tick ISR 92–182 µs**（占 1 ms 周期 9–18%）是当前实时性的主要瓶颈；高优先级响应 129 µs 主要由它组成。
3. **自测任务与栈池（7 块）**：新增自测任务若不等其跑完并 `reclaim_stack_blocks()`，会导致后续
   selftest 创建任务失败（本轮已遇到 2 次并修正）——属于测试基础设施脆弱点。
4. **RTT 32 KiB 环**：输出量再增长会出现与 F407 历史事故相同的「无结论行」风险。
5. **调试期观测到的「翻转/错位」**多与顺序/寄存器位域有关（4 个 DMA/SPI 缺陷均为规范读错），
   其余外设（USART/I2C/ADC DMA）未做同等级实测，存在同类风险。
6. **H743 IWDG 未实测**：当前固件即使门控逻辑就位，也没有在 H743 上真正启用过看门狗。
7. **tickless 相位丢失（已修，残留一小块）**：75 s soak 原先测得 tick 比硬件时钟慢 ~1%
   （`err_permille=10`），本轮定位为 `tick_reprogram()`/`tick_rearm()` 写 `CVR=0` 丢相位与
   `resume()` 重复 rearm，修复后 75 s 窗口 `err_permille=0`。残留：被外部中断**提前唤醒**
   （`resume` 的 `was_bulk` 分支）仍丢 < 1 拍的相位，长期累积未实测 → `NOT VERIFIED`。

## 5. 交付物对照（任务书 8 项）

| # | 交付物 | 文件 | 状态 |
| --- | --- | --- | --- |
| 1 | 完成报告 | 本文件 | ✅ |
| 2 | 设计 / 接口说明 | `flight-readiness-m1-audit.md`（总览 + 风险）、`-dma-cache.md`、`-time.md`、`-realtime.md`、`-fault.md`、`-device.md` | ✅（F407 分支缺实机） |
| 3 | 修改文件与关键 diff 清单 | `docs/evidence/m1-diffstat-20261228.txt`、`m1-changed-files-20261228.txt`（未跟踪的新文件只在 changed-files 清单里） | ✅ |
| 4 | F407 / H743 / QEMU 测试结果 | 本文件 §1「回归」表 + §2 未完成项 | ✅ H743 与 QEMU；F407 实机 `NOT VERIFIED` |
| 5 | DMA / Cache 实机日志 | `docs/evidence/h743-m1-spi3-dma-*.log`、`h743-m1-dma-cache-*.log`、`h743-m1-dcache-*.log`（含 D-Cache 开启窗口） | ✅ H743（F407 `NOT VERIFIED`） |
| 6 | 实时性指标报告 | `flight-readiness-m1-time.md`、`-realtime.md`（含平台/负载/采样次数/方法） | ✅（F407 缺） |
| 7 | 故障注入及恢复测试报告 | `flight-readiness-m1-fault.md` §3b + `m1.h743_spi3_dma_recovery`、`m1.h743_spi3_dma_timeout_injection`、`m1.health_heartbeat_gate`、T24 MemManage 注入、Usage/Bus/HardFault 注入日志 3 份 | ✅（IWDG 停喂复位仍未做） |
| 8 | 未完成事项与剩余风险清单 | 本文件 §2/§3/§4 + `flight-readiness-m1-audit.md` §8 | ✅ |


## 6. 结论

- **是否具备启动 Flight Stack 实机研发的条件**：**有条件具备**——
  - 需要的核心通路（H743 SPI DMA 收发、微秒时间基、中断/调度实时性、故障记录、心跳门控、
    设备健康状态机）已在 H743 实机上有断言与数据；
  - **但** F407 未实测、D-Cache 只在 M1 自测长窗口内开启（默认固件仍是无 Cache 基准，小时级/非 DMA 外设一致性未验证）、
    真实看门狗停喂复位与安全输出路径未验证/未实现，Flight Stack 若依赖「看门狗兜底」「DMA 中断」「Cache 加速」需先补对应 M1 项。
- **M1 本身未全部完成**：按任务书验收标准，§2 中 `NOT VERIFIED` 与未实现项尚存。
  goal 保持 active，继续推进（下一轮优先：F407 若接板则补测、H743 IWDG 破坏性验证需用户许可、
  驱动接入 DeviceMonitor、栈阈值告警）。
