# M3-4-A 审计：Driver 生态现状与 F405 真实硬件盘点

> 阶段：M3-4（Driver Ecosystem）· A 阶段（现状审计 + 真实硬件盘点）
> 审计基线：`6936063`（HEAD，2026-12-23；M3-4 之前的最后一个提交）
> 相关文件：[`driver-design.md`](driver-design.md)、[`board-design.md`](board-design.md)、
> [`m1-2-ownership-design.md`](m1-2-ownership-design.md)、[`m3-3-hal-maturity.md`](m3-3-hal-maturity.md)、
> 硬件测量记录 [`../evidence/f405-hardware-inventory-2026-12-23.md`](../evidence/f405-hardware-inventory-2026-12-23.md)

## 0. 结论摘要

1. **已有能力**（不需要重写）：`SharedSpiBus`/`SharedSpiDevice`、`SharedI2c`/`I2cDevice`、
   `CsSpiDevice`、`hal::lock::BusLock`（内核 `Mutex`，阻塞 + 优先级继承 + ISR 拒绝）、
   `hal::reclaim`（任务终止回收登记）、`hal::mock`、`hal::block`（M3-3 有界自旋 vs 任务阻塞）、
   Board 单一外设事实来源（`BOARD_PERIPHERALS`）、`Board::split()` 的 move-only 资源包装、
   `applications::DeviceSlot<T>` 一次性句柄交接、`drivers/official/jedec_id.rs` 唯一示例驱动。
2. **真实硬件盘点结论（本次实测）**：
   - MCU：`DBGMCU_IDCODE=0x10076413`（DEV_ID `0x413`）、`CPUID=0x410FC241`、**`FLASH_SIZE=0x0400`=1024 KiB** →
     STM32F405x**G**（1 MB Flash）；**封装/引脚数未确认**（见 §5.2：板上用到 `PD8`，与 `RG`（64 脚）命名冲突）。
   - Flash 内只有当前 KestrelOS 固件（`0x08000000..0x08040EBB`），其余全 `0xFF` → **无任何厂商固件/配置残留**，
     不能从旧固件反推板型或器件。
   - **板载"传感器"：0 个已确认**。I2C1 只探测过 `0x3C`（`NoAck`，见 `docs/evidence/f405-selftest-round3.log`），
     其余 127 个地址**从未探测**；SPI1 未接任何已知从设备（MISO 未被驱动，PA7–PA6 未短接）；USART1 无外部应答。
   - 仓库内**没有原理图、BOM、板型丝印记录**；`boards/kestrel_f405` 只登记已实测的引脚。
3. **因此（按任务书 §3.2）**：**首个真实驱动（M3-4-D）的器件选型暂停**，不进入编码。
   驱动型号必须来自真实硬件事实，不得按 Betaflight 常见配置推测。需要用户提供硬件事实（§6.3），
   或授权做只读总线枚举（§6.4）。
4. B（设计）/C（基础设施）**可以基于现有事实推进**（设备模型、总线语义、错误与恢复、生命周期），
   但其"首个设备"的落地与 D 阶段依赖第 3 条。

---

## 1. 审计范围与依据

| 范围 | 位置 |
| --- | --- |
| Driver 目录 | `drivers/mod.rs`、`drivers/official/jedec_id.rs`、`drivers/official/mod.rs`（`drivers/user/` 尚未创建） |
| HAL 总线/设备 | `src/hal/spi.rs`（`CsSpiDevice`/`SharedSpiBus`/`SharedSpiDevice`）、`src/hal/i2c.rs`（`SharedI2c`/`I2cDevice`）、`src/hal/lock.rs`（`BusLock`） |
| HAL 适配器（STM32F4） | `src/hal/stm32f4.rs`：`Spi`（L519）、`SpiDeviceCs`（L838）、`spi_device()`（L844）、`I2c`（L855）、`I2c::probe`（L932）、`I2c::transaction`（L959–1000）、`ExtiInput`（L2069） |
| 平台驱动 | `src/platform/stm32f4/{spi.rs,i2c.rs}`、`src/platform/stm32f4/uart.rs` |
| Board | `boards/kestrel_f405/{mod.rs,peripherals.rs,pins.rs,config.rs}` |
| Application | `applications/mod.rs`（`DeviceSlot`）、`applications/examples/my_led.rs` |
| 内核同步 | `src/kernel/sync.rs`（`Mutex` L602、`lock_timeout` L650、`release_mutexes_owned_by` L787） |
| 资源生命周期 | `src/hal/reclaim.rs`、`src/hal/pin.rs`、`src/kernel/port.rs`（`in_isr`） |
| 静态规则 | `run.sh` L172–193 的纯度检查（drivers/boards/applications） |
| 实机证据 | `docs/evidence/f405-selftest-round3.log`（64/64 @ `87e0f20`）、`docs/evidence/f405-hardware-inventory-2026-12-23.md`（本次盘点） |

---

## 2. 现有能力清单

状态口径：**实机 = 在真实 F405 上跑过断言**；**mock/QEMU = 只在仿真或 mock 上验证**。

| # | 能力 | 实现 | 验证状态 | 备注 |
| --- | --- | --- | --- | --- |
| 1 | SPI 主机总线（`SpiBus<u8>`/`<u16>`） | `hal::stm32f4::Spi`（`stm32f4.rs` L519+；平台 `platform/stm32f4/spi.rs`） | 实机：配置/发送通路、8/16 位帧、错误拒绝（`m7.spi_config`、`m2.spi_config_and_frames`） | 外设 DMA 数据面 `Err(Bus)`，**未验证**（M2 结论） |
| 2 | 片选设备（独占） | `hal::CsSpiDevice<B,CS,D>`（`spi.rs`）、`stm32f4::spi_device()`（L844，`GpioOutput` 片选 + `DwtDelay`） | 实机：SPI1 + PA4，`transactions=1 cs_asserts=1 cs_deasserts=1`，事务后 PA4 读回高（`m7.hal_stm32f4`） | 片选在事务内保持有效，出错也释放 |
| 3 | 共享 SPI 总线 | `SharedSpiBus<B>` + `SharedSpiDevice`（`spi.rs`，`BusLock` 整段持锁） | 实机：`m2.shared_bus_concurrency` — 两任务 16 次事务无交叉（`contention=5 lock_free=true good=16`） | 互斥点在"锁 + CS 窗口"同一临界段 |
| 4 | 共享 I2C 总线 | `SharedI2c<B>` + `I2cDevice`（固定 7 位地址，`i2c.rs`） | mock/QEMU：地址不匹配 `Err(Config)`、持锁；**实机仅两个地址均 NACK（无器件）** | 见 §3 Q4 关于 repeated START 的文档矛盾 |
| 5 | I2C 主机 + 组合事务 | `hal::stm32f4::I2c`；`write_read()`（L906）、`I2c::transaction` 合并相邻 `Write→Read` 为 repeated START（L965–1000）；`should_merge_write_read`（`i2c.rs` L129） | 实机：`m2.i2c_repeated_start_recover`（`wr_rd_nack=true merged_nack=true recover=true`） | 数据相位无真实从设备 → **NOT VERIFIED** |
| 6 | I2C 错误恢复 | `I2c::recover()`（`stm32f4.rs` L913；平台 `i2c.rs` L501 SWRST） | 实机：`m2_i2c recover=true`（无器件场景） | 仅独占句柄；`SharedI2c` **未暴露**（见 §4 P5） |
| 7 | 地址探测 | `I2c::probe(addr7) -> i2c::Probe`（`stm32f4.rs` L932） | 实机：`probe(0x3C)=NoAck` | 只有平台/HAL 方法，不是 trait 能力 |
| 8 | 总线锁 | `hal::lock::BusLock`（`lock.rs` L36；包 `kernel::sync::Mutex`） | 实机（经 #3）；mock：`SharedI2c` 持锁/释放 | 阻塞 + 优先级继承 + ISR 拒绝（`isr` 时 `fail_fast`）；**无超时** |
| 9 | 任务阻塞/有界自旋语义 | `hal::block::{wait_until, WaitMode}` | 实机：`hal.wait_semantics`（M3-3） | 供驱动等待用 |
| 10 | 资源占用与回收 | `hal::pin`（引脚/外设实例位图）、`hal::irq::Claim`、`hal::reclaim`（任务终止释放） | 实机：`m2.resource_lifecycle`、`hal.ownership` | 共享总线会 `disarm` 回收记录；事务中途任务被杀 → CS 可能保持有效（`reclaim.rs` 模块文档已如实标注） |
| 11 | mock 面 | `hal::mock::{MockPin, MockSpiBus, MockI2c, MockUart, MockDelay, MockDma, MockIrq}` | QEMU ARM + 实机（同一断言在两边都跑） | 回环总线，不是器件仿真 |
| 12 | Board 外设组织 | `boards/kestrel_f405/peripherals.rs`（`BOARD_PERIPHERALS` 单一事实来源）、`mod.rs`（`Board::claim/split`、`BoardResources`、5 个资源包装） | 实机：`board_driver board=true(kestrel-f405 …)`、`Board::claim` 二次拒绝 | **只有"外设"资源，没有"器件"资源**（§4 P1） |
| 13 | 应用句柄交接 | `applications::DeviceSlot<T>`（`put/take/lease` 各一次） | 实机：`--app` ran（`f405-app-board-my-led-m1_2-2026-12-22.log`） | 共享总线用 `lease()` 拿 `&'static` |
| 14 | 示例 Driver | `drivers/official/jedec_id.rs`（只依赖 `hal::SpiDevice`） | **mock only**（`board_driver` diag 明写 `mock bus, NOT a real device`） | 板上无真实 SPI Flash |
| 15 | 分层纯度检查 | `run.sh` L172–193 | QEMU/CI 每次 `--check` 跑 | grep 级（不是类型系统级） |

---

## 3. 任务书 §3.1 六个问题的回答

### Q1 当前共享总线是否真正支持多设备并发访问？

**结论：是——SPI 有实机证据；I2C 只在 mock 上证明。前提是单核 + 任务上下文。**

- 机制：`SharedSpiBus<B>` 用 `UnsafeCell<B>` + `BusLock`；`SharedSpiDevice::transaction`
  （`spi.rs` L318–372）把"取锁 → 拉 CS → 执行操作 → flush → 释放 CS → 解锁"放在**同一个临界段**内；
  `with_bus` 同样是整段持锁。`I2cDevice::transaction`（`i2c.rs` L110–131，持锁在 L122）整段持锁后转发给总线。
- 实机证据：`docs/evidence/f405-selftest-round3.log`
  `[diag] m2_concurrency published=true a=true b=true done1=true done2=true retired=true good=16 contention=5 lock_free=true ok=true`
  —— 两个真实任务、同一条 SPI1、16 次事务全部成功且**发生 5 次竞争**，事务后锁已释放。
- 边界（如实）：只有一个核；`BusLock` 依赖任务上下文（ISR 里 `fail_fast`）；SMP/AMP 未实现
  （`docs/architecture/multicore-constraints.md`）。
- 缺口：I2C 的并发**没有实机证据**（板上无器件，只有 mock 的 `m7.hal_stm32f4 shared_i2c=true`）；
  应用的 `my_led` 未使用共享总线（只有自测里在用）。

### Q2 总线锁的生命周期和所有权是否明确？

**结论：是，边界写得很清楚，但有两处"缺口"必须保留在文档里。**

- 所有权：`SharedSpiBus<B>`/`SharedI2c<B>` 拥有底层总线句柄（`new()` 里 `Tracked::disarm()`，见 `spi.rs` L217–227、`i2c.rs` L45–57）
  —— 创建它的任务退出**不会**把别人还在用的总线 deinit 掉。
- 生命周期：`LockGuard` 是 RAII（`lock.rs` L98–113（`Drop` 在 L109）），`Drop` 一定解锁；`SharedSpiDevice` 的 CS 窗口被锁守卫包住，
  任何提前返回/错误路径都会先释放 CS 再解锁（`spi.rs` L318–372 的 5/6 两步）。
- 阻塞：`BusLock::acquire()` 走 `Mutex::lock()`（`lock.rs` L75），**永久等待**（无超时）。
- 非递归：同任务重复加锁会 `fail_fast`（`with_bus` 闭包里再调同总线设备 → 直接停机，文档已警示 `i2c.rs` L31–33）。
- 缺口 1：**任务在事务中途被终止/删除** → 内核会代它释放 `Mutex`（`release_mutexes_owned_by`，`sync.rs` L787），
  但 **CS 引脚可能保持有效**（`reclaim.rs` 模块文档已如实标注："中间状态不保证（CS 可能保持有效）"）。
  这是 M3-4 需要评估的"错误恢复不破坏其他设备"风险点（§7 R3）。
- 缺口 2：**无锁超时**。`kernel::sync::Mutex::lock_timeout`（`sync.rs` L650）已存在，但 `BusLock` 未暴露；
  驱动拿不到"等锁超时"语义（§4 P3）。

### Q3 SPI 片选是否能够覆盖完整事务？

**结论：能——形态上有两种，语义都已实现并测过；唯一不覆盖的是"任务被杀"这一非正常路径。**

- `CsSpiDevice::transaction`（`spi.rs` L146–196）：`assert_cs` → 顺序执行 `Read/Write/Transfer/TransferInPlace/DelayNs`
  → 成功 `flush`（失败也尽力 `flush` 一次）→ `deassert_cs`（无论成败）；总线错误优先于 CS 释放错误。
- `SharedSpiDevice::transaction`：同上，且 CS 窗口在 `BusLock` 内（所以"CS 独占"不等于总线安全，互斥点是锁+CS 同一临界段）。
- 实机：`m7.hal_stm32f4` 在 SPI1 + PA4 上跑 `[Write(0x9F), DelayNs(2000), TransferInPlace(...)]`：
  `transactions=1 cs_asserts=1 cs_deasserts=1`，事务后 PA4 ODR 读回高。
- 未覆盖：无硬件 NSS、无 CS 建立/保持时间参数（只有 `Operation::DelayNs`）；任务被终止时 CS 可能仍有效（Q2 缺口 1）。

### Q4 I2C 是否支持完整的事务组合？

**结论：支持"相邻 `Write → Read` 合并为 repeated START"（实机寄存器级验证），但现有文档有一处**明确的矛盾**必须修。**

- 实现：`hal::stm32f4::I2c::transaction`（L965–1000）用 `should_merge_write_read` 把相邻 `Write→Read`
  合并为 `write_read()`（`START → addr(W) → wr → Sr → addr(R) → rd → STOP`）；其余每条操作独立 START…STOP。
- 实机：`m2_i2c wr_rd_nack=true merged_nack=true write_nack=true read_nack=true recover=true`（无器件的 NACK 场景）。
- **文档矛盾**：`src/hal/i2c.rs` 模块文档（L12–16）写着 "repeated START **不支持** … `transaction` 只是按顺序执行多条独立事务"
  —— 这是 M1.2 时代的状态，M2-03 之后 `SharedI2c` 委托给 `I2c::transaction`，实际上**是合并的**。
  `docs/architecture/m3-3-hal-maturity.md` 与 `STATUS.md` 仍沿用旧说法（M1.2 段）。**M3-4 必须把这几处口径统一**（不改行为，只改声明）。
- 其余边界：没有 10 位地址、没有 SMBus、没有超时配置（I2C 驱动内部是自旋上限）；
  `write_read` 的接收字节数上限/无 NACK 中止策略需在 B 阶段确认；`I2c::probe` 不是 trait 能力（驱动无法通用地"探测"）。

### Q5 Driver 是否能够在不依赖 STM32 的情况下编译？

**结论：可以（按纯度规则 + 现有示例），但"跨 MCU/ISA 复用"目前只有 grep 与 mock 支撑，没有独立的编译证据。**

- `drivers/official/jedec_id.rs` 只 `use crate::hal::{SpiDevice, SpiOperation}`；无 `platform::*`、无寄存器、无引脚。
- `run.sh` L173 对 `drivers/` 做机械检查（`platform::|stm32|qemu|0x400|0xE000|volatile|cortex_m`）。
- `drivers` 模块本身只在 `hal` feature 下编译（`src/lib.rs` L90–91），所以 QEMU ARM（无 STM32 平台）能编过它。
- **缺口**：RISC-V 构建（`--no-default-features`）不带 `hal` → **drivers 根本不参与编译**；
  没有"在另一个 MCU 平台的构建里编译 drivers"的证据行（M3-4-E 要求"Driver 不依赖具体 MCU 的独立性检查"）。
  建议 C 阶段加一个可重复检查（例如：给 RISC-V/QEMU 目标编 `hal`+`drivers`，或把驱动放进独立 crate 由 `cargo check` 验证）——具体方案留给 B。

### Q6 错误恢复是否会影响同一总线上的其他设备？

**结论：正常错误路径是"有界、局部、可恢复"的；但恢复能力**没有**接到底层共享总线 API，一条坏总线只能手动救。**

- SPI：单次字节传输失败时平台侧 `recover_error()`（`platform/stm32f4/spi.rs` L296–309：读 SR+DR 清 OVR、有界等 BSY=0）
  会清掉错误标志 → 后续设备不受"残留标志"影响；`SharedSpiDevice` 失败时还做一次尽力 `flush` 再释放 CS。
  但没有 `SpiBus` 级别的"复位本总线"入口（共享句柄拿不到 `force_deinit`）。
- I2C：`I2c::recover()` 是**独占句柄**上的方法（`stm32f4.rs` L913）；`SharedI2c`/`I2cDevice` **没有**恢复方法
  → 共享总线中某个设备把总线拉死时，驱动层无法自救。`recover()` 不含 9 个 SCL 脉冲的消死锁（平台文档已标注）。
- 一个设备的 NACK/超时**不会**影响其它设备的事务窗口（锁与 CS 都是每次事务重新获取/释放）；
  但"错误状态"是临时的、不持久的：**没有设备级错误状态/健康度/重试计数**（§4 P1/P4）。
- 实机证据只覆盖"NACK + recover"（无器件）；真实器件的错误恢复行为 **NOT VERIFIED**。

---

## 4. 架构问题清单（M3-4 需要处理的）

| 编号 | 问题 | 现状依据 | 严重度 | 建议处理阶段 |
| --- | --- | --- | --- | --- |
| P1 | **没有"设备（Device）"层**：Board 只暴露外设总线（`spi1`/`i2c1`），没有任何"板上某个器件 = 总线 + 地址/片选 + 中断 + 配置"的描述；设备身份、配置、初始化、错误状态、生命周期都没有承载者 | `boards/kestrel_f405/mod.rs` 的 `BoardResources`；`drivers/official/jedec_id.rs` 是自由函数 | 高 | B 设计、C 基础设施 |
| P2 | **中断/数据就绪无统一抽象**：`ExtiInput` 是 STM32F4 专属（`stm32f4.rs` L2069），generic 驱动无法表达 "DRDY 引脚 → 事件"；`hal::irq::Claim` 只是占用位图 | `hal/irq.rs`、`stm32f4.rs` L2069 | 中 | B 评估（D 中可选） |
| P3 | **总线锁无超时**：`BusLock::acquire` 永久等待；内核已有 `Mutex::lock_timeout` | `lock.rs` L75、`sync.rs` L650 | 中 | C |
| P4 | **无设备级错误状态/恢复策略**：错误只作为 `Result` 返回，没有"设备处于错误态 → 重新初始化/重置"的公开语义；`SharedI2c` 无 `recover()` | `i2c.rs`、`stm32f4.rs` L913 | 高（任务书 §6 要求"重新初始化或恢复策略"） | B 设计、C 基础设施 |
| P5 | **CS 在任务异常终止时可能保持有效**（事务中途被杀）：内核只回收 `Mutex` 与独占句柄登记，不回收"CS 电平" | `reclaim.rs` 模块文档明写；`SharedSpiDevice` 事务 | 中 | B/C 评估（是否在 C 增加"总线 panic 收尾"） |
| P6 | **文档与实现矛盾**：`hal/i2c.rs` L12–16 说 repeated START 不支持，实际 `stm32f4::I2c::transaction` 已合并 `Write→Read` | §3 Q4 | 中（证据口径） | C 一并修正（行为不变） |
| P7 | **无设备配置入口**：M3-1 只规整了**总线**配置（`UartConfig`/`SpiConfig`/`I2cConfig`）；设备协议配置（ODR、量程、滤波器）还没有归属约定 | `platform/config.rs`、`boards/kestrel_f405/peripherals.rs` | 中 | B 设计（明确"Board 描述连接、Driver 描述协议、Application 只给运行参数"） |
| P8 | **驱动测试只有 mock 回环**：`MockSpiBus` 是回环（发什么读什么），不能模拟"寄存器读回/WHO_AM_I"；没有寄存器映射测试桩 | `src/hal/mock.rs`、`selftest.rs` L2450–2470 | 中 | C（可选：一个最小 `RegisterMock` 设备桩） |
| P9 | **Driver 独立性检查是 grep 级**；RISC-V 构建不编译 drivers | §3 Q5 | 低 | C/E |
| P10 | **无总线枚举工具**：I2C 只有单地址 `probe`；无全地址扫描；SPI 无片选探测 | `stm32f4.rs` L932、`selftest.rs` `check_i2c` | 中（本阶段直接阻塞硬件盘点） | A 补测（需用户授权烧录诊断固件）或 C |
| P11 | 共享总线仅在自测中被使用，`applications/` 没有"多设备一总线"的示例 | `applications/examples/my_led.rs`（丢弃 spi1/i2c1） | 低 | F（文档/示例） |

---

## 5. 真实硬件清单（F405）

测量记录全文与原始输出：[`../evidence/f405-hardware-inventory-2026-12-23.md`](../evidence/f405-hardware-inventory-2026-12-23.md)

### 5.1 已确认（有测量或归档日志支撑）

| 项 | 事实 | 依据 |
| --- | --- | --- |
| MCU 家族 | `DBGMCU_IDCODE=0x10076413` → DEV_ID `0x413`（F405/F407/F415/F417 共用） | SWD 读 `0xE0042000`（2026-12-23） |
| 内核 | Cortex-M4 r0p1（`CPUID=0x410FC241`） | SWD 读 `0xE000ED00` |
| Flash | **1024 KiB**（`FLASH_SIZE=0x0400` KiB）→ STM32F405x**G** | SWD 读 `0x1FFF7A22`（2026-12-23） |
| UID | `28 00 21 00 11 50 33 4d 33 38 33 20` | SWD 读 `0x1FFF7A10` |
| Flash 内容 | 只有 KestrelOS 固件 `0x08000000..0x08040EBB`；其余（含 `0x080E0000..0x080FFFFF`）全 `0xFF`；**无厂商固件/配置残留** | Flash dump（SHA256 见证据文件） |
| 晶振 | HSE 8 MHz 起振并锁定到 168 MHz（PLL） | `f405-selftest-round3.log` `clock … hserdy=true pllrdy=true ok=true`；用户确认 8 MHz |
| 调试/控制台 | J-Link `1366:0101:000000123456`（SWD）+ RTT | `probe-rs list`、`src/rtt.rs` |
| I2C1 | PB6/PB7；上拉有效、空闲为高；**`probe(0x3C)=NoAck`**；总线空闲（SR1/SR2 干净） | `f405-selftest-round3.log` |
| SPI1 | PA5/PA6/PA7 + 软件片选 PA4；配置/发送通路 OK（5.25 MHz）；MISO 未被任何器件驱动（读回 `0x00`）；PA7–PA6 未短接 | 同上（`m7.spi_config`、`m2.spi_config_and_frames`） |
| USART1 | PA9/PA10；发送 OK；无外部设备应答（PA9–PA10 未短接，`wired=false`） | 同上 |
| 人机部件 | LED1 = PB12（低有效，Board 句柄读回高）；BUTTON = PD8（上拉输入，`is_high()` 可用）；LED2 = PB13（代码登记，**自测未单独断言**） | `boards/kestrel_f405/pins.rs`、`selftest.rs` L2433–2447 |

### 5.2 未确认（**不得推测，不得写进 Board/Driver**）

| 项 | 状态 | 影响 |
| --- | --- | --- |
| 板卡型号 / 丝印 / 原理图 / BOM | **仓库内无任何记录** | 无法知道板上焊了哪些器件 |
| **任何传感器型号**（IMU / 气压计 / 磁力计） | **0 个已确认**；I2C 只探测过 `0x3C`；SPI 无已知从设备 | **阻塞 M3-4-D 选型** |
| 器件地址 / 片选 / 中断引脚 | 无 | 同上 |
| I2C 总线上到底有没有器件 | **未知**（只探过 `0x3C`；其余 127 个地址未探） | 需 §6.4 的枚举 |
| 封装与引脚数 | `F405xG`（1 MB）；**但板上用到 `PD8`，而 `STM32F405RG`（LQFP64）没有 PD8** → "RG" 命名与事实可能不一致（可能是 100 脚 VG 等） | 影响 probe-rs 芯片名与内存布局假设；需芯片丝印确认 |
| 电源轨、上拉阻值、总线电容 | 未测量 | 影响总线速率上限 |
| 板载外设"当前固件占用" | `--app`（`my_led`）只用 PB12/PB13/PD8 + RTT；selftest 会临时占用 SPI1/I2C1/USART1/DMA2/EXTI/DWT，并把 SPI1 静态发布为共享总线后泄漏占用到复位 | 对驱动无阻塞（app 模式下外设空闲） |

---

## 6. 首个驱动选型依据

### 6.1 任务书要求

- 优先 I2C IMU，但**型号必须来自 A 阶段的实际硬件盘点**；
- 若实际板载更适合 SPI，可调整，但必须说明原因；
- **不得根据 Betaflight 常见配置推测实际硬件型号**；
- 无法确认器件 → **暂停选型并报告**。

### 6.2 结论：**暂停（BLOCKED）**

按 §5.2，**没有任何一个板载器件被确认存在**。此时选择"IMU 型号"或"SPI Flash 型号"都只能靠猜，违反 §3.2 的硬约束。
因此：

- **不进入 M3-4-D 编码**；
- 不向 `boards/kestrel_f405` 添加任何"器件"描述；
- 不写任何具体传感器驱动（包括"先写个通用 IMU 框架等硬件"——那会制造无硬件可验的抽象）。

### 6.3 需要用户提供的硬件事实（任一即可解锁选型）

1. **板卡型号/来源**（例如某型飞控板的全名、丝印照片、购买链接）；
2. **原理图 PDF 或 BOM**（哪怕只是"IMU 用什么、接哪个 SPI/I2C、CS/DRDY 是哪脚"）；
3. **芯片丝印照片**（主 MCU 的完整型号，例 `STM32F405VGT6`，用于确认封装与 Flash/RAM）；
4. **目视确认**：板上能看到哪些芯片（IMU/气压计/Flash 的丝印字样）；
5. 或者：**确认这块板上没有任何外部器件**（只有 MCU + LED + 按键）——那 D 阶段的"首个真实驱动"就需要改选型（例如外接模块）或延后。

### 6.4 可选的替代测量（需要用户授权烧录一段诊断固件）

如果用户手上也没有资料，可以授权我在 M3-4-A/补 做一次**只读总线枚举**（不改现有 64/64 行为，独立 feature/独立命令，日志入 `docs/evidence/`）：

- I2C1：`0x08..=0x77` 全地址 `probe`，打印所有 ACK 地址（以及 SCL/SDA 空闲电平、SR 状态）；
- 对 ACK 地址读 1 字节只读寄存器并打印（**只打印，不做型号断言**——型号确认仍需丝印/用户确认）；
- SPI1：只能对**已知的候选片选**做收发探测，需要用户告知 CS 候选脚（否则不猜）；
- 若用户手上有外接模块（例如 I2C IMU 模块），直接接上即可在枚举中看到地址。

> 注意：枚举结果的边界必须在文档里写清楚——"某个地址有 ACK"只证明总线上有设备，**不等于**知道型号。

---

## 7. 风险分析

| 编号 | 风险 | 影响 | 缓解 |
| --- | --- | --- | --- |
| R1 | 硬件事实长期不明 → M3-4-D 无法开始 | M3-4 停留在 B/C | 本报告 §6.3/§6.4 给出两条解锁路径；B/C 先做，不空等 |
| R2 | 为了让 D "看起来完成"而虚构器件/以 mock 冒充实机 | 违反任务书 §9.6–9.8；证据链失真 | 硬约束：D 的每个断言必须绑定真实日志；mock 断言在文档标 `NOT VERIFIED` |
| R3 | 任务在共享总线事务中途被杀 → CS 保持有效，同总线其他设备被拖死 | 多设备可靠性 | B 阶段评估"总线 panic/收尾"；C 阶段可加最小机制（例如事务结束后强制 CS 释放的 `Drop` 兜底不可行 → 改为文档约束 + 诊断计数）；`reclaim.rs` 已明写边界 |
| R4 | 共享 I2C 无 `recover()`，一个设备拉死总线就全挂 | 错误恢复不满足任务书 §6.7 | C：给 `SharedI2c` 暴露 `recover`（由锁保护）；B 明确语义 |
| R5 | I2C repeated START 的文档矛盾若不管，会导致"设计书说 A、代码做 B" | 证据口径失信 | C 统一改正（§4 P6），并在新文档引用 |
| R6 | 引入设备抽象时过度设计（大框架、动态注册、trait 对象） | 违反"不为了抽象而抽象" | B 阶段最小化：静态、泛型、无堆；以"第一个真实设备"驱动抽象，不预设框架 |
| R7 | 多设备并发只在 SPI 上有实机证据，I2C 无 | I2C 驱动可靠性 | D/E 若选 I2C，必须补：多设备（若硬件存在）或"错误隔离"的实机断言；否则如实标 `NOT VERIFIED` |
| R8 | 封装/型号未确认（`RG` vs `VG`）导致 probe-rs 芯片名、内存布局假设有偏差 | 烧录/内存布局风险 | 用户确认丝印后修正 `docs/hardware-validation.md` 与 `hw.sh --chip f405` 的说明（当前 1 MB/128 KB 已按 `F405xG` 实测可用） |
| R9 | Flash 已被整片擦除（本次实测）→ 以后无法再从旧固件找回板型信息 | 不可逆 | 已记录到硬件盘点；后续以丝印/原理图/用户提供为准 |

---

## 8. 建议实施方案（B–F，依赖真实硬件事实）

> 顺序与任务书一致；每阶段独立提交。

### M3-4-B 设计（`docs/architecture/m3-4-driver-design.md`）

必须回答/定稿，且**不预先引入复杂框架**：

1. **Device 模型**：设备身份（名称/类型/总线/地址或片选/可选 IRQ）、配置归属（Board 描述连接；Driver 描述协议参数；HAL 描述总线时序；App 只给运行参数）、
   初始化接口（`probe/identify` → `init(cfg)` → `read/write`）、错误状态、生命周期（`new`/`Drop`/重新初始化）。
   形态建议：**编译期静态**，泛型 + `&'static` 共享总线 + `DeviceSlot` 风格移交；不引入 trait 对象、不引入堆。
2. **Bus 语义**：事务边界、错误传播、超时（锁超时 P3、传输超时已有）、恢复（P4，`SharedI2c::recover`）。
3. **多设备**：CS 覆盖完整事务（已有）、I2C 地址与组合事务（已有，需统一文档）、错误隔离。
4. **配置入口**：延续 M3-1，避免"改一个设备要动多个文件"。
5. **扩展空间**：保留 SMP/AMP（不实现）；Driver API 不扩散单核假设（例如不把"当前任务"概念写进 Driver）。
6. **不重复包装已有 HAL**：明确列出"不再包装"的清单（`CsSpiDevice`/`SharedSpiBus`/`SharedI2c`/`BusLock`/`WaitMode`）。

交付后等审查，再进 C。

### M3-4-C 基础设施（按 B 定稿）

候选工作项（以 B 的决定为准，逐项可独立验证）：

- C1：`BusLock` 超时入口（复用 `Mutex::lock_timeout`）+ 事务级超时传播；
- C2：设备错误状态/恢复 API（`SharedI2c::recover`、设备 `recover()` 语义）；
- C3：Board 的"器件描述"最小形态（只描述**已确认存在**的器件；**当前为空**，不得编造）；
- C4：驱动测试桩（寄存器映射 mock，比回环总线更接近真实器件）；
- C5：文档矛盾修正（P6）；
- C6：Driver 独立性检查（P9，例如 RISC-V/QEMU 构建也编译 drivers 并 `cargo check`）。

### M3-4-D 首个真实驱动（**BLOCKED**）

前置条件：§6.3 或 §6.4 给出真实器件型号与接线；若用户选择"板上无外部器件"，需重新决定选型或延后。

### M3-4-E 验证与实机验收

- 编译：F405 release + 相关 feature 组合 + 驱动独立性检查 + 无新依赖；
- 功能：ID、初始化、真实数据读取、解析、通信失败/超时、重新初始化（全部要真实日志）；
- 总线：多设备不交叉、CS 时序（若 SPI）、I2C 事务边界、错误恢复不破坏其他设备；
- 回归：F405 selftest 64/64、QEMU ARM 45/45、QEMU RISC-V 35/35、IWDG 正向 + 独立负向、DMA 生命周期。

### M3-4-F 文档收尾

更新本文件、设计书、`docs/architecture/` 相关文档、`CHANGELOG.md`、`docs/evidence/results.jsonl`、`STATUS.md`。

---

## 9. 本次审计验证了什么 / 没验证什么

- 验证（本次）：SWD 只读寄存器 4 项（IDCODE/CPUID/FLASH_SIZE/UID）；Flash 全片读取与串扫描（917 504 + 131 072 字节，SHA256 记录在证据文件）；
  代码走查（§1 列表全部读过源码）；对既有实机日志的引用核对（`f405-selftest-round3.log` 64/64 @ `87e0f20`）。
- 未验证（如实）：I2C 全地址枚举、SPI 器件探测、物理外观检查、原理图/BOM、电源与上拉、真实器件通信、
  `SharedI2c` 实机并发、I2C 数据相位、SPI 外设 DMA 数据面。
- 本次**未修改任何可执行代码**：A 阶段只有文档（本文件 + 硬件盘点证据文件）。
