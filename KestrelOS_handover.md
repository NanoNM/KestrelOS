> **状态快照（2026-12-19 第十四轮文档同步）**：本手册是历史交接记录（各节写于当时）。**当前**能力与边界请以
> `docs/kernel-completion-plan.md`（K1–K12：K1–K11 ✅、K12 部分——每任务栈底护栏已落地）、
> `docs/known-issues.md` §1（🟥 仍 OPEN 项）与 `README.md`「状态矩阵」为准。
> 相对早期章节已过时的要点：ARM 目标现为 `thumbv7em-none-eabihf` 且** FPU 上下文已实现**（K9，KI-007 已修）；
> 互斥锁已可 `lock_timeout` 并有 `RecursiveMutex`（K8，KI-002 仅剩死锁检测/天花板）；`tasks::task_delete_self()` 可自删除并复用槽位/栈块（K5/K4，栈池为 7 块三尺寸类）；
> 已提供软件定时器（K6）、任务通知（K7）、运行时统计/每任务 CPU 时间（K11）、tickless idle（K10，ARM）、每任务栈底护栏（K12 部分）；
> 自测为 ARM **37/37**、RISC-V **32/32**；**实机 F407 与 STM32H743 的 release 自测均于 2026-12-20 通过 37/37**（含 FPU/tickless/护栏；日志 `docs/evidence/`；H743 还修了 KI-033：MPU 区域属性原为 Strongly-ordered 致 M7 非对齐访问 UsageFault 升级 HardFault）。debug 自测停滞（KI-031）根因 = debug 未优化构建每拍内核开销超 1 ms 周期；2026-12-20 第十七轮 K13（`[profile.dev] opt-level=1` + `kernel::tickstat` 节拍负载计量 + 断言 `kernel.tick_load_measured`）后 F407 **debug 自测 38/38 通过**（单拍 ≤4358 周期 < 16000 预算；修前 32185 周期、98% 超周期），KI-031 记为 🟨 MITIGATED（H743 debug 待换板复测）；自测数为 **ARM 40/40**（K17 `task_create_unprivileged`/每任务数据区断言后；实机 40/40 待复位后复测）、RISC-V 32/32。KI-034 已修（第十八轮：`arch/armv7m/fault.rs` 三个故障诊断处理器 + `SHCSR` 三项全开 + 负向用例 `--neg usage-fault`，QEMU 已验证，实机负向待板子复位后补）；负向 7 条全过。开发优先级：暂停 RISC-V 新功能，集中 ARM。
>
> **板载晶振（2026-12-20 用户确认）**：8 MHz = HSE（主晶振，F407 取它 → PLL → 168 MHz：PLLM=8/N=336/P=2/Q=7，FLASH 5 WS）；32.768 kHz = LSE（RTC 低速晶振，不用于系统时钟，M9 不启用，M13 若需 RTC 再立项）。
>
> **HAL 抽象层（2026-12-20 用户定案选型 A，未实现）**：方案见 `STATUS.md` §6 —— `embedded-hal` 1.0 trait 门面（`src/hal/`）+ 平台寄存器实现 + QEMU mock，驱动放 `src/drivers/`；内核/arch 不依赖 HAL。**范围：SPI、I2C、UART 都要实现；飞控相关（PWM/DShot/RC/IMU 业务/姿态解算）本轮先不实现（M11/M14 暂缓）**。
>
> **架构重构 M1（2026-12-22，分支 `refactor/architecture-m1`，未 push/未合并 main）**：先备份（`backup/kestrelos-original-20261222-041756.bundle` + 同名源码快照，已验证；记录 `docs/architecture/backup-record.md`）再改。落地：Board 层 `boards/kestrel_f405/`（LED1 PB12 / LED2 PB13 / BUTTON PD8 / USART1 / SPI1 / I2C1，`Board::take/led_output/button_input`）+ 仅仿真的 `boards/qemu_mock/`；应用 `user/` → `applications/`（`examples/my_led.rs` 经 Board 取 HAL 资源，任务/行为不变）；Driver 最小切片 `drivers/official/jedec_id.rs`（只依赖 `hal::SpiDevice`，mock 验证，实机数据 `NOT VERIFIED`）；`run.sh --check` 增 drivers/boards/applications 纯度检查。验证：F405 实机 release 自测全部断言通过（`board=true(kestrel-f405…) drv=true`，日志 `docs/evidence/f405-release-selftest-49-board-2026-12-22.log`）、F405 `--app` 烧录运行（`docs/evidence/f405-app-board-my-led-2026-12-22.log`）、QEMU ARM 与 RISC-V 自测/应用通过。未完成：Workspace 拆分、独立应用工程、`kestrel::init()`、H743 Board/HAL。详见 `docs/architecture/` 与 `docs/context-checkpoint.md` 第四十七轮。

> **架构加固 M1.1（2026-12-22，分支 `refactor/architecture-m1`，已普通 fast-forward 推送；未合并 main）**：在 M1 既有 6 个提交之上新增提交（不改历史；被测源码 `ff06335`）。① **Board feature 强制**：`src/lib.rs` 三组 `compile_error!` —— 两 Board 同选 / `board-qemu-mock` 配任一硬件平台（F405/F407/H743）/ `app` 无任何 `board-*` 一律编译失败并给出明确中文错误；`Cargo.toml` 注明默认 features 面向 QEMU ARM（含 mock 板）、硬件构建必须 `--no-default-features` + 真实 Board；`scripts/hw.sh --chip h743 --app` 提前拒绝（exit 2；H743 暂无已验证 Board，`--selftest/--neg/--realtime` 仍可用）；`src/selftest.rs::check_hal_mock` Board 段按 `board-*` 条件编译（无 Board 的 H743 `hal,selftest` 标 `board=true(n/a (no board-* feature))`，不虚构板名；顺带修掉该组合此前 E0433），Driver mock 段保留并标注 `mock bus, NOT a real device`。规则表见 `docs/architecture/architecture-spec.md` §7。② **证据矩阵**：`docs/evidence/m1-1-board-feature-matrix-2026-12-22.log`（`ff06335` 干净树重跑；P1–P7 正例编译通过，N1–N8 负例按预期失败：含 H743 app cargo 级与 `hw.sh` 脚本级拒绝、RISC-V app 无 Board/hal、F405 板配 QEMU ARM 平台等）。③ **证据口径**：`docs/evidence/f405-release-selftest-49-board-2026-12-22.log`（原误名 `-50-board-`，实际 `自测结果 49/49`，内容未动）；`results.jsonl` 引用同步，指向已删除调试日志 `…-49-hal-diag-…` 的 2 条 superseded 记录 `log` 改 `-` 并注明；JEDEC `Ok(JedecId{0,0,0})` 明确为 `MockSpiBus` 回环、**不是真实器件验证**（真实器件 `NOT VERIFIED`）；历史提交消息 `b5f1e25` 中旧名不改历史。④ **资源所有权审查**（只审查不实现）：`docs/architecture/resource-ownership.md` —— `Board`/`BoardPeripherals`/`HalPin` 皆 `Copy`、`Board::take()` 可重复、`led_output()` 重复调用重置电平、`Spi/I2c/Serial::init` 无占用标记可重入、`CsSpiDevice` 仅 move 独占而底层 `Spi` 仍 `Copy`、DMA 无分配器（仅 `new(0..=7)` 范围检查、仅 MEM2MEM）、`Nvic` 无 handler 注册/占用；跨核资源访问安全边界 6 条；现状表全 ❌/🟨。⑤ **多核架构约束**（只加约束不实现 SMP）：`docs/architecture/multicore-constraints.md` —— 总则 C1–C7 + Scheduler/Task/Sync/IPC/Interrupt/Timer/Memory/Runtime 约束与 `static` 全局审计，**SMP 未实现**，核心模块现状仍依赖单核全局。⑥ **验证**（绑定 `ff06335`，详见 `STATUS.md` §3/§4/§5.1/§12 第四十九轮）：`./run.sh --check --selftest` → 三项纯度检查 OK + 41/41（QEMU ARM）；`./run.sh --arch riscv --selftest` → 32/32；F405 实机 release `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 45` → 49/49，新日志 `docs/evidence/f405-release-selftest-49-board-m1_1-2026-12-22.log`；F405 实机 `--app` → `ran`，新日志 `docs/evidence/f405-app-board-my-led-m1_1-2026-12-22.log`（LED/按键为肉眼现象，自动化只证烧录并运行）；F407/H743 release 由矩阵 P4/P5 编译覆盖（H743 本轮未实机，`NOT VERIFIED`）；`./scripts/status.sh --check` 四项 OK；`rustfmt` 新增行无差异（全仓 fmt 基线不干净，未全仓格式化）。**未完成/风险**：无资源管理框架（句柄仍 `Copy`/可重入）、SMP 未实现、H743 无 Board/HAL/`--app`、JEDEC 无真实器件、默认 `cargo build` 仍是 QEMU ARM + mock 板。
>
> **资源所有权 M1.2（2026-12-22，分支 `refactor/architecture-m1`，被测源码 `8f1ec40`）**：Phase A 审计 `docs/architecture/m1-2-resource-audit.md`；Phase B 设计 `docs/architecture/m1-2-ownership-design.md`（两路架构评审有条件通过，必须项全部落实）；Phase C 实施 + Phase D 验证（F405 实机优先）。① **Board**：`Board::claim() -> Result<Board, BoardError::AlreadyClaimed>`（`AtomicBool` 全局唯一）、`Board: !Copy` 字段私有、`split() -> BoardResources`（move-only 资源包装：`LedResource/ButtonResource/Spi1Resource/Usart1Resource/I2c1Resource`；qemu_mock 只有 led1/led2/button）；Runtime claim 失败即停机，成功后按值传入 `application::main`。② **GPIO**：`src/hal/pin.rs` 的 `PinClaim`（原始 `(port,pin)` 位图）+ `PeripheralClaim`（SPI/USART/I2C 实例位图）；`hal::stm32f4::{GpioOutput,GpioInput}`（`!Copy`、输入输出 trait 分离、`into_input/into_output` 保留占用）；`MockPin` 去 `Copy/Clone`。③ **SPI**：`Spi: !Copy`（占实例+PA5/6/7）；`spi_device(bus, cs: GpioOutput)` 独占；`SharedSpiBus::new(bus).device(cs, delay)` 一总线多设备，`SpiDevice::transaction` 整段持 `BusLock`（内核 Mutex，阻塞+优先级继承，任务上下文）→ CS 有效→操作→成功 flush/失败尽力 flush→释放 CS→解锁；`bus_mut` 仅独占设备后门。④ **I2C**：`I2c: !Copy`；`SharedI2c::device(addr7)` 固定地址句柄、事务整段持锁、地址不匹配 `Err(Config)`；**repeated START 当时不支持**（M2-03 起已支持相邻 `Write→Read` 合并），无真实从设备。⑤ **UART**：`Serial: !Copy`（占实例+TX/RX 引脚，重复 init 拒绝），保持 polling blocking；**无 TX/RX split**；Drop 只释放占用不关闭 USART。⑥ **DMA**：`hal::dma::StreamClaim`（控制器×8）+ `DmaMem2Mem::claim(index)`；仅 DMA2 MEM2MEM 阻塞拷贝，缓冲借用至完成，超时/错误先 disable；无外设 DMA/异步。⑦ **IRQ**：`hal::irq::Claim`（256 线位图）+ `IrqLine::claim(irq)`（操作只作用于自己的线、默认不使能、Drop 只释放登记不 disable）；**无动态 handler 注册框架**（静态向量表）；`Controller` 仅 `MockIrq`；`arch::nvic`/`uart::enable_rx_irq` 仍可绕过。⑧ **Application/Task**：`applications::DeviceSlot<T>`（`EMPTY→WRITING→FILLED→TAKEN`/`LEASED`；`put/take/lease` 各一次，`unsafe impl Sync` 有论证）；`my_led` 三任务各自模块私有槽（`LED1_SLOT/LED2_SLOT/BUTTON_SLOT`），入口 `take()` 把句柄 move 到任务栈；不再 `Board::take()`；任务名/栈 512/优先级 3/行为不变；`param` 传 `null_mut()` 不做类型擦除。⑨ **门禁**：`run.sh --check` HAL 扫描覆盖 `src/hal/*.rs`（排除适配器）并禁 HAL→Board；`applications/` 禁 `Board::claim|take`、`hal::stm32f4`、`hal::mock`、`board::pins`、`BOARD_PERIPHERALS`。⑩ **验证（`8f1ec40`）**：F405 实机 release 自测 `49/49 通过`（新断言：GPIO 重复占用/模式往返/Drop 重占；USART1/SPI1/I2C1 重复 init 拒绝；独占 spi_device；SharedSpiBus 两设备 PA4/PB0 交替 + 锁；SharedI2c 地址/锁；DmaMem2Mem 重复 claim 拒绝；IrqLine 37 重复 claim 拒绝），日志 `docs/evidence/f405-release-selftest-49-ownership-2026-12-22.log`；F405 `--app` `ran`，日志 `docs/evidence/f405-app-board-my-led-m1_2-2026-12-22.log`；QEMU ARM `./run.sh --check --selftest` 纯度 OK + `41/41`（ownership 段全 true；已知 KI-035 归档类一次 40/41 后复跑通过）；RISC-V `32/32`；F407/H743 仅编译检查；`status.sh --check` 四项 OK。**未解决/风险**：任务终止不 Drop → 占用泄漏到复位；Drop 不 deinit 外设；直调 Platform/Arch 可绕过登记；IRQ 无 handler 框架；UART 无 split；I2C 无 repeated START；DMA 仅 MEM2MEM；共享总线跨任务需静态存放（`DeviceSlot::lease`）且示例未用、无并发压测；mock 引脚不进物理位图；SMP 未实现；JEDEC 仍 mock 回环。详见 `docs/architecture/m1-2-ownership-design.md` §14。
>
> **HAL 参考调研（2026-12-22，只读，无代码改动）**：对比 ChibiOS/HAL（9.1.0：`halInit()`、`HAL_USE_*`、HAL API + LLD、驱动对象/队列/状态机/回调 + I-class API、OSAL 解耦）与 FreeRTOS 生态（内核不带 HAL，外设靠厂商 HAL + 中断 `FromISR` 契约；FreeRTOS-Plus-IO 官方页面/仓库本次 404 → 未核实），给出 KestrelOS 差距清单 G1–G12 与决策点 Q1–Q6：见 `docs/hal-landscape-chibios-freertos.md`。下一步方向待负责人决策。
>
> **HAL `SpiDevice<u8>` + 软件片选（2026-12-22 02:15，F405 实机 49/49 通过）**：`src/hal/spi.rs::CsSpiDevice<B, CS, D>`（`SpiBus<u8>` + `OutputPin` 片选 + `DelayNs`；低/高有效；出错也释放 CS；`CsStats`）；`hal::stm32f4::spi_device(bus, cs_pin)` 用 `GpioPin` + `DwtDelay`；`MockPin` 错误类型改 `HalError` 并加 `history()`。断言 `hal.mock_traits` 与 `m7.hal_stm32f4` 各增 `spidev` 段（实机 SPI1 + PA4）。日志 `docs/evidence/f405-release-selftest-49-spidev-2026-12-22.log`。
>
> **AI 开发任务工作流（用户 2026-12-22 约定）**：先读 `STATUS.md` → 确认 HEAD → 读实现与测试 → **只改一个明确功能范围** → 跑对应平台构建与测试（每项一次）→ 有实机条件给实机证据 → 更新 STATUS/路线图/交接文档 → 检查工作区与远端。写在 `STATUS.md` 特别规定第 8 条与 `docs/context-checkpoint.md` 顶部工作约定。
>
> **`user/my_led.rs` 用 HAL 重写（2026-12-21 02:22，F405 实机烧录运行 `ran`）**：任务循环只依赖 `embedded-hal` 1.0 trait（`blink_loop<P: OutputPin + StatefulOutputPin>`、`button_loop<P: InputPin>`）；实机 `hal::stm32f4::GpioPin`，QEMU `hal::mock::MockPin`，未启用 `hal` 的 RISC-V `--app` 退回 `platform::gpio`。日志 `docs/evidence/f405-app-hal-my-led-2026-12-21.log`。
>
> **阶段 2 HAL 门面接入（2026-12-21 01:50，代码完成；实机待探针）**：新增 `src/hal/`（`embedded-hal` 1.0 trait：`digital` 三件套、`spi::SpiBus<u8>`、`i2c::I2c<SevenBitAddress>`、`delay::DelayNs`；1.0 无 serial/DMA/IRQ → 自研 `hal::serial::{Read,Write}`、`hal::dma::MemCopy`、`hal::irq::Controller`；统一错误 `HalError`）；`stm32f4.rs` 把 H4–H9 驱动包成 trait 实现（`GpioPin`/`Spi`/`I2c`/`Serial`/`DwtDelay`/`DmaMem2Mem`/`Nvic`），`mock.rs` 平台无关 mock。断言 `hal.mock_traits`（QEMU ARM 41/41）与 `m7.hal_stm32f4`（**F405 实机通过**：2026-12-21 02:13 release 49/49，`[diag] hal_stm32f4 gpio=true serial=true spi=true i2c=true delay=true(dt=168029) dma=true nvic=true ok=true`；F407 未测）。`run.sh --check` 增 HAL 纯度检查（kernel/arch 不得依赖 HAL）；`scripts/hw.sh` 实机构建统一带 `hal` feature。详见 `STATUS.md` §5.1/§11 与 `docs/context-checkpoint.md` 第四十三轮。
>
> **H10 IWDG + H11 复位原因（2026-12-20 22:48 实机验证）——阶段 1 H1–H11 全部完成**：`src/platform/stm32f4/iwdg.rs`（LSI 32 kHz；`Prescaler::{Div4..Div256}`、`timeout_ms`、`start(pr,reload)`、`reload()`、`status/reload_value/prescaler_code`；`ResetCause` 枚举、`reset_flags/reset_cause/clear_reset_flags/raw_csr/software_reset`）。断言 `m7.iwdg_reset_and_cause`（仅 F405，一次自测两次启动：`.uninit` 魔数标记 → 第一次 `Div32/RLR=100`（约 101 ms）喂狗 5 次每次约 40 ms 存活约 200 ms → 停止喂狗被 IWDG 真实复位 → 第二次读到 `cause=IndependentWatchdog csr_flags=0x34000000 flags_after=0x00000000`）。**实测纠正：STM32F4 `RCC_CSR.RMVF` 是 bit24（`0x0100_0000`），不是 bit2**。`software_reset()` 软复位 **NOT VERIFIED**。此后每次 F405 自测都会先打印 boot1 段落再复位重跑，`--timeout` 建议 40。**阶段 1「硬件基础设施」H1–H11 已完成**；下一步：可选补测（UART/SPI 环回跳线、I2C 从器件、外设 DMA、软复位）→ 阶段 2 HAL 抽象层（选型 A）。详见 `STATUS.md` §5.1/§11 与 `docs/context-checkpoint.md` 第四十二轮。
>
> **H9 DMA（2026-12-20 22:39 实机验证内存到内存）**：`src/platform/stm32f4/dma.rs`（DMA1/2 流与通道、LISR/HISR 标志、`mem_copy_words` 仅 DMA2 支持 MEM2MEM、`in_ccm` 诊断）。F405 release **46/46**：`in_sram=true copy_ok=true equal=true ndtr=0 en_off=true dma1_rejected=true ok=true`。外设方向 DMA（USART/SPI+DMA）未接入 → `NOT VERIFIED`。另：断电重插后 PA9–PA10 短接失效（`recv=0`），H6 拆为 `m7.uart_config`（始终）+ `m7.uart_loopback`（feature `uart-loopback-wired`，`hw.sh --uart-loopback`）；H7 同理 `spi-loopback-wired`。下一步 H10 IWDG → H11 复位原因。
>
> **H8 I2C（2026-12-20 22:33 实机验证配置 + 无器件 NoAck 路径）**：`src/platform/stm32f4/i2c.rs`（I2C1/2/3；`timing` 100k→CCR 210/TRISE 43、400k→35/13；`probe`/`write`/`read`）。F405 release **45/45**：`cr1=0x0401 cr2=0x002A ccr=210 trise=43 scl_high/sda_high=true probe_3c=NoAck sr1=0 sr2=0`。**总线上无器件**（用户告知）→ `write/read` 数据收发 `NOT VERIFIED`。用户指示：QEMU 不频繁测（本轮仅编译检查）。下一步 H9 DMA → H10 IWDG → H11 复位原因。
>
> **H7 SPI（2026-12-20 22:22 实机验证发送通路）**：`src/platform/stm32f4/spi.rs`（SPI1/2/3 主机、AF5、BR 分频、`transfer_byte/wait_idle/cr1/sr/clock_hz`）；F405 release **44/44**（`cr1=0x035C br=3 clock_hz=5250000 == pclk2/16、sent=4、BSY 归零、无错误`）。**自收（MOSI→MISO）未验证**——PA7/PA6 未短接；短接后 `./scripts/hw.sh --chip f405 --selftest --spi-loopback` 打开 feature `spi-loopback-wired` 会判 `m7.spi_loopback`（收到==发出）。注意：STM32F4 的 `BIDIMODE/BIDIOE` 不能做内部自环（实测 RDR 不装载，`sent=0`）。：`src/platform/stm32f4/spi.rs` 完成（SPI1/2/3 主机、AF5、内部自环 BIDIMODE/BIDIOE、`transfer_byte/wait_idle/cr1/sr/clock_hz`）+ 断言 `m7.spi_loopback`；F405 release 构建通过、QEMU ARM 40/40、RISC-V 32/32。**实机未验证**：断电后 `probe-rs list` → `No debug probes were found`（J-Link 未枚举），需重新插 USB 后补跑一次。另修复脚本在 `LC_ALL=C` 下 `$VAR` 紧跟全角字符被吞成变量名的问题（改 `${VAR}`）。
>
> **阶段 1 进展（2026-12-20 19:32）**：H1 时钟树 / H2 超时回退 / H3 DWT 校准 / H4 GPIO 复用 / H5 NVIC / **H6 UART**（USART1/2/3 轮询 + RXNE 中断使能；USART1 @115200 PA9–PA10 短接环回 4/4 字节）均已完成并 F405 实机验证（release **43/43**）。下一步 H7 SPI → H8 I2C → H9 DMA → H10 IWDG → H11 复位原因。
>
> **（19:10 记录）**：**H1 时钟树 / H2 超时回退 / H3 DWT 校准 / H4 GPIO 复用 / H5 NVIC 均已完成并 F405 实机验证**（F405 release **42/42**；168 MHz；单次切换估计 5.5 µs）。期间发现并修复 **KI-036**（tickless 批量到期后未立即重装 SysTick → 节拍可能长期按 500 Hz 走、`ticks()` 慢一倍）。下一步 H6 UART → H7 SPI → H8 I2C → H9 DMA → H10 IWDG → H11 复位原因。：**H1 时钟树 / H2 超时回退 / H3 SysTick+DWT 校准已完成并 F405 实机验证**（HSE 8 MHz → PLLM8/N336/P2/Q7 → 168 MHz；AHB168/APB1 42/APB2 84；5 WS；`src/platform/stm32f4/clock.rs`；断言 `m7.clock_tree_hse_pll`；F405 release **41/41**，`realtime` tick avg 167973 cy、drift +1015~+2945 ppm、单次切换估计 5.6 µs）。下一步 H4 GPIO 复用 → H5 NVIC → H6 UART → H7 SPI → H8 I2C → H9 DMA → H10 IWDG → H11 复位原因。
>
> **阶段 1 硬件基础设施（2026-12-20 起，最高优先级；清单见路线图 §8.5 H1–H11）**：当前板 **STM32F405**（F407 已拆除）。已新增 `platform-stm32f405`（与 F407 共享 `src/platform/stm32f4.rs`，Flash 1024K/RAM 128K/CCM 64K，`hw.sh --chip f405`，probe-rs `STM32F405RG`）；F405 release 自测 **40/40** 实机通过（HSI 16 MHz，`docs/evidence/f405-release-selftest-40-2026-12-20.log`）。下一步 H1 时钟树（待确认 F405 板载 HSE 频率）→ H2 超时回退 → H3 DWT 校准 → H4–H11 GPIO/NVIC/UART/SPI/I2C/DMA/IWDG/复位原因。
>
> **H743 P0 复测完成（2026-12-20 17:08–17:09，各一次）**：release 40/40、debug 40/40（`tick_load max=10714 < budget=64000 overruns=0`）、`--neg usage-fault` 通过（`CFSR=0x00010000`）、`--realtime` 首次数据（tick spread 33 cy/515 ns；drift +7015~+7403 ppm 相对 CPU 时钟；单次切换估计 avg 33.95 µs）；**KI-031 🟩 FIXED**。F407 已拆除（用户告知）→ M9/HAL 的 F407 实机验证待板子接回。详见 `STATUS.md` §6、`docs/hardware-validation.md` §3、checkpoint 第三十三轮。
>
> **H743 接入（2026-12-20 17:04 用户告知）**：H743 板已接入；板载 **25 MHz HSE + 32.768 kHz LSE**（当前仍 HSI 64 MHz 未切 PLL；H743 PLL 方案待 M9 F407 之后立项）。P0 复测待做（各一次）：`./scripts/hw.sh --chip h743 --selftest`、`--debug --selftest`、`--neg usage-fault`、`--realtime`。
>
> **SSOT 第二步（2026-12-20 第三十一轮，已实现）**：`scripts/status.sh`（`--check` 门禁 / `--write` 重写 STATUS AUTOGEN / `--record` 追加 `docs/evidence/results.jsonl` 并刷新 AUTOGEN / `--aggregate`）；`run.sh` 与 `scripts/hw.sh` 每次判定后自动 `--record`（`KESTREL_NO_RECORD=1` 关闭）；CI 模板 `ci/github-actions.yml`（跑 `status.sh --check` + QEMU ARM/RISC-V 自测各一次，未在 Actions 实跑；因 PAT 无 workflow scope 未放 `.github/workflows/`）；历史日志迁移到 `docs/logs/`（m4-log、m5-m6-log、m7-protection-log、m7-sync-log），原始证据全在 `docs/evidence/`（含 `results.jsonl`）。
>
> **SSOT 文档体系（2026-12-20 第三十轮）**：`STATUS.md` 唯一权威状态（固定 12 节，每行绑定 commit/日期/证据；规则 NOT VERIFIED／历史≠当前／QEMU≠实机／不重复维护统计）；`README.md` 只做介绍+入口；`CHANGELOG.md` 正式版本变更；`docs/development-roadmap.md`（原 flight-controller-roadmap，旧路径留指针）未来计划；`docs/testing.md` 测试规范；`docs/hardware-validation.md` 实机证据；`docs/known-issues.md` 缺陷；实机脚本在 `scripts/hw.sh`（根 `hw.sh` 为兼容垫片，`./hw.sh ...` 仍可用）。下一步（第二步自动化）：`scripts/status.sh` 校验/生成 STATUS AUTOGEN 区 + `hw.sh` 结果回填 + CI。
>
> **当前状态唯一入口：根目录 `STATUS.md`**（测试基线证据表 + P0–P5 后续任务大纲 + 归档项；2026-12-20 按外部技术分析报告调整：暂停内核横向加特性，实机主线 时钟→SPI/DMA/IMU→PWM/RC→安全与实时性证据→飞控应用）。
>
> **工作约定（2026-12-20 用户指示，优先级高于下文其它约定）**：
> 1. **系统为硬件设计**：只有**可能影响硬件设备**的错误才被记录为「有效错误」并作为修复对象；其它**RISC-v/arm虚拟机（QEMU）偶发错误可以归档，但不是修复第一要务**（如 KI-035 即归档项，不得为它挤占硬件/实机工作）。
> 2. **所有自测项目测试一次即可**：不为"再确认"重复连跑/压测；改完相关代码后跑一次对应回归即可（实机同样一次），除非用户明确要求压测。
> 3. **尽量节省 token**：输出与文档简明，避免重复日志与大段复述。

# Kestrel RTOS 项目交接文档

> 用途：将当前开发状态交接给其他 AI Agent，避免重复排查和覆盖已有工作。  
> 更新时间：2026-12-18（§1–§13 为 2026-10-26 的历史需求与设计快照；**最新状态、实际代码结构与验收命令以本页顶部说明和文末 §14 为准**）  
> 当前阶段（2026-12-18）：**M1–M4 已在 Cortex-M4/QEMU mps2-an386 验证；M5 固定优先级抢占调度器与 M6 有界异步 IPC 已实现并在 ARM 上 14/14 自测通过；第二 ISA（RISC-V RV32IMAC / QEMU virt）端口已实现，实测结果见 `docs/riscv-port-log.md`。下一步是真实硬件端口、驱动/保护域（M7）与其余 ISA。**

## 1. 项目目标

从零开发一个 Rust `no_std` 嵌入式实时操作系统（RTOS）。

- **项目名**：Kestrel RTOS
- **当前项目目录（macOS）**：`/Users/wang/projs/KestrelOS`
- **目标 MCU 架构**：ARM Cortex-M4
- **最终目标硬件**：STM32F405
- **开发语言**：Rust，`no_std`
- **调度目标**：固定优先级、抢占式调度
- **开发方式**：分阶段实现，每阶段必须有可重复的验证结果
- **当前模拟平台**：QEMU `mps2-an386`（Cortex-M4；不是 STM32F405 的真实板级模型）

## 2. 用户开发环境

- macOS，Intel x86_64
- Shell：zsh
- QEMU：11.1.0，`qemu-system-arm` 可用
- Rust Stable：`rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- Rustup：此前为 1.29.0；执行工具链安装时提示可更新到 1.29.2，是否已更新未知
- 已安装 Rust 目标：`thumbv7em-none-eabi`
- `llvm-tools-preview` 已在安装 Stable 工具链时请求安装；需再次检查是否安装成功
- 项目依赖从 `rsproxy-sparse` registry 下载成功
- `rustup toolchain list` 输出曾为：
  - `stable-x86_64-apple-darwin (active, default)`
  - `nightly-x86_64-apple-darwin`
  - `1.97.1-x86_64-apple-darwin`

### Rustup 镜像问题（已绕开）

原来的 1.97.1 工具链安装 Cortex-M 目标时错误地请求清华镜像 URL，返回 404，即使命令行设置了 `RUSTUP_DIST_SERVER=https://static.rust-lang.org`。通过单独安装 Stable 工具链成功绕过。

已验证：
```bash
rustup +stable target list --installed
# thumbv7em-none-eabi
# x86_64-apple-darwin

rustc +stable --version
# rustc 1.99.1 (58cf8f9c3 2026-10-13)
```

后续请显式使用 `cargo +stable ...` 和 `rustc +stable ...`，避免误用 1.97.1。

## 3. 当前项目状态

用户先删除了旧的 `KestrelOS` 文件夹，然后在 `~/projs` 下通过 Cargo 重新创建项目：

```bash
cd ~/projs
cargo +stable new KestrelOS --bin
cd KestrelOS
```

Cargo 包名当前为 `KestrelOS`（大小写如此），二进制产物路径也使用大写名称。

### 当前工程结构（已知，M3 后）

```text
KestrelOS/
├── Cargo.toml
├── Cargo.lock                 # Cargo build 后生成
├── build.rs                   # 已创建
├── memory.x                   # 已创建；QEMU 初始布局
├── .cargo/
│   └── config.toml            # 已创建
├── src/
│   ├── main.rs                # 只做装配与 M2/M3 验收输出
│   ├── kernel/
│   │   ├── mod.rs
│   │   ├── task.rs            # TCB 与任务状态（纯记账，无架构字眼）
│   │   └── time.rs            # 抽象 tick 计数（不含任何寄存器名）
│   ├── arch/
│   │   ├── mod.rs
│   │   └── armv7m/
│   │       ├── mod.rs         # SysTick 配置、异常入口、重调度请求
│   │       └── task.rs        # 任务栈布局、初始异常帧、PSP 切换、首次启动
│   └── platform/
│       ├── mod.rs
│       └── qemu_mps2_an386.rs # 时钟常量、平台初始化、半主机时间读取
└── target/
    └── thumbv7em-none-eabi/
        ├── debug/KestrelOS    # 已构建的 ARM ELF
        └── release/KestrelOS  # 已构建的 ARM ELF（release）
```

依赖方向严格单向：`main → platform → arch → kernel`。内核不得反向依赖架构层或平台层。

注意：该目录结构基于对本项目的实际修改；交接 Agent 应先 `pwd`、`ls -la` 和读取文件确认现状，不要直接覆盖任何文件。

## 4. 当前配置

### `Cargo.toml`

用户执行过以下依赖添加命令：
```bash
cargo +stable add cortex-m@0.7.7
cargo +stable add cortex-m-rt@0.7.5
cargo +stable add cortex-m-semihosting@0.5.0
cargo +stable add panic-halt@1.0
```

实际解析和下载版本（根据构建输出）：
- `cortex-m 0.7.10`
- `cortex-m-rt 0.7.7`
- `cortex-m-semihosting 0.5.0`
- `panic-halt 1.0.0`

构建输出显示包名 `KestrelOS v0.1.0`，edition `2024`。`Cargo.toml` 的完整当前内容尚未在交接记录中确认，应让 Agent 读取文件。

### `.cargo/config.toml`

已确认内容：
```toml
[build]
target = "thumbv7em-none-eabi"

[target.thumbv7em-none-eabi]
rustflags = ["-C", "link-arg=-Tlink.x"]
```

### `build.rs`

之前创建的内容：
```rust
use std::env;

fn main() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR")
        .expect("CARGO_MANIFEST_DIR not set");

    println!("cargo:rustc-link-search={manifest_dir}");
    println!("cargo:rerun-if-changed=memory.x");
}
```

### `memory.x`

之前创建的内容：
```text
MEMORY
{
    FLASH : ORIGIN = 0x00000000, LENGTH = 4M
    RAM   : ORIGIN = 0x20000000, LENGTH = 4M
}

_stack_start = ORIGIN(RAM) + LENGTH(RAM);
```

重要限制：
- 该内存布局是此前为 QEMU `mps2-an386` 实验所用的初始配置。
- 不能把它直接当作 STM32F405 的内存布局。
- 应验证它是否符合当前 QEMU machine 的实际内存映射及 `cortex-m-rt` 链接脚本要求。
- 之前 `find target/thumbv7em-none-eabi/debug/build -name link.x -o -name memory.x` 只找到 `cortex-m-rt` 构建输出目录中的 `link.x`，没有找到 `memory.x` 的副本；这条命令没有搜索项目根目录，因此不能据此断言项目根目录缺少 `memory.x`。

### `src/main.rs`

**M1 时期**的内容（已不再是最新，保留作历史对照）：
```rust
#![no_std]
#![no_main]

use cortex_m::asm;
use cortex_m_rt::entry;
use cortex_m_semihosting::hprintln;
use panic_halt as _;

#[entry]
fn main() -> ! {
    hprintln!("================================");
    hprintln!("Kestrel RTOS");
    hprintln!("Architecture: ARM Cortex-M4");
    hprintln!("Milestone M1: BOOT OK");
    hprintln!("================================");

    loop {
        asm::wfi();
    }
}
```

**M2 时期**的 `src/main.rs` 只做四件事：打印 M1 基线、调用 `platform::current::init()`、
采样 tick 与宿主纳秒做交叉验证、进入 `wfi` 循环并每秒打印一次 tick。

**M3 当前**的 `src/main.rs` 在此基础上增加：

- 静态任务栈 `static TASK0_STACK: TaskStack = TaskStack::new();`
- 用 `TaskStack::prepare(task_entry)` 生成初始栈帧，再用
  `kernel::task::install_task0(Task::new(...))` 建立 TCB；
- 打印栈区间 / 初始 sp / 对齐 / TCB 字段，并做 `tcb crosscheck`；
- 调用 `unsafe { start_first_task(initial.context()) }` 切到 PSP，此后不再返回；
- `extern "C" fn task_entry() -> !` 在任务栈上运行，校验局部变量地址落在任务栈内，
  然后每 1 秒打印 tick / PSP / 栈高水位 / 哨兵状态。

M2 的计时与重调度验证代码被**原样保留**在切换之前，作为回归基线。
完整源码约 300 行（含详细中文注释），不在此处重复粘贴 —— 交接时应直接读取源文件，以文件为准。

## 5. 已验证结果

### 5.1 Rust 工具链与普通 Cargo 项目

- `cargo +stable check` 成功（在替换为裸机程序之前的普通 Cargo 初始项目）。
- 裸机依赖均成功下载，`cargo +stable build` 成功。

构建摘要：
```text
Compiling KestrelOS v0.1.0 (/Users/wang/projs/KestrelOS)
Finished `dev` profile [unoptimized + debuginfo] target(s) in 12.18s
```

### 5.2 ELF 文件类型

命令：
```bash
file target/thumbv7em-none-eabi/debug/KestrelOS
```

结果：
```text
ELF 32-bit LSB executable, ARM, EABI5 version 1 (SYSV), statically linked, with debug_info, not stripped
```

文件大小约 907 KiB（包含调试信息）。

### 5.3 QEMU 启动——M1 已通过

实际执行命令：
```bash
qemu-system-arm \
  -M mps2-an386 \
  -cpu cortex-m4 \
  -nographic \
  -monitor none \
  -semihosting-config enable=on,target=native \
  -kernel target/thumbv7em-none-eabi/debug/KestrelOS
```

用户实际看到的输出：
```text
================================
Kestrel RTOS
Architecture: ARM Cortex-M4
Milestone M1: BOOT OK
================================
```

这证明该 ELF 在当前 QEMU 配置下能执行启动入口并通过半主机机制输出日志。QEMU 命令保持运行，因为程序在 `wfi` 循环中等待中断；按 `Ctrl+C` 退出。

**M1 验收状态：通过。**

### 5.4 QEMU 平台时钟事实（从 QEMU v11.1.0 源码确认，不靠猜测）

| 事实 | 值 | 来源 |
| --- | --- | --- |
| Cortex-M4 核心时钟 `cpuclk` | 25 MHz | `hw/arm/mps2.c`：`#define SYSCLK_FRQ 25000000`；`clock_set_hz(mms->sysclk, SYSCLK_FRQ)`；`qdev_connect_clock_in(armv7m, "cpuclk", mms->sysclk)` |
| SysTick 参考时钟 `refclk` | 1 MHz | `hw/arm/mps2.c`：`#define REFCLK_FRQ (1 * 1000 * 1000)`，接到 `"refclk"` |
| SysTick 时钟源选择 | `CLKSOURCE`(bit2) = 1 → `cpuclk`；= 0 → `refclk` | `hw/timer/armv7m_systick.c` |
| 本项目选择 | Core（`cpuclk`） | 见 `src/arch/armv7m/mod.rs` 中 `init_tick_timer` |
| 1 kHz 下的 reload | 25_000_000 / 1000 − 1 = **24 999** | 24 位计数器上限 `0xFFFFFF`，安全 |

**边界**：以上只是 QEMU 模型行为。STM32F405 上 SysTick 用 HCLK（常见 168 MHz，取决于 RCC 配置），H743 上更复杂，雅特力各系列不同。**移植到真实板子必须重新核实，绝不能沿用 25 MHz 这个常量。**

### 5.5 M2 验证：时钟抽象与重调度请求

构建与运行命令（可直接复制）：

```bash
cd /Users/wang/projs/KestrelOS
cargo +stable build

# 内核纯度检查：不应输出任何内容
# （`grep -v '://!'` 用来排除 src/kernel/mod.rs 里陈述该约束本身的文档注释）
grep -rn "cortex_m\|SYST\|SCB\|PendSV" src/kernel/ | grep -v '://!' \
  || echo "OK: kernel 无架构依赖"

qemu-system-arm -M mps2-an386 -cpu cortex-m4 -nographic -monitor none \
  -semihosting-config enable=on,target=native \
  -kernel target/thumbv7em-none-eabi/debug/KestrelOS
```

#### 实测输出（默认 `TARGET_TICK_HZ = 1_000`）

```text
================================
Kestrel RTOS
Architecture: ARM Cortex-M4
Milestone M1: BOOT OK
================================
Milestone M2: TICK SOURCE STARTED (1000 Hz)
--------------------------------
M2 timing check
  ticks elapsed : 200
  host ns       : 294613000
  tick period   : 1473065 ns (target 1000000 ns)
  deviation     : 47.30%
  ticks total   : 200
  PendSV entered: 200
M2: TICK TIMING SUSPECT (deviation > 2%)
    if TARGET_TICK_HZ is 1000 Hz, this is expected on QEMU mps2-an386
      (timer events are on time, but coalesce; see TARGET_TICK_HZ docs)
    re-test with TARGET_TICK_HZ = 200 to separate emulator limit from config error
    otherwise check clock source / reload value / platform constant
M2: RESCHEDULE PATH OK (tick=200, pendsv=200)
```

之后每秒打印一行 `tick = ..., ms = ..., pendsv = ...`，说明中断持续发生。

#### 实测输出（把 `TARGET_TICK_HZ` 临时改为 200）

```text
Milestone M2: TICK SOURCE STARTED (200 Hz)
M2 timing check
  ticks elapsed : 200
  ...
  deviation     : 0.10%
M2: TICK TIMING OK (deviation <= 2%)
M2: RESCHEDULE PATH OK (tick=200, pendsv=200)
```

在 200 Hz 下连续跑 4 次，偏差分别为 0.10% / 0.00% / 0.19% / 0.15%，结论全部为 `TICK TIMING OK`。

#### 1 kHz 偏差的根因（已定位，不是配置错误）

这一点很重要，避免下一位 Agent 误以为时钟配置算错了而反复"修复"：

1. **外部观测定时器事件**：用 `-trace enable=systick_timer_tick` 记录 4 秒，得到 3999 次事件 / 3.997476 s = **1000.1 Hz**。→ reload = 24999 配 25 MHz 核心时钟是**正确的**。
2. **事件被合并**：在客户机记下 1000 个 tick 的同一区间内，定时器实际发生了 **1624** 次事件（比值 1.624）。SysTick 的 pending 位只有一位，客户机来不及处理时多个事件合并为一次异常，客户机数到的 tick 因此偏少，表现为"周期偏长"。
3. **频率扫描**（同一份代码，只改 `TARGET_TICK_HZ`，每次 4 秒）：

   | 目标频率 | 定时器事件率（外部 trace） | 客户机实测偏差 |
   | --- | --- | --- |
   | 100 Hz | 97.2 /s | 0.22% |
   | 200 Hz | 195.0 /s | 0.07% |
   | 500 Hz | 487.1 /s | 2.34% |
   | 1000 Hz | 975.0 /s | 约 47%~50% |

4. **已排除的其它原因**（都试过，均无改善）：宿主 CPU 被打满（实测 QEMU 仅占 9%~14% CPU）、release 构建（45.50%）、用 `wfi` 代替忙等（59.32%）、用 `nop` 代替 `spin_loop`（43.42%）、去掉 `request_reschedule()`（47.36%）、**把 SysTick 优先级改成 0x00 使其不受任何抢占**（46.56%）、`-accel tcg,thread=single`（47.18%）、`-icount shift=auto,sleep=on`（54.94%）、`-icount shift=auto,sleep=off`（50.62%）、`-icount shift=0`（479%）。

**结论**：QEMU 11.1.0 的 TCG 模式在本机（macOS x86_64）上无法把 1 kHz 定时器事件逐拍交付给客户机；这是仿真器限制，与 SysTick 配置无关。真实芯片上定时器中断由硬件直接送达内核，不存在这一层，所以平台默认值仍保持 **1 kHz 设计目标**，并由 `MAX_DEVIATION_BP` 的文档与 SUSPECT 分支的提示说明如何区分"仿真器限制"与"配置错误"。

#### 排查过程中修正的两个真实缺陷（保留记录，防止回归）

1. **`SYS_ELAPSED` 的 32 位 ABI 用错**：早期代码写 `semihosting_syscall(SYS_ELAPSED, 0)`，把 `r1` 传成 0，QEMU 于是试图往地址 0 写结果，而返回值 `r0` 永远是状态码 0。症状是"**宿主时间恒为 0**"，不报错。

   正确用法（QEMU `semihosting/arm-compat-semi.c`）：

   ```c
   nr   = common_semi_arg(cs, 0) & 0xffffffffU;   /* r0 = 调用号 */
   args = common_semi_arg(cs, 1);                 /* r1 = 参数块指针 */
   case TARGET_SYS_ELAPSED:
       SET_ARG(0, (uint32_t) elapsed);            /* 写到参数块偏移 0 */
       SET_ARG(1, (uint32_t) (elapsed >> 32));    /* 偏移 4 */
       common_semi_set_ret(cs, 0);                /* r0 被状态码覆盖 */
   ```

   即：`r1` 指向调用方提供的一块 8 字节内存，结果以两个 `u32` 写入；`r0` 返回的是状态码。修复后 `src/platform/qemu_mps2_an386.rs::now_ns_host()` 传入 `block.as_mut_ptr()`，把 `block[0]`/`block[1]` 拼成 `u64` 纳秒（第一次验证时输出从 `host ns : 0` 变为 `host ns : 297819000`）。

   顺带记录：`SYS_TICKFREQ`(0x31) 在 QEMU 中硬编码返回 1e9，`SYS_CLOCK`(0x10) 映射宿主 `clock()`（约 10 ms 分辨率），DWT 的 `CYCCNT` 在本机型未实现 —— 这三个都**不可用作时间参考**。

2. **PendSV 计数与 tick 计数比较口径不一致**：早期用累计的 `pendsv` 与增量的 `elapsed_ticks` 比较，导致 `tick=200, pendsv=201` 被误判。现在改为与累计的 `time::ticks()` 比较，允许 ±1。

#### M2 验收状态

| 验收项 | 结果 |
| --- | --- |
| 构建无 warning | 通过 |
| 内核不引用 `cortex_m`/`SYST`/`SCB`/`PendSV` | 通过（grep 只剩文档注释中的说明文字） |
| M1 四行基线输出仍在 | 通过 |
| 200 ms 窗口内 tick 增长约 200 | 通过 |
| 实测周期偏差 ≤ 2% 且打印 `TICK TIMING OK` | **200 Hz 下通过**；1 kHz 下 SUSPECT（QEMU 交付限制，已定位） |
| 重调度请求进入 PendSV 入口 | 通过（`tick=200, pendsv=200`） |
| 中断持续发生 | 通过（每秒 tick 日志持续增长） |
| 可复现（多次重启结果一致） | 通过（200 Hz 连跑 4 次均 OK） |

**M2 验收状态：通过（在 QEMU mps2-an386 上，计时判据以 200 Hz 运行验证；1 kHz 仅为设计目标并有上述明确限制）。**

#### M2 已知限制（不得误认为已完成）

> 说明：以下第 1、2 条描述的是 **M2 当时的状态**。M3 已补上 TCB 与 PSP 这两块基础
> （见 §5.6），但"真实的上下文切换"仍未实现，属 M4。其余各条至今仍然成立。

1. **没有真实的上下文切换**：`PendSV` 入口只递增一个计数，不保存/恢复 `R4-R11`，
   不切换 PSP。链路通了 ≠ 能切任务。
2. **没有任务、没有 PSP**（M2 当时）：所有代码运行在 MSP 上，没有 TCB、没有任务栈。
3. **没有 FPU 上下文处理**：Cortex-M4F 的扩展栈帧、lazy stacking、`EXC_RETURN`
   的 bit4 均未处理。在实现前**禁止任务代码使用浮点指令**。
4. **没有临界区原语**：`PRIMASK`/`BASEPRI` 封装未做。
5. **tick 计数只有 32 位**：1 kHz 下约 49.7 天回绕；差值运算用 `wrapping_sub`
   是安全的，但"绝对时间"语义还没有。
6. **没有延时/超时 API**：内核目前只提供 `ticks()` / `elapsed_ticks()` / `millis()`。
7. **仅单核**：未考虑 SMP，也未考虑核间中断。
8. **1 kHz 在本 QEMU 机型上不能逐拍交付**：见上文根因分析；这是仿真器限制，
   但意味着**不能用 1 kHz 下的客户机 tick 计数去测任何绝对时长**。
9. **只验证了 QEMU mps2-an386**：STM32F405 / H743 / 雅特力 / RISC-V / x86-64 /
   LoongArch / MIPS **全部未验证**，不要声称已支持。

### 5.6 M3 验证：静态任务栈与 PSP

M3 的目标不是"跑多个任务"，而是把三件基础设施立起来，并用最小方式证明它们是对的：

1. 一块**静态分配的、带越界检测的任务栈**（不依赖堆、不依赖动态内存）；
2. 任务第一次被调度时，Cortex-M 硬件异常返回机制**需要的那 8 个字**，由软件提前摆好；
3. 通过把 `CONTROL.SPSEL` 置 1 让线程模式改用 PSP，并**真正跳进**任务入口。

M4 才做 PendSV 里的 R4–R11 保存/恢复。M3 阶段**没有任何上下文切换**——只有一个任务，
从它自己的栈上开始执行，并且再也回不到 `main`。

构建与运行命令（可直接复制）：

```bash
cd /Users/wang/projs/KestrelOS
cargo +stable build

# 内核纯度检查：不应输出任何内容
# （`grep -v '://!'` 用来排除 src/kernel/mod.rs 里陈述该约束本身的文档注释）
grep -rn "cortex_m\|SYST\|SCB\|PendSV" src/kernel/ | grep -v '://!' \
  || echo "OK: kernel 无架构依赖"

qemu-system-arm -M mps2-an386 -cpu cortex-m4 -nographic -monitor none \
  -semihosting-config enable=on,target=native \
  -kernel target/thumbv7em-none-eabi/debug/KestrelOS
```

#### 代码落点

| 文件 | 职责 |
| --- | --- |
| `src/arch/armv7m/task.rs` | 任务栈布局、初始栈帧、PSP 切换、首次启动（**含裸汇编**） |
| `src/kernel/task.rs` | TCB 与任务状态，**纯记账，无任何架构字眼** |
| `src/main.rs` | 静态任务栈、TCB 装配、M3 验收输出、`task_entry` |
| `src/arch/armv7m/mod.rs` | 增加 `pub mod task;`，更新文档边界说明 |
| `src/kernel/mod.rs` | 增加 `pub mod task;` |

分层依旧严格单向：`main → platform → arch → kernel`。TCB 里的"上下文"只是一个不透明的
`usize`（本阶段就是初始 PSP 值），内核不知道它来自 PSP。

#### 初始硬件栈帧的布局（这是 M3 最核心的事实）

Cortex-M 在异常返回时，会从**返回目标栈**上顺序弹出 8 个字写回 CPU 寄存器。所以"启动一个
从未运行过的任务"等价于"伪造一次异常返回现场"：

```text
高地址  ┌──────────────────────────┐  ← 栈顶（8 字节对齐）
        │  xPSR   = 0x0100_0000    │  bit24 = T，必须为 1（Thumb）
        │  PC     = entry | 1      │  任务入口地址，bit0 必须为 1
        │  LR     = task_exit_trap │  任务入口若 return，落到 panic 陷阱
        │  R12    = 0              │
        │  R3     = 0              │
        │  R2     = 0              │
        │  R1     = 0              │
低地址  │  R0     = 0              │  ← PSP 指向这里
        └──────────────────────────┘
```

对应 `TaskStack::prepare()` 里 `frame.add(0)..add(7)` 的 8 次写入。顺序不能猜：
`R0, R1, R2, R3, R12, LR, PC, xPSR` 是 ARMv7-M 规定的压栈/出栈顺序。

栈本身的设计：

- `TASK_STACK_WORDS = 512`（2048 B），`#[repr(align(8))]` 保证栈顶 8 字节对齐
  —— 未对齐的异常帧会直接触发 `UsageFault.STKALIGN`；
- 整块先用 `STACK_PATTERN = 0xC0FF_EE00` 填满，运行后从低位向上扫描未被覆盖的区域，
  得到 `high_water_words()`（实际用过的字）；
- `buf[0]` 写 `GUARD_VALUE = 0xDEAD_BEEF`，作为栈溢出哨兵，`guard_intact()` 检查它是否还在；
- `const _: () = assert!(EXC_RETURN_THREAD_PSP == 0xFFFF_FFFD);` 把关键常量钉成编译期检查。

#### 为什么必须绕一次 SVC（本阶段踩得最深的坑）

第一版的做法是：naked 函数里 `msr psp, r0` → `msr control, #2` → `bx 0xFFFFFFFD`。
QEMU 打印到 `M3: SWITCHING TO PSP` 就停了。用 `-d int` 看到的现场是：

```text
Taking exception 3 [Prefetch Abort] on CPU 0
... exception return: '100000' ...
... at fault address 0xfffffffc ... CFSR.IACCVIOL ...
```

根因：**`EXC_RETURN` 只有在 Handler 模式（中断处理中）才会被 CPU 特殊解释。**
在线程模式里 `bx 0xFFFFFFFD` 就是一条普通分支，目标地址按 ARM 规则要去掉 bit0 变成
`0xFFFF_FFFC`——一个不可执行的地址，于是取指中止（IACCVIOL）。

修复方式是"借一次 SVC 制造合法的 Handler 模式返回"：

```rust
#[unsafe(naked)]
unsafe extern "C" fn enter_first_task(sp: usize) -> ! {
    naked_asm!(
        "msr psp, r0",      // 先让 PSP 指向伪造好的栈帧
        "movs r1, #2",
        "msr control, r1",  // CONTROL.SPSEL = 1，线程模式改用 PSP
        "isb",              // CONTROL 写入后必须同步
        "svc 0",            // 进 SVC 异常，此时是 Handler 模式
        "2:",
        "b 2b",             // 正常情况下不会再执行到这里
    )
}

#[exception]
fn SVCall() {
    let sp = FIRST_STACK_POINTER.load(Ordering::Acquire);
    unsafe { psp::write(sp as u32); }
}
```

`SVCall` handler 里写 PSP 是安全的：**Handler 模式始终使用 MSP**，无论线程模式的 SPSEL 是什么，
所以写 PSP 不会破坏 SVC 自己的栈帧。handler 返回时 `bx lr` 携带的 `EXC_RETURN = 0xFFFF_FFFD`
（返回线程模式、使用 PSP），CPU 这才真正弹出那 8 个字、跳到 `task_entry`。

修复过程中还引入过一个回退错误：把 `enter_first_task` 改成不带参数时顺手删掉了
`msr psp, r0`，导致 SVC 进入时把异常帧压到 PSP 里残留的旧值上，`-d int` 显示
`BusFault ... BFSR.STKERR`（栈错误）。所以 `msr psp, r0` 必须是第一条指令。

#### 实测输出

```text
M3 task setup
  stack range   : 0x20000028..0x20000828 (2048 B)
  initial sp    : 0x20000808
  aligned to 8  : true
  tcb installed : true
  tcb           : id=0 name=task0 state=Some(Dormant) stack=2048 B
  tcb crosscheck: OK
  MSP before    : 0x203ffbec
  thread on PSP : false
M3: SWITCHING TO PSP
--------------------------------
M3: TASK RUNNING (on PSP)
  thread on PSP : true
  PSP           : 0x200006b4
  MSP           : 0x203ffbf0
  local var addr: 0x200006d4
  local in stack: true
M3: PSP STACK OK (local var lives in task stack)
  distinct MSP  : true
--------------------------------
task0: tick = 1205, ms = 1205, pendsv = 1205, psp = 0x200006b4, stack used = 218/512 W, guard intact
task0: tick = 2205, ms = 2205, pendsv = 2205, psp = 0x200006b4, stack used = 218/512 W, guard intact
task0: tick = 3205, ms = 3205, pendsv = 3205, psp = 0x200006b4, stack used = 218/512 W, guard intact
task0: tick = 4205, ms = 4205, pendsv = 4205, psp = 0x200006b4, stack used = 218/512 W, guard intact
```

几个值得注意的读数：

- `initial sp = 0x20000808` 与 `stack range` 的上界 `0x20000828` 相差 0x20（32 字节 = 8 个字），
  正好是那个伪造的异常帧；
- 运行后的 `PSP = 0x200006b4` 比初始值低了约 340 字节，因为 `task_entry` 自己的局部变量、
  调用半主机打印的栈消耗、以及期间发生的 SysTick 异常帧都压在这块栈上；
- `stack used = 218/512 W`（872 字节）是 `high_water_words()` 的历史最深值，不是打印
  那一刻的瞬时深度。它统计的是"从栈顶往下，有多少字已经不是填充图样 `0xC0FF_EE00`"，
  因此包含了此前若干次 `hprintln!` 深调用链 + 中断帧压栈留下的痕迹。打印时的
  `PSP = 0x200006b4` 只是当时的一个快照，比历史最深点浅是完全正常的；
- 反算一下可以互相校验：栈顶 `0x20000828` 减去 872 字节得 `0x200004c0`，这就是历史最深
  处；与打印时的 PSP `0x200006b4` 相差 500 字节，量级与格式化打印的栈开销相符；
- `MSP = 0x203ffbf0` 与 `PSP = 0x200006b4` 明显不同段，证明**两个栈确实分开了**。

release 构建同样通过，且栈用量明显下降，说明 debug 构建下多出的栈消耗主要来自未优化的
调试/格式化代码，而非任务逻辑本身。release 实测输出：

```text
M3 task setup
  stack range   : 0x20000000..0x20000800 (2048 B)
  initial sp    : 0x200007e0
  aligned to 8  : true
  tcb installed : true
  tcb           : id=0 name=task0 state=Some(Dormant) stack=2048 B
  tcb crosscheck: OK
  MSP before    : 0x203fff98
  thread on PSP : false
M3: SWITCHING TO PSP
--------------------------------
M3: TASK RUNNING (on PSP)
  thread on PSP : true
  PSP           : 0x20000788
  MSP           : 0x203fff90
  local var addr: 0x2000078c
  local in stack: true
M3: PSP STACK OK (local var lives in task stack)
  distinct MSP  : true
--------------------------------
task0: tick = 1202, ms = 1202, pendsv = 1202, psp = 0x20000788, stack used = 85/512 W, guard intact
task0: tick = 2202, ms = 2202, pendsv = 2202, psp = 0x20000788, stack used = 92/512 W, guard intact
task0: tick = 3202, ms = 3202, pendsv = 3202, psp = 0x20000788, stack used = 92/512 W, guard intact
```

注意 release 下的栈区间是 `0x20000000..0x20000800`，与 debug 的 `0x20000028..0x20000828`
不同 —— 这是链接器在不同优化等级下排布静态变量的差异。**因此不能把某一构建下的绝对地址
写进任何断言或文档当事实**；只有"对齐成立""局部变量落在栈内""两栈分离"这类相对性质
才是可靠的验收依据。

结论：**`TASK_STACK_WORDS` 必须按 debug 构建的最坏情况定，不能只测 release。**
当前 debug 用量 218 字（占 42%），若将来加深调用层次或打印更长的日志，还会继续逼近上限。

#### M3 验收状态

| 验收项 | 结果 |
| --- | --- |
| 构建无 warning（debug / release） | 通过 |
| 内核不引用 `cortex_m`/`SYST`/`SCB`/`PendSV`/`PSP`/`MSP` | 通过（grep 只剩 `src/kernel/mod.rs` 里陈述该约束本身的文档注释） |
| M1 + M2 基线输出仍在 | 通过（M2 的 tick / PendSV / SUSPECT 结论未变） |
| 静态任务栈建立且 8 字节对齐 | 通过（`aligned to 8 : true`） |
| TCB 建立且字段与栈一致 | 通过（`tcb crosscheck: OK`） |
| 线程模式切换到 PSP | 通过（`thread on PSP : true`） |
| 任务栈与主栈物理分离 | 通过（`distinct MSP : true`，两指针不在同一区间） |
| 任务局部变量落在任务栈内 | 通过（`local in stack: true`） |
| 栈溢出哨兵完好 | 通过（`guard intact`） |
| 中断在任务运行时继续发生 | 通过（每秒 `tick` 增长 1000，`pendsv` 同步增长） |
| 可复现 | 通过（多次重启，`aligned to 8`/`guard intact`/`distinct MSP` 等相对判据一致；绝对地址随构建变化，不作为判据） |

**M3 验收状态：通过（仅在 QEMU mps2-an386 上）。**

#### M3 已知限制（不得误认为已完成）

1. **没有真实的上下文切换**：`PendSV` 仍只递增计数，不保存/恢复 `R4-R11`。
   任务一旦开始运行就不会被换出。
2. **只有一个任务**：`TASK0_SLOT` 是单槽位，没有就绪队列、没有调度决策、没有优先级。
3. **无法从任务返回**：`task_entry -> !`，返回即 `panic!`。没有任务退出/销毁语义。
4. **任务栈不可回收**：静态分配，`TASK_STACK_WORDS = 512` 是经验值，
   **没有针对最坏情况中断嵌套做标定**；当前 218 字只是本次运行的观测值，不是安全边界。
5. **没有 FPU 上下文**：任务若使用浮点会破坏现场（`CONTROL.FPCA`、扩展帧、lazy stacking 全未处理）。
6. **没有特权级分离**：任务仍运行在特权线程模式，`CONTROL.nPRIV` 未置位，没有 MPU 保护。
7. **`EXC_RETURN` 只处理了 `0xFFFF_FFFD` 一种取值**：`0xFFFF_FFF9`（带 FPU 扩展帧）、
   `0xFFFF_FFF1`（返回 Handler 模式）均未处理。
8. **`SVCall` 目前被 M3 独占**：一个系统里只会调用一次 `start_first_task`，
   重复调用是未定义行为（`FIRST_STACK_POINTER` 会被覆盖）。将来做系统调用时需要重新设计。
9. **只验证了 QEMU mps2-an386**：真实板卡的栈对齐、向量表偏移、启动时序均未验证。

## 6. 开发路线图

### M1 — 最小裸机启动（已完成）

- `no_std` / `no_main`
- Cortex-M4 ELF 构建
- QEMU `mps2-an386` 启动
- 半主机日志输出
- `WFI` 待机循环

### M2 — SysTick 系统时钟（已完成，见 §5.5）

目标：
- 配置 Cortex-M SysTick 周期中断
- 初步按 1 kHz（1 ms tick）设计，但先确认 QEMU Cortex-M4 模型的时钟配置与 `cortex-m` API
- 使用 `static`/原子或合适的临界区保护 tick 计数
- 在主循环中间隔输出计数，避免每个 tick 都输出半主机日志
- 验证计数持续增长且中断持续发生
- 保持 QEMU 可复现

验收标准：
1. SysTick 中断正常发生；
2. tick 计数持续增加；
3. 主循环可以观测到 tick 计数；
4. 没有标准库依赖；
5. 能通过明确的日志或其他观测结果确认时钟节拍。

注意：SysTick 的 reload 值依赖内核时钟频率；不能未经验证就硬编码一个假设的时钟频率。应查清 QEMU `mps2-an386` 对 Cortex-M4 的时钟配置，或先用一个明确标注为临时假设的值并说明验证方法。

**完成情况**：时钟频率已从 QEMU v11.1.0 源码确认为 25 MHz（不是假设值），reload = 24999；上述 5 条验收标准全部满足。额外的运行期交叉验证显示：200 Hz 下偏差 0.00%~0.19%，1 kHz 下因 QEMU 事件合并显示约 47% 偏差（已定位为仿真器限制，非配置错误）。完整数据见 §5.5。

### M3 — 静态任务栈与 PSP（已完成，见 §5.6）

- 建立静态任务控制块（TCB）和任务栈
- 准备 Cortex-M 异常返回所需的初始硬件栈帧
- 切换到 PSP（Process Stack Pointer）
- 用一个任务入口做最小验证

**完成情况**：上述四项全部实现并在 QEMU 上验证。`src/arch/armv7m/task.rs` 提供
`TaskStack::prepare()`（伪造 8 字异常帧）与 `start_first_task()`（经 SVC 进入 Handler
模式后异步返回线程），`src/kernel/task.rs` 提供纯记账的 TCB。运行期确认线程模式已改用
PSP、任务局部变量落在任务栈内、MSP 与 PSP 分处两段、栈溢出哨兵完好。
过程中定位并修复了一个关键错误：**`bx 0xFFFFFFFD` 在线程模式下不被识别为 `EXC_RETURN`**，
会跳向 `0xFFFF_FFFC` 触发 Prefetch Abort，必须借一次 `svc` 由 Handler 模式完成真正的异常返回。
完整根因分析与实测数据见 §5.6。

### M4 — PendSV 上下文切换

- 在 PendSV handler 中保存/恢复 R4–R11
- 依靠 Cortex-M 硬件异常机制处理自动压栈/出栈的 R0–R3、R12、LR、PC、xPSR
- 设计和验证任务栈布局、异常返回值与对齐
- 注意 handler 命名、异常向量表、`cortex-m-rt` 中断声明和汇编约定

**M3 留下的起点与待澄清点**（下一位 Agent 必读）：

- 现在只有一个任务，且 `start_first_task` 是"一次性"的（`SVCall` 被独占）。
  M4 要让 PendSV 接管"选择下一个任务 + 切换 PSP"，`SVCall` 需要重新定义职责。
- M3 的初始栈帧只准备了硬件自动压栈的那 8 个字，**没有 R4–R11**。
  一旦 PendSV 开始保存 R4–R11，任务栈的初始布局必须同步扩展 —— 这是最容易漏掉的一致性点。
- `PendSV` 目前用 `#[exception]` 由 Rust 生成入口，保存/恢复 R4–R11 必须写裸汇编。
  可行的做法是让 `#[exception] fn PendSV()` 调用一个 naked 函数，或者用
  `#[unsafe(naked)]` + `#[no_mangle] extern "C" fn PendSV`；后者需要确认与
  `cortex-m-rt` 的 weak `PROVIDE(PendSV = DefaultHandler)` 符号覆盖行为（M3 已确认
  `#[exception]` 能覆盖，裸符号覆盖未验证）。
- **`EXC_RETURN` 的几种取值都要处理**：
  - `0xFFFFFFFD` —— 返回线程模式、使用 PSP（普通任务被抢占，M3 已用到）；
  - `0xFFFFFFF9` —— 返回线程模式、使用 MSP（例如启动初期、还没切到 PSP 时被唤醒的线程）；
  - `0xFFFFFFF1` —— 返回 Handler 模式、使用 MSP（PendSV 嵌套在其他异常里）；
  - `0xFFFFFFE1` / `0xFFFFFFE9` / `0xFFFFFFED` —— 对应带 FPU 扩展帧的上述三档。
  只处理 `0xFFFFFFFD` 会在"任务里被中断"之外的路径上直接跑飞。
- 判断"是否真的切出去了"的可靠判据：两个任务的 PSP 在切换后**互为对方上次的值**，
  且各自的局部变量/计数器独立推进。不要用"日志交错"当判据。

### M5 — 固定优先级抢占式调度器

- 多个静态任务
- 固定优先级就绪队列/位图
- SysTick 触发调度决策或设置 PendSV pending
- PendSV 执行真正的上下文切换
- 任务状态管理与验证

### 后续 STM32F405 适配

- QEMU `mps2-an386` 用于通用 Cortex-M4 异常与上下文切换机制开发。
- 后续再选择验证 `olimex-stm32-h405` QEMU machine，或真实 STM32F405 板卡。
- 切换到 STM32F405 时必须更新链接布局、启动与外设配置、时钟树、串口输出、闪存/RAM 区域等。
- `mps2-an386` 上通过不等于 STM32F405 板级配置已通过。

## 7. 下一位 Agent 的推荐首轮操作

先确认状态，不要覆盖文件：

```bash
cd ~/projs/KestrelOS
pwd
git status --short
find . -maxdepth 3 -type f -not -path './target/*' -print
sed -n '1,220p' Cargo.toml
sed -n '1,220p' build.rs
sed -n '1,220p' memory.x
sed -n '1,220p' .cargo/config.toml
sed -n '1,240p' src/main.rs
sed -n '1,240p' src/kernel/mod.rs src/kernel/time.rs src/kernel/task.rs
sed -n '1,180p' src/arch/mod.rs src/arch/armv7m/mod.rs
sed -n '1,600p' src/arch/armv7m/task.rs
sed -n '1,200p' src/platform/mod.rs src/platform/qemu_mps2_an386.rs
```

然后确认工具和 QEMU：
```bash
rustc +stable --version
rustup +stable target list --installed
rustup +stable component list --installed | grep llvm-tools
qemu-system-arm --version
qemu-system-arm -machine help | grep -E 'mps2-an386|olimex-stm32-h405'
```

建议先运行当前固件确认回归：
```bash
cargo +stable build
qemu-system-arm \
  -M mps2-an386 \
  -cpu cortex-m4 \
  -nographic \
  -monitor none \
  -semihosting-config enable=on,target=native \
  -kernel target/thumbv7em-none-eabi/debug/KestrelOS
```

通过后开始下一个里程碑。每次只引入一个可验证的改动，并在修改前阅读现有文件。

当前进度：M1、M2、M3 已完成（M3 见 §5.6）。下一个里程碑是 M4 —— PendSV 上下文切换，
需要在 `PendSV` handler 中保存/恢复 `R4-R11`，并处理 `EXC_RETURN` 的多种取值。

## 8. 开发约束与沟通偏好

- 优先用中文回答。
- 给出可直接执行的逐步操作，并说明每一步的验收标准。
- 不要把未经验证的地址、时钟频率或寄存器值当成事实；未知信息必须明确标注。
- 用户不喜欢 `cat <<EOF` 这类 heredoc 创建文件方式；优先给出 VS Code 文件编辑内容，或使用编辑器步骤。
- 不要反复要求用户重装已成功安装的 Rust/QEMU。
- 避免在没有检查当前文件的情况下直接覆盖项目。
- 解释清楚：QEMU `mps2-an386` 是开发用 Cortex-M4 模型，不等于 STM32F405 板级仿真。
- 当前无需重新做 M1；重点是继续推进 M2 SysTick。

## 9. 当前交接结论

**当前确切状态：**

- Rust Stable 1.99.1 可用；**必须用 `cargo +stable` 调用**（默认 1.97.1 工具链不可用）。
- `thumbv7em-none-eabi` 已安装。
- KestrelOS 裸机工程能构建，无 warning。
- QEMU `mps2-an386` 已成功启动并打印 `Milestone M1: BOOT OK`。
- M2 已完成：SysTick 以 25 MHz 核心时钟 / reload 24999 配置，1 kHz 设计目标；内核 tick 计数与重调度请求（PendSV 入口计数）链路已验证。
- M2 计时交叉验证：200 Hz 下偏差 0.00%~0.19%，1 kHz 下 QEMU 事件合并导致约 47% 偏差（仿真器限制，已定位，非配置错误）。详见 §5.5。
- M3 已完成：静态任务栈（512 字、8 字节对齐、哨兵 + 高水位）、TCB、伪造 8 字硬件异常帧、
  线程模式切换到 PSP，一个任务入口在 QEMU 上正常运行。详见 §5.6。
- M3 的关键教训（不要重犯）：**`bx 0xFFFFFFFD` 在线程模式里不是异常返回**，而是普通跳转，
  目标 `0xFFFF_FFFC` 不可执行 → Prefetch Abort。必须借一次 `svc` 在 Handler 模式完成返回。
- **仍未实现**：多任务、上下文切换、抢占、阻塞/唤醒、FPU 上下文、特权级分离。
- 下一步为 M4：PendSV 上下文切换（R4–R11 保存/恢复、多任务、真实切换）。


## 10. 新增架构要求：为 STM32H743 与雅特力 MCU 保留兼容性

用户明确要求：当前开发不能只适配 STM32F405；架构需要方便后续移植到 **STM32H743（Cortex-M7）** 和 **雅特力 Artery MCU**。后续 Agent 必须把跨芯片移植性作为当前架构设计约束，而不是最后再补救。

### 10.1 核心设计原则

1. **内核与芯片外设解耦**：任务调度、TCB、就绪队列、延时/超时语义、同步原语等不直接访问具体 MCU 寄存器。
2. **分离 CPU 架构层、芯片系列层、板级层**：
   - `arch/armv7m`：Cortex-M3/M4/M7 通用机制（异常帧、PendSV 上下文切换、PRIMASK/BASEPRI 临界区接口等）。
   - `arch/armv8m`：未来若支持 Cortex-M33 等，再单独实现，不能假定所有 Cortex-M 都有相同异常、安全状态和寄存器行为。
   - `chip/stm32f4`、`chip/stm32h7`、`chip/artery/<family>`：芯片系列特有的时钟、SysTick/定时器选择、NVIC 优先级分组、外设和内存映射。
   - `board/<board-name>`：启动配置、时钟树、LED/UART 输出和具体板卡引脚。
3. **调度器只依赖抽象接口**：例如 `arch::request_context_switch()`、`port::set_tick_timer(...)`、`critical_section::with(...)`，不要在调度器中直接写 `SCB`、`SysTick`、RCC 或某个厂商 HAL 的寄存器。
4. **避免把 `mps2-an386` 的内存地址和时钟参数写死到内核**。所有链接布局、时钟参数和半主机输出仅作为当前 QEMU 平台配置。
5. **先以静态内存为主**：任务栈和 TCB 静态分配；核心调度器不依赖堆分配，便于在不同厂商芯片上移植。
6. **保留 Cortex-M7 的 FPU/Cache 差异**：M4 阶段可先禁用浮点任务上下文保存，但必须把这一点记录为限制；H743 通常涉及 Cortex-M7、FPU、I/D-Cache、DMA 缓存一致性、TCM/AXI SRAM/外部 RAM 与 MPU 配置。不能假设 M4 的上下文和内存策略可不加验证地直接用于 M7。
7. **不要把厂商 HAL 类型暴露给内核公共 API**。厂商 HAL 只应存在于具体平台适配层。
8. **芯片支持必须通过能力配置明确表达**：例如是否有 FPU、是否启用 lazy stacking、是否有 D-Cache、可用的优先级位数、系统时钟来源、可用 RAM 区域等；不要仅通过芯片型号字符串猜测能力。

### 10.2 建议目录结构（逐步演进，不要求一次性全部实现）

```text
KestrelOS/
├── Cargo.toml
├── build.rs
├── .cargo/
│   └── config.toml
├── linker/
│   ├── qemu-mps2-an386.x
│   ├── stm32f405.x
│   └── stm32h743.x
├── crates/
│   ├── kestrel-kernel/       # 调度器、TCB、队列、时间与同步抽象
│   ├── kestrel-arch-cortex-m/ # Cortex-M 异常入口、上下文切换、临界区
│   └── kestrel-hal/          # Kestrel 自己定义的硬件抽象接口
├── ports/
│   ├── qemu-mps2-an386/
│   ├── stm32f4/
│   ├── stm32h7/
│   └── artery/
├── boards/
│   └── <board-name>/
└── src/
    └── main.rs               # 当前可作为临时 QEMU demo；后续可迁入 examples/
```

目录可以按实际项目规模调整。早期不必立即拆成很多 Cargo crate，但模块边界要先明确；等接口稳定后再拆包。

### 10.3 定时器与时钟设计

- M2 的 SysTick 实现应放在 Cortex-M port 或平台层，不应让通用调度器直接操作 SysTick 寄存器。
- 内核只接收抽象的 `tick()`/时间推进事件。
- 未来某些芯片可能用通用定时器而非 SysTick 作为系统 tick，因此定时器接口应允许平台替换底层实现。
- `1 kHz` 是当前计划的目标节拍，不是固定硬件事实。周期重装值必须来自经验证的实际时钟频率与计数器限制。
- `mps2-an386` 的 tick 配置与 STM32F405/H743/雅特力板级时钟树配置必须分开。

### 10.4 上下文切换与 FPU

- 首阶段仅实现基本整数寄存器上下文，清楚记录 FPU 上下文尚未支持。
- Cortex-M 的硬件异常入栈与软件保存的 R4–R11 需要有明确、经过测试的栈帧定义。
- M7/H743 上若允许任务使用浮点指令，必须设计并验证浮点上下文保存策略（包括 EXC_RETURN、扩展异常栈帧和 lazy stacking 配置），不能直接假定 M4 整数上下文实现足够。
- 具体端口应提供清晰的能力/配置边界；若 FPU 任务上下文尚未实现，应在编译期或启动期明确禁用，而不是静默破坏任务状态。

### 10.5 H743 的缓存与内存要求

- 内核调度和普通任务切换本身不等于 DMA 缓存一致性处理。
- 将来加入 DMA 驱动时，必须按缓冲区所在内存区域和 MPU/Cache 属性，提供 cache clean/invalidate 或非缓存内存策略。
- 需要区分 DTCM、ITCM、AXI SRAM、D-cache 可缓存 SRAM 和可能的外部 RAM；不能用单一连续 RAM 假设覆盖全部内存。
- 当前 M1/M2 QEMU 示例不需要实现 Cache 管理，但设计中不能将这些硬件细节渗透进通用调度器。

### 10.6 雅特力支持要求

“雅特力”涵盖多个系列，后续应根据实际目标系列和型号确认 CPU 内核、FPU、Cache、启动流程、时钟树、定时器和内存布局。不要假定所有雅特力芯片都是 Cortex-M4，也不要在没有型号依据时编造寄存器地址。

新增具体雅特力端口前，先确认用户目标型号/系列；当前阶段先把内核与 Cortex-M 通用机制解耦即可。

### 10.7 对当前 M2 的直接影响

开始 M2 时，按以下原则实现：

1. `main.rs` 只负责启动和演示，不包含通用调度策略。
2. tick 计数和调度时基的语义由内核定义；SysTick 寄存器设置属于 Cortex-M port。
3. 把时钟频率作为平台配置/常量传入，并在注释中说明来源及验证方法。
4. 不要在 `kestrel-kernel` 未来模块里直接引用 QEMU、STM32F4、STM32H7 或雅特力厂商 HAL 类型。
5. 在交接/提交记录中明确标记：当前仅在 QEMU MPS2 AN386 上验证，尚未验证 STM32F405、STM32H743 或雅特力实板。

### 10.8 M3 对后续移植的直接影响

M3 把"线程栈"变成了真实存在的东西，这对其他架构端口提出了新的、明确的要求：

1. **每个 ISA 都要定义自己的初始上下文格式。** Cortex-M 的 8 字硬件异常帧是 ARMv7-M
   特有的事实；RISC-V 需要自己准备 `mepc`/`mstatus`/通用寄存器；x86-64 需要准备
   `iretq` 栈帧。`kernel::task::Task` 里的 `context: usize` 是刻意保持不透明的，
   其他端口只需给出不同的 `usize` 含义，内核代码一行都不用改。
2. **"进入第一个任务"的方法不可复用。** 本项目的 `start_first_task` 依赖
   `CONTROL.SPSEL` 与 `EXC_RETURN`，这在 ARMv7-M 之外没有对应物。新端口的
   `arch::task` 必须自己实现同一语义（从内核栈切到任务栈并跳到入口），
   不能把 Cortex-M 的汇编思路照搬。
3. **栈对齐要求因 ABI 而异。** Cortex-M AAPCS 要求 8 字节；x86-64 SysV 要求 16 字节。
   栈结构体上的 `#[repr(align(N))]` 必须按目标 ABI 调整，而不是固定写 8。
4. **静态分配原则继续适用。** M3 不引入堆，任务栈在链接期确定；这个约束应在所有
   早期端口上保持，直到有明确的动态内存设计。

## 11. 当前支持状态声明（2026-10-26 快照，最新状态见 §14）

| 平台 | 状态 | 说明 |
| --- | --- | --- |
| QEMU MPS2 AN386 | M1、M2、M3 已验证 | 裸机启动、半主机日志、SysTick 节拍与 PendSV 链路通过（M2 计时验证在 200 Hz 下通过；1 kHz 受 QEMU 交付能力限制，详见 §5.5）。M3 已验证静态任务栈、初始异常帧、线程模式切换到 PSP，详见 §5.6 |
| STM32F405 | 计划目标，未验证 | 需独立链接脚本、时钟和板级适配 |
| STM32H743 | 未来兼容目标，未验证 | 需处理 Cortex-M7/FPU/Cache/内存区域差异 |
| 雅特力 MCU | 未来兼容目标，具体系列待确认 | 先确认型号，再做系列端口 |

**除上表第一行外，没有任何平台经过验证。** M2 与 M3 的所有结论都只对 QEMU `mps2-an386` 成立。

另外要明确区分"已验证"与"已实现"：M3 只证明**一个**任务能从自己的栈上跑起来、
中断能继续发生；**任务之间不会切换**。任何"能跑多任务""支持抢占"的说法在 M4/M5
完成之前都是错误的。


## 12. 新的最高优先级架构目标：跨 ISA 的最大可移植性

用户进一步明确要求：Kestrel RTOS 的长期目标不仅是 Cortex-M，而是尽可能支持以下 CPU 指令集/架构家族：

- **ARM**：当前先做 Cortex-M4；后续包括 Cortex-M7（STM32H743）和其他 ARM profile。注意 Cortex-M 与 Cortex-A/R 在异常模型、MMU/MPU、启动和特权级方面差异很大，不应假设一个低层 port 能覆盖所有 ARM。
- **x86 / x86-64**
- **LoongArch**
- **MIPS**
- **RISC-V**（用户写作 “Risc”，按 RISC-V 目标理解；若指其他架构需进一步确认）

这是长期可移植性目标，不表示这些架构当前已经支持。当前唯一实际验证的平台仍为 QEMU `mps2-an386` 上的 Cortex-M4，已验证范围是 M1 启动、M2 节拍/重调度链路、M3 静态任务栈与 PSP 切换。

### 12.1 必须采用分层架构

目标分层：

1. **架构无关内核（kernel core）**
   - 调度器策略（固定优先级、抢占、就绪队列）
   - 任务状态、TCB 的通用字段
   - tick/timeouts、延时队列
   - 同步原语（队列、信号量、互斥锁等）
   - 内核对象生命周期与错误码
   - 可选内存分配接口；早期核心应优先支持静态分配
   - 不允许直接出现 ARM NVIC、SysTick、PendSV、x86 APIC、LoongArch CSR、MIPS CP0、RISC-V CSR 等架构专属寄存器访问

2. **通用 CPU/ISA 端口（arch port）**
   - 复位入口和启动汇编
   - 最低级异常/中断入口与返回
   - 任务上下文初始化、保存、恢复
   - 触发软件调度/请求上下文切换
   - 临界区和中断屏蔽原语
   - CPU 特性探测或编译期 capability 配置
   - 内存屏障、原子操作、TLS/每 CPU 数据（若支持 SMP）
   - 该层必须按实际 CPU 子架构/ABI 划分，不可把所有 ARM 或所有 MIPS 当成完全相同的端口

3. **平台/芯片适配层（platform/chip）**
   - 时钟树、系统 tick 定时器
   - 中断控制器（NVIC、APIC/IOAPIC、PLIC/APLIC、GIC 等，依平台而定）
   - UART/串口、GPIO、DMA、Cache/MPU/MMU 配置
   - 物理内存映射、RAM/ROM 区域与启动介质
   - 复位原因、芯片外设初始化

4. **板级与模拟器层（board/emulator）**
   - 链接脚本、启动参数、设备树/平台描述
   - QEMU machine 或真实开发板配置
   - 输出日志后端（半主机、UART、串口控制台等）

5. **驱动层**
   - 尽量采用清晰的设备驱动接口，驱动与内核调度策略分离
   - 需要时区分轮询、中断、DMA 驱动能力
   - 不假设所有平台都有相同 DMA、Cache、MMU 或中断控制器

### 12.2 必须区分 ISA、ABI、CPU profile 与板级平台

“支持某个 ISA”不等于能在所有采用该 ISA 的芯片/机器上运行。每一个端口至少需要明确：

- ISA 与子架构：例如 x86-64 与 32 位 x86 不同；RISC-V RV32/RV64 和扩展不同；MIPS32/MIPS64 与具体版本不同；LoongArch32/LoongArch64 需区分；ARM Cortex-M 与 Cortex-A/R 需区分。
- ABI、调用约定、栈对齐、寄存器保存规则。
- 异常/中断模型、特权级和中断控制器。
- MMU/MPU、页表、虚拟内存需求。
- FPU/向量扩展与任务上下文保存策略。
- 原子指令、内存模型和内存屏障。
- SMP 是否支持，以及每 CPU 状态和锁实现。
- 定时器来源、频率与中断路由。
- 启动流程、固件接口（如 UEFI、设备树、Boot ROM 或厂商启动代码）。
- 链接脚本、内存映射和控制台后端。

这些信息应通过每个 port 的明确配置和测试来确认，不允许仅因名称相似就声称兼容。

### 12.3 目录结构建议（跨 ISA 目标）

以下是目标结构草案，可随项目成长调整；不要求当前一次性创建所有目录：

```text
KestrelOS/
├── Cargo.toml
├── crates/
│   ├── kestrel-kernel/        # 完全架构无关的内核策略
│   ├── kestrel-hal/           # Kestrel 定义的硬件接口/trait
│   ├── kestrel-arch/          # 架构端口公共接口和选择
│   └── kestrel-drivers/       # 通用驱动接口与可复用驱动
├── arch/
│   ├── arm/
│   │   ├── cortex-m/
│   │   │   ├── armv7e-m/      # 当前 M4
│   │   │   └── armv7e-m7/     # M7 差异单独核验，不盲目复制
│   │   └── cortex-a-r/        # 将来独立实现
│   ├── x86/
│   │   ├── x86-32/
│   │   └── x86-64/
│   ├── loongarch/
│   │   ├── loongarch32/
│   │   └── loongarch64/
│   ├── mips/
│   │   ├── mips32/
│   │   └── mips64/
│   └── riscv/
│       ├── rv32/
│       └── rv64/
├── platforms/
│   ├── qemu-mps2-an386/
│   ├── qemu-virt-riscv/        # 未来
│   ├── qemu-x86/               # 未来
│   ├── stm32f405/
│   ├── stm32h743/
│   └── artery-<family>/
└── boards/
    └── <board-name>/
```

不要因为这个目录草案就立即建空目录或把当前工程大规模重构。当前阶段应先建立稳定的模块边界和接口，再按需要拆分 crate。

### 12.4 关键接口建议

内核只调用架构接口，不直接操作寄存器。例如概念上可提供：

- `arch::init()`：初始化当前 CPU 端口
- `arch::request_context_switch()`：请求在安全的异常/调度点切换任务
- `arch::enter_first_task()`：进入第一个任务，通常不返回
- `arch::critical_section(...)`：临界区封装；具体实现依 CPU/平台
- `timer::configure_tick(...)`：由平台层提供定时器能力
- `timer::now()` / `tick::on_interrupt()`：内核可见的时间语义

这些只是接口设计方向，不是已经实现的 API。应根据 Rust 的 `no_std` 约束、异常语义和多架构需求评审后再落地。

特别注意：不同架构的上下文切换机制差异巨大，不能强行用一个“通用寄存器保存函数”实现所有端口。公共接口可以统一，底层汇编、异常入口和任务栈帧必须按架构独立实现。

### 12.5 对 Rust 工程结构的建议

- 先让内核核心 crate 保持 `#![no_std]`，尽量不依赖具体芯片 HAL。
- 用 Cargo feature 或独立 crate 选择架构/平台；每个固件构建只启用一个目标端口，避免同时链接多个启动入口和异常向量表。
- 尽量让架构相关汇编、链接脚本、启动代码局限于相应 port。
- 避免在公共内核 API 暴露厂商 HAL 类型。
- 使用 `cfg(target_arch = "...")` 时需谨慎：Rust 对 LoongArch 的目标支持、工具链版本、目标三元组和 `core` 组件可用性都需要在实现时按当时的稳定状态验证；不要仅根据 ISA 名称假定 Rust 已提供相应 target。
- 先做跨目标 `cargo check` / 编译测试，再做 QEMU 启动测试，最后做真实板卡验证。
- 需要为每个端口建立测试矩阵：编译、启动、异常/中断、任务切换、定时器、FPU 上下文、原子/临界区，以及 SMP（若宣称支持）。

### 12.6 推荐实施顺序

为了避免一开始同时支持多种架构而使项目不可控：

1. **M1/M2（已完成）**：在 QEMU MPS2 AN386 上完成裸机启动与 SysTick；时间语义
   （`kernel::time`）与硬件计数器配置（`arch::armv7m`）已分离。
2. **Cortex-M 端口边界（已完成）**：`kernel` 与 `arch::armv7m` 的责任划分已落地并通过
   `grep` 机械检查 —— 内核里没有任何架构字眼。
3. **Cortex-M 单核调度器（进行中）**：M3 已完成静态任务、栈与 PSP；还差 PendSV 上下文
   切换（M4）与固定优先级抢占（M5）。
4. **新增第二个 ISA 作为架构抽象验证**：建议优先选择 QEMU 支持成熟、Rust target 明确的 RISC-V `virt` 平台，检验内核是否真的没有泄漏 Cortex-M 假设；但需先确认当前工具链目标支持和模拟器配置。
5. **再扩展 x86-64**：先选定启动环境（例如 QEMU 平台和 UEFI/Multiboot 类启动方式），因为 x86 启动、分页、APIC 和特权级与 Cortex-M 很不同。
6. **LoongArch、MIPS**：在具体目标 ABI、Rust target/toolchain、QEMU machine 和异常模型确认后分别实现；不要承诺同一时间全覆盖。
7. **STM32H743 与雅特力**：属于 ARM MCU 端口/芯片平台扩展；需单独处理 Cortex-M7/FPU/Cache 与具体系列外设、时钟和内存差异。

### 12.7 可移植性声明与当前实际状态（2026-10-26 快照，最新状态见 §14.5）

| 目标 | 计划 | 当前状态 |
| --- | --- | --- |
| Cortex-M4 / QEMU MPS2 AN386 | 当前开发平台 | **M1 启动、M2 节拍与重调度链路、M3 静态任务栈与 PSP 均已验证** |
| STM32F405 | ARM MCU 适配 | 未验证 |
| STM32H743 / Cortex-M7 | ARM MCU 扩展 | 未验证 |
| 雅特力 MCU | 按具体系列适配 | 系列/型号待确认，未验证 |
| RISC-V RV32/RV64 | 第二 ISA 端口 | 未实现 |
| x86-32/x86-64 | 独立启动/中断/上下文端口 | 未实现 |
| LoongArch32/64 | 独立端口 | 未实现 |
| MIPS32/64 | 独立端口 | 未实现 |

**重要：最大可移植性不等于“一个二进制到处运行”。** 目标是让架构无关内核代码尽量复用，同时为每个 ISA、ABI、CPU profile 和板级平台提供正确的启动、异常、上下文切换、内存与设备适配。


## 13. 单人开发约束与微内核实施决策（2026-10-26 新增）

### 13.1 用户的开发现实与首要约束

用户明确说明目前是“一人成军”，因此项目方案必须以**一个人可以持续开发、调试、验证和维护**为约束，而不能只追求理论上的架构完整性。

开发决策：

- 保留既定方向：混合式可裁剪微内核、异步消息队列为主、硬实时与可预测延迟优先。
- 初期采用单仓库、单构建流程、单测试入口；不要为了“架构漂亮”一次性拆出大量 crate。
- 先在现有 Cortex-M4/QEMU 基线上增量实现，不做大规模重写。
- 先单核、静态内存、固定优先级抢占调度；多核、动态加载、复杂用户态、完整 POSIX 兼容均推迟。
- 每次只增加一个可验证能力；每个阶段保留可重复的构建和启动基线。
- 模块边界清晰优先于目录/包数量。可以先在现有 crate 内用模块划分，等依赖边界稳定后再拆 crate。
- 所有计划中的架构或平台均不得写成“已支持”，除非通过构建、启动和相应功能测试。

### 13.2 微内核目标架构

Kestrel 目标是**一个通用内核代码库、多个可裁剪配置**，而不是维护多个不同 RTOS：

1. **通用内核核心**：TCB、任务状态、固定优先级调度、就绪队列、时间/超时语义、IPC 核心、同步原语、内核对象生命周期。
2. **架构端口**：初始任务上下文、上下文切换、异常入口/返回、临界区、原子操作、可选 MPU/MMU 机制。
3. **芯片/板级平台层**：启动、时钟、硬件定时器、中断控制器、UART、DMA、内存布局和链接脚本。
4. **可选驱动与系统服务**：UART/SPI/I²C/CAN 等驱动、日志、网络、文件系统、设备管理；在资源受限 MCU 上可以静态链接进固件，在具备保护能力的平台上再逐步放进独立保护域。
5. **用户态/隔离能力是可选档位**：不能假设所有 Cortex-M MCU 都有真正的用户态或完整隔离。MPU 的区域保护与 MMU 的独立地址空间不是同一能力。

推荐逻辑分层：

```text
应用与系统服务
    ↓ 公开 API / IPC / 受控设备接口
IPC 与内核对象
    ↓
实时调度核心
    ↓ 架构抽象接口
CPU 架构端口（Cortex-M、Cortex-A/R、RISC-V、x86、MIPS、LoongArch）
    ↓
芯片/板级平台（QEMU、STM32F405、STM32H743、具体雅特力系列等）
```

依赖约束：

- 通用内核不得直接依赖厂商 PAC/HAL 或芯片寄存器。
- 通用调度器不得直接使用 PendSV、SysTick、PSP 等 Cortex-M 专用概念；这些由 Cortex-M 端口/平台实现。
- 架构端口不得硬编码具体芯片的 UART、时钟树或内存映射。
- 每次固件构建只选择一个架构端口和一个具体平台，避免多个启动入口或异常向量表被同时链接。
- 不要为了未来所有 ISA 的想象需求而过早设计复杂的泛型框架；接口要从当前实现和第二 ISA 的验证中演进。

### 13.3 异步 IPC 与实时性约束

IPC 以**固定容量异步消息队列**为主。这里的“异步”首先指发送者可以提交消息后继续执行，并不要求首版必须引入 Rust `async fn` / Future 执行器。

首版建议：

- 固定容量环形缓冲区；发送路径不动态分配内存。
- 先实现非阻塞 `try_send` / `try_receive`，队列满/空时立即返回明确错误。
- 后续再实现阻塞发送/接收、超时和通知；阻塞由内核任务状态/调度机制处理，不能在队列代码中无限自旋。
- 队列满时默认返回 `Full` 并保留/返回原消息；覆盖旧消息必须是显式策略，不允许隐式覆盖。
- ISR 中只允许有界、非阻塞的 IPC 操作；不得在 ISR 中阻塞、分配内存或执行复杂服务逻辑。
- ISR 发布消息后如唤醒更高优先级任务，应请求在合适的异常边界重新调度，而不是在 ISR 中执行普通任务的阻塞流程。
- 明确队列容量、消息最大大小、复制成本、生产者/消费者数量、并发模型、内存序和唤醒规则。
- 不默认承诺无锁；先选择容易证明正确且执行时间有界的实现。

硬实时关键路径规则：

- 调度决策避免堆分配和无界遍历。
- 临界区尽量短，禁止持锁调用未知或不可控时长的代码。
- 任务创建首版优先静态配置。
- 定时器/超时结构需要明确最大对象数与最坏执行复杂度。
- 日志采用有界缓冲和异步输出，禁止实时任务直接等待慢速串口输出。
- 必须测量/评估中断延迟、最长临界区、上下文切换和任务唤醒延迟；QEMU 功能测试不能代替真实硬件的最坏时序测量。
- “硬实时”是目标，不应在没有指标和测量证据时宣称已经得到证明。

### 13.4 首版调度模型

首版选择：

- 单核。
- 固定优先级抢占式调度。
- 静态任务与固定栈。
- 固定容量就绪队列和 IPC 队列。
- 同优先级轮转作为可选编译期功能。
- 时间片用于同优先级轮转，不替代高优先级抢占。
- 优先级反转处理（例如优先级继承）需在互斥锁引入后单独设计和测试。
- 暂不实现 EDF、多核调度、任务动态加载、完整用户态服务生态。

### 13.5 目标目录结构（渐进迁移，不立即创建全部目录）

```text
KestrelOS/
├── Cargo.toml
├── Cargo.lock
├── .cargo/config.toml
├── build.rs
├── memory.x
├── src/
│   └── main.rs                 # 当前入口，后续逐步收敛为平台启动入口
├── crates/                     # 模块边界稳定后再逐步拆 crate
│   ├── kestrel-kernel/         # 通用调度、任务、时间、IPC、同步
│   ├── kestrel-arch/           # 架构接口/端口选择
│   ├── kestrel-hal/            # 内核需要的硬件能力接口
│   ├── kestrel-abi/            # 公开 API/系统调用契约（后续）
│   ├── kestrel-drivers/        # 可选驱动接口与实现（后续）
│   └── kestrel-services/       # 可选系统服务（后续）
├── arch/
│   ├── arm/cortex-m/
│   ├── arm/cortex-a-r/         # 未来
│   ├── riscv/                  # 未来
│   ├── x86/                    # 未来
│   ├── loongarch/              # 未来
│   └── mips/                   # 未来
├── platforms/
│   ├── qemu-mps2-an386/
│   ├── qemu-virt-riscv/        # 未来
│   ├── stm32f405/
│   ├── stm32h743/
│   └── artery-<family>/
├── tests/
│   ├── scheduler/
│   ├── ipc/
│   └── timing/
└── docs/
    ├── architecture.md
    ├── ipc.md
    ├── realtime.md
    └── porting-guide.md
```

以上为目标结构，不代表文件/目录已经创建。单人开发时，可以先在当前 crate 中使用 `arch`、`platform`、`kernel` 等 Rust 模块，只有当边界稳定、独立测试或依赖隔离有明确收益时再拆 crate。

### 13.6 接口草案与边界

下列为设计契约草案，未经过项目编译验证；实现前需依据实际上下文所有权、ABI 和中断语义评审。

**架构端口职责**：

- 初始化任务 CPU 上下文。
- 请求重新调度。
- 进入/退出临界区。
- 启动第一个任务。
- 处理架构专用异常入口/返回和上下文保存恢复。

Cortex-M 可使用 PendSV 作为切换机制，但通用内核只请求“重新调度”，不直接设置 PendSV 寄存器。

**调度器职责**：

- 维护 TCB、任务状态、就绪队列、阻塞和唤醒。
- 提供最高优先级就绪任务选择。
- 资源上限明确，不依赖实时关键路径中的动态分配。

**消息队列职责**：

- 提供固定容量的非阻塞发送/接收。
- 满/空/关闭/超时返回值明确。
- 阻塞、超时和任务唤醒由内核调度/等待机制统一管理。
- IPC 句柄、权限检查和对象生命周期后续再实现，不要首版就引入复杂对象系统。

**时钟职责**：

- 平台提供单调递增时间源和经验证的频率。
- 内核统一管理延时和超时语义。
- 不假定所有平台均为 1 kHz SysTick；需明确计数器溢出、精度和读取成本。

### 13.7 单人开发分阶段路线图

每个里程碑只引入一类主要变化，完成验收后再继续。

1. **M1：保留现有启动基线（已验证）**
   - QEMU `mps2-an386` Cortex-M4 启动输出已验证。
   - 后续重构不得无理由破坏可重复启动命令。

2. **M2：时钟抽象与重调度请求（已完成，见 §5.5）**
   - 先验证平台时钟频率。
   - 将硬件计时器初始化与内核时间语义分离。
   - 验收：通用内核不直接访问 Cortex-M 专用寄存器；启动回归测试通过。

3. **M3：静态任务与首次上下文切换（部分完成，见 §5.6）**
   - 已完成：TCB、固定栈（静态分配 + 哨兵 + 高水位）、初始异常帧、切换到 PSP、
     一个任务入口的最小验证。
   - **未完成（顺延到下一个里程碑）**：空闲任务、多任务、让出 CPU、阻塞与恢复。
     当前只有一个任务，且它一开始运行就不会被换出。
   - 验收状态：栈对齐与边界有运行期检查（`aligned to 8`、`guard intact`、
     `local in stack`、`distinct MSP`）；"多个任务能够启动/让出/阻塞/恢复"这一条
     **尚未满足**，需在 M4（PendSV 上下文切换）之后补齐。

4. **M4：固定优先级抢占调度**
   - 就绪队列、阻塞/唤醒、超时和可选同优先级轮转。
   - 验收：确定性测试覆盖抢占顺序、阻塞唤醒与时间片行为。

5. **M5：有界异步 IPC**
   - 先非阻塞固定队列，再加入等待、超时、通知。
   - 验收：满/空、超时、并发收发、ISR 非阻塞语义、优先级唤醒有测试。

6. **M6：第二 ISA 验证抽象**
   - 优先评估 Rust target 与 QEMU 支持成熟度较好的 RISC-V `virt`。
   - 验收：同一组通用调度器/IPC 测试在 Cortex-M 和 RISC-V 通过；不把尚未验证的目标标为已支持。

7. **M7：驱动服务与保护域**
   - 先实现驱动任务、请求/响应队列和设备所有权。
   - 再按平台能力实现 MPU/MMU 保护、系统调用和独立用户态服务。
   - 验收：隔离配置具备负向测试；非法访问按设计被拒绝或触发预期异常。

8. **后续扩展**
   - STM32H743：额外验证 Cortex-M7、FPU、Cache、TCM/AXI SRAM、DMA 一致性。
   - 雅特力：先确认具体系列/型号，再确定对应芯片平台。
   - x86-64、LoongArch、MIPS：每次只做一个端口，分别验证 target、ABI、启动、异常和上下文切换。

### 13.8 里程碑的完成定义

每个里程碑至少具备：

- 一条可复制的构建命令。
- 一条可复制的运行/测试命令（若该阶段适用）。
- 明确的验收条件。
- 已知限制与未验证事项。
- 不破坏前一里程碑的回归测试。

单人项目不追求一次设计完所有未来功能。应以可验证的增量、可回退的提交和文档同步来降低维护成本。每次交给新 Agent 时，先让它读取本交接文档、检查真实文件和 Git 状态，再修改代码；不要仅依据旧对话或目录规划猜测工程现状。

---

## 14. 2026-12-18 状态更新：M5 / M6 / 第二 ISA 与项目结构（最新，优先于上文快照）

> 本节由接手 Agent 在完成 M5/M6 与跨 ISA 验证后追加。§1–§13 保留为需求来源与历史记录，
> 其中"下一步为 M4/M5"等表述已经过时；以本节与 `docs/` 下的里程碑记录为准。

### 14.1 实际完成并验证的能力

- **M4（此前已完成，保留）**：PendSV 保存/恢复 R4–R11、多任务轮转；记录在 `docs/logs/m4-log/`。
- **M5 固定优先级抢占调度器**（`src/kernel/sched.rs`、`src/kernel/task.rs`）：
  - 单核、固定优先级（数值越大越高）、`u32` 就绪位图、`MAX_TASKS = 12`；
  - 阻塞/唤醒（`block_current`、`wake`、`wake_highest_waiter`、`wake_all`）、
    `yield_now`、`delay`/`delay_until`、绝对截止 tick 超时（回绕安全）；
  - 可选同优先级时间片轮转（默认 2 tick）：只让给同优先级就绪者，高优先级任务不会因
    时间片耗尽被低优先级抢占；
  - 更高优先级就绪立即抢占（包括从 ISR/IPC 唤醒）；`on_context_saved` 可返回同一上下文，
    端口因此只在 `next != saved` 时计入真实切换次数；
  - 端口钩子 `kernel::port::{install, critical, request_switch}`：函数指针依赖倒置；
    临界区内请求切换延迟到最外层恢复中断之后提交。
- **M6 有界异步 IPC**（`src/kernel/ipc.rs`，语义详见 `docs/ipc.md`）：
  - `Queue<CAP, WORDS>`：`try_send/try_receive`（满返回 `Full` 不覆盖；空返回 `Empty`）、
    阻塞 `send/receive` + `Timeout::{Immediate, Ticks(n), Forever}`、`close()` 唤醒全部等待者；
  - 临界区内完成"检查条件 + 登记等待者 + 进入阻塞"，无丢失唤醒；入/出队成功唤醒最高优先级等待者；
  - ISR 安全：仅 `try_send/try_receive/close` 可在中断中使用；
  - 内核自带节拍事件通道 `ipc::TICK_EVENTS`（容量 8），`time::on_tick()` 非阻塞发布，满则丢弃并计数。
- **异步日志服务雏形（M7 的第一步）**：`src/demo.rs` 的 `logger` 任务独占控制台；
  `task0/task1/pulse` 只向有界 `LOG_Q` 非阻塞投递请求，满则丢弃并计数。
- **跨 ISA 结构**：内核库 `src/lib.rs` + 两个固件入口 `src/bin/{arm,riscv}.rs`；
  `src/selftest.rs` 为架构无关的 8 任务 14 断言自测套件，只使用中性端口契约。
- **RISC-V RV32IMAC / QEMU virt 端口**：`src/arch/riscv32/`、`src/platform/qemu_virt_riscv32.rs`、
  `src/bin/riscv.rs`、`link-riscv32.x`；零第三方依赖（自有启动、陷阱入口、UART16550、CLINT 定时器）。
  实测结果、陷阱帧布局与已知限制见 `docs/riscv-port-log.md`。

### 14.2 新的文件布局（实际）

```text
Cargo.toml            [lib] kestrel + [[bin]] KestrelOS(ARM) / KestrelOS-riscv；features:
                      arch-armv7m(默认) | arch-riscv32；platform-qemu-mps2-an386(默认) | platform-qemu-virt-riscv32；
                      lang-zh | lang-en；selftest
build.rs / .cargo/config.toml / memory.x / link-riscv32.x
run.sh                唯一入口：--arch arm|riscv --selftest --release --lang zh|en --timeout N --check --no-build
src/lib.rs            库根、打印宏、panic handler
src/bin/arm.rs        Cortex-M 入口（#[entry] → runtime::boot）
src/bin/riscv.rs      RV32 入口（_start → runtime::boot）
src/runtime.rs        启动装配、M2 自检（仅当平台提供宿主参考时钟）、spawn、start_scheduler、idle_entry
src/selftest.rs       20 条断言、12 个静态任务的自测任务集
src/demo.rs           常驻演示（5 个任务；保留 M3/M4 ARM 基线输出）
src/console.rs        256 B 定长缓冲格式化输出；ARM 半主机 / RISC-V UART；exit(code)
src/text/{mod,zh,en}.rs
src/kernel/{mod,time,task,sched,ipc,port}.rs
src/arch/{mod.rs,armv7m/{mod,switch,task}.rs,riscv32/...}
src/platform/{mod.rs,qemu_mps2_an386.rs,qemu_virt_riscv32.rs}
docs/architecture.md docs/ipc.md docs/realtime.md docs/porting-guide.md docs/logs/m5-m6-log.md docs/riscv-port-log.md
```

原来的 `src/main.rs` 已拆分/迁入 `src/lib.rs`、`src/runtime.rs`、`src/demo.rs`；`src/bin/arm.rs` 为薄入口。

### 14.3 复制的验收命令

```bash
cd ~/projs/KestrelOS
./run.sh --check --selftest          # ARM debug：纯度检查 + 20/20；退出码 0
./run.sh --release --selftest        # ARM release：20/20；退出码 0
./run.sh --lang en --selftest        # ARM 英文：20/20 passed；退出码 0
./run.sh --timeout 4                 # ARM 常驻演示
./run.sh --arch riscv --selftest     # RISC-V debug：结果与退出码见 docs/riscv-port-log.md
./run.sh --arch riscv --timeout 4    # RISC-V 常驻演示
```

QEMU 退出码即自测结论：固件在所有断言通过后调用 `console::exit(0)`（ARM 半主机 `SYS_EXIT`，
RISC-V syscon test-finisher 0x5555），失败时 `exit(1)`。`--selftest` 有 30 秒看门狗（`--timeout` 可覆盖）。

**Cortex-M4 实测（2026-12-18）**：debug、release、英文三种配置均通过、QEMU 退出码 0：
当天第一轮为 `14/14`（M5/M6），第二轮加入同步原语后为 `20/20`（见 §15）。
逐条输出摘录见 `docs/logs/m5-m6-log.md` §7。演示输出可见 M3/M4 基线（PSP、局部变量在栈内、
R4–R11 已恢复、双栈分离均为真）以及异步日志/心跳。

已知现象：M2 计时自检在宿主高负载（并行构建等）时偶发偏差 >2% 被判"可疑"，空闲时通过；
这是宿主调度抖动，非节拍配置回归。调度启动后 PendSV 只在需要时挂起（M2 阶段仍每 tick
一次以保留 `tick ≈ pendsv` 的可观测判据）。

### 14.4 开发约束的落地检查

- `./run.sh --check`：扫描 `src/kernel/` 的架构/平台关键字，排除 `//!` 文档行后必须无输出；
  已通过。内核不直接引用 cortex-m/riscv 类型，只经 `kernel::port` 函数指针请求。
- 所有新增面向人文本进入 `src/text/{mod,zh,en}.rs`；`--lang en` 自测通过。
- 仍为单仓库、单构建入口（`run.sh`）、静态内存、无堆；无新增第三方依赖（RISC-V 端口零依赖）。
- 模块注释：`port.rs / sched.rs / ipc.rs / task.rs / selftest.rs / console.rs / riscv32/* / qemu_virt_riscv32.rs`
  均写了"做什么 + 为什么 + 已知限制"的中文文档注释。

### 14.5 最新支持状态表（替代 §11/§12.7 的旧快照）

| 目标 | 状态 | 说明 |
| --- | --- | --- |
| Cortex-M4 / QEMU mps2-an386 | **已验证（模拟）** | M1–M4 + M5 调度 + M6 IPC + M7 同步原语 + 异步日志演示；debug/release/英文自测 20/20 |
| RISC-V RV32IMAC / QEMU virt | **已验证（模拟）** | 同一内核、同一自测源码；debug/release/英文均 20/20、退出码 0；机器模式直启；零第三方依赖；详见 `docs/riscv-port-log.md` |
| STM32F405 / STM32H743 / 雅特力 | 未实现、未验证 | 需芯片平台：时钟树、链接布局、UART、定时器、真实板启动；H7 另需 FPU/Cache 设计 |
| 真实 RISC-V 开发板 | 未验证 | QEMU virt 通过不等于板级支持 |
| x86-64 / LoongArch / MIPS | 未开始 | 每个都需独立端口；先确认 Rust target 与 QEMU 支持 |
| FPU 上下文 | 未实现 | ARM 目标未开 FPU、RISC-V 目标无 F 扩展；任务不得使用浮点 |
| MPU/MMU、用户态隔离、系统调用、权限/句柄 | 未实现 | M7 的后续档位；当前所有任务特权线程/M 模式 |
| 互斥锁 / 优先级继承 | **已实现并验证（M7）** | 非递归互斥锁 + 计数信号量 + 定向移交 + 有效优先级不动点重算；20/20 含专门的反转对照用例；**优先级天花板/死锁检测未做** |
| 多核 SMP、动态加载、POSIX 兼容 | 不在当前范围 | 交接文档 §13.1 明确推迟 |
| 真实硬件 WCET/中断延迟/抖动测量 | 未做 | QEMU 不能替代；见 `docs/realtime.md` §3 |

### 14.6 剩余路线（相对交接文档 §13.7 的进度）

| 原路线 | 状态 |
| --- | --- |
| M1 启动基线 | 已完成 |
| M2 时钟抽象与重调度请求 | 已完成 |
| M3 静态任务/首次切换 | 已完成（含 M4 记录） |
| M4 固定优先级抢占调度（原文编号） | **已完成**（本仓库 M5；见 `docs/logs/m5-m6-log.md`） |
| M5 有界异步 IPC（原文编号） | **已完成第一版**（非阻塞 + 阻塞/超时/关闭/通知计数未做；见 `docs/ipc.md` §9） |
| M6 第二 ISA 验证抽象 | **已完成对 RV32/QEMU virt 的验证**（同一套通用调度器/IPC 测试在 Cortex-M4 与 RISC-V 均通过；详见端口记录）；其它 ISA 未开始 |
| 同步原语（§13.4 要求） | **已完成**：计数信号量 + 优先级继承互斥锁（`docs/logs/m7-sync-log.md`） |
| M7 驱动服务与保护域 | **完成雏形**：异步日志服务任务 + 有界队列 + 设备独占；MPU/MMU、系统调用、独立用户态服务、负向隔离测试未做 |
| 后续：STM32F405/H743/雅特力 | 未开始（路线见 `docs/porting-guide.md` §4） |
| 后续：x86-64/LoongArch/MIPS | 未开始 |

### 14.7 建议下一位 Agent 的起点

1. 先读 `README.md`、`docs/architecture.md`、`docs/logs/m5-m6-log.md`、`docs/riscv-port-log.md`，
   运行 `./run.sh --check --selftest` 与 `./run.sh --arch riscv --selftest` 复核基线；
2. 想增强内核：优先级继承互斥锁 / 通知计数 / 超时测试 / 任务 `Suspended` 与退出——每次只加一类，
   在 `src/selftest.rs` 加确定性断言并在两个端口跑；
3. 想做真实硬件：选 STM32F405 起步，按 `docs/porting-guide.md` §4 新增平台，先 M1/M2 等价
   验证，再跑全部自测与真实时序测量；
4. 想做保护域（M7）：选支持 MPU 的 Cortex-M（如 F405 8 区域 MPU）或 RISC-V PMP，先做
   "非法访问被拒绝/触发预期异常"的负向测试，再谈用户态服务；
5. 修改后同步更新本节状态表与对应 `docs/*.md`；不要把未实测的能力写成"已支持"。

---

## 15. 2026-12-18 第二轮：同步原语与优先级继承（M7 起点）

> 详细实施与实测输出：`docs/logs/m7-sync-log.md`。本节只给状态与结论。

### 15.1 新增能力

- `src/kernel/sync.rs`：
  - `Semaphore::new(n)` / `try_take` / `take(Timeout)` / `give` / `count`：计数通知，
    `give` 计数加一（饱和）并唤醒**有效优先级最高**的等待者；
  - `Mutex::new()` / `lock` / `try_lock` / `unlock` / `owner`：**非递归**、无超时、带
    **优先级继承**；解锁时**定向移交**（owner 直接写成选中等待者并唤醒）而不是"置空后抢"。
- 调度器：TCB 增加 `effective_priority` 与 `wait_owner`；**所有优先级比较改用有效优先级**；
  新增 `recompute_effective_priorities()`（沿"谁在等谁的锁"传播到不动点，最多 `MAX_TASKS` 轮）
  与 `select_highest_waiter()`；`block_current` 在 `WaitKind::Mutex` 上触发重算；所有唤醒路径
  在临界区内重算；`MAX_TASKS` 8 → **12**。
- 自测 14 → **20 条**、任务 8 → **12 个**（新增 `pi_lo` 1 / `pi_hi` 6 / `pi_mid` 3 / `sem_taker` 2，
  上电后先阻塞在各自"发令信号量"上，不影响旧用例）。
- ARM `TASK_STACK_WORDS` 512 → **1024**（4 KiB/任务）：新增用例后 orch 栈水位曾达 511/512 且
  哨兵被覆盖，属真实溢出，已修复（RISC-V 原本就是 1024）。

### 15.2 本轮修复的真实缺陷（务必不要回退）

1. **嵌套临界区提前开中断**（`kernel::port::critical`）：旧实现每层都保存/恢复中断令牌，
   内层退出会在外层仍处临界区时重新打开中断，破坏多字段调度不变式。现在只有最外层
   保存/恢复并提交挂起切换；内层只增减深度。症状曾是 `UsageFault: failed exception return
   integrity check`。
2. **IPC 阻塞路径的丢唤醒窗口**：`send`/`receive` 原先"登记等待者"与"进入阻塞"分两次进临界区，
   中断在两步之间入队/出队会看到"已登记但未 Blocked"而跳过唤醒（`Forever` 下永久丢失）。
   现已把"检查 + 登记 + 阻塞"放进**同一个** `port::critical`；信号量/互斥锁同样模式。
3. **互斥锁定向移交被误判为递归加锁**：被移交唤醒的任务会看到 `owner == 自己`，早期实现
   把它当作重复加锁并触发断言停机。现在只有"未阻塞路径上锁已在自己手里"才算递归；唤醒后
   直接认领。

### 15.3 实测（2026-12-18 第二轮）

| 配置 | 结果 |
| --- | --- |
| ARM debug `./run.sh --check --selftest` | 纯度 OK；**20/20**；退出码 0（连续 3 次） |
| ARM release / 英文 | **20/20** / **20/20 passed**；退出码 0 |
| RISC-V debug（连续 3 次）/ release / 英文 | **20/20** / **20/20** / **20/20 passed**；退出码 0 |
| 构建 warning | ARM 与 RISC-V 均 0 |

用例 18/19 是**优先级反转对照实验**：`pi_lo`(1) 持锁自旋、`pi_hi`(6) 等锁、`pi_mid`(3) 就绪；
观测窗口内 `pi_lo` 有效优先级 == 6 且 `pi_mid` 进度恒为 0（继承失效时它会抢占并留下非零进度）。

### 15.4 新增/更新的文档

- 新增 `docs/logs/m7-sync-log.md`（设计、协议、缺陷记录、逐条实测、限制）
- 新增 `docs/context-checkpoint.md`（后续 Agent 接手用的压缩上下文）
- 更新 `docs/architecture.md`（同步原语与继承、TCB 字段、状态矩阵）、`docs/ipc.md`（原子登记模式
  修正说明）、`docs/realtime.md`（反转缓解的边界）、`docs/porting-guide.md`（20/20 与栈大小）、
  `README.md`、`docs/logs/m5-m6-log.md`（历史标注）、`docs/how-rtos-works.md`（状态提示）

### 15.5 同步原语的已知限制（不要外推）

1. 互斥锁非递归、无超时、无优先级天花板、无死锁检测；等待者按有效优先级排序而非 FIFO。
2. 继承只沿互斥锁等待链传播；持锁者若阻塞在队列/信号量上，提升不沿该等待继续。
3. 重算是 O(N² × MAX_TASKS) 扫描，仅发生在阻塞/唤醒/解锁边界；N 很大时需改为增量维护。
4. 信号量没有关闭/所有权语义；`give` 后若被更高优先级任务抢先 `take`，原等待者会重新阻塞
   （标准信号量语义），未证明无饥饿。
5. 链式继承有算法但本轮只有单层继承的确定性用例；未做形式化验证。
6. 仍只在 QEMU 上验证，无真实硬件时序数据。

### 15.6 建议的下一步（按优先级）

1. **补链式继承与多锁自测**：A 等 B 的锁、B 等 C 的锁、或两个互斥锁交叉（只在确定顺序下）；
   并加入"超时锁等待"的评审（当前明确不支持）。
2. **M7 保护域**：先实测 QEMU `mps2-an386` 是否实现 MPU（`MPU_TYPE` 寄存器），若支持则做
   "栈越界触发 MemManage 并被内核捕获"的负向测试；若 QEMU 不实现，改用软件权限检查/句柄
   隔离并如实标注"非硬件隔离"。RISC-V 侧评估 PMP（QEMU virt 支持 pmp）。
3. **真实芯片**：STM32F405 最小端口（按 `docs/porting-guide.md` §4），再谈 H743/雅特力。
4. **x86-64/LoongArch/MIPS**：各自独立端口，先确认 Rust target 与 QEMU machine。
5. 任何改动后同步更新本节与对应 `docs/*.md`；未实测的能力继续标为未验证。

---

## 16. 2026-12-18 第三轮：缺陷登记册、始终生效的 fail_fast、负向测试骨架、M7 保护域第一切片

> 详细记录：新增 `docs/known-issues.md`（**缺陷/设计风险权威登记册**）与 `docs/logs/m7-protection-log.md`。
> 本节只给结论与下一步。**新增的硬性要求：出现严重 bug 或设计缺陷必须登记到 `docs/known-issues.md`，
> 携带 goto 锚点；未修复项着重标记；修复项简单说明修复方案并保留回归证据。**

### 16.1 新增能力与修复

1. **缺陷登记册 `docs/known-issues.md`**：编号 `KI-xxx` 只增不复用；状态 🟥 OPEN / 🟨 MITIGATED / 🟩 FIXED；
   每条带 `路径:行号` + 符号名 goto；§1 未修复（当前 KI-001/002/004…/016/024），§2 已修复（KI-003/017/018/019–023）
   各带"症状 / 根因 / 修复方案"；§3 追加式变更记录。**工程纪律：发现即登记 → 修复后移入 §2 并写修复方案。**
2. **`crate::fail_fast(msg) -> !`**（`src/lib.rs`）：始终生效（release 也生效）的冷路径快速失败，打印语言无关
   前缀 `FAIL-FAST:` + 本地化原因后 `console::halt()`。用于"调用方违反 API 契约、继续跑必然损坏状态"。
3. **修复 KI-003（高，仅 release 的真实互斥破坏路径）**：`Mutex::try_lock`/`lock` 的递归分支与 `unlock`
   的非持有者分支原为 `debug_assert!`，release 被编译掉 → 递归加锁静默成功、解锁一次后互斥失效。
   现三处均为 `crate::fail_fast(...)`。修复前 release 实测 `try_lock` 两次都返回 `true` 并继续 20/20；
   修复后 release 打印 `FAIL-FAST: 互斥锁非递归…` 并停机。同步修正 KI-017（`sched.rs` 注释 8→12）。
4. **负向测试骨架 `./run.sh --neg <case>`**（`src/negative.rs`，feature `negative` + `neg-<case>` 编译期单选）：
   `recursive`、`unlock-not-owner`、`mpu-guard`（仅 ARM）。判定 = 日志含 `FAIL-FAST` 与用例标记、且不含
   `NEG_NOT_DETECTED`。选 0/多个用例、或在非 ARM 上选 `mpu-guard` 均编译期/脚本拒绝。
   变异测试：把 `try_lock` 改回 `debug_assert` → `NEG_NOT_DETECTED`、退出码 1（护栏非空转）。
5. **M7 保护域第一切片（ARM）**：`src/arch/armv7m/mpu.rs`。
   - 实测 QEMU 11.1.0 `mps2-an386 -cpu cortex-m4`：`MPU_TYPE=0x0000_0800` → **8 个区域**，`CPUID=0x410fc240`
     （"QEMU 不实现 MPU"在此 machine 上不成立）；RISC-V `virt`：`pmpaddr0` 可写读回（强制语义未验证）。
   - `armv7m::mpu::init()` 在平台 `init()` 中默认调用：`SHCSR.MEMFAULTENA=1`，`MPU_CTRL=ENABLE|PRIVDEFENA`。
     行为中性：开启后 20/20 自测 debug + release 不变。
   - `arm_no_access_guard(base, bytes)`（区域 0、AP=0、XN、最小 32 B）+ `#[exception] fn MemoryManagement()`
     打印 `FAIL-FAST:` + 原因 + `MMFAR` + `CFSR` 后停机。
   - 负向实测 `./run.sh --neg mpu-guard`（debug）：`MPU 区域数=8 护栏已安装=true` →
     `FAIL-FAST: MemManage：…`、`出错地址 MMFAR: 0x20000fe4`（=护栏基址 `0x20000fe0` + 4）、
     `CFSR: 0x00000082`（`DACCVIOL|MMARVALID`）；release 同样通过（`MMFAR: 0x1fffffe4`）。

### 16.2 实测结果（2026-12-18 第三轮）

| 配置 | 结果 |
| --- | --- |
| ARM `./run.sh --check --selftest`（MPU 开启） | 纯度 OK；**20/20**；退出码 0 |
| ARM `./run.sh --release --selftest`（MPU 开启） | **20/20**；退出码 0 |
| RISC-V `./run.sh --arch riscv --selftest` | **20/20**；退出码 0 |
| `--neg recursive` ARM debug/release、RISC-V debug/release、`--lang en` | 全部 `FAIL-FAST: …` → `OK: 负向测试通过` |
| `--neg unlock-not-owner` ARM debug/release、RISC-V debug | 全部通过 |
| `--neg mpu-guard` ARM debug/release | 全部通过（`MMFAR`/`CFSR` 如上） |
| `--arch riscv --neg mpu-guard` | 脚本拒绝（仅 ARM） |
| 构建 warning | 0 |

### 16.3 仍未完成 / 风险（权威清单见 `docs/known-issues.md`）

- 🟥 **KI-001**：任务仍是**特权级**，没有非特权任务、没有 `SVC` 系统调用门、没有按任务 MPU 区域；
  内核对象/其它任务栈仍可被任意任务读写。MPU 护栏是"违规检测能力"，不是任务间隔离。
- 🟥 **KI-024（新）**：MemManage 只能打印并停机，不能终止违规任务让调度器继续（无故障隔离/恢复）。
- 🟥 **KI-002 / KI-004 / KI-005**：互斥锁无超时/防死锁；继承不沿信号量/IPC 等待链；链式继承仍无确定性用例。
- 🟨 **KI-016**：栈护栏能力存在但默认未给任何任务安装（只保护 32 B、8 区域预算）。
- 其余 KI-006…KI-015 见登记册。

### 16.4 建议的下一步（按优先级）

1. **按任务自动安装栈护栏 + 降权**：先把 `TASK_STACK_WORDS` 栈按 4 KiB 对齐并规划 8 个 MPU 区域；
   再实现 `CONTROL.nPRIV=1` 的受保护任务与 `SVC` 门（最简单的系统调用：让受保护任务能输出/让出/退出）。
2. **把 MemManage 升级为"终止违规任务"**（KI-024）：任务退出清理信号量/IPC 等待位与互斥锁所有权。
3. **RISC-V 护栏**：M 模式 PMP 强制语义探针（锁定条目 + 无权限 → access fault），失败则如实保持空缺。
4. **链式继承与多锁自测**（KI-005）、锁超时评审（KI-002）。
5. **真实芯片端口**（STM32F405）与 x86-64/LoongArch/MIPS；任何改动后跑齐 §16.2 矩阵并更新登记册。

### 16.5 2026-12-18 第三轮续：链式继承用例（KI-005）与验证工具缺陷（KI-025）

**KI-005 修复（补测试，不改算法）**

- `MAX_TASKS` 12 → **16**；新增 4 个静态任务（槽位 12–15）：`chain_c`(1) 持 `CHAIN_L2` 自旋、
  `chain_b`(5) 持 `CHAIN_L1` 后等 `L2`、`chain_a`(6) 等 `L1`、`chain_mid`(3) 干扰者。
  四者上电后各自阻塞在发令信号量上，不影响既有用例。
- 新增断言（20 → **22 条**）：
  - `sync.mutex_chained_inheritance`：链形成（A、B 均 `Blocked+Mutex`、owner 归属正确）后放行 MID 并睡 2 tick；
    断言 **A/B/C 有效优先级都 == 6**、C 自旋进度 > 0、MID 进度 == 0；
  - `sync.mutex_chained_handoff_restores`：放行 C 并叫停 MID，按 kind 收 6 条回执；断言两把锁 owner 归 `None`、
    A/B/C/MID 有效优先级回到 6/5/1/3。
- **变异判别**：把不动点循环改成只跑一轮（只传一级继承）→ **仅** T21 失败（21/22），T22 仍通过。
  证明该用例确实在判别多级传播，而不是被别的断言顺带覆盖。

**KI-025（新发现，高）：ARM 自测失败仍以 QEMU 退出码 0 结束**

- 症状：`tally` 有失败项、打印"存在失败项"、调用 `console::exit(1)`，但 `run.sh` 打印 `QEMU 退出码 0`、
  `OK: 自测通过`、脚本退出码 0 —— **红灯报成绿灯**（KI-005 变异测试时暴露）。
- 根因：ARM 的 `exit(code)` 忽略 `code`，永远传半主机 `ADP_Stopped_ApplicationExit (0x20026)`，QEMU 映射为 0。
  RISC-V 的 syscon 路径无此问题（0 → 0x5555，非 0 → 0x3333）。
- 修复：非零改传 `ADP_Stopped_RunTimeErrorUnknown (0x20023)` → QEMU 退出码 1；`run.sh` 现有判定随即生效。
- 实测：同一变异下修复前 `run.sh` 退出码 0 且打印 OK；修复后 `QEMU 退出码 1`、
  `!! 自测存在失败项（退出码 1）`、脚本退出码 **1**；正常路径仍为 0。（细节：ARM 上自定义码 1/2 都折叠成 1，
  具体原因看日志结论行。）

**本节实测（2026-12-18 第三轮续）**

| 配置 | 结果 |
| --- | --- |
| ARM `--check --selftest` / `--release --selftest` / `--lang en --selftest` | **22/22** / **22/22** / **22/22 passed**；退出码 0 |
| RISC-V `--selftest` / `--release --selftest` | **22/22** / **22/22**；退出码 0 |
| 负向 `--neg recursive`（ARM）、`--neg mpu-guard`（ARM）、`--arch riscv --neg unlock-not-owner` | 全部 `OK: 负向测试通过` |
| 变异（继承只传一轮） | 21/22，`run.sh` 退出码 1（修复 KI-025 后能正确传播） |
| 构建 warning | ARM / RISC-V 各配置 0 |

### 16.6 2026-12-18 第三轮续 2：RISC-V PMP 护栏（两端口都有硬件越权捕获）

**新增 `src/arch/riscv32/pmp.rs`**

- `entry_count()`：向 `pmpaddr15` 写全 1 读回再清零 → QEMU `virt` 实测 **16** 条；
- `arm_no_access_guard(base, bytes)`：在条目 3（`pmpcfg0` 最高字节）安装
  **锁定**（`L=1`）、NAPOT（`A=0b11`）、`R=W=X=0` 的护栏；`pmpaddr = (base>>2) | ((1<<(n-2))-1)`；
  `bytes ≥ 32`、2 的幂、基址对齐；**锁定直到复位不可撤除**（无 `disarm`，与 ARM 不同）；
- 陷阱分派：`rust_trap_handler::classify` 在 `mcause ∈ {1(取指), 5(load), 7(store)}` **且** `pmp::is_armed()` 时
  走新的 `TrapCause::AccessFault`，打印 `FAIL-FAST:` + 本地化原因 + `mtval` + `mcause` 后停机；
  护栏未装时仍是原来的 `fatal_trap`（避免把真实内存错误误报成护栏）；
- 负向用例：`neg-mpu-guard` 现两端口可用（ARM 用 MPU 栈护栏、RISC-V 用 PMP 护栏槽），
  `run.sh` 不再拒绝 `--arch riscv --neg mpu-guard`。

**实测（第三轮续 2）**

| 命令 | 关键输出 |
| --- | --- |
| `./run.sh --arch riscv --neg mpu-guard` | `MPU 区域数=16 护栏已安装=true`；`FAIL-FAST: PMP 护栏拦截了越权访问…`；`mtval: 0x80006bc4`；`mcause: 0x00000007` → OK |
| `./run.sh --arch riscv --release --neg mpu-guard` | `mtval: 0x80002c04`、`mcause=7` → OK |
| `./run.sh --lang en --arch riscv --neg mpu-guard` | `FAIL-FAST: PMP guard caught a forbidden access…` → OK |
| 变异：`cfg_byte` 改为 `0x18`（`L=0`） | 护栏"已安装"但写入成功 → `!! 越界写竟然成功返回…` + `NEG_NOT_DETECTED`，`run.sh` 退出码 **1** |
| 回归 | ARM `--check/--release/--lang en` 与 RISC-V debug/release 自测全 **22/22**；`--neg recursive`/`unlock-not-owner` 两端口通过；warning 0 |

**规则实证**：RISC-V M 模式下**未锁定** PMP 条目对 M 模式访问不起作用，只有 `L=1` 才强制 —— 变异测试直接证明了这一点，
也解释了为什么 RISC-V 护栏"装上就撤不掉"（`pmpcfg`/`pmpaddr` 对锁定条目的后续写入被硬件忽略）。

**仍然 OPEN（KI-001）**：两端口都只有"越权捕获"，没有非特权任务（ARM `CONTROL.nPRIV` / RISC-V U 模式）、
没有系统调用门（`SVC` / `ecall` 作为 syscall）、没有按任务切换区域、捕获后只能停机（KI-024）。

**下一步建议**：把 ARM 侧任务降权到非特权线程并加最小 `SVC` 门（先做 3 个系统调用：`yield`、`exit`、`write`），
再让 RISC-V 跟到 U 模式；随后处理 RISC-V 中断委托（`mideleg`）与 `MPRV` 访问切换。真实芯片端口与
x86-64/LoongArch/MIPS 端口顺延（见 §16.4）。

### 16.7 2026-12-18 第三轮续 3：非特权线程模式硬件实证（`--neg unpriv`）与 KI-026

- 新增负向用例 `./run.sh --neg unpriv`（仅 ARM，`neg-unpriv` feature）：MPU 区域 1 = Flash 4 MiB
  `AP=0b110`（非特权只读可执行）、区域 2 = 专用 4 KiB 栈 `AP=0b011`（可读写不可执行）；裸汇编
  `run_unprivileged` 切 MSP → `CONTROL.nPRIV=1` → `isb` → `ldr r3,[target]`。结果：
  `MMFAR=0x20000000`（= `PRIV_DATA` 符号地址）、`CFSR=0x00000082`（`DACCVIOL|MMARVALID`，无 `MSTKERR`）
  → `FAIL-FAST: MemManage…` → OK。说明降权真实生效，且 `PRIVDEFENA` 下非特权只能访问显式授权区域。
  变异（跳过 `nPRIV` 置位）→ 读取成功 → 静默自旋 → `run.sh` 退出码 1。
  细节：必须裸汇编（普通函数改 MSP 后编译器溢出槽会先撞新栈外的地址，导致 MMFAR 不是目标地址）。
- **KI-026（新发现，高，验证工具）**：`run.sh --neg` 判定用 `grep -aq "FAIL-FAST"` 匹配整份日志，
  而固件启动提示行 `预期：下面打印 FAIL-FAST 原因后…` 本身含该 token → 恒为真；当固件"既不触发故障
  也不打印 `NEG_NOT_DETECTED`"（如上面的变异）时会被误判通过、退出码 0。修复：提示文案去掉 token +
  判定改为 `grep -aqE '^FAIL-FAST:'`（只认行首实际故障行）。实测修复前退出码 0、修复后退出码 1。
- 回归：`--neg unpriv`、`--neg mpu-guard`（ARM/RISC-V）、`--neg recursive`、`--neg unlock-not-owner` 全部通过；
  warning 0。
- 仍未做（KI-001 OPEN）：任务本身未降权（无 `Task::unprivileged`、PendSV/初始入口不切 `CONTROL.nPRIV`）、
  无 `SVC` syscall 门、无按任务 MPU 区域、捕获后仍停机（KI-024）。实现顺序见 `docs/logs/m7-protection-log.md` §9.5。

### 16.8 2026-12-18 第三轮续 4：ARM 非特权任务 + SVC 系统调用门（KI-001 实质推进）

- 内核：`Task.unprivileged`（默认 false）+ `sched::{set_unprivileged,current_unprivileged,is_unprivileged,exit_current}`；
  新模块 `kernel::syscall`（`SYS_YIELD=0`/`SYS_EXIT=1`/`SYS_REPORT=2`，未知号 -1；结果槽
  `report_value()/exit_code()/reset_results()`）；`MAX_TASKS` 16 → 17。
- ARM 端口：`arch::armv7m::syscall`（`svc 0`，`r12`=服务号、`r0`=参数/返回）；`SVCall` 区分"首次进入任务跳板"
  （`BOOT_SVC_PENDING`）与运行期系统调用（读 `psp::read()` 的 8 字硬件帧、写回 r0）；`pendsv_switch` 之后
  `apply_thread_privilege()` 按下一任务置/清 `CONTROL.nPRIV`（Handler 模式写、`isb`）；首任务入口
  `CONTROL = 2 | nPRIV`。
- 自测：`unpriv` 任务（槽位 16、优先级 2、`TaskStack` 需 **8 KiB 对齐**并被 8 KiB MPU 区域覆盖，因为它还含
  `regs` 入口缓冲；第一次 4 KiB 区域时实测 `MMFAR=0x2000c000` 立即 MemManage）；入口 `mrs control` 自证
  `nPRIV==1`，走 `report(0x51A7)` → `yield_now()` → `report(0x51A8)` → `exit(0xE417)`。断言
  `m7.unprivileged_task_syscalls`（**ARM 专属**）。实测 ARM debug/release/英文 **23/23**；
  RISC-V debug/release **22/22**（无 U 模式、该用例门控掉）。
- 变异：`apply_thread_privilege` 不置 nPRIV → 退出码 `0xE4FF` → 该断言失败、`22/23`、`run.sh` 退出码 **1**（已恢复）。
- 纯度：`--check` 抓到 kernel 文档注释里的 "PendSV" 字眼（已改为中性措辞）；复查 OK。
- 负向用例回归：`--neg unpriv`、`--neg mpu-guard`（ARM/RISC-V）、`--neg recursive` 全部通过；warning 0。
- **新登记 KI-027（OPEN，偶发）**：ARM debug 自测偶发 `sync.pi_prevents_inversion` 失败（约 1/15；发生在
  本轮改动前的 22 条基线上，也出现过一次 23 条时）；断言不打印进度值，根因未定位。疑似 `delay(2)` 时序窗口 /
  tick 合并；建议改为状态轮询并打印诊断。**不要把它当成"一直稳定通过"。**
- 仍 OPEN（KI-001）：按任务动态 MPU 区域、带指针校验的 syscall（write/lock/unlock）、`SYS_EXIT` 资源清理、
  违规访问终止任务（KI-024）、RISC-V U 模式。详见 `docs/logs/m7-protection-log.md` §10.5。

### 16.9 2026-12-18 第三轮续 5：修复 KI-027（偶发自测失败 `sync.pi_prevents_inversion`）

- **现场**：断言加"仅失败时打印"的 `[diag19]` 诊断后，30 次循环第 19 次复现：
  `[diag19] l=0 m=0 lo_eff=6 mid_eff=3 lo=READY mid=READY hi=BLOCKED owner=Some(8) hi_blocked=true`。
  继承正确（`lo_eff=6`）、`pi_mid` 未运行（`m=0`）；失败仅是固定 `sched::delay(2)` 窗口到期时
  `pi_lo` 还没轮到过一次（`l==0`）。
- **根因**：断言把时序窗口当确定量；2 tick 内 `pi_hi`(6) → `pi_lo`(继承 6) → 节拍合并/轮转等由仿真器时序决定，
  偶发 pi_lo 一次都拿不到 CPU。
- **修复**（`src/selftest.rs` T19）：状态驱动——循环 `delay(1)` 直到 `PI_L_PROGRESS > 0`（最多 10 拍），
  再额外 `delay(1)` 给 `pi_mid` 可抢占的机会；仍按 `l>0 && m==0` 判定；失败时打印 `[diag19]`。
- **验证**：修复后连续 **30/30** 次 ARM debug 自测 `23/23`、退出码 0；release `23/23`、英文 `23/23 passed`、
  RISC-V debug/release `22/22`；warning 0。
- **变异保真**：`block_current` 中关掉 `WaitKind::Mutex` 的继承重算 → `[diag19] l=0 m=23517 lo_eff=1 mid_eff=3 …`、
  `[失败] sync.pi_prevents_inversion`、`20/23`、退出码 1（已撤回）。
- **教训**：别用"睡固定 tick"建立观测窗口；轮询目标状态或改用阈值。
- 登记册：KI-027 从 🟥 OPEN 移到 §2 🟩 FIXED（含症状/现场/根因/修复/验证）。

### 16.10 2026-12-18 第三轮续 6：`SYS_WRITE(ptr,len)` 与内核指针校验

- `kernel::syscall`：新增 `SYS_WRITE=3`（`a0=ptr`,`a1=len`）；`dispatch(nr,a0,a1)` 现使用 `a1`。
  `sys_write` 拒绝优先：`len>16`、`ptr+len` 回绕、`[ptr,ptr+len)` 不在调用者任务栈
  `[stack_lower, stack_upper)` 内 → `-1`；通过后 `copy_nonoverlapping` 到 16 B 捕获缓冲，返回 `len`。
  `captured_write(&mut [u8;16]) -> Option<usize>`。
- ARM：`syscall(nr,a0,a1)` 增加 `inout("r1")`；`SVCall` 取帧 `[1]` 作为 `a1`；新增 `sys::write(ptr,len)`。
- 自测 `unpriv` 任务：正向写栈上 `b"KESTREL-USER"`（12 字节），负向 `SYS_WRITE(0x2000_0000,4)` 与
  `(ptr,0xFFFF_FFF0)` 必须返回 -1；失败码 0xE404/0xE405/0xE406。编排者断言内核捕获 12 字节逐字节一致。
- 实测：ARM debug `exit_code=Some(58391) report=Some(20904) capture_len=Some(12)`、`23/23`；release 23/23；
  英文 23/23 passed；RISC-V 22/22；`--neg unpriv`/`--neg mpu-guard` 通过；warning 0。
- 变异：去掉范围校验 → 内核从 `0x2000_0000` 读走 4 字节、退出码 `0xE405=58373`、`22/23`、`run.sh` 退出码 1（已恢复）。
- 仍 OPEN（KI-001）：无任务独立数据区、无 `lock/unlock/queue` 等用户态内核对象服务、捕获缓冲仅 16 B 非通用输出。

### 16.11 2026-12-18 第三轮续 7：`SYS_LOCK/SYS_UNLOCK` 与设计缺陷 KI-028

- `kernel::syscall`：新增 `SYS_LOCK=4`、`SYS_UNLOCK=5`；内核静态拥有 `USER_MUTEXES: [Mutex; 4]`；非法 id、
  未持有时解锁 → `-1`（不触发 `fail_fast`）；诊断 `user_mutex_owner(id)`；内核侧接口 `kernel_try_lock/kernel_unlock`。
- **KI-028（新发现，高，设计缺陷）**：第一版 `sys_lock` 直接在 `SVCall` 处理器里调 `Mutex::lock()` → 锁被占用时
  自测固件打印完"自测套件"后整机挂死（`run.sh` 30 s 超时，退出码 124）。根因：`lock()` 的重试循环依赖"阻塞后
  立刻被切走"（线程模式下 PendSV 立即抢占），而 Handler 模式下 PendSV 不能抢占 SVCall 处理器 → 无限重试。
  修复：新增 `Mutex::lock_once_or_block()`（同一临界区：空闲置 owner / 被占用则登记 + `set_wait_owner` +
  `block_current(Mutex)`，**只阻塞一次就返回**）；`sys_lock = try_lock() ? 0 : { lock_once_or_block(); 0 }`；
  `SVCall` 把 0 写回异常帧后返回，异常返回时 PendSV 尾链切换；被定向移交唤醒后 owner 已是该任务。
- 自测（ARM 专属断言内）：任务做 `SYS_LOCK(0)/UNLOCK(0)` 正向、非法 id、未持有解锁（均须 -1），再对
  "编排者先持锁的 2 号锁" `SYS_LOCK(2)` 真正阻塞；T23 观测到 `Blocked+Mutex`、尚未退出、owner==orch 后放行，
  任务上报 `0x51A9`、解锁、退出 `0xE417`。实测：
  `[diag] unpriv exit_code=Some(58391) report=Some(20905) capture_len=Some(12) blocked_obs=true owner_orch=true held=true released=true`
  → `23/23`。release 23/23、英文 23/23 passed、RISC-V 22/22、`--neg unpriv`/`--neg mpu-guard` 通过、warning 0。
- 变异：被占用时直接返回 -1 而不阻塞 → `exit_code=0xE40C=58380`、`blocked_obs=false`、`22/23`、退出码 1（已恢复）。
- 仍 OPEN（KI-001）：仅 4 把固定 id 互斥锁；无信号量/队列/超时锁的用户态服务；无退出自动释放内核对象；
  无按任务独立数据区/动态 MPU 区域；RISC-V 无 U 模式；违规访问仍停机（KI-024）。

### 16.12 2026-12-18 第三轮续 8：违规非特权任务被终止、调度器继续（KI-024 第一切片，ARM）

- `src/arch/armv7m/mpu.rs::MemoryManagement`：若 `sched::current_unprivileged()` → 记录 `task_fault_count` /
  `last_task_fault_addr`（`MMARVALID=0` 记 0），`sched::exit_current()`（置 `Dormant` + `clear_wait` + 请求重调度），
  handler `return`；异常返回时 PendSV 尾链执行并切到下一个就绪任务，故障任务永不再被调度。特权/内核代码的
  MemManage 仍打印 `FAIL-FAST` 并整机停机（保守）。
- 自测：新任务 `unpriv_bad`（槽位 17、优先级 2、`UNPRIV_BAD_STACK` 8 KiB 对齐，MPU 区域 3 = 8 KiB `AP=0b011`，
  `unprivileged=true`）故意读 `0x2000_0000`；断言 `m7.fault_terminates_unprivileged_task`：`terminated=true`、
  `faults==1`、`last_addr==0x2000_0000`、仍标记非特权，且整个自测继续跑到 **ARM 24/24**（debug/release/英文）。
  实测：`[diag] unpriv_bad terminated=true faults=1 last_addr=0x20000000`。RISC-V **22/22**（两个 ARM 专属用例门控）。
- 变异：分支条件改恒假（回整机停机）→ `FAIL-FAST: MemManage… MMFAR=0x20000000` 后超时，`run.sh` 退出码 **124**（已恢复）。
- 回归：`--check --selftest` 24/24、`--release` 24/24、英文 24/24 passed、RISC-V debug/release 22/22；
  `--neg unpriv`、`--neg mpu-guard`（ARM/RISC-V）通过；warning 0。`MAX_TASKS` 17 → 18。
- 仍 OPEN（KI-024）：被杀任务持有的内核对象不清理（如 `SYS_LOCK` 锁）；只接管 MemManage（BusFault/UsageFault/
  HardFault 仍停机）；RISC-V access fault 仍只停机。

### 16.13 2026-12-18 第三轮续 9：退出/被终止任务的内核对象清理

- `kernel::syscall::release_user_mutexes_for_current() -> u32`：遍历 `USER_MUTEXES`，`owner()==Some(current_index)`
  的锁由内核代调 `unlock()`（有等待者定向移交；不动内核内部锁），返回并累计 `total_released_count()`。
  调用点：`SYS_EXIT` 分支、`MemoryManagement` 的"终止违规非特权任务"分支（都在 `CURRENT` 仍指向该任务时）。
- 自测：`unpriv_bad` 先 `SYS_LOCK(3)` 再越权读内核 RAM；T24 断言 `total_released_count()==1` 且
  `user_mutex_owner(3).is_none()`。实测 `[diag] unpriv_bad terminated=true faults=1 last_addr=0x20000000 lock3_released=true`
  → ARM **24/24**（debug/release/英文）；RISC-V 22/22；`--neg unpriv`/`--neg mpu-guard` 通过；warning 0。
- 变异：去掉两处释放调用 → `lock3_released=false`、`[失败] m7.fault_terminates_unprivileged_task`、`23/24`、退出码 1（已恢复）。
- 仍未做（KI-024）：特权/内核故障仍停机；只接管 MemManage；"释放时唤醒被阻塞等待者"的定向移交尚无专门用例；
  RISC-V access fault 仍只停机。

### 16.14 2026-12-18 第三轮续 10：内核代任务释放锁时的"定向移交 + 唤醒"确定性用例

- `USER_MUTEX_COUNT` 4 → 8（用例需要 0..4 号锁彼此独立）。
- 场景（全部确定性，不靠调度巧合）：
  1. 编排者在 `orch_entry` 开头用内核侧接口持有 **2 号**（先前的阻塞用例）与 **4 号**（新闸门）锁；
  2. `unpriv_bad` 先 `SYS_LOCK(3)`、`SYS_LOCK(1)` 成为两把锁的持有者，再 `SYS_LOCK(4)` 阻塞在闸门上；
  3. `unpriv` 走完前置步骤后 `SYS_LOCK(2)` 阻塞（T23 先放 2 号）→ 上报 `0x51A9` → 解锁 2 → 接着
     `SYS_LOCK(1)` 阻塞（1 号由 `unpriv_bad` 持有 = **确有等待者**）；
  4. T23 轮询到"`unpriv` 阻塞在 1 号锁 && `owner(1)==unpriv_bad` && 已上报 `0x51A9`"后，解锁 **4 号**闸门；
  5. `unpriv_bad` 继续执行 → 越权读内核 RAM → MemManage → 内核终止它并 `release_user_mutexes_for_current()`
     代其释放 **3、1、4** 三把锁；1 号有等待者 → `Mutex::unlock` 定向移交 + `sched::wake` →
     `unpriv` 醒来，`SYS_LOCK(1)` 返回 0 → 上报 `0x51AA` → `SYS_UNLOCK(1)` → 退出 `0xE417`。
- 断言（`m7.unprivileged_task_syscalls` + `m7.fault_terminates_unprivileged_task` 加强）：
  `waiter_on_lock1`、`gate_released`、`lock1_handed_off`、`report == 0x51AA`、`total_released_count() == 3`、
  3/4 号 owner 归 None、1 号最终空闲。
- 实测 ARM debug：
  `[diag] unpriv exit_code=Some(58391) report=Some(20906) capture_len=Some(12) blocked_obs=true owner_orch=true held=true released=true waiter1=true gate4=true lock1_free=true`
  → 两条断言均通过，`24/24`。release 24/24、英文 24/24 passed、RISC-V 22/22、负向用例通过、warning 0。
- **变异**：在 `Mutex::unlock` 的定向移交里去掉 `sched::wake(index)` → `unpriv` 永远拿不到 1 号锁 →
  `20/24 通过`（含 `m7.fault_terminates_unprivileged_task` 失败）、退出码 1（已恢复）。
  这正是"代任务释放 + 移交 + 唤醒"这条链路此前缺的那块验证。

### 16.15 2026-12-18 第三轮续 11：用户态信号量 `SYS_SEM_TAKE / SYS_SEM_GIVE`

- 内核：`USER_SEMS: [Semaphore; 4]`（初值 0）；`SYS_SEM_GIVE=7`（计数 +1 饱和 + 唤醒最高有效优先级等待者，
  非法 id → -1）、`SYS_SEM_TAKE=6`。`SYS_SEM_TAKE` 用新增的 `Semaphore::take_once_or_block()`
  （与 KI-028 同源的问题：Handler 模式不能用"阻塞后循环重试"）：有计数就减一返回 0；否则登记等待位 +
  `block_current(Notification)` 只阻塞一次并返回 `SYS_RETRY(-2)`，**用户态包装 `sys::sem_take` 在循环里重新发起
  系统调用** —— 这是标准信号量语义（唤醒≠拿到，计数可能被更高优先级任务抢先取走）。
  另有内核侧 `kernel_sem_give(id)` 与诊断 `user_sem_count(id)`。
- 自测（并入 ARM 24 条中的 `m7.unprivileged_task_syscalls`）：`sem_give(0)`/`sem_take(0)` 自给自取；
  `sem_take(9)`/`sem_give(9)` 必须 -1；然后在 **1 号信号量**（计数 0）上阻塞 —— T23 观测到
  `Blocked+Notification` 后 `kernel_sem_give(1)`，任务被唤醒、拿到计数、上报 `0x51AC`、退出 `0xE417`。
  断言 `waiter_on_sem && sem_given && user_sem_count(1)==0 && user_sem_count(0)==0`。
- 实测 ARM debug：
  `[diag] unpriv exit_code=Some(58391) report=Some(20908) capture_len=Some(12) blocked_obs=true owner_orch=true held=true released=true waiter1=true gate4=true lock1_free=true waiter_sem=true sem_given=true sem_drained=true`
  → 两条 ARM 专属断言通过，`24/24`。release 24/24、英文 24/24 passed、RISC-V 22/22、负向用例通过、warning 0。
- 变异：把 `SYS_SEM_TAKE` 改成"只 `try_take`、失败返回 -1"（不阻塞）→ `[失败] m7.unprivileged_task_syscalls`、
  `23/24`、退出码 1（已恢复）。
- 仍有：无 IPC 队列的用户态服务；无超时锁/超时信号量；无按任务独立数据区。

### 16.16 2026-12-18 第三轮续 12（收尾核验）：KI-029 修复 —— 轮转公平性判据与链式用例窗口

- 收尾矩阵中 ARM release 偶发一次 `23/24`（当时未留日志）；随后 26 次 release 全过。稳定性循环复现并抓到现场：
  `[失败] sched.round_robin_fairness`，`轮转观测 A=160758 B=870864，窗口内切换 9 次` 与
  `A=179515 B=1240563，窗口内切换 9 次`（比值 5.4 / 6.9）；通过时也常见 ≈6.0；`sched.time_slice_preempts` 一直通过。
- 根因：判据 `hi / lo <= 4` 用两个**不同函数**编译出的原始迭代次数比当作公平性度量；release 下两者每拍迭代数
  天然不同，比值由代码生成决定，阈值 4 恰好卡在常见值附近。
- 修复：T3 改为 `lo > 0 && hi <= lo.saturating_mul(16)`（两者都有非零进度、比值仅挡极端；轮转证据改为依赖
  `time_slice_preempts` 与两者都推进）。同时消除同类隐患：链式继承 T21 的固定 `delay(2)` 观测窗口改为状态驱动
  （最多 10 拍等 `CHAIN_C_PROGRESS>0`，再多 1 拍观察干扰者）。
- 验证：修复后 ARM release **20/20**、ARM debug **10/10** 连续 `24/24`、退出码 0（修复前 20 次 release 中 2 次失败）。
- 登记册 KI-029 记 🟩 FIXED（含现场、根因、修复、验证与"最初那次未捕获"的诚实说明）。

### 16.17 2026-12-18 第三轮续 12：用户态 IPC 队列 `SYS_Q_SEND / SYS_Q_RECV`

- 内核：`USER_QUEUES: [Queue<4,1>; 2]`；`Queue::send_once_or_block` / `receive_once_or_block`（同一临界区里
  "try_send/try_receive；失败则登记等待位 + `block_current(Send/Receive)` 一次"，成功后返回是否阻塞过）。
  服务号：`SYS_Q_SEND=8`（`a0=id, a1=value`，`value ≤ 0x7FFF_FFFF`，成功 0 / 满则 `SYS_RETRY(-2)` / 非法 id 或关闭 -1）、
  `SYS_Q_RECV=9`（成功 = 消息值（非负）/ 空则 `SYS_RETRY` / 非法 id -1）。ARM 包装 `sys::q_send/q_recv` 在
  `SYS_RETRY` 时循环重发（与信号量一致的标准语义：唤醒≠拿到）。内核侧 `kernel_q_try_send(id,value)`、诊断 `user_q_len(id)`。
- 自测（并入 ARM 专属 `m7.unprivileged_task_syscalls`，仍 24 条）：`q_send(0,0x1234)` → `q_recv(0)==0x1234`；
  `q_send(9,1)`、`q_recv(9)` 必须 -1；`q_recv(1)` 在空队列阻塞（T23 观测 `Blocked+Receive`）→
  `kernel_q_try_send(1,0xBEEF)` → 唤醒并收到 `0xBEEF` → 上报 `0x51AD` → 退出 `0xE417`。
  实测 `[diag] unpriv exit_code=Some(58391) report=Some(20909) … waiter_q=true q_sent=true q_drained=true` → `24/24`。
- 回归：ARM `--check --selftest` / `--release` / `--lang en` 24/24；RISC-V debug/release 22/22；`--neg unpriv`、
  `--neg mpu-guard` 通过；warning 0。
- 变异：`SYS_Q_RECV` 改成只 `try_receive`（空返回 -1、不阻塞）→ `[失败] m7.unprivileged_task_syscalls`、`23/24`、退出码 1（已恢复）。
- 仍有：无超时锁/超时信号量/超时收发；无队列关闭的用户态服务；无按任务独立数据区与动态 MPU 区域；RISC-V 无 U 模式。

---

## 17. 第四轮：FreeRTOS 风格应用任务编写 API（`./run.sh --app`）

> 用户需求："想要做到和 frtos 一样的代码编写"。对应交付：`src/tasks.rs`、**`user/` 用户代码目录**、
> `docs/app-writing-guide.md`、`run.sh --app`。边界登记为 `docs/known-issues.md` KI-030（OPEN）。
>
> **2026-12-19 更新**：按用户要求把应用代码挪到仓库根目录的 `user/`（与内核 `src/` 分开）：
> `user/mod.rs`（入口 `main()`）+ `user/example.rs`（三任务示例）+ `user/README.md`；`src/lib.rs` 以
> `#[path = "../user/mod.rs"] pub mod application;`（仅 `app` feature）挂载；原 `src/application.rs` 已删除。
> `./run.sh --app --timeout 3`（ARM）与 `--arch riscv --app --timeout 3` 实测正常、退出码 0。

### 17.1 新增

- `src/tasks.rs`（`kestrel::tasks`）：
  - `task_create(entry: extern "C" fn(*mut u8) -> !, name, stack_words, param, priority) -> bool`
    —— 参数顺序对齐 `xTaskCreate`（少 `handle`）；自动分配槽位与静态栈池中的栈；`stack_words` 仅校验
    （`1..=1024`，超限/0 返回 `false`），每块栈固定 4 KiB；池大小 `APP_TASK_POOL = 6`。
  - `delay_ticks` / `delay_ms` / `ms_to_ticks` / `task_yield` / `ticks` / `tick_hz` / `task_count` /
    `current_state_tag` / `current_is_running`；`start_scheduler()` 启动前自动注册 idle（优先级 0）。
  - 机制：TCB 增 `app_entry/app_param`；`task_create` 以统一的 `app_trampoline` 作为入口，启动时从 TCB 读
    真实入口与参数并调用之 —— **无需改任何架构端口的 `TaskStack::prepare`**，所以 ARM 与 RISC-V 同一份代码。
- `user/`：用户应用代码目录（`app` feature 时由 `src/lib.rs` 的 `#[path = "../user/mod.rs"]` 挂载）。
  `user/mod.rs` 是入口 `main()`；`user/example.rs` 是示例三任务 `producer`(3)/`consumer`(2)/`heartbeat`(1)（`static Queue<4,2>`）；
  新增文件在 `user/mod.rs` 写 `mod xxx;` 即可。写应用只改 `user/`，不需要改 `src/`。
- `run.sh --app`：构建带 `app` feature 并运行（可与 `--arch riscv`、`--timeout`、`--release`、`--lang` 组合）。
- `sched::MAX_TASKS` 18 → 19；新增自测断言 `api.task_create_with_param`（两 ISA 都跑：创建成功、`param=0x5A`
  送达入口、`stack_words=1025` 被拒绝）。
- `docs/app-writing-guide.md`：三步写完应用、API 对照表、示例输出、硬边界、常见错误。

### 17.2 实测（2026-12-18 第四轮）

| 配置 | 结果 |
| --- | --- |
| `./run.sh --app --timeout 3`（ARM） | `任务创建结果: producer=true consumer=true heartbeat=true …`；`tasks=4`（含自动 idle）；consumer/heartbeat 周期输出正常；退出码 0 |
| `./run.sh --arch riscv --app --timeout 3` | 同一份应用代码运行：`架构：RISC-V RV32IMAC / QEMU virt (M-mode)`、consumer/heartbeat 输出正常、`tasks=4` |
| ARM `--check --selftest` / `--release` / `--lang en` | **25/25** / **25/25** / all checks passed |
| RISC-V `--selftest` / `--release` / `--lang en` | **23/23** / **23/23** / all checks passed |
| `--neg unpriv`、`--neg mpu-guard`（ARM/RISC-V）、`--neg recursive` | 全部通过 |
| warning | ARM（selftest/app）0、RISC-V（selftest/app）0 |

### 17.3 硬边界（KI-030，OPEN）

（历史记录，2026-12-19 前）无堆（当时静态栈池 6×4 KiB、栈大小不可变）；当时无任务删除/复用；无 ELF 加载器/动态加载（改应用需重编译）；若看当前状态见文首快照（K4 三尺寸类栈池、K5 自删除+槽位/栈块复用）。
无 FreeRTOS 软件定时器/事件组/任务通知/队列集；无 C 头文件级 ABI 兼容（Rust 门面）；应用任务默认特权级，
非特权应用任务尚无通用创建 API；仅 QEMU 验证。


## 18. 2026-12-19 后续路线：无人机飞控方向（roadmap，待慢慢实现）

> 完整清单、验收标准、进度日志见 **`docs/development-roadmap.md`**（本文只摘要）。
> 状态：**路线图，不是已实现能力**；未完成项不得在对外口径里写成"已支持"。

### 18.1 当前基线（2026-12-18/19 已完成，详见各日志）

- 真实芯片平台两个：**STM32F407**（Cortex-M4F，HSI 16 MHz，512K Flash/128K SRAM/64K CCM；release 自测 25/25，
  演示与应用固件实机跑通）与 **STM32H743**（Cortex-M7，HSI 64 MHz；演示/应用固件实机跑通；release 自测 22/25、
  debug 自测停滞 → KI-031）。文档：`docs/stm32f407-port-log.md`、`docs/stm32h743-port-log.md`。
- 分层约定（用户要求）：平台层只存硬件事实与抽象（时钟、`resolve` 引脚→寄存器映射、`platform::gpio` 驱动、
  `ConsoleBackend` 选择）；RTT 协议实现独立在 `src/rtt.rs`；LED/引脚声明与任务逻辑在 `user/`（用户代码）。
  应用写法见 `docs/writing-a-task.md`。
- 实时性第一批实测（F407 release，DWT CYCCNT，`src/realtime.rs` + `./run.sh --realtime`）：
  节拍唤醒抖动 **12 周期 = 750 ns**、1000 拍 **+1~+2 ppm**；单次切换估计 **≈45 µs**（最坏 ≈59.6 µs）；
  IPC 唤醒+抢占 avg **110.6 µs**（max 139.7 µs）；debug 构建慢一个数量级（1.137 ms/拍）。
  文档：`docs/realtime-measurements-f407.md`、`docs/realtime.md` §2.1/§3。
- 尚未测：外部中断延迟、最长关中断/临界区、WCET、拥挤负载最坏唤醒值、H743 的实时性数据、HSI 绝对时钟误差。

### 18.2 飞控方向的阻断项（不做就飞不了）

| 项 | 现状 | 阶段 |
| --- | --- | --- |
| FPU 上下文（KI-007） | 目标 `thumbv7em-none-eabi`、`CPACR` 未置位 → 任务用浮点直接 UsageFault | **M8** |
| 主频/时钟 | 复位默认 HSI（F407 16 MHz）；未切 PLL、未配 Flash 等待周期 | **M9** |
| 外设驱动 | 只有 GPIO + RTT；无 SPI/I2C/UART/TIM/DMA/IWDG | **M10、M11** |
| 实时性证据 | 仅第一批；中断延迟/最长关中断/WCET/拥挤负载缺失 | **M12** |
| 安全可靠性 | 无看门狗、无 failsafe、无参数存储、按任务 MPU 区域缺（KI-001）、锁无超时（KI-002） | **M13** |
| 飞控应用 | 无（姿态解算/PID/混控/输出） | **M14** |

### 18.3 建议推进顺序（每阶段验收标准见 roadmap 文档）

```text
M8 FPU 上下文 ─┐
M9 168 MHz PLL ─┼─→ M10 SPI+DMA IMU ─→ M11 PWM/DShot + RC ─→ M14 飞控应用（user/ 用户代码）
M12 实时性证据 ─┘         │                     │
M13 安全（看门狗/failsafe/参数/隔离）───────────┴─→ 真机台架/系绳测试（最后，不建议直接试飞）
```

每阶段结束必须：ARM/RISC-V QEMU 自测回归、F407 release 实机自测 25/25、`realtime` 探针复跑并记录数字、
更新 `docs/known-issues.md` §3 与 `docs/development-roadmap.md` §8 进度日志。

### 18.4 口径与边界

- 定位 **实验 / 学习 / 研究级**；不是适航/量产级飞控，不要上无系绳真机。
- 不做：EDF/截止期调度、多核 SMP、动态内存/加载、POSIX、适航认证；暂缓：优先级天花板、死锁检测、高分辨率亚 tick 定时器。
- 在 M8–M13 完成前，只能说"节拍确定性好、开销已量化、release 可用"，**不能说"可用于飞控/硬实时已证明"**。

---

## M2 HAL & Platform 增强（2026-12-22，已收尾并冻结基线）

- **分支/提交**：`refactor/architecture-m1`；`2a31b6c`（M2 全部实现）+ `d6e98bb`（H743 `install_in_isr` 补修；自测 SPI/DMA 诊断去占位）。基线 `08f2241`（M1.2）。未改 `main`、未 force push、未合并。
- **交付物落点**：见 `docs/architecture/m2-08-verification-system.md` §7。审计 `m2-01-hal-api-audit.md`；设计定稿 `m2-hal-platform-design.md`；平台组织 `m2-07-platform-organization.md`；验证体系/外设清单 `m2-08-verification-system.md`。
- **已验证（L2：实机内部自收/握手/管理级）**：IRQ 分发器/注册表 + `IrqLine` 生命周期 + EXTI 软件触发（SWIER）；TIM2 1 µs 单次/周期/更新中断；USART1 中断 RX/TX + 环形缓冲（`CR3.HDSEL` 内部半双工自收）；SPI 配置/帧握手（位序、8/16 位 DFF、非法配置拒绝）；I2C repeated START 事务内核的 NACK 路径、`recover()` 寄存器恢复、`close()`/重开；DMA 流管理（首次使用才占、abort、拒绝、清理）+ MEM2MEM；任务终止回收（GPIO/DMA 流/IRQ 三项，`task_terminate` 后释放并可重占）；`close()` 硬件 deinit、`Drop` 保守；共享总线互斥（两任务各 8 次事务，竞争计数 3..7）。
- **NOT VERIFIED（等外部硬件；文档与后续阶段不得越级宣称）**：SPI 数据面（实测 `BIDIMODE/BIDIOE` 内部不回送、`CR2.DS` 写后读回 0、MISO 悬空）；USART1/SPI1 外设方向 DMA 数据面（USART1 TX 流 `TCIF` 不置 → `Err(Timeout)`、RX 观测跨次不稳定；SPI1 `transfer_dma` → `Err(Bus)` TX `TEIF`）；I2C 数据相位（ACK 之后、repeated START 成功后的 1/2/N 字节读序列）；EXTI 真实引脚边沿；CS/SCK 时序。**不得把"DMA 流管理通过"宣传为"DMA 可用"。**
- **未实现**：async/Future、UART TX/RX 拆分、SPI 中断驱动、循环/双缓冲/FIFO/突发/DMA 中断异步传输、9 脉冲 I2C 总线恢复、PWM/输入捕获/输出比较、STM32H7 family 子模块与 Board/HAL、SMP。
- **回收边界**：仅调度器启动后任务上下文创建的独占 HAL 句柄；固定 32 槽；bootstrap 句柄不登记、共享总线 `SharedSpiBus`/`SharedI2c` 构造时 `disarm`、平台直调不受保护；"尽力归还登记"，不保证共享总线/半途事务一致；持有 `BusLock` 的任务不得被终止；被终止任务不跑 `Drop`。
- **已知问题**：KI-037——取证脚本在既有 `m7.iwdg_reset_and_cause` 的 IWDG 硬件复位瞬间偶发 `probe-rs attach` 丢失会话（`Firmware exited unexpectedly: Exception`），同命令重跑通过，属瞬态基础设施失败；原始失败日志 `docs/evidence/f405-release-selftest-57-m2-2026-12-22-transient-attach-exception.log` 与 `results.jsonl` 失败记录保留并与成功重跑关联。H743 上 `in_isr` 钩子曾遗漏（已修，仅编译级证据）。
- **证据**：`docs/evidence/f405-release-selftest-57-m2-2026-12-22.log`（F405 57/57 @ `2a31b6c`）、`docs/evidence/f407-release-selftest-m2-h743fix-2026-12-22.log`（F407 55/55 @ `d6e98bb`）、`docs/evidence/f407-app-m2-h743fix-2026-12-22.log`（F407 `--app` ran）、`docs/evidence/f405-release-selftest-57-m2-2026-12-22-transient-attach-exception.log`；QEMU ARM 41/41 @ `d6e98bb`、RISC-V 32/32 @ `d6e98bb`（未入 results.jsonl，`KESTREL_NO_RECORD=1` 复跑）。数字权威入口：`STATUS.md`。
- **下一阶段建议**：M2 基线冻结。优先事项由项目负责人决定：①等外部器件后补 L3 验证（SPI Flash/IMU/I2C 从器件/外部串口，接线后用 `--spi-loopback` 类模式或真实器件驱动）；②H743 实机复测 M2 能力（尤其 `install_in_isr`）；③新章节 H7 family 拆分与 H7 HAL；④驱动层/business 飞控功能。不要在没有外部硬件的情况下继续钻 SPI 内部环回或 F405/F407 DMA TCIF/TEIF 的牛角尖。

---

## M3-4-D：DPS310 首个真实传感器驱动 + 工程教学文档（2026-12-23）

- **分支/提交**：`refactor/architecture-m1`，被测源码 **`eaef34a`**；分阶段提交 `45407b4`（A 审计）、`f05b899`（B 驱动核心 + mock）、`9b3c5a4`（C Board + 应用）、`ccf92d2`（D 实机断言）、`7cc6f5b`（D 0x32 只读诊断）、`8fe0500`（D `reset()` + 停摆诊断）、`eaef34a`（D MEAS_CFG 写间隔 + 回读校验）。未改 `main`、未 force push、未合并、**未推送远端**。
- **硬件事实（用户确认，不得重新猜测或扫描地址）**：MCU STM32F405RGT6；DPS310XTSA1；I2C1；**SCL=PB8 / SDA=PB7**；SDO 10 kΩ 下拉 → **0x76**；无 IRQ。
- **交付物**：驱动 `drivers/official/dps310/{mod,regs,calib,calc,config,error}.rs`（身份字段比较、18 字节校准块解码、温度 m°C / 压力 Pa 整数精确有理数补偿、配置校验、9 类错误、`identify/init/read_raw/poll_raw/sample/poll_sample/recover/reconfigure/reset/apply_temperature_correction`）；HAL `hal::i2c::I2cTarget`；`MockI2c` 128 字节寄存器文件 + `fail_next`；Board `DEVICES`=baro0/dps310/I2C1/0x76、I2C1_SCL PB6→PB8、`HalI2cBus`/`HalDelay`/`HAL_DELAY`；应用 `applications/examples/baro_logger.rs`（查表取地址 → 取资源 → `SharedSlot<SharedI2c<_>>` → 显式 `init()` → 200 ms 采样 → 错误恢复）；实机断言 `m34d.dps310_hw`；教学文档 `docs/tutorials/dps310-driver-development.md`（10 章）；审计 `docs/architecture/m3-4-d-dps310-audit.md`；设计 `m3-4-driver-design.md` §16；`docs/hardware-validation.md` §3.10；`STATUS.md` §12 第五十三轮。
- **实机真实故障与修复（必须保留记录）**：轮 2 偶发 `m34d_dps310_hw sample failed: timed out while reading temperature`，现场读回 `meas_cfg=0xC0`（控制位 0）、`id=0x10` → `MEAS_CFG` 模式写入偶发未生效；修复为控制清零与模式写入间隔 1 ms + 回读校验 + `Error::ModeRejected` + `Dps310::reset()`；mock 增 `m34d.reset`/`m34d.mode_rejected`；实机日志增 `stalls`/`stall_meas`。修复后 3× 89/89 且 `stalls=0`。**取证失误如实登记**：轮 2 原始日志被同名轮 3 覆盖，已写 `docs/evidence/f405-selftest-d-round2-anomaly-2026-12-23.md` 并在 `results.jsonl` 把该 FAIL 行 `log` 指向说明文件。
- **验证（@ `eaef34a`）**：F405 实机 release **89/89 ×3 连续**（`docs/evidence/f405-selftest-d3-round1.log`、`f405-selftest-d3-round2.log`、`f405-selftest-d3-round3.log`；真实器件 `0x0D=0x10`、`c0=199 c1=-255 c00=78232`、温度 ~7.7–10.3 °C、气压 ~102 300 Pa）；`--app` 39 笔真实样本（`docs/evidence/f405-app-dps310-2026-12-23.log`）；IWDG 负向 **PASS**（`docs/evidence/f405-iwdg-neg-d-2026-12-23.log`）；QEMU ARM **66/66**（`docs/evidence/qemu-arm-selftest-m3-4-d-2026-12-23.log`）、QEMU RISC-V **35/35**（`docs/evidence/qemu-riscv-selftest-m3-4-d-2026-12-23.log`）；`./run.sh --check` 全绿；`./scripts/status.sh --check` 通过。数字权威入口：`STATUS.md`。
- **边界（如实，不得外推）**：实机未做错误注入（NoAck/Timeout 由 mock 断言覆盖）；`apply_temperature_correction()` 本机未触发（只读 `0x32=0x02`，bit1=1 即无需温度修正，未写 0x0E/0x0F/0x62 未公开寄存器）；无 DRDY/中断、无 FIFO、无 SPI、无其他传感器；未新增通用传感器框架、无 trait object、无动态分配、无内核改动、无 Platform/STM32 寄存器改动、纯度门禁未放宽。
- **下一步建议**：由项目负责人决定——①接第二颗传感器/SPI 器件时复用 `I2cTarget` 与 `DeviceSlot` 模式并补齐 IRQ/DRDY 路径；②实机错误注入（拔线/错地址）以补 L2 错误路径证据；③按 M3-4 后续任务书推进，不自行扩项。

---

## 应用示例清理：删除 `my_led`（2026-12-24，被测源码 `0a5b827`）

- **分支/提交**：`refactor/architecture-m1`，`0a5b827`（已推送至 `origin/refactor/architecture-m1`）。
- **改动（用户指示"删除 my_led"，确认范围为彻底删除）**：删除 `applications/examples/my_led.rs`；`applications/mod.rs` 移除 `mod my_led` 与被注释掉的 `my_led::start(...)`，`board.split()` 后 F405 只消费 `i2c1` 给 `baro_logger`，非 F405 拆分后不使用任何资源（不初始化外设）；QEMU/RISC-V 的 `--app` 固体现无默认任务（横幅后 idle）。同步更新 README、`docs/architecture/application-development.md`、`architecture-spec.md`、`docs/architecture.md`、`docs/app-writing-guide.md`、`docs/writing-a-task.md`、`docs/tutorials/dps310-driver-development.md` 两处调用链图、`boards/kestrel_f405/{mod,pins}.rs`、`boards/qemu_mock/mod.rs`、`src/hal/reclaim.rs` 注释。历史记录不改（LED/按键引脚 PB12/PB13/PD8 的事实来源仍见 Board 注释与 git 历史 `09c8ab6`）。
- **验证（@ `0a5b827`）**：QEMU ARM `./run.sh --check --selftest` → 五项纯度检查 OK + `66/66`（`docs/evidence/qemu-arm-selftest-my-led-removed-2026-12-24.log`）；QEMU RISC-V `./run.sh --arch riscv --selftest` → `35/35`（`docs/evidence/qemu-riscv-selftest-my-led-removed-2026-12-24.log`）；QEMU ARM/RISC-V `--app` 构建通过、启动到横幅后 idle（`docs/evidence/qemu-arm-app-my-led-removed-2026-12-24.log`、`docs/evidence/qemu-riscv-app-my-led-removed-2026-12-24.log`）；F405 应用固件 `cargo check --no-default-features --features platform-stm32f405,hal,board-kestrel-f405,app` 通过。
- **未验证（如实）**：**F405 实机本轮未复测**（`probe-rs list` → `No debug probes were found`）→ NOT VERIFIED；F405 实机最新证据仍为 `eaef34a` 的 `89/89` ×3 + `--app` 39 笔样本。`./run.sh --app --timeout N` 对无任务可打印的 app 在本机会在横幅后挂住（Windows 上 `kill -INT` 未终止 QEMU）→ 用 `timeout 25 ./run.sh ...` 收尾；既有工具问题，仅记录未修。
- **证据整理（如实）**：`docs/evidence/results.jsonl` 删除 1 条此前试跑产生、未保存日志的 `f405 app ran @ 2c5680a` 记录（无日志不予保留）与 1 条 `log="-"` 的自动记录，新增 4 条绑定 `0a5b827` 的记录（日志均已入库）。数字权威入口：`STATUS.md`。

---

## 回归测试口径（2026-12-24 新发布规定，用户）

- **不修改内核的改动不再做 QEMU RISC-V 回归测试**（`./run.sh --arch riscv --selftest` 不再作为默认收尾项）。
- 仍需跑的条件：diff 触达 `src/kernel/`、`src/arch/`、`src/tasks.rs`、`src/runtime.rs` 或 RISC-V 端口代码（`src/platform/` 的 RISC-V 平台、RISC-V 相关构建/端口代码）。
- 其它改动（HAL / Board / Driver / Application / 文档 / 脚本）按改动范围跑 QEMU ARM 自测与/或实机自测；这些规则不变（`docs/testing.md` §2、`STATUS.md` 特别规定第 9 条）。
- 历史 RISC-V 记录（`STATUS.md` §4、`docs/evidence/qemu-riscv-*`）保留为历史，不删除、不改写。

---

## ARCH-PORT-001 Phase 1：MCU 移植复杂度审查（2026-12-25，审查基线 `23e688e`；仅文档，未改代码）

- **条件**：无开发板（`probe-rs list` → `No debug probes were found`）；本阶段全部是离线源码审查 + 编译/静态检查；无任何实机结论。
- **交付物（10 份）**：`docs/architecture/port-001-audit-report.md`（主报告）、`port-001-platform-diff-f4-h743.md`、`port-001-boundary-audit.md`、`port-001-mcu-porting-template.md`、`port-001-board-config-design.md`、`port-001-hal-config-api-design.md`、`port-001-driver-reuse-audit.md`、`port-001-issue-priority.md`、`port-001-offline-verification.md`、`port-001-hw-verification-checklist.md`；日志 `docs/evidence/port-001-offline-verification-2026-12-25.log`、脚本 `docs/evidence/port001_offline.sh`。
- **核心发现**：P-01（`BoardConfig.hse_hz/tick_hz/console_rtt/has_i2c_devices` 无消费者，时钟由 `platform::stm32f4::clock::HSE_HZ` 等常量决定 → 换晶振要改 Platform）；P-02（platform feature 判定散落 13 文件：f405 71、f407 57、h743 24 处）；P-03/P-04（H743 仅 157 行桩平台、无 HAL 适配器 → 异族 MCU ≈6.5k 行：platform 3.5k + HAL 适配器 2.4k + Board 0.6k）；P-07/P-08（`SpiConfig`/`DmaConfig` 是 F4 类型别名且仅 f405/f407 存在；SPI 配置用 `div_log2`）；P-10（Board 直接引用 `platform::stm32f4::*::Instance` 与 `hal::stm32f4::*`）；P-15（应用入口按 board feature 分支）；P-17（`selftest.rs` 7 585 行，平台断言与通用断言混写）；P-21（`hw.sh` 无 `--log` 仍写 `results.jsonl`）。
- **正面结论**：DPS310 驱动只依赖 `hal::{DelayNs, I2cOperation, I2cTarget}` + `drivers::device`（纯度检查 + 跨 ISA 编译通过）→ 新 MCU 提供 `embedded_hal::i2c::I2c<Error=HalError>` 句柄即可零改动复用；`kernel`/`arch`/HAL 公共层/mock/selftest 通用部分全部可复用。
- **离线验证**：9 个合法 feature 组合 `cargo +stable check` 全通过；4 个非法组合被 `compile_error!` 拒绝；`./run.sh --check --selftest`（QEMU ARM，非实机）纯度 4 项 OK + 66/66；RISC-V 仅编译（按新规定不跑回归）。
- **证据完整性注意**：工作区有 9 条**本地未提交、无日志**的 `results.jsonl` 记录（`hw.sh` 于 2026-12-25 生成：h743 ×8 66/66 + f407 ×1 FAIL），使 `status.sh --check` 第 4 项报错；本任务未改动它们，已在报告 §1.4 与 P-21 登记，需负责人补日志或删除。
- **状态**：**Phase 1 暂停，等待负责人评审**；S1–S5（S1 时钟声明贯通/死字段/控制台统一/记录缺口；S2 cfg 收敛；S3 HAL 配置统一；S4 Board 去绑定+入口通用化；S5 H743 落地）只是建议，**未实施**。无板，未执行任何 `hw.sh`。

---

## ARCH-PORT-001 S1：Board 配置事实源贯通（2026-12-25，被测源码 `416e79f`；无探针，实机 NOT VERIFIED）

- **范围**：P-01（时钟贯通）、P-12（死字段）、P-18（控制台单一来源）、P-13（等待语义文档）、P-21（证据落盘）。未改 Kernel、未改 HAL 语义、未做 S2–S5、未动 `main`。
- **核心**：`platform::config::ClockSpec { hse_hz, sysclk_hz, tick_hz }` + `const fn validate()` + `ClockSpecError`；F4 `clock::{ClockPlan, plan_for, spec_supported}`、`init(spec)`/`init_with_timeout(spec, timeout)`、新错误 `UnsupportedSpec`(code 4) → 直接回退 HSI（不在寄存器上试错）；H743 与两个 QEMU 平台各加 `DEFAULT_CLOCK`+`init_with`（QEMU 只消费 `tick_hz`，`sysclk_hz=0` = 平台固定频率）。
- **单一事实源**：有 Board 的构建**只用 `board::CLOCK`**；`runtime::boot` 在 `Board::claim()` **之前**取该常量传给 `platform::current::init_with`（初始化顺序不变）；无 Board 构建用平台 `DEFAULT_CLOCK`（= 改造前 `HSE_HZ`/`SYSCLK_PLL_HZ`/`TARGET_TICK_HZ` → F405/F407 兼容）；`platform::*::init()` 全部保留为薄封装（零调用点迁移）。
- **门禁**：Board `config.rs` 两条 `const` 断言（`validate`/`spec_supported`）→ 非法时钟**编译失败**（实测 `tick_hz=0`、`hse_hz=25 MHz` 均 E0080，改动已还原）；`src/console.rs` 三分支加 `assert!(matches!(platform::CONSOLE, …))`；`scripts/status.sh` 拒绝 `log="(临时日志，未保存)"` 记录；`scripts/hw.sh` 无 `--log` 时自动落盘 `docs/evidence/<chip>-<profile>-<mode>-<ts>.log` 并记录真实路径。
- **验证**（无探针）：10 个特性组合 `cargo check` 全 `rc=0`（F405 selftest/app/iwdg-neg、F407 selftest、H743 selftest/realtime、QEMU ARM selftest、RISC-V selftest/app + 4 个无 Board 组合）；QEMU ARM **67/67**、QEMU RISC-V **36/36**（各 +`m1.clock_spec_validation`；RISC-V 因触达 `src/runtime.rs` 按规则 9 回归）；纯度 4× OK。日志：`docs/evidence/qemu-arm-selftest-port001-s1-2026-12-25.log`、`docs/evidence/qemu-riscv-selftest-port001-s1-2026-12-25.log`。
- **未验证（如实）**：F405 预期 **90/90**、F407 预期 **56/56**、H743 仅编译——均 **NOT VERIFIED**（`probe-rs list` 无探针）；`docs/evidence/results.jsonl` 中 9 条**本地未提交、无日志**记录保留原样（未提交），`status.sh --check` 会按 P-21 新规则如实报出。
- **文档**：报告 `docs/architecture/port-001-s1-report.md`（改动清单/风险/回滚/待实机清单）；等待语义 `docs/architecture/hal-wait-semantics.md`；`STATUS.md` §12 第五十六轮。
- **下一步（需负责人批准）**：S2（P-02 platform feature 收敛 / P-10 Board 去 F4 绑定）→ S3→ S4→ S5；探针恢复后先补 F405/F407 实机自测。
