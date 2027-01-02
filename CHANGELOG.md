# Changelog（正式版本变更历史）

本文件只记录**已发布版本**的变更（Keep a Changelog 风格）。已发布版本打 git tag；未发布的变更累积在
`[Unreleased]`。正式发布时：把 `[Unreleased]` 改名为 `## [x.y.z] - YYYY-MM-DD`、打 tag、同步 `Cargo.toml` 的 `version` 与 `STATUS.md` §1。

**当前发布**：`1.0.0` —— 「KestrelOS-SKYWARD 红隼RTOS-1.0-天际」（2026-12-28，tag `v1.0-skyward`，分支 `KestrelOS1.0-SKYWARD`）。

- 当前测试基线/完成度：见 [`STATUS.md`](STATUS.md)（唯一权威入口）。
- 路线图与未完成项：见 [`docs/development-roadmap.md`](docs/development-roadmap.md)。
- 缺陷与修复过程：见 [`docs/known-issues.md`](docs/known-issues.md)。

## [Unreleased]

> 累积未发布变更。`main` @ `807e7b7`（2027-01-02）。版本号仍为 `1.0.0`；发布时按本文件顶部规则改名、打 tag、同步 `Cargo.toml` 与 `STATUS.md` §1。

### Added — KestrelOS OSAL Adapter（O2）+ Conformance 装配固件

- **OSAL Adapter（`middleware/Kestrelos-adapter/`）**：新增独立 lib crate `kestrelos-adapter`（`#![no_std]`，无动态内存），
  **依赖 `kestrel-osal`（契约）与 `kestrel`（OS lib）**，实现 OSAL 全部 8 个子 trait（`CapabilityOps`/`TaskOps`/
  `TimeOps`/`SyncOps`/`IpcOps`/`CriticalOps`/`MemoryOps`/`DiagnosticsOps`），并提供编译期 `const` 断言证明
  `KestrelAdapter` 是 `kestrel_osal::Osal`。模块：`adapter`（唯一实例 + 能力声明 + `CriticalOps` + `conformance_audit()`）、
  `resources`（句柄表：槽位 + generation，静态内核对象池，临界区保护）、`task`（入口跳板 + 内核下标反查）、
  `time`（u64 微秒扩展 + 回绕吸收 + 超时换算）、`sync`、`ipc`、`memory`、`diagnostics`。
- **依赖方向（无循环依赖）**：根 package（`KestrelOS`，lib `kestrel`）**移除** `kestrel-osal` 依赖、未加 `osal` feature、
  `src/lib.rs` 不挂载 Adapter ⇒ OS 不依赖 OSAL；Adapter 单向依赖 OS + OSAL；根 crate 不再反向依赖 Adapter。
- **能力声明**：MANDATORY（TASK / TIME_MONOTONIC / TIME_DELAY / CRITICAL / DIAG_LOG）+ TASK_EXTERNAL_DELETE、
  TASK_PRIORITY_SET、MUTEX、MUTEX_PRIORITY_INHERITANCE、SEMAPHORE、EVENT、IPC、IPC_FROM_ISR、IPC_CLOSE、
  DIAG_TASKS、DIAG_INTERNAL_TASKS、ATOMIC_U64（按 `cfg!(target_has_atomic = "64")` 如实上报）；
  **不声明** MEMORY（无堆）、IPC_DELETE（内核队列只能 close）、ISR_CONTEXT_DETECT（RISC-V 端口未注册上下文钩子）。
  依赖闭合由编译期 `const` 断言 + `Capabilities::DEPENDENCIES` 机械检查。
- **IPC 静态类型槽**：消息首字 = 有效载荷字节长度，载荷从第 2 字按小端紧排（容量 = `WORDS*4 - 4`）；
  档位 `CAP∈{1,4,8}` × `WORDS∈{2,4,8,16}`（载荷 4/12/28/60 B），每档 1 个静态 `Queue`，共 12 个对象；
  `slot_bytes`/`capacity` 向上取整并由 `queue_slot_bytes`/`queue_capacity` 报告；超上限 → `InvalidParameter`；
  `queue_delete` → `NotSupported`。
- **Conformance 装配固件（`middleware/Kestrelos-adapter/conformance/`）**：package `kestrelos-adapter-conformance`，
  两个固件入口（`osal-conformance-arm` / `osal-conformance-riscv`）+ `build.rs`（memory.x / device.x）；
  在任务上下文跑 `conformance::audit` 与 73 项功能检查（能力、Task、Mutex/Semaphore/Event、IPC、Time、Memory、
  Critical、Diagnostics），用退出码报告结果（0 = PASS）。说明文档 `conformance/README.md`。
- **证据（`middleware/Kestrelos-adapter/evidence/`，绑定 `807e7b7`）**：
  - 构建矩阵 `summary.txt` + 6 份日志：根 crate `cargo check`（ARM debug/release、RISC-V）rc=0；
    Adapter 独立 crate（`arm-qemu` / `riscv-qemu`）rc=0；OSAL 宿主机测试 **34/34**（23 单元 + 11 契约）；
  - **QEMU ARM（mps2-an386）**：`audit checked=7 failed=0`、`SUMMARY passed=73 total=73`、`RESULT PASS`、退出码 0；
  - **QEMU RISC-V（virt）**：同上 73/73 PASS、退出码 0。

### Fixed — 实跑发现的问题

- **`queue_close` 后的接收语义**：内核 `try_receive` 允许关闭后继续取走缓冲内残留消息，与 OSAL 契约
  "关闭后收发都返回 `Closed`" 不一致 ⇒ Adapter 在 `queue_send`/`queue_try_send`/`queue_receive`/
  `queue_try_receive` 入口显式判 `is_closed()` 并返回 `Closed`（`middleware/Kestrelos-adapter/src/ipc.rs`）。
- **OSAL P0/P1 契约修复（已在 `main`，`b2fb88e` / `f5e92ba`）**：`MemBlock::from_raw_parts` 改 `unsafe fn`；
  `mutex_unlock` 在 ISR 返回 `WrongContext`；超时改为"等待预算"语义（向上取整、亚微秒不截断、`to_ticks` 返回
  `Result<Option<u32>, OsalError>`）；新增 `Capabilities::IPC_DELETE`、`Capabilities::DEPENDENCIES`、
  `dependency_violations()`、审计的依赖闭合检查、`DIAG_INTERNAL_TASKS` 文档修正、`CONTRACT_MINOR` 0→1。

### Known limits（如实标注，未验证项）

- Adapter **仅在 QEMU ARM 与 QEMU RISC-V 实跑**；F405 / F407 / H743 **实机未跑**（`NOT VERIFIED`）。
- `ISR_CONTEXT_DETECT` 未声明 ⇒ `CriticalOps::in_isr()` 恒 `false`（契约要求）；Adapter 内部 `WrongContext`
  判定走内核钩子，在 RISC-V 上退化为不判定（ISR 中误调阻塞 API 不会被识别）。
- 同步对象/队列槽位**一次性**（内核无删除接口），用尽返回 `ResourceExhausted`；`reset_stats` 只能清
  Adapter 自己的时间倒退计数（内核计数器无清零接口）。
- 优先级继承的时序、超时精度、tick 回绕等**未被自动化断言**覆盖（属于集成测试/实机自测范畴）。
- 装配固件为绕开 RISC-V **debug** 构建的栈溢出，把 OSAL 子任务栈请求提到 4 KiB 档、检查任务栈 8 KiB，
  并在该 crate 设 `[profile.dev] opt-level = 1`；这反映的事实是：Middleware 在 RISC-V debug 构建上
  应给出足够的 `stack_bytes`（或构建时开优化）。

## [1.0.0] - 2026-12-28 · KestrelOS-SKYWARD 红隼RTOS-1.0-天际

- **KestrelOS-SKYWARD 红隼RTOS-1.0-天际 正式发布（2026-12-28，tag `v1.0-skyward`，分支 `KestrelOS1.0-SKYWARD`，版本 `1.0.0`）**：首个正式发布版本。`Cargo.toml` / `Cargo.lock` 版本号 `0.1.0` → `1.0.0`（`ec5f0e8`）；`[Unreleased]` 收编为 `[1.0.0] - 2026-12-28`；`STATUS.md` §1 同步版本 / 分支 / tag 口径。发布内容 = 1.0 收尾 P0–P6 + W25N01GV 实机读写 + Flight Readiness M1 + RT-02 / RT-02.4 实时性专项。**验收快照（H743 实机 @ `85eb8d8`，64 MHz，无 Cache，非 rt-profile 构建）**：默认 selftest **94/94**、`m1-selftest` **122/122**、`m1-soak` **123/123**（`err_permille=0 lost_sync=0 non_monotonic=0`）、`rt-profile` **120/120**、QEMU ARM **68/68**、QEMU RISC-V **36/36**；SysTick ISR 最长 **44 µs**、最长关中断 **13 µs**、1 kHz Tick 抖动 **±3 µs**、Tickless 误差 **0‰**。**已知限制（不掩饰）**：H7 400 MHz VOS0 未实现（板级 `CLOCK=400MHz` 会回退 64 MHz；64 MHz 测量/回归用 `h743-clk64` feature 覆盖）；F407/F405 仅编译（实机 `NOT VERIFIED`，板未接线）；任务销毁 `exit_current` 关中断约 62 µs；D-Cache 默认不开。
- **RT-02.4 内核实时性专项优化（2026-12-28，`85eb8d8`，H743 实机，验收全部达标）**：
  - 验收（H743 实机 64 MHz、无 Cache、非 rt-profile 的 `m1-selftest` 构建）：SysTick ISR 最长 57 → **44 µs**（目标 <50）；最长关中断 16.6 → **13.3 µs**（<15）；1 kHz Tick 抖动 **±3 µs**（±5）；Tickless 误差 **0‰**（≤5‰）；新增两项独立基准：纯 ISR→任务唤醒 **56 µs**、请求 API 往返 **130/133/167 µs**。`tick_load` max 4303 → 3343 cycles；`m1-rt` 关中断 max 1076 → 665 cycles；高优先级响应 max 4356 → 3222 cycles。
  - 改动：`sched::on_tick` 四阶段化（临界区外扫描、临界区内只改状态并重新判据）；`READY` / `TIMED_MASK` / `MUTEX_WAIT_MASK` / `ELEVATED_MASK` / `CRITICAL_DEPTH` / `SWITCH_PENDING` / `tickstat` / `hires::SEQ` 等单写者状态改普通读改写（去掉热路径 `ldrex/strex`）；就绪优先级索引（`READY_PRIO`，"非空字位图" + 位掩码，`highest_ready_priority()` O(1)）；`pick_next` 先取最高优先级；`next_wakeup` 走 `EARLIEST_TIMEOUT` 保守下界快路；切换路径在无特权 / 无护栏 / 无动态区域时跳过 MPU 维护、不再每拍强制 `CONTROL.FPCA`；`rtprof` 记录去原子（单写者纪律，一次 record ≈130→20 cycles）。
  - 并发审计（`docs/architecture/rt-02.4-audit.md`）：修复 `EARLIEST_TIMEOUT` 每拍清 0 导致的丢唤醒；修复 `recompute_effective_priorities` 快速路径下改优先级不生效；给出不变式 I1–I7。
  - 独立项 A′（取指公共成本）：`FLASH_ACR` 复位默认 `0x37`（`LATENCY=7` / `WRHIGHFREQ=3` / 预取关，按 400 MHz 预留）→ 按实际 64 MHz 改为 `LATENCY=2` / `WRHIGHFREQ=1` / `PRFTEN=1`（RM0433 最小合法值，平台 init 自动生效）：受控 A/B `tick_total` avg −24%、`tick_load` max −25%。
  - 测试：默认 94/94、`m1-selftest` 122/122、`m1-soak` 123/123、`rt-profile` 120/120、QEMU ARM 68/68、RISC-V 36/36、F407/F405 编译 rc=0；证据 `docs/evidence/h743-rt02-*.log`、`qemu-*-selftest-rt02-20261228.log`。文档 `docs/architecture/rt-02-optimization.md` §9–§14、`rt-02.4-audit.md`。
- **RT-02 实时路径剖析（第一阶段，2026-12-28，`34ef360`）**：新增 `src/kernel/rtprof.rs`（内核分段周期剖析：tick / 调度 / 上下文切换 / 临界区 / 各 IPC 操作，min/avg/p50/p99/max）、`src/selftest/rt02_tests.rs` 微基准与报表、`scripts/rt02-measure.sh`（一条命令构建 + 测量 + 归档）、`docs/architecture/rt-02-profile.md` 与 `rt-02-optimization.md` §1–§8。基线日志 `docs/evidence/h743-rt02-profile-baseline-20261228-0414.log`、`h743-rt02-p0-profile-20261228-0432.log`、`h743-rt02-p1-profile-20261228-0447.log`。第一阶段只审查 + 测量 + 记录基线，默认行为不变（`rt-profile` 仅测量构建开启）。
- **Flight Readiness M1 内核增强 + TIMER-PWM 收尾（2026-12-27/28，`6853ec7`，H743 实机）**：M1-1 DMA/Cache 一致性（`platform::stm32h743::cache` clean/invalidate、`hal::stm32h743::dma_buffer`、SPI v2 全双工 DMA、MPU Non-Cacheable 路线实机验证）；M1-2 高精度时间（`kernel::hires` + SysTick 快照、tickless 相位修复：75 s soak `err_permille` 10 → 0）；M1-3 实时调度与中断测量（`m1-rt`：关中断、高优先级响应、TIP 有界、10 kHz ISR 压力无丢失唤醒）；M1-4 故障处理（`arch::armv7m::fault` 现场记录 + Bus/Usage/Hard 注入、`kernel::health` 心跳、H743 IWDG1 实机）；M1-5 内存管理（栈告警 90%、水位报告、`scripts/mem-report.py`）；M1-6 设备生命周期（`hal::device` DeviceMonitor 接入 W25N01GV）；TIMER-PWM 收尾（PWM / 输入捕获 / 编码器 / 单脉冲 / DMA 更新 / IRQ 通路）。验证：H743 默认 selftest 94/94、`m1-selftest` 117/117、`m1-soak` 118/118、QEMU ARM 68/68；F407/F405 编译通过、实机 `NOT VERIFIED`（板未接线）。文档 `docs/architecture/flight-readiness-m1-*.md`、`timer-pwm-*.md`。

- **W25N01GV（SPI NAND）驱动 + 实机读写（2026-12-26，分支 `release/1.0-completion`，**H743 实机 PASS**）**：
  - 新增 `src/storage/spi_nand.rs`（`storage-nand` feature）：Winbond W25N01GV 真实器件驱动。几何 2048 B 页 + 64 B spare / 64 页每块 / 1024 块（128 MiB）、片上 ECC；命令字与寄存器号对齐 Linux `spi-nand`（`winbond.c` + `spinand.h`）：`0x9F` READ ID、`0x0F/0x1F` GET/SET FEATURE（0xB0 配置、0xC0 状态）、`0x06` 写使能、`0x13` 页读入 cache、`0x03` 从 cache 读、`0x02/0x84` 编程装载、`0x10` 编程执行、`0xD8` 块擦除；状态位 BUSY/WEL/ERASE_FAIL/PROGRAM_FAIL/ECC(bit5:4)→`EccStatus`；`is_bad_block` 只作提示。
  - 板级 `boards/XHH743`：按用户确认的板级资源登记 SPI3 —— `SPI_SCK=PC10`、`SPI_SDI(MISO)=PC11`、`SPI_SDO(MOSI)=PB2`、`FLASH_CS=PA15`（软件片选，低有效）；新增 `Spi3Resource`（`into_bus/into_parts/into_device/into_device_default`），默认模式 0 / 8 MHz、片选初始高。
  - 新增 `applications/examples/nand_file_app.rs`（`app` + `app-nand` + `board-xh-h743` + `storage-nand`）：复位 → 读 JEDEC ID → 读配置/状态 → 找块 → 擦块 → 写一条自描述「文件记录」（magic + `hello.txt` + 长度 + CRC32 + 正文，页内 512 B，spare 标记写在 spare 第 0 组 2..6 字节（ECC 可用区））→ 读回校验并打印正文。
  - **实机结果（RTT）**：`JEDEC ID = EF AA 21`、`0xB0=18`（ECC 使能）、擦/编程后 `0xC0=00`、读回 `ECC 状态 = Clean`、`CRC32=2015CDE5` 一致、正文回读逐字节一致 → 在 **500 kHz** 与 **8 MHz** 两档都 `RESULT: PASS`。日志 `docs/evidence/h743-nand-w25n01gv-rw-8mhz-20261226-192501.log`、`...-rw-20261226-192427.log`。
  - **顺带修掉两个平台层真 bug（影响所有 H7 SPI，不只这颗芯片）**：
    1. `src/platform/stm32h743/spi.rs`：软件 NSS 主模式下没有置 `CR1.SSI`（内部 NSS 电平），硬件把 NSS 当被拉低后自动清掉 `CFG2.MASTER`，导致每帧等 `TXP/RXP` 超时（实机表现为 SPI 完全不通、`CR1=0`）。修后 `CR1=0x1001`、`CFG2=0x04400000`。
    2. `src/platform/stm32h743/pinmux.rs`：原来把 SPI 复用功能号当成「每实例一个 AF」。实际**按引脚不同**：SPI3 的 SCK(PC10)/MISO(PC11)=AF6，而 **MOSI(PB2/PB5)=AF7**、MOSI(PC12)=AF6。`af_for_spi` 改为返回每引脚 `(sck_af, miso_af, mosi_af)`；同时补登记此前漏掉的 `PB2 = SPI3_MOSI`（依据 ST `STM32_open_pin_data` 的 `STM32H743IITx.xml` 与 H743 数据手册复用表）。实机证据：PB2 按 AF6 时芯片完全不应答，改 AF7 后立刻读到 `EF AA 21`。
  - **芯片行为细节（写进驱动文档，避免踩坑）**：片上 ECC 打开后 spare 的每 16 字节组第 0..2 字节（ECC 状态）与第 8..16 字节（ECC 校验码）被芯片占用（Linux `w25m02gv_ooblayout`：free = 每组 offset 2 / 长度 6）。最初把元数据写在 spare 末尾，读回是 `00 00 00 00`；改写到 `spare[2..6]` 后正确读回 `4B 46 31 30`。
  - **如实限制**：这条「文件」是**单文件记录**，不是通用文件系统（VFS/LittleFS/FAT32 需要先把 `storage::nand` 的 FTL 做成几何可参数化，现在写死 512 B 页 / 32 页每块）；未验证更高 SPI 频率、Quad 模式、全片坏块扫描、掉电一致性。

  - **P2 外设补齐（PWM / ADC / RTC）**：F4/H7 的 `platform/*/timer.rs` 增 `Channel` + PWM 模式 1（`configure_pwm/set_duty_permille`），HAL 增 `PwmChannel`（`embedded_hal::pwm::SetDutyCycle`，千分比）；新增 `platform/stm32f{4,743}/adc.rs`（F4 ADC v1 与 H7 新 ADC 同步时钟）+ HAL `Adc1`；新增 `platform/stm32f{4,743}/rtc.rs`（RTC v2 BCD 日历，LSI/LSE，`PRER` 32768 分频）+ HAL `Rtc`；`hal::pin::PeripheralKind` 增 `Adc`/`Rtc`（位图 4→6 类）、`HalError` 实现 `embedded_hal::pwm::Error`；F4 rcc 增 `Adc1/2/3`、H7 rcc 增 `Adc1/Adc2`。全部 **COMPILE PASS + NOT VERIFIED**，限制见 `docs/architecture/stm32-peripherals-p2-20261226.md`。

- **KestrelOS 1.0 收尾工程（2026-12-26，分支 `release/1.0-completion`）**：按《KestrelOS 1.0 最终完善工程任务书》分阶段推进。
  - **P0 审计**（`69610ea`）：`docs/architecture/audit.md`（仓库状态/分层清单/feature 消费者/依赖/纯度/重复与占位/结论）、`docs/architecture/support-matrix.md`（1.0 统一支持矩阵，状态词按任务书 §八）、重写 `STATUS.md` 为 1.0 口径；修事实错误（删死 feature `storage-selftest-nor`、改 `storage-nor` 注释为 `littlefs-rust-core`）。
  - **P1 Kernel 1.0 完整性报告**：`docs/architecture/kernel-1.0-report.md`（K1–K17 逐项 COMPLETE/PARTIAL/DEFERRED/NOT_REQUIRED、任务书 §三 五个子域核对、KI 逐项定级、不声称清单）；修 `docs/known-issues.md` §1 KI-003 过期状态（源码早已是始终生效的 `fail_fast`，指向 §2 已修复条目）。
  - **P3 组件复核 + embedded-io 报告**：新增 `docs/architecture/embedded-io-report.md`（改前/改后对照、五个 `embedded_io` trait 在 F4 `Serial` / H7 `Serial` / `MockUart` 的实现位置与语义约定、不引入 `embedded-io-async` 的理由、验证矩阵、遗留）；`docs/dependency-selection.md` 追加 §6「1.0 P3 复核」表（11 个候选组件逐项给出维护状态/许可证/no_std/结论；`bitflags` 与 `static_cell` 判**未采用**并说明理由；确认 kernel 机制不被替换、无 `alloc`）。未新增依赖、未改内核。
  - **P4 存储 + VFS 文档**：新增 `docs/architecture/vfs-usage.md`（路径语法 `<挂载点>:<卷内绝对路径>`、容量常量 `MAX_MOUNTS=4/MAX_OPEN_FILES=8/MAX_PATH=96/MAX_NAME=32`、`VfsError` 全部变体、与 `src/selftest_storage.rs::vfs_ok` 同构的可编译示例、API 速查、锁与生命周期、引擎能力表（`LittleFs` 全支持；`FatFs` rename→`Unsupported`、非 0 truncate→`Unsupported`、capacity 返回 `(total,0)`）、6 条限制）；架构文档 `storage-design.md` 已在 Task 4 提供。
  - **P5 精简与独立接入**：删除死 feature `storage-selftest-nor`（P0 已删并验证）；`examples/standalone-app` 只以 path 依赖引用本仓库公开 API，debug/release 均编译通过（组合 14 / R07）；`README.md` 增「KestrelOS 1.0 说明」小节、H743 外设说明与 `storage/` 目录树。
  - **P6 全目标编译验收**：重写 `docs/compile-matrix.md`（D00 默认 feature + 01–15 调试组合 + R01–R07 release 组合 + 静态检查口径）；23 组日志全部重跑写入 `docs/evidence/compile-logs/`（含 `SUMMARY.txt`），**全部 rc=0**；仅有 unused 类警告，未删除任何预留结构。验证口径为 `cargo check`（COMPILE PASS），**不等于硬件验证**，全部实机项仍为 `NOT VERIFIED`。

- **STM32H743 DMA（DMA1/DMA2 + DMAMUX1，2026-12-26，工作树；编译验收，NOT VERIFIED）**：从 ST HAL `stm32h7xx_hal_dma.h` 取到权威 `DMA_REQUEST_*` 表（`MEM2MEM=0`、`TIM2_CH1=18`、`I2C1_RX/TX=33/34`、`SPI1_RX/TX=37/38`、`USART1_RX/TX=41/42` 等）后实现 `platform/stm32h743/dma.rs`（`Controller`/`Stream`/`Request`、`SXCR` 位域、`LISR/HISR` 每 stream 6 位标志、DMAMUX1 `CCxCR.DMAREQ_ID`（通道 0..7=DMA1、8..15=DMA2）、`mem2mem` 阻塞拷贝、`start_periph` 配置入口、`in_dtcm`）与 `hal/stm32h743/dma.rs`（`DmaMem2Mem` 实现 `hal::dma::MemCopy`，`ownership` 增 `release_mem_dma`）。**限制**：仅内存到内存（无中断/双缓冲/burst/外设 DMA——`Serial`/`Spi` 仍轮询）；**DMA 访问不到 DTCM**，而本仓库主 RAM 就在 DTCM，`mem2mem` 先查 `in_dtcm` 拒绝（无 AXI SRAM 段，所以 H7 上没有可跑的 DMA 自测）；全部 `NOT VERIFIED`。验证：组合 08/09/11/13/14 **rc=0**（日志同名覆盖）。文档：新增 `docs/architecture/stm32h743-dma-20261226.md`，同步支持矩阵/执行状态。

- **STM32H743 外设第三批：EXTI + IWDG1 + IrqLine/ExtiInput（2026-12-26，工作树；编译验收，全部 NOT VERIFIED）**：新增 `platform/stm32h743/exti.rs`（**H7 的 EXTI 寄存器块与 F4 完全不同**：`RTSR1+0x00`/`FTSR1+0x04`/`SWIER1+0x08`/`IMR1+0x80`/`PR1+0x88`，基址 0x5800_0000；SYSCFG 0x5800_0400 `EXTICR` 0=A..10=K；只做线 0..15，不写 `D3PMR1/D3PCR1`）与 `platform/stm32h743/iwdg.rs`（IWDG1 @0x5800_4800；复位原因走 **`RCC_RSR`** @0x5802_44D0，`RMVF`=16、`IWDG1RSTF`=26，与 F4 的 `RCC_CSR` 位号不同）；新增 `hal/stm32h743/irq.rs`（`IrqLine` + `ExtiInput` + `exti_clear_pending`，复用 `arch::armv7m::irq`/`nvic` 与 `hal::irq::Claim`）并导出。顺手修 F4 `Prescaler::Div8.divisor()`（2→8，只影响 `timeout_ms()` 换算）。**未做**：H7 DMA（缺 RM0433 的 DMAMUX1 请求号表，不猜）、ADC/RTC/PWM、IWDG2、窗口模式；`iwdg_test` 仍为 F4 专用（H7 无 IWDG 自测）。验证：组合 05/06（F4 复跑）+ 08/09/11/13/14 **rc=0**（日志同名覆盖），其它 H7 组合沿用同日结果。文档：新增 `docs/architecture/stm32h743-exti-iwdg-20261226.md`，同步 `f4-h7-support-matrix.md`、`execution-status.md`。

- **STM32H743 外设第二批：USART/UART + SPI + TIM + Clock（2026-12-26，工作树；编译验收，全部 NOT VERIFIED）**：在 H7 已有 GPIO/I2C 之上补齐四类外设，寄存器事实核对自 ST CMSIS `stm32h743xx.h`（SPI v2 的 `CFG1/CFG2/SR/IFCR/TXDR(+0x20)/RXDR(+0x30)`、`USART_ISR` 的 `RXNE_RXFNE=5`/`TXE_TXFNF=7`/`TEACK=21`/`REACK=22`）与 libopencm3 `stm32/h7/memorymap.h`（实例基址）、ST HAL `stm32h7xx_hal_rcc_ex.h`（内核时钟选择器取值）。新增 `platform/stm32h743/{uart,spi,timer}.rs`、`hal/stm32h743/{serial,spi,timer}.rs`，扩展 `pinmux`（USART/UART + SPI 的引脚/AF 校验表）、`rcc`（`Tim2..Tim5`）、`clock`（`timer_clocks()` 读 `D2CFGR`），`hal/stm32h743/mod.rs` 导出 `Serial`/`Spi`/`SpiDeviceCs`/`spi_device`/`HardwareTimer`/`Stm32h743Clock`。**能力与限制（不掩饰）**：串口仅轮询（无中断/DMA/环缓冲，`embedded_io::Read` 为有界自旋，帧格式表外组合返回 `Config`）；SPI 仅主机轮询全双工（无 DMA/中断/CRC/回环/硬件 NSS，v2 无 `BSY` 故 `flush()` 只查错误标志，**SPI6 主动拒绝**——`D3CCIPR.SPI6SEL` 未建模）；SPI1/2/3 内核时钟选 per_ck（`SPI123SEL=4`，因该选择器无 PCLK）、SPI4/5 选 PCLK2；TIM 仅时基（无 PWM/捕获/比较、无 NVIC/ISR，`fires()` 为轮询语义需 `poll_update()`）。验证：组合 08/09/11/13 + 独立 Cargo 应用 **rc=0**（日志 `docs/evidence/compile-logs/` 同名覆盖），F4 侧未改动。文档：新增 `docs/architecture/stm32h743-peripherals-20261226.md`，同步 `f4-h7-support-matrix.md`、`execution-status.md`。
- **最终完善与产品化（2026-12-26，工作树；编译验收为主，未上实机）**：按《KestrelOS 最终完善与产品化任务书（修订版）》完成四块内容，全部以 `cargo +stable check` 验收（13 组组合 + 独立 Cargo 应用 `rc=0`，日志 `docs/evidence/compile-logs/`）。
  - **存储子系统（Task 4，新 `src/storage/`）**：`StorageError` 统一错误；`block.rs` 两套介质语义（`embedded-storage` NOR / `SectorDevice` 扇区 + `embedded-sdmmc` 适配器）；`ram.rs` 内存 NOR/扇区；`nor.rs` JEDEC SPI NOR 驱动；`littlefs.rs` LittleFS 引擎（`littlefs-rust-core`，C 回调 + 静态缓存 + `FsEngine` 实现）；`sd.rs` TF 卡 SPI + FAT32 引擎（`embedded-sdmmc` 0.10，LFN、错误全映射）；`nand.rs` NAND 介质抽象 + Hamming SEC-DED ECC + 坏块表 + 动态/静态磨损均衡 + 双份元数据快照（generation+CRC32）+ `SectorDevice`；`params.rs` postcard/serde 双槽参数存储；`vfs.rs` 挂载表/打开文件表/`FsEngine` trait/路径规范化/自旋锁。feature：`storage`/`storage-nor`/`storage-sdcard`/`storage-nand`/`storage-params`/`storage-all`（全可选）。
  - **串口改造（Task 3）**：删除自建 `hal::serial::{Read,Write,Error,ErrorType}`；`Serial`（F4）与 `MockUart` 实现 `embedded_io::{ErrorType,Read,Write,ReadReady,WriteReady}`，`Error=HalError`（新增 `core::error::Error` + `embedded_io::Error` 实现）；`platform/stm32f4/uart.rs` 增 `rx_ready()/tx_ready()`；`hal` feature 纳入 `embedded-io`。
  - **组件选型**：新增可选依赖 `embedded-io 0.7`、`embedded-storage 0.3`、`embedded-sdmmc 0.10`、`littlefs-rust-core 0.1`、`heapless 0.9`、`serde`+`postcard`、`critical-section 1.2`（`src/critical.rs` 接内核关中断原语，`cs-impl`）；记录拒绝项与理由（`docs/dependency-selection.md`：C 版 littlefs2 需 arm-none-eabi-gcc；`littlefs2-rust` 需 std；`littlecore` 无 format；`fatfs` 与 `embedded-sdmmc` 重叠；`bbqueue`/`defmt`/`embedded-io-async` 评估后不引入）。
  - **文档**：新增 `docs/dependency-selection.md`、`docs/architecture/storage-design.md`、`docs/architecture/kernel-feature-matrix.md`、`docs/architecture/f4-h7-support-matrix.md`、`docs/compile-matrix.md`；独立 Cargo 应用 `examples/standalone-app/`（验证公开 API 边界）。
  - **如实缺口**：存储子系统行为自测未接入 selftest（只有编译证据）；H7 的 UART/SPI/DMA/EXTI/TIM/IWDG/ADC/RTC/PWM 未实现；F4 的 PWM/ADC/RTC 未实现；无实机烧录；QEMU ARM 回归未跑（按用户规则仅在内核改动时需要 RISC-V 回归，未触及内核）。

- **BMP388 驱动 v2 + XH-H743 周期采样（2026-12-26，工作树；H743 实机采样成功）**：`drivers/official/bmp388/`（用户编写）新增 `config.rs`（`Mode`/`Oversampling`/`Rate`/`IirFilter`/`PollPolicy`/`Config`；`Config::validate()` 按手册判据 `meas_t = 234 + (392 + 2^press_os × 2000) + (313 + 2^temp_os × 2000) < ODR 周期` 拒绝非法组合，新错误 `ConfigError::InvalidOsrOdr`；**默认 `X4`/`X2` @ 50 Hz** ⇒ 12939 µs < 20000 µs）与 `error.rs`（`Activity`/`Error`/`Display`），`mod.rs` 补 `identify`/`init`/`read_raw`/`sample`（Normal/Forced、轮询预算、状态跟踪）；`applications/examples/xhh7app.rs` 经 `SharedI2c`+`SharedSlot`+`Bmp388::new(dev, HAL_DELAY, cfg)` 周期打印温度/气压。**根因（实机取证）**：旧默认 `X8`/`X2` @ 50 Hz 的 `meas_t = 20939 µs ≥ 20000 µs` → 芯片置 `ERR_REG.conf=1` 并退回 sleep → DRDY 永不置位 → `Error::Timeout(Activity::Sensor)`（`docs/evidence/h743-release-app-20261226-070240.log`：临时写 `PWR_CTRL=0x23` 后 `status=0x70`、采样成功；另轮询预算 100×100 µs = 10 ms < 单次转换 ≈ 20.9 ms）。**验证**：H743 实机 `--app` 连续采样成功（`docs/evidence/h743-release-app-20261226-072313.log`：`Config { pressure_osr: X4, temperature_osr: X2, rate: Hz50 … }`、`识别成功 CHIP_ID=0x50`、`温度: 14.87–15.20 °C | 气压: 103473–103477 Pa` 4 笔）；selftest **71/71**（`docs/evidence/h743-release-selftest-20261226-064515.log`）；`cargo check`（h743 app / f405 app / qemu app）rc=0；纯度 grep 4 项 OK；driver 独立性子目标（riscv32 + hal）rc=0。

- **XH-H743 板导出 `HAL_DELAY` / `HalDelay`（2026-12-26，工作树；H743 实机 71/71）**：`boards/XHH743/mod.rs` 补 `pub type HalDelay = hal::stm32h743::DwtDelay` 与 `pub const HAL_DELAY: HalDelay = DwtDelay`（与 F405 板同名同语义；频率取 `platform::core_clock_hz()`，不写死）。`applications/mod.rs` 的 `board-xh-h743` 分支改为从 `board.devices()` 取 `driver == "bmp388"` 的 `addr7` 并 `xhh7app::start(i2c1, addr7)`（对齐用户改后的签名）；`xhh7app.rs` 补 `HAL_DELAY` 导入、`ConfigError` 用 `{:?}` 打印。自测 `m7h.hal_stm32h743` 增加 `HAL_DELAY` 实测：`board_delay_ok=true delay_cycles=64068 delay_nominal=64000`（DWT 量 1 ms 忙等，粗容差 ±50%），断言总数不变（71）。验证：H743 实机 selftest **71/71**（`docs/evidence/h743-release-selftest-20261226-064515.log`）+ `--app` 跑到 `[baro] BMP388 @0x76 目标配置: Config { … }`（`docs/evidence/h743-release-app-20261226-064730.log`）；`run.sh --check` 纯度 OK。

- **DeviceSlot 从应用入口拆出（2026-12-26，工作树）**：DeviceSlot<T>（一次性设备句柄交接槽）不再定义在 pplications/mod.rs，移到独立模块 pplications/slot.rs，入口文件只留 mod slot; pub use slot::DeviceSlot;、main() 与示例应用挂载；示例（aro_logger.rs、xhh7app.rs）的 use super::DeviceSlot; 经重导出不变。hal/slot.rs 的对照表补注新路径。验证：platform-stm32h743,hal,app,board-xh-h743 / platform-stm32f405,board-kestrel-f405,hal,app / platform-stm32h743,hal,selftest,board-xh-h743 均 rc=0；
un.sh --check 纯度 4 项 OK；H743 实机 --app 复跑（校准 dump 输出不变，日志 docs/evidence/h743-release-app-20261226-053946.log）；QEMU ARM --app 横幅正常。

- **BMP388 校准块实机转储 + 系数解码核对（2026-12-26，工作树；H743 实机 app）**：`applications/examples/xhh7app.rs`（原为空文件）写成最小应用任务 `bmp388_calib`：经 `Board::split()→I2c1Resource::into_i2c_default()`（HAL 句柄）用 `embedded_hal::i2c::I2c::transaction`（写寄存器地址 + repeated START 读）读 0x76：`chip_id=0x50`、`rev_id=0x03`、`status=0x10(CMD_RDY)`、`err_reg/pwr_ctrl/osr/odr/config` 均 0x00（复位默认、设备在 sleep）；读 0x31 起 21 字节校准块并用驱动的 `CalibrationData::from_bytes()` 解析，把 f32 以 `to_bits()` 十六进制打印；离线按手册公式用 double 重算 → **14 个系数与驱动解码逐位一致**（报告 [bmp388-calibration-check.md](docs/bmp388-calibration-check.md)）。`applications/mod.rs` 的 `board-xh-h743` 分支消费 `resources.i2c1` 并 `xhh7app::start(i2c1)`。**未改** `drivers/official/bmp388/`（用户代码，只读核对）；未验证补偿运算（设备未配置采样）。
  日志：`docs/evidence/h743-release-app-20261226-053143.log`；`run.sh --check` 纯度 4 项仍 OK（application 不碰寄存器/裸引脚）。

- **HAL 公共机制抽取（2026-12-26，工作树；H743 实机 71/71，QEMU ARM 67/67）**：把两个芯片适配器重复/该通用的部分提到 `src/hal/`：
  ① 新 `src/hal/ownership.rs`：`pack`/`key_byte`/`pin_code`/`code_parts`/`pin_of`（统一 A..=K）/`claim_pin`/`track`（key 布局统一为 F4 的**低字节在前**；H743 原本是反向打包，`key_byte(key,0)` 仍取 b0，行为不变）；F4 与 H743 的 `ownership.rs` 各自只留**芯片相关**的 `release_*` 表（F4 252 → 只余释放函数，H743 30 行）；
  ② 新 `src/hal/delay.rs`：`DwtDelay` 共享一份（用 `platform::core_clock_hz()`，无硬编码频率）；`hal::stm32f4::DwtDelay` / `hal::stm32h743::DwtDelay` 变为 `pub use`；两处 35 行重复归零；
  ③ `src/hal/serial.rs` 新增**中断模式串口通用状态机**：`SerialPort` trait（`irq_rx/irq_tx_ready/irq_write_tx/irq_set_enables`）+ `IoState<N,RX,TX>`（每实例 RX/TX 环 + 错误位 + TX/RX 标志 + 事件，`const fn new()` 可作 `static`）+ `service_irq()`（ISR 服务体：收字节入环→置 `RX_EVENT_BIT`→累计错误→TXE 就绪则发下一字节/环空关中断）；F4 `serial.rs` 的 5 个静态数组与 ISR 主体改为 `STATE: IoState<3,128,128>` + `struct UsartPort(uart::Instance)` 四行实现，行为不变。**仍未抽**：F4 `serial.rs` 剩余 808 行主要是 **DMA 收发路径**（`write_dma/read_dma/exchange_dma`）与阻塞读/刷写，需要 `DmaPort` 抽象且只有 F4 实机可验，留待 F4 板接回后再做。
  验证：H743 实机 release selftest **71/71**（日志 `docs/evidence/h743-release-selftest-20261226-051913.log`）；QEMU ARM 自测 67/67；`platform-stm32f405,board-kestrel-f405,hal,selftest` / `platform-stm32h743,hal,selftest,board-xh-h743` 均 rc=0。

- **F4 HAL 适配器拆分 + H743 HAL 适配器（2026-12-26，工作树；H743 实机 71/71）**：
  ① **步骤 A（纯机械拆分，不改行为）**：`src/hal/stm32f4.rs`（2397 行单文件）拆为 `src/hal/stm32f4/{mod,ownership,gpio,spi,i2c,serial,delay,dma,irq,exti,timer,clock}.rs`（最大 `serial.rs` 814 行），公开路径 `hal::stm32f4::*` 不变；跨模块可见性用 `pub(super)`（`claim_pin`/`pack`/`pin_code`/`release_*`/`track`、`GpioInput::pin`、`GpioInput/IrqLine::claim_internal`、`RX_RINGS`/`TIMER_FIRES` 等），并把误放在 GPIO 段的 `*_instance_index` 归到 `ownership.rs`；
  ② `run.sh --check` 的 HAL 纯度检查适配目录（`src/hal/*.rs` 循环不再需要白名单、Board 依赖检查改扫 `src/hal/stm32f4/`）；
  ③ `src/platform/stm32f4/pinmux.rs` 补回 `is()` 与 `A/B/C/D` 常量（此前被注释掉导致 4 处 E0425，F4 构建无法编译）；
  ④ **步骤 B（新芯片成本下降的第一步）**：新增 `src/hal/stm32h743/{mod,ownership,gpio,i2c,delay}.rs`（约 500 行）——`GpioOutput/GpioInput`、`I2c`（`embedded_hal::i2c::I2c` + `RecoverableBus` + `probe/recover`/`write_read`）、`DwtDelay`；所有权走 `PinClaim`/`PeripheralClaim` + `hal::reclaim`，`close()` 显式 `raw_release_*`；Board `HalI2cBus` 改为 HAL 类型；新自测断言 `m7h.hal_stm32h743`（H743 70 → 71）：LED PC13 GPIO 读写 + 重复占用被拒、I2C1 400 kHz 经 trait 读 0x76 寄存器 0x00（`chip_id=0x50`）+ 重复 init 被拒。验证：H743 实机 release selftest **71/71**（日志 `docs/evidence/h743-release-selftest-20261226-051312.log`）；QEMU ARM 自测 67/67（F4 HAL 拆分回归）；`platform-stm32f405,board-kestrel-f405,hal,selftest` / `platform-stm32h743,hal,selftest,board-xh-h743` / `platform-stm32h743,hal,realtime` 均 rc=0；`run.sh --check` 纯度 4 项 OK；`status.sh --check` 与 `chip-map.sh --verify` OK。

- **H743 Board：`board-xh-h743`（最小路径，只做 I2C1；2026-12-26，工作树；实机 70/70 + app ran）**：`boards/XHH743/` 从 F405 模板重写为最小板级描述——`config.rs`（`BOARD_NAME`、`CLOCK` = HSE 8 MHz→PLL1→**64 MHz**/1 kHz + `validate`/`spec_supported` 编译期断言；原 100 MHz 不被 `clock::plan_for` 支持会直接编译失败）、`pins.rs`（I2C1 = **PB6/PB7**，原注释误写 PB8）、`peripherals.rs`（只 `i2c1: I2cPins`，去掉不存在的 `uart`/`spi` 实例与 `SpiConfig`）、`devices.rs`（`DeviceLink::I2c{instance: stm32h743::i2c::Instance::I2c1, addr7: 0x76}`，驱动名 `bmp388`）、`mod.rs`（`Board::claim/name/config/devices/split` + `BoardResources{i2c1}` + `I2c1Resource::into_i2c(I2cConfig)/into_i2c_default()`，直接返回平台句柄；`compile_error!` 的 feature 名拼写修正 `platform-stm32fh743`→`platform-stm32h743`；删掉全部 `hal::stm32f4` 类型引用）。feature 改名 `XH-H743` → `board-xh-h743`（符合 `board-*` 约定）；接线：`src/lib.rs`（三 Board 互斥 `compile_error!` + `#[path]` 模块 + app 报错文案）、`src/runtime.rs`（`boot_clock` 对 `board-xh-h743` 取 `board::CLOCK`）、`src/selftest.rs`（board 段加 `board-xh-h743` 分支：claim 唯一/二次被拒 + 器件表恰好 1 条 BP388@0x76 + 经 Board 资源起 I2C1 并 `probe(0x76)`，断言数不变）、`applications/mod.rs`（悬空 `#[cfg]` 修掉、feature 改名）、`scripts/chip-map.sh`（h743 行填 `board-xh-h743`）、`scripts/hw.sh`（**解禁 `--chip h743 --app`**）。未做（最小路径刻意不做）：H743 HAL 适配器、LED/按键资源、SPI/USART 资源、应用体（`applications/examples/xhh7app.rs` 仍是用户留空的文件）。验证：H743 实机 release selftest **70/70**（日志 `docs/evidence/h743-release-selftest-20261226-043931.log`）+ `--app` 横幅到 `板级：xh-h743 (…)`（日志 `docs/evidence/h743-release-app-20261226-043952.log`）；`run.sh --check` 纯度 4 项 OK；`chip-map.sh --verify` OK。

- **H743 I2C 驱动 · 阶段二：主机传输（2026-12-26，工作树；实机 70/70）**：`src/platform/stm32h743/i2c.rs` 增 `probe`（只读地址探测，读 1 字节丢弃）、`write`、`read`、`write_read`（**repeated START**）、`recover`（`PE=0` → 开漏 GPIO 敲 9 个 SCL + 手工 STOP → 回 AF + 重写 TIMINGR/PE + 回读校验）、`set_timeout_us`；错误增 `Addr/NoAck/Timeout/Bus/TooLong`；`gpio.rs` 增 `set_open_drain_output`/`write_level`。机制要点（实测得出）：`AUTOEND=1` 的完成判据是 **`STOPF`** 而非 `TC`；repeated START **必须重置 `CR2.START`**（只写 `RD_WRN+NBYTES` 会直接收尾 → 超时）；每次传输前清 `ICR` 并检查 `BUSY`；所有失败路径 `abort()` 保证总线收回空闲。新自测断言 `m7h.i2c_transfer`（H743 69 → 70）：`probe/write/write_read/read/recover` 全部通过、每次操作后 `BUSY=0`/标志全清、每速率 10 次探测脉冲串（波形窗口）、`data_ok`（同寄存器两次读值一致）。**实机事实**：0x76 上应答的是**用户确认的板载气压计 BMP388**，寄存器 0x00 读回 `0x50`（CHIP_ID，与手册一致）；无器件时返回 `NoAck` 且不挂死。验证：H743 实机 release selftest **70/70**（日志 `docs/evidence/h743-release-selftest-20261226-040137.log`）。未做：中断/DMA 传输、`TIMEOUTR` 硬件超时、10 位地址、`PEC`、从机模式、>255 字节 `RELOAD` 分段、H743 HAL 适配器与 Board；SCL 频率示波器实测 `NOT VERIFIED`。

- **H743 I2C 驱动 · 阶段一（2026-12-26，工作树；实机 69/69）**：新增 `src/platform/stm32h743/gpio.rs`（AF/开漏/上下拉/速度 + 位段回读）、`pinmux.rs`（I2C1–I2C4 SCL/SDA 表 + AF4，I2C4 的 PB6/PB7=AF6）、`i2c.rs`（I2C v2 实例/寄存器/位域、`Timing`+`timing()`+`BusParams`、`init()` 顺序 = 校验→`clock::i2c_kernel_hz`→RCC 使能+复位→GPIO→`CR1.PE=0`→`TIMINGR`→`PE=1`→回读校验、`I2c` 句柄留着阶段二挂事务）；`clock.rs` 增 `i2c_kernel_hz(I2cClockInstance)`（读 `D2CCIP2R.I2C123SEL[13:12]` / `D3CCIPR.I2C4SEL[21:20]` + 读回分频算 PCLK1/PCLK4；PLL3_R/CSI 未配置 → `None`，不猜）；新自测断言 `m7h.i2c_config`（I2C1 PB6/PB7 的 100 kHz 与 400 kHz，回读 `CR1`/`TIMINGR`/`ISR` + 引脚配置 + 空闲电平；H743 断言 68 → 69）。`TIMINGR` 由内核时钟、规范最小值、上升/下降时间与模拟滤波延迟推导（公式与回代校验见 [stm32h743-i2c-phase1.md](docs/architecture/stm32h743-i2c-phase1.md)）；**不改 F4 I2C，不用 CCR/TRISE/SR1/SR2，不写死 PCLK1，不改 HAL 公共接口**。验证：H743 实机 release selftest **69/69**（`kernel_hz=64000000 timingr_100k=0x1095a49e timingr_400k=0x009a3859 cr1_*=0x1 isr_*=0x1 ok=true`；日志 `docs/evidence/h743-release-selftest-20261226-031957.log`）；`platform-stm32h743,hal,selftest` 编译 rc=0。未做：收发事务（阶段二）、`TIMEOUTR`；空闲电平已双证（`IDR` 回读 + 用户实测 PB6/PB7 = 3.3 V 正常），动态波形（上升/下降时间、t_LOW/t_HIGH）`NOT VERIFIED`（阶段一无事务）。
- **H743 板级适配：HSE 8 MHz → PLL1 → 64 MHz（2026-12-25，工作树；实机 68/68）**：板载晶振按用户更正为 **8 MHz HSE**；新 `src/platform/stm32h743/clock.rs`（M=1/N=32/P=4，wide VCO 256 MHz，有界等待 + 失败回退 HSI 64 MHz，错误码 HseTimeout/PllTimeout/SwitchTimeout/UnsupportedSpec）；`DEFAULT_CLOCK` = {HSE 8 MHz, SYSCLK 64 MHz, tick 1 kHz}；`init_with` 用实际 sysclk 算 SysTick 重装；新自测断言 `m7h.clock_hse_pll`（仅 H743 编译；H743 断言 67 → 68）。验证：H743 实机 release selftest **68/68**（DWT 实测 avg=63651 周期/拍 vs 标称 64000，-5‰；日志 `docs/evidence/h743-release-selftest-20261225-215016.log`）；QEMU ARM 67/67 + 纯度 4 项 OK；RISC-V 仅编译。未做：更高频率（VOS/Flash 等待周期/分频）、Cache、H743 HAL 适配器与 Board（`--app` 仍拒绝）。
- **ARCH-PORT-001 S1：Board 配置事实源贯通（2026-12-25，`416e79f`；P-01/P-12/P-13/P-18/P-21）**：
  ① `platform::config::ClockSpec{hse_hz,sysclk_hz,tick_hz}` + `const fn validate()` + `ClockSpecError`（5 变体）；
  ② F4 `clock::{ClockPlan,plan_for,spec_supported}`、`init(spec)`/`init_with_timeout(spec,..)`、新错误 `UnsupportedSpec`(code 4) → 直接回退 HSI，不在寄存器上试错；
  ③ H743 与两个 QEMU 平台各自 `DEFAULT_CLOCK`+`init_with`（QEMU 只消费 `tick_hz`，`sysclk_hz=0` 表示平台固定频率）；
  ④ **Board 的 `CLOCK` 成为唯一时钟事实源**：`runtime::boot` 在 `Board::claim` **之前**把它传给 `platform::current::init_with`（初始化顺序不变），无 Board 构建用平台 `DEFAULT_CLOCK`（取值 = 改造前常量 → F405/F407 兼容）；`platform::*::init()` 保留为薄封装（零调用点迁移）；
  ⑤ Board 两条 `const` 断言（`validate`/`spec_supported`）使**非法时钟直接编译失败**（实测 `tick_hz=0`、`hse_hz=25 MHz` 均 E0080）；
  ⑥ P-12：`BoardConfig` 删除无消费者的 `hse_hz`/`tick_hz`/`console_rtt`/`has_i2c_devices`；
  ⑦ P-18：`src/console.rs` 三个分发分支各加 `assert!(matches!(platform::CONSOLE, …))`（平台声明与分发不一致 → 编译失败）；
  ⑧ P-13：新增 `docs/architecture/hal-wait-semantics.md`（A 有界自旋 / B 阻塞+内核超时 / C 驱动 `DelayNs` 轮询、ISR 硬规则、超时选型；只文档不改行为）；
  ⑨ P-21：`hw.sh` 无 `--log` 时自动落盘 `docs/evidence/…` 并记录真实路径，`status.sh` 拒绝 `(临时日志，未保存)` 记录；
  ⑩ 自测新增 `m1.clock_spec_validation`（3 合法 + 4 非法）。
  **验证（无探针，实机 NOT VERIFIED）**：10 个特性组合 `cargo check` 全 rc=0；QEMU ARM **67/67**、QEMU RISC-V **36/36**、纯度检查 4× OK；F405 预期 90/90、F407 预期 56/56 待探针恢复。报告 `docs/architecture/port-001-s1-report.md`。
- **ARCH-PORT-001 Phase 1：离线 MCU 移植复杂度审查与架构优化设计（2026-12-25，审查基线 `23e688e`；仅文档，未改代码）**：10 份交付物见 `docs/architecture/port-001-*.md`（审查报告 / F4↔H743 差异 / HAL·Board·Platform 边界 / MCU 移植模板 / Board 集中配置 / HAL 配置入口 / Driver 跨 MCU 复用 / 问题优先级 / 离线验证 / 实机验证清单）。核心发现：Board 的时钟/节拍字段无消费者（P-01）、platform feature 判定散落 13 文件（P-02）、H743 仅 157 行桩平台且无 HAL 适配器/Board（P-03/P-04）、`SpiConfig`/`DmaConfig` 仍是 F4 类型别名（P-07）、Board 绑定 F4 family（P-10）。离线验证：9 个合法 feature 组合编译通过、4 个非法组合按预期被拒绝、QEMU ARM 纯度 4 项 OK + 66/66。**无实机验证（无板）**；实施留待负责人评审。
- **应用示例清理：删除 `my_led`（2026-12-24，`0a5b827`；用户指示）**：删除 `applications/examples/my_led.rs`（LED/按键示例）；`applications/mod.rs` 只保留 F405 的 `baro_logger` 挂载，F405 只消费 `i2c1`，非 F405 拆分后不初始化任何资源；QEMU/RISC-V 的 `--app` 构体现出无默认任务（横幅后 idle）。同步更新 README/架构文档/教学文档中的非归档引用。QEMU ARM 回归 `66/66`、QEMU RISC-V `35/35`；QEMU ARM/RISC-V `--app` 仅验证到横幅（无默认任务）；**F405 实机本轮未复测（无探针 → NOT VERIFIED）**。
- **M3-4-D：DPS310 首个真实传感器驱动 + 工程教学文档（2026-12-23，`eaef34a`）**：① 硬件事实（用户确认）：DPS310XTSA1 接 I2C1，**SCL=PB8 / SDA=PB7**，SDO 10 kΩ 下拉 → **7 位地址 0x76**；② 驱动 `drivers/official/dps310/`（6 模块）：产品 ID **字段**比较（0x0D 低 4 位 = 0x00，修订在高 4 位；不接受整字节写死）、18 字节校准块解码（12/20/16 位有符号 + 拒绝全 0/全 0xFF）、**整数精确有理数补偿**（温度 m°C、压力 Pa；i64/i128 通分、半值远离零舍入、越界 → `InvalidData`）、配置校验（忙时 ≤ 990 ms / 轮询边界 / 预算 ≥ 周期、按数据手册 1 Hz 单次模式口径）、错误分类（`Bus`/`Identity`/`NotInitialized`/`Calibration`/`Config`/`ModeRejected`/`NotReady`/`Timeout`/`InvalidData`）、`identify`/`init`/`read_raw`/`poll_raw`/`sample`/`poll_sample`/`recover`/`reconfigure`/`reset`/`apply_temperature_correction`、内嵌 `DeviceHealth`；③ HAL 最小补齐：`hal::i2c::I2cTarget`（驱动不持有板级地址事实）、`MockI2c` 寄存器文件 8→128 字节 + `fail_next` + `set_reg/reg_value/set_regs`；④ Board：I2C1_SCL **PB6→PB8**、`DEVICES`=baro0 / dps310 / I2C1 / 0x76 / 无 IRQ、`has_i2c_devices=true`、`HalI2cBus`/`HalDelay`/`HAL_DELAY`；⑤ 应用示例 `applications/examples/baro_logger.rs`（查表取地址 → 取资源 → `SharedI2c`+`SharedSlot` → 显式 `init()` → 周期采样 → 错误恢复）；⑥ 自测新增 `m34d.*` 15 条 mock/算法断言 + 1 条实机断言 `m34d.dps310_hw`（身份/真实校准/温度与压力合理性与稳定性/`recover()` 幂等；停摆现场 `stalls`/`stall_meas` 必须落日志）；⑦ **实机偶发失败与修复**：F405 第 2 轮 86/87（`MEAS_CFG` 读回 0xC0 → 模式写入未生效）→ 两次写间隔 1 ms + 回读校验 + `Error::ModeRejected` + `Dps310::reset()`（RESET=0x09 → 15 ms → init，官方库/Linux 对超时的处置）；记录 `docs/evidence/f405-selftest-d-round2-anomaly-2026-12-23.md`（含轮 2 原始日志被同名覆盖的证据保管失误说明）；⑧ 验证（`eaef34a`）：**F405 实机 release 自测 89/89 ×3 连续**（真实器件：`0x0D=0x10`（产品 0x00、修订 1）、`c0=199 c1=-255 c00=78232 c10=-49510`、温度约 7.7–10.3 °C、气压约 102 300 Pa、`stalls=0`、`0x32=0x02`）、`--app` 39 笔真实样本、IWDG 负向 PASS、QEMU ARM 66/66、QEMU RISC-V 35/35、`./run.sh --check` 全绿；⑨ 教学文档 `docs/tutorials/dps310-driver-development.md`（10 章，mock/QEMU/实机证据分开标注）。
- **M3-4 Driver 生态：审计 / 设计 / 基础设施（2026-12-23，M3-4-A/B/C）**：
  ① **A 审计** `docs/architecture/m3-4-driver-audit.md` + 真实硬件盘点 `docs/evidence/f405-hardware-inventory-2026-12-23.md`
  （只读 SWD/Flash：`FLASH_SIZE=0x0400`=1024 KiB、Flash 只有 KestrelOS 固件；**板载器件 0 个已确认** → **M3-4-D 硬件事实阻塞**，不虚构器件）；
  ② **B 设计** `docs/architecture/m3-4-driver-design.md`：Device 不引入 trait 框架（设备 = 驱动泛型 struct +
  `drivers::device::{DeviceState,DeviceHealth}`）；Bus 复用既有 `SharedSpiBus`/`SharedSpiDevice`/`SharedI2c`/`I2cDevice`/`CsSpiDevice`/`BusLock`/`reclaim`；
  ③ **C 基础设施**（`0c570a6`）：`hal::lock::BusLock::acquire_timeout`+`timeouts()`（等锁超时→`HalError::Timeout`，不新增错误变体）、
  `hal::slot::SharedSlot<T>`（发布一次→多任务共享 `&'static`；不改 `applications::DeviceSlot`）、
  `hal::bus::RecoverableBus`+`SharedI2c::recover()/recover_timeout()`（取锁后委托；**SPI 总线级恢复 NOT IMPLEMENTED**）、
  `SharedSpiDevice` CS 约束收紧为 `OutputPin + StatefulOutputPin` + 事务前**孤儿片选归位** + `cs_orphans()` + `transaction_timeout`、
  `drivers::device::{DeviceState,DeviceHealth}`、`boards/kestrel_f405/devices.rs`（`DeviceLink`/`DeviceSpec`/**空** `DEVICES`）+ `Board::devices()`、
  `run.sh --check` 增两条分层 grep + **Driver 独立性跨 ISA 编译检查**（RISC-V+hal 目标编译 drivers）；
  ④ **文档口径修正**：I2C repeated START 自 M2-03 起已支持相邻 `Write→Read` 合并（此前 `hal/i2c.rs` 与多份文档写「不支持」），本次统一改正，历史条目只加注；
  ⑤ **固定容量表**：`TRACKED_MUTEXES` 16→24、`MAX_WAIT_OBJECTS` 32→48（新静态锁/信号量占满表会导致任务终止代释放/等待位清理失效）；
  ⑥ **验证**：F405 实机 `73/73` 连续三轮 + IWDG 负向 PASS；QEMU ARM `51/51`；RISC-V `35/35`。

- **IWDG 正负向测试体系重构（2026-12-23，M3 后续质量改进）**：把原来混在一个 `check_iwdg()` 里的「喂狗」与「停喂→复位→复位原因校验」拆开——
  ① 常规 selftest 只跑正向 `m7.iwdg_feed`（`src/iwdg_test.rs::run_positive`：清复位标志 → 写 `.uninit` 标记 →
  `iwdg::start(Div32,RLR=100)` → 5×40 ms 喂狗（200 ms > 101 ms 超时）→ 校验无意外复位/RLR/PR 读回/标记清理），
  放在最后一条断言，结论打印后进入 `keepalive()` 喂狗保活（IWDG 启动后不能软件停止）；
  ② 负向为**独立破坏性固件模式** feature `iwdg-negative` + `./scripts/hw.sh --iwdg-neg`（Phase 1 写标记/启动 IWDG/停止喂狗 →
  真实 IWDG 硬件复位 → Phase 2 校验 `reset_cause()==IndependentWatchdog` 且 `RCC_CSR.IWDGRSTF` 置位 且标记有效；
  标记在但无 IWDG 标志判 FAIL；断连不算成功，`hw.sh` 判 PASS/FAIL/INCONCLUSIVE）；
  ③ 跨复位标记 `IwdgTestMarker{magic,version,test_id,phase,sequence,checksum(FNV-1a)}` 存 `.uninit`（NOLOAD，启动不清零；
  不选备份寄存器，理由见设计文档）；④ `iwdg::CSR_IWDGRSTF` 公开。文档 `docs/architecture/iwdg-test-suite-{audit,design}.md`。
  验证：QEMU ARM 45/45、RISC-V 35/35；F405 **三轮连续 selftest 64/64（同一固件 `87e0f20`，PASS_1&&PASS_2&&PASS_3）**
  与 **独立负向测试 PASS**（`docs/evidence/f405-selftest-round{1,2,3}.log`、`docs/evidence/f405-iwdg-neg-2026-12-23.log`）。
  KI-037 历史证据与状态未改（常规 selftest 不再触发 IWDG 复位，KI-037 的原发场景从 selftest 移到了独立负向测试）。

- **M3-3 HAL 成熟化（2026-12-23）**：① 统一等待语义 `src/hal/block.rs`（`WaitMode::{Spin{limit}, Block{timeout}}` + `wait_until`/`wait_until_timed`；**有界自旋不当阻塞**：Block 在 ISR 里返回 `Err(Config)`），`hal::serial::{Read,Write}` 文档改正为有界自旋；② UART 完整帧配置：`UartConfig` 增 `word_bits(8/9)/parity(None/Even/Odd)/stop_bits(1/2)`，`platform::stm32f4::uart::init_cfg` 写 `CR1.M/PCE/PS` 与 `CR2.STOP`，`Serial::init_with`/`frame()` 接上；③ 事件驱动阻塞读 `Serial::read_block(buf, Timeout)`（每实例 `RX_EVENTS`，ISR 置位、任务 `Event::wait` 阻塞）与 `tx_flush_block`（如实标注为节拍轮询式阻塞）；④ DMA 生命周期/错误：`Stream::abort_checked`（返回是否真的停下）、`DmaMem2Mem::abort_checked/diagnostics`；**修 `dma::flag_mask()` 的 HISR 标志组偏移 bug（KI-038：stream6/7 在 bit16/22）**；⑤ 取证：`src/rtt.rs` 上行缓冲 8 KiB→16 KiB（避免日志 ~8 KiB 截断）、`scripts/hw.sh` attach 重连放宽为"无结论行即重连，最多 3 次"。自测新增 `hal.wait_semantics`、`m3.uart_frames`、`m3.uart_block_read`、`m3.dma_lifecycle_errors`；Timer PWM/Input Capture 只做评估（阻塞于硬件事实，见 `docs/architecture/m3-3-hal-maturity.md` §4）。验证：QEMU ARM 45/45（含纯度）、RISC-V 35/35、F405 实机 64/64 @ `b460d1e`（`docs/evidence/f405-release-selftest-64-m3-3-2026-12-23.log`；调试中间失败日志在 `docs/evidence/m3-3-dev/`）。

- **M3-2 Kernel 成熟化（2026-12-23）**：新增 `src/kernel/percpu.rs`（`PerCpu<T>`/`MAX_CPUS=1`/`cpu_id`），`sched` 的 `TASKS/READY/CURRENT/COUNT/GUARDED_TASKS/IDLE_INDEX` 与 `port` 的 `CRITICAL_DEPTH/SWITCH_PENDING` 迁入 `PerCpu`（公开 API 与单核行为不变）；新增 `src/kernel/wait.rs`（`deadline_of`/`remaining_ticks`/`arm_wait`/`disarm_wait`/`wake_one`/`wake_all` 统一等待模型，`ipc::deadline_of` 委托）；新增 `src/kernel/event.rs`（`Event` 事件组）与 `src/kernel/mailbox.rs`（`Mailbox<WORDS>` 单槽邮箱），`WaitKind` 增 `Event`；selftest 增 `api.event_group`/`api.mailbox`/`kernel.percpu_single_core`（双 ISA）。验证：QEMU ARM 44/44（含纯度）、RISC-V 35/35（均 @ `22e9a77`）；F405 实机 release 自测 **60/60** @ `22e9a77`（`docs/evidence/f405-release-selftest-60-m3-2-2026-12-23.log`，日志头 `尝试 1/3` 一次通过；三条新断言 `api.event_group`/`api.mailbox`/`kernel.percpu_single_core` 实机 `[通过]`）。同轮先有两次 KI-037 瞬态 attach 失败（原始日志保留，`results.jsonl` 成对并标 superseded）→ 用户授权后 `scripts/hw.sh` 增加「仅在会话丢失签名时自动重连」（`a0b701c`，条件触发、判定口径不变，离线冒烟验证）。另：`22e9a77` 把轮转测试的 `RR_A_STACK`/`RR_B_STACK`（不参与 DMA）在 F4 下移入 `.ccmram` 以消除 `.bss` 溢出（release 链接通过，DMA 缓冲区仍在 SRAM）。

- **M3-1 外设配置规整化（2026-12-23）**：`boards/kestrel_f405/peripherals.rs::BOARD_PERIPHERALS` 成为唯一外设事实来源（实例+引脚+`default_cfg`），删除 `config.rs` 的 `has_usart1/has_spi1/has_i2c1` 重复能力布尔；`src/platform/stm32f4/pinmux.rs` 新增 `af_for_usart/af_for_spi/af_for_i2c` 作为 AF 号唯一来源（驱动不再写死 7/5/4）；新增 `src/platform/config.rs`（`UartConfig`/`I2cConfig`/`TimerConfig` + `SpiConfig`/`DmaConfig` 别名）并由 `hal::config` 统一再导出；HAL 新增 `Serial::init_with`/`I2c::init_with`/`HardwareTimer::start_with`，Board 资源包装改用配置结构并加 `*_default()`；文档 `docs/architecture/m3-1-peripheral-config.md`。验证：QEMU ARM 41/41（含纯度）、RISC-V 32/32、F405 实机 57/57（一次 KI-037 瞬态重跑后；日志见 evidence）。

- **M3-0 审计文档（2026-12-23）**：新增 [m3-kernel-audit.md](docs/architecture/m3-kernel-audit.md) 与 [m3-hal-audit.md](docs/architecture/m3-hal-audit.md)——基于 F405 release 57/57 @ `d6e98bb` 证据的 Kernel/HAL 成熟度审计（状态、源码位置、未验证项、架构风险与配置分散清单）。仅文档，不改代码。

- **M2 HAL & Platform 增强（M2-01..M2-09，2026-12-22，已收尾并冻结基线）**：代码提交 `2a31b6c`（全部实现）+ `d6e98bb`（H743 `in_isr` 钩子补修；自测去占位字段）。在 [m2-01-hal-api-audit.md](docs/architecture/m2-01-hal-api-audit.md) 审计 → [m2-hal-platform-design.md](docs/architecture/m2-hal-platform-design.md) 设计（两路评审「有条件通过」，M1–M11 全部落实）→ 实施 → 实机/QEMU 取证的基础上：新增向量分发器与 IRQ handler 注册表、EXTI、硬件定时器、RCC/pinmux、UART 中断环形缓冲、I2C repeated START 内核、DMA 外设 API、`deinit`/`close()` 与任务终止资源回收。**证据口径**：F405 实机 `57/57` @ `2a31b6c`（另保留一次 IWDG 阶段 attach 瞬态失败原始日志，KI-037）；F407 实机 `55/55` + `--app` `ran` @ `d6e98bb`；QEMU ARM `41/41` + 三项纯度；RISC-V `32/32`。**明确 NOT VERIFIED（等外部硬件，暂缓）**：SPI 数据面（`BIDIMODE` 内部不回送、`CR2.DS` 写后读回 0）、外设方向 DMA 数据面（USART1 `Err(Timeout)` TX `TCIF` 不置；SPI1 `Err(Bus)` TX `TEIF`）、I2C 数据相位、EXTI 真实引脚边沿。**未实现**：async/Future、UART TX/RX split、SPI 中断、循环/双缓冲/FIFO/中断 DMA、9 脉冲 I2C 恢复、PWM/输入捕获、H743 HAL。平台组织与验证体系见 [m2-07-platform-organization.md](docs/architecture/m2-07-platform-organization.md)、[m2-08-verification-system.md](docs/architecture/m2-08-verification-system.md)。

### M2 HAL & Platform 增强（2026-12-22）

**Added**

- `src/arch/armv7m/irq.rs`：自建 `__INTERRUPTS`（240 项 → `kestrel_irq_dispatch`）、固定槽位 handler 注册表（`register/unregister/registered/is_registered/registered_count/take_handler`、`RegisterError`）、`in_isr()`；未注册中断回落 `DefaultHandler`。`cortex-m-rt` 开 `device` feature，`build.rs` 生成空 `device.x`。
- `src/platform/stm32f4/{rcc,pinmux,exti,timer}.rs`：外设时钟/复位模型；USART/SPI/I2C 合法引脚表；EXTI + SYSCFG EXTICR + SWIER/PR；TIM2..TIM5 1 µs 时基/单次/周期/更新中断。`src/platform/stm32f4/clock.rs` 增 `timer_clocks()`。
- `src/hal/{timer,clock,reclaim}.rs`：`Timer` trait + `validate_ticks`；`Clock`/`ClockProfile`；任务终止回收登记表 `Tracked`（32 槽、`register(key:u32, release:fn(u32))`、`disarm`、`owner`，**无 `adopt_current`**）、`TrackedResource`、`sweep`、`install`。`hal::serial::RingBuffer<N>`（SPSC 中断/任务环形缓冲，溢出计数）。`hal::i2c::should_merge_write_read` 纯函数。
- `src/hal/stm32f4.rs`：`IrqLine` handler 安装/使能要求（handler + 优先级 ≥ 0x80）/`set_priority -> Result`/`Drop` 清理；`ExtiInput`；`HardwareTimer`；`Stm32f4Clock`；`Spi`：`data_bits`、位序、`transfer_word`/`transfer_in_place`/`transfer_dma`/`last_dma_flags`、`SpiBus<u16>`；`I2c`：`raw`/`write_read`/`recover`；`Serial`：`enable_rx_interrupt`/`disable_interrupts`/`try_read`/`available`/`rx_overruns`/`rx_errors`/`queue_write`/`tx_pending`/`tx_flush`/`write_dma`/`read_dma`/`exchange_dma`/`dma_*_remaining`/`last_dma`；`DmaMem2Mem::{abort,close}`；`GpioOutput::new_open_drain`；各句柄 `close()` 与 `TrackedResource`。
- `src/kernel/port.rs`：`install_in_isr/in_isr`、`install_task_exit/task_exit/task_exit_installed`；`src/kernel/sched.rs`：`exit_current()/terminate()` 在 `mark_retired` 之后、同一 `port::critical` 内调用退出钩子。
- `src/selftest.rs`：`mod m2` 八项实机断言（`m2.irq_registry_and_exti`、`m2.timer_oneshot_periodic`、`m2.uart_irq_ring`、`m2.spi_config_and_frames`、`m2.i2c_repeated_start_recover`、`m2.dma_stream_management`、`m2.resource_lifecycle`、`m2.shared_bus_concurrency`）。
- 文档：`docs/architecture/m2-01-hal-api-audit.md`（Phase A + §5 实施后回填）、`docs/architecture/m2-hal-platform-design.md`（定稿）、`docs/architecture/m2-07-platform-organization.md`、`docs/architecture/m2-08-verification-system.md`。
- 证据：`docs/evidence/f405-release-selftest-57-m2-2026-12-22.log`、`…-transient-attach-exception.log`、`docs/evidence/f407-release-selftest-m2-h743fix-2026-12-22.log`、`docs/evidence/f407-app-m2-h743fix-2026-12-22.log`；`results.jsonl` 新增记录（含瞬态失败 `FAIL(transient infrastructure failure; superseded)` 与成功重跑关联字段 `supersedes_transient_log`）。

**Changed**

- `hal::HalError` 增 `Overrun`；`Timeout` 不再误映射为 SPI Overrun。`IrqLine::enable -> Result<(), HalError>`、`set_priority -> Result`；`IrqLine::Drop` 关 NVIC + 清挂起 + 卸 handler + 释放。
- `platform::stm32f4::uart`：新增中断原语 `irq_rx_event/irq_tx_ready/irq_write_tx/irq_set_enables/clear_error_flags`、`set_half_duplex`、`set_dma`、`idle_pending`、`deinit/force_deinit`；**删除** `enable_rx_irq/disable_rx_irq`。
- `platform::stm32f4::spi`：`Config` 增 `bit_order`/`data_bits`（仅 8/16），`init` 先校验 pinmux/位宽；`deinit/force_deinit`。`platform::stm32f4::i2c` 重写为事务内核（repeated START）。`platform::stm32f4::dma` 增 `Width`/`Priority`/`Config`/`configure_ex`/`abort`；`gpio` 增 `OutputSpeed`/`set_speed`/`init_output_open_drain`/`deinit`。
- `hal::lock::BusLock::acquire/try_acquire` 在 ISR 上下文 `fail_fast("bus-lock-in-isr")`。`hal::pin`/`hal::dma`/`hal::irq` 的 `raw_release` 收紧为 `pub(crate)`。`SharedSpiBus::new`/`SharedI2c::new` 构造时 `token.disarm()`；`MockSpiBus`/`MockI2c` 实现 `TrackedResource`（不登记）。`run.sh --check`：`src/platform/` 禁 `hal::`/`embedded_hal`/`board::`，`hal/stm32f4.rs` 禁 `board::`。

**Fixed**

- `src/platform/stm32h743.rs::init()` 补装 `install_in_isr(armv7m::irq::in_isr)`（`d6e98bb`；此前遗漏导致 H743 上 `in_isr()` 恒 false，HAL `BusLock` ISR 拒绝与 reclaim 守卫失效）。H743 本轮仅 `cargo check`。
- 自测 SPI/DMA 诊断删除恒真占位字段 `ds_ok`/`dma_ok`：`m2.spi_config_and_frames` 打印实测 `ds_effective=false`；外设 DMA 数据面仅打印真实结果并标注 `NOT VERIFIED … not asserted`。

**Known（如实保留）**

- KI-037：取证脚本在既有 `m7.iwdg_reset_and_cause` 的 IWDG 硬件复位瞬间偶发 `probe-rs attach` 会话丢失（报 `Firmware exited unexpectedly: Exception`）；同命令重跑通过，属瞬态基础设施失败，不阻塞；原始日志保留。


- **架构重构 M1（2026-12-22）**：备份（git bundle + 源码快照，`docs/architecture/backup-record.md`）；新增 **Board 层** `boards/kestrel_f405/`（LED1 PB12 / LED2 PB13 / BUTTON PD8 / USART1 / SPI1 / I2C1 资源与能力声明，`Board::take/led_output/button_input`）与仅仿真的 `boards/qemu_mock/`（feature `board-kestrel-f405`、`board-qemu-mock`）；新增 **Driver 层** `drivers/official/jedec_id.rs`（只依赖 `hal::SpiDevice`，mock 验证，实机数据 `NOT VERIFIED`）；应用目录 `user/` → **`applications/`**（`applications/examples/my_led.rs` 改用 Board 资源，任务/行为不变）；`run.sh --check` 新增 drivers/boards/applications 纯度检查；`run.sh` 修复 bash 3.2 下空 `BUILD_ARGS` 的 unbound 报错；新增架构文档 `docs/architecture/{architecture-spec,module-boundaries,board-design,platform-design,driver-design,application-development,current-architecture}.md`。
- **架构加固 M1.1（Architecture Hardening，2026-12-22）**：Board feature 互斥/合法性由 `src/lib.rs` 三组 `compile_error!` 强制（两 Board 同选、`board-qemu-mock` + 硬件平台、`app` 无 Board 一律编译失败）；`scripts/hw.sh --chip h743 --app` 提前明确拒绝（H743 尚无 Board）；H743 `--selftest`（`hal,selftest`，无 Board）修复编译并如实标 `board=n/a`；F405 自测日志文件名口径修正为 `49-board`；新增 `docs/architecture/resource-ownership.md`（Board 资源所有权**审查**，多项未解决）、`docs/architecture/multicore-constraints.md`（多核架构约束 C1–C7，**仅约束、不实现 SMP**）与 Board feature 编译矩阵证据 `docs/evidence/m1-1-board-feature-matrix-2026-12-22.log`。
- **资源所有权 M1.2（Resource Ownership，2026-12-22）**：Board→Task 所有权链路闭环 —— `Board::claim()` 全局唯一 + `Board: !Copy` + `split()` move-only 资源包装（消费式 `into_output/into_input/into_bus/into_parts/into_device/into_serial/into_i2c`）；GPIO `GpioOutput`/`GpioInput`（`!Copy`、输入输出 trait 分离、模式转换保留占用）+ `hal::pin::{PinClaim, PeripheralClaim}` 占用位图；SPI/I2C/UART 句柄 `!Copy` 并占用外设实例+引脚，`SharedSpiBus`/`SharedSpiDevice` 一总线多设备整段事务持锁（错误路径尽力 flush 后释放 CS 并解锁），`SharedI2c`+固定地址 `I2cDevice`（repeated START **M1.2 时不支持**；M2-03 起支持相邻 `Write→Read` 合并）；`DmaMem2Mem::claim` + `StreamClaim`；`hal::irq::Claim` + `stm32f4::IrqLine`（**无动态 handler 注册框架**）；`applications::DeviceSlot<T>` 一次性句柄交接，`my_led` 三个任务各自只拿自己的 LED1/LED2/BUTTON 句柄、不再 `Board::take()`。审计/设计文档 `docs/architecture/m1-2-resource-audit.md`、`docs/architecture/m1-2-ownership-design.md`。未实现/风险见设计 §14。

### Added

- **M1.2 资源所有权基础设施**：`src/hal/pin.rs`（`PinClaim`/`PeripheralClaim` 位图，原始 `(port_index,pin_number)` 键）、`src/hal/lock.rs`（`BusLock` 包装内核 `Mutex`：阻塞+优先级继承）、`src/hal/dma.rs::{StreamClaim,CONTROLLER_DMA1,CONTROLLER_DMA2}`、`src/hal/irq.rs::{Claim,is_claimed}`、`src/hal/i2c.rs::{SharedI2c,I2cDevice}`、`src/hal/spi.rs::{SharedSpiBus,SharedSpiDevice}`；`hal::stm32f4::{GpioOutput,GpioInput,IrqLine}`；`applications::DeviceSlot<T>`。
- **M1.2 证据**：`docs/evidence/f405-release-selftest-49-ownership-2026-12-22.log`（F405 实机 release 自测，含新实机断言）、`docs/evidence/f405-app-board-my-led-m1_2-2026-12-22.log`（F405 实机应用运行）。`results.jsonl` 新增 `8f1ec40` 的 4 条记录（qemu-arm/qemu-riscv/f405 selftest/f405 app），`ff06335` 的 4 条旧记录标 superseded。
- **M1.1 证据**：`docs/evidence/m1-1-board-feature-matrix-2026-12-22.log` —— Board feature 正反向编译矩阵（P1–P7 正例编译通过；N1–N7 cargo 级必须失败并给出明确 `compile_error!`/Board 错误；N8 `hw.sh --chip h743 --app` 脚本级拒绝），在 `ff06335` 干净树上重跑。
- **M1.1 架构文档**：`docs/architecture/resource-ownership.md`（Board/BoardPeripherals/GPIO/HAL/DMA/NVIC 资源所有权现状审查 + 跨核安全边界 6 条；**只审查不实现框架**）；`docs/architecture/multicore-constraints.md`（M1/M2 单核可实现但核心模块不得无必要依赖单核全局/隐式执行上下文/不可扩展同步：C1–C7 + Scheduler/Task/Sync/IPC/Interrupt/Timer/Memory/Runtime 逐模块约束与 `static` 现状审计；**不实现 SMP**）。
- 真实芯片端口 **STM32F405**（Cortex-M4F，1 MB Flash / 128 KB SRAM + 64 KB CCM；与 F407 共享 `stm32f4` 平台实现，`hw.sh --chip f405`）。
- 真实芯片端口 **STM32F407**（Cortex-M4F，HSI 16 MHz，RTT 控制台、DWT 周期计数器、CCM 链接布局）与 **STM32H743**（Cortex-M7，HSI 64 MHz）。
- 内核机制 K1–K17：固定优先级抢占调度/时间片、静态栈池与槽位复用、有界 IPC 队列、信号量/互斥锁（优先级继承、定向移交、限时、递归）、软件定时器、任务通知、tickless idle（ARM）、FPU 上下文保存恢复（ARM）、每任务 CPU 统计、节拍负载计量（`tickstat`）、终止任意任务（`task_terminate`）、每任务栈底护栏、非特权应用创建 API 与每任务栈/数据 MPU 区域（KI-001 切片）。
- ARM 故障诊断处理器（`arch/armv7m/fault.rs`：UsageFault/BusFault/HardFault → `FAIL-FAST` + `CFSR/HFSR/DFSR/MMFAR/BFAR`）与实机负向用例 `--neg usage-fault`；`console::halt()` 调试器感知忙等。
- 文档体系：`STATUS.md`（SSOT 唯一状态入口）、`docs/testing.md`、`docs/hardware-validation.md`、`docs/development-roadmap.md`、`CHANGELOG.md`；`scripts/hw.sh`（根 `hw.sh` 兼容垫片）。
- **HAL `SpiDevice<u8>` + 软件片选**：`src/hal/spi.rs::CsSpiDevice`（SPI 总线 + `OutputPin` 片选 + `DelayNs`；`transaction` 按序执行 `Read/Write/Transfer/TransferInPlace/DelayNs`、`flush`、释放片选；出错也释放 CS；`CsStats` 计数；低/高有效）；STM32F4 工厂 `hal::stm32f4::spi_device(bus, cs_pin)`；mock 侧 `MockPin` 错误类型统一为 `HalError` 并记录输出历史。F405 实机与 QEMU ARM 均通过。
- **`user/my_led.rs` 改写为 HAL 写法**：LED/按键任务只依赖 `embedded-hal` 1.0 的 `OutputPin + StatefulOutputPin` / `InputPin` trait（泛型 `blink_loop`、`button_loop`）；实机用 `hal::stm32f4::GpioPin`，QEMU 用 `hal::mock::MockPin`，未启用 `hal` 的构建保留 `platform::gpio` 退化路径。F405 实机 `--app` 烧录运行通过。
- **阶段 2 HAL 门面（选型 A）**：新增 `src/hal/` —— `embedded-hal` 1.0 trait 门面（`digital::{OutputPin,StatefulOutputPin,InputPin}`、`spi::SpiBus<u8>`、`i2c::I2c<SevenBitAddress>`、`delay::DelayNs`）+ 统一错误 `HalError`；因 1.0 已无 serial 模块、也没有 DMA/IRQ trait，自研 `hal::serial::{Read,Write}`、`hal::dma::MemCopy`、`hal::irq::Controller`；平台绑定 `hal::stm32f4`（`GpioPin`/`Spi`/`I2c`/`Serial`/`DwtDelay`/`DmaMem2Mem`/`Nvic`）与平台无关 mock。新自测断言 `hal.mock_traits`（QEMU ARM 41/41 通过）与 `m7.hal_stm32f4`（实机待跑）。`run.sh --check` 增加 HAL 纯度检查；`scripts/hw.sh` 实机构建带 `hal` feature。
- **阶段 1 硬件基础设施 H10/H11（STM32F405）**：`platform::stm32f4::iwdg` 独立看门狗（LSI 32 kHz、`Prescaler::{Div4..Div256}`、`timeout_ms`、`start(pr,reload)`、`reload()`、`status/reload_value/prescaler_code`）与硬件复位原因（`RCC_CSR` 标志、`ResetCause` 枚举、`reset_flags/reset_cause/clear_reset_flags/raw_csr/software_reset`）；断言 `m7.iwdg_reset_and_cause`（一次自测两次启动：喂狗存活约 200 ms > 超时约 101 ms → 停止喂狗被真实复位 → 复位后 `IndependentWatchdog`、`IWDGRSTF` 置位、清标志后读回 0）。**阶段 1 H1–H11 全部完成**（F405 release 实机 47 条断言全过）。
- **阶段 1 硬件基础设施 H9（STM32F405）**：`platform::stm32f4::dma` DMA1/DMA2 流驱动（LISR/HISR 标志、`configure`、`wait_done`、`mem_copy_words` 仅 DMA2 MEM2MEM）；断言 `m7.dma_mem2mem`（8 字拷贝、NDTR=0、EN=0、DMA1 拒绝 MEM2MEM）。
- **阶段 1 硬件基础设施 H8（STM32F405）**：`platform::stm32f4::i2c` I2C1/2/3 主机驱动（100 kHz 标准 / 400 kHz 快速时序 `timing`、AF4 开漏+上拉、`probe`（START/ADDR/AF/STOP 状态机）、`write/read`）；断言 `m7.i2c_bus_probe`（无器件 → NoAck 路径、寄存器读回、空闲高电平）。`write/read` 数据收发未接器件 → NOT VERIFIED。
- **阶段 1 硬件基础设施 H7（STM32F405，发送通路实机验证）**：`platform::stm32f4::spi` SPI1/2/3 主机驱动（AF5 复用、BR 分频、`transfer_byte/wait_idle`）；断言 `m7.spi_config`（无接线可判）与可选 `m7.spi_loopback`（`feature spi-loopback-wired`，需 PA7–PA6 短接）。
- **阶段 1 硬件基础设施 H6（STM32F405）**：`platform::stm32f4::uart` USART1/2/3 轮询驱动（8N1、BRR 由 PCLK 计算、`write_byte/flush/try_read_byte/read_byte_timeout/write`、RXNE 中断使能经 NVIC）；自测断言 `m7.uart_config`（始终）与可选 `m7.uart_loopback`（feature `uart-loopback-wired`，PA9–PA10 短接回环 115200）。
- **阶段 1 硬件基础设施 H4/H5（STM32F405）**：GPIO 复用功能 `gpio::init_alt/alt_config/pull_config`（AF0–AF15、开漏/推挽/上下拉）；`arch/armv7m/nvic.rs`（NVIC 使能/挂起/清除/优先级/活动位）；自测断言 `m7.gpio_alt_and_nvic`。
- **阶段 1 硬件基础设施 H1–H3（STM32F405）**：`src/platform/stm32f4/clock.rs` 时钟树 HSE 8 MHz → PLL 168 MHz（AHB 168 / APB1 42 / APB2 84 MHz，FLASH 5 WS）、初始化超时回退 HSI 16 MHz（`ClockError::{HseTimeout,PllTimeout,SwitchTimeout}`）、`platform::core_clock_hz()` 运行期频率、SysTick reload 按实际频率；自测断言 `m7.clock_tree_hse_pll`（DWT 校准 168001/168000，回退注入通过）。
- RISC-V RV32IMAC（QEMU `virt`）第二 ISA 端口：调度/IPC/同步自测与 PMP 护栏、栈溢出负向（作为共享内核回归，不再新增功能）。


### Documentation

- M1.2 架构文档：新增 `docs/architecture/m1-2-resource-audit.md`（Phase A 审计）、`docs/architecture/m1-2-ownership-design.md`（Phase B 设计 + 评审记录 + 实施对照 + 风险）；更新 `architecture-spec.md`（§8 资源所有权规则表、层表/初始化矩阵）、`module-boundaries.md`、`board-design.md`（§6 资源拆分明细）、`application-development.md`（M1.2 资源传递规则与示例）、`platform-design.md`、`resource-ownership.md`（标注为 M1.1 历史快照并指向 M1.2）、`current-architecture.md`（标注为 M1 调查快照）、`docs/architecture.md`、`README.md`、`STATUS.md`、`docs/context-checkpoint.md`、`KestrelOS_handover.md`、`docs/development-roadmap.md` §8。
- M1.1 文档接线：`architecture-spec.md` 新增 §7「Board feature 选择规则」（强制规则表 + P/N 证据）；`module-boundaries.md`、`board-design.md`（§4.1 选择规则与资源所有权现状）、`docs/architecture.md`、`README.md` 文档地图同步；`STATUS.md`、`docs/context-checkpoint.md`、`KestrelOS_handover.md`、`docs/development-roadmap.md` 记录 M1.1。
- 证据口径：明确区分真实硬件 / QEMU / Mock —— JEDEC ID 的 `Ok(JedecId { 0, 0, 0 })` 来自 `MockSpiBus` 回环（`hal.mock_traits` 的 `board_driver` 段），**不是真实器件验证；真实 SPI Flash 器件数据 `NOT VERIFIED`**；diag 行直接标注 `mock bus, NOT a real device`。
- 新增 HAL 参考调研与差距分析 `docs/hal-landscape-chibios-freertos.md`（ChibiOS/HAL 9.1.0 与 FreeRTOS 生态对比、KestrelOS 差距 G1–G12、决策点 Q1–Q6；只读调研，无代码改动）。

### Changed

- **M1.2 破坏性 API 变化**：`Board::take()` → `Board::claim() -> Result<Board, BoardError>`（第二次 `Err(AlreadyClaimed)`）；`board.led_output/button_input` → `split()` + `LedResource::into_output()`/`ButtonResource::into_input()`；`hal::stm32f4::GpioPin` → `GpioOutput`/`GpioInput`；`spi_device(bus, cs_pin: Pin) -> Option<..>` → `spi_device(bus: Spi, cs: GpioOutput) -> SpiDeviceCs`；`DmaMem2Mem::new(index)` → `claim(index) -> Result`；`Nvic`/`Controller`（实机）→ `IrqLine::claim(irq)`（`Controller` 仅 `MockIrq`）；平台驱动 `spi::Spi/i2c::I2c/uart::Uart/dma::Stream` 去 `Copy`、接收者 `&self`、`mem_copy_words(&Stream,..)`；`MockPin` 去 `Copy/Clone`。
- **M1.2 行为变化**：`Board`/资源包装/所有硬件句柄 `!Copy`；同引脚/同外设实例/同 DMA stream/同 IRQ 线同时只允许一个所有者（重复 → `Err(HalError::Config)`；占用随句柄 `Drop` 释放）；`CsSpiDevice`/`SharedSpiDevice` 失败后先尽力 `flush()` 再释放 CS（保留原始总线错误）；`runtime::boot()` 在 `Board::claim()` 失败时打印诊断并停机；应用任务入口从私有 `DeviceSlot` 取句柄（`param` 传 `null_mut()`）。
- **M1.2 纯度门禁**：`./run.sh --check` 的 HAL 寄存器/架构符号扫描覆盖 `src/hal/*.rs` 全部平台无关文件（此前是固定文件名清单，新增文件会漏检），并拒绝 HAL 门面依赖 Board；`applications/` 增查 `Board::claim|take`、`hal::stm32f4`、`hal::mock`、`board::pins`、`BOARD_PERIPHERALS`。
- **M1.1 Board feature 规则（破坏性收窄，硬件构建更安全）**：一次构建只能选一个 Board；`board-qemu-mock` 是仅仿真的 Mock Board，只能配 QEMU 平台（`platform-qemu-mps2-an386` / `platform-qemu-virt-riscv32`），与任一硬件平台同选即 `compile_error!`；`app` feature 必须显式带一个 Board（`board-kestrel-f405` 或 `board-qemu-mock`）；`board-kestrel-f405` 只能配 `platform-stm32f405`/`platform-stm32f407`。默认 features 仍面向默认目标（QEMU ARM + `board-qemu-mock`），**硬件构建必须 `--no-default-features` + 显式平台与真实 Board**（`scripts/hw.sh` 已如此；`board-kestrel-f405` 不在默认 features 中）。
- `scripts/hw.sh`：`--chip h743 --app` 在构建前直接拒绝（exit 2，stderr 说明 H743 暂无已验证 Board、`--selftest/--neg/--realtime` 仍可用）。
- `src/selftest.rs::check_hal_mock`：Board 段改为按 `board-*` feature 条件编译；无 Board 的构建（如 H743 `hal,selftest`）输出 `board=true(n/a (no board-* feature))`，不虚构板名；Driver mock 段保留。
- 产品方向（2026-12-20）：暂停 RISC-V 新功能，集中 ARM 实机；按外部技术分析报告转向硬件底座：P0 硬件基线 → P1 M9 时钟（F407 8 MHz HSE → PLL 168 MHz）→ P2 M10 HAL 抽象层（选型 A：`embedded-hal` 1.0 trait + 自研实现）+ SPI/I2C/UART；**飞控相关功能（PWM/DShot/RC/IMU 业务/姿态解算）暂缓**。
- 测试纪律：每个自测项目跑一次即可；硬件相关错误才是有效错误（用户约定，见 `STATUS.md`）。
- `[profile.dev] opt-level = 1`（K13）：节拍处理降到 ≤4426 周期（预算 16000），解掉 debug 实机自测停滞（KI-031）。
- `tasks::task_terminate` 拒绝终止空闲任务；`sched::on_tick` 用最早截止缓存（K15）跳过无谓全表扫描。

### Fixed

- **M1.1 证据文件名口径**：`docs/evidence/f405-release-selftest-50-board-2026-12-22.log` → `f405-release-selftest-49-board-2026-12-22.log`（内容逐字节未改；日志实际 `自测结果 49/49`），`STATUS.md`、`docs/context-checkpoint.md`、`KestrelOS_handover.md`、`docs/evidence/results.jsonl` 的引用同步。历史提交消息（`b5f1e25`）中出现的旧名无法回改，仅作说明。
- `docs/evidence/results.jsonl`：指向已删除调试日志 `f405-release-selftest-49-hal-diag-2026-12-21.log` 的 2 条历史记录（`superseded`）的 `log` 改为 `-`，note 注明原调试日志已删除、路径不再可用。
- H743 `--selftest` 构建（`--no-default-features --features platform-stm32h743,hal,selftest`，无 Board）此前因 `check_hal_mock` 引用了不存在的 `crate::board` 而 E0433；M1.1 条件编译后通过（编译矩阵 P5）。
- H11 复位原因清除：STM32F4 的 `RCC_CSR.RMVF` 实际位于 **bit24（`0x0100_0000`）** 而非常见文档的 bit2；按 bit2 写标志清不掉（实机候选位探测确认 bit2/8/16 无效、bit24 清零），`clear_reset_flags()` 已改为写 bit24 并读回校验。

- **KI-036**：tickless 批量到期后未立即重装 SysTick → 若批量唤醒后高优先级任务长期占 CPU，节拍会长期按拉长周期走（F405 实测 336000 周期/拍 = 500 Hz、`ticks()` 慢一倍）→ 批量分支补记后立刻 `cpu::tick_rearm()`。
- **KI-033**：MPU 区域内存属性改为 Normal 不可缓存（`TEX=0b001`），修复 Cortex-M7 上 `core::fmt` 非对齐读触发 UsageFault → HardFault 停滞（H743 release 自测 37/37）。
- **KI-034**：无 Usage/Bus/HardFault 诊断处理器（静默死循环）→ 已修（QEMU + F407 实机）。
- **KI-032**：无法终止其它任务/等待位残留 → `task_terminate` + 等待位清理 + 锁代释放（QEMU + F407 实机）。
- **KI-031**：debug 实机自测停滞 → 🟩 FIXED（`[profile.dev] opt-level=1` + `tickstat` 断言；F407 `max=5128 < 16000`、H743 `max=10714 < 64000`，两块板 debug 自测均 40/40 实机通过，2026-12-20）。
- **KI-029**、**KI-027** 等自测判据竞态/过严判据修正（见 `docs/known-issues.md` §3）。
- F407 自测固件 `.bss` 溢出 5392 B → `UAPP_STACK` 移入 CCM（`.ccmram` 16 KiB）。
- `fault.rs` 仅在 `CFSR.MMARVALID/BFARVALID` 置位时打印 MMFAR/BFAR（未置位时实机读回未定义值）。

### Known / Archived

- **KI-035（归档，不修）**：QEMU ARM release 自测偶发失败（压测 40 次中 2 次；tickless `prepare()/resume()` 非原子、`api.task_cpu_time` 判据竞态、`m7.per_task_stack_guard` 根因未定）——仅虚拟机偶发，不影响硬件，按约定非修复第一要务。
- 开放缺陷见 `docs/known-issues.md` §1。
