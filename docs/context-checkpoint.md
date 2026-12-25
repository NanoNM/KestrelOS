# 上下文检查点（供后续 Agent 快速接手）

> 更新时间：2026-12-18 第三轮完成时（缺陷登记册 + fail_fast + 负向测试骨架 + M7 保护域第一切片）。
> 详细内容按需下钻到各专题文档；本页只保留"现在在哪、什么是真的、下一步做什么"。
>
> **先读 `docs/known-issues.md`（缺陷登记册，未修复项以 🟥 标记，含 goto 锚点与修复方案）；
> 保护域见 `docs/logs/m7-protection-log.md`。**

> **工作约定（2026-12-20 用户指示，优先级高于下文其它约定）**：
> 1. **系统为硬件设计**：只有**可能影响硬件设备**的错误才被记录为「有效错误」并作为修复对象；其它**虚拟机（QEMU）偶发错误可以归档，但不是修复第一要务**（如 KI-035 即归档项，不得为它挤占硬件/实机工作）。
> 2. **所有自测项目测试一次即可**：不为"再确认"重复连跑/压测；改完相关代码后跑一次对应回归即可（实机同样一次），除非用户明确要求压测。
> 3. **尽量节省 token**：输出与文档简明，避免重复日志与大段复述。
> 4. **AI 开发任务工作流（用户 2026-12-22 约定，每个任务照此执行）**：① 先读 `STATUS.md` → ② 确认当前 HEAD（`git rev-parse HEAD`/`git status`/`git ls-remote origin main`）→ ③ 阅读相关实现与测试 → ④ **只修改一个明确的功能范围** → ⑤ 跑对应平台的构建与测试（每项一次；QEMU 仅共享代码改动时复跑）→ ⑥ 有实机条件时提供实机证据（日志入 `docs/evidence/`；探针不在写 `NOT VERIFIED`）→ ⑦ 更新 `STATUS.md`、路线图与交接文档 → ⑧ 检查工作区与远端提交（`./scripts/status.sh --check`、`git status` 干净、`git ls-remote` 与本地一致）。
> 5. **回归口径（用户 2026-12-24 新规定）**：**不修改内核的改动不做 QEMU RISC-V 回归**；只有 diff 触达 `src/kernel/`、`src/arch/`、`src/tasks.rs`、`src/runtime.rs` 或 RISC-V 端口代码时才跑 `./run.sh --arch riscv --selftest`。

> **跨机器交接**：`AI_CONTEXT.md`（仓库根）是给 AI 的压缩上下文（约 29 KB / 148 行），含用户约束、git 状态、M2 实现映射、实测证据与 NOT VERIFIED 清单、硬件/工具事实、文档地图、开放项与本会话时间线。在新机器上克隆仓库后，先读它再读 `STATUS.md`。

### 第五十六轮（最新，2026-12-25）—— ARCH-PORT-001 S1：Board 配置事实源贯通（分支 `refactor/architecture-m1`，被测源码 `416e79f`；无探针，实机 NOT VERIFIED）

- 范围：P-01 时钟贯通 / P-12 死字段 / P-18 控制台单一来源 / P-13 等待语义文档 / P-21 证据落盘。**未改 Kernel、未改 HAL 语义、未做 S2–S5。**
- 核心：`platform::config::ClockSpec{hse_hz,sysclk_hz,tick_hz}` + `const fn validate()`；F4 `clock::plan_for/spec_supported` 按 spec 选 PLL（8 MHz→168 MHz 或纯 HSI），非法 → `UnsupportedSpec` 直接回退 HSI；**Board `CLOCK` = 唯一时钟事实源**，`runtime::boot` 在 `Board::claim` 前取其常量传给 `platform::current::init_with`（顺序不变）；`init()` 全部保留为薄封装（零调用点迁移）。
- 兼容：无 Board 构建用平台 `DEFAULT_CLOCK`，取值与改造前 `HSE_HZ`/`SYSCLK_PLL_HZ`/`TARGET_TICK_HZ` 逐字段相等 → F405/F407 行为不变（但**本轮无实机**）。
- 门禁增强：Board 两条 `const` 断言（`validate`/`spec_supported`）→ 非法时钟编译失败（实测 E0080 两种）；`console.rs` 分发 cfg 与 `platform::CONSOLE` 加编译期一致性断言；`status.sh` 拒绝无日志测试记录；`hw.sh` 无 `--log` 时自动落盘证据。
- 验证：10 个特性组合 `cargo check` 全 rc=0；QEMU ARM **67/67**、QEMU RISC-V **36/36**（各 +`m1.clock_spec_validation`；RISC-V 因触达 `src/runtime.rs` 按规则 9 回归）；纯度 4× OK。
- 未验证：F405（预期 90/90）、F407（预期 56/56）、H743（仅编译）——`probe-rs list` 无探针。`results.jsonl` 中 9 条用户本地无日志记录**保持未提交**，`status.sh --check` 会如实报出。
- 报告与回滚：`docs/architecture/port-001-s1-report.md`（改动清单/风险/回滚/待实机清单）。

### 第五十五轮（2026-12-25）—— ARCH-PORT-001 Phase 1：离线 MCU 移植复杂度审查与架构优化设计（审查基线 `23e688e`，仅文档，未改代码）

- 任务书：KestrelOS MCU 移植复杂度审查（ARCH-PORT-001，Phase 1 — Offline Architecture Audit）。**当前无开发板（`probe-rs list` 空）**；全程离线源码审查 + 编译/静态检查；不宣称任何实机通过；不虚构 H743 板载 DPS310；QEMU RISC-V 非重点（按 2026-12-24 新规定不跑回归）；**本阶段只提交方案，等负责人评审，不实施重构**。
- 交付物 10 份 `docs/architecture/port-001-*.md`：`audit-report`（主报告：各层审查六问、MCU 移植清单、Board 移植清单、工作量估算、验收对照）、`platform-diff-f4-h743`、`boundary-audit`、`mcu-porting-template`、`board-config-design`、`hal-config-api-design`、`driver-reuse-audit`、`issue-priority`（P-01..P-21 + S1–S5 排期 + 5 个待裁决问题）、`offline-verification`、`hw-verification-checklist`；原始日志 `docs/evidence/port-001-offline-verification-2026-12-25.log` + 脚本 `docs/evidence/port001_offline.sh`。
- 量化：kernel 6 030 行/16 文件、arch 4 695/15、platform 5 035/19（F4 family 3 530 = `stm32f4.rs` 119 + 10 模块 3 411）、hal 5 217/16（`stm32f4.rs` 2 396 = 46%）、boards 811/8（`kestrel_f405` 606）、drivers 1 838/10（DPS310 6 文件 1 641）、applications 465/3、`selftest.rs` 7 585 行（61 个 `check_*`）；**H743 仅 157 行桩平台**（无外设模块/无 HAL 适配器/无 Board）。
- 关键问题：P-01 Board 时钟/节拍/`has_i2c_devices` 字段无消费者（时钟由 `platform::stm32f4::clock` 常量决定）；P-02 platform feature 判定散落 13 文件（f405 71 处、f407 57 处、h743 24 处）；P-03/P-04 H743 缺 8 类外设 + 无 HAL 适配器（异族 MCU ≈6.5k 行）；P-07/P-08 `SpiConfig`/`DmaConfig` 仍是 F4 类型别名（仅 f405/f407 存在）、SPI 用 `div_log2`；P-10 Board 直接引用 `platform::stm32f4::*::Instance` 与 `hal::stm32f4::*`；P-15 应用入口按 board feature 分支；P-17 `selftest.rs` 平台断言与通用断言混写；P-21 `hw.sh` 无日志仍写 `results.jsonl`。
- 正面结论：DPS310 驱动只依赖 `hal::{DelayNs, I2cOperation, I2cTarget}` + `drivers::device`（纯度检查 + 跨 ISA 编译通过）→ 新 MCU 只需 `I2c<Error=HalError>` 句柄即可零改动复用。
- 离线验证（非实机）：9 个合法 feature 组合 `cargo +stable check` 全通过；4 个非法组合按 `compile_error!` 被拒绝；`./run.sh --check --selftest`（QEMU ARM）纯度 4 项 OK + 66/66；`status.sh --check` 3 项 OK + 第 4 项因 **9 条本地未提交、无日志** 的 `results.jsonl` 记录（hw.sh 2026-12-25 生成：h743 ×8 66/66 + f407 ×1 FAIL）报错——非本轮产生、未改动，已在报告 §1.4 与 P-21 登记。
- 未完成/边界：无实机验证（等下载器恢复，清单 `port-001-hw-verification-checklist.md`）；未改代码（S1–S5 仅建议）；未做 RISC-V QEMU 回归；H743 时钟/PLL/Cache 与 DMA 一致性无实现无验证。

### 第五十四轮（2026-12-24）—— 删除 `my_led` 示例（用户指示；分支 `refactor/architecture-m1`，被测源码 `0a5b827`）

- 用户指示"删除 my_led"（范围确认：彻底删除文件 + 挂载 + 调用）。删除 `applications/examples/my_led.rs`；`applications/mod.rs` 移除 `mod my_led` 与被注释掉的 `my_led::start(...)`，`board.split()` 后 F405 只消费 `i2c1`（交给 `baro_logger`），非 F405 拆分后不使用任何资源；QEMU/RISC-V 的 `--app` 固体现无默认任务（启动到横幅后 idle）。
- 非归档引用同步：README、`docs/architecture/application-development.md`、`docs/architecture/architecture-spec.md`、`docs/architecture.md`、`docs/app-writing-guide.md`、`docs/writing-a-task.md`、`docs/tutorials/dps310-driver-development.md` 两处调用链图、`boards/kestrel_f405/{mod,pins}.rs`、`boards/qemu_mock/mod.rs`、`src/hal/reclaim.rs` 注释；历史记录（STATUS/CHANGELOG/handover/known-issues/evidence、M1/M1.2 审计与设计快照）不改。
- 验证（@ `0a5b827`）：QEMU ARM `./run.sh --check --selftest` → 五项纯度检查 OK + **66/66**（`docs/evidence/qemu-arm-selftest-my-led-removed-2026-12-24.log`）；QEMU RISC-V `./run.sh --arch riscv --selftest` → **35/35**（`docs/evidence/qemu-riscv-selftest-my-led-removed-2026-12-24.log`）；QEMU ARM/RISC-V `--app` 构建通过、启动打印横幅后 idle（`docs/evidence/qemu-arm-app-my-led-removed-2026-12-24.log`、`docs/evidence/qemu-riscv-app-my-led-removed-2026-12-24.log`）；F405 应用固件 `cargo check` 通过。
- **未验证/风险（如实）**：**F405 实机未复测**（`probe-rs list` → `No debug probes were found` → NOT VERIFIED；实机基线仍为 `eaef34a` 的 `89/89` ×3）；删除后 F405 应用只剩 `baro_logger`，LED/按键示例不再随固件构建；`./run.sh --app --timeout N` 对无任务可打印的 app 会在横幅后挂住（Windows 上 `kill -INT` 未终止 QEMU），本轮用 `timeout 25 ./run.sh ...` 收尾（既有工具问题，仅记录未修）。
- 证据：`docs/evidence/results.jsonl` 删除 1 条试跑产生、未保存日志的 `f405 app ran @ 2c5680a` 记录（无日志不予保留，如实说明）与 1 条 `log="-"` 的自动记录，新增 4 条绑定 `0a5b827` 的记录。

### 第五十三轮（2026-12-23）—— M3-4-D：DPS310 首个真实传感器驱动 + 工程教学文档（分支 `refactor/architecture-m1`，被测源码 `eaef34a`；第五十二轮 M3-4-C 见 `STATUS.md` §12）

- 任务：KestrelOS M3-4-D（项目负责人任务书；全程不启用子代理）。流程按阶段拆分并各自提交：A 审计 → B 驱动核心 + mock 验证 → C 集成（Board 器件表 + Application 示例，显式 `init()`）→ D 全量测试 + 实机取证 → E 工程教学文档 → F 文档/证据收口。约束：`no_std`、静态内存、无新依赖、不改内核/Platform/STM32 寄存器、不自建 I2C 总线、无 trait object、不写通用传感器框架、不写未公开寄存器、不推送远端。
- **硬件事实（用户确认，禁止重新猜测或扫描地址）**：MCU STM32F405RGT6；DPS310XTSA1；I2C 实例 I2C1；**SCL=PB8 / SDA=PB7**；SDO 10 kΩ 下拉到 GND → **7 位地址 0x76**；无 IRQ。
- **A 审计（`45407b4`）**：`docs/architecture/m3-4-d-dps310-audit.md`（硬件事实、HAL/Board/测试缺口、驱动模块划分、测试计划；§8 记录与审计预期不同的实测偏差与实际计数）。
- **B 驱动（`f05b899`）**：`drivers/official/dps310/{mod,regs,calib,calc,config,error}.rs` —— 寄存器常量/位域、18 字节校准块解码（12/20/16 位符号扩展）、温度（m°C）与压力（Pa）的整数精确有理数补偿（`i128` 半值远离零舍入）、配置校验（忙时 ≤ 990 ms、轮询预算 ≥ 忙时、间隔 1..=30 000 µs、次数 1..=64）、9 类错误；API `identify/init/read_raw/poll_raw/sample/poll_sample/recover/reconfigure/reset/apply_temperature_correction`。HAL 增 `hal::i2c::I2cTarget`（驱动不持有板级地址事实）；`MockI2c` 寄存器文件 8→128 字节 + `fail_next` 故障注入。向量由 `docs/evidence/gen_dps310_vectors.py`（`fractions.Fraction` 精确有理数）生成，证据 `docs/evidence/m3-4-d-dps310-algorithm-vectors-2026-12-23.log`。纯度门禁未放宽。
- **C 集成（`9b3c5a4`）**：Board `boards/kestrel_f405/pins.rs` I2C1_SCL **PB6→PB8**；`devices.rs` `DEVICES=[baro0/dps310/I2c1/0x76/irq=None]`；`has_i2c_devices=true`；`HalI2cBus`/`HalDelay`/`HAL_DELAY`；`applications/examples/baro_logger.rs`（查器件表取地址 → 取 `I2c1Resource` → `DeviceSlot`+`SharedSlot<SharedI2c<_>>` → 显式 `init()` → 200 ms 采样 → 错误恢复走 `recover()`）。
- **D 代码/实机（`ccf92d2` → `7cc6f5b` → `8fe0500` → `eaef34a`）**：新增实机断言 `m34d.dps310_hw`（I2C1 PB8/PB7 100 kHz、0x76、DwtDelay，8 笔样本 + 停摆现场诊断读 0x08/0x0D + 最多 3 次 `reset()` 重试 + 只读 0x32 诊断）。**真实故障**：实机轮 2 偶发失败（`m34d_dps310_hw sample failed: timed out while reading temperature`；诊断 `meas_cfg=0xC0`、`id=0x10` → MEAS_CFG 控制位写入未生效）→ 修复为 MEAS_CFG 控制清零与模式写入之间 1 ms 间隔 + 回读校验 + `Error::ModeRejected{wanted,got}` + `Dps310::reset()`（官方库/Linux 对超时的处置）；mock 增 `m34d.reset`、`m34d.mode_rejected` 断言，实机日志增 `stalls`/`stall_meas` 计数。**取证失误如实登记**：轮 2 失败日志被同名轮 3 覆盖（脚本变量展开写错），已保留轮 3 原始日志、补写 `docs/evidence/f405-selftest-d-round2-anomaly-2026-12-23.md`，并把该 FAIL 行的 `log` 指向该说明文件。
- **验证（@ `eaef34a`，数字权威入口 `STATUS.md`）**：F405 实机 release 自测 **89/89 连续三轮**（`docs/evidence/f405-selftest-d3-round1.log`、`docs/evidence/f405-selftest-d3-round2.log`、`docs/evidence/f405-selftest-d3-round3.log`；真实器件 `0x0D=0x10`、calib `c0=199 c1=-255 c00=78232 c10=-49510 c01=-3312 c11=1078 c20=-8193 c21=-114 c30=-977`、温度 ~7.7–10.3 °C、气压 ~102 300 Pa、`stalls=0`）；F405 `--app` 39 笔真实 `[baro]` 样本（`docs/evidence/f405-app-dps310-2026-12-23.log`）；F405 IWDG 独立负向 **PASS**（`docs/evidence/f405-iwdg-neg-d-2026-12-23.log`）；QEMU ARM **66/66**（`docs/evidence/qemu-arm-selftest-m3-4-d-2026-12-23.log`）；QEMU RISC-V **35/35**（`docs/evidence/qemu-riscv-selftest-m3-4-d-2026-12-23.log`）；`./run.sh --check` 全绿；`docs/evidence/results.jsonl` 按被测源码绑定新增记录（含 FAIL 行与说明）。
- **文档（E + F）**：`docs/tutorials/dps310-driver-development.md`（10 章工程教学 + 附录：需求→分层→寄存器→校准→补偿→配置校验→初始化时序→总线/错误处理→实机调试→验收与扩展；§6.8 实机故障排查、§6.9 与预期的契约偏差、§6.10 应用调用）；`STATUS.md`（§1/§2/§3/§4/§5.1/§8/§10/§12 第五十三轮 + AUTOGEN）；`CHANGELOG.md`；`docs/hardware-validation.md` §3.10；`docs/architecture/m3-4-driver-design.md` §16；`docs/architecture/board-design.md`（I2C1 PB8/PB7、DPS310@0x76、`HalI2cBus`/`HalDelay`/`HAL_DELAY`、`has_i2c_devices` 口径）；`docs/architecture/m3-4-d-dps310-audit.md` §8。
- **未完成/风险（如实）**：实机未做错误注入（NoAck/Timeout 仅由 mock 断言覆盖）；`apply_temperature_correction()`（0x0E/0x0F/0x62 未公开时序）在本机未触发（只读 `0x32=0x02`，bit1=1 表示无需温度修正）；无 DRDY/中断、无 FIFO、无 SPI、无其他传感器；未推送远端、`main` 未动。

### 第五十一轮（2026-12-22）—— M2 HAL & Platform 增强：审计 → 设计（两路评审）→ 实施 → 取证 → 冻结基线（分支 `refactor/architecture-m1`，被测源码 `d6e98bb`）

- 任务：KestrelOS M2-01..M2-09（项目负责人任务书；全程不启用子代理）。流程：Phase A 审计 → Phase B 设计 + 两路架构评审（均「有条件通过」，M1–M11 全部落实）→ Phase C 实施 → 收尾复检补修 → Phase D 取证 → 文档回填 → 提交/推送。约束：不改 main、不 force push、不合并、不重写 Kernel/Arch、不 SMP、不拆 Workspace、不动态分配、不虚构能力。
- **Phase A**：`docs/architecture/m2-01-hal-api-audit.md`（基线 `08f2241`；§0 结论摘要、各 HAL/驱动差距；§5 实施后回填列出与审计预期不同的实测事实）。
- **Phase B 设计定稿**：`docs/architecture/m2-hal-platform-design.md`。§0 评审记录：首席 `m2-arch-review` 与副架构师 `m2-req-review` 均「有条件通过」，逐条落实 M1–M11：①任务退出钩子移入 `port::critical` 内（与 `mark_retired` 同一临界区，槽未复用）；②回收模型去 `adopt_current`、`owner+generation` 匹配、只在 `sched::is_started() && !in_isr()` 登记（bootstrap 不登记）、共享总线构造时 `disarm`、语义改"尽力归还登记，不保证共享/半途事务一致"；③`raw_release` 改 `pub(crate)`；④优先级改述为策略分区（`PERIPHERAL_PRIO_MIN/DEFAULT=0x80`）、`install_handler` 不自动改优先级、`enable()` 需 handler 且优先级 ≥0x80、`set_priority -> Result`；⑤`DefaultHandler` 回退且所有 ARM 平台装 `in_isr`；⑥I2C 合并判定抽 `should_merge_write_read` 纯函数；⑦SPI 16 位/内部环回假设实测否定并如实回退；⑧UART HDSEL 自收口径；⑨`RingBuffer`/DMA 内存序与容量；⑩`HardwareTimer` 命名、`claim` 不强制占 IRQ、`ARR=ticks−1`、`resolution_hz` 读回、时钟整除校验。
- **Phase C 实施（`2a31b6c`）**：新增 `src/arch/armv7m/irq.rs`（自建 `__INTERRUPTS` 240 槽 → `kestrel_irq_dispatch`；`HANDLERS[AtomicUsize;240]`；未注册回落 `DefaultHandler`；`in_isr` 读 ICSR.VECTACTIVE）、`src/platform/stm32f4/{rcc,pinmux,exti,timer}.rs`、`src/hal/{timer,clock,reclaim}.rs`；`hal/stm32f4.rs` 增 `ExtiInput`、`HardwareTimer`、`Stm32f4Clock`、`Spi`（LSBFIRST/DFF/8/16 位/`transfer_word`/`transfer_in_place`/`transfer_dma`/`SpiBus<u16>`）、`I2c`（事务内核 + repeated START `write_read` + `recover`）、`Serial`（每实例 `RingBuffer<128>` RX/TX + `usartN_irq` + `enable_rx_interrupt`/`queue_write`/`tx_flush`/`try_read`/… + DMA API）、`DmaMem2Mem::abort`、各句柄 `close()`/`TrackedResource`；内核 `port::{install_in_isr,in_isr,install_task_exit,task_exit}`，`sched::{exit_current,terminate}` 临界区内调退出钩子；`selftest.rs` `mod m2` 八项；`run.sh --check` 增 platform/hal 纯度禁项。
- **收尾复检补修（`d6e98bb`）**：`src/platform/stm32h743.rs::init()` 补装 `install_in_isr(armv7m::irq::in_isr)`（原先只有 F4/QEMU 安装 → H743 上 `in_isr()` 恒 false，`BusLock` ISR 拒绝与 reclaim 守卫失效；用户明确要求必须修复、不接受仅写文档）；`selftest.rs` 删除 `ds_ok`/`dma_ok` 两个恒真占位并从通过判据移除 → `CR2.DS` 打印实测 `ds_effective=false`，外设 DMA 数据面打印 `NOT VERIFIED … diagnostic only, not asserted`。
- **Phase D 验证**：F405 实机 release `57/57` @ `2a31b6c`（`docs/evidence/f405-release-selftest-57-m2-2026-12-22.log`）；同 commit 另一次运行在既有 `m7.iwdg_reset_and_cause` 阶段因 `probe-rs attach` 瞬态丢失会话失败 → 原始日志保留 `f405-release-selftest-57-m2-2026-12-22-transient-attach-exception.log`，`results.jsonl` 保留 `FAIL(transient infrastructure failure; superseded)` 并与成功重跑成对（KI-037，不阻塞）。F405 换下、用户插回 F407 后：F407 实机 release `55/55`、`--app` `ran` @ `d6e98bb`（`f407-release-selftest-m2-h743fix-2026-12-22.log`、`f407-app-m2-h743fix-2026-12-22.log`）。QEMU ARM `./run.sh --check --selftest` → 三项纯度 + `41/41` @ `d6e98bb`；QEMU RISC-V `./run.sh --arch riscv --selftest` → `32/32` @ `d6e98bb`；H743 `cargo check`（`hal` 与 `selftest` feature）通过。M2 期间没有 F405 `--app` 成功记录。
- **实测事实（文档/后续引用必须照此）**：①UART `CR3.HDSEL` 内部半双工自环可用（中断环 6/12/128+128 字节、溢出计数 71、尾字节核对）；是**芯片内部自收**，外部串口设备 NOT VERIFIED。②EXTI 仅 `SWIER` 软件触发实机验证；真实引脚边沿 NOT VERIFIED。③I2C 无器件：`write_read`/合并事务/`write`/`read` 地址相位 `Err(NoAck)`、`recover()` 寄存器恢复、close 后可重开；**数据相位（含 repeated START 成功后）NOT VERIFIED**；`recover()` 只做 SWRST 重初始化，无 9 脉冲。④SPI `BIDIMODE/BIDIOE` 单线双向内部不回送（`Err(Timeout)`）；`CR2.DS` 写后读回 0（无效），16 位仅由 `CR1.DFF` 决定；MISO 悬空 → **SPI 数据面 NOT VERIFIED**；`transfer_dma` → `Err(Bus)`（TX `TEIF`）。⑤USART1 DMA（HDSEL）：RX 曾收到期望字节，但 TX 流 `TCIF` 不置（仅 `HTIF`、`NDTR=0`）→ `exchange_dma`/`write_dma`/`read_dma` 均 `Err(Timeout)`，且 RX 观测跨次不稳定（一次 `[33..40]`、重跑乱值）→ **外设方向 DMA 数据面 NOT VERIFIED、暂缓**；仅流管理（首次使用才占、DMAT/DMAR 清、USART2 拒绝、循环 M2M `configure_ex`→enable→`abort`→EN=0/标志清→同流 MEM2MEM 4 字成功）与 MEM2MEM 实机通过。⑥F407 与 F405 观测一致（共享 family 代码）。⑦TIM2：res=1 MHz、PSC=83、单次 1000 µs 实测 1001 µs、fires=1、周期 500 µs 实测 2500 µs/5 次、stop 后不增、close 后 RCC/NVIC/handler 清。⑧回收：`m2_holder` 任务占 GpioOutput(PB1)+DmaMem2Mem(DMA2 stream4)+IrqLine(38)（`tracked_for==3`），`task_terminate` 后占用全释放、表计数回落、PB1 MODER=3、可重占。
- **文档**：`docs/architecture/m2-07-platform-organization.md`（family/chip/emulator 职责表、H743 路线与首步、RISC-V 无 `armv7m::irq` 的模型、新平台接入检查单）；`docs/architecture/m2-08-verification-system.md`（记录模板、结论分级 L0 编译/L1 仿真/L2 实机内部自收或握手/L3 真实外设、证据命名、`results.jsonl` 字段与瞬态失败保留规则、实机可达矩阵、外设实现清单、循环 DMA 评估结论、交付物 10 项→文件映射）；`docs/known-issues.md` KI-037；`docs/hardware-validation.md` §3.7；`STATUS.md` §1/§2/§3/§4/§5/§5.1/§6/§8/§9/§11/§12；`CHANGELOG.md` Unreleased M2 块；`docs/architecture.md` 顶部 M2 段；`docs/architecture/architecture-spec.md` §8.1；`docs/development-roadmap.md` §8；`KestrelOS_handover.md` M2 段。
- **未完成/风险（如实保留）**：async/Future、UART TX/RX 拆分、SPI 中断、循环/双缓冲/FIFO/突发/DMA 中断异步、9 脉冲 I2C 恢复、PWM/输入捕获/输出比较、H743 HAL/Board 均未实现；回收仅任务上下文创建的独占句柄、32 槽、bootstrap/共享总线/平台直调不跟踪、持 `BusLock` 终止不保证、不跑 `Drop`；H743 的 M2 能力无实机证据（仅编译级）；全仓仍有 20+ 条编译告警（分类处理，本轮非目标）；新增文件已 rustfmt，既有大文件未整体格式化。**M2 基线冻结，下一阶段不再困在 F405/F407 的 DMA 与外设内部回环问题。**

### 第四十九轮（2026-12-22）—— 资源所有权 M1.2：Board→Task 所有权链路闭环（分支 `refactor/architecture-m1`，被测源码 `8f1ec40`）

- 任务：KestrelOS M1.2 Resource Ownership（项目负责人任务书）。流程：Phase A 审计 → Phase B 设计 + **两路架构评审**（首席架构师/副架构师，只读，均「有条件通过」；必须项已落实）→ Phase C 实施 → Phase D 验证（F405 实机优先）。在既有 M1/M1.1 提交之上新增，不改历史、不切 main、不动备份、不拆 Workspace、未建 PR/未合并。
- **Phase A**：`docs/architecture/m1-2-resource-audit.md`（基线 `1505762`）：资源清单、Copy/Clone 清单（含行号）、初始化入口、真实重复获取路径（runtime+3 任务各自 `Board::take()`；SPI1 同一次启动 init 两次；`spi_device` 每次重置 PA4；DMA stream0 双句柄；`Nvic` 任意构造）、并发风险表、ISR 边界、分层现状。
- **Phase B**：`docs/architecture/m1-2-ownership-design.md`（设计 + 评审记录 §0 + 实施对照 §11 + 验证 §12 + 风险 §14）。评审关键修正：总线锁从自旋改为**内核 `kernel::sync::Mutex`**（单核抢占下自旋会死锁；带优先级继承/阻塞）；共享总线静态存放用 `DeviceSlot::lease()`；`hal::irq::Claim` 只做占用、寄存器操作在 `IrqLine`；Board 自测只在 `hal.mock_traits` 的 board 段 claim 一次；外设**实例级**占用位图；SPI 错误路径先尽力 flush 再释放 CS；门禁扩展 HAL glob + applications 规则；补充「任务终止不 Drop → 占用泄漏」「Drop 不 deinit 外设」边界。
- **Phase C（提交 `8f1ec40`）**：新增 `src/hal/lock.rs`（`BusLock` 包装内核 Mutex，`contention()` 诊断）、`src/hal/pin.rs`（`PinClaim` 按原始 `(port,pin)`、`PeripheralClaim` 按 `(kind,instance)`，Drop 释放）、`src/hal/i2c.rs`（`SharedI2c` + 固定地址 `I2cDevice`；trait `transaction` 校验地址、整段持锁）；`hal::dma` 增 `StreamClaim`（控制器×8）；`hal::irq` 增 `Claim`（256 线）；`hal::spi` 增 `SharedSpiBus/SharedSpiDevice`（整段事务：取锁→CS→ops→flush→释放 CS→解锁；`CsSpiDevice`/共享设备失败后先尽力 flush 保留原始错误）；`hal::stm32f4` 重写为 `GpioOutput/GpioInput`（`!Copy`，claim+init，`into_input/into_output` 保留占用）、`Spi/I2c/Serial`（`!Copy`，占实例+引脚，`init -> Result`）、`spi_device(bus, GpioOutput) -> SpiDeviceCs`、`DmaMem2Mem::claim(index) -> Result`、`IrqLine::claim(irq) -> Result`（`Controller` trait 仅 `MockIrq`）；`MockPin` 去 `Copy/Clone`；平台 `spi::Spi/i2c::I2c/uart::Uart/dma::Stream` 去 `Copy`、方法 `&self`、`mem_copy_words(&Stream,..)`；两块 Board 改为 `claim()/name()/config()/split()` + 消费式资源包装（F405：`LedResource`/`ButtonResource`/`Spi1Resource`/`Usart1Resource`/`I2c1Resource`；qemu_mock：led1/led2/button），板级原始引脚/外设描述私有；Runtime `Board::claim()` 失败打印+halt；`applications::DeviceSlot<T>`（`put/take/lease` 状态机、`unsafe impl Sync` 论证）、`my_led` 三任务各自私有槽 + 入口 `take()`，删除全部 `Board::take()`；`run.sh --check` HAL 扫描改 `src/hal/*.rs` glob（排除适配器）并查 HAL→Board，applications 增查 `Board::claim|take`/`hal::stm32f4|hal::mock`/`board::pins`/`BOARD_PERIPHERALS`。
- **Phase D 证据（绑定 `8f1ec40`）**：F405 实机 `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 45` → `49/49 通过`（`diag ownership … ok=true`；`diag hal_stm32f4 gpio=true serial=true spi=true spidev=true shared_spi=true i2c=true delay=true(dt=168037) dma=true nvic=true ok=true`），日志 `docs/evidence/f405-release-selftest-49-ownership-2026-12-22.log`；F405 `--app` → `ran`，日志 `docs/evidence/f405-app-board-my-led-m1_2-2026-12-22.log`（无未分配/重复分配诊断；LED/按键肉眼现象）；QEMU ARM `./run.sh --check --selftest` → 纯度三项 OK + `41/41`（`ownership` 段全 true；首次复跑出现 KI-035 归档类 `sched.delay_accuracy` 40/41，复跑一次通过）；RISC-V `./run.sh --arch riscv --selftest` → `32/32`（无 hal，不跑所有权断言）；F407/H743 仅 `cargo check`（未实机）；`./scripts/status.sh --check` 四项 OK；新增/重写文件 `rustfmt --check` 通过、`selftest.rs` 新增行 0 差异（全文件 68 处既有差异未全仓格式化）。
- **未解决/风险**：任务终止不跑 Drop → 占用泄漏到复位；Drop 不 deinit 外设（UART Drop 后不得复用引脚）；直调 `platform::gpio`/`platform::stm32f4::*::init`/`arch::nvic`/`uart::enable_rx_irq`/`MockPin::output` 绕过登记；IRQ 无动态 handler 注册框架、Claim 不自动使能/Drop 不 disable、无外设 claim IRQ；UART 无 TX/RX split/无中断 DMA；I2C repeated START 自 M2-03 起支持（相邻 `Write→Read` 合并）、无真实从设备（数据 `NOT VERIFIED`）；DMA 仅 DMA2 MEM2MEM 阻塞；共享总线跨任务需 `DeviceSlot::lease` 且示例未用、未做双任务并发压测；mock 引脚不进物理位图；SMP 未实现；JEDEC 仍 mock 回环。
- **下一步建议（待授权）**：任务终止资源回收（内核与句柄 Drop 协议）或显式 `deinit()`；外设中断所有权接线（驱动 claim IRQ + 静态 handler 绑定约定）；真实 SPI Flash/I2C 器件接入以替换 mock 证据；其余不自行扩项。

### 第四十八轮（2026-12-22）—— 架构加固 M1.1：Board feature 互斥/合法性强制、证据口径统一、资源所有权审查、多核约束（分支 `refactor/architecture-m1`，已推送）

- 任务：KestrelOS M1.1 Architecture Hardening 收尾（项目负责人授权）。在既有 6 个 M1 提交（`f3ab757`…`e29ab3b`）之上**新增**提交，不改写历史、不切 main、不动备份、不拆 Workspace、不建 PR/不合并；只对 `refactor/architecture-m1` 做普通 fast-forward 推送。
- **Board feature 强制（提交 `ff06335`）**：`src/lib.rs` 三组 `compile_error!` —— ① `board-kestrel-f405` + `board-qemu-mock` 同选 → “Board feature 互斥”；② `board-qemu-mock` + 任一 `platform-stm32f405/407/h743` → “仅仿真的 Mock Board，不能用于硬件平台构建”；③ `app` 且无任何 `board-*` → “应用固件（app feature）必须显式选择一个 Board”。`board` 模块 qemu-mock 的 cfg 加 `not(board-kestrel-f405)` 仅避免次生 E0428。`Cargo.toml` 注明默认 features 面向 QEMU ARM（含 mock 板）、硬件构建必须 `--no-default-features` + 真实 Board（`board-kestrel-f405` 不在默认 features）。
- `scripts/hw.sh`：`--chip h743 --app` 在构建前拒绝（exit 2；H743 暂无已验证 Board；`--selftest/--neg/--realtime` 仍可用）。`src/selftest.rs::check_hal_mock`：Board 段改为按 `board-*` 条件编译（无 Board 的 H743 `hal,selftest` 输出 `board=true(n/a (no board-* feature))`，不虚构；同时修掉此前 E0433 找不到 `crate::board`），Driver mock 段保留，diag 改为 `… drv=true(js=Ok(JedecId { manufacturer: 0, memory_type: 0, capacity: 0 }); mock bus, NOT a real device) …`（`Ok(JedecId{0,0,0})` 来自 `MockSpiBus` 回环，**不是真实器件验证**）。
- **编译矩阵证据**（在 `ff06335` 干净树上重跑）：`docs/evidence/m1-1-board-feature-matrix-2026-12-22.log`。正例 P1–P7 编译通过：P1 QEMU ARM `--features app`（默认 hal+mock 板）、P2 F405 selftest、P3 F405 app、P4 F407 selftest（复用 `board-kestrel-f405`）、P5 H743 `platform-stm32h743,hal,selftest`（无 Board）、P6 RISC-V selftest（`--no-default-features`，无 hal/Board）、P7 RISC-V app（`hal,board-qemu-mock`）。负例 N1–N8 全部按预期失败：N1 F405+mock 同选、N2 mock 板+F405、N3 F405 app 无 Board、N4 F405 板配 QEMU ARM 平台、N5 默认 features + `board-kestrel-f405`、N6 H743 app（cargo 级，要求 Board）、N7 RISC-V app 无 Board/hal、N8 `hw.sh --chip h743 --app`（脚本 rc=2）。
- **证据口径**：`docs/evidence/f405-release-selftest-50-board-2026-12-22.log` 改名为 `…-49-board-2026-12-22.log`（实际 `自测结果 49/49`，内容未改）；`STATUS.md`、本文件相关引用、`KestrelOS_handover.md`、`docs/evidence/results.jsonl` 同步；`results.jsonl` 中指向已删除调试日志 `…-49-hal-diag-2026-12-21.log` 的 2 条 superseded 记录 `log` 改 `-` 并注明原日志已删除；其余 F405 release 日志文件名数字经审计与实际一致；历史提交消息（`b5f1e25`）中旧名不改历史。`results.jsonl` 中 `cbf396c` 的旧记录（qemu-arm / qemu-riscv / f405 selftest / f405 app）标 `superseded`，新的 4 条记录 commit 均为 `ff06335`。
- **Board 资源所有权审查**（只审查不实现）：`docs/architecture/resource-ownership.md` —— `Board`/`BoardPeripherals`/`HalPin` 皆 `Copy`，`Board::take()` 可重复调用；`led_output()` 重复调用重置同一引脚电平；`Spi/I2c/Serial::init` 无占用标记可重入；`CsSpiDevice` 仅 move 独占 bus+cs（底层 `Spi` 仍 `Copy`）；DMA 仅 `DmaMem2Mem::new(0..=7)` 范围检查、无分配器、仅 MEM2MEM；`Nvic` 为 unit 裸操作、无 handler 注册/占用；跨核资源访问安全边界 6 条；现状表全 ❌/🟨，token 模式仅作待授权建议。**未实现资源管理框架**。
- **多核架构约束**（只加约束不实现 SMP）：`docs/architecture/multicore-constraints.md` —— 总则 C1–C7 + Scheduler/Task/Sync/IPC/Interrupt/Timer/Memory/Runtime 逐模块约束 + 评审检查单 + `static` 全局现状审计（`sched.rs` TASKS/READY/CURRENT/COUNT、`tasks.rs` 任务池与 POOL_USED、`time.rs` 节拍计数、timer 槽表、`port.rs` 钩子/临界区深度、`tickstat`/`tickless`、console/rtt 全局缓冲…均未抽象）。
- **文档接线**：`docs/architecture/architecture-spec.md` 新增 §7 Board feature 选择规则（强制规则表 + P/N 证据）；`module-boundaries.md`；`board-design.md` §4.1；`docs/architecture.md`；`README.md` 文档地图加入 resource-ownership / multicore-constraints；`CHANGELOG.md`；`STATUS.md` §1/§2/§3/§4/§5.1/§8/§11/§12；`docs/development-roadmap.md` §8；`docs/architecture/application-development.md`。
- **验证结果**（均绑定 `ff06335`）：QEMU ARM `./run.sh --check --selftest` → 三项纯度检查 OK + `41/41`；QEMU RISC-V `./run.sh --arch riscv --selftest` → `32/32`；F405 实机 `./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 45` → release `49/49`，新日志 `docs/evidence/f405-release-selftest-49-board-m1_1-2026-12-22.log`（`board=true(kestrel-f405 (STM32F405RG, 8 MHz HSE -> PLL 168 MHz, RTT console))`、`drv=true(js=Ok(JedecId{…}); mock bus, NOT a real device)`、`hal_stm32f4 … delay=true(dt=168041)`）；F405 实机 `./scripts/hw.sh --chip f405 --app --speed 1000` → `ran`，新日志 `docs/evidence/f405-app-board-my-led-m1_1-2026-12-22.log`（横幅 `应用目录：applications/   板级：kestrel-f405 (…)`）；F407/H743 release 编译由矩阵 P4/P5 覆盖（H743 本轮未实机跑，`NOT VERIFIED`）；`./scripts/status.sh --check` 四项 OK；`rustfmt --edition 2024 --check`：本次对 `src/lib.rs` / `src/selftest.rs` 新增的行无差异（全仓 fmt 基线本就不干净，未全仓格式化）。
- **提交与推送**：`refactor/architecture-m1` 上在 `e29ab3b` 之后分阶段新增提交（Board 强制 `ff06335`；证据矩阵与口径；文档；AUTOGEN 刷新），普通 fast-forward push（`git -c http.version=HTTP/1.1 push origin refactor/architecture-m1`，无 force）；推送后远端分支 HEAD 与本地一致，`origin/main` 仍 `adeda0a69aef…`、本地 `main` 仍 `938445f`（未修改、未合并）。
- **交接注意**：Board/外设句柄仍可重复获取（`Copy`），不要假设已做独占；默认 `cargo build` 是 QEMU ARM + mock 板，硬件构建必须 `--no-default-features` + 真实 Board；`board-kestrel-f405` 只能配 F405/F407 平台；H743 无 Board/HAL，只有 `--selftest/--neg/--realtime`；真实器件 JEDEC 数据仍 `NOT VERIFIED`。

### 第四十七轮（2026-12-22）—— 架构重构 M1：备份 + Board/HAL/Driver/Application 分层落地（分支 `refactor/architecture-m1`）

- 任务：KestrelOS Architecture Refactoring M1（项目负责人授权）。**先备份后改**：`backup/kestrelos-original-20261222-041756.bundle`（`git bundle create --all HEAD`；`bundle verify`、克隆到 `/tmp/kestrel-verify-…`：HEAD/tree/77 提交与原始一致、`git fsck` OK）与 `backup/kestrelos-original-20261222-041756/`（`rsync -a --exclude=/backup --exclude=/target`；`rsync -rcn` 与原始逐字节一致、148 文件、快照 `git status` 干净）；备份前 `main@938445f` 工作区干净、无未跟踪/子模块/LFS/stash。记录 `docs/architecture/backup-record.md`；`.gitignore` 加 `/backup/`。备份完成后切分支 `refactor/architecture-m1`（未 push、不合并 main）。
- 调查：`docs/architecture/current-architecture.md`（职责表、`grep crate::` 依赖统计、feature/cfg 全表、bin 与链接脚本、芯片耦合清单、旧→新迁移表、Workspace W1–W4 方案）。
- **Board 层**：`boards/kestrel_f405/{mod,pins,peripherals,config}.rs`（`Board::take/led_output/button_input`、`HalPin = hal::stm32f4::GpioPin`、`BoardPeripherals{usart1,spi1,i2c1}`、`BoardConfig` 能力声明 `has_i2c_devices=false`）、`boards/qemu_mock/`（`HalPin = hal::mock::MockPin`，板名 `simulation only`）；feature `board-kestrel-f405 = ["hal","arch-armv7m"]`、`board-qemu-mock = ["hal"]`（默认含）；`src/lib.rs` 挂载；`scripts/hw.sh` F405/F407 加 `board-kestrel-f405`；`run.sh` QEMU/RISC-V `--app` 加 `hal,board-qemu-mock`。
- **Application 迁移**：`git mv user/mod.rs applications/mod.rs`、`user/my_led.rs → applications/examples/my_led.rs`、`user/example.rs → applications/examples/example.rs`；`user/README.md` 变迁移说明；入口 `application::main(board: Board)`，`runtime::boot()` 在 app 模式 `Board::take()` 后传入；`my_led` 的 `blinker1/blinker2/button_watch`（512/3）、LED 500/200 ms、按键低有效/200 ms 消抖/10 ms 扫描/打印均不变；`applications/examples/my_led.rs` 不再 cfg 切 `hal` 回退，统一走 Board（F405=GpioPin，QEMU=MockPin）。
- **Driver 层**：`drivers/mod.rs`、`drivers/official/{mod,jedec_id}.rs`（`read<D: SpiDevice<u8>>(dev)` 单事务 `TransferInPlace([0x9F,0,0,0])` → `JedecId{manufacturer,memory_type,capacity}`、`is_plausible()`；只依赖 `hal::{SpiDevice,SpiOperation}`）。
- **纯度检查**：`run.sh --check` 增 drivers（不得含 `platform::|stm32|qemu|0x400|0xE000|volatile|cortex_m`）、boards（不得含 `0x400|0xE000|read_volatile|write_volatile|core::arch`）、applications（不得含 `platform::stm32|read_volatile|write_volatile|Pin::new`）；并修 `run.sh` bash 3.2 `set -u` 空 `BUILD_ARGS` unbound。
- 断言：`hal.mock_traits` 增 `board_driver` 段（`Board::take` 资源 + `led_output/button_input` 可构造；`jedec_id::read` 经 `CsSpiDevice(MockSpiBus, MockPin, MockDelay)` → `Ok`、`cs_asserts=1 cs_deasserts=1`）。
- **验证**：`cargo fmt --check` 仓库基线本就不干净（`src/text/*` 等大量既有差异；未整体格式化；新增文件已 rustfmt 干净）；`./run.sh --check --selftest` → 纯度三项 OK、**ARM QEMU 41/41**（`board_driver … ok=true`）；`./run.sh --arch riscv --selftest` → **32/32**；`./run.sh --app --timeout 3`、`./run.sh --arch riscv --app --timeout 3` 运行到超时（板级 `qemu-mock`）；F405/F407 selftest/app 与 H743 selftest 构建通过。**F405 实机**：release 自测 **49/49 全部通过**（`board=true(kestrel-f405 (STM32F405RG, 8 MHz HSE -> PLL 168 MHz, RTT console)) drv=true(js=Ok(JedecId{0,0,0})) ok=true`；`hal_stm32f4 … spidev=true … nvic=true ok=true`；日志 `docs/evidence/f405-release-selftest-49-board-2026-12-22.log`）；`--app` 烧录运行（`docs/evidence/f405-app-board-my-led-2026-12-22.log`）。
- **未完成/风险**：Cargo Workspace 拆分（保留单 crate，W1–W4 计划见 current-architecture §9）、独立应用 crate 工程（阻塞原因+验证路径见 application-development §5）、`kestrel::init() -> Result<Board, Error>` 完整 API（现为固定阶段 + `Board::take()`）、H743 Board/HAL（`NOT VERIFIED`，未创建）、`drivers/user/`、`selftest.rs` 拆分、`platform::gpio` 物理搬迁。文档：新增 6 篇 `docs/architecture/*`、更新 README/`docs/architecture.md`/`docs/porting-guide.md`/`docs/app-writing-guide.md`/`docs/writing-a-task.md`/roadmap/CHANGELOG/handover。

### 第四十六轮（2026-12-22）—— HAL 参考调研：ChibiOS/HAL 与 FreeRTOS 生态 → 差距清单（只读调研）

- 用户指示："先做一份吧 参考一下 chibios freertos 他们的hal库"。产出 `docs/hal-landscape-chibios-freertos.md`；**只做调研与文档，无代码/测试/脚本改动**。
- 已实际抓取核实：ChibiOS master `hal.h`（`CH_HAL_VERSION "9.1.0"`、`halInit()`、`halconf.h` 的 `HAL_USE_*` 默认 FALSE、`HAL_RET_*` 错误码、包含 `osal.h`/`board.h`/`hal_lld.h` 与全部驱动头）、HAL 产品页（OSAL 解耦、RT/NIL）、`hal_pal.h`（`PAL_MODE_*`、`palSetLineCallback`/`palWaitLineTimeout`、`PAL_USE_WAIT`/`PAL_USE_CALLBACKS`、`_pal_isr_code` 里 `osalSysLockFromISR`+`osalThreadDequeueAllI`）、`hal_spi.h`（SPI LLD v1/v2 选择）、`hal_serial.h`（`SerialDriver` VMT + 输入输出队列、状态机 `SD_UNINIT/SD_STOP/SD_READY`、`sdWrite/sdWriteTimeout/sdAsynchronousWrite/sdRead…`、I-class 后缀、`sdIncomingDataI`/`sdRequestDataI`、错误标志）；FreeRTOS-Kernel 顶层目录与 README（只有内核源码 + include + portable，"kernel source/header files and kernel ports only"）、`FreeRTOS/FreeRTOS` 的 `FreeRTOS/` 目录（Source/Demo/Test/License，无 HAL）；`FreeRTOS/FreeRTOS-Plus-IO` 仓库与 freertos.org 对应页均 404 → 标 `NOT VERIFIED`。
- 文档结构：资料来源（区分"已抓取核实"与"背景常识未核实"）、ChibiOS/HAL 摘要、FreeRTOS 生态摘要、15 维对比总表、差距清单 G1–G12、可借鉴/不照搬、决策点 Q1–Q6、参考链接。
- 建议（未实施）：G2 中断驱动 I/O 采用"最小 ISR"（搬字节/置标志，唤醒交内核机制；HAL 不反向依赖内核）；G3 超时显式化；G4 `Copy` 句柄收紧为独占（破坏性，需评估）；G1 `src/drivers/` 最小切片；G6 板级层。不照搬 ChibiOS 宏/全局静态对象/VMT 与把 OSAL 嵌进 HAL；不采用"外设全靠厂商 HAL"。
- 文档指针：STATUS §11 顶部、roadmap §8 追加行、handover 顶部、CHANGELOG；STATUS §12 第四十七轮。按用户 2026-12-22 规范（不得未经授权 push 主分支）本轮**只本地提交，未 push**。

### 第四十五轮（2026-12-22）—— 阶段 2 HAL `SpiDevice<u8>` + 软件片选（F405 实机 + QEMU mock 均通过）

- 用户 2026-12-22 重申「AI 开发任务工作流（8 步）」：本轮按它执行并把约定写入 `STATUS.md` 特别规定第 8 条与本文件顶部工作约定第 4 条。改动前确认：HEAD `9c18547`、工作区干净、`origin/main` 同哈希、`probe-rs list` 列出 J-Link。
- 单一功能范围：`.SpiDevice<u8>`（片选由 `OutputPin` 控制 + `transaction`）。新 `src/hal/spi.rs`：`CsSpiDevice<B, CS, D>`（`B: SpiBus<u8>`、`CS: OutputPin<Error = B::Error>`、`D: DelayNs`），`new` 低有效 / `active_high`；`transaction` = 选中 CS → 依次 `Read/Write/Transfer/TransferInPlace`（`DelayNs(ns)` 交 `D`）→ `flush` → 释放 CS；**出错也释放 CS、总线错误优先**；`CsStats{transactions, cs_asserts, cs_deasserts}`。
- `src/hal/stm32f4.rs`：`spi_device(bus, cs_pin) -> Option<SpiDeviceCs>`（`GpioPin::output(cs_pin, true)` + `DwtDelay`；`SpiDeviceCs = CsSpiDevice<Spi, GpioPin, DwtDelay>`）；`src/hal/mock.rs`：`MockPin` 错误类型统一 `HalError` + `history()`（最近 8 次输出电平）；`src/hal/mod.rs` 导出 `spi` 模块 / `CsSpiDevice` / `CsStats` / `SpiOperation`；`run.sh --check` 的 HAL 纯度 grep 加入 `src/hal/spi.rs`。
- 断言（扩展既有两项，计数不变）：`hal.mock_traits` → `spidev=true`（`[Write, DelayNs(1500), Transfer, TransferInPlace]`：rx=`[0xAB,0xCD]`、`MockDelay.total_ns=1500`、`flushes=1`、`last_write=[0x11,0x22]`、统计 1/1/1、CS 历史 `[false,true]`；`fail_next` → `Err(HalError::Bus)` 且历史 `[false,true,false,true]`、`cs_deasserts=2`；`active_high` 历史 `[true,false]`）；`m7.hal_stm32f4` → `spidev=true`（SPI1 `/16` 5.25 MHz + PA4 片选，事务 `Ok`、统计 1/1/1、事务后 PA4 ODR 高）。
- 实测：**F405 release 49/49 全部通过**（`docs/evidence/f405-release-selftest-49-spidev-2026-12-22.log`，`[diag] hal_mock … spidev=true … ok=true`、`[diag] hal_stm32f4 … spidev=true … ok=true`）；QEMU ARM `./run.sh --check --selftest` 41/41（首次 40/41 为 `sched.delay_accuracy` late，KI-035 归档类，`hal.mock_traits` 通过；失败行 superseded）；RISC-V 32/32；`./run.sh --check` 输出两条 OK。
- 文档：STATUS 特别规定 8、§1、§3/§4、§5.1、§8/§9/§11/§12（第四十六轮）；roadmap M10 勾选 + §8；hardware-validation §3.5；本文件；handover；CHANGELOG；results.jsonl 旧行 superseded。

### 第四十四轮（2026-12-21）—— `user/my_led.rs` 用 HAL 重写（F405 实机烧录运行）

- 改动仅 `user/my_led.rs`（+ `user/README.md`）：引脚声明 PB12(LED1)/PB13(LED2)/PD8(BUTTON) 与任务名/栈/优先级不变；任务循环改为泛型 `blink_loop<P: OutputPin + StatefulOutputPin>`（`toggle()`）与 `button_loop<P: InputPin>`（`is_low()`）；`hal_driver` 模块按编译期选择 `hal::stm32f4::GpioPin`（实机）/`hal::mock::MockPin`（其它启用 hal 的平台）/旧 `platform::gpio`（未启用 hal，如 RISC-V `--app`）。
- 验证：F405 `./scripts/hw.sh --chip f405 --app --speed 1000` → 烧录并运行（`ran`，日志 `docs/evidence/f405-app-hal-my-led-2026-12-21.log`，启动横幅 + 用户代码目录）；QEMU ARM `./run.sh --app --timeout 3` 运行（HAL mock 路径，无崩溃）；F405 / QEMU ARM / RISC-V 三个 app 构建均通过。LED 闪烁与按键为肉眼可见现象，自动化只证"已烧录并运行"。
- STATUS §5.1 新增应用行、§8、§12 第四十五轮；results.jsonl 自动记录 `f405 release app ran`（commit 9db246a）。

### 第四十三轮（2026-12-21）—— 阶段 2 **HAL 门面接入**（`src/hal/`；QEMU ARM 41/41；实机待探针）

- 用户指示：**先接入 HAL**（阶段 2 选型 A）。本轮做到"接入 + 门面/绑定/mock + 断言 + 纯度检查"，未做 `SpiDevice`/中断/DMA 方向/`src/drivers/`。
- 依赖：`embedded-hal = { version = "1.0.0", optional = true }`，feature `hal = ["dep:embedded-hal"]`，并加入默认 feature；`scripts/hw.sh` 实机构建统一带 `hal`。
- `src/hal/`：`mod.rs`（重导出 + 统一错误 `HalError`（`Busy/Timeout/NoAck/Bus/Config/Unsupported`，同时实现 `digital::Error`/`spi::Error`/`i2c::Error`/`serial::Error`）+ 泛型辅助 `spi_transfer_and_flush<B: SpiBus<u8>>`）；`serial.rs`（**自研** `Read/Write` 等：`embedded-hal` 1.0 已移除 serial 模块，环境无 `embedded-io`）；`dma.rs`（`MemCopy::copy_words`）；`irq.rs`（`Controller`：enable/disable/is_enabled/set_pending/clear_pending/is_pending）；`mock.rs`（`MockPin`/`MockSpiBus` 回环+`fail_next` 故障注入/`MockI2c` 地址 0x50 假从设备/`MockUart` 环回/`MockDelay`/`MockDma`/`MockIrq`）；`stm32f4.rs`（仅 ARM+F405/F407：`GpioPin`、`Spi`（`SpiBus<u8>`）、`I2c`（`transaction` 自 M2-03 起把相邻 `Write→Read` 合并为 repeated START）、`Serial`、`DwtDelay`、`DmaMem2Mem`（CCM 缓冲 → `Config` 错误）、`Nvic`）。
- 新断言：**`hal.mock_traits`**（`#[cfg(feature="hal")]`：SPI 回环/故障注入、I2C 写读 + NoAck 映射、串口环回、GPIO 翻转/输入、`DelayNs` 路由（`delay_us(250)+delay_ms(2)` → `total_ns=2_250_000`）、DMA/IRQ 读回）；**`m7.hal_stm32f4`**（`hal`+ARM+F405/F407：PB0 输出读回、PB1 上拉输入、USART1 写 4 字节+flush+BRR=729+未短接读超时、SPI1 4 字节+`clock_hz==5_250_000`、I2C1 `ccr==210`+trait `write(0x3C)`→`NoAck`、`DwtDelay` 1 ms≈168000 周期（±10%）、DMA2 4 字拷贝、NVIC IRQ37 读回）。
- **实测**：QEMU ARM `./run.sh --check --selftest` → **41/41**（`[diag] hal_mock spi=true i2c=true uart=true gpio=true delay=true dma_irq=true delay_ns=2250000 ok=true`；首次 40/41 是 mock I2C 写计数断言写错——`write_read` 也计一次写，期望应为 2，已修并把失败行标 superseded）；RISC-V `./run.sh --arch riscv --selftest` → **32/32**（`hal` 不参与 RISC-V 构建）；`./run.sh --check` → `OK: kernel 无架构/平台依赖` + `OK: arch/kernel 不依赖 HAL；HAL 门面与 mock 无寄存器/架构依赖`。F405 release（`platform-stm32f405,selftest,hal`）编译链接通过。
- **实机未跑**：`probe-rs list` → `No debug probes were found`（J-Link 未枚举/板子未接），`hw.sh --chip f405 --selftest` 烧录失败。接通后跑一次即可拿 `m7.hal_stm32f4`（预期断言总数 49）。
- **实机验证（2026-12-21 02:13，用户接回 J-Link 后）**：`probe-rs list` 列出 `1366:0101:000000123456`；`probe-rs download` 首次报 `Target device did not respond` → `probe-rs reset --chip STM32F405RG` 后正常。`./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 45` → release **49/49 全部通过**：`[diag] hal_stm32f4 gpio=true serial=true spi=true i2c=true delay=true(dt=168029) dma=true nvic=true ok=true`、`[diag] hal_mock … ok=true`、`[diag] iwdg boot=after_reset … ok=true`；日志 `docs/evidence/f405-release-selftest-49-hal-2026-12-21.log`。
- QEMU ARM 复跑（`selftest.rs` 改动后）：41/41；其间两次 40/41（`m7.per_task_stack_guard` 等）为 **KI-035 归档类 QEMU 偶发**（`hal.mock_traits` 每次通过），按约定不修，失败行标 superseded。
- 实机调试修正（均为**自测断言**错误，驱动/门面代码未改）：① NVIC 段原为"先 enable 再 set_pending"→ IRQ 37 无 handler，进入 cortex-m-rt `DefaultHandler` 自旋（日志停在 `m7.dma_mem2mem` 后）；改为禁用态挂起→清除→使能读回→禁用；② SPI 段 `Config::mode0(3)` 是 `div_log2=3` → /8 → 10.5 MHz，期望 /16 应传 `mode0(4)`。调试期 FAIL 行与 47/47 旧行已在 results.jsonl 标 superseded（47 日志仍作 H10/H11 证据）。
- 下一步：HAL 补全（`SpiDevice` 片选、USART RXNE 中断/DMA 方向、`src/drivers/`、`user/` 外设自检示例）。

### 第四十二轮（2026-12-20）—— 阶段 1 **H10 IWDG + H11 复位原因完成**（F405 release 实机全部断言通过）；**阶段 1 H1–H11 全部完成**；实测纠正 `RCC_CSR.RMVF = bit24`

- 新 `src/platform/stm32f4/iwdg.rs`：IWDG 基址 `0x40003000`（KR/PR/RLR/SR）；`Prescaler::{Div4..Div256}`（code 0..6）、`LSI_HZ=32_000`、`timeout_ms(pr,reload)`；`start(pr,reload) -> Result<(), IwdgError>`（`KR=0xCCCC` 启动 → `KR=0x5555` 解锁 → 写 PR/RLR → 等 `SR.PVU/RVU=0` → `KR=0xAAAA` 重载）；`reload()`（0xAAAA）、`status()/reload_value()/prescaler_code()`。
- H11：`RCC_CSR=0x40023874`；`ResetCause::{IndependentWatchdog,WindowWatchdog,Software,LowPower,BrownOut,Pin,PowerOn,Unknown}`；`reset_flags()`（`& 0xFE00_0000`）、`reset_cause()`（优先级 IWDG>WWDG>SFT>LPWR>BOR>PIN>POR）、`clear_reset_flags() -> bool`（写 `CSR_RMVF` 后短自旋再读 `reset_flags()==0`）、`raw_csr()`、`software_reset() -> !`（`SCB_AIRCR=0x05FA_0004`，**未烧录验证 → NOT VERIFIED**）。
- **实测发现（重要）**：STM32F4 的 `RCC_CSR.RMVF` 实际在 **bit24（`0x0100_0000`）**，不是常见参考资料的 bit2。候选位探测：写 bit2/8/16 后 `RCC_CSR` 仍为 `0x3E00_0000`（标志清不掉），写 bit24 后读回 `0x0000_0000`。代码按 bit24 实现；此前一次 46/47 即因按 bit2 写导致 `flags_after` 非零。调试用候选位探测函数已删除，只保留 `raw_csr()` 诊断。
- 新断言 `m7.iwdg_reset_and_cause`（仅 `platform-stm32f405`，位于 `check_dma_mem2mem` 之后）：`#[unsafe(link_section = ".uninit")] static IWDG_MARKER: AtomicU32`（魔数 `0x4957_4447`）跨复位保留。**一次自测 = 两次启动**：第一次（marker≠魔数）写魔数 → `iwdg::start(Div32, 100)`（约 101 ms）→ 读回 RLR/PR/SR → 用 DWT 忙等喂狗 5 次、每次约 40 ms（总约 200 ms > 超时，`reload()` 无效早就复位）→ `[diag] iwdg boot=first …` → 停止喂狗自旋 → IWDG 超时把芯片复位（本次不打印结论）；第二次（marker==魔数）断言 `reset_cause()==IndependentWatchdog` 且 `IWDGRSTF`(bit29) 置位 → 清魔数、`clear_reset_flags()` → 读回 0 → 其余断言照常 → 结论行通过。**注意：此后每次 `hw.sh --selftest` 都会经历「boot1 部分日志 → 复位 → boot2 完整结论」两段，属正常；`--timeout` 建议 40。**
- **F405 实机（一次）**：`./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 40 --log docs/evidence/f405-release-selftest-47-iwdg-2026-12-20.log` → `[diag] iwdg boot=after_reset cause=IndependentWatchdog csr_flags=0x34000000 cause_ok=true flags_after=0x00000000 flags_cleared=true ok=true`，结论行全部通过（46 条原有 + `m7.iwdg_reset_and_cause`）。`csr_flags=0x34000000` = PIN|SFT|IWDG 累积（更早调试轮次见过 `0x3e000000` 含 BOR/POR）。QEMU 仅 `cargo build --features selftest` 与 F405 release 编译检查通过（用户指示不频繁跑 QEMU）。
- 边界（`NOT VERIFIED`）：`software_reset()` 软复位、I2C `write/read` 数据、UART/SPI 环回自收（需跳线）、USART/SPI+DMA 外设方向；F405 的 debug 自测/`--neg`/`--app` 未跑。
- 文档：STATUS §5.1（H10/H11 ✅ 行、release 行）、§8、§9、§11（阶段 1 完成 → 下一步可选补测 / HAL 阶段）、§12；roadmap §8.5 勾 H10/H11 + §8 行；hardware-validation §3.5；results.jsonl（调试期 FAIL/46/47 旧记录标 superseded）；handover、CHANGELOG。**下一步：可选补测（需接线/器件）→ 阶段 2 HAL 抽象层（选型 A）。**

### 第四十一轮（2026-12-20）—— 阶段 1 **H9 DMA 完成**（DMA2 内存到内存，F405 **46/46**）；H6 环回改为可选 feature（PA9–PA10 短接失效）

- 新 `src/platform/stm32f4/dma.rs`：`Controller::{Dma1,Dma2}`（DMA1 0x40026000 / DMA2 0x40026400；RCC_AHB1ENR bit21/22）；`Stream::new(ctrl, 0..=7)`；标志位组 6 位（FE/DME/TE/HT/TC；stream 0–3 在 LISR/LIFCR，4–7 在 HISR/HIFCR）；`configure(dir, pinc, minc, items, par, m0ar, channel)`（32 位 PSIZE/MSIZE、PL 高、TCIE、FCR=0 直接模式）；`enable/disable/clear_flags/flags/wait_done(spin)`；`mem_copy_words(stream,src,dst,words)` —— **只有 DMA2 支持 MEM2MEM**（DIR=10、PAR=源、M0AR=目的），DMA1 请求返回 `Err(Config)`；`in_ccm(addr)` 诊断（CCM 不可 DMA）。
- 新断言 `m7.dma_mem2mem`（F4）：`[diag] dma in_sram=true copy_ok=true equal=true ndtr=0 en_off=true dma1_rejected=true cr=0x00025690 par=0x2001b40c m0ar=0x2001b3ec ok=true`。测试缓冲 `static mut DMA_SRC/DMA_DST: [u32; 8]` 放 SRAM；**16 字时 F405 SRAM 溢出 28 B**（128 KiB 已接近用满）→ 取 8 字。临时发现 Rust 2024 `static_mut_refs`：用 `&raw const` 取地址。
- **H6 状态变化**：本轮前两次实跑 `m7.uart_loopback` 失败（`sent=4 recv=0 sr=0x00c0`），同一固件在 19:32 / 22:33 曾 4/4 通过 → 判断为**断电重插后 PA9–PA10 跳线不再短接**（不是代码回归）。处理：断言拆为 `m7.uart_config`（始终编译：BRR/有效波特率/CR1/发送 4 字节/TC/无错误）与 `m7.uart_loopback`（仅在 feature `uart-loopback-wired` 下编译；`hw.sh --uart-loopback` 打开，需重新短接）。Cargo feature `uart-loopback-wired`（与 `spi-loopback-wired` 对称）；`hw.sh` 加 `--uart-loopback`。
- 清理：编辑 selftest 时误留一份旧的 H7/H6 实现导致 `check_spi` 重复定义 → 已删除重复块（`check_spi`/`check_uart`/`check_i2c`/`check_dma_mem2mem` 各一份）。
- **F405 实机（一次）**：`./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 30` → **46/46**（`docs/evidence/f405-release-selftest-46-dma-2026-12-20.log`）。QEMU：仅 `cargo build --features selftest` 编译检查通过（用户指示不频繁跑 QEMU）。
- 边界：DMA 外设方向（USART/SPI + DMA）已备 `configure` 但**未接入/未验证** → `NOT VERIFIED`；H7 自收、H8 write/read、H6 自收均待接线/器件。
- 文档：STATUS §5.1（H9 ✅ 行、H6 行更新、46/46、§11 改 H10 IWDG）、roadmap §8.5 勾 H9 + §8 行、hardware-validation §3.5、results.jsonl（旧 F405 selftest 标 superseded）、handover、CHANGELOG。**下一步 H10 IWDG → H11 复位原因。**

### 第四十轮（2026-12-20）—— 阶段 1 **H8 I2C 完成**：`src/platform/stm32f4/i2c.rs` + 无器件探测路径实机 **45/45**

- 用户指示：**QEMU 不用频繁测试**（本轮只做编译检查，不跑 QEMU 自测）；**I2C 上无设备**（只验真实可达路径）。
- 新 `src/platform/stm32f4/i2c.rs`：`Instance::{I2c1,I2c2,I2c3}`（全在 APB1 42 MHz）；`timing(pclk1,speed)`：100 kHz → `CCR=pclk1/200000=210`、`TRISE=pclk1_MHz+1=43`；400 kHz → `CCR=350..`（42 MHz → 35）、`TRISE=MHz*300/1000+1=13`；`init(inst,scl,sda,speed)`：AF4 开漏 + 内部上拉 → 开 RCC(APB1ENR bit21/22/23) → SWRST → `CR2.FREQ=42` → `CCR` → `TRISE` → `CR1=PE|ACK`；`probe(addr7) -> Probe::{Ack,NoAck,Timeout,BusError}`（等 BUSY=0 → START → SB → 写 `addr<<1` → ADDR(Ack) / AF(NoAck) → 清 AF + STOP → BUSY 清零 → 清 STOPF）；`write(addr7,&[u8])`、`read(addr7,&mut[u8])`（标准流程；未接器件，未实测）；读回 `cr1/cr2/ccr/trise/sr1/sr2`。
- 新断言 `m7.i2c_bus_probe`（F4 平台）：`timing_ok=true`；`cr1=0x0401(PE|ACK) cr2=0x002A(FREQ=42) ccr=210 trise=43`；`scl_high=true sda_high=true`（PB6/PB7 空闲高，上拉与总线有效）；`probe_3c=NoAck`（START→地址→无器件→AF→清 AF+STOP）；`sr1=0x0000 sr2=0x0000`（BUSY/MSL 清零、无残留 AF/BERR/ARLO/OVR）。
- **F405 实机（一次）**：`./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 30` → **45/45**（`docs/evidence/f405-release-selftest-45-i2c-2026-12-20.log`）。QEMU：仅 `cargo build --features selftest` 编译检查通过（用户要求不频繁跑 QEMU）。
- 边界：`write/read` 数据收发 **NOT VERIFIED**（无器件）；H7 自收 `m7.spi_loopback` 仍需 PA7–PA6 短接（未验）。
- 文档：STATUS §5.1 H8 行 + 45/45 + §11 改 H9 DMA；roadmap §8.5 勾 H8 + §8 行；hardware-validation §3.5；results.jsonl（旧 F405 selftest 标 superseded）；handover、CHANGELOG。**下一步 H9 DMA（DMA1/DMA2 流与通道、SRAM 缓冲）→ H10 IWDG → H11 复位原因。**

### 第三十九轮（最新，2026-12-20）—— J-Link 恢复后补跑 **H7 SPI 实机**：F405 **44/44**（发送通路已验证，自收需 PA7–PA6 短接）

- 用户 22:18 重插 J-Link → `probe-rs list` 正常（`1366:0101:000000123456`）。首次带 `m7.spi_loopback` 强判的运行 **43/44**：`[diag] spi cr1=0xc35c br=3 clock_hz=5250000 sent=0 got=0x00… sr=0x0002` → **BIDIMODE/BIDIOE（单线双向输出）下 STM32F4 不装载 RDR**，不能当内部自环用（`cr1=0xC35C` 说明 BIDIMODE|BIDIOE 已置位但不产生接收）。
- 改为全双工主机后：`sent=4`（发送通路 OK）、`got=0x00,0x00,0x00,0x00`（**MISO 悬空读 0** → PA7/PA6 未短接，不能判硬件错）。
- 断言按"是否接线"拆分：`m7.spi_config`（无需接线：CR1 读回 `MSTR|SPE|SSM|SSI`+BR、`clock_hz == pclk2/16`、4 字节发送完成、BSY 归零、无 OVR/MODF/FRE）**始终编译**；`m7.spi_loopback`（收到==发出）只在 `Cargo.toml` feature **`spi-loopback-wired`** 下编译，由 `hw.sh --spi-loopback` 打开（需外部短接 PA7–PA6）。
- **F405 实机（一次）**：`./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 30` → **44/44**（`[diag] spi … wired=false ok=true`；日志 `docs/evidence/f405-release-selftest-44-spi-2026-12-20.log`）。
- 推送：网络恢复，`865081e`（H7 源码）/`1bf5c5c`+`d41508f`（AUTOGEN/roadmap lint）已推上 `main`。
- 文档：STATUS §5.1 H7 行（✅ 发送通路 / 自收 NOT VERIFIED）、release 44/44、§9/§11（下一阶段 H8 I2C；可选补测 PA7–PA6）；roadmap §8.5 勾 H7 + §8 行；hardware-validation §3.5；results.jsonl（旧 F405 记录标 superseded）；handover、CHANGELOG。**下一步 H8 I2C（I2C1 PB6/PB7 AF4 开漏+上拉，PCLK1 42 MHz 算 CCR/TRISE）→ H9 DMA → H10 IWDG → H11 复位原因。**

### 第三十八轮（最新，2026-12-20）—— **H7 SPI 代码完成**（实机待补：断电后 J-Link 未枚举）；脚本全角字符拼接修复

- 用户「开始吧 刚才断电了」：先确认环境 —— `probe-rs list` → **`No debug probes were found`**（断电后 J-Link 不再枚举；`/dev/cu.usbmodem*` 也没有），因此**本轮无法烧录**，F405 实机证据留到 USB 恢复后补。
- 新 `src/platform/stm32f4/spi.rs`（H7）：`Instance::{Spi1,Spi2,Spi3}`（SPI1 0x40013000 APB2 / SPI2 0x40003800、SPI3 0x40003C00 APB1；RCC_APB2ENR bit12 / APB1ENR bit14,15）；`Config::mode0(div_log2)`、`mode0_loopback(div_log2)`；`init(inst,sck,miso,mosi,cfg)`：三脚 AF5 复用推挽 → 开时钟 → CR1=`BR<<3 | MSTR | SSM | SSI | SPE`（可选 CPOL/CPHA、`BIDIMODE|BIDIOE` 内部自环）；`transfer_byte`（等 TXE→写 DR→等 RXNE→读 DR；OVR/MODF/FRE/CRCERR → `SpiError::Hardware`；自旋上限 → `Timeout`）、`wait_idle`（BSY=0）、`cr1()/cr2()/sr()/clock_hz()`（分频从硬件读回重算；SPI1 /16 = 5.25 MHz）。
- 新断言 `m7.spi_loopback`（F405/F407）：CR1 读回 `MSTR|SPE|SSM|SSI|BIDIMODE|BIDIOE` 与 `BR` 字段、`clock_hz == pclk2/16`、内部自环发 4 收 4 (`0x55/0xAA/0x5A/0xA5`)、`SR` 无错误、`wait_idle` 成立。**F405 release 构建通过**（未烧录）。
- 脚本健壮性修复（真实 bug）：`run.sh`/`scripts/hw.sh`/`scripts/status.sh` 里 `$QEMU_BIN（arch=…）` 这类「变量紧跟中文全角括号」在 `LC_ALL=C`（本会话被执行环境注入，与中文注释冲突）下被 bash 3.2 当作变量名一部分 → `run.sh: line 157: QEMU_BIN（: unbound variable`，QEMU 自测直接失败。已把所有 `$VAR` 紧跟非 ASCII 字符处改为 `${VAR}`（run.sh 7 处、hw.sh 5 处、status.sh 9 处），`bash -n` 通过。这也解释了「之前能跑、这次不能」——环境 locale 变了，脚本本身对 locale 敏感。
- 回归（本轮做实）：QEMU ARM `./run.sh --check --selftest` → **40/40** + 内核纯度 OK；RISC-V → **32/32**。F405 实机：**待补**（探针不可见）。
- 文档：STATUS §5.1 加 H7 行（🟨 代码已落、实机 `NOT VERIFIED` + 探针原因）、§9/§12；roadmap §8.5 H7 行 + §8 行；本文件、handover。

### 第三十七轮（最新，2026-12-20）—— 阶段 1 **H6 UART 完成**：`src/platform/stm32f4/uart.rs`（USART1/2/3）+ F405 **PA9/PA10 短接环回 43/43**

- 用户告知 PA9/PA10 已短接（可做真实环回）。新 `src/platform/stm32f4/uart.rs`：`Instance::{Usart1,Usart2,Usart3}`（基址 0x40011000/0x40004400/0x40004800；APB2/APB1 时钟取自 `clock::info()`；NVIC 号 37/38/39）；`compute_brr = (pclk + baud/2)/baud`（OVER8=0，BRR=16×USARTDIV；校验 BRR∈[16,0xFFFF]）；`init(inst,tx,rx,baud)`：`gpio::init_alt(TX,7,PushPull,None)` + `init_alt(RX,7,..,Pull::Up)` → 开 RCC → 写 BRR → `CR1=UE|TE|RE` → 返回 `Uart`；轮询 API `write_byte/flush/try_read_byte/read_byte_timeout(spin_limit)/write`、`brr()/effective_baud()/cr1()/status()`；`enable_rx_irq()/disable_rx_irq()`（`CR1.RXNEIE` + NVIC 优先级 0x80）。
- 新断言 `m7.uart_loopback`（仅 `arch-armv7m + platform-stm32f405`）：USART1 @115200 8N1 → `brr=729(expect 729)`、`eff=115226 err_permille=0`、`cr1=0x200c`、逐字节发 4 收 4 `0x55 0xAA 0x5A 0xA5`、`tc_ok=true no_errors=true sr=0x00c0 ok=true`。
- 调参记录：首版"连发 4 字节再读"→ `sent=4 recv=0`（USART 单字节 RDR 无 FIFO → 第 2 个字节到就 ORE 溢出）；改为**逐字节发一个立刻读一个**后 4/4 一致。说明：RX 溢出是真实现象，固件侧以后要么中断/DMA 收、要么逐字节轮询。
- 证据：`docs/evidence/f405-release-selftest-43-uart-2026-12-20.log`（F405 release **43/43**，19:32）。回归：QEMU ARM **40/40**（新断言仅 F405 → 计数不变）、RISC-V **32/32**、F407 release 构建通过。
- 文档：STATUS §5.1（H6 ✅ 行 + 43/43 + §11 改 H7）、roadmap §8.5 勾 H6 + §8 行、hardware-validation §3.5、results.jsonl（旧 F405 selftest 记录标 superseded）、handover、CHANGELOG。**下一步 H7 SPI（SPI1 PA5/6/7 AF5；实机自环：PA7–PA6 短接或用 SPI 内部环回位）→ H8 I2C → H9 DMA → H10 IWDG → H11 复位原因。**

### 第三十六轮（最新，2026-12-20）—— 阶段 1 **H4 GPIO 复用 + H5 NVIC 完成**（F405 实机 **42/42**）；并发现/修复 **KI-036**（tickless 批量唤醒后节拍不恢复 → 时间慢一倍）

- **H4**：`src/platform/gpio.rs` 新增 `AltDrive{PushPull,OpenDrain}`、`init_alt(pin, af, drive, pull)`（MODER=10 复用、OTYPER、PUPDR、`AFR[0/1]`=moder+0x20+(p/8)*4）、`alt_config() -> Option<(mode, af, open_drain)>`、`pull_config()`；`af>15` 拒绝。
- **H5**：新 `src/arch/armv7m/nvic.rs`（`enable/disable/set_pending/clear_pending/is_enabled/is_pending/is_active/priority/set_priority`，`MAX_IRQ=240`，IPR 只写高 4 位）；`armv7m/mod.rs` 加 `pub mod nvic`。
- **新断言** `m7.gpio_alt_and_nvic`（仅 F405/F407）：读回 SPI1（PA5/6/7→AF5 推挽）、I2C1（PB6/7→AF4 开漏+上拉）、USART1（PA9/10→AF7 推挽）、非法 AF(16) 拒绝；NVIC 用 USART1 IRQ 37（未开外设时钟、不会误触发）：挂起→清→使能→`priority=0x80` 读回→禁用→恢复，全程不影响调度。
- **KI-036（🟩 FIXED）**：F405 168 MHz 下 H3 的 DWT 校准量到 **2×**（`calib_avg=335998` vs 168000，drift 也表现为节拍 ~500 Hz）。先怀疑校准方法（跨 32 拍窗口仍 2×），再读 `RVR=0x5207F`（336000 周期）定位：tickless 批量到期分支只补记拍数、没重装 SysTick，等空闲任务 `resume()` 才重装；批量唤醒后高优先级任务长期占 CPU 时空闲排不上 → 节拍长期按拉长周期走，`ticks()` 慢一倍。修复：批量分支 `publish_skipped`/`note_credited` 之后立刻 `cpu::tick_rearm()`（`resume()` 的重装保留，重复无害）。修复后 `calib_avg=167542`（-2‰）、`realtime` tick avg 167973 cy。
- **F405 实机（各一次）**：`--selftest` → **42/42**（`gpio_nvic … ok=true`、`clock … ok=true`；日志 `docs/evidence/f405-release-selftest-42-gpio-nvic-2026-12-20.log`）；`--realtime` → tick avg 167973 cy、drift +1008~+2347 ppm、ipc_wake 13.46 µs、单次切换估计 **5.51 µs**（`f405-realtime-168mhz-after-tickless-fix-2026-12-20.log`）。
- 回归：QEMU ARM **40/40**（QEMU 无周期计数器 → 不影响）、RISC-V **32/32**、F407 release 构建通过。
- 文档：STATUS §5.1（H4/H5 ✅ + 42/42 + realtime 行）、§11 下一阶段改 H6；roadmap §8.5 勾 H4/H5 + §8 行；hardware-validation §3.5；known-issues（KI-036 新条目 + §2 行 + §3 行）；handover；CHANGELOG。**下一步 H6 UART → H7 SPI → H8 I2C → H9 DMA → H10 IWDG → H11 复位原因。**

### 第三十五轮（最新，2026-12-20）—— 阶段 1 **H1/H2/H3 完成并实机验证**：F405 时钟树 HSE 8 MHz → PLL 168 MHz + 超时回退 + DWT 校准；release **41/41**

- 用户确认 **HSE = 8 MHz**。新 `src/platform/stm32f4/clock.rs`：`init_with_timeout(timeout)` 有界等待 `HSERDY`/`PLLRDY`/`SWS`；PLL：M=8、N=336、P=2、Q=7（PLLSRC=HSE）→ 168 MHz；AHB /1、APB1 /4=42 MHz、APB2 /2=84 MHz；`FLASH_ACR`=5 WS + 预取/ICEN/DCEN（先加 WS 再升频）；失败调 `enter_hsi_fallback()`（SW=HSI→关 PLL/HSE→FLASH 0WS→`HsiFallback` 16 MHz + 错误码）并返回 `ClockError::{HseTimeout,PllTimeout,SwitchTimeout}`。`info()` 从 `RCC_CFGR` 读回分频算总线频率；`registers()` 诊断读回；`selftest_fallback_probe()` 以 0 超时注入回退分支；`reset_flags()` 预留 H11。
- 平台接入：`stm32f4.rs::init()` 先 `clock::init()`，`CORE_CLOCK_HZ` = 168 MHz（标称），新增 `core_clock_hz()`（运行期真实值，回退时 16 MHz）；SysTick reload 按实际 SYSCLK 计算（168000000/1000-1 = 167999）；`platform::core_clock_hz()` 代理到各平台（QEMU/H743 返回常量）；`realtime.rs` 改用它；`ARCH_DESCRIPTION` 改为 "HSE 8 MHz -> PLL 168 MHz"。
- 新断言 `m7.clock_tree_hse_pll`（仅 F405/F407 平台；QEMU ARM 计数不变仍 40/40、RISC-V 32/32）。判据：`source==HsePll && sysclk==168M`、`RCC_CR.HSERDY/PLLRDY`、`SWS=PLL`、`FLASH_ACR.LATENCY=5`、总线 168/42/84、`fallback_ok`、`restored`、DWT 跨 4 拍边界实测均值 ±2%。
- **F405 实机（每项一次）**：`./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 30` → **41/41**（`[diag] clock src=HsePll sysclk=168000000 h=168000000 p1=42000000 p2=84000000 hserdy=true pllrdy=true sws_pll=true latency=5 cr=0x03037f83 pllcfgr=0x07405408 cfgr=0x0000940a acr=0x00000705 fallback_ok=true restored=true calib_total=672006 calib_avg=168001 nominal=168000 dev_permille=0 ok=true`；`tick_load max=4460 budget=168000 overruns=0`；日志 `docs/evidence/f405-release-selftest-41-clock-2026-12-20.log`）。首版校准错误（从任意相位只量 1 拍 → 150435 vs 168000 少 10.4%）→ 改为跨 4 个节拍边界取样平均。`--realtime --speed 1000 --timeout 20` → tick avg 167973 cy（-27）、spread 37 cy（220 ns）、drift +1015/+2945/+1015 ppm（HSE 晶振容差）、ipc_wake 13.5 µs、yield 往返 11.2 µs、单次切换估计 5.6 µs（`f405-realtime-168mhz-2026-12-20.log`）。
- 回归：QEMU ARM 40/40（内核纯度 OK）、RISC-V **32/32**（修复插入断言时 cfg 归属导致的 RISC-V 编译错：`check_tick_load` 仍在 `arch-armv7m` 下，`check_clock_tree` 在 `all(arch-armv7m, f405|f407)` 下）、F407/H743 release 构建通过。
- 文档：STATUS §5.1（H1/H2/H3 ✅ 行 + 41/41 + realtime）、§11 下一阶段改 H4/H5…；roadmap §8.5 勾 H1–H3 + §8 行；hardware-validation §3.5 行；results.jsonl 自动记录（旧 F405 40/40 标 superseded）；本文件、handover。**下一步 H4（GPIO AF 复用）→ H5（NVIC）→ H6–H11。**

### 第三十四轮（最新，2026-12-20）—— 阶段 1 起步：新增 `platform-stm32f405`（共享 `stm32f4` 平台）+ F405 实机基线 **40/40**

- 用户 18:26 告知当前板为 **STM32F405**（F407 已拆除）；SWD 实测 CPUID `0x410FC241`、IDCODE `0x10076413`(DEV_ID 0x413)、RCC_CR `0x1F2E`（HSI 16 MHz，HSE 未开）。型号丝印与 HSE 频率用户未答，按 F405xG（1 MB Flash）与 `STM32F405RG` 处理（probe-rs chip 名）。
- 代码：`src/platform/stm32f4.rs`（原 stm32f407 实现参数化：`FLASH_MPU_BYTES=1 MiB`/`ARCH_DESCRIPTION` 等按 feature 区分）；`stm32f407.rs`、`stm32f405.rs` 变薄 `pub use`；`link/stm32f405/memory.x`（FLASH 1024K / RAM 128K / CCM 64K，与 F407 唯一差异 Flash）；`Cargo.toml` `platform-stm32f405 = ["arch-armv7m"]`；`build.rs` 分支；`platform/mod.rs` 互斥检查 + `pub mod stm32f4`；`lib.rs`/`console.rs`/`rtt.rs`/`selftest.rs` 的 `any(...)` 列表与 `.ccmram` 属性加 F405；`scripts/hw.sh` 支持 `--chip f405`（PROBE_CHIP=STM32F405RG、PLATFORM_FEATURE=platform-stm32f405，`CHIP` 默认可用 `KESTREL_CHIP` 覆盖，默认仍 f407）。
- 验证（各一次）：`./scripts/hw.sh --chip f405 --selftest --speed 1000 --timeout 30` → **release 40/40** 实机通过（`docs/evidence/f405-release-selftest-40-2026-12-20.log`，18:47，HSI 16 MHz 未切 PLL）；F407 release 构建通过（共享重构无回归）；`./run.sh --check --selftest` ARM QEMU 40/40。F405 的 debug/负向/实时性/`--app` 仍 `NOT VERIFIED`。
- 文档：STATUS 新增 §5.1（F405 行）、§9/§10 更新；hardware-validation §3.5 更新；roadmap §8 行；handover。**H1（时钟树 HSE→PLL→168 MHz）是下一步**，需要用户确认 F405 板载 HSE 频率（假设 8 MHz；F405 范围 4–26 MHz）。

### 第三十三轮（最新，2026-12-20）—— H743 实机 P0 复测完成（各一次）：release/debug **40/40**、`--neg usage-fault` 通过、`--realtime` 首次实测；**KI-031 → 🟩 FIXED**

- 条件：用户 17:0x 拆除 F407、接入 H743（板载 25 MHz HSE + 32.768 kHz LSE；仍 HSI 64 MHz）。被测源码 commit `cc26aef`（仅文档变更自 3ceb818，行为等价）；证据日志经 `--log` 落盘，`hw.sh` 自动 `status.sh --record` 四条记录。
- `./scripts/hw.sh --chip h743 --selftest --speed 1000 --timeout 30` → **40/40**（`docs/evidence/h743-release-selftest-40-2026-12-20.log`）。
- `--debug --selftest` → **40/40**；`tick_load measured=true samples=101 last=5875 max=10714 budget=64000 overruns=0 ok=true`；`task_guard lower=0x240213d0 rasr=0x10080009`、`unpriv_app … ok=true`、`task_terminate … ok=true`、`fpu_frame_saves=14`（`h743-debug-selftest-40-2026-12-20.log`）。
- `--neg usage-fault --timeout 15` → 实机通过：`FAIL-FAST: UsageFault…`、`CFSR=0x00010000`、`HFSR=0x0`、`MMFAR/BFAR 不可用（VALID=0）`（`h743-neg-usage-fault-2026-12-20.log`）。
- `--realtime --timeout 20`（首次 H743 数据，HSI 64 MHz 空载）：`tick_interval n=200 min=63953 avg=63975 max=63986 cy spread=33cy(515ns)`（标称 64000 cy）；`drift dt=1000 偏差=+7403/+7016/+7015 ppm`（相对 CPU 时钟，HSI RC ±1% 未校准，不是调度抖动）；`ipc_wake n=200 min=5778 avg=5811 max=7992 cy (90.8/124.9 µs)`；`yield_round_trip avg=4347cy(67.9µs)`，单次切换估计 avg 2173cy(33.95µs) max 3373cy(52.7µs)（`h743-realtime-2026-12-20.log`）。
- **KI-031 → 🟩 FIXED**（F407 + H743 debug 均实机 40/40）；known-issues：从 §1 表移入 §2 🟩、明细「本条现状」改写、§3 追加第三十三轮行。
- 文档：`STATUS.md` §2/§6/§7/§8/§10/§11/§12；`docs/hardware-validation.md` §3 四行结果 + §4 边界 + §5 待补（H743 `--app`、HSE/PLL 时钟仍未做）；`docs/development-roadmap.md` §8；`CHANGELOG.md` Fixed；本文件与 handover。无代码改动。
- 待办：F407 已拆除 → M9（F407 168 MHz PLL + HAL SPI/I2C/UART）需等 F407 接回；H743 可做 `--app`、HSE/PLL（25 MHz）后续。

### 第三十二轮（最新，2026-12-20）—— 用户告知：H743 已接入，板载 25 MHz HSE + 32.768 kHz LSE（只写入文档，未跑测试）

- **新硬件事实**：用户 2026-12-20 17:04 告知「我现在接入了 h743 25m 和 32.768k晶振」→ **STM32H743 板已接入**（可做 P0 复测）；H743 板载晶振：**25 MHz = HSE（系统时钟源）**、**32.768 kHz = LSE（RTC 低速）**。H743 当前仍 HSI 64 MHz、未切 PLL。
- 文档：`docs/hardware-validation.md` §1 H743 晶振/时钟行 + §3 待复测行改为「板子已于 2026-12-20 17:04 接回」；`STATUS.md` §6 H743 时钟行、§10 阻塞表改为「已接入、K13 后未复测」；`docs/development-roadmap.md` M9 增加 H743 时钟后续项（25 MHz HSE/32.768 kHz LSE，PLL 方案待 F407 M9 后立项，不在此轮改 `src/platform/stm32h743.rs`）与 §8 进度行。
- **下一步（等用户确认执行）**：P0 H743 复测，每次只跑一次：`./scripts/hw.sh --chip h743 --selftest --speed 1000`（K13 后应为 40/40）→ `--debug --selftest` → `--neg usage-fault` →（可选）`--realtime`；结果日志入 `docs/evidence/`，更新 `hardware-validation.md` §3、`STATUS.md` §6（KI-031 可转 🟩 若 debug 通过）。注意 F407 与 H743 共用 J-Link；跑 H743 用 `--chip h743`（probe 芯片名 STM32H743ZI）。
- 未构建、未烧录、未跑测试。

### 第三十一轮（最新，2026-12-20）—— SSOT 第二步（自动同步机制）+ 目录清理

- **`scripts/status.sh`**（已实测）：`--check`（默认）四项门禁——AUTOGEN 快照新鲜度（快照后仅 docs/脚本提交放行，涉 `src/Cargo/build.rs/user/link*` 要求 `--write`）、当前文档不得写死测试数量（启发式：N/N 且同行含 自测/断言/通过/passed；历史行带「当时/历史」放行；排除进度日志行）、README/STATUS/testing/roadmap/hardware-validation 的相对链接 + STATUS 引用的 `docs/evidence/...` 存在（支持通配）、`docs/evidence/results.jsonl` 每条数字结果（commit + N/N）能在 STATUS.md 找到。`--write` 重写 AUTOGEN（时间/分支/HEAD/版本/最近结果一览）；`--record k=v` 追加 JSONL 并自动刷新 AUTOGEN；`--aggregate`/`--candidates`/`--strict`。
- **脚本挂钩**：`run.sh`（QEMU 自测/负向/实时性）与 `scripts/hw.sh`（实机 selftest/neg/realtime/app）每次判定后自动 `scripts/status.sh --record`（`KESTREL_NO_RECORD=1` 关闭）；实跑 `./run.sh --check --selftest` → 通过并自动记录 `{"platform":"qemu-arm","build":"debug","mode":"selftest","result":"40/40","commit":"e0c2e3a",...}`，`status.sh --check` 通过。
- **CI**：新增工作流模板 `ci/github-actions.yml`（push main/PR：`status.sh --check` → ARM `run.sh --check --selftest` → RISC-V `run.sh --arch riscv --selftest` 各一次；`KESTREL_NO_RECORD=1`）。**放在 `ci/` 而非 `.github/workflows/`**：当前 PAT 无 `workflow` scope，GitHub 直接拒绝推送 workflow 文件（实测 `remote rejected … refusing to allow a Personal Access Token to create or update workflow`）；启用方式见 `docs/testing.md` §6。**未在 GitHub Actions 实跑**。
- **清理目录**：`docs/m4-log/`、`docs/m5-m6-log.md`、`docs/m7-protection-log.md`、`docs/m7-sync-log.md` → `docs/logs/…`（全局更新引用 17 个文件）；根目录 stray `f407-neg-usage-fault.log` → `docs/evidence/f407-neg-usage-fault-early-2026-12-20.log`；删除 `.DS_Store`；修 README 两处陈旧数字（旧已知问题摘要 22/25、文件树 37/32）、roadmap §3 写死计数、testing.md「39/40 条断言」、architecture.md 历史行加「当时」、`scripts/hw.sh` 注释不再写死数量；全库 markdown 相对链接检查 0 失效（修 `docs/how-rtos-works.md` 指向 `src/bin/arm.rs`、m4-log 两处相对路径）。
- 文档更新：`docs/testing.md` §6 改为「已实现」并写用法；STATUS 文档职责表加 `scripts/status.sh`/`results.jsonl`/CI；本文件与 handover。未改内核代码。

### 第三十轮（最新，2026-12-20）—— 建立 SSOT 统一权威状态入口（第一步：文档/目录治理；**无内核代码改动，未跑测试**）

- 用户要求：建立单一事实来源（SSOT）——`STATUS.md` 唯一权威状态入口；`README.md` 只做介绍+入口；`CHANGELOG.md` 正式版本变更；`docs/development-roadmap.md` 未来计划；`docs/known-issues.md` 缺陷；`docs/testing.md` 测试规范；`docs/hardware-validation.md` 实机证据；`scripts/hw.sh`。分两步：第一步建权威入口（本步），第二步自动同步机制（计划）。
- **STATUS.md 重写为固定 12 节**：1 版本/分支/Commit、2 开发阶段、3 ARM QEMU、4 RISC-V QEMU、5 F407 实机、6 H743 实机、7 Debug/Release、8 已完成模块、9 正在开发、10 已知阻塞、11 下一阶段目标、12 最近更新；顶部有 7 条特别规定（NOT VERIFIED、历史≠当前、QEMU≠实机、数量绑定 commit、不重复维护统计、硬件优先约定、AUTOGEN 区）；每行带 `commit` 列（F407 实机证据=3ceb818；QEMU=3ceb818/仅文档后续）与证据路径；附文档职责表与更新流程。
- **新增** `CHANGELOG.md`（`[Unreleased]` 累积；无 tag 未发布）、`docs/testing.md`（测试层次/命令/一次一测纪律/证据命名/验收标准/更新 STATUS 流程/§6 第二步自动化计划）、`docs/hardware-validation.md`（F407/H743 硬件事实与证据索引、实机边界、待补证据）。
- **更名** `docs/flight-controller-roadmap.md` → `docs/development-roadmap.md`（只留未来计划；§1 当前基线改指针；原 P0–P5 大纲与 HAL 方案迁入 §9；旧路径留指针 stub）。
- **移动** 实机脚本：`hw.sh`（真实逻辑）→ `scripts/hw.sh`（`cd "$(dirname "$0")/.."`）；根目录 `hw.sh` 保留为兼容垫片 `exec scripts/hw.sh "$@"`；`bash -n` 两文件通过、`./hw.sh --help` 正常。新的当前文档统一用 `./scripts/hw.sh`；历史日志里的 `./hw.sh` 不改写。
- **去重**：README 删除验证范围/状态矩阵里的测试数字（改为平台能力表 + 指向 STATUS）；known-issues §1 顶部基线段替换为指针（§3 历史保留）；roadmap §1 移出。
- 第二步（未做，计划在 `docs/testing.md` §6）：`scripts/status.sh --check/--write` 校验/生成 STATUS AUTOGEN 区与陈旧数字；`hw.sh`/`run.sh` 结果回填；CI 跑 QEMU ARM+RISC-V 各一次 + status 检查。
- 未改内核代码、未构建/未跑测试。goal 保持 paused。

### 第二十九轮（最新，2026-12-20）—— 范围定案：**HAL 选型 A；SPI/I2C/UART 都要实现；飞控相关先不实现**（只写入文档，未执行）

- 用户指示（2026-12-20）：① 晶振 32.768 → 已确认为 **32.768 kHz LSE（RTC 低速晶振）**，F407 系统时钟只用 **8 MHz HSE**（LSE 不用于系统时钟，M9 不启用；M13 若需 RTC 再立项）。② **HAL 采用 A 方案**：`embedded-hal` 1.0 trait 作为接口词汇 + 自研平台寄存器实现 + QEMU mock；**不采用厂商 HAL crate**（至多可选 `*-pac`）。③ **SPI、I2C、UART 三个外设都要实现**（进 HAL 门面 + F407 实机 + QEMU mock）。④ **飞控相关先不实现**：PWM/DShot/RC/IMU 业务/姿态解算/PID → M11、M14 **暂缓**，P3/P5 降后。
- HAL trait 清单：`digital::{InputPin,OutputPin}`、`spi::{SpiBus<u8>,SpiDevice<u8>}`、`i2c::I2c<SevenBitAddress>`、`serial::{Read<u8>,Write<u8>}`（UART）、`delay::DelayNs`；DMA 与中断注册用自定义 `hal::{Dma, Irq}`（embedded-hal 无对应）。
- F407 映射（引脚以实际接线为准，用户确认后写死平台 `resolve`）：SPI1/SPI2（PA5/PA6/PA7、PB13/PB14/PB15）、I2C1/I2C2（PB6/PB7、PB10/PB11）、USART1/USART2（PA9/PA10、PA2/PA3）。控制台仍走 RTT，UART 只作外设。
- 落地顺序：① 依赖 + `src/hal/mod.rs` + 纯度检查扩到 `src/hal/` → ② GPIO 适配 + `DelayNs` → ③ SPI（阻塞 + 中断/DMA；DMA 缓冲放 SRAM，CCM 不可 DMA）→ ④ I2C → ⑤ UART → ⑥ 用户侧"外设自检"示例（SPI 环回/读 ID、I2C 扫描、UART 回显）。每步只跑一次对应回归：QEMU mock 断言 + F407 实机一次，日志入 `docs/evidence/`。
- 前置依赖：M9 时钟（8 MHz HSE → 168 MHz）仍是 P1；SPI/I2C/UART 的波特率/分频依赖时钟，故 HAL 骨架可先做，外设实机验证建议在 M9 之后。
- 未改代码、未构建、未跑测试；goal 保持 paused。

### 第二十八轮（最新，2026-12-20）—— 用户确认晶振：**8 MHz = HSE，32.768 kHz = LSE（RTC）**（只写入文档，未执行）

- 用户答复「32.768」：那颗低频晶振是 **32.768 kHz LSE（RTC 低速晶振）**，不是 32 MHz；F407 系统时钟源用 **8 MHz HSE**（CAN 等对频率敏感的外设注意 HSE 8 MHz 非 25 MHz 的 BOM）。
- M9 方案不变：HSE 8 MHz → PLLM=8/N=336/P=2/Q=7 → 168 MHz / PLLQ 48 MHz；FLASH 5 WS；AHB 168、APB1 42、APB2 84 MHz；`CORE_CLOCK_HZ=168_000_000`、1 kHz SysTick；`realtime` DWT 实测验收。**LSE/RTC 不用于系统时钟，M9 首切片不启用**；M13 若做时间戳/参数存储需要 RTC 再单独立项（`RCC_BDCR.LSEON/LSERDY/RTCSEL`，LSE 32.768 kHz 驱动 RTC）。H743 板载 HSE 频率仍待单独确认（当前 H743 还是 HSI 64 MHz）。
- 仍待用户确认：HAL 选型（A/B/C，推荐 A）、IMU 型号与接线。未改代码、未构建、未跑测试。

### 第二十七轮（最新，2026-12-20）—— 用户告知板载晶振：一颗 8 MHz + 一颗 32 MHz（只写入文档，未执行）

- **事实**：`'+fact+'`。**F407 用 8 MHz HSE**（F407 datasheet HSE 范围 4–26 MHz，32 MHz 不能作 F407 HSE；若 32 MHz 实为 32.768 kHz 则是 LSE/RTC 晶振，或属 H743 板——下轮向用户确认）。
- **M9 可执行配置（已写入 roadmap M9）**：HSE 8 MHz → `FLASH_ACR` 5 WS + 预取/指令数据缓存 → `PLLCFGR`：PLLM=8（1 MHz 基准）、PLLN=336、PLLP=2 → 168 MHz、PLLQ=7 → 48 MHz，PLLSRC=HSE → `CFGR` SW=PLL，AHB /1=168 MHz、APB1 /4=42 MHz、APB2 /2=84 MHz → `CORE_CLOCK_HZ=168_000_000`、`TARGET_TICK_HZ=1000`（reload 167999）→ 用 `realtime` 探针 DWT 实测 168 MHz 下每拍周期数与 drift（记录 `RCC_CFGR` 读回值），改 `CORE_CLOCK_HZ` 同时要同步 `docs/stm32f407-port-log.md`、`docs/realtime-measurements-f407.md`。
- **待用户确认**：32 MHz 晶振到底是 32 MHz 还是 32.768 kHz、装在哪块板；HAL 选型（A/B/C，推荐 A）与 IMU 型号仍待确认。未改代码、未构建。

### 第二十六轮（最新，2026-12-20）—— 用户提出「接入 HAL 抽象层」：只写入任务大纲/方案，未执行

- 方案落盘 `STATUS.md` §6 与 roadmap M10（`- [ ] **HAL 抽象层**` 置于 SPI 驱动之前）：新增 `src/hal/`（trait 门面 + 错误 + mock，不得含芯片名/寄存器地址，`run.sh --check` 纯度检查扩展到 `src/hal/`）；`src/drivers/` 芯片无关驱动泛型 over trait；`src/platform/stm32f407|h743` 做寄存器实现、`qemu_*` 做 mock；`src/kernel/`、`src/arch/` 不动、内核不依赖 HAL。
- 默认推荐 **`embedded-hal = "1.0"` trait 作为接口词汇 + 自研平台实现**（可直接复用生态 IMU 驱动；DMA 无对应 trait → 自定义 `hal::Dma`）；厂商 HAL crate（`stm32f4xx-hal`/`stm32h7xx-hal`）不整体接管（依赖树大、与 cortex-m-rt 启动/向量表/RTT 可能冲突、两芯片两套 API），至多可选 `*-pac` 寄存器定义；纯自研 trait 可作为内部细节。**选型待用户确认。**
- 落地顺序（每步跑一次对应回归）：① 依赖 + `src/hal/mod.rs` + 纯度检查 → ② GPIO 适配 `OutputPin/InputPin`（旧 API 保留）+ `DelayNs`（DWT/SysTick）→ ③ 时钟 M9 由平台内部实现，HAL 只暴露频率 → ④ F407 `SpiBus<u8>` 阻塞 + QEMU mock 设备 + 实机环回/WHO_AM_I 一次 → ⑤ DMA trait + SPI+DMA + IMU 驱动 → ⑥ H743 复用、PWM/RC。
- 边界：HAL 实现属特权代码，不向非特权任务直接暴露外设（KI-001）；不引入 async 执行器。**未构建/未改代码**。

### 第二十五轮（最新，2026-12-20）—— 按外部技术分析报告调整后续任务大纲（**只改文档，未执行任何任务**）

- 输入：ChatGPT 静态分析报告《KestrelOS 项目技术分析报告》（基线 `d60ef01`，未构建/未连硬件）。结论：内核基础已具备向飞控底座演进条件，但**不再横向加架构/内核特性**，应以 STM32F407/H743 实机为主线补齐 时钟 → SPI/DMA/IMU → PWM/RC → 安全与实时性证据 → 应用层；RISC-V 只做共享内核回归。
- 调整后的优先级（写入 `docs/development-roadmap.md` 顶部与 `STATUS.md` §3）：**P0** 保住硬件基线（F407 40/40 证据已在库；H743 换板后 release/debug/`--neg usage-fault` 复测；SWD 恢复手册）→ **P1 M9 时钟**（F407 HSE/PLL/Flash WS，实测频率而非外推；需先确认板载 HSE）→ **P2 M10 SPI→DMA→IMU**（IMU 型号/接线需用户确认）→ **P3 M11 PWM→RC**（DShot 后续）→ **P4 M12 实时性证据（中断延迟/最长关中断/临界区/WCET/H743）+ M13 Watchdog/failsafe/参数存储** → **P5 M14 飞控应用层**（先仿真/台架→无桨→受控系留）。内核遗留项（KI-001 余项、KI-002/KI-004/KI-013、K15 再优化）**降为按需**；KI-035（QEMU 偶发）归档不修。
- 新增根目录 **`STATUS.md`** 作为唯一当前状态入口（测试基线证据表 + 后续任务大纲 P0–P5 + 开放缺陷/归档项 + 一次验证命令）；README、roadmap、known-issues §1 顶部、handover 顶部均指向它。规则：测试结果绑定日期/构建/平台/命令/日志；历史数字是历史值；未验证写 `NOT VERIFIED`。
- 修正文档漂移：README 状态矩阵 F407 release/debug 38/38 → **40/40**，H743 标注"37/37 为当时断言数，T38–T40 实机 `NOT VERIFIED`"；README 验证范围与 `hw.sh` 用法注释旧数字同步；roadmap §1 基线 F407 行与 debug 行（F407 debug 40/40 已通过、H743 待复测）；`docs/architecture.md` 标题注明以 STATUS 为准；roadmap §3 回归纪律改为「**每个自测项目跑一次即可**」（用户约定）。
- **未执行**：没有构建、烧录、跑测试或改代码（`hw.sh` 仅注释改动）；goal 保持 paused。

### 第二十四轮（最新，2026-12-20）—— 定位 QEMU ARM release 偶发失败（KI-035 🟥 OPEN，未修复，用户指示「QEMU 不关键、结束任务」）

- **背景**：第十八轮记录过 1 次 ARM release 37/38（无失败行名）。本轮用只跑 QEMU 的压力脚本（`qemu-system-arm … -kernel target/thumbv7em-none-eabihf/release/KestrelOS`，约 2.5 s/次，日志 `/tmp/kstress/rel/*.log`）连跑 40 次 release 自测，**复现 2 次失败并抓到断言名**：
  - rel21 → 38/40：`sched.delay_accuracy`（「实测 7 tick（期望 5）」）+ `api.task_cpu_time`（`orch_delta_while_sleeping=1`、`spin_ok=true`）；
  - rel23 → 39/40：`m7.per_task_stack_guard`（`created=true api=true stack_lower=0x20005fc0 region0_enabled=false rbar=0x20005fa0 rasr=0x00000000 cleared_for_orch=true ok=false`）。
  - 其余 38 次 40/40；基线（未插桩前）`./run.sh --release --selftest`、`./run.sh --arch riscv --selftest` 均通过。摘录证据：`docs/evidence/qemu-arm-release-flake-2026-12-20.log`。
- **根因定位（代码级；**未**写修复、**未**验证修复）**：
  1. `sched.delay_accuracy` 偏晚 1–2 拍：临时插桩（已全部回滚）测得正常运行 `[diag2] delay5 t0=212 waited=6 susp=0->1 cred=0->5`、`t0=209 t1=214 waited=5 susp=0->1 cred=0->5`，23 次里 4 次 waited=6、其余 5。`src/kernel/tickless.rs::prepare()` **不在临界区**：「读 `now` → 算 `want` → `tick_reprogram()` → 存 `BULK_IN_FLIGHT`」之间若落入一拍节拍中断，这一拍照常 `+1`，随后批量又补记 `want` 拍 → 延时多出 1 拍（再叠一次即失败里的 7 拍）。`resume()` 的「取批量标记 → `tick_elapsed()` → `tick_rearm()`」同样非原子。**建议修复**：把 `prepare()` 的判定+编程+置位整体、`resume()` 的取标记+读已过拍数+重装整体放进 `port::critical`（`request_switch` 仍在临界区外）；不要靠放宽 `sched.delay_accuracy` 的 `5..=6` 掩盖。
  2. `api.task_cpu_time`：判据 `orch_delta_while_sleeping == 0` 与快照方式（`elapsed`/`spin_delta`/`orch_ticks` 在 `delay` 返回后**非原子**读取；窗口起点到真正阻塞之间那一拍给 orch 记账是合法的）都不可靠 → 假失败。**建议修复**：快照放进一个临界区读取；判据改为「阻塞期间不得逐拍记账」`orch_delta <= 1` 并保留 `spin_delta ∈ [elapsed-2, elapsed+1]`。
  3. `m7.per_task_stack_guard`：diag 显示 `seen=false`（`GUARD_RASR` 读到 0）但 `rbar=0x20005fa0` 已是本任务期望基址 → 区域 0 曾按本任务栈底装过、任务读回时却是未使能（`RASR=0`，RBAR 保留）。已加临时 diag2（两次读回/`tick`/`switch` 计数/`current_guarded()`）29 次插桩运行**未再复现**，根因未定。**下一步**：复现时看 diag2 的 `rbar2/rasr2/switches/guarded`，重点查 `arch/armv7m/switch.rs::apply_thread_privilege` 的「装/撤」与「任务在 `task_enable_stack_guard` 之前已被调度」/`region_config` 两次 `rd()` 之间被节拍打断的窗口。
- 临时插桩只改过 `src/selftest.rs`（diag2 行与 GUARD_* 记录），已 `git checkout -- src/selftest.rs` 回滚，工作区干净，无代码行为改动。
- **用户指示（2026-12-20）**：QEMU 偶发不关键，本轮到此**结束任务、停止**；goal 保持 paused，不 resume。

### 第二十二轮（2026-12-20）—— KI-001 切片 K17：通用非特权应用创建 API `tasks::task_create_unprivileged` + 每任务栈/数据 MPU 区域；断言 `m7.unprivileged_app_api`（T40）；ARM 自测 39 → 40

- `Task.data_lower/data_upper: AtomicUsize`（`set_data_region/data_region`）；`sched::set_data_region(index,lo,hi)`、`current_data_region()`。
- `mpu.rs`：`USER_FLASH_REGION=1`、`USER_STACK_REGION=4`、`USER_DATA_REGION=5`、`arm_region_for(index,lo,hi,ap,exec)`（2 的幂取整 + 对齐校验）。
- `switch.rs::apply_thread_privilege`：非特权当前任务 → 区域 4 = TCB 栈 `[lower,upper)`（读写 XN）、区域 5 = 数据区（若有）；特权任务期间撤销 4/5。
- `arch/armv7m/task.rs`：`TaskStack::prepare_raw(entry)`（初始帧直接进 entry；`prepare` 的寄存器捕获包装会写栈外 `EntryRegs` → 非特权一进门 MemManage，实测 `faddr=0x20009000`）。
- `tasks.rs`：`UserStack1024`（4 KiB@4096）、`UserData256`（256 B@256、UnsafeCell）、`task_create_unprivileged(entry,name,stack,prio,data)`（装 Flash 区域 1）。
- 断言 T40 diag：`unpriv_app created=true flagged=true ran=true magic=0x5a5aa5a5 second=0x12345678 state=READY faults=1 faddr=0x20000000 terminated=true retired=true ok=true`（`faults=1` 是更早 T24 的累计值；任务随后被 `task_terminate` 终止）。
- 回归：ARM QEMU debug **40/40** ×3、release **40/40** ×3、英文通过；RISC-V debug/release **32/32**；负向 8 项全过。**实机 40/40 待 F407 复位**（板子仍 SWD WAIT）。
- 文档：known-issues（基线、KI-001 行 + 明细追加、§3 第二十二轮）、kernel-completion-plan（K17 小节 + 日志）、README（40/40、API）、architecture、roadmap、handover 快照、本文件。
- **用户指示（2026-12-20）**：完成本轮后**停止自动续跑**；goal 置 paused。恢复工作时先让 F407 复位，再补实机证据：`./hw.sh --neg usage-fault`、`./hw.sh --selftest`（40/40）、`./hw.sh --debug --selftest`（40/40 + tick_load max）。

### 第二十轮（2026-12-20）—— KI-032：`tasks::task_terminate(index)` 终止任意其它任务；新断言 `api.task_terminate_other`（T39）；ARM 自测 38 → 39

- 新 `src/kernel/waitreg.rs`：32 槽等待对象登记表（`register(obj, ClearWaiterFn)` 幂等；`clear_waiter(obj,index)`；`registered_count()`）。`Semaphore::clear_waiter_bit`、`MutexCore::clear_waiter_bit`、`Queue::<CAP,WORDS>::clear_waiter_bits`（同时清 send/recv）在登记等待者处惰性登记。
- `sched::terminate(index) -> bool`：摘等待位 → `syscall::release_user_mutexes_of(index)`（新增；`_for_current` 变薄封装）+ `sync::release_mutexes_owned_by(index)` → `mark_dormant/clear_wait/mark_retired` → `clear_ready_bit` → `recompute_effective_priorities()` → 必要时 `request_switch()`；`index==current` 走 `exit_current()`。
- 门面 `tasks::task_terminate(index) -> bool`；空闲任务不特判（文档写明别删 idle）；被终止任务不运行析构。
- 断言 T39（仅 ARM，`check_task_terminate`）diag：`task_terminate created=true blocked=true terminated=true retired=true lock_released=true live=16->17->18 waiter_got=true dead_not_woken=true reuse_idx=16 victim_idx=16 reuse_ran=true killed_ready=true never_ran=true ok=true`。
- 结果：QEMU ARM debug **39/39** ×5、release **39/39** ×5、英文通过；RISC-V debug/release **32/32**（T39 仅 ARM）；负向 7 条全过。**实机 39/39 待复测**（F407 本轮开始/中/末各探测一次仍 SWD WAIT）。
- 文档：known-issues（基线、KI-032 行入 §2 + 明细改写、§3 第二十轮；**并修复第十八轮脚本误删的 §2 表头与 FIXED 总表——已从 a2ead6e 恢复并补回 KI-034/KI-032 行**）、kernel-completion-plan（K16 小节 + 日志）、README（39/39、API）、architecture、app-writing-guide、roadmap、handover 快照、本文件。

### 第十八轮（2026-12-20）—— KI-034 故障诊断处理器（`arch/armv7m/fault.rs`）+ 负向用例 `--neg usage-fault`；`console::halt()` 调试器感知

- 新 `src/arch/armv7m/fault.rs`：`UsageFault`/`BusFault`/`HardFault`（后者 `unsafe fn(&ExceptionFrame) -> !`）打印 `FAIL-FAST:` + 本地化原因 + `CFSR/HFSR/DFSR/MMFAR/BFAR` 后 `console::halt()`；`mpu::init()` 的 `SHCSR` 改 `MEMFAULTENA|USGFAULTENA|BUSFAULTENA`；`src/text/{zh,en}.rs` 各加 8 条常量。
- 新负向 `--neg usage-fault`（`Cargo.toml` feature `neg-usage-fault`，`NegCase::UsageFault` 执行 `udf #0`）；`run.sh` 支持该用例名与 token；`hw.sh` 新增 `--neg <case>` 模式（编译→烧录→抓 RTT→要求 `^FAIL-FAST:` 且无 `NEG_NOT_DETECTED`）；RISC-V 上 compile_error/run.sh 拒绝。
- `console::halt()`：ARM 上若 `arch::armv7m::cpu::debugger_attached()`（`DHCSR.C_DEBUGEN`）→ `cpsid i; nop` 忙等；否则仍 `cpsid i; wfi`。
- 实测：QEMU ARM `--neg usage-fault` → `FAIL-FAST: UsageFault…`、`CFSR=0x00010000`（UFSR.UNDEFINSTR）、`OK: 负向测试通过`（debug、release、`--lang en` 均过；日志 `docs/evidence/qemu-arm-neg-usage-fault-2026-12-20.log`）；负向 7 条全过（ARM 6 + RISC-V 2 项）；QEMU ARM debug/release 38/38、RISC-V 32/32；**F407 实机 release 与 debug 自测均 38/38**（`/tmp` 日志已核对；新增处理器与 SHCSR 改动后实跑）。
- **未完成 / 事故**：`--neg usage-fault` 实机验证时把固件烧上 F407 后手工 `pkill probe-rs attach`，目标进入 SWD `WAIT` 响应（`probe-rs read/reset/download --connect-under-reset` 全部失败；探针仍在）；需**手动按复位键/拔插 J-Link USB** 恢复，之后用 `./hw.sh --neg usage-fault --speed 1000` 补实机证据（新 `halt()` 有调试器时忙等应让 attach 可读）。KI-034 → 🟩 FIXED（QEMU 证据齐全，实机负向待补）。
- **待查偶发**：回归过程中 ARM release 自测（QEMU）出现过 **1 次 37/38**（当时未记录到 `[失败]` 行名），随后连续 16 次 release 均为 38/38、debug 多次 38/38，未能复现；下次遇到需抓 `[失败]` 用例名登记。
- 文档：known-issues（基线、KI-034 行移入 §2 + 明细改写含事故记录、§3 第十八轮）、kernel-completion-plan（K14 小节 + 日志）、README、路线图、checkpoint、handover 快照、F407/H743 端口日志已同步。

### 第十六轮（2026-12-20）—— STM32H743 实机复测：修 KI-033 后 release 37/37；debug 停滞同因（KI-031）；代码改动 1 处

- 接上 H743（STM32H743IIT6，HSI 64 MHz；`probe-rs info --protocol swd --speed 1000 -v`：DPv2、part 0x4500、Cortex-M7）。
- `./hw.sh --chip h743 --selftest --speed 1000` **修前**：打印到 `[通过] m7.unprivileged_task_syscalls`（23 条通过）即停、30 s 超时。SWD：`ICSR=0x00000803`（VECTACTIVE=3 HardFault）、`HFSR=0x40000000`(FORCED)、`CFSR=0x01000082`（`DACCVIOL+MMARVALID`、`MMFAR=0x20000000`、`UFSR.UNALIGNED`）、`SHCSR=0x00010000`（只有 `MEMFAULTENA`，`USGFAULTENA`=0）、`MPU_CTRL=0x5`、`TICK_COUNT=0x27` 停住；`TASK_FAULT_COUNT=1`、`LAST_TASK_FAULT_ADDR=0x20000000`（MemManage 已终止 `unpriv_bad`）；halt `PC=0x0801af70`=`HardFault_` 的 `b .`，压栈帧 PSP=`0x2400b590`（`ORCH_STACK`）：`PC=0x08019808`=`core::fmt::write` 的 `ldr.w r1,[r2,#0x1]`（`r2=0x0801bf14`→`0x0801bf15`，Flash `.rodata` 非对齐字读）；区域 1 `RBAR=0x00000001 RASR=0x0600002b`（`TEX=0 C=0 B=0 S=0` = Strongly-ordered）。
- **根因 KI-033**：`mpu::set_region` 的 RASR 没写内存属性位 → 区域是 Strongly-ordered；Cortex-M7 对其非对齐访问必报 `UNALIGNED` UsageFault（M4/QEMU 容忍，故此前只在 M7 暴露）；内核只开 `MEMFAULTENA`、无 UsageFault/HardFault 处理器 → 升级 HardFault → `HardFault_` 死循环、RTT 冻结。
- **修复**：`src/arch/armv7m/mpu.rs` `set_region` 的 `rasr` 加 `TEX=0b001`（bit19 → Normal、不可缓存）。`arm_task_stack_guard` 读回 RASR 变为 `0x10080009`（自测读实际值，通过）。
- **修后**：`./hw.sh --chip h743 --selftest --speed 1000` → **37/37 全过**（`unpriv_bad terminated=true faults=1 last_addr=0x20000000 lock3_released=true`、`param_seen=0x5a`、`fpu_frame_saves=14`、tickless `credited=20`、护栏 `stack_lower=0x24008008 rbar=0x24007fe0 rasr=0x10080009`）。H743 release 演示固件正常：`TICK_COUNT 7805→13123/5.50 s ≈967 拍/s`、`ICSR=0`。H743 **debug** 自测仍停滞（修前停在 `wake_preempts_lower_priority` 前、延时 52 tick 期望 5；修后只到 `priority_order`、实测 571 tick 期望 5）：停滞时 `TICK_COUNT` ≈820–842 拍/s、`ICSR=0x0400F80F`（恒在 SysTick）、`SHPR3=0xF0F00000`、`CURRENT=0`、`COUNT=18`、`READY=0x0003fffe`、tickless 全 0 → 与 F407 debug 同签名（KI-031，debug 每拍内核开销超周期 → 饿死）。
- 回归：QEMU ARM debug/release **37/37**、RISC-V debug/release **32/32**；负向 6 条全过（ARM 5 + RISC-V 2 项）；F407 release 自测固件构建 0 warning。
- **F407 修后实机复测（02:06，板子换回 F407）**：`./hw.sh --selftest --speed 1000` release **37/37 全过**（`docs/evidence/f407-release-selftest-after-tex-fix-2026-12-20.log`；护栏 diag `rasr=0x10080009 cleared_for_orch=true`、FPU `fpu_frame_saves=14`、tickless `credited=20`）；`./hw.sh --debug --selftest` 仍停在 `自测套件`（`docs/evidence/f407-debug-selftest-after-tex-fix-2026-12-20.log`）→ KI-033 修复在 M4 实机无回归，KI-031 不变。
- 新登记 **KI-033**（🟩 FIXED）与 **KI-034**（🟥 OPEN：没有 UsageFault/BusFault/HardFault 诊断处理器，升级故障只表现为静默死循环、无 FAIL-FAST，与 KI-031 饿死外观相同）；KI-031 追加 H743 证据，范围收窄为"debug 构建实机自测不可用"，仍 🟥 OPEN。日志入库 `docs/evidence/h743-*.log`。详见 `docs/known-issues.md`、`docs/stm32h743-port-log.md` §5.2、`docs/ki-031-reproduction.md` §7。

### 第二十三轮（最新，2026-12-20）—— F407 复位后实机全量复测：release **40/40**、debug **40/40**、`--neg usage-fault` 实机通过、`--app` 正常；KI-034 实机闭环

- 用户复位板子后 SWD 恢复（`probe-rs read ICSR` 正常）。`./hw.sh --selftest --speed 1000` → **40/40**；`./hw.sh --debug --selftest --speed 1000` → **40/40**。
- 实机 diag：`tick_load measured=true samples=150 last=2165 max=5128 budget=16000 overruns=0 ok=true`（K13/K15）；`task_terminate … reuse_ran=true killed_ready=true never_ran=true idle_idx=1 idle_protected=true ok=true`（KI-032）；`unpriv_app created=true flagged=true ran=true magic=0x5a5aa5a5 second=0x12345678 state=READY faults=1 faddr=0x20000000 terminated=true retired=true ok=true`（K17，数据区在 SRAM 受 MPU 区域 5 管控；栈在 F407 的 CCM 不受 MPU 检查）；`fpu_frame_saves=14 ctrl_readback=0x6`；护栏 `rasr=0x10080009 cleared_for_orch=true`。
- `./hw.sh --neg usage-fault --speed 1000` → **实机通过**：`FAIL-FAST: UsageFault…`、`CFSR=0x00010000`、`HFSR=0x0`、`MMFAR/BFAR 不可用（VALID=0）`；停机后 `probe-rs read ICSR` 仍可读（`0x0400F806`，VECTACTIVE=6）→ **调试器感知忙等生效**，不再 WFI 睡死。
- 小修：`arch/armv7m/fault.rs` 只在 `MMARVALID/BFARVALID` 时打印地址（实机未置位读回寄存器地址 0xE000ED34/38）；`hw.sh --neg` 判定容忍 `HH:MM:SS.mmm: ` 时间戳前缀、提示 40/40；`selftest` 的 `UAPP_STACK` 在 F407 放 CCM（`.ccmram` 16 KiB，修 `.bss` 溢出 5392 B）。
- `./hw.sh --app --speed 1000` → 烧录运行正常（日志只有横幅：用户 `my_led` 任务无打印，属用户代码行为）。
- 回归：QEMU ARM `--check --selftest` 40/40、`--neg usage-fault`（新文案）通过。日志入库 `docs/evidence/f407-{release,debug}-selftest-40-2026-12-20.log`、`f407-neg-usage-fault-2026-12-20.log`、`f407-app-2026-12-20.log`。
- 文档：known-issues（基线、KI-031/KI-034 明细追加、§3 第二十三轮）、kernel-completion-plan 日志、roadmap 日志、本文件。**goal 仍为 paused（用户指示完成即停）**；剩余：H743 换板后复测 debug 40/40 + `--neg usage-fault`（→ KI-031 可转 🟩）；KI-001 余项（指针类 syscall 校验、用户态 IPC/同步封装等）。

### 第二十一轮（2026-12-20/21）—— KI-032 边界：空闲任务受保护（`sched::set_idle/idle_index`，`terminate(idle)` 返回 false）；T39 增补 `idle_idx=1 idle_protected=true`

- `src/kernel/sched.rs`：`static IDLE_INDEX: AtomicUsize`（`usize::MAX` = 未登记）+ `pub fn set_idle(index)` / `idle_index() -> Option<usize>`；`terminate(index)` 首行拒绝 idle。`src/tasks.rs`：`start_scheduler` 注册 idle → `sched::set_idle(idle_index)`；文档改为"空闲任务受保护"。`src/selftest.rs`：`start()` 在 `spawn(IDX_IDLE,…)` 后 `sched::set_idle(IDX_IDLE)`；T39 增补"终止 idle 返回 false 且 idle 仍在役"。
- 实测：ARM QEMU debug ×3、release ×3 均 **39/39**；RISC-V **32/32**；英文 all checks passed；`--neg usage-fault` 通过。diag：`task_terminate … never_ran=true idle_idx=1 idle_protected=true ok=true`。
- 期间内核纯度检查抓到 `sched.rs` 注释里的架构专名（已改写为"调度器选不出任何就绪任务"）。
- 板子：F407 本轮仍 `WAIT`（未恢复）；实机 39/39 与 `--neg usage-fault` 实机证据继续待用户手动复位。
- 提交 `99deb16`。

### 第十九轮（2026-12-20）—— K15：节拍热路径减负（最早截止缓存跳过每拍超时扫描）；QEMU 回归全绿

- `src/kernel/sched.rs`：`static EARLIEST_TIMEOUT: AtomicU32`（保守下界；0 = 无有限超时等待）；`block_current` 写有限 deadline 后 `note_timeout(deadline)`（距 `now` 回绕安全取 min）；`on_tick` 的步骤 1 改为：`earliest != 0 && deadline_reached(now, earliest)` 才做 O(N) 全表扫描，扫描完 `recompute_earliest_timeout()`；新增 `earliest_timeout_hint()`、`refresh_timeout_hint()`。
- 正确性论证：事件唤醒/任务退出只会让真实最早截止**变晚** → 缓存偏早 → 最多少量多余扫描；新阻塞会 `note_timeout` 取 min → 不会漏唤醒；判定函数与全表扫描相同（`deadline_reached`）。
- 验证：QEMU ARM debug ×6、release ×6 全部 **38/38**；RISC-V debug **32/32**；负向 8 项（ARM 6 + RISC-V 2）全过。QEMU 无周期计数器，**实机 `tick_load` 前后对比待 F407 复位后补**。
- 板子状态：本轮开始与结束各探测一次 F407，仍 `Target device responded with a WAIT response`（需用户手动按复位键/断电重插）；`--neg usage-fault` 实机证据与 K13/K15 的实机 `tickstat` 数字都等板子恢复。
- 文档：kernel-completion-plan（K15 小节 + 日志）、known-issues §3 第十九轮、checkpoint 本条。

### 第十七轮（2026-12-20）—— K13：节拍负载计量 + `[profile.dev] opt-level=1`；F407 debug 自测恢复 38/38；KI-031 → 🟨 MITIGATED

- 新内核模块 `src/kernel/tickstat.rs`（架构无关、u32 原子）：`record(used, budget)`、`samples/last_cycles/max_cycles/overruns/budget_cycles/overloaded/reset`。
- `src/arch/armv7m/mod.rs`：`cpu::CYCCNT_READY`（`enable_cycle_counter()` 置位）、`cycles_if_available()`、`tick_period_cycles()`；`SysTick` 入口取 `t0`、末尾 `tickstat::record(cycles()-t0, budget)`（QEMU 无 DWT 计数器 → 不记账，自动退化）。
- `Cargo.toml` `[profile.dev] opt-level = 1`（保留 debug_assertions/debuginfo）。新断言 `kernel.tick_load_measured`（ARM 专属，T38）。
- **修前 F407 debug 实测**（停滞中 SWD 读 `0x2001f920`）：`MAX=0x7DB9`=32185 周期 > `BUDGET=0x3E80`=16000，`SAMPLES=0x2F44`=12100、`OVERRUNS=0x2E5D`=11869（98% 超周期）→ 证实 KI-031 "debug 每拍内核记账超 1 ms 周期"。
- **修后 F407 实机**：`./hw.sh --debug --selftest` → **38/38 通过**（`docs/evidence/f407-debug-selftest-k13-2026-12-20.log`；`tick_load measured=true samples=169 last=1589 max=4358 budget=16000 overruns=0 ok=true`）；release **38/38**（`docs/evidence/f407-release-selftest-k13-2026-12-20.log`；`max=4426`）。
- 回归：QEMU ARM debug/release **38/38**、英文 okay、RISC-V debug/release **32/32**、负向 7 项全过、F407/H743 debug+release 构建 0 warning。ARM 自测数 37 → **38**（RISC-V 仍 32）。
- **KI-031 🟥 → 🟨 MITIGATED**（F407 debug 已验证；H743 debug 待换板复测）。KI-034 仍 OPEN（下一项：UsageFault/BusFault/HardFault 诊断处理器 + 负向用例）。`hw.sh` 判定提示更新为 38/38。
- **开发优先级（用户 2026-12-20 指示）**：暂停 RISC-V 方向投入，集中 ARM（ARMv7-M：F407/H743 实机 + QEMU mps2-an386）。共享内核改动只要不破坏 RISC-V 现有 32 条即可。
- 文档：known-issues（基线、KI-031 行/明细、§3 第十七轮）、kernel-completion-plan（新增 K13 小节 + 进度日志）、README（38/38、矩阵、API）、路线图、architecture、app-writing-guide、F407/H743 端口日志、handover 快照、本文件、`docs/ki-031-reproduction.md` §8。

### 第十五轮（2026-12-20）—— F407 实机复测：release 37/37；KI-031 debug 停滞复现并取证（无代码改动）

- `./hw.sh --selftest --speed 1000 --timeout 25 --log …`（release，platform-stm32f407）：**37/37 全部通过**，实机 diag 含 `fpu_frame_saves=14 ctrl_readback=0x6 a_switches=6 b_switches=6`、`tickless suspends=1 credited=20 max_bulk=20 delay20_elapsed=20 delay1_elapsed=1`、`task_guard … region0_enabled=true rbar=0x20005fe0 rasr=0x10000009 cleared_for_orch=true`。原始日志入库 `docs/evidence/f407-release-selftest-2026-12-20.log`。→ 实机证据从"旧 25 条 25/25"升级为当前全量 37 条。
- `./hw.sh --debug --selftest --speed 1000 --timeout 20`：RTT 停在 `自测套件`，退出码 1（KI-031 可重复复现；日志 `docs/evidence/f407-debug-selftest-2026-12-20.log`）。
- SWD 取证（debug ELF：`TICK_COUNT=0x20002004`、`READY=0x2001f324`、`CURRENT=0x2001f918`、`_SEGGER_RTT` up `wr_off=0x20000184`、`SYST_*`/`SCB->*`）：`wr_off` 钉在 `0x15c`；`TICK_COUNT` 5.49 s +3141 ≈ **572 拍/s**（标称 1000）；`ICSR` 采样恒 `VECTACTIVE=0x0F`（SysTick 内）、`RETTOBASE=1`、`PENDSVSET` 从未置位；`SHPR3=0xF0F00000`（SysTick=PendSV=0xF0）；`SYST_CSR=0x00010007`、`RVR=0x3E7F`；`CURRENT=0`、`READY=0x0003fffe`（17 个就绪）五次不变；tickless 计数全 0；8 次 halt 的 PC/LR 全在 `sched::on_tick`（sched.rs:389）/`timer::on_tick`（timer.rs:310）/`highest_ready_priority`/`Task::effective_priority`/`TaskSlot::get` 等 tick 路径。
- 结论（高置信度）：**debug 构建每拍内核记账工作 ≈1.75 ms > 1 ms 节拍周期 → SysTick 退出前再次挂起、与 PendSV 同优先级不能抢占 → CPU 常驻 SysTick、线程饿死**（与历史 debug tick 循环 1.137 ms 一致）。非 MPU、非栈溢出（K3 哨兵无输出）、非用户锁死锁。对照：同探针 release 演示固件 ≈955–1000 拍/s、`ICSR=0`（线程模式）。H743 未接板未复测。KI-031 仍 🟥 OPEN，未改代码。
- 详见 `docs/ki-031-reproduction.md`；README / known-issues（§1 基线、KI-031、KI-007、§3 第十五轮）/ 路线图（M8 边界关闭、基线、进度日志）/ `docs/stm32f407-port-log.md` §5 / handover 快照 / app-writing-guide 已同步。

### 第十三轮（续 8，2026-12-19）—— 内核补全 K12（部分）：每任务栈底护栏（ARM 自测 37 / RISC-V 32）

- `src/kernel/task.rs`：`Task.stack_guarded: AtomicBool` + `stack_guarded()/set_stack_guarded()`。
- `src/kernel/sched.rs`：`GUARDED_TASKS: AtomicUsize`、`set_guarded(index, bool)`、`guards_in_use()`、`current_guarded()`、`current_stack_bounds() -> Option<(usize, usize)>`。
- `src/arch/armv7m/mpu.rs`：`arm_task_stack_guard(lower)`（区域 0 = `[aligned-32, aligned)`，`aligned = lower & !31`，32 B，AP=0b000，XN）、`region_config(index) -> Option<(RBAR, RASR)>`。
- `src/arch/armv7m/switch.rs::apply_thread_privilege`：`if sched::guards_in_use() { match current_stack_bounds() { guarded → arm_task_stack_guard(lower), _ → clear_region(GUARD_REGION) } }`；无任务启用护栏时不碰区域 0（负向 `mpu-guard` 不回归）。
- `src/tasks.rs`：`task_enable_stack_guard(index) -> bool`（RISC-V 端口无操作）。
- 断言 `m7.per_task_stack_guard`（ARM 专属；`guarded_entry` + statics `GUARD_RBAR/GUARD_RASR` 均 cfg ARM）：diag
  `task_guard created=true api=true stack_lower=0x200059d8 region0_enabled=true rbar=0x200059a0 expect_base=0x200059a0 rasr=0x10000009 cleared_for_orch=true ok=true`。
- 实测：ARM debug/release **37/37**、英文 all checks passed；RISC-V debug/release **32/32**（0 warning）；负向 6 条全过；F407/H743 release 构建 0 warning，F407 `.text 0x1ab74` `.data 0x2e8` `.bss 0x1d33c`（实机未复测）。
- **K12 记 🟡 部分**：未做——通用非特权应用任务创建 API、每任务数据/只读区域、RISC-V U 模式与按任务 PMP 区域、可配置故障降级策略。K1–K11 ✅，K12 部分；KI-001 仍 OPEN（ARM 最小切片 + 每任务栈护栏），KI-002（死锁检测/优先级天花板）、KI-032（删除其它任务）仍 OPEN，KI-007 已修（ARM），KI-016 更新为"可按任务启用护栏"。
- 实机仍未复测（探针无响应）。

### 第十三轮（续 7，2026-12-19）—— 内核补全 K10：tickless idle（ARM 自测 36 / RISC-V 32）

- `src/kernel/port.rs`：`install_tickless(reprogram: fn(u32)->u32, elapsed: fn()->u32, rearm: fn())`、`tickless_installed()`、`tick_reprogram(ticks)->Option<u32>`、`tick_elapsed()->u32`、`tick_rearm()`。
- 新文件 `src/kernel/tickless.rs`（`kernel/mod.rs` 加 `pub mod tickless;`）：`MAX_SLEEP_TICKS=32`；`prepare() -> Option<u32>`（未装钩子/未启动/有就绪任务 → None；`next = sched::next_wakeup()`；want = 距最近截止的拍数截到 32，<2 → None；`port::tick_reprogram(want)` 成功则 `BULK_IN_FLIGHT=programmed`、`SUSPENDS+1`）；`on_tick_isr()`（swap 取批量标记）；`publish_skipped(first, n)`（逐拍 `ipc::publish_tick`）；`note_credited(n)`；`resume(programmed)`（若标记还在=提前唤醒：`tick_elapsed().min(programmed)` → `time::advance` + `publish_skipped` + `note_credited` + `sched::wake_expired()` → `port::request_switch()`；最后 `tick_rearm()`）。诊断 `suspend_count()/credited_ticks()/max_bulk()/bulk_in_flight()`。
- `src/kernel/sched.rs`：`next_wakeup() -> Option<u32>`（Blocked 任务 wake_tick 与 `timer::next_deadline()` 取最早，回绕安全 `earlier`）、`wake_expired() -> bool`（一次唤醒全部到期阻塞任务）。`src/kernel/time.rs`：`advance(n)`（只加 TICK_COUNT；事件由 tickless 补发）。
- `src/arch/armv7m/mod.rs`：`init_tick_timer` 末尾 `cpu::TICK_PERIOD_CYCLES.store(reload+1)` + `port::install_tickless(cpu::tick_reprogram, cpu::tick_elapsed, cpu::tick_rearm)`；`SysTick()` 开头 `if let Some(bulk)=tickless::on_tick_isr() && bulk>1 { let first=time::ticks(); time::advance(bulk-1); publish_skipped(first, bulk-1); note_credited(bulk); }`；`pub mod cpu` 内新增 `SYST_RVR/SYST_CVR/SYST_CSR_K10` 常量、`TICK_PERIOD_CYCLES`、`tick_reprogram/tick_elapsed/tick_rearm`（`use super::{AtomicU32, Ordering};`）。
- `src/runtime.rs::idle_entry`：循环 `let programmed = tickless::prepare(); arch::cpu::idle(); if let Some(n)=programmed { tickless::resume(n); }`。
- 断言 `api.tickless_idle`（ARM 专属 `check_tickless`）：diag debug `tickless suspends=1 credited=19 max_bulk=19 delay20_elapsed=20 delay1_elapsed=1 ok=true`；release `credited=20 max_bulk=20`。期间 `ipc.isr_tick_events` 一度失败（跳过的拍没发事件）→ 在批量补记时 `publish_skipped` 补发 → 不回归。
- 实测：ARM debug/release **36/36**、英文 all checks passed；RISC-V debug/release **32/32**（未装钩子自动退化，0 warning）；负向 6 条全过；F407/H743 各 release 构建 0 warning；F407 release 自测固件 `.text 0x1a6a8` `.data 0x2e8` `.bss 0x1d334`（实机未复测）。
- 最后 1 轮剩余：**K12 按任务 MPU 区域（KI-001 剩余）**。

### 第十三轮（续 6，最新，2026-12-19）—— 内核补全 K9：硬件 FPU 上下文（自测 ARM 35 / RISC-V 32）

- **目标**：ARM 全部构建改为 `thumbv7em-none-eabihf`（`.cargo/config.toml` 的 `[build] target`、`[target.thumbv7em-none-eabihf] rustflags`、`run.sh` 的 `TARGET`、`hw.sh` 的 `TARGET` 与 ELF 路径 `target/thumbv7em-none-eabihf/...`）；`rustup +stable target add thumbv7em-none-eabihf` 已装。RISC-V 目标不变。
- `src/arch/armv7m/mod.rs` 的 `pub mod cpu`：`enable_fpu()`（`CPACR(0xE000ED88) |= 0xF<<20`；`FPCCR(0xE000EF34) &= !(1<<30)` 只清 LSPEN、**保留 ASPEN=1**；`dsb;isb`）、`control() -> u32`。三平台 `init()` 在 `mpu::init()` 前调用 `enable_fpu()`。
- `src/arch/armv7m/switch.rs`：`PendSV` —— 基本帧 `tst lr,#0x10` → `bne 4f`；扩展帧 `vstmdb r0!,{d8-d15}` 后 `orr r0,r0,#1`；恢复：`mov r1,r0; ands r1,#1; bic r0,#1; cbz r1,5f; vldmia r0!,{d8-d15}; 5: ldmia r0!,{r4-r11}; msr psp,r0; movw lr,#0xFFFD; movt lr,#0xFFFF; cbz r1,3f; movw lr,#0xFFED; movt lr,#0xFFFF; b 3f`。新增 `FPU_FRAME_SAVES` 计数 + `pub fn fpu_frame_saves()`（对 `psp & 1 != 0` 计数）。`apply_thread_privilege` 的 `want = (ctrl & !1) | nPRIV | 0b100`。
- `src/arch/armv7m/task.rs`：常量 `HW_FPU_FRAME_WORDS=18`、`HW_EXT_FRAME_WORDS=26`、`EXC_RETURN_THREAD_PSP_FPU=0xFFFF_FFED`；初始帧仍是**基本帧**（`control = 2 | nPRIV`，FPCA=0）；`start_first_task` 在 `svc` 前关 `SYST_CSR.ENABLE`(0xE000E010 bit0) 并写 `ICSR(0xE000ED04) |= 1<<25` 清 PENDST；`SVCall` 启动分支 `psp::write` 后 `write_volatile(SYST_CSR, csr|1)` 重新使能。
- 自测 `src/selftest.rs`：`fpu_task_entry`、statics `FPU_A_OK/FPU_B_OK/FPU_A_CTRL/FPU_A_SWITCHES/FPU_B_SWITCHES`（均 `#[cfg(feature="arch-armv7m")]`）、`check_fpu_context`（ARM 专属）→ 断言 `api.fpu_context_saved_on_switch`。diag：debug `fpu created=true/true a_ok=true b_ok=true fpu_frame_saves=20 ctrl_readback=0x6 a_switches=11 b_switches=7`；release `… fpu_frame_saves=14 … a_switches=6 b_switches=6`。
- 实测：ARM debug/release **35/35**、英文 all checks passed；RISC-V debug/release **32/32**（0 warning）；负向 6 条全过；F407/H743 各 release 构建 0 warning；F407 release 自测固件 `.text 0x18ebc` `.data 0x2e8` `.bss 0x1d334` 链接通过（实机未复测）。KI-007 → 🟩 FIXED（ARM）。
- 剩余（最后 2 轮）：K10 tickless idle、K12 按任务 MPU 区域（KI-001 剩余）。

### 第十三轮（续 5，最新，2026-12-19）—— 内核补全 K11 剩余：每任务 CPU 时间（自测 ARM 34 / RISC-V 32）

- `src/kernel/task.rs`：`Task.cpu_ticks: AtomicU32` + `cpu_ticks()/bump_cpu_ticks()`（`Task::new` 初始化为 0；槽位复用时新 TCB 自然清零）。
- `src/kernel/sched.rs::on_tick`：在 `t.state() == Some(Running)` 分支里 `t.bump_cpu_ticks()` —— 每拍把 1 tick 记给当时正在运行的任务。
- `src/tasks.rs`：`TaskStats.cpu_ticks: u32`、`tasks::cpu_ticks(index) -> Option<u32>`。
- 断言 `api.task_cpu_time`（`check_cpu_time`；静态 `CPU_SPIN_RUNNING`/`CPU_SPIN_STOP`，`cpu_spin_entry` 自旋到 stop 后 `task_delete_self`）：diag（ARM 与 RISC-V 相同）
  `cpu_time created=true running=true elapsed=10 spin_delta=10 orch_delta_while_sleeping=0 spin_ok=true retired=true stable_after_retire=true same_entry=true live_back=true`。
- 插曲：`cpu_spin` 起初 256 字栈，ARM debug 通过，但 **RISC-V debug** 下在切换路径上踩穿 1 KiB 栈（K3 哨兵检查 `FAIL-FAST: 任务栈溢出`）→ 改为 1024 字大栈块后 RISC-V debug 连续 3 次 32/32。
- 实测：ARM debug/release **34/34**、英文 all checks passed；RISC-V debug/release **32/32**；负向 6 条全过；0 warning。K11 标 ✅。
- 剩余：K9 FPU（KI-007）、K10 tickless、K12 按任务 MPU；KI-002（死锁检测/天花板）、KI-032（删除其它任务）仍 OPEN。

### 第十三轮（续 4，最新，2026-12-19）—— 内核补全 K6：软件定时器（自测 ARM 33 / RISC-V 31）

- 新文件 `src/kernel/timer.rs`（`kernel/mod.rs` 加 `pub mod timer;`）：`Timer`（`period/expire_at/active/callback/param/fires/slot` 原子字段 + `reload: bool`；`const fn new(period_ticks, reload)`）；
  `set_callback(TimerCallback = extern "C" fn(*mut u8), param)`、`set_period`、`start() -> bool`（登记进 `SLOTS: [AtomicUsize; MAX_TIMERS=8]`，表满返回 false）、`stop()`、`reset()`、`is_active()`、`period()`、`expire_at()`、`fires()`。
  全局：`DUE: AtomicU32`、`SERVICE: AtomicUsize`、`SERVICE_STOP: AtomicBool`；`on_tick(now) -> u32`（节拍内扫描，到点置位图 + `fires+1`，周期型 `expire_at += period`，若已落后一个以上周期则 `now + period` 不补拍，单次型失活；之后 `sched::notify_give(service)`）；
  `next_deadline() -> Option<u32>`、`take_due()`、`due_mask()`、`dispatch_due() -> u32`（在守护任务里逐个调回调）、`registered_count()`、`slot_address(i)`、`set_service/service_index/request_service_stop/service_stop_requested/clear_service_stop`。
- `src/kernel/sched.rs::on_tick`：在超时扫描之后加 `let _fired = crate::kernel::timer::on_tick(now);`。
- `src/tasks.rs`：`pub use crate::kernel::timer::{Timer, TimerCallback};`、`TIMER_SERVICE_NAME = "timer_svc"`、`timer_service_start(priority, stack_words) -> bool`（task_create + `set_service`）、`timer_service_stop() -> bool`（request_service_stop + notify_give）、`timer_service_entry`（循环 `notify_take(true, Forever)` → `dispatch_due()`；收到退出请求且 `due_mask()==0` → `set_service(None)` + `clear_service_stop` + `task_delete_self()`）。
- 断言 `api.software_timer`（`check_software_timers`；静态 `TIMER_PERIODIC: Timer = Timer::new(4, true)`、`TIMER_ONESHOT: Timer = Timer::new(3, false)`、回调 `tmr_periodic_cb`/`tmr_oneshot_cb`）：diag（ARM 与 RISC-V 相同）
  `timer svc=16 svc_registered=true registered=true p_started=true o_started=true periodic_fires=3 oneshot_fires=1 cb_ctx_is_service=true param=0x42 periodic_ok=true oneshot_ok=true stopped_ok=true reset_left=3 reset_ok=true stop_requested=true svc_gone=true service_cleared=true`。
- 实测：ARM debug/release **33/33**、英文 all checks passed；RISC-V debug/release **31/31**；负向 6 条全过；0 warning；F407 release 自测固件 `.bss 0x1d31c` / `.data 0x2e8` / `.text 0x17dec`（实机未复测）；H743/F407 各 release 构建 0 warning。
- 剩余：K9 FPU（KI-007）、K10 tickless、K11 剩余（每任务 CPU 时间）、K12 按任务 MPU；KI-002 仍 OPEN（死锁检测/天花板）、KI-032（删除其它任务）。

### 第十三轮（续 3，最新，2026-12-19）—— 内核补全 K8：递归互斥锁 + 锁超时（自测 ARM 32 / RISC-V 30）

- `src/kernel/sync.rs`：锁协议抽成 `#[repr(C)] struct MutexCore { owner, waiters, levels: [AtomicUsize; MAX_MUTEX_NESTING=8], depth: AtomicU8, depth_seen: AtomicU8, recursive: AtomicBool }`；
  `pub struct Mutex { core: MutexCore }`（非递归）与 `pub struct RecursiveMutex { core: MutexCore }`（递归），二者 `Sync`/`Default`。
  核心方法：`try_acquire_layer(me)`（depth==0 置 owner/levels[0]/depth=1 并 `register_self`；owner==me 时递归锁压一层、非递归锁 `fail_fast(ASSERT_MUTEX_NOT_RECURSIVE)`；超 `MAX_MUTEX_NESTING` → `fail_fast(ASSERT_MUTEX_NESTING_DEPTH)`）；`acquire(timeout) -> Result<(), WaitError>`；
  `acquire_once_or_block`；`release()`（depth>1 仅减一层，否则 `handoff()`）；`handoff()`（把剩余整组 `levels[0..depth]` 转给有效优先级最高等待者并唤醒，或清空；随后 `recompute_effective_priorities`）。
  新方法：`Mutex::lock_timeout`、`RecursiveMutex::{new,owner,depth,depth_seen,has_waiters,try_lock,lock,lock_timeout,unlock}`、`Mutex::depth`。`TRACKED` 现在存 `*const MutexCore`，K5 代释放自然覆盖递归锁。
- 文案：`text::ASSERT_MUTEX_NESTING_DEPTH`（zh/en）。
- 断言 `api.recursive_mutex_and_lock_timeout`（`check_recursive_and_timeout`；静态 `REC_LOCK: RecursiveMutex`、`TO_LOCK: Mutex`、`k8_helper_entry`）：diag（ARM 与 RISC-V 相同）
  `k8 rec_ok=true to_held=true to_timeout ok=true ticks=3 prio_restored=true released=true rec_timeout ok=true ticks=3 depth_intact=true released=true immediate_ok=true`。
- 顺带：`api.task_notification` 曾偶发 `[失败]`（`armed=false`，state=READY）——原因：orch `delay(1)` 后若节拍恰好先到，`on_tick` 把 orch 自己唤醒并置就绪，PendSV 执行时 orch(7) 直接压过尚未运行过的助手(4)。改为轮询最多 10 tick 直到助手 `Blocked+Notification`；连跑 8 次均 32/32。
- 实测：ARM debug/release **32/32**、英文 all checks passed；RISC-V debug/release **30/30**；负向 6 条全过；0 warning；F407 release 自测固件 `.bss 0x1d310` / `.data 0x2b0` 链接通过（实机未复测）。
- 剩余：K6 软件定时器、K9 FPU（KI-007）、K10 tickless、K11 剩余（每任务 CPU 时间）、K12 按任务 MPU；KI-002 仍 OPEN（死锁检测/优先级天花板）。

### 第十三轮（续 2，最新，2026-12-19）—— 内核补全 K7：任务通知（自测 ARM 31 / RISC-V 29）

- `src/kernel/task.rs`：`Task.notify_value: AtomicU32` + `notify_value()/notify_store()/notify_or()/notify_increment()`（CAS 饱和加一）。
- `src/kernel/sched.rs`：`notify_give(index)` / `notify_bits(index,bits)` / `notify_set(index,value)` / `notify_value(index)`（返回 false/None 表示非法或已退役）；
  `notify_take(clear_on_exit, timeout) -> Result<u32, WaitError>`、`notify_wait_bits(clear_mask, wait_mask, timeout) -> Result<u32, WaitError>`；
  内部 `notify_wake_if_waiting`（Blocked + WaitKind::Notification + wait_obj == 自身 TCB 地址）、`notify_remaining/notify_deadline`（回绕安全的绝对截止 tick）。
- `src/tasks.rs`：门面 `notify_give/notify_bits/notify_set/notify_take/notify_wait_bits/notify_value/self_notify_value`；`use crate::kernel::ipc::{Timeout, WaitError}`。
- 断言 `api.task_notification`（`check_notifications` 独立栈帧；`notify_helper_entry` 自删除）：diag
  `notification created=true armed=true count=3 bits=0xb timed_out_ticks=3 cleared=true done=true invalid_ok=true retired=true live_back=true`。
- 实测：ARM debug/release **31/31**、英文 all checks passed；RISC-V debug/release **29/29**；负向 6 条全过；0 warning。未做：EventGroup（计划里已注明）。
- 下一步：K6 软件定时器 / K8 递归锁+锁超时（KI-002）/ K9 FPU（KI-007）/ K10 tickless / K11 剩余（每任务 CPU 时间）/ K12 按任务 MPU。

### 第十三轮（续，最新，2026-12-19）—— 内核补全 K4 剩余：多尺寸静态栈池（自测 ARM 30 / RISC-V 28）

- `src/tasks.rs`：栈池由"6 块 × 4 KiB"改为**三张定长阵列**——`SMALL_STACK_WORDS=256`（1 KiB）×2、
  `MEDIUM_STACK_WORDS=512`（2 KiB）×2、`LARGE_STACK_WORDS=1024`（4 KiB）×3，`APP_TASK_POOL=7`，
  静态 18 KiB（原 24 KiB，省 6 KiB；`llvm-nm` 实测 `SMALL_POOL=0x840 / MEDIUM_POOL=0x1040 / LARGE_POOL=0x3060`）。
- `Block::{Small,Medium,Large}` 统一视图 + 泛型 `prepare_block<W>` → `(context, lower, upper)`；
  `pool_acquire(stack_words)` 按"够用最小类 → 向上借用更大类"的顺序取块，三类全满才 `false`
  （这样 `user/my_led.rs` 的 3 个 512 字任务在只有 2 块中栈时自动拿 1 块大栈，不再整体创建失败）。
- 新增 `pool_block_words(block)`、`reclaim_stack_blocks() -> usize`（显式归还退役任务占的块）。
- 新断言 `api.stack_size_classes`（`check_stack_classes`，独立栈帧）：200/400/1024 字 → `caps=256/512/1024`、
  三个探针都运行过、占用位图恰为"小1+中1+大1"`used_during=0x15`；置位后三个探针各自 `task_delete_self()`，
  `reclaim_stack_blocks()` 归还 3 块 → `used_after=0x000000`、`live=16`；顺带把 T25 `app_param`、T29 存活任务也删掉并归还大栈块。
- 实测：ARM debug/release **30/30**、英文 all checks passed；RISC-V debug/release **28/28**；负向 6 条全过；`--app` 两 ISA 均无失败行；
  F407 release 自测固件 `.bss 0x1d940` / `.data 0xa8` 链接通过（0 warning）；H743/F407 各 release 构建 0 warning。**实机未复测**（探针无响应）。
- 下一步：K6 软件定时器 / K7 任务通知-事件组 / K8 递归锁+锁超时（KI-002）/ K9 FPU（KI-007）/ K10 tickless / K12 按任务 MPU。

### 第十三轮（最新，2026-12-19）—— 内核补全 K5：任务删除 + 槽位/栈池块复用（自测 ARM 29 / RISC-V 27）

- 内核 `src/kernel/task.rs`：`Task.retired: AtomicBool` + `is_retired()/mark_retired()`；`Task.external_token: AtomicUsize`
  （外部资源令牌，内核只保管不解释；门面记栈池块下标）+ `external_token()/set_external_token()/NO_TOKEN`；
  `TaskTable::replace_at(index, Task)` / `TaskSlot::replace`——就地复用已退役 TCB（`installed` 不变、旧引用不悬垂；只在临界区内）。
- `src/kernel/sched.rs`：`register(index, task)` 接受"追加（index == COUNT）"或"复用（index < COUNT 且槽位已退役）"；新就绪任务
  优先级高于当前任务时立即抢占；新增 `vacant_slot() -> Option<usize>`（最低退役槽位，否则 COUNT；跳过 CURRENT）、
  `live_task_count()`；`exit_current()` 现在在临界区内先 `sync::release_mutexes_owned_by(cur)` 再 `mark_dormant/clear_wait/mark_retired`。
- `src/kernel/sync.rs`：`TRACKED: [AtomicUsize; 16]` 全局锁表（互斥锁首次成功获取时 `register_self` 自动登记）；`Mutex::handoff`
  抽出；`release_mutexes_owned_by(owner) -> u32`（owner 匹配则移交/置空闲 + 重算继承）；`tracked_mutex_count()`。
- `src/tasks.rs`：`POOL_USED` 栈池位图 + `pool_acquire/pool_release/pool_used_mask/reclaim_pool_blocks`（按退役 TCB 的外部令牌
  惰性回收）；`task_create` 改为一次临界区内"回收→`vacant_slot`→取栈 `prepare`→`register`"；新增 `task_delete_self() -> !`、
  `live_task_count()`；`TaskStats` 增 `stack_lower`、`retired`。
- 新断言 `api.task_delete_reuse`（`check_task_delete`，独立栈帧）diag（ARM debug）：
  `delete created=true lock_taken=true exited=true slot=17 lock_released=true tracked=8->9 live=17->17 reuse_create=true reuse_slot=17 slot_reused=true stack_reused=true pool_bits=2 live_now=18`；
  RISC-V：`tracked=3->4`，其余行相同（slot 也是 17）。`slot=17` 正是被 T24 终止的 `unpriv_bad` 的槽位被回收再利用。
- 实测：ARM debug/release **29/29**、英文 all checks passed；RISC-V debug/release **27/27**；负向 `recursive / unlock-not-owner /
  mpu-guard / unpriv / stack-overflow` + RISC-V `mpu-guard / stack-overflow` 全 `OK: 负向测试通过`；0 warning；
  F407 release 自测固件 `.bss 0x1d9c4`(121284 B) / `.data 0xa8` 链接通过；H743/F407 各 release 构建 0 warning。**实机未复测**（探针无响应）。
- 未做：删除其它任务（`vTaskDelete(handle)`）→ 新登记 **KI-032**（被远程删除的 Blocked 任务在等待对象里的等待位没有回收路径）；
  K4 剩余（`task_create` 按 `stack_words` 真实分配）；K11 剩余（每任务 CPU 时间）。下一步建议：K4 剩余（静态栈 arena 按尺寸切分）
  或 K6 软件定时器 / K7 任务通知-事件组；K8 递归锁+超时；K9 FPU；K10 tickless；K12 按任务 MPU。

### 第十二轮（2026-12-19）—— 内核补全 K4 部分（泛型栈）+ K11 部分（任务统计；自测 ARM 28 / RISC-V 26）

- `TaskStack<const WORDS: usize = TASK_STACK_WORDS>` / `InitialStack<WORDS>` / `prepare() -> InitialStack<WORDS>` / `unsafe impl<const WORDS> Sync`；
  `runtime::spawn<const WORDS: usize>`。默认 `TaskStack` 仍是 1024 字（4 KiB）；自测 `ORCH_STACK: TaskStack<1536>`（6 KiB）。
  **关键发现**：debug 构建下 orch 栈峰值 1116 字（QEMU ARM 实测）> 1024 → 原先已踩栈底（K3 哨兵检测抓到）。F407 release 自测固件仍能链接（先试 2048 字导致 `.bss` 溢出 6060 B，改 1536 后通过）。
- K11 部分：`kernel::task::STACK_PATTERN_WORD`（上收）；`Task::switches_out()/bump_switches_out()`（`on_context_saved` 里 +1）、
  `stack_high_water_words()`（volatile 扫图案）、`stack_capacity_words()`；`tasks::TaskStats { index,name,state,priority,effective_priority,stack_used_words,stack_capacity_words,stack_guard_ok,switches_out }`、
  `tasks::task_stats(index)`、`tasks::task_find(name)`。
- 新断言 `api.task_stats_snapshot`（放在独立函数 `check_task_stats(&mut tally)`，避免撑大 orch 帧）：diag
  `app_param idx=18 state=BLOCKED prio=2 eff=2 stack=167/1024 guard=true switches_out=2`、`self idx=0 state=RUNNING prio=7 eff=7 stack=1116/1536 guard=true switches_out=48`（debug ARM）。
- 实测：ARM debug/release **28/28**、英文通过；RISC-V debug/release **26/26**；负向 5 条 + RISC-V mpu-guard 全过；0 warning；F407 release 自测固件构建通过。**实机未复测**（探针无响应）。
- 下一项：K5（任务删除/复用）或 K6/K7；K4 剩余（用户任务真正按 stack_words 分配）、K11 剩余（每任务 CPU 时间）。

### 第十一轮（2026-12-19）—— 内核补全 K3：运行时栈溢出检测

- `src/kernel/task.rs`：`pub const STACK_GUARD_WORD: u32 = 0xDEAD_BEEF;`（两架构 `arch/*/task.rs` 的 `GUARD_VALUE` 改为引用它）；
  `Task::stack_guard_intact()`（volatile 读 `stack_lower` 处一个字并比较）。
- `src/kernel/sched.rs::on_context_saved`：换出任务前检查 `prev_task.stack_guard_intact()`，失败 → `crate::fail_fast(text::ASSERT_STACK_OVERFLOW)`。
- 文案：`text::ASSERT_STACK_OVERFLOW`（zh/en 各一条）。
- 新负向用例 `--neg stack-overflow`（`feature neg-stack-overflow`；`src/negative.rs` 的 `NegCase::StackOverflow`：经 `tasks::task_create` 建任务，任务把自身栈底写成 `0x41414141` 后 `sched::yield_now()` → 必须 FAIL-FAST；`run.sh` 的 `--neg` 白名单与 NEG_TOKEN 已加 `stack-overflow`）。
- 实测（2026-12-19）：`./run.sh --neg stack-overflow`（ARM debug）OK；`./run.sh --arch riscv --neg stack-overflow` OK；
  自测 27/27（ARM debug/release/英文）、25/25（RISC-V debug/release）不回归；其余负向全过；0 warning。
- **F407 实机仍未复测**（探针 `Target device did not respond`）。下一项：K4（每任务可配栈大小）或 K5（任务删除/复用）。

### 第十轮（2026-12-19）—— 内核补全 K1/K2（自测 ARM 27 / RISC-V 25）

- 用户目标："把 OS 内核完善到 100%"。新建 **`docs/kernel-completion-plan.md`**：K1–K12 内核机制清单 + "100%"判据
  （全部 QEMU 双 ISA 回归 + 负向 + F407 实机自测）。K1/K2 本轮完成 ✅，其余 ⬜。
- **K1** `tasks::delay_until(deadline)`、`tasks::delay_periodic(last, period) -> next`（`vTaskDelayUntil` 语义）。
- **K2** `Task.priority: AtomicU8` + `Task::set_priority`；`sched::set_priority(index, prio)`（临界区内改基础优先级→
  重算有效优先级→`should_preempt()` 则 `request_switch()`）；`tasks::set_self_priority(prio)`。
- 新断言：`api.set_self_priority_preempts`（复用 `app_param` 任务 + `PRIO_GO` 信号量：orch 降到 1 被优先级 2 的助手抢占）、
  `api.delay_periodic_no_drift`（4 tick×5 轮，total=20 expected=20）。**ARM 27 条 / RISC-V 25 条**。
- 实测：ARM debug/release 27/27、英文通过；RISC-V debug/release 25/25；warning 0。**F407 实机自测未复测**
  （`probe-rs` 报 `Target device did not respond`，板子/探针当时无响应）；H743 未测。
- 下一项从 K3（切换时栈哨兵检查 → fail_fast + `--neg stack-overflow`）或 K4/K5 开始；文档数字已全库同步为 27/25。

### 第九轮（2026-12-19）—— 实机脚本 `hw.sh`

- 新增根目录 **`hw.sh`**（可执行）：`./hw.sh [--chip f407|h743] [--app|--selftest|--realtime|--demo] [--release|--debug] [--timeout N] [--log FILE] [--verify] [--no-build] [--build-only] [--speed kHz]`。
  流程：`cargo +stable build --no-default-features --features platform-stm32<chip>[,mode]` → `probe-rs reset` → `download`（失败自动复位重试一次）→ 可选 `verify` → `reset` → `attach` 抓 RTT（selftest 等结论行最多 15 s、realtime 等完成行、demo/app 默认 3 s）→ 打印日志并判定（selftest 通过 = 日志有"全部通过/all checks passed"且无"[失败]"；实机无退出码，脚本返回 0/1）。
- 实测：`./hw.sh --selftest`（F407）25/25 → `OK: 实机自测通过`；`./hw.sh --realtime --log /tmp/hw_rt_test.log` → `[RT]` 数字同前 → `OK`；`./hw.sh --timeout 2` → 演示固件日志 `task0：tick=1005/2005/3005 … 哨兵 完好`；`./hw.sh --app --build-only` 因 `user/my_led.rs` 为空报编译错误并 `!! 构建失败，未烧录`（未烧录）。
- 板上当前烧的是 F407 release **演示固件**（`./hw.sh --timeout 2` 测试所留）。文档同步：README 快速开始、`docs/writing-a-task.md` §3.2、`docs/stm32f407-port-log.md` §3、roadmap §6/§7。

### 第八轮（2026-12-19，仅文档）—— 飞控方向后续路线入册

- 新建 **`docs/development-roadmap.md`**：无人机飞控方向长期路线（实验/学习级定位）。阶段：
  M8 FPU 上下文（KI-007，目标切 `eabihf` + `CPACR` + PendSV 保存/恢复 FPU）→ M9 HSE+PLL 168 MHz（F407，需先确认晶振，
  Flash 5 WS，重测 realtime）→ M10 SPI+DMA IMU（DMA 缓冲必须在 SRAM，CCM 不可 DMA）→ M11 TIM PWM/DShot + RC 输入 →
  M12 实时性证据补全（外部中断延迟/最长关中断/拥挤负载/H743）→ M13 安全（IWDG、failsafe、参数存储、按任务 MPU、收尾 KI-031）→
  M14 飞控应用（`user/`，IMU DRDY 驱动控制环，不挂在 1 kHz tick 上）。每阶段带验收标准与勾选框，§8 为追加式进度日志。
- `KestrelOS_handover.md` 追加 **§18**（飞控路线摘要 + 当前实机/实测基线 + 口径边界）；README 文档索引新增。
- **无代码改动**；M8–M14 全部未开始。当前板子状态：F407 上仍是最新烧录的 realtime 探针（跑完停机）；`user/my_led.rs` 用户编辑中（空），`--app` 暂不可用。

### 第七轮（2026-12-19）—— 实时性实测第一批（F407 实机，DWT CYCCNT）

- 新增：`arch::armv7m::cpu::enable_cycle_counter()/cycles()`（DWT `DEMCR.TRCENA`+`CYCCNT`）、平台门面
  `platform::cycles() -> Option<u32>` 与 `platform::CORE_CLOCK_HZ`（F407/H743 = Some(DWT)；QEMU ARM/RISC-V = None）；
  Cargo feature **`realtime`** + `src/realtime.rs` 探针 + `run.sh --realtime`（QEMU 打印"无周期计数器"后退出 0）。
- F407 release 实测（`docs/realtime-measurements-f407.md`，RTT 原文已在文档）：`tick_interval` avg 15980 cy
  =998.75 µs、spread **12 cy=750 ns**；`drift` 1000 拍 **+1~+2 ppm**；`ipc_wake` avg **1770 cy=110.6 µs** max 2235 cy=139.7 µs；
  `yield_round_trip` avg 1441 cy=90.1 µs（单次切换估计 ≈720 cy=45 µs）。debug 对照：tick 1.137 ms、ipc 1.66 ms、
  往返 1.18 ms（→ 已写进 KI-031 作为 debug 慢的定量佐证）。**未测**：外部中断延迟、最长临界区/WCET、拥挤负载最坏值、H743。
- 注意：`user/` 目录当时正被用户编辑（`my_led.rs` 为空、`led.rs` 已删、`mod example;`/`mod led;` 已注释），
  `--app` 构建暂不可用；不要改用户文件，`realtime/selftest` 构建不依赖 `user/`。

### 第六轮（2026-12-19）—— STM32F407 实机平台（用户换板）

- 新增 `platform-stm32f407`（`src/platform/stm32f407.rs`）：Cortex-M4F、复位 **HSI 16 MHz**、SysTick **1 kHz**
  （reload 15999）、MPU 8 区域、`resolve` 覆盖 **GPIOA…GPIOI**（AHB1：`GPIOx=0x40020000+idx*0x400`，
  `RCC_AHB1ENR=0x40023830` 位 `1<<idx`）、`CONSOLE=Rtt`、`host_nanoseconds()=None`。
  硬件身份实测：`DBGMCU_IDCODE@0xE0042000=0x10076413`（DEV_ID 0x413）、`CPUID=0x410FC241`（M4 r0p1）、
  `FLASH_SIZE@0x1FFF7A22=0x200`（512 KiB）→ probe-rs 芯片名 **STM32F407VE**。
- `link/stm32f407/memory.x`：FLASH 512K @0x08000000、RAM **128K** @0x20000000、CCM 64K @0x10000000。
  `_stack_start=CCM 顶端`（启动栈 MSP 在 CCM）、`_ccmram` 段由 `SECTIONS` 定位到 CCM；
  `src/rtt.rs` 的 8 KiB `UP_BUFFER` 在 F407 下 `link_section=".ccmram"`（否则 debug 自测 .bss 溢出 5176 B）。
- 实测：**F407 release 自测 25/25 全过**；演示固件 M1–M6 正常（`切换前 MSP=0x1000fe90`、PSP 栈 222/176 字、哨兵完好）；
  app 固件 release+debug 均正常（`hz=1000`）。**F407 debug 自测停滞**（只打印 `自测套件` 后无输出）→ KI-031。
- 工具现象：F407 **运行中** `probe-rs read` 常返回垃圾（GPIO 区一律 `080035b1`），halt（download 后）读才正确；
  一次 download 报 `Target device did not respond`，reset 后重试成功。不要用运行中的 read 当证据。
- 文档：`docs/stm32f407-port-log.md`（新）。KI-008 现覆盖两个实机平台；KI-031 已扩展。

### 第五轮（2026-12-19）—— STM32H743 实机端口 + LED 归用户代码

- **新增实机平台** `platform-stm32h743`（`src/platform/stm32h743.rs`）：Cortex-M7 / HSI 64 MHz / SysTick 1 kHz /
  引脚映射 `resolve` / 抽象常量 `CONSOLE = ConsoleBackend::Rtt` / `host_nanoseconds()=None` / MPU 初始化；
  **RTT 协议实现在独立模块 `src/rtt.rs`**（不在平台层，`_SEGGER_RTT` 8 KiB 上行环形缓冲）；`link/stm32h743/memory.x`：Flash `0x0800_0000` 1024K，
  RAM 用 AXI SRAM `0x2400_0000` 512K；`build.rs` 按 feature 选 `memory.x` 并只搜 `OUT_DIR`（根目录不再放 `memory.x`）。
  工具：J-Link + `probe-rs 0.32.0`，细节与实机证据见 `docs/stm32h743-port-log.md`。
- **LED 分工（用户强制要求，最终形态）**：用户代码**声明**接线并执行点亮——`user/led.rs` 顶部
  `const LED_PIN: Pin = Pin::new(Port::C, 13); const LED_ACTIVE_LOW: bool = true;`，`init()/on()/off()/is_high()`
  自己操作寄存器；平台只做映射——`platform::{Port, Pin, PinMap, resolve(Pin) -> Option<PinMap>}`，
  H743 的 `resolve` 返回 `rcc_en=0x580244E0(mask=1<<port_index)、moder/otyper/odr/bsrr = 0x58020000+index*0x400 + 偏移、pin`；
  QEMU 平台 `resolve` 恒 `None`。平台里已无 `LedInfo`/`LED`/`led_*` 任何 LED 概念，内核不涉及 GPIO。
- **GPIO 驱动归平台**（`src/platform/gpio.rs`）：`init_output/init_input(Pull)/write/toggle/read/read_output` 全部经 `platform::resolve`；
  `PinMap` 追加 `pupdr(+0x0C)`、`idr(+0x10)`。自定义引脚+写任务的完整模板在 `docs/app-writing-guide.md` §3（只改 `user/`）。
- **用户实战文档 `docs/writing-a-task.md`**（新增）：只改 `user/` 写任务的四步流程 + 完整 `my_app.rs` 示例（已实测 QEMU ARM/RISC-V/H743）+ API 速查 + 硬边界 + 排错表。`user/` 默认内容：`mod.rs`、`led.rs`、`example.rs`、`README.md`（`gpio.rs` 已归平台 `src/platform/gpio.rs`）。
- **已验证**：QEMU ARM `--check --selftest` 25/25；RISC-V `--selftest` 23/23；两平台 `--app` 输出正常；H743 实机应用固件
  RTT 正常且 SWD 回读 `GPIOC_MODER=0xF7FFFFFF`、`OTYPER=0`、`ODR=0`、`RCC_AHB4ENR=0x4`（两次重构后均复验）；演示固件早前已在实机验证。
- **未通过（KI-031，🟥 OPEN）**：H743 上自测固件 release 22/25（`m7.unprivileged_task_syscalls`、`m7.fault_terminates_unprivileged_task`、
  `api.task_create_with_param` 失败），debug 大量计时/调度断言失败后停滞；已排除 MPU（关掉现象相同，现配置已恢复启用）。
  根因未查明，下一步按 KI-031 的修复方向查 SVC/参数传递/异常返回/真实节拍频率。口径：H743 只可宣称"演示/应用固件实机验证"。
- 备份（/tmp，重启可能丢失）：`stm32h743_with_mpu.rs`、`bak_mem_h743_dtcm.x` 等。


### 第四轮（最新，2026-12-18 晚）—— FreeRTOS 风格应用 API

- 最新验收数：**ARM 25/25、RISC-V 23/23**（debug/release/英文全部通过）；负向用例全部通过；warning 0。
  （下文各"第三轮续"条目里的 22/23/24 是当时的历史计数。）
- 新文件：`src/tasks.rs`（门面：`task_create(entry,name,stack_words,param,priority)`、`delay_ms/delay_ticks/
  ms_to_ticks/task_yield/ticks/tick_hz/task_count/start_scheduler`；`start_scheduler` 自动补 idle；静态栈池
  `APP_TASK_POOL=6`×4 KiB）、**`user/` 用户代码目录**（`user/mod.rs` 入口 + `user/example.rs` 示例三任务 + `user/README.md`；由 `#[path = "../user/mod.rs"] pub mod application;` 仅 `app` feature 挂载）、
  `docs/app-writing-guide.md`（对照表/示例/硬边界）。`run.sh --app` 跑应用固件；`MAX_TASKS=19`；
  TCB 新增 `app_entry/app_param`（`app_trampoline` 读出并调用 `entry(param)`）。
- 写应用：只改 `user/` 目录（入口 `user/mod.rs` 的 `main()`；可新增文件并 `mod xxx;`），然后 `./run.sh --app --timeout 3`（ARM）或 `./run.sh --arch riscv --app --timeout 3`。
- 边界：KI-030（OPEN）—— 无堆/无任务删除/固定栈池/无超时等待的用户态服务/RISC-V 无 U 模式等。

### 第三轮增量（放在最前面，覆盖下文旧状态）

- 新增 `docs/known-issues.md`：KI-001…KI-024；**发现严重 bug/设计缺陷必须登记，未修复着重标记，
  修复写方案与回归**。当前 OPEN 重点：KI-001（无特权级/按任务隔离）、KI-024（MemManage 只停机）、
  KI-002（锁无超时/防死锁）、KI-004/KI-005（继承边界/链式未实测）、KI-006（release 断言）、KI-016（护栏未默认安装）。
- 第三轮修复：KI-003（`Mutex` 递归/非持有者解锁在 release 静默通过 → `crate::fail_fast` 始终生效）、
  KI-017（注释 8→12）；完成 KI-018（MPU/PMP 探测）。
- 新命令：`./run.sh --neg recursive | unlock-not-owner | mpu-guard`（可选 `--release` / `--arch riscv` /
  `--lang en`；`mpu-guard` 仅 ARM）。判定：日志含 `FAIL-FAST` + 用例名、且不含 `NEG_NOT_DETECTED`。
- 新文件：`src/negative.rs`（负向固件）、`src/arch/armv7m/mpu.rs`（MPU 驱动 + 32 B 无访问护栏 +
  `MemoryManagement` handler）、`docs/logs/m7-protection-log.md`。Cargo feature：`negative`、`neg-recursive`、
  `neg-unlock-not-owner`、`neg-mpu-guard`。
- 实测：ARM `--check --selftest` **22/22**（MPU 开启，debug/release/英文）；RISC-V selftest **22/22**（debug/release）；
  `--neg recursive` ARM debug/release + RISC-V debug/release + 英文全部通过；`--neg unlock-not-owner` 通过；
  `--neg mpu-guard` debug（`MMFAR=0x20000fe4`、`CFSR=0x82`）/release（`MMFAR=0x1fffffe4`）通过；
  变异测试（改回 debug_assert）→ `NEG_NOT_DETECTED`、退出码 1。
- 第三轮续：KI-005 **已修复**（链式继承 4 任务 + `sync.mutex_chained_inheritance` / `sync.mutex_chained_handoff_restores`，22/22；
  变异"只传一级"→ 仅 T21 失败）；同时**发现并修复 KI-025**（ARM 自测失败仍以 QEMU 退出码 0 结束 →
  `console::exit` 非零改传 `0x20023`，失败现在使 `run.sh` 退出码 1）。
- 第三轮续 2：**RISC-V PMP 护栏已落地并负向实测**（`src/arch/riscv32/pmp.rs`，锁定 NAPOT 条目，
  `--arch riscv --neg mpu-guard` → `mcause=7`、`mtval=0x80006bc4`、`FAIL-FAST: …PMP…`；变异 `L=0` → 退出码 1）。
  `neg-mpu-guard` 现两端口均可跑（ARM：MPU 栈护栏；RISC-V：PMP 槽护栏）。
- 第三轮续 3：**非特权线程模式硬件实证** `./run.sh --neg unpriv`（仅 ARM）：MPU 区域 1 Flash `AP=0b110` 可执行、
  区域 2 专用 4 KiB 栈 `AP=0b011`；裸汇编切 MSP → `CONTROL.nPRIV=1` → 读 `PRIV_DATA@0x20000000`；
  结果 `MMFAR=0x20000000`、`CFSR=0x82`（`DACCVIOL|MMARVALID`）、`FAIL-FAST: MemManage…`。变异跳过降权 → 失败。
  同时**发现并修复 KI-026**：`run.sh --neg` 的 `FAIL-FAST` 匹配改为行首 `^FAIL-FAST:`（提示行不再含该 token），
  否则"静默失败"会被误判通过。
- 第三轮续 4：**ARM 非特权任务 + SVC 门最小闭环已实现**：`Task::unprivileged`、`sched::set_unprivileged/
  current_unprivileged/exit_current`、`kernel::syscall`（`SYS_YIELD=0/SYS_EXIT=1/SYS_REPORT=2`，未知号 -1）、
  `arch::armv7m::syscall`（svc 0；r12=号、r0=参数/返回）、`SVCall` 分派（`BOOT_SVC_PENDING` 区分启动跳板）、
  `pendsv_switch→apply_thread_privilege()` 切 `CONTROL.nPRIV`、首任务入口 `CONTROL=2|nPRIV`。自测任务 `unpriv`
  （槽位 16，栈 8 KiB 对齐）+ 断言 `m7.unprivileged_task_syscalls`（入口读 CONTROL 自证 nPRIV=1）。
  **ARM 23/23（debug/release/英文），RISC-V 22/22（该用例 ARM 专属）**；变异不置 nPRIV → 退出码 0xE4FF → 失败。
  `MAX_TASKS=17`。踩坑：`TaskStack` 含 `regs`，4 KiB 区域不够 → 8 KiB 对齐+区域（否则 MMFAR=0x2000c000）。
- **KI-027 已修复（第三轮续 5）**：抓到的现场 `l=0 m=0 lo_eff=6 mid_eff=3 hi=BLOCKED` → 固定 `delay(2)` 窗口到期时
  `pi_lo` 一次没轮到（不是被 mid 抢占）。T19 改为状态驱动：最多 10 拍等 `PI_L_PROGRESS>0`，再多给 1 拍观察；
  失败时打印 `[diag19]`。修复后 30/30 次 ARM debug `23/23`；变异关掉继承重算 → `m=23517`、`20/23`、退出码 1。
  当前 OPEN 列表不再含 KI-027。
- 第三轮续 6：**`SYS_WRITE(ptr,len)` 已实现并做内核侧校验**（`len<=16`、不回绕、`[ptr,ptr+len)` 必须在调用者
  任务栈 `[stack_lower,stack_upper)` 内，否则 -1）；`syscall(nr,a0,a1)` 增 r1、`SVCall` 取帧 `[1]`。
  `unpriv` 任务正向写栈上 `b"KESTREL-USER"`（返回 12、内核捕获 12 字节一致），负向内核 RAM 指针
  `0x2000_0000` 与超长 `0xFFFF_FFF0` 均须 -1；变异去掉范围校验 → 内核读走 4 字节、退出码 0xE405、`22/23`、退出码 1。
  实测 ARM 23/23（debug/release/英文）、RISC-V 22/22、负向通过、warning 0。
- 第三轮续 7：**`SYS_LOCK/SYS_UNLOCK` 已实现**（4 把内核互斥锁 `USER_MUTEXES`，带继承/定向移交；非法 id 或
  非持有者解锁 → -1）。**发现并修复设计缺陷 KI-028**：`Mutex::lock()` 的重试循环在 `SVCall` Handler 模式下
  会让整机挂死（PendSV 无法抢占处理器）→ 新增 `Mutex::lock_once_or_block()`（只登记+阻塞一次后返回）；
  自测新增真阻塞场景：编排者 `kernel_try_lock(2)` 持锁 → `unpriv` 在 `SYS_LOCK(2)` 阻塞（`blocked_obs=true`）
  → T23 放行 → 上报 `0x51A9` → 解锁 → 退出 `0xE417`。实测 ARM 23/23（debug/release/英文）、RISC-V 22/22、
  负向通过、warning 0；变异（被占用时不阻塞直接 -1）→ `0xE40C`、`blocked_obs=false`、`22/23`、退出码 1。
- 第三轮续 8：**KI-024 第一切片（ARM）**——非特权任务触发 MemManage 时，`MemoryManagement` 分支 1 记录
  `task_fault_count/last_task_fault_addr` + `sched::exit_current()` + 返回，异常返回时 PendSV 尾链切换 →
  任务 `Dormant`、其它任务继续。新任务 `unpriv_bad`（槽位 17、MPU 区域 3=8 KiB 栈）与断言
  `m7.fault_terminates_unprivileged_task`（ARM **24/24**；RISC-V 22/22）。变异回整机停机 → 超时、退出码 124。
  特权/内核故障仍停机；被杀任务不释放持有的内核对象（仍 OPEN）。`MAX_TASKS=18`。
- 第三轮续 9：**退出/被终止任务的内核对象清理已实现**：`syscall::release_user_mutexes_for_current()` 代任务释放
  其持有的 `USER_MUTEXES` 锁（累计 `total_released_count()`），接入 `SYS_EXIT` 与 MemManage 终止分支；
  `unpriv_bad` 先 `SYS_LOCK(3)` 再越权，T24 断言 `total_released_count()==1` 且 3 号锁 owner 归 None；
  变异去掉释放 → `lock3_released=false`、`23/24`、退出码 1。ARM 24/24、RISC-V 22/22、warning 0。
- 第三轮续 10：**"内核代任务释放锁 → 定向移交 → 唤醒等待者"已有确定性用例**：`USER_MUTEX_COUNT` 4→8；
  `unpriv_bad` 持 3/1 号锁并阻塞在编排者的 4 号闸门，`unpriv` 阻塞于 1 号锁；T23 分两步放行，内核终止
  `unpriv_bad` 后释放 3 把锁、1 号定向移交唤醒 `unpriv`（上报 0x51AA → 解锁 → 退出 0xE417）；
  断言 `total_released_count()==3`、1/3/4 号 owner 归 None；实测 `waiter1=true gate4=true lock1_free=true`、24/24。
  变异（移交不唤醒）→ 20/24、退出码 1。
- 第三轮续 11：**用户态信号量已实现**：`SYS_SEM_TAKE=6`/`SYS_SEM_GIVE=7`、`USER_SEMS: [Semaphore; 4]`、
  `Semaphore::take_once_or_block()`（Handler 模式只阻塞一次，内核返回 `SYS_RETRY=-2`，用户态包装循环重试）；
  `unpriv` 自给自取 + 非法 id + 在 1 号信号量上阻塞（`waiter_sem=true`）→ 编排者 `kernel_sem_give(1)` 唤醒
  → 上报 `0x51AC` → 退出 `0xE417`；变异（改成非阻塞 try_take）→ `23/24`、退出码 1。ARM 24/24、RISC-V 22/22、warning 0。
- 第三轮续 12（收尾核验）：**KI-029 修复** —— ARM release 偶发 `sched.round_robin_fairness`：现场 `A=160758 B=870864`
  （比 5.4）/ `A=179515 B=1240563`（比 6.9），窗口内切换 9 次；根因是判据用两段不同编译代码的原始迭代次数比 ≤4。
  改为 `lo>0 && hi<=lo*16`；同时把链式继承 T21 的固定 `delay(2)` 改为状态驱动。修复后 release 20/20、debug 10/10 全过。
- 第三轮续 12：**用户态 IPC 队列已实现**：`SYS_Q_SEND=8`/`SYS_Q_RECV=9`、`USER_QUEUES: [Queue<4,1>; 2]`、
  `Queue::send_once_or_block/receive_once_or_block`（Handler 模式只阻塞一次，`SYS_RETRY` 用户态重试）；
  `unpriv` 往返 0x1234、非法 id、空队列阻塞接收（`waiter_q=true`）→ 内核投递 `0xBEEF` 唤醒 → 上报 `0x51AD` →
  退出 0xE417；变异（改成只 try_receive）→ `23/24`、退出码 1。ARM 24/24、RISC-V 22/22、warning 0。
- 下一步：超时锁/超时信号量/超时收发、队列关闭的用户态服务、按任务动态 MPU 区域、
  `SYS_EXIT` 资源清理、MemManage/access fault 终止违规任务（KI-024）、RISC-V U 模式 + `ecall` 分派；
  修复 KI-027；锁超时/防死锁评审（KI-002）；真实芯片端口。

## 1. 已验证事实（不要重做，也不要夸大）

| 项 | 状态 | 证据 |
| --- | --- | --- |
| ARM Cortex-M4 / QEMU mps2-an386 | M1–M7同步已验证；自测 22/22（debug/release/英文），退出码 0 | `docs/logs/m5-m6-log.md`、`docs/logs/m7-sync-log.md` |
| RISC-V RV32IMAC / QEMU virt | 同一内核 + 同一自测 22/22（debug/release/英文） | `docs/riscv-port-log.md`、`docs/logs/m7-sync-log.md` |
| 内核纯度 | `./run.sh --check` 无架构/平台符号 | `run.sh` |
| 构建 warning | ARM（default/selftest/lang-en/selftest）与 RISC-V 均 0 warning | 2026-12-18 实测 |
| M7 保护域切片 | ARM：MPU 已启用（8 区域），栈护栏 + MemManage 负向实测通过；RISC-V：PMP 锁定条目 + access fault 负向实测通过（16 条）；**两端口任务仍特权/M 模式，无任务间隔离** | `docs/logs/m7-protection-log.md` §3/§8、`docs/known-issues.md` KI-001 |
| 真实硬件 / FPU / MMU / x86 等 | **未实现或未验证** | `docs/architecture.md` §8 |

常用命令：`./run.sh --check --selftest`（ARM）、`./run.sh --arch riscv --selftest`（RISC-V）、
`./run.sh --release --selftest`、`./run.sh --lang en --selftest`、`./run.sh --arch riscv --release --selftest`。

## 2. 关键文件地图（只看需要的）

- `src/kernel/sched.rs`：固定优先级调度器。**不变式**：`READY` 位图只含 Ready，Running 位为 0。
  `on_context_saved(saved) -> next` 是唯一切换决策入口；`on_tick() -> bool` 由端口调用。
- `src/kernel/task.rs`：TCB。状态 `Dormant/Ready/Running/Blocked`，等待原因 `WaitKind`，
  原子字段 + `TaskTable<N>` 单次安装槽位。
- `src/kernel/ipc.rs`：`Queue<CAP, WORDS>`（非阻塞/阻塞/超时/关闭/优先级唤醒）+ `TICK_EVENTS`。
  阻塞路径"检查+登记+阻塞"在同一临界区（已修复丢唤醒窗口）。
- `src/kernel/sync.rs`：`Semaphore`（计数、超时 take、give 唤醒最高有效优先级等待者）与
  `Mutex`（非递归、优先级继承、解锁定向移交）。调度器有效优先级重算
  `recompute_effective_priorities` 在互斥锁阻塞/所有唤醒/解锁时调用（O(N²)，不动点）。
- `src/kernel/port.rs`：函数指针钩子 `install(switch, irq_save, irq_restore)`；`critical(f)` 嵌套深度 +
  延迟切换（临界区内 `request_switch` 只置 pending，最外层恢复中断后调用钩子）。
  **只有最外层保存/恢复中断状态**（内层恢复会提前开中断，已修复）。
- `src/kernel/time.rs`：tick 计数、换算、`on_tick()` 发布节拍事件。
- `src/arch/armv7m/`：PendSV 裸汇编（16 字帧，R4–R11 软件帧 + 硬件帧）；SysTick：启动前每拍 pend，
  启动后 `need || !started`；`cpu::{idle, irq_save, irq_restore, request_switch}`。
- `src/arch/riscv32/`：M 模式直启；144 B 陷阱帧；`ecall` 线程同步切换；MIE=0 时只置
  `SWITCH_PENDING`；CLINT mtime 10 MHz / 200 Hz；UART16550；syscon 退出。详见端口记录。
- `src/runtime.rs`：`boot()` → M2 自检 → `selftest::start()` 或 `demo::start()`。
  `spawn(index, name, priority, &'static TaskStack, entry)`；`start_scheduler()`。
- `src/selftest.rs`：16 个静态任务（新增 12 chain_c / 13 chain_b / 14 chain_a / 15 chain_mid 用于链式继承；0 orch7 / 1 idle0 / 2 pre_hi5 / 3 pre_lo1 / 4 rr_a3 /
  5 rr_b3 / 6 resp2 / 7 wakee6 / 8 pi_lo1 / 9 pi_hi6 / 10 pi_mid3 / 11 sem_taker2），
  22 条断言（14 条 M5/M6 + 8 条 sync.*）。只使用中性端口契约，两个 ISA 原样共用。
  **改它必须同时跑两个端口**。`MAX_TASKS = 16`。
- `src/demo.rs`：常驻演示（task0 6 / pulse 4 / task1 3 / logger 2 / idle 0）。logger 是控制台
  服务任务；task0/task1 另有直接的周期诊断输出（回归基线，非实时路径推荐做法）。
- `src/text/{mod,zh,en}.rs`：所有人类可读文本；新增消息需同时补 zh/en。`strs` 模块允许 dead_code。
- `run.sh`：唯一入口；自测看门狗默认 30 s；ARM 用半主机 `SYS_EXIT`，RISC-V 用 syscon。
- 文档：`docs/architecture.md`、`ipc.md`、`realtime.md`、`porting-guide.md`、`m5-m6-log.md`、
  `m7-sync-log.md`、`riscv-port-log.md`；交接 `KestrelOS_handover.md` §15 为最新，后续追加 §16…

## 3. 本轮及后续目标（相对交接文档 §13.7/M7 的剩余项）

> 第三轮更新：第一项"链式继承"仍未做（KI-005）；第二项"M7 保护域"已落第一切片（ARM MPU 护栏），
> 剩余（非特权任务/SVC 门/按任务区域/终止违规任务/RISC-V PMP 强制）见 `KestrelOS_handover.md` §16.4。

1. ~~同步原语~~ **已完成（2026-12-18 第二轮）**：`Semaphore` + 优先级继承 `Mutex` + 定向移交 +
   有效优先级不动点重算（含链式继承 A→B→C 用例与变异判别）；修复嵌套临界区/丢唤醒/移交误判三个真实缺陷；
   ARM 栈升到 1024 字。详见 `docs/logs/m7-sync-log.md`。限制：非递归、无超时/天花板/死锁检测、
   继承只沿互斥锁等待链、仅单层继承有用例、O(N²) 重算。
2. **M7 保护域**：评估 Cortex-M4 MPU（QEMU mps2-an386 是否实现 MPU 需实测）或 RISC-V PMP；
   非特权任务 + 系统调用或至少负向隔离测试（非法访问触发 MemManage/预期异常并被内核处理）。
   若 QEMU 不支持，需如实记录并改为可验证的替代（如软件权限检查/句柄），不能假装已隔离。
3. **真实芯片端口**：STM32F405 起步（时钟树、链接布局、UART、定时器、实板测量），之后 H743/雅特力。
4. **其它 ISA**：x86-64、LoongArch、MIPS 各需独立端口；先确认 Rust target 与 QEMU machine。
5. 始终：每次只加一类能力；更新 selftest 与文档；未实测不写成已支持；保持 `./run.sh --check` 干净。

## 4. 容易踩的坑（已验证过的经验）

- 不要在临界区/陷阱上下文（MIE=0/PRIMASK=1）里直接切换：内核端口层已延迟，端口实现需配合。
- RISC-V：`request_switch` 在陷阱里只置 pending；定时器陷阱先 rearm `mtimecmp`（MTIP 电平）。
- Cortex-M：仅 EXC_RETURN bit2=1（线程用 PSP）才切；启动前 PendSV 走只计数分支。
- QEMU `mps2-an386` 1 kHz 会合并事件，平台取 200 Hz；高宿主负载时 M2 `偏差 >2%` 是抖动不是回归。
- 自测里用"按 kind 收消息"而不是假设顺序/时延；跨任务同步用队列/信号量，不用裸自旋等 tick。
- `Queue`/`Semaphore`/`Mutex` 阻塞必须在**同一个**临界区内完成"检查条件 + 登记等待者 + block_current"，
  否则丢唤醒；嵌套 critical 只在最外层恢复中断（见 `kernel::port`）。
- 互斥锁解锁是定向移交：被唤醒者看到 `owner == 自己` 必须直接认领，不能当递归加锁。
- 新增任务要同步提高 `sched::MAX_TASKS`（当前 8；u32 位图上限 32），并给两个端口都加静态栈。
- 静态栈 RISC-V 与 ARM 当前都是每任务 1024 字（4 KiB）；16 个自测任务同时驻留约 64 KiB。
  格式化输出很吃栈：orch 加用例后曾到 511/512 字并覆盖哨兵（真实溢出）；扩用例后务必看
  `high_water_words()`/`guard_intact()`。
