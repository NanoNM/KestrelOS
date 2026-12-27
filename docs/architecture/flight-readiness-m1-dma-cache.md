# M1-1 设计说明：H743 DMA 与 Cache 一致性

> 状态：**进行中**（2026-12-28 00:59）。本文是 M1 任务书要求的「模块设计与接口说明」中
> M1-1 部分；接口与规则以本仓库源码为准（文件中给了路径与行号级定位）。凡未实机验证的
> 条目一律标 `NOT VERIFIED`。

## 1. 内存布局与 DMA 可达性（已核对）

| 区域 | 地址 | 大小 | DMA1/DMA2 可达 | 本仓库用法 |
| --- | --- | --- | --- | --- |
| AXI SRAM | `0x2400_0000` | 512 KiB | **是** | 主 RAM（`link/stm32h743/memory.x` 的 `RAM`）：栈、`.bss`/`.data`、DMA 缓冲 |
| DTCM | `0x2000_0000` | 128 KiB | **否** | 不使用 |
| ITCM | `0x0000_0000` | 64 KiB | **否** | 不使用 |
| Flash | `0x0800_0000` | 1024 KiB | 只读（DMA 不可写） | 代码/rodata |

规则（已实现在 `platform::stm32h743::cache::dma_accessible(addr, len)`）：

1. 区间与 DTCM `0x2000_0000..0x2002_0000` 或 ITCM `0x0000_0000..0x0001_0000` 有任何重叠 → **拒绝**。
2. 非零长度直接接受的区域：AXI SRAM 等 DMA 可达区（当前实现只否决 DTCM/ITCM）。
3. 实机证据：`dma_accessible(0x2000_0000, 64) == false`、`dma_accessible(0x2400_0000, 64) == true`，
   以及 `DmaBuffer<64>` 静态实例地址 `0x2401dc00`（`in_axi_sram=true`）。

## 2. Cache 一致性（D-Cache 当前**未开启**）

- 实机读回：`icache=false dcache=false`（SCB->CCR），Cache 行 = **32 字节**（Cortex-M7）。
- 仓库提供（`src/platform/stm32h743/cache.rs`）：
  - `cache_state() -> (icache, dcache)`
  - `enable_icache_dcache()`
  - `clean_range / invalidate_range / clean_invalidate_range(addr, len)` —— 按 32 字节行**向外扩展**
    到行边界（`addr` 向下取整、末尾向上取整）后再对每个行调用
    `SCB::clean_dcache_by_address(*mut u32)` 等（cortex-m 0.7.10）。
  - `dma_sync_for_device(addr, len)`（CPU 写完 → DMA 读前：clean）
  - `dma_sync_after_device(addr, len)`（DMA 写 → CPU 读前：invalidate）
- 当前**所有** `dma_sync_*` 在 D-Cache 关闭时是空操作；`m1.h743_cache_and_region` 实机验证
  这些钩子不会破坏数据（`clean_kept=true`）。

**受控窗口内的实机验证（2026-12-28 02:07，`m1.h743_dcache_dma_consistency`，114/114）**：
在一个临时窗口里打开 I-Cache + D-Cache（`enable_icache_dcache()`）→ 轮询读 ID + DMA 读 ID
+ 连续 16 次 DMA（`DmaBuffer::prepare_for_dma/finish_from_dma` + 传输内的 `dma_sync_*`）→ 全部一致
（`mismatch=0 errs=0/16 streams_off=true`）→ `clean_invalidate_all()` + `disable_icache_dcache()` 后读回
`icache false->true->false` / `dcache false->true->false`。
→ 说明「clean 后 DMA 能读到 CPU 写的数据、invalidate 后 CPU 能读到 DMA 写的数据」在 M7 上真实成立。
**较长时间窗口内的实机验证（2026-12-28 02:20，m1.h743_dcache_long_window，116/116）**：
从 m1_time_tests::run 开始打开 I/D-Cache，跨越 M1-2/M1-3/M1-4/M1-6 全部断言（约 6 s：1 kHz 周期任务、
10 kHz ISR 压力、IWDG 喂狗、SPI NAND 读 ID、心跳门控、栈告警）；期间 **RTT 写入把上行缓冲与控制块写回 SRAM**
（src/rtt.rs 新增 cache::clean_range），日志完整到达；窗口末尾 clean_invalidate_all() +
disable_icache_dcache() 后读回 icache true->false / dcache true->false。

**路线 B：MPU Non-Cacheable（2026-12-28 03:10 实机验证，`m1.h743_mpu_non_cacheable_region`，117/117）**：
- `arch::armv7m::mpu`：新增 `DMA_NONCACHE_REGION = 6` 与 `region_attr(index) -> Option<(base, rasr)>`
  （读回证据）；`set_region` 的内存属性本来就是 `TEX=0b001, C=0, B=0`（Normal、outer/inner 均不可缓存）。
- `platform::stm32h743::cache`：`arm_non_cacheable(addr, len)` / `non_cacheable_region()` /
  `clear_non_cacheable()` / `rasr_is_normal_non_cacheable(rasr)`；区域大小 = `len` 向上取 2 的幂且 ≥ 4 KiB，
  `addr` 必须按该大小对齐（MPU 硬性要求）。
- `hal::stm32h743::dma_buffer::NonCacheableDmaBuffer<N>`：`#[repr(align(4096))]` + `UnsafeCell`
  （强制落 `.bss`/AXI SRAM），提供 `arm_non_cacheable()` / `clear_non_cacheable()` / `is_region_aligned()`。
- 实机证据：`base=0x2402C000 aligned=true armed=true rasr=0x13080017 attr_ok=true base_ok=true
  dcache=false->true nc_survived=true cc_survived=false cleared=true region_after=0x0
  icache_out=false dcache_out=false`。
  - **不可缓存证明**：开 D-Cache 后写 `0xA5` → `clean_invalidate_all()`（写回并失效）→ 读回仍是 `0xA5`
    （写直达 SRAM，没有脏行可丢）；
  - **对照（有区分度）**：同一窗口对普通 `DmaBuffer` 写 `0x5A` → `invalidate_range`（**只失效不写回**）→
    读回旧值 `0`（`cc_survived=false`）。第一次实机跑用了 `clean_invalidate_all()`，对照组也"幸存"，
    改成 invalidate-only 后才有区分度——这条经验写进了测试注释。
  - 收尾撤销区域并关闭 Cache，读回 `region_after=0x0`、`icache_out=false dcache_out=false`。
- 结论：DMA 缓冲区一致性的两条路线（A：按地址 clean/invalidate；B：MPU 硬件属性）都已实机验证。

**仍未做（NOT VERIFIED）**：
1. 小时级长期运行（目前最长 ~6 s 实机窗口 + 75 s soak）；
2. 其它非 DMA 外设（UART/I2C/ADC）在 Cache 开启下的一致性；
3. 把 `NonCacheableDmaBuffer` 实际接到某个驱动的 DMA 传输上（当前只在自测里验证了属性与语义，
   SPI3 DMA 仍走路线 A 的 clean/invalidate）。

## 3. DMA 控制器寄存器事实（官方依据）

来源：ST CMSIS `stm32h743xx.h`（`%TEMP%\h743.h`，下载自
`https://raw.githubusercontent.com/STMicroelectronics/cmsis-device-h7/master/Include/stm32h743xx.h`）
与 ST HAL `stm32h7xx_hal_dma.h` / `stm32h7xx_hal_spi.c`
（`https://raw.githubusercontent.com/STMicroelectronics/stm32h7xx_hal_driver/master/...`）。

| 事实 | 值 | 出处 |
| --- | --- | --- |
| DMA1 / DMA2 / DMAMUX1 基址 | `0x4002_0000` / `0x4002_0400` / `0x4002_0800` | CMSIS |
| stream n 基址 | `DMAx_BASE + 0x10 + 0x18*n` | `DMA1_Stream0..3_BASE` |
| stream 寄存器 | `CR+0x00 NDTR+0x04 PAR+0x08 M0AR+0x0C M1AR+0x10 FCR+0x14` | `DMA_Stream_TypeDef` |
| `LISR/HISR/LIFCR/HIFCR` | `+0x00/+0x04/+0x08/+0x0C` | CMSIS |
| 标志位移（组内） | stream 0→0、1→6、2→16、3→22（stream 2/3 跳过 4 保留位） | `DMA_LISR_TCIF2=21` 等 |
| DMAMUX 通道 | 通道 0..7 = DMA1 stream 0..7；8..15 = DMA2 stream 0..7 | RM0433 §17 |
| DMAMUX 请求号 | `SPI3_RX=61`、`SPI3_TX=62`（SPI1 37/38、SPI2 39/40、I2C1 33/34、TIM2_UP=22…） | `stm32h7xx_hal_dma.h` |

## 4. 接口

### 4.1 `platform::stm32h743::dma`

- `Stream::new(Controller, index)`：开控制器时钟、停流、清标志。
- `Stream::start_periph(request, par, mar, units, mem_size, periph_size, mem_inc)`：`DIR=01`（内存→外设）。
- `Stream::start_periph_rx(...)`：`DIR=00`（外设→内存）——本轮新增。
- `Stream::flags()`、`wait_complete()`、`disable()`、`clear_flags()`、`is_enabled()`、
  `cr()/ndtr()/par()/mar()/fcr()/request_id()`（诊断读回）。
- `in_dtcm(addr)`、`Request` 枚举（DMAMUX 请求号，全部按 ST 官方表核对）。

### 4.1b DMA 中断模式（M1-1 新增）

- `Controller::stream_irq(index) -> u16`。H743 的映射**不连续**：DMA1 stream 0..6 → 11..17、
  stream 7 → **47**；DMA2 stream 0..4 → 56..60、stream 5..7 → **68..70**（CMSIS `DMA*_Stream*_IRQn`）。
- `SxCR` 中断使能位：`TCIE`=bit4、`HTIE`=bit3、`TEIE`=bit2、`DMEIE`=bit1（H7；**F4 的 `TCIE` 在 bit1**）。
- `Stream::arm_complete_irq(priority)`：注册 `stream_isr` → 置 `TCIE` → NVIC 使能；
  `wait_complete_irq()`：等 ISR 置完成位（错误标志也在 ISR 里记录）；
  `disarm_complete_irq()`：清 `TCIE`、关 NVIC、清挂起、取消注册。
- `Spi::transfer_dma_irq(tx, rx, tx_stream, rx_stream)`（平台 + HAL 包装）：与轮询 DMA 同序列，
  完成等待改为中断。实机证据见 §6。

### 4.2 `platform::stm32h743::spi::Spi::transfer_dma`

```rust
pub fn transfer_dma(&self, tx: &[u8], rx: &mut [u8],
                    tx_stream: &dma::Stream, rx_stream: &dma::Stream) -> Result<(), SpiError>
```

- 仅 8 位帧、`tx.len() == rx.len()`、非空、≤ 65535 帧；SPI1/2/3 有 DMA 请求号（其余 `Unsupported`）。
- 启动顺序（照 ST HAL，实机验证）：`SPE=0`（保留 `SSI=1`）→ 清 `IFCR` → 启 RX 流 →
  `CFG1.RXDMAEN` → 启 TX 流 → `CR2.TSIZE` → `CFG1.TXDMAEN` → `SPE=1` → `CR1.CSTART=1`。
- 等待：RX 流 `TCIF`（自旋上限 `DMA_SPIN_LIMIT=20_000_000`）→ `SR.EOT`；`TEIF/DMEIF/FEIF` 或
  `SR.UDR/OVR/CRCE` → `Hardware`；自旋超限 → `Timeout`。
- 收尾（成功/失败都做）：清 `IFCR` → 清 `SPE`（保留 `SSI`）→ 清 DMA 使能位 → 关两条流 →
  `CR2=0` → 清 `IFCR` → `SPE=1` → 排空 RX FIFO。
- 缓冲区：校验 `dma_accessible`，前后调用 `dma_sync_for_device/after_device`。

### 4.3 `hal::stm32h743::Spi::transfer_dma`

包装：校验 `data_bits == 8`、等长、缓冲区 DMA 可达，映射错误到 `HalError`
（`Length → InvalidArg`、`Timeout → Timeout`、`Hardware → BusError`、`Unsupported → Config`，
实际映射见 `src/hal/stm32h743/spi.rs` 的 `map_spi_error`）。

### 4.4 `hal::stm32h743::dma_buffer::DmaBuffer<N>`

- `#[repr(align(32))]`，内部 `UnsafeCell<[u8; N]>`（**必须是 UnsafeCell**，否则全零不可变 static
  被放进 Flash，实机证据见审计文档 §2.3c）。
- `prepare_for_dma()`（clean）、`finish_from_dma()`（invalidate）、`as_slice()/as_mut_slice()`、
  `is_aligned()/is_dma_accessible()/clear()`。
- 生命周期规则：缓冲区在 DMA 期间 CPU 不得读写；取回数据必须 `finish_from_dma()`。

## 5. 缓冲区对齐与生命周期规则（M1-1 验收项）

1. **对齐**：`DmaBuffer` 32 字节对齐（不小于 Cache 行）；`mem2mem` 要求地址按单位宽度对齐。
2. **区域**：只能放 AXI SRAM（或其它确认可达区）；DTCM/ITCM 一律拒绝（`dma_accessible`）。
3. **静态存放**：用 `static X: DmaBuffer<N> = DmaBuffer::new();`，不要用栈上临时数组做大块 DMA
   （栈也在 AXI SRAM，但生命周期难管）。
4. **所有权**：DMA 流由 `hal::dma::StreamClaim::claim(controller, stream)` 独占；同一流
   同一时刻只属于一个使用者（`Rig` 在 Drop 时释放——selftest 的 `streams_off=true` 与
   再次 claim 成功可作为证据）。
5. **收尾**：每条 DMA 路径在返回前必须停流 → 关请求 → 清 `TSIZE`/标志；本仓库 SPI 路径已在
   成功与失败两条分支统一收尾。

## 6. 实测证据

| 断言 | 结果 | 关键读数 |
| --- | --- | --- |
| `m1.h743_cache_and_region` | **PASS** | `line=32B align32=true addr=0x2401dc00 in_axi_sram=true dma_accessible=true dtcm_rejected=true clean_kept=true` |
| `m1.h743_spi3_dma_real` | **PASS** | 轮询 ID == DMA ID == `FF FF EF AA 21`；连续 64 次 `errors=0 mismatches=0`，结束后两条流都停 |
| `m1.h743_spi3_dma_recovery` | **PASS** | `spi_still_works=true same_as_baseline=true streams_off=true` |
| H743 默认 selftest | **94/94** | `docs/evidence/h743-selftest-default-94-of-94-20261228-0053.log` |
| H743 + m1-selftest | **97/97** | `docs/evidence/h743-m1-spi3-dma-97-of-97-20261228-0051.log` |
| QEMU ARM | **68/68** | `docs/evidence/qemu-arm-selftest-68-of-68-20261228-0057.log` |
| F407 回归 | 编译通过；**未上板**（板子未接线） | `NOT VERIFIED` |

采样参数：H743（XHH743 板，AHB 64 MHz），SPI3 = W25N01GV SPI NAND（PC10/PC11/PB2，CS=PA15，
`Config::mode0(3)` = 8 MHz），DMA1 stream2/3，64 次连续传输，轮询基线每次 1 次。

## 7. 未完成 / 风险

- 超时断言已补（m1.h743_spi3_dma_timeout_injection，2026-12-28 01:35）：用错误 DMAMUX 请求号（Request::Tim2Up）强制走 Timeout → streams_off=true dma_bits_off=true cr2_zero=true recovered=true。**仍未做**：中途取消（CSTART 中途清）、传输错误（TEIF）注入。
- DMA **中断模式**已实现并实机验证（m1.h743_spi3_dma_irq：8 次连续，irq_hits 0->8、数据一致、收尾后 NVIC 无挂起）；仍未做：DMA 双缓冲、FIFO burst 调优、其它外设的 DMA 中断路径。
- D-Cache 默认仍关闭；已在受控窗口内实机验证了 clean/invalidate 路径（见 §2），但「长时间开着
  D-Cache」需要 RTT 缓冲等非 DMA 路径的缓存维护，未做 → `NOT VERIFIED`。
- SPI1/2 与 USART/I2C 的 DMA 通路 `NOT VERIFIED`。
