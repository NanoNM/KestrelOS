# 开发路线图（development roadmap）—— 把 KestrelOS 做成无人机飞控底座（待慢慢实现）

> 状态：**路线图，不是已实现能力**；本文只表达**未来计划与阶段验收**，不存放当前测试统计（当前基线与数字只看 [`STATUS.md`](../STATUS.md)，实机证据见 [`docs/hardware-validation.md`](hardware-validation.md)）。
> 每完成一项：改勾选框 + 在 §8 进度日志追加一行 + 更新 `docs/known-issues.md` §3 + 更新 `STATUS.md`。未完成项一律不得在 README/对外口径里写成"已支持"。
> 本文件由 `docs/flight-controller-roadmap.md` 更名而来（2026-12-20 SSOT 整理；旧路径保留指针）。
>
> **当前开发优先级（2026-12-20 用户指示 + 外部技术分析报告调整）**：**暂停 RISC-V 新功能投入，集中 ARM 实机（STM32F407 / STM32H743）；不再横向加内核特性，转向飞控底座**。
> 调整后的顺序（详见 `STATUS.md` §3）：**P0** 保住硬件基线（H743 换板后 release/debug/`--neg usage-fault` 复测；SWD 恢复手册）→ **P1** M9 时钟（F407 HSE/PLL/Flash WS，实测频率）→ **P2** M10 SPI+DMA+IMU → **P3** M11 PWM+RC（DShot 后续）→ **P4** M12 实时性证据（中断延迟/关中断/临界区/WCET/H743）+ M13 Watchdog/failsafe/参数存储 → **P5** M14 飞控应用层。
> RISC-V 只做共享内核回归（32/32）；内核遗留项（KI-001 余项、KI-002/KI-004/KI-013 死锁/继承/天花板、K15 再减负）**降为按需**；KI-035（QEMU 偶发）归档不修。
> 工作约定：**系统为硬件设计**，只有可能影响硬件设备的错误才是有效错误；**每个自测项目跑一次即可**；尽量节省 token。
>
> 定位：**实验 / 学习 / 研究级飞控**。不是适航/量产级飞控（没有冗余通道、没有安全认证、没有
> 经过飞行小时验证），不要直接上无系绳真机。

## 1. 当前基线

**不在此维护。** 当前版本、各平台自测结果（每项绑定 commit/日期/证据）见 [`STATUS.md`](../STATUS.md)；实机证据索引见 [`docs/hardware-validation.md`](hardware-validation.md)。
本文件只列出与后续计划相关的能力差距（下表）。

## 2. 飞控需求 vs 现状（差距总览）

| 飞控典型需求 | 现状 | 判定 |
| --- | --- | --- |
| 控制环 500 Hz–8 kHz、抖动小 | 1 kHz 节拍抖动 750 ns；但单次切换 ≈45 µs、IPC 唤醒 ≈110 µs | 节拍源够好，**开销要等 M9 降下来** |
| PID / 姿态解算用浮点 | ✅ 任务内可用单精度硬件浮点，FPU 上下文随切换保存/恢复（M8/K9，QEMU 与 F407/H743 实机验证）；RISC-V 无 FPU（软浮点库） | ✅ 不再阻断 |
| 时间基准准确 | HSI RC ±1%（相对绝对时间未校准）；未切 PLL | 🚫 阻断 → M9 |
| IMU / RC / PWM / 遥测 | 无外设驱动 | 🚫 阻断 → M10、M11 |
| 中断延迟、最长关中断、WCET 可证明 | 未测 | ⚠️ 证据缺口 → M12 |
| 看门狗、failsafe、参数存储、故障隔离 | 缺失或仅最小切片 | ⚠️ → M13 |
| 资源 | 512K Flash / 128K SRAM / 64K CCM；~8 个任务约 32 KiB 栈，可行 | ✅ 基本够 |

## 3. 阶段总览与依赖

```text
M8 FPU 上下文 ✅ ─┐
M9 168 MHz PLL ──┼─→ M10 SPI+DMA IMU ─→ M11 PWM/DShot + RC ─→ M14 飞控应用（用户代码）
M12 实时性证据 ──┘         │                     │
M13 安全（看门狗/failsafe/参数/隔离）───────────┴─→ 真机系绳试飞（最后）
```

- ~~建议先做 M8 或 M9~~ → **M8 已完成**；下一步先做 **M9**；M10（HAL + SPI/I2C/UART）依赖 M9 的时钟分频基础；**M11/M14（飞控相关）暂缓**（用户 2026-12-20）；M12 可在 HAL 稳定后穿插。
- 每个阶段结束时**各跑一次**对应回归（用户约定：自测项目跑一次即可，不做重复连跑）：共享内核改动 → `./run.sh --check --selftest`（ARM）+ `./run.sh --arch riscv --selftest`（RISC-V），结果记入 `STATUS.md`；涉及锁/MPU/故障 → `--neg <case>` 一次；平台/时钟/驱动改动 → `./scripts/hw.sh --selftest`（F407，一次）与 `realtime` 探针；把数字写进文档。出现新缺陷按规则登记 KI。只有可能影响硬件设备的错误才记为有效错误。
- 内核机制类工作统一记在 **`docs/kernel-completion-plan.md`**（K1–K12）。

## 4. 阶段明细（勾选框即进度，`[x]` = 已实测完成）

### M8 — FPU 上下文（解除 KI-007）✅ 已完成（= 内核 K9）

- [x] 目标三元组切 `thumbv7em-none-eabihf`（`.cargo/config.toml`、`run.sh`、`hw.sh`；RISC-V 不受影响）。
- [x] 平台 `init()`（QEMU mps2-an386 / F407 / H743）调 `armv7m::cpu::enable_fpu()`：`CPACR.CP10/CP11` 全访问 +
  `FPCCR` **只清 `LSPEN`（保留 `ASPEN`）** → 急切换。实测：清掉 ASPEN 后浮点指令不再置 FPCA、异常永不压扩展帧（`fpu_frame_saves=0`）。
- [x] `arch/armv7m/switch.rs` / `task.rs`：`PendSV` 按 `EXC_RETURN` bit4 区分基本/扩展帧；扩展帧额外 `vstmdb/vldmia {d8-d15}`
  保存 S16–S31（AAPCS 被调用者保存、硬件不管），帧类型编进 context 的 bit0 随 TCB 保存；恢复时按帧类型用
  `movw/movt lr, #0xFFFD / #FFED` **重建 `EXC_RETURN`**（原 push 的 lr 属于旧任务）。初始帧仍是基本帧，任务首次用浮点后由硬件升级。
  另修掉启动 `svc` 与 SysTick 尾链（`start_first_task` 临时关 SysTick + 清 PENDST，`SVCall` 里恢复）。
- [x] 自测新增 `api.fpu_context_saved_on_switch`（ARM 专属）：两个同优先级浮点任务各 6 轮 `x = black_box(x)*1.5`
  且每轮 `delay`，结果与 `seed*1.5^6` 逐位相等；diag debug `fpu_frame_saves=20 ctrl_readback=0x6 a_switches=11 b_switches=7`。
  （当时）现有断言不回归（ARM、RISC-V 自测全过；当前计数见 `STATUS.md`）。
- **验收（当时，2026-12-19 M8 完成时）**：QEMU ARM 38/38（debug/release/英文）满足"任务内浮点不再 UsageFault、结果逐位正确"（当前计数见 STATUS.md）；
  **F407 与 H743 的 release 实机均通过（37/37 时点；F407 现为 38/38，2026-12-20）**，FPU 断言 diag `fpu_frame_saves=14 ctrl_readback=0x6 a_switches=6 b_switches=6`；`realtime` 探针数字未在启用 FPU 后重测。
- **边界**：S0–S15/FPSCR 由逐位结果直接验证；S16–S31 已实现且对称，但自测未单独构造"s16–s31 跨切换"断言；浮点任务每异常帧多 104 B。
- **备注**：QEMU `mps2-an386` 的 Cortex-M4 模型支持 FPU；H743 为双精度 FPU（其 `eabihf` 目标下 `f64` 走软浮点库）。

### M9 — HSE + PLL 168 MHz（F407）

- [x] 确认板载晶振：**用户 2026-12-20 确认：8 MHz = HSE（主晶振），32.768 kHz = LSE（RTC 低速晶振）**。F407 取 **8 MHz HSE**；F407 的 HSE 上限 26 MHz。**LSE/RTC 不用于系统时钟、M9 首切片不启用**；若 M13 参数存储/时间戳需要 RTC 再单独立项（LSE 32.768 kHz、`RCC_BDCR` 的 `LSEON/LSERDY/RTCSEL`）。H743 板载 HSE 频率另行确认（当前 H743 仍是 HSI 64 MHz）。
- [ ] 平台时钟树（F407，HSE = 8 MHz）：`RCC_CR.HSEON` 等 `HSERDY` → 配 `FLASH_ACR`（168 MHz 需 **5 WS** + 预取/指令数据缓存使能）→ `PLLCFGR`：**PLLM=8（8/8=1 MHz）、PLLN=336、PLLP=2（→168 MHz）、PLLQ=7（→48 MHz）**，`PLLSRC=HSE` → 开 PLL 等 `PLLRDY` → `CFGR`：`SW=PLL`，AHB `/1 =168 MHz`、APB1 `/4 =42 MHz`、APB2 `/2 =84 MHz`（APB1 定时器时钟 ×2 注意）→ 等 `SWS=PLL`；`CORE_CLOCK_HZ` 改为 168_000_000、`TARGET_TICK_HZ` 保持 1000（reload 167999）；SysTick 仍用核心时钟。
- [ ] **实测依据**（不是只写配置值）：`realtime` 探针 DWT 读回 168 MHz 下每拍周期数 ≈167999 / 1000 拍 drift；记录 `RCC_CFGR` 读回值；与 16 MHz HSI 基线对比。
- [ ] 更新 `docs/stm32f407-port-log.md` 的时钟事实与 `docs/realtime-measurements-f407.md`（或新文档）的数字。
- **H743 时钟（后续）**：板载晶振已确认 **25 MHz HSE + 32.768 kHz LSE**（2026-12-20 用户告知；当前仍 HSI 64 MHz）。H743 的 PLL1/PLL2/PLL3 与电压档/D1–D3 域时钟方案（目标频率 400 MHz 级）待 M9 F407 完成后单独立项，不在本轮改 `src/platform/stm32h743.rs`。
- **验收**：`realtime` 探针在 168 MHz 重测（不是外推）：单次切换目标 ≤10 µs、IPC 唤醒 ≤25 µs（以实测为准）；SysTick 1000 拍 drift 在 ±几十 ppm 内；F407 release 自测仍全过（计数见 `STATUS.md`，不在此重复）。

### M10 — **HAL 抽象层（选型 A 已定案）+ SPI / I2C / UART**（飞控相关本轮先不实现；方案见 `STATUS.md` §6）

- [x] **HAL 抽象层（用户定案选型 A）— 2026-12-21 代码接入**：`src/hal/` 落地：`mod.rs`（门面重导出 + 统一错误 `HalError` + 泛型辅助 `spi_transfer_and_flush`）、`mock.rs`（平台无关 mock：`MockPin`/`MockSpiBus`/`MockI2c`/`MockUart`/`MockDelay`/`MockDma`/`MockIrq`）、`stm32f4.rs`（把 H4–H9 驱动包成 trait 实现：`GpioPin`/`Spi`/`I2c`/`Serial`/`DwtDelay`/`DmaMem2Mem`/`Nvic`）。覆盖 `embedded-hal` 1.0 的 `digital::{OutputPin,StatefulOutputPin,InputPin}`、`spi::SpiBus<u8>`、`i2c::I2c<SevenBitAddress>`、`delay::DelayNs`；**1.0 已无 serial 模块、也没有 DMA/IRQ trait** → 自研 `hal::serial::{Read,Write}`、`hal::dma::MemCopy`、`hal::irq::Controller`。`run.sh --check` 纯度检查扩到 HAL：`src/kernel/`、`src/arch/` 不得出现 `hal::`/`embedded_hal`；HAL 门面与 mock 不得出现寄存器/架构符号。`scripts/hw.sh` 实机构建统一带 `hal` feature。证据：QEMU ARM `./run.sh --check --selftest` 全部通过（新断言 `hal.mock_traits`），RISC-V 回归全部通过且计数不变；F405 release 固件编译链接通过；**实机断言 `m7.hal_stm32f4` 已通过**（2026-12-21 02:13 F405 release 全部通过：`[diag] hal_stm32f4 gpio=true serial=true spi=true i2c=true delay=true(dt=168029) dma=true nvic=true ok=true`，日志 `docs/evidence/f405-release-selftest-49-hal-2026-12-21.log`）。
- [x] **SPI 实现**（STM32F4 平台 + QEMU mock）— 2026-12-21/22：`hal::stm32f4::Spi` 实现 `SpiBus<u8>`（阻塞全双工收发、`flush`→等 BSY，H7 驱动；实机 `spi=true`）；`src/hal/spi.rs::CsSpiDevice` + `hal::stm32f4::spi_device(bus, cs_pin)` 实现 `SpiDevice<u8>`（片选走 `OutputPin`、`transaction`；实机 `spidev=true`）；**中断/DMA 路径未做 → `NOT VERIFIED`**。
- [x] **HAL `SpiDevice<u8>`（片选 + `transaction`）— 2026-12-22**：新 `src/hal/spi.rs::CsSpiDevice<B, CS, D>`（`B: SpiBus<u8>`、`CS: OutputPin<Error = B::Error>`、`D: DelayNs`）：`new`（低有效）/`active_high`；`transaction` 选中片选 → 按序 `Read/Write/Transfer/TransferInPlace`、`DelayNs(ns)` 交延时器 → `flush` → 释放片选；**出错也释放片选且总线错误优先**；`CsStats{transactions,cs_asserts,cs_deasserts}` 计数。实机工厂 `hal::stm32f4::spi_device(bus, cs_pin) -> Option<SpiDeviceCs>`（CS 配置为推挽输出、初始高）。`MockPin` 错误类型改为 `HalError` 并增加 8 次电平变化历史 `history()`。断言：`hal.mock_traits` 增 `spidev` 段（事务四类操作 + DelayNs + flush + 统计 1/1/1 + 历史 `[false,true]`；故障注入 `Err(Bus)` 后历史 `[false,true,false,true]`、`cs_deasserts=2`；高有效 `[true,false]`）；`m7.hal_stm32f4` 增 `spidev` 段（SPI1 + **PA4** 软件片选；事务 `Ok`、统计 1/1/1、事务后 PA4 ODR 读回高、`clock_hz==5_250_000`）。证据：F405 release 实机全部断言通过（`[diag] hal_stm32f4 … spidev=true … ok=true`，日志 `docs/evidence/f405-release-selftest-49-spidev-2026-12-22.log`）；QEMU ARM `hal.mock_traits` 通过；`run.sh --check` 纯度检查覆盖 `src/hal/spi.rs`。
- [ ] **I2C 实现**（F407 + QEMU mock）：主机阻塞读写 + 超时/错误映射（`ErrorKind::Other`/`NoAck`）。
- [ ] **UART 实现**（F407 + QEMU mock）：阻塞收发 + 中断收发；控制台仍走 RTT（UART 只作外设，不替换 console）。
- [ ] 用户侧示例（`user/`）只做"外设自检"：SPI 环回/读 ID、I2C 扫描、UART 回显；飞控业务（IMU/RC/PWM）**暂缓**。
- [ ] 平台增加 SPI 外设抽象与驱动（`platform::spi`，实现 `hal::SpiBus`/`SpiDevice`），片选引脚用 `Pin`/`platform::gpio`；DMA 通道与缓冲区放 **SRAM**（CCM 不可 DMA，注意 F407 的 CCM 已用于启动栈与 RTT 缓冲）。
- [ ] 数据就绪（DRDY）外部中断：平台提供"注册中断处理"的抽象；ISR 只做时间戳 + 投递/置标志，解算放任务（队列/信号量唤醒已有 API）。
- [ ] 用户侧示例 IMU 读任务（`user/`）：1 kHz 采样并打印时间戳差值统计。
- **验收（本轮范围）**：`src/hal/` 无芯片名（纯度检查）；同一份 SPI/I2C/UART 代码在 QEMU mock 自测有断言、在 F407 实机各跑**一次**（日志入 `docs/evidence/`）：SPI 环回或读器件 ID、I2C 扫描到预期地址、UART 回显正确；`docs/stm32f407-port-log.md` 增加外设与引脚事实。IMU/飞控链路验收推迟到 M10 后续（暂缓）。

### M11 — 执行器输出与遥控输入（**暂缓**：用户 2026-12-20「飞控相关先不实现」）

- [ ] TIM PWM 输出（多通道；占空比与频率按电调规格）或 DShot（需要更紧的定时/ DMA）；平台提供 `platform::pwm` 抽象。
- [ ] RC 输入：PWM 捕获 或 UART 协议（SBUS/IBUS/CRSF）；输入丢失/帧错的显式状态。
- [ ] 用户示例：读 RC → 映射到 PWM（电机/舵机）。
- **验收**：示波器/逻辑分析仪波形：PWM 频率/脉宽正确；丢输入时进入安全输出；相关测量记入文档。

### M12 — 实时性证据补全

- [ ] 外部中断延迟：GPIO 翻转 + 逻辑分析仪/示波器，测"引脚边沿 → ISR 第一条指令"（F407 至少）；写入 `docs/realtime-measurements-f407.md`。
- [ ] 最长关中断 / 最长临界区：在 `kernel::port::critical`（或 `irq_save/irq_restore`）进出打 DWT 时间戳统计 max（默认关闭，`realtime` 或新 feature 打开）。
- [ ] 拥挤负载下的最坏唤醒值：多任务同时就绪、时间片到期、打印/慢设备、互斥锁链场景重复 `realtime` 探针。
- [ ] H743 板接上时用同一探针补一组 H743 数据（`docs/realtime-measurements-h743.md`）。
- **验收**：`docs/realtime.md` §3 的条目逐项从"未测"变为带数字的"已测（条件）"或明确保持未测。

### M13 — 安全与可靠性（飞控必需）

- [ ] IWDG 看门狗：平台提供 `platform::watchdog`（喂狗任务/心跳检查）。
- [ ] failsafe 状态机（用户层或库）：丢 RC / IMU 超时 / 任务超时 → 安全输出（停桨/缓降）。
- [ ] 参数存储：Flash 参数区读写（F407 扇区擦写）或 EEPROM 仿真。
- [ ] 故障隔离：给 I/O 任务开按任务 MPU 区域（KI-001 剩余项；**每任务栈底护栏已可用** `tasks::task_enable_stack_guard`，K12 部分）；互斥锁超时已可用（`Mutex::lock_timeout` / `RecursiveMutex`），剩余的是死锁检测/优先级天花板（KI-002 剩余项）。
- [ ] 收尾 KI-031：实机 debug 自测停滞的原因定位（`realtime` 探针已证 debug 代码慢一个数量级，是否还有栈溢出等其它原因待查）。
- **验收**：断 RC 测试进入安全状态；看门狗复位实测；异常任务被隔离且系统继续。

### M14 — 飞控应用（用户代码，`user/`）

- [ ] 传感器融合（姿态解算）、PID 控制环（由 IMU DRDY 或定时唤醒驱动，而不是 1 kHz tick）、混控输出、故障检测。
- [ ] 先在仿真（QEMU 桩数据）验证逻辑，再上实机系绳/台架测试；**不要**直接无保护试飞。
- **验收**：台架测试（电机卸桨）可控；日志记录；有 failsafe。

## 5. 明确不做 / 边界（不要越界承诺）

- 不做：EDF/截止期调度、带宽预留、多核 SMP、动态内存/加载、POSIX、适航认证。
- 不做（暂缓）：优先级天花板、死锁检测、高分辨率亚 tick 定时器（若 M10/M11 需要 one-shot，再单独立项）。
- 所有"硬实时/可用于飞控"的对外口径，必须等 M8–M13 完成并引用实测文档；在此之前只能说"实验级/学习用途"。
- 验证纪律不变：每次只加一类能力；结论必须有构建输出与实机（或明确标注 QEMU）日志；新缺陷登记 `docs/known-issues.md`（goto 锚点 + 状态标记）。

## 6. 新会话如何继续（给下一位 Agent / 自己）

1. 先读 `STATUS.md`（唯一当前状态）、`docs/hardware-validation.md`、`docs/testing.md`；缺陷看 `docs/known-issues.md` §1。
2. 先看 `STATUS.md` §3 的优先级（P0→P5），从 §4 里挑**第一个未勾选的阶段**按验收标准执行；改动只在对应层（时钟在 arch+platform，驱动在 platform，示例在 `user/`）。内核保护域/死锁/天花板等遗留项**降为按需**，不要优先做。
3. 收尾三件事：跑**一次**对应回归（见 §3 说明，不重复连跑；**用户 2026-12-24 新规定：不修改内核的改动不做 QEMU RISC-V 回归**，详见 `docs/testing.md` §2）、把数字写进文档（绑定日期/commit/构建/平台/命令/日志）、在本文件 §8 追加一行并在 `docs/known-issues.md` §3 追加变更记录。
4. 实机操作：优先用 `./scripts/hw.sh --app|--selftest|--realtime`（见 `./scripts/hw.sh --help`）。踩过的坑：F407 芯片名 `STM32F407VE`；运行中 `probe-rs read` 结果不可靠（halt 后读才准）；download 偶报 `Target device did not respond` → 先 `reset` 重试；板子上的 LED 属用户声明（`user/` 由用户编辑，不要改）；debug 构建不代表实时性能。

## 7. 关键文件索引

| 主题 | 文件 |
| --- | --- |
| 缺陷登记册 | `docs/known-issues.md`（KI-001 保护域、KI-002 死锁检测/天花板〔锁超时已可用〕、KI-031 实机 debug 自测；KI-007 FPU 已在 ARM 修复） |
| 实测数据 | `docs/realtime-measurements-f407.md`、`docs/realtime.md` §2.1/§3 |
| 实机端口 | `docs/stm32f407-port-log.md`、`docs/stm32h743-port-log.md` |
| 应用写法 | `docs/writing-a-task.md`、`docs/app-writing-guide.md` |
| 测量设施 | `src/realtime.rs`、`src/arch/armv7m/mod.rs`（`cpu::enable_cycle_counter/cycles`）、`platform::cycles()` |
| 平台层 | `src/platform/stm32f407.rs`（时钟/引脚映射/`init`）、`src/platform/gpio.rs`、`src/rtt.rs`；计划中的 `src/hal/`（见 STATUS §9） |
| 状态/测试/实机证据 | `STATUS.md`、`docs/testing.md`、`docs/hardware-validation.md` |
| 实机脚本 | `scripts/hw.sh`（根 `hw.sh` 为兼容垫片；编译 → 烧录 → 复位 → RTT 日志；`--app|--selftest|--realtime`，`--chip h743`） |

## 8. 进度日志（追加式；每次完成一项写一行）

| 日期 | 阶段 | 结果 / 证据 |
| --- | --- | --- |
| 2026-12-19 | 路线图建立 | 本文建立；基线为 F407 release 实测（抖动 750 ns / drift +1~+2 ppm / 切换 ≈45 µs / IPC 唤醒 ≈110.6 µs）。M8–M14 均未开始。 |
| 2026-12-19 | **M8 FPU 上下文 → ✅ 已完成**（= 内核 K9） | 目标切 `thumbv7em-none-eabihf`；`cpu::enable_fpu()`（CPACR + FPCCR 只清 LSPEN）；`PendSV` 帧类型感知（扩展帧 `vstmdb/vldmia` S16–S31、重建 `EXC_RETURN`）；修启动 `svc`/SysTick 尾链。证据：QEMU ARM **37/37**（debug/release/英文）含 `api.fpu_context_saved_on_switch`（debug `fpu_frame_saves=20`、release `14`，逐位正确）、RISC-V 32/32；F407/H743 各 release 构建 0 warning。**F407 实机待复测**。 |

| 2026-12-20 | **实机复测 + KI-031 取证**（无代码改动） | F407 `./scripts/hw.sh --selftest --speed 1000` release **37/37 全过**（首次跑通当前全量断言，含 M8 FPU、K10 tickless、K12 护栏；日志 `docs/evidence/f407-release-selftest-2026-12-20.log`）→ M8 的"F407 实机待复测"边界关闭。F407 `./scripts/hw.sh --debug --selftest` 停滞复现；SWD 取证：`TICK_COUNT` 仍涨但 ≈572 拍/s、`ICSR` 恒 `VECTACTIVE=0x0F`、`READY=0x0003fffe`/`CURRENT=0` 不变、halt PC 全在 tick 路径 → debug 每拍内核开销 >1 ms 周期致线程饿死（详见 `docs/ki-031-reproduction.md`）。KI-031 仍 🟥 OPEN；H743 未复测。 |
| 2026-12-20 | **H743 实机复测 + KI-033 修复**（`src/arch/armv7m/mpu.rs`） | H743 release 自测修前停在 `[通过] m7.unprivileged_task_syscalls` 后的 `HardFault_`：SWD 取证 `HFSR=0x40000000`(FORCED)、`CFSR=0x01000082`(UNALIGNED)、`PC=core::fmt::write` 的 `ldr.w r1,[r2,#0x1]` 非对齐读 Flash `.rodata`、区域 1 `RASR=0x0600002b`(TEX/C/B/S=0 → Strongly-ordered)；`mpu::set_region` 的 RASR 加 `TEX=0b001`(Normal 不可缓存) 后 **H743 release 自测 37/37 全过**（FPU/tickless/护栏/非特权任务/任务参数全部通过）。H743 debug 自测仍停滞：`TICK_COUNT` ≈820–842 拍/s、`ICSR` 恒在 SysTick、`READY=0x0003fffe`、`CURRENT=0` → 与 F407 同因（KI-031 OPEN）。新登记 KI-033（🟩 FIXED）/ KI-034（🟥 OPEN：无 UsageFault/HardFault 诊断处理器）。QEMU 双 ISA 与负向全回归；F407 实机本轮未复测。 |
| 2026-12-20 | **F407 修后实机复测**（无新代码改动） | 板子换回 F407：`./scripts/hw.sh --selftest --speed 1000` release **37/37 全过**（`docs/evidence/f407-release-selftest-after-tex-fix-2026-12-20.log`；护栏 `rasr=0x10080009 cleared_for_orch=true`、FPU `fpu_frame_saves=14`、tickless `credited=20`）；`./scripts/hw.sh --debug --selftest` 仍停在 `自测套件`（KI-031）。→ KI-033 修复在 Cortex-M4（F407）与 Cortex-M7（H743）两块实机 + QEMU 双 ISA 均无回归。 |
| 2026-12-20 | **K13（节拍负载计量）+ F407 debug 实机 38/38** | 新内核模块 `kernel::tickstat`（每拍耗时/最大值/超周期计数）+ ARM `SysTick` 记账 + `[profile.dev] opt-level=1` + 断言 `kernel.tick_load_measured`。F407 实测：debug 修前 `MAX=32185 > BUDGET=16000`、98% 节拍超周期（停滞）；修后 **debug 38/38 通过**（`max=4358`）、release **38/38**（`max=4426`）。→ KI-031 🟨 MITIGATED（F407）；H743 debug 待换板复测。ARM 自测 37 → 38。 |
| 2026-12-20 | **KI-034：故障诊断处理器（`arch/armv7m/fault.rs`）** | `UsageFault`/`BusFault`/`HardFault` 处理器打印 `FAIL-FAST:` + `CFSR/HFSR/DFSR/MMFAR/BFAR` 后停机；`SHCSR` 三项全开；新负向 `--neg usage-fault`（`udf #0`）。QEMU ARM debug/release/英文均 `OK: 负向测试通过`、`CFSR=0x00010000`；负向 7 条全过；QEMU ARM 38/38、RISC-V 32/32；F407 实机 release/debug 38/38。实机负向用例待板子复位后复测（`hw.sh --neg usage-fault`）。 |
| 2026-12-20 | **K15：节拍热路径减负（最早截止缓存）** | `sched::on_tick` 未到 `EARLIEST_TIMEOUT` 时跳过每拍 O(N) 超时扫描；QEMU ARM debug ×6/release ×6 **38/38**、RISC-V 32/32、负向 8 项全过。实机 `tick_load` 对比待 F407 复位。 |
| 2026-12-20 | **K16：终止任意其它任务（KI-032）** | `kernel::waitreg` + `sched::terminate` + `tasks::task_terminate`；断言 `api.task_terminate_other`（T39，仅 ARM）通过 → ARM QEMU **39/39**（debug ×5、release ×5）、RISC-V 32/32、负向 7 条全过。实机 39/39 待 F407 复位后复测。 |
| 2026-12-20 | **K17：非特权应用创建 API + 每任务数据区（KI-001 切片）** | `tasks::task_create_unprivileged` + `UserStack1024`/`UserData256` + `TaskStack::prepare_raw` + MPU 区域 4（栈）/5（数据区）按任务装撤；断言 `m7.unprivileged_app_api`（T40）通过 → ARM QEMU **40/40**（debug ×3、release ×3）、RISC-V 32/32、负向 8 项全过。实机待复位复测；KI-001 仍 OPEN（余项见登记册）。 |
| 2026-12-20 | **F407 复位后实机全量复测：release/debug 40/40、`--neg usage-fault` 通过** | `./scripts/hw.sh --selftest` 40/40、`--debug --selftest` 40/40（`tick_load measured=true samples=150 last=2165 max=5128 budget=16000 overruns=0`；`task_terminate … idle_idx=1 idle_protected=true`；`unpriv_app … magic=0x5a5aa5a5 … ok=true`）；`--neg usage-fault` → `FAIL-FAST: UsageFault…` + `CFSR=0x00010000`，停机后 SWD 仍可读；`--app` 正常。日志 `docs/evidence/f407-*-40-2026-12-20.log`。KI-034 实机闭环；KI-031 F407 侧再次确认（H743 待换板）。 |
| 2026-12-20 | **任务大纲调整（按外部技术分析报告；只改文档，未执行）** | 新增根目录 `STATUS.md` 作为唯一当前状态入口（基线证据表 + P0–P5 任务大纲 + 归档项）；路线图顶部优先级改为 P0 硬件基线 → P1 M9 时钟 → P2 M10 SPI/DMA/IMU → P3 M11 PWM/RC → P4 M12 实时性证据 + M13 安全 → P5 M14 飞控应用；RISC-V 只做回归、内核遗留项降为按需、KI-035 归档不修；**修正文档漂移**：F407 实机 38/38→40/40（release/debug）、roadmap 基线与 debug 行、README 状态矩阵/`hw.sh` 用法注释的旧数字；回归纪律改为"每项跑一次"。 |
| 2026-12-20 | **任务大纲调整（HAL 抽象层；只改文档，未执行）** | 用户提出「接入 HAL 抽象层」：写入 `STATUS.md` §6 方案（分层 `user → drivers → hal(trait) → platform 实现 / QEMU mock`，内核/arch 不变且纯度检查扩到 `src/hal/`；推荐 `embedded-hal` 1.0 trait + 自研实现、厂商 HAL crate 不整体接管、DMA 自定义 trait；落地顺序 GPIO→Delay→SPI→mock→DMA→IMU→H743 复用）；M10 增 HAL 清单并置于 SPI 驱动之前；选型待用户确认。 |
| 2026-12-20 | **M9 前置事实确认（用户告知晶振；只改文档，未执行）** | 板上有一颗 **8 MHz** 和一颗 **32 MHz** 晶振：F407 取 8 MHz HSE（F407 HSE 上限 26 MHz，32 MHz 不能作其 HSE，待确认是否为 32.768 kHz RTC 晶振或属 H743）；M9 清单写入具体 PLL 参数（PLLM=8/N=336/P=2/Q=7 → 168/48 MHz；AHB 168、APB1 42、APB2 84；FLASH 5 WS）与实测验收。 |
| 2026-12-20 | **M9 前置事实闭环（用户确认 32.768 kHz = LSE）** | 用户确认板载晶振为 **8 MHz HSE + 32.768 kHz LSE（RTC）**：M9 用 8 MHz HSE → PLL → 168 MHz；LSE/RTC 不用于系统时钟、M9 首切片不启用（M13 若需 RTC 再立项）；H743 HSE 频率另行确认。只改文档，未执行。 |
| 2026-12-20 | **范围定案：HAL 选型 A；SPI/I2C/UART 都实现；飞控先不做** | 用户指示：晶振 32.768（= LSE/RTC，已记）；F407 采用 **A 方案**（embedded-hal 1.0 trait + 自研平台实现 + QEMU mock，不采用厂商 HAL crate）；**SPI、I2C、UART 三者都要实现**；**飞控相关（PWM/DShot/RC/IMU 业务/姿态解算）本轮先不实现**——M11/M14 暂缓，P3/P5 降后。M10 清单改写为 HAL 门面 → GPIO/Delay → SPI → I2C → UART → 外设自检示例，验收改为 QEMU mock 断言 + F407 实机各一次。只改文档，未执行。 |

## 8.5 阶段 1：硬件基础设施（**最高优先级**，2026-12-20 用户清单；当前目标板 STM32F405）

目标：让系统真正**掌握**硬件，而不只是能在硬件上运行。顺序即依赖：时钟 → 节拍校准 → 中断/GPIO → 串口/SPI/I2C → DMA → 看门狗/复位原因。每一项：代码在 `src/platform/stm32f4*`（芯片相关）+ `src/arch/armv7m/`（CPU 核相关）+ QEMU mock/断言各一次 + F405 实机一次（日志入 `docs/evidence/`，结果只写 `STATUS.md`）。

- [x] **H1 时钟树管理**（2026-12-20 实机完成，`src/platform/stm32f4/clock.rs`）：HSI / HSE / PLL / AHB / APB 分频与使能；F405 目标 HSE（频率待确认；典型 8 MHz）→ PLL → 168 MHz；`SYSCLK/HCLK/PCLK1/PCLK2` 读数接口；`CORE_CLOCK_HZ` 与实际一致；上电默认 HSI 16 MHz。
- [x] **H2 时钟初始化失败超时与回退**（2026-12-20 实机完成）：等 `HSERDY`/`PLLRDY` 带超时（有界自旋）；失败则停 PLL、`SW=HSI`、FLASH 等待周期回退、记录原因（`clock::init() -> Result<ClockInfo, ClockError>`），系统仍可跑；断言 + 实机（隔离 HSE 引脚/未焊晶振不可做 → 用强制超时 0 的注入路径验证回退分支）。
- [x] **H3 SysTick / DWT 频率校准**（2026-12-20 实机完成，断言 `m7.clock_tree_hse_pll`）：用 DWT 实测每拍周期数、1000 拍 drift；`clock::calibrate()` 给出实测 `core_hz` 与 ppm 偏差；断言范围；实机记录 F405 数据。
- [x] **H4 GPIO 驱动**（2026-12-20 实机完成：`gpio::init_alt/alt_config/pull_config`，SPI1 AF5 / I2C1 AF4 开漏+上拉 / USART1 AF7 读回）：现有 `platform::gpio` + `resolve`（输出/输入/上下拉/翻转）；补全复用功能（AF0–AF15）选择供 UART/SPI/I2C 用；实机回读验证。
- [x] **H5 NVIC 中断管理**（2026-12-20 实机完成：`src/arch/armv7m/nvic.rs`，IRQ 37 读回使能/挂起/优先级）：`arch/armv7m/nvic.rs`（使能/禁用/挂起/清除/优先级/活动位；`ISER/ICER/ISPR/ICPR/IPR`）；平台 IRQ 号常量；自测断言 + 实机（如 EXTI 或 UART RX 中断）。
- [x] **H6 UART 串口驱动**（2026-12-20 实机完成配置/发送：`src/platform/stm32f4/uart.rs`，USART1 @115200 8N1，BRR 由 PCLK2 84 MHz 计算；环回自收在 PA9–PA10 短接时实测 4/4 字节一致，现由 feature `uart-loopback-wired` 控制；结果见 STATUS）：USART1/USART2（TX/RX、波特率由 PCLK 算 BRR、8N1、轮询 + RXNE 中断）；QEMU mock 断言 + F405 实机回显一次（控制台仍走 RTT）。
- [x] **H7 SPI 驱动**（2026-12-20 实机完成发送通路：`src/platform/stm32f4/spi.rs`、断言 `m7.spi_config`；**自收需 PA7–PA6 短接**后 `hw.sh --spi-loopback`）：SPI1/SPI2 主机（CR1 分频、8 位或 16 位帧、轮询收发 + 中断/DMA 路径）；实机环回或读器件 ID 一次。
- [x] **H8 I2C 驱动**（2026-12-20 实机完成：`src/platform/stm32f4/i2c.rs`；无器件 → 断言 `m7.i2c_bus_probe` 验配置/空闲电平/NoAck 路径；`write/read` 待接器件）：I2C1/I2C2 主机（CCR/TRISE、START/ADDR/DATA/STOP、错误/超时）；QEMU mock + 实机扫描到预期地址或回读一次。
- [x] **H9 DMA 驱动**（2026-12-20 实机完成内存到内存：`src/platform/stm32f4/dma.rs`、断言 `m7.dma_mem2mem`；外设方向 DMA 待接）：DMA1/DMA2 流与通道、传输完成/错误/半传输标志、缓冲必须在 SRAM（CCM 不可 DMA）；SPI/UART DMA 收发；QEMU mock + 实机一次。
- [x] **H10 独立看门狗 IWDG**（2026-12-20 实机完成：`src/platform/stm32f4/iwdg.rs`、断言 `m7.iwdg_reset_and_cause`）：LSI 32 kHz、`Prescaler::{Div4..Div256}`、`timeout_ms(pr,reload)`、`KR=0xCCCC` 启动 → `KR=0x5555` 解锁 → PR/RLR → 等 `SR.PVU/RVU` → `KR=0xAAAA`；`reload()` 喂狗。实机：`Div32/RLR=100`（超时约 101 ms）喂狗 5 次每次约 40 ms **存活约 200 ms > 超时**（证明 `reload()` 真的生效），停止喂狗后芯片被 IWDG 复位。
- [x] **H11 硬件复位原因检测**（2026-12-20 实机完成 IWDG 复位路径；`software_reset()` 软复位仍 `NOT VERIFIED`）：`RCC_CSR` 的 `PINRSTF/PORRSTF/BORRSTF/SFTRSTF/IWDGRSTF/WWDGRSTF/LPWRRSTF` 读取 + `RMVF` 清除；`reset_cause()` 返回 `ResetCause` 枚举（优先级 IWDG>WWDG>SFT>LPWR>BOR>PIN>POR）。实机：IWDG 超时复位后 `cause=IndependentWatchdog`、`RCC_CSR.IWDGRSTF` 置位、`csr_flags=0x34000000`（累积 PIN|SFT|IWDG），`clear_reset_flags()` 后读回 `0x00000000`。**实测纠正：STM32F4 的 `RMVF` 在 bit24（`0x0100_0000`）而非常见文档的 bit2**——候选位 2/8/16 写入后 `RCC_CSR` 仍为 `0x3E000000`，写 bit24 后才清零。**阶段 1 H1–H11 至此全部完成**；边界：`software_reset()`、USART/SPI+DMA 外设方向、I2C `write/read`、UART/SPI 环回自收待接线/器件。

**前置事实待用户确认**：F405 具体型号（丝印，决定 probe-rs 芯片名与 Flash/RAM 容量）与板载 HSE 晶振频率（及是否有 32.768 kHz LSE）。

## 9. 调整后的优先级与任务大纲（2026-12-20 按外部技术分析报告调整；原 STATUS.md §3 迁入）

原则：不再横向加架构/内核特性；以 **STM32F407/H743 实机为主线**，沿「时钟 → HAL/外设 → 输入输出 → 安全/时序证据 → 应用」推进；RISC-V 只做共享内核回归（32/32）。内核遗留项（KI-001 余项、KI-002 死锁检测/天花板、K15 再优化等）**降为按需**。

| 优先级 | 任务 | 内容与验收（实机证据为准） | 状态 |
| --- | --- | --- | --- |
| P0 | 保住硬件基线可信 | H743 接回后 `./scripts/hw.sh --chip h743 --selftest`（一次）→ `--debug --selftest` → `--neg usage-fault`，结果入 `docs/hardware-validation.md`；SWD 异常按 `docs/stm32f407-port-log.md` §8 恢复，不误判为内核错误 | 待换板 |
| P1 | M9 时钟系统（F407 8 MHz HSE → PLL 168 MHz，Flash 等待周期） | 参数与验收见 §4 M9；LSE 32.768 kHz 仅 RTC，不用于系统时钟，M9 不启用；`realtime` DWT 实测（不是外推） | 未开始（下一步） |
| P2 | M10 最小外设驱动框架：**HAL 抽象层（选型 A 已定案）→ SPI → I2C → UART** | `src/hal/`（`embedded-hal` 1.0 trait：`digital::{InputPin,OutputPin}`、`spi::{SpiBus,SpiDevice}`、`i2c::I2c`、`serial::{Read,Write}`、`delay::DelayNs` + 自定义 `hal::{Dma,Irq}`）+ F407 寄存器实现 + QEMU mock；不采用厂商 HAL crate；纯度检查扩到 `src/hal/`；QEMU mock 断言 + F407 实机各一次 | 未开始 |
| P3 | M11 输入/输出链路（PWM → RC → DShot） | **暂缓**（用户 2026-12-20：飞控相关先不实现）；等 HAL + 时钟稳定后再启动 | 暂缓 |
| P4 | M12 实时性证据 + M13 安全（Watchdog/failsafe/参数存储） | 中断延迟、最长关中断/临界区、高负载最坏切换、栈水位、H743 实测；仅按需推进 | 未开始 |
| P5 | M14 飞控应用层（姿态估算/PID/控制分配/遥测） | **暂缓**（飞控相关先不实现） | 暂缓 |
| — | 归档 / 按需 | KI-035（QEMU 偶发）归档不修；KI-001 余项、KI-002/KI-004/KI-012/KI-013/KI-014、K15 再减负：仅当链路需要时再做 | 归档/按需 |

**HAL 方案要点**（`src/hal/` 新目录；`src/drivers/` 芯片无关驱动；`src/platform/stm32f407|h743` 寄存器实现；`qemu_*` mock；`src/kernel/`、`src/arch/` 不动）：HAL 实现属特权代码，不向非特权任务直接暴露外设（KI-001）；不引入 async 执行器。
**F407 外设映射（引脚以实际接线为准，待用户确认）**：SPI1/SPI2（PA5/PA6/PA7、PB13/PB14/PB15，片选走 `OutputPin`）、I2C1/I2C2（PB6/PB7、PB10/PB11）、USART1/USART2（PA9/PA10、PA2/PA3）；控制台仍走 RTT，UART 只作外设。
| 2026-12-20 | **SSOT 整理：本文件由 `flight-controller-roadmap.md` 更名** | 职责收敛为"未来计划"：§1 当前基线移出（指向 `STATUS.md`/`docs/hardware-validation.md`）；原 `STATUS.md` §3 的 P0–P5 大纲与 HAL 方案迁入 §9；实机命令改为 `./scripts/hw.sh`。 |
| 2026-12-20 | **H743 接入 + 晶振事实（用户告知；只改文档，未执行测试）** | 用户 17:04 告知 H743 已接入，板载 **25 MHz HSE + 32.768 kHz LSE**；硬件事实写入 `docs/hardware-validation.md` §1，STATUS §6/§10 更新为「已接入、待复测」；H743 PLL 方案列为 M9 F407 完成后的后续项。 |
| 2026-12-20 | **H743 实机 P0 复测完成（各一次）+ KI-031 闭环** | `./scripts/hw.sh --chip h743 --selftest` release **40/40**；`--debug --selftest` **40/40**（`tick_load max=10714 < budget=64000 overruns=0`）→ KI-031 **🟩 FIXED**（F407+H743）；`--neg usage-fault` 通过（`CFSR=0x00010000`、HFSR 0）；`--realtime` 首次实测：tick spread 33 周期（515 ns）、1000 拍 drift +7015~+7403 ppm、ipc wake avg 90.8 µs、单次切换估计 33.95 µs（HSI 64 MHz 空载）。日志 `docs/evidence/h743-*-2026-12-20.log`；无代码改动。 |
| 2026-12-20 | **阶段 1「硬件基础设施」清单落盘（用户最高优先级；未开始实现）** | 目标板改为 **STM32F405**（2026-12-20 18:26 用户告知；SWD 实测 CPUID 0x410FC241、IDCODE 0x413、RCC_CR 0x1F2E = HSI 16 MHz 未开 HSE；型号丝印与 HSE 晶振待确认）；新增 §8.5 H1–H11：时钟树 / 超时回退 / SysTick+DWT 校准 / GPIO / NVIC / UART / SPI / I2C / DMA / IWDG / 复位原因；F405 平台支持尚未新增（计划与 F407 共享 F4 代码）。 |
| 2026-12-20 | **阶段 1 起步：新增 `platform-stm32f405`（与 F407 共享 `src/platform/stm32f4.rs`）+ F405 实机基线** | 新 `src/platform/stm32f4.rs`（F407 原实现参数化）、`stm32f405.rs`/`stm32f407.rs` 薄包装、`link/stm32f405/memory.x`（Flash 1024K / RAM 128K / CCM 64K）、`Cargo.toml` feature、`build.rs`、`hw.sh --chip f405`（probe-rs `STM32F405RG`）；rtt/selftest 的 `.ccmram` 属性扩到 F405。`./scripts/hw.sh --chip f405 --selftest --speed 1000` → release **40/40** 实机通过（HSI 16 MHz，日志 `docs/evidence/f405-release-selftest-40-2026-12-20.log`）；F407 release 构建通过、QEMU ARM 40/40 无回归。H1–H11 中 H1 时钟树尚未实现。 |
| 2026-12-20 | **阶段 1 H1/H2/H3 完成：F405 时钟树 HSE 8 MHz → PLL 168 MHz + 超时回退 + DWT 校准（实机 41/41）** | 新 `src/platform/stm32f4/clock.rs`（`init_with_timeout`：HSERDY/PLLRDY/SWS 均有界等待，失败 `enter_hsi_fallback()` → HSI 16 MHz + 记录错误码；`info()` 读 RCC_CFGR 算 AHB/APB；`selftest_fallback_probe()` 注入 0 超时）；`stm32f4.rs::init` 先 `clock::init()` 再按实际 SYSCLK 重装 SysTick；`platform::core_clock_hz()` 运行期频率，`realtime.rs` 改用它；新断言 `m7.clock_tree_hse_pll`（仅 F405/F407）。F405 release **41/41**：`src=HsePll sysclk=168000000 p1=42000000 p2=84000000 latency=5 fallback_ok=true restored=true calib_avg=168001/168000 dev=0 ok=true`（`docs/evidence/f405-release-selftest-41-clock-2026-12-20.log`）；`--realtime` @168 MHz：tick avg 167973 cy（-27）、spread 37 cy（220 ns）、drift +1015~+2945 ppm、ipc_wake 13.5 µs、单次切换估计 5.6 µs（`f405-realtime-168mhz-2026-12-20.log`）。回归：QEMU ARM 40/40、RISC-V 32/32、F407/H743 release 构建通过。 |
| 2026-12-20 | **阶段 1 H4 GPIO 复用 + H5 NVIC 完成（F405 实机 42/42）；修 KI-036（tickless 批量到期立即重装 SysTick）** | `src/platform/gpio.rs` 新增 `AltDrive`、`init_alt(pin, af, drive, pull)`（MODER=10、OTYPER、PUPDR、AFR[0/1]）、`alt_config()`、`pull_config()`；新 `src/arch/armv7m/nvic.rs`（ISER/ICER/ISPR/ICPR/IABR/IPR 读回与管理）；`arch/armv7m/mod.rs` `pub mod nvic`；selftest 新断言 `m7.gpio_alt_and_nvic`（SPI1 PA5/6/7 AF5、I2C1 PB6/7 AF4 开漏+上拉、USART1 PA9/10 AF7；非法 AF 拒绝；NVIC IRQ37 挂起/清/使能/优先级/禁用）。**KI-036**：SysTick 批量到期分支在补记后立即 `cpu::tick_rearm()` —— 此前要等空闲任务再次被调度才恢复逐拍，期间节拍按拉长周期走（实测 RVR=0x5207F=336000 周期/拍 → 500 Hz，H3 校准因此量到 2×）。F405 release **42/42**（`docs/evidence/f405-release-selftest-42-gpio-nvic-2026-12-20.log`）；`--realtime` 复测 tick avg 167973 cy、drift +1008~+2347 ppm、ipc_wake 13.46 µs、单次切换估计 5.51 µs（`f405-realtime-168mhz-after-tickless-fix-2026-12-20.log`）。回归：QEMU ARM 40/40、RISC-V 32/32、F407 构建通过。 |
| 2026-12-20 | **阶段 1 H6 UART 完成（F405 实机 43/43，PA9/PA10 短接环回）** | 新 `src/platform/stm32f4/uart.rs`：`Instance::{Usart1,Usart2,Usart3}`（基址/APB 时钟/NVIC 号 37/38/39）、`compute_brr(pclk,baud)=(pclk+baud/2)/baud`（OVER8=0 16×USARTDIV）、`init(inst,tx,rx,baud)`（AF7 推挽 TX/上拉 RX → 开时钟 → BRR → CR1=UE\|TE\|RE）、`write_byte/flush/try_read_byte/read_byte_timeout(自旋上限)/write`、`brr()/effective_baud()/cr1()/status()`、`enable_rx_irq()/disable_rx_irq()`（RXNEIE + NVIC 优先级 0x80）。新断言 `m7.uart_loopback`（仅 platform-stm32f405，需外部 PA9–PA10 短接）：`brr=729(expect 729) eff=115226 err_permille=0 cr1=0x200c sent=4 recv=4 got=0x55,0xaa,0x5a,0xa5 tc_ok=true no_errors=true ok=true`。首次实现"连发 4 个再读"得 recv=0（单字节 RDR 无 FIFO → ORE 溢出）→ 改为逐字节发一个读一个。F405 release **43/43**（`docs/evidence/f405-release-selftest-43-uart-2026-12-20.log`）；QEMU ARM 40/40、RISC-V 32/32、F407 构建通过。 |
| 2026-12-20 | **H7 SPI 代码完成（实机待补）；脚本变量拼接健壮性修复** | 新 `src/platform/stm32f4/spi.rs`：`Instance::{Spi1,Spi2,Spi3}`（基址/APB 时钟/RCC 位）、`Config::mode0(div_log2)`/`mode0_loopback`、`init`（AF5 复用 + CR1：MSTR\|SPE\|SSM\|SSI + BR + 可选 BIDIMODE/BIDIOE）、`transfer_byte`（等 TXE→写 DR→等 RXNE→读 DR，含 OVR/MODF/FRE 错误判定）、`wait_idle`（BSY=0）、`cr1/cr2/sr/clock_hz`；断言 `m7.spi_loopback`（读回 CR1 的 BR/MSTR/SPE/BIDIMODE/BIDIOE、`clock_hz == pclk2/16`、内部自环发 4 收 4）。F405 release 构建通过；`probe-rs list` 因断电后 J-Link 未枚举 → 实机未跑（`NOT VERIFIED`）。脚本修复：`$VAR` 后紧跟全角字符时在 `LC_ALL=C` 下被并入变量名（bash 3.2 `unbound variable`），`run.sh`/`hw.sh`/`status.sh` 全部改为 `${VAR}`。 |
| 2026-12-20 | **H7 SPI 实机验证（发送通路/寄存器）** | J-Link 恢复后 `./scripts/hw.sh --chip f405 --selftest` → **44/44**：`[diag] spi cr1=0x035c br=3 clock_hz=5250000 (pclk2/16=5250000) sent=4 idle_ok=true no_errors=true sr=0x0002 wired=false ok=true`。发现两点：① STM32F4 在 `BIDIMODE/BIDIOE`（单线双向输出）下接收端不装载 RDR（实测 `sent=0`）→ 不能当内部自环用；② PA7/PA6 未短接，MISO 悬空读 0 → 自收无法验证，故断言拆成 `m7.spi_config`（无需接线）与 `m7.spi_loopback`（需 `Cargo.toml` feature `spi-loopback-wired`，由 `hw.sh --spi-loopback` 打开）。日志 `docs/evidence/f405-release-selftest-44-spi-2026-12-20.log`。 |
| 2026-12-20 | **阶段 1 H8 I2C 完成（F405 实机 45/45；总线上无器件）** | 新 `src/platform/stm32f4/i2c.rs`：`Instance::{I2c1,I2c2,I2c3}`（APB1）；`timing(pclk1,speed)`：100 kHz → `CCR=pclk/200k=210、TRISE=MHz+1=43`，400 kHz → `CCR=pclk/1.2M=35、TRISE=13`；`init`（AF4 开漏 + 上拉、SWRST、CR2.FREQ=42、CCR、TRISE、CR1=PE\|ACK）；`probe(addr7) -> Probe::{Ack,NoAck,Timeout,BusError}`（START→SB→地址→ADDR/AF→清 AF+STOP→BUSY 清零）；`write/read`（START/ADDR/字节/ACK/NACK/STOP；未接器件未验证）。断言 `m7.i2c_bus_probe`：`timing_ok=true cr1=0x0401 cr2=0x002a ccr=210 trise=43 scl_high=true sda_high=true probe_3c=NoAck sr1=0x0000 sr2=0x0000 ok=true`。F405 release **45/45**（`docs/evidence/f405-release-selftest-45-i2c-2026-12-20.log`）。用户指示：QEMU 不频繁跑、I2C 无设备。 |
| 2026-12-20 | **阶段 1 H9 DMA 完成（F405 实机 46/46）；H6 环回断言改为可选 feature** | 新 `src/platform/stm32f4/dma.rs`：`Controller::{Dma1,Dma2}`、`Stream::new(ctrl,0..=7)`（LISR/HISR/LIFCR/HIFCR 6 位标志组、CR/NDTR/PAR/M0AR/FCR 偏移）、`configure(dir,pinc,minc,items,par,m0ar,channel)`、`enable/disable/clear_flags/flags/wait_done`、`mem_copy_words`（仅 DMA2 支持 MEM2MEM：DIR=10、PINC+MINC、32 位、PL 高）；断言 `m7.dma_mem2mem`：`in_sram=true copy_ok=true equal=true ndtr=0 en_off=true dma1_rejected=true cr=0x00025690 ok=true`（测试缓冲缩为 8 字：16 字时 F405 SRAM 溢出 28 B；缓冲在 SRAM，CCM 不可 DMA）。**H6**：断电重插后 PA9–PA10 不再短接（`recv=0` 两次）→ 拆为 `m7.uart_config`（始终编译，配置/发送）与 `m7.uart_loopback`（feature `uart-loopback-wired`，`hw.sh --uart-loopback`）。F405 release **46/46**（`docs/evidence/f405-release-selftest-46-dma-2026-12-20.log`）。QEMU 仅编译检查（用户指示不频繁跑）。 |
| 2026-12-20 | **阶段 1 H10 IWDG + H11 复位原因完成（F405 实机全部断言通过）；阶段 1 H1–H11 全部完成** | 新 `src/platform/stm32f4/iwdg.rs`：`Prescaler::{Div4..Div256}`、`LSI_HZ=32_000`、`timeout_ms`、`start(pr,reload)`、`reload()`、`status/reload_value/prescaler_code`；`ResetCause`、`reset_flags/reset_cause/clear_reset_flags/raw_csr/software_reset`（后者未烧录验证）。断言 `m7.iwdg_reset_and_cause`（仅 F405；`.uninit` 魔数标记跨复位；一次自测两次启动：喂狗存活约 200 ms 后停止喂狗 → IWDG 真实复位 → 第二次启动 `cause=IndependentWatchdog csr_flags=0x34000000 cause_ok=true flags_after=0x00000000 flags_cleared=true ok=true`）。**发现并纠正：STM32F4 `RCC_CSR.RMVF` = bit24（`0x0100_0000`），不是 bit2**。日志 `docs/evidence/f405-release-selftest-47-iwdg-2026-12-20.log`。QEMU 仅编译检查。下一步：可选补测 → 阶段 2 HAL（选型 A）。 |
| 2026-12-21 | **阶段 2 HAL 门面接入（选型 A）：`src/hal/` + 平台绑定 + mock + 纯度检查；QEMU ARM 41/41** | 新增 `src/hal/{mod,mock,serial,dma,irq,stm32f4}.rs`；`embedded-hal = "1.0.0"`（feature `hal`，进默认 feature）；`stm32f4.rs` 把 H4–H9 驱动包成 trait（`GpioPin`/`Spi`/`I2c`/`Serial`/`DwtDelay`/`DmaMem2Mem`/`Nvic`）；新断言 `hal.mock_traits`（平台无关 mock）与 `m7.hal_stm32f4`（实机绑定，待跑）；`run.sh --check` 增 HAL 纯度检查；`scripts/hw.sh` 带 `hal` feature。证据：QEMU ARM `./run.sh --check --selftest` = 41/41；RISC-V 32/32 不变；F405 release 编译链接通过。**实机未跑**：`probe-rs list` → `No debug probes were found`（J-Link 未接入）。 |
| 2026-12-21 | **HAL 门面 F405 实机验证通过（release 49/49 = 47 + `hal.mock_traits` + `m7.hal_stm32f4`）** | 用户接回 J-Link 后实跑一次：`[diag] hal_stm32f4 gpio=true serial=true spi=true i2c=true delay=true(dt=168029) dma=true nvic=true ok=true`。调试期修两处自测断言：NVIC 段先使能后置挂起 → 无 handler 的 IRQ 37 进 DefaultHandler 自旋（改为禁用态挂起/清除再使能读回）；SPI 段 `mode0(3)` 实为 /8（10.5 MHz），期望 /16 应传 `mode0(4)`。驱动代码未改。日志 `docs/evidence/f405-release-selftest-49-hal-2026-12-21.log`。 |
| 2026-12-22 | **阶段 2 HAL `SpiDevice<u8>` + 软件片选完成（F405 实机全部断言通过；QEMU ARM mock 同过）** | 新 `src/hal/spi.rs`：`CsSpiDevice<B, CS, D>`（总线 + `OutputPin` 片选 + `DelayNs`；低/高有效；出错也释放 CS；`CsStats`）；`hal::stm32f4::spi_device(bus, cs_pin)`（`SpiDeviceCs = CsSpiDevice<Spi, GpioPin, DwtDelay>`）；`MockPin` 改错误类型为 `HalError` + `history()`。断言 `hal.mock_traits`/`m7.hal_stm32f4` 各增 `spidev` 段（实机 SPI1 + PA4 片选，事务 `Ok`、统计 1/1/1、事务后 PA4 ODR 读回高）。F405 release 实机复验通过（`spidev=true`；日志 `docs/evidence/f405-release-selftest-49-spidev-2026-12-22.log`）；QEMU ARM 复跑通过（首次 `sched.delay_accuracy` late 为 KI-035 归档类）；RISC-V 回归不变。 |
| 2026-12-22 | **HAL 参考调研（ChibiOS/HAL、FreeRTOS 生态）→ 差距清单文档；无代码改动** | 新 `docs/hal-landscape-chibios-freertos.md`：基于实际抓取的 ChibiOS `hal.h`/`hal_pal.h`/`hal_spi.h`/`hal_serial.h` 与 FreeRTOS-Kernel 目录/README，给出对比总表、差距 G1–G12（`src/drivers/` 为空、无中断驱动 I/O、无调用方超时/异步、`Copy` 句柄无并发保护、无统一初始化/生命周期、无板级描述、错误模型偏粗、外设 DMA 未接入等）、可借鉴/不照搬清单与决策点 Q1–Q6。按用户 2026-12-22 规范本轮未 push。 |
| 2026-12-22 | **架构重构 M1：备份 → Board/HAL/Driver/Application 分层落地（分支 `refactor/architecture-m1`，M1 收尾时为本地提交）** | 备份 bundle+快照已验证；Board 层 `boards/kestrel_f405` + `boards/qemu_mock`（仅仿真）；应用迁到 `applications/`（`examples/my_led.rs` 改用 Board 资源，任务/行为不变）；Driver 最小切片 `drivers/official/jedec_id.rs`（mock 验证，实机数据 NOT VERIFIED）；纯度检查扩到 drivers/boards/applications；新增 `docs/architecture/` 架构文档。F405 实机 release 自测全部断言通过、`--app` 烧录运行；QEMU ARM/RISC-V 通过。未完成：Workspace 拆分、独立应用工程、`kestrel::init()`、H743 Board/HAL。 |
| 2026-12-22 | **架构加固 M1.1（Architecture Hardening）收尾：Board feature 互斥/合法性强制、证据口径统一、资源所有权审查、多核约束；分支 `refactor/architecture-m1` 已普通 fast-forward 推送（未合并 main）** | 被测源码 `ff06335`。`src/lib.rs` 三组 `compile_error!`（两 Board 同选 / `board-qemu-mock` + 硬件平台 / `app` 无 Board）；`scripts/hw.sh --chip h743 --app` 提前拒绝；`src/selftest.rs` Board 段按 `board-*` 条件编译（H743 `hal,selftest` 标 n/a，并修复其编译）。编译矩阵 `docs/evidence/m1-1-board-feature-matrix-2026-12-22.log`（P1–P7 正例通过、N1–N8 负例按预期失败）。证据口径：F405 日志改名 `49-board`、`results.jsonl` 引用同步、已删除调试日志路径改 `-`、JEDEC mock 回环不标为真实器件验证。新文档 `docs/architecture/resource-ownership.md`（审查：句柄 `Copy`/可重复获取、外设无占用标记、DMA 无分配器、NVIC 无 handler 注册 —— 均未解决，未实现框架）与 `docs/architecture/multicore-constraints.md`（C1–C7 + 逐模块约束与全局审计；未实现 SMP）。验证结果见 `STATUS.md` §3/§4/§5.1/§12 第四十九轮。未完成：资源管理框架、SMP、H743 Board/HAL/`--app`、Workspace 拆分。 |
| 2026-12-22 | **资源所有权 M1.2（Resource Ownership）：Board→Task 所有权链路闭环（分支 `refactor/architecture-m1`，被测源码 `8f1ec40`）** | Phase A 审计 `docs/architecture/m1-2-resource-audit.md`；Phase B 设计+两路架构评审 `docs/architecture/m1-2-ownership-design.md`；Phase C：`Board::claim()` 唯一 + `!Copy` + `split()` 资源包装；`GpioOutput/GpioInput` + `hal::pin` 引脚/外设实例占用；SPI 去 Copy、`CsSpiDevice` 独占 / `SharedSpiBus` 一总线多设备整段持 `BusLock`（错误先尽力 flush 再释放 CS）、`SharedI2c` 固定地址；`Serial: !Copy`；`DmaMem2Mem::claim`；`hal::irq::Claim`/`IrqLine`；`DeviceSlot<T>` 一次性交接，`my_led` 任务不再取 Board。验证（`8f1ec40`）：F405 实机 release 自测通过（日志 `docs/evidence/f405-release-selftest-49-ownership-2026-12-22.log`）、F405 `--app` 运行（`docs/evidence/f405-app-board-my-led-m1_2-2026-12-22.log`）、QEMU ARM 纯度+自测通过、RISC-V 回归通过；F407/H743 仅编译。未实现/风险：任务终止不 Drop 占用泄漏、Drop 不 deinit、直调 Platform/Arch 绕过登记、IRQ 无动态 handler、UART 无 TX/RX split、I2C 无 repeated START（M2-03 起已支持相邻 `Write→Read` 合并）、DMA 仅 MEM2MEM、共享总线无跨任务并发压测、SMP 未实现。结果见 `STATUS.md` §3/§4/§5.1/§12 第五十轮。 |
| 2026-12-22 | **M2 HAL & Platform 增强（M2-01..M2-09）：收尾并冻结基线（分支 `refactor/architecture-m1`，被测源码 `d6e98bb`）** | Phase A 审计 `docs/architecture/m2-01-hal-api-audit.md` → Phase B 设计 `docs/architecture/m2-hal-platform-design.md`（两路评审「有条件通过」，M1–M11 落实）→ Phase C 实施（`2a31b6c`：`arch/armv7m/irq.rs` 分发器/注册表、`platform/stm32f4/{rcc,pinmux,exti,timer,clock}`、`hal/{timer,clock,reclaim}.rs`、`ExtiInput`/`HardwareTimer`/`Spi` 位宽位序与 DMA/`I2c` repeated START/`Serial` 中断环与 DMA/`close()`、内核 `in_isr`+`task_exit` 钩子、`mod m2` 八项断言）→ 补修 `d6e98bb`（H743 `init()` 装 `install_in_isr`；删除 `ds_ok`/`dma_ok` 恒真占位）→ Phase D 取证：F405 实机 `57/57` @ `2a31b6c`、F407 实机 `55/55` + `--app` ran @ `d6e98bb`、QEMU ARM `41/41`+三项纯度、RISC-V `32/32`。**M2 冻结口径**：实机断言只证明 L2（配置/握手/内部自收/管理路径）；SPI 数据面、外设方向 DMA 数据面、I2C 数据相位、EXTI 真实边沿 = NOT VERIFIED（等外部硬件）。文档：`m2-07-platform-organization.md`、`m2-08-verification-system.md`。KI-037（取证 attach 瞬态）登记，不阻塞。 |
| 2026-12-23 | **M3-4-D：DPS310 首个真实传感器驱动 + 工程教学文档**（承接第五十二轮 M3-4-C Driver 基础设施；分支 `refactor/architecture-m1`，被测源码 `eaef34a`） | 硬件事实（用户确认，未扫描地址）：DPS310XTSA1 接 I2C1，**SCL=PB8 / SDA=PB7**，SDO 10 kΩ 下拉 → 7 位地址 **0x76**，无 IRQ。驱动 `drivers/official/dps310/`（`mod/regs/calib/calc/config/error`）：产品 ID 字段比较、18 字节校准块解码、温度/压力整数精确有理数补偿、配置校验（忙时 ≤ 990 ms 等）、`identify/init/read_raw/poll_raw/sample/poll_sample/recover/reconfigure/reset/apply_temperature_correction`；HAL 增 `hal::i2c::I2cTarget`、`MockI2c` 寄存器文件 8→128 字节 + `fail_next`；Board I2C1_SCL **PB6→PB8**、`DEVICES`=baro0/dps310/I2C1/0x76、`HalI2cBus`/`HalDelay`/`HAL_DELAY`；应用 `applications/examples/baro_logger.rs`（查表取地址 → 取资源 → 显式 `init()` → 200 ms 采样 → 错误恢复）。**实机偶发失败与修复**：`MEAS_CFG` 两次写太近会偶发不生效（读回 `0xC0`，ctrl 位 0）→ 写间隔 1 ms + 回读校验 + `Error::ModeRejected` + `Dps310::reset()`；记录 `docs/evidence/f405-selftest-d-round2-anomaly-2026-12-23.md`（含轮 2 原始日志被同名覆盖的取证失误说明）。验证 @ `eaef34a`：F405 实机 release **89/89 ×3 连续**（真实器件 `0x0D=0x10`、`c0=199 c1=-255 c00=78232`、温度 ~7.7–10.3 °C、气压 ~102 300 Pa、`stalls=0`）、`--app` 39 笔真实样本、IWDG 负向 **PASS**、QEMU ARM **66/66**、QEMU RISC-V **35/35**、`./run.sh --check` 全绿。文档：`m3-4-d-dps310-audit.md`（A 审计 + 阶段 F 回填）、`m3-4-driver-design.md` §16、`docs/tutorials/dps310-driver-development.md`（10 章工程教学）、`STATUS.md` §12 第五十三轮。**边界（如实）**：实机不做错误注入（由 mock 断言覆盖）；`apply_temperature_correction()` 本机未触发（`0x32=0x02`）；无 DRDY/中断、无 FIFO、无 SPI、无其他传感器；未推送远端。 |
| 2026-12-24 | **应用示例清理：删除 `my_led`（用户指示；分支 `refactor/architecture-m1`，被测源码 `0a5b827`）** | 删除 `applications/examples/my_led.rs`；`applications/mod.rs` 移除 `mod my_led` 与被注释的启动调用，F405 只消费 `i2c1` 给 `baro_logger`，非 F405 不消费资源（QEMU/RISC-V `--app` 横幅后 idle）；同步 README/架构文档/教学文档/Board 注释。验证：QEMU ARM `66/66`（纯度五项 OK）、QEMU RISC-V `35/35`、QEMU ARM/RISC-V `--app` 横幅后 idle（`timeout 25` 收尾）；**F405 实机未复测**（`probe-rs list` 无探针 → NOT VERIFIED，实机基线仍为 `eaef34a` 89/89 ×3）。证据：`docs/evidence/qemu-arm-selftest-my-led-removed-2026-12-24.log`、`docs/evidence/qemu-riscv-selftest-my-led-removed-2026-12-24.log`、`docs/evidence/qemu-arm-app-my-led-removed-2026-12-24.log`、`docs/evidence/qemu-riscv-app-my-led-removed-2026-12-24.log`；`results.jsonl` 删除 1 条无日志的试跑记录（如实）并新增 4 条。 |
| 2026-12-25 | **ARCH-PORT-001 Phase 1：离线 MCU 移植复杂度审查与架构优化设计（审查基线 `23e688e`；仅文档，未改代码）** | 10 份交付物 `docs/architecture/port-001-*.md`：审查报告、`platform-diff-f4-h743`、`boundary-audit`、`mcu-porting-template`、`board-config-design`、`hal-config-api-design`、`driver-reuse-audit`、`issue-priority`、`offline-verification`、`hw-verification-checklist`。核心发现：P-01（Board 时钟/节拍声明无消费者）、P-02（platform feature 判定散落 13 文件）、P-03/P-04（H743 仅 157 行桩平台、无 HAL 适配器/Board → 异族 MCU ≈6.5k 行）、P-07/P-08（SpiConfig/DmaConfig 仍是 F4 类型别名、SPI 用分频指数）、P-10（Board 绑定 F4 family）。正面：DPS310 驱动只依赖 HAL trait，跨 MCU 零改动复用。离线验证：9 个合法 feature 组合编译通过、4 个非法组合被 `compile_error!` 拒绝、QEMU ARM 纯度 4 项 OK + 66/66；`docs/evidence/port-001-offline-verification-2026-12-25.log`。**无实机验证（无板）**；S1–S5 改造建议待负责人评审，未实施。 |
| 2026-12-25 | **ARCH-PORT-001 S1：Board 配置事实源贯通（P-01/P-12/P-13/P-18/P-21；分支 `refactor/architecture-m1`，被测源码 `416e79f`）** | `platform::config::{ClockSpec,ClockSpecError,validate}`；F4 `clock::{plan_for,spec_supported}`+`init(spec)`+`UnsupportedSpec`(回退 HSI)；H743/两个 QEMU 平台 `DEFAULT_CLOCK`+`init_with`；**Board `CLOCK` 为唯一时钟事实源**（`runtime::boot` 在 `Board::claim` 前取常量传给 `platform::current::init_with`，顺序不变；无 Board 用平台 `DEFAULT_CLOCK`，取值等价改造前 → F405/F407 兼容）；`BoardConfig` 删除 4 个死字段；`console.rs` 与 `platform::CONSOLE` 编译期一致性断言；新增 `docs/architecture/hal-wait-semantics.md`；`hw.sh` 自动落盘证据、`status.sh` 拒绝无日志记录。验证（**无探针，实机 NOT VERIFIED**）：10 个特性组合 `cargo check` 全 rc=0；编译期断言实测拦截非法时钟（E0080 ×2）；QEMU ARM **67/67**、QEMU RISC-V **36/36**（各 +`m1.clock_spec_validation`；RISC-V 因触达 `src/runtime.rs` 按规则 9 回归）；纯度 4× OK。待实机：F405 预期 90/90、F407 预期 56/56。报告 `docs/architecture/port-001-s1-report.md`；`STATUS.md` §12 第五十六轮。 |
