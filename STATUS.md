# KestrelOS 状态（SSOT —— Single Source of Truth）

> **本文件是唯一的当前状态入口。** 当前分支/HEAD、完成度、构建与测试口径都在这里维护；
> 其它文档一律引用本文件，不再各自维护"当前状态"。
> 最近一次人工更新：2027-01-02（Middleware / OSAL：**O2 KestrelOS Adapter 完成**，QEMU ARM + RISC-V 实跑
> Conformance + 73 项功能检查全过；见 §2、§3、§11）。
> 更早：2027-01-02（O1 契约 + P0/P1 契约修复验证基线，见 §7 第 6 条与 §11）；2026-12-28（KestrelOS-SKYWARD 1.0.0 发布，1.0 已发布基线与证据仍以 `85eb8d8` 为准）。
> 机器记录：`docs/evidence/results.jsonl`（历史实机运行记录，仅供参照，不代表当前 HEAD）。

## 0. 使用规则（每次更新必须遵守）

1. 没有日志证据的项目一律标 `NOT VERIFIED`。
2. 历史测试不能冒充当前测试：历史数字只留在 `docs/known-issues.md`、端口日志与 `docs/evidence/`（标注「当时」）。
3. QEMU 结果不能冒充实机结果：ARM QEMU / RISC-V QEMU / F405 / F407 / H743 分列。
4. 每条测试数字必须绑定被测源码 commit。
5. 不允许多个文档分别维护同一份测试统计。
6. 硬件优先：只有可能影响硬件设备的错误才算「有效错误」；QEMU 偶发错误可归档；每个自测项目跑一次即可。
7. 回归口径：**不修改内核的改动不做 QEMU RISC-V 回归**。判定：diff 触达 `src/kernel/`、`src/arch/`、
   `src/tasks.rs`、`src/runtime.rs` 或 RISC-V 端口 → 跑 RISC-V 回归；只改 HAL/Board/Driver/存储/文档 → 不跑。
8. **KestrelOS 1.0 验收口径（当前阶段）**：以**代码实现 + 目标编译（含 release）+ 静态检查**为验收基准，
   **不要求**接入真实外设、烧录、实机运行与性能测试（任务书 §一.5、§八）。
   `COMPILE PASS` 不等同于硬件验证通过。

## 1. 当前分支、Commit 与版本

| 项 | 值 |
| --- | --- |
| 项目版本 | **`1.0.0`** —— 「KestrelOS-SKYWARD 红隼RTOS-1.0-天际」，tag `v1.0-skyward`（变更见 `CHANGELOG.md` `[1.0.0] - 2026-12-28`）；Middleware/OSAL（含 O2 Adapter）工作**未发布、未升版本号**（累积在 `CHANGELOG.md` `[Unreleased]`） |
| 当前分支 | `main`（本地与 `origin/main` 一致，均已包含 O2 Adapter 提交 `807e7b7`；1.0 发布分支 `KestrelOS1.0-SKYWARD` 与 tag `v1.0-skyward` 为已发布基线） |
| 被测源码（本文件更新时的 HEAD） | `807e7b7`（`main`，**工作树干净**；OSAL P0/P1 已通过 `b2fb88e`、`f5e92ba` 合并进 `main`，O2 Adapter/装配固件/证据为 `807e7b7`）。1.0 已发布基线仍为 `85eb8d8` |
| 远端 | `https://github.com/NanoNM/KestrelOS.git`；`release/1.0-completion` 已同步到 `85eb8d8`；发布分支 `KestrelOS1.0-SKYWARD` 与 tag `v1.0-skyward` 随 1.0.0 发布推送（见 §9）。**当前**：`git rev-parse HEAD origin/main` 同为 `807e7b7`（本地跟踪引用与 HEAD 一致；本轮未 `git fetch` 复核远端服务器） |
| 工具链 | cargo/rustc `1.99.1`；目标 `thumbv7em-none-eabihf`、`riscv32imac-unknown-none-elf` |
| 探针 | **有探针**：CMSIS-DAP_LU（`probe-rs 0.32.0`，`--chip STM32H743ZI`；2026-12-28 复核）；H743 实机可复测，F407/F405 板未接线 → 仅编译，实机 `NOT VERIFIED` |

## 2. 测试基线（只列有日志的最近结果）

| 平台/模式 | 结果 | 被测 commit | 证据 |
| --- | --- | --- | --- |
| H743 release selftest（默认） | **94/94** | `85eb8d8` | `docs/evidence/h743-rt02-default-selftest-20261228-1813.log` |
| H743 release `m1-selftest`（RT-02.4 验收构建，非 rt-profile，64 MHz + `h743-clk64`） | **122/122** | `85eb8d8` | `docs/evidence/h743-rt02-m1selftest-122of122-20261228-1837.log` |
| H743 release `m1-selftest,m1-soak`（75 s） | **123/123**（`err_permille=0 lost_sync=0 non_monotonic=0`） | `85eb8d8` | `docs/evidence/h743-rt02-soak-123-of-123-20261228-1836.log` |
| H743 `rt-profile` 分段归因（最终） | **120/120**（3 项绝对时长判据按口径不在此构建评估） | `85eb8d8` | `docs/evidence/h743-rt02-profile-final-20261228-1812.log` |
| QEMU ARM selftest（默认 + hal + mock 板） | **68/68** | `85eb8d8` | `docs/evidence/qemu-arm-selftest-rt02-20261228.log` |
| QEMU RISC-V selftest | **36/36** | `85eb8d8` | `docs/evidence/qemu-riscv-selftest-rt02-20261228.log` |
| F407 / F405 release（默认 + `m1-selftest`） | 编译 rc=0；实机 **NOT VERIFIED**（板未接线） | `85eb8d8` | — |
| H743 W25N01GV SPI NAND（`--app`/`app-nand`） | **PASS**（ID EF AA 21、擦/写/读回 CRC 一致、ECC Clean；500 kHz 与 8 MHz 两档） | `734b404` | `docs/evidence/h743-nand-w25n01gv-rw-8mhz-20261226-192501.log` |
| F407 release selftest（历史，工作树） | 109/109（12-27 21:45，J-Link） | 工作树（后并入 `6853ec7`） | `docs/evidence/f407-release-selftest-20261227-214510.log` |
| **宿主机** `middleware/OSAL` 单元 + 契约测试（`cargo test --target x86_64-pc-windows-gnu`；**非 QEMU、非实机**） | **34/34**（23 单元 + 11 契约；0 failed；2 项 doctest 标记 ignore） | `807e7b7`（`main`） | `middleware/Kestrelos-adapter/evidence/osal-host-test.log` |
| **QEMU ARM** OSAL Conformance 固件（`kestrelos-adapter-conformance`：`conformance::audit` + 73 项功能检查；`mps2-an386`/Cortex-M4，semihosting 退出码） | **PASS**：`audit checked=7 failed=0`、`SUMMARY passed=73 total=73`、QEMU 退出码 0 | `807e7b7`（`main`） | `middleware/Kestrelos-adapter/evidence/conformance-qemu-arm.log` |
| **QEMU RISC-V** 同一 Conformance 固件（`virt`/RV32IMAC，syscon test-finisher 退出码） | **PASS**：`audit checked=7 failed=0`、`SUMMARY passed=73 total=73`、QEMU 退出码 0 | `807e7b7`（`main`） | `middleware/Kestrelos-adapter/evidence/conformance-qemu-riscv.log` |

> 上表前 9 行为 1.0.0 发布时（`85eb8d8`）有日志的最近结果；H743 为实机、QEMU 为仿真，分列不混。
> 最后 3 行是 1.0 之后的 Middleware/OSAL 工作，绑定 `807e7b7`（`main`）：
> - 宿主机测试只证明 OSAL 契约自身自洽（`middleware/OSAL/tests/contract.rs` 里的 `MockOs`）；
> - 两行 QEMU 是 **OS 级**证据：装配固件 `middleware/Kestrelos-adapter/conformance/` 把
>   `kestrel`（OS）+ `kestrelos-adapter` + `kestrel-osal` 链进固件，在**真实任务上下文**里跑
>   `conformance::audit(&adapter)` 与 73 项功能检查（Task/Sync/IPC/Time/Memory/Critical/Diagnostics），
>   覆盖跨任务调度、信号量唤醒、任务删除与句柄回收、队列满/空/超时/关闭、事件组位语义等；
> - 仍未验证：**F405/F407/H743 实机上跑 Adapter**（`NOT VERIFIED`，本轮只有 QEMU 两端口）；
>   ISR 上下文路径（`ISR_CONTEXT_DETECT` 未声明，见 §7 第 5 条）；优先级继承/超时精度的时序断言。
> 更早的历史数字（F405 89/89 @`eaef34a`、F407 `e4bc1d5` 一次 FAIL 等）留在 `docs/evidence/`，不冒充当前结果。
> **RT-02.4 验收口径**（非 `rt-profile` 的 `m1-selftest` 构建，64 MHz，无 Cache）：SysTick ISR 最长 **44 µs**（2831 cycles，<50）、最长关中断 **13 µs**（850 cycles，<15）、1 kHz 抖动 **±3 µs**（221 cycles，±5）、Tickless **0‰**（≤5‰）；新增基准：纯 ISR→任务唤醒 56 µs、请求 API 往返 130/133/167 µs。详见 `docs/architecture/rt-02-optimization.md` §9。

## 3. 编译验收（1.0 的主口径）

| 组合 | 目标 | 结果 | 证据 |
| --- | --- | --- | --- |
| 01–03 | RISC-V（无 `hal` / `selftest` / `cs-impl`） | rc=0 | `docs/evidence/compile-logs/` |
| 04、15 | QEMU ARM（selftest / selftest+storage-all） | rc=0 | 同上 |
| 05、06、10、12 | STM32F405（app / selftest / storage-all / cs-impl） | rc=0 | 同上 |
| 07 | STM32F407（selftest） | rc=0 | 同上 |
| 08、09、11、13 | STM32H743（app / selftest / storage-all / cs-impl） | rc=0 | 同上 |
| 14 | 独立 Cargo 应用 `examples/standalone-app` | rc=0 | 同上 |
| D00 | 默认 feature 构建（`--no-default-features` 反向：不带 feature 的裸库） | rc=0 | `docs/evidence/compile-logs/D00-default.log` |
| R01–R07 | release 构建（RISC-V selftest / QEMU ARM selftest / F405 selftest / F407 selftest / H743 selftest / H743 storage-all / standalone app） | 全部 rc=0 | `docs/evidence/compile-logs/R0*.log`，汇总见 `SUMMARY.txt` |

**1.0 之后的增量（Middleware/OSAL，`main` @ `807e7b7`，工作树干净）**：

| 组合 | 目标 | 结果 | 证据 |
| --- | --- | --- | --- |
| `middleware/OSAL` 契约 crate | `thumbv7em-none-eabihf` | rc=0 | `middleware/OSAL/evidence/o1-verification-30d43cf.log` |
| `middleware/OSAL` 契约 crate | `riscv32imac-unknown-none-elf` | rc=0 | 同上 |
| 根 crate `cargo check`（默认 feature；**已移除** `kestrel-osal` 依赖与 `osal` feature） | 默认 `thumbv7em-none-eabihf` | rc=0（28 warnings，均为既有 unused 类，警告口径见 `docs/compile-matrix.md` §3.1） | `middleware/Kestrelos-adapter/evidence/root-arm-check.log` |
| 根 crate `cargo check --release`（默认 feature） | 同上 | rc=0（同 28 warnings） | `middleware/Kestrelos-adapter/evidence/root-arm-release-check.log` |
| 根 crate `cargo check --target riscv32imac-unknown-none-elf --no-default-features --features arch-riscv32,platform-qemu-virt-riscv32,hal,board-qemu-mock` | `riscv32imac-unknown-none-elf` | rc=0（27 warnings） | `middleware/Kestrelos-adapter/evidence/root-riscv-check.log` |
| **Adapter 独立 lib crate** `cargo check --manifest-path middleware/Kestrelos-adapter/Cargo.toml`（依赖 `kestrel-osal` + `kestrel`；feature `arm-qemu`） | `thumbv7em-none-eabihf` | rc=0（28 warnings，含根包警告；Adapter 自身 0 warning） | `middleware/Kestrelos-adapter/evidence/adapter-arm-check.log` |
| **Adapter 独立 lib crate**（`--no-default-features --features riscv-qemu`） | `riscv32imac-unknown-none-elf` | rc=0（27 warnings） | `middleware/Kestrelos-adapter/evidence/adapter-riscv-check.log` |
| **装配固件** `cargo build --manifest-path middleware/Kestrelos-adapter/conformance/Cargo.toml --bin osal-conformance-arm` / `--bin osal-conformance-riscv --target riscv32imac-unknown-none-elf --no-default-features --features riscv` | ARM / RISC-V | 均 rc=0，并**已在 QEMU 实跑**（见 §2 两行 PASS） | `middleware/Kestrelos-adapter/evidence/conformance-qemu-{arm,riscv}.log` |
| 仓库纯度门禁 `./run.sh --check`（**用户在沙箱外手动执行**；agent 在本机无法启动 bash：`couldn't create signal pipe, Win32 error 5`） | — | **整体 FAIL**：阶段 1（kernel 架构解耦）**PASS**、阶段 2（HAL 分层纯度）**PASS**、阶段 3（Board/Driver 与 applications 纯度）**FAIL**；脚本在第一个失败处 `exit 1`，**之后的阶段（含跨 ISA 驱动独立性编译检查）本次未执行** | `middleware/OSAL/evidence/o1-verification-30d43cf.log`（第 6 项，含原始输出） |

> `middleware/Kestrelos-adapter/evidence/summary.txt` 是上述六条构建命令的汇总（全部 `exit=0`）。

> 门禁失败项定位（**既有问题，非本分支引入**）：唯一命中行是 `applications/examples/pwm_pa3_app.rs:56`
> 的 `crate::platform::stm32h743::gpio::alt_config(pin)`（PA3 PWM 演示的引脚配置读回诊断），
> 触发 `applications/` 纯度 grep `platform::stm32|read_volatile|write_volatile|Pin::new`。
> 来源提交 `6853ec7`（M1 Flight Readiness / TIMER-PWM 收尾），`git merge-base --is-ancestor 6853ec7 main` = 0，
> 即该行在 `main` 上同样存在；本分支相对 `main` 只改动 6 个文件（全部在 `middleware/OSAL/` 下）。
> 本轮决定：**登记为已知问题、暂不修**（修复需改 HAL 与实机验收固件，超出 OSAL P0 范围）。
> 因此 `./run.sh --check` **不得记为 PASS**。
>
> 另：`docs/evidence/compile-logs/` 目录在本机 ACL 下不可写（PowerShell 写入被拒），本轮证据日志落在
> `middleware/OSAL/evidence/`，不并入 1.0 的 compile-logs 索引。
> `middleware/OSAL/evidence/o1-verification-20270102.log` 是 **P0 修复之前**（`35227e5` 工作树）的旧记录，仅作历史，不代表当前 HEAD。

纯度为门禁，不随 1.0 改变：`./run.sh --check` 的 purity 段覆盖 kernel/arch/platform/hal/drivers/boards/applications
分层约束（H7 新模块另有 grep 复核，见 `docs/architecture/audit.md` §4）。

## 4. KestrelOS 1.0 收尾进度（P0–P6）

| 阶段 | 内容 | 状态 | 交付物 |
| --- | --- | --- | --- |
| P0 | 仓库状态与架构审计 | **完成** | `docs/architecture/audit.md`、`docs/architecture/support-matrix.md`、本文件 |
| P1 | Kernel 1.0 完整性收尾（K1–K12 与 KI 逐项定级） | **完成** | `docs/architecture/kernel-1.0-report.md` |
| P2 | F4/H7 Platform/HAL/Board/Driver 完善 | **完成**（PWM/ADC/RTC 已实现并编译通过，均未实机验证） | `docs/architecture/stm32-peripherals-p2-20261226.md`、`f4-h7-support-matrix.md`、`support-matrix.md` §2–§3 |
| P3 | 成熟组件整合 + embedded-io 改造 | **完成**（改造 `6038282`；11 个候选组件逐项复核，bitflags/static_cell 判未采用并列出理由） | `docs/architecture/embedded-io-report.md`、`docs/dependency-selection.md` §6 |
| P4 | TF/NOR/NAND/VFS 架构 | **完成**（TF FAT32 / SPI NOR LittleFS / NAND SEC-DED+FTL / VFS 均已实现，QEMU 内存介质自测 8 项通过；真实器件 NOT VERIFIED） | `docs/architecture/storage-design.md`、`docs/architecture/vfs-usage.md` |
| P5 | 精简与独立接入 | **完成**（删死 feature `storage-selftest-nor`；独立 Cargo 应用 `examples/standalone-app` 仅以 path 依赖引用本仓库，debug/release 均编译通过） | 该目录 + `README.md`、`docs/architecture/vfs-usage.md` |
| P6 | 全目标编译验收（含 release） | **完成**（D00 + 01–15 + R01–R07 共 23 组全部 rc=0；仅允许 unused 类警告，未删任何预留结构） | `docs/compile-matrix.md`、`docs/evidence/compile-logs/`（含 `SUMMARY.txt`） |

## 5. 各层现状（一句话版，明细见 `docs/architecture/support-matrix.md`）

- **Kernel**：任务/调度/IPC/时间/内存/保护域均已实现并双 ISA 编译；逐项定级见 P1 报告。
- **Platform**：STM32F4 与 STM32H743 都覆盖 GPIO/I2C/SPI/UART/TIM/PWM/ADC/RTC/EXTI/IWDG/DMA/Clock（P2 补齐 PWM/ADC/RTC）；
  H7 的 400 MHz VOS0 仍未实现（RT-02.7 排查中：写 VOS 后 `VOSRDY` 恒 0；64 MHz 基线测量用 `h743-clk64` 覆盖）。
- **HAL**：GPIO/EXTI/UART(embedded-io)/SPI/I2C/DMA/TIM/PWM(`embedded-hal` 1.0 `SetDutyCycle`)/ADC/RTC/WDG/Delay/Clock 全部实现。
  新外设（PWM/ADC/RTC 及 H7 各外设）**均未实机验证**。
- **Board**：`kestrel_f405`、`XHH743`（只描述 I2C1，其余接线未知不虚构）、`qemu_mock`。
- **Driver**：`jedec_id`、`dps310`、`bmp388`（用户自写，保留原样）。
- **Storage**：SPI NOR + LittleFS、TF/SD + FAT32、NAND FTL（SEC-DED + 坏块 + 磨损均衡）、参数存储、VFS 全部实现，
  QEMU 内存介质行为自测通过；真实器件 `NOT VERIFIED`。
  **例外（2026-12-26 实机）**：`storage::spi_nand::W25n01gv`（W25N01GV，H743 SPI3：PC10/PC11/PB2 + CS PA15）
  复位/读 ID/开 ECC/擦块/写文件记录/读回校验在 H743 实机通过（8 MHz 与 500 kHz）。这是**单文件记录**演示，
  不是通用文件系统；`storage::nand` 的 FTL 仍写死 512 B 页 / 32 页每块，未接这颗芯片。
- **Middleware / OSAL**（`middleware/`，O1 + P0/P1 契约修复 + **O2 KestrelOS Adapter 已完成**）：
  ① 契约 crate `kestrel-osal`（零依赖、`no_std`、无动态内存；8 个能力 trait + 聚合 `Osal` + 能力声明 +
  一致性审计）与权威规范 `middleware/OSAL/design.md`；
  ② **Adapter** `middleware/Kestrelos-adapter/`：独立 lib crate（`Cargo.toml` + `src/lib.rs`，`#![no_std]`），
  **依赖 `kestrel-osal` + `kestrel`（OS lib）**；根 crate 不引用 OSAL/Adapter（无 `osal` feature、
  无 `kestrel-osal` 依赖），依赖方向单向无环。实现全部 8 个 OSAL 子 trait（能力声明见 §11）；
  静态对象池：任务 8 / 互斥锁 8 / 信号量 8 / 事件组 8 / IPC 队列 12（`CAP∈{1,4,8}`×`WORDS∈{2,4,8,16}`）；
  ③ 装配固件 `middleware/Kestrelos-adapter/conformance/` 在 **QEMU ARM 与 QEMU RISC-V 实跑**
  `conformance::audit`（`checked=7 failed=0`）+ 73 项功能检查，**73/73 PASS**（§2、§3）。
  M1–M5 中间件模块**未开始**；F405/F407/H743 实机跑 Adapter **NOT VERIFIED**；
  `src/kernel/`/`src/arch/` 未引用 `kestrel_osal`（Kernel 不依赖 OSAL）。
  仓库纯度门禁整体 FAIL 是 `main` 上既有的 `applications` 违规所致（§7 第 6 条）。详见 §11。

## 6. 已取消 / 历史降级项

- 自建串口 `Read/Write/Error` trait 已删除（Task 3，`6038282`），改用 `embedded-io`；剩余 `SerialPort`/`IoState`/`RingBuffer`
  是中断机制，不是重复 I/O trait。
- `storage-selftest-nor` feature 已删除（死配置，P0 修正）。
- 飞控业务（PWM/DShot/RC/IMU 业务/姿态解算）与 SMP/死锁检测/优先级天花板：**DEFERRED**（1.0 非必需）。

## 7. 阻塞与风险

1. F407/F405 板未接线：F407 最近一次实机是 12-27 21:45 的工作树 109/109（`docs/evidence/f407-release-selftest-20261227-214510.log`）；更早 `e4bc1d5` 的 FAIL 记录保留，不宣称已修；M1 / RT-02.4 新增断言未在 F407 实机复测。
2. H7 400 MHz VOS0 未实现（RT-02.7）：板级 `boards/XHH743/config.rs` 的 `CLOCK=400MHz` 会回退 64 MHz；64 MHz 测量/回归统一加 `h743-clk64` feature（不改用户板级文件）。
3. RT-02.4 已知余项：任务销毁 `exit_current` 关中断约 62 µs（`release_mutexes_owned_by` + `reclaim::sweep` 全表扫描）；`hi_prio` 50 µs 与任务书原始 20 µs 目标有差距；D-Cache 默认不开（需逐驱动核对 DMA 一致性）。
4. F4 外设方向 DMA 数据面历史未通过（`Timeout`/`Err(Bus)`），见 `docs/known-issues.md`；H7 外设状态以 `docs/architecture/flight-readiness-m1-completion.md` 与 `docs/evidence/` 为准，引脚 AF 表未离线逐行核对原始 PDF。
5. Middleware/OSAL（`main` @ `807e7b7`，已提交）：① O2 Adapter 已完成，**证据为 QEMU ARM + QEMU RISC-V 两端口**（`conformance::audit` 7/7 + 73/73 功能检查），**F405/F407/H743 实机 NOT VERIFIED**；② `ISR_CONTEXT_DETECT` **未声明**（RISC-V 端口未注册 `kernel::port::install_in_isr` 钩子，同一份 Adapter 不能对两端口都保证），按契约 `CriticalOps::in_isr()` 恒返回 `false`，Adapter 内部的 `WrongContext` 判定用内核钩子——在 RISC-V 上退化为不判定，ISR 中误调阻塞 API 不会被识别（待登记 `docs/known-issues.md`，见 `middleware/OSAL/design.md` §7.2 与 `middleware/Kestrelos-adapter/guide.md` §11）；③ `MEMORY`（无堆）与 `IPC_DELETE`（内核队列只能 close、不能删除）如实不声明；④ 同步对象/队列槽位**一次性**（内核无删除接口），用尽返回 `ResourceExhausted`；⑤ `reset_stats` 只清 Adapter 自己的时间倒退计数（内核计数器无清零接口）；⑥ OSAL 的"定长槽 + 变长载荷"IPC 缺口已按静态类型槽方案落地（消息首字 = 长度，`slot_bytes` 向上取整到档位，`capacity`/`slot_bytes` 超上限 → `InvalidParameter`；`queue_close` 后收发显式返回 `Closed`）。
6. **`./run.sh --check` 当前为 FAIL（既有门禁失败，`main` 上同样存在，本轮不修）**：`applications/examples/pwm_pa3_app.rs:56` 直接调用 `crate::platform::stm32h743::gpio::alt_config(pin)`，命中 `applications/` 纯度规则（application 不得触碰 platform 寄存器适配器）。来源提交 `6853ec7`（M1）；kernel / HAL / Board-Driver 三段纯度检查均 PASS，脚本在 applications 段 `exit 1`，**后续阶段（跨 ISA 驱动独立性编译）目前无法通过该脚本到达**（本分支已用同参数 `cargo check` 单独验证 rc=0）。修复方向（已评审、未实施）：在 `src/hal/stm32h743/gpio.rs` 提供同名读回入口转调 platform，应用改调 HAL；或删除该诊断行。涉及 HAL 与 PWM 实机验收固件，需单独授权与复测。

## 8. 下一步（按任务书）

P0–P6 与 M1、RT-02 / RT-02.4 已全部完成，并以 `1.0.0`（tag `v1.0-skyward`）发布。后续建议顺序：
① RT-02.7：H7 400 MHz VOS0 排查（或把板级 `CLOCK` 改回 64 MHz 后重测）；② RT-02.4 余项：`exit_current` 回收结构、`hi_prio` 口径对齐；
③ F407/F405 接板后补实机回归；④ 飞控业务（PWM/DShot/RC/姿态）为 DEFERRED。

Middleware 线（与上面并行，互不影响 1.0 基线）：
⑤ **O2 KestrelOS Adapter**：**已完成**（`main` @ `807e7b7`）——落地为独立 lib crate
`middleware/Kestrelos-adapter/`（依赖 `kestrel-osal` + `kestrel`；根 crate 不含 `osal` feature、不依赖
`kestrel-osal`，无循环依赖）；全部 8 个 OSAL 子 trait 实现，能力声明与依赖闭合由编译期 `const` 断言检查；
⑥ O2 的验收：**已完成** —— 装配固件 `middleware/Kestrelos-adapter/conformance/` 在 QEMU ARM / QEMU RISC-V
实跑 `conformance::audit`（7/7）+ 73 项功能检查（73/73 PASS）；**F405/F407/H743 实机未跑（NOT VERIFIED）**；
把 `conformance::audit` 常驻 `selftest` 需要根 crate 重新引入对 Adapter 的依赖（会破坏单向无环），故不这样做；
⑦ O3 之后按 `middleware/OSAL/guide.md` §7 的阶段表推进 M1 Message Bus → M2 Device Manager → M3 Work Queue → M4 Parameter → M5 Time & Health（里程碑目标与验收项见 `middleware/guide.md` §3）。
⑧ OSAL 评审后遗留的 P1 项：**已收口**（`b2fb88e` 加入 `IPC_DELETE` 能力标志、`Capabilities::DEPENDENCIES`
依赖表与 `dependency_violations`、审计的依赖闭合检查、`DIAG_INTERNAL_TASKS` 文档修正、`CONTRACT_MINOR` 1）。
仍待办：判错优先级约定、零长度消息规则、上下文矩阵单一权威、文档职责统一（见 `middleware/OSAL/design.md` §10）。
⑨ 既有门禁失败（`applications/examples/pwm_pa3_app.rs:56`，来源 `6853ec7`）：需要单独授权后修（HAL 读回入口或删诊断行），修后须重跑 `bash ./run.sh --check` 并复测 PWM 实机固件。
⑩ `./run.sh --check` 尚未纳入"`src/kernel/`/`src/arch/` 不得引用 `kestrel_osal`"的机械检查（当前由人工 grep 确认，见 §11 末）。

## 9. 远端状态

- `main` 与 `origin/main` 同为 `807e7b7`（本地跟踪引用，本轮未 `git fetch` 复核远端服务器）；
  该提交包含 OSAL P0/P1 合并（`f5e92ba` 之前）与 O2 Adapter + 装配固件 + 证据。
- `release/1.0-completion` **已推送**并同步到 `85eb8d8`（含 `6853ec7` M1、`34ef360` RT-02、`85eb8d8` RT-02.4）。
- **1.0.0 发布**：分支 `KestrelOS1.0-SKYWARD`（`ec5f0e8` 版本号 + `[1.0.0]` CHANGELOG/STATUS 发布文档）与 tag `v1.0-skyward`
  → 发布时 `git push origin KestrelOS1.0-SKYWARD`、`git push origin v1.0-skyward`，推送后以 `git ls-remote` 复核。
- 不直接改写 `main`（1.0 发布前 `main` 保持 `0d454f2`；现已随 OSAL 工作前进到 `807e7b7`）。

## 10. 参考入口

| 文档 | 用途 |
| --- | --- |
| `docs/architecture/audit.md` | P0 审计（仓库状态、层清单、feature/依赖、重复/占位） |
| `docs/architecture/support-matrix.md` | 1.0 统一支持矩阵（状态词口径） |
| `docs/architecture/kernel-1.0-report.md` | Kernel 1.0 完整性报告（K1–K12 逐项） |
| `docs/architecture/f4-h7-support-matrix.md` | F4/H7 逐外设 + 端口差异明细 |
| `docs/architecture/storage-design.md` | 存储子系统架构 |
| `docs/architecture/vfs-usage.md` | VFS 使用文档 |
| `docs/dependency-selection.md` | 组件选型与许可证 |
| `docs/compile-matrix.md` | 编译矩阵与日志索引 |
| `docs/known-issues.md` | 全部 KI 与历史证据 |
| `docs/architecture/rt-02-optimization.md` | RT-02 / RT-02.4 实时性优化记录与验收（§9–§14） |
| `docs/architecture/rt-02.4-audit.md` | RT-02.4 并发审计与不变式 I1–I7 |
| `docs/architecture/rt-02-profile.md` | RT-02 第一阶段分段剖析报告 |
| `middleware/OSAL/design.md` | **OSAL 接口规范**（权威契约：不变量、语义、上下文规则、能力矩阵、KestrelOS Adapter 映射规范、验收与测试计划） |
| `middleware/guide.md`、`middleware/OSAL/guide.md` | Middleware 研发大纲（M1–M5）与设计指南（含 OSAL 职责边界） |
| `middleware/OSAL/README.md` | OSAL 契约速览（trait、语义、能力标志/依赖闭合、审计、测试命令） |
| `middleware/OSAL/evidence/` | OSAL 契约的验证日志（`o1-verification-30d43cf.log`；`o1-verification-20270102.log` 为 P0 前旧记录） |
| `middleware/Kestrelos-adapter/README.md` | Adapter 速览（依赖方向、用法、OSAL→Kernel 映射、静态容量/IPC、构建与 QEMU 实跑、已知边界） |
| `middleware/Kestrelos-adapter/guide.md` | Adapter 设计文档（§7 目录/依赖方向、§11 能力声明、静态容量、已知边界） |
| `middleware/Kestrelos-adapter/conformance/README.md` | **Conformance 测试固件说明**（测试如何完成：启动流程、审计 7 项、73 项功能检查分组、构建运行、栈/opt-level 说明） |
| `middleware/Kestrelos-adapter/evidence/` | Adapter 构建矩阵（6 条 `exit=0`）与 QEMU Conformance 实跑日志（ARM/RISC-V 各 73/73 PASS） |

## 11. Middleware（OSAL）进度

> 已合入 `main`（HEAD `807e7b7`，工作树干净）；**未发布**（版本号仍 `1.0.0`，变更累积在 `CHANGELOG.md` `[Unreleased]`）。
> 1.0 已发布基线（`85eb8d8`）与其证据不受影响。

| 阶段 | 内容 | 状态 | 交付物 |
| --- | --- | --- | --- |
| O1 | OSAL Core（跨 OS 契约） | **完成**：IMPLEMENTED + COMPILE PASS（契约 crate 两个固件目标）；宿主机 **34/34**（23 单元 + 11 契约）；P0 契约修复三项 + P1 依赖闭合（`b2fb88e`）已并入；仓库纯度门禁整体 FAIL（既有 applications 违规，见 §7 第 6 条） | `middleware/OSAL/src/`、`tests/contract.rs`、`design.md`、`evidence/o1-verification-30d43cf.log` |
| O2 | KestrelOS Adapter（映射到内核公共接口） | **完成**：IMPLEMENTED + COMPILE PASS（ARM/RISC-V，Adapter 独立 lib crate）+ **QEMU ARM / QEMU RISC-V 实跑 PASS**（`conformance::audit` 7/7、73/73 功能检查）；能力：声明 MANDATORY（TASK/TIME_MONOTONIC/TIME_DELAY/CRITICAL/DIAG_LOG）+ TASK_EXTERNAL_DELETE、TASK_PRIORITY_SET、MUTEX、MUTEX_PRIORITY_INHERITANCE、SEMAPHORE、EVENT、IPC、IPC_FROM_ISR、IPC_CLOSE、DIAG_TASKS、DIAG_INTERNAL_TASKS、ATOMIC_U64（按目标属性）；**不声明** MEMORY、IPC_DELETE、ISR_CONTEXT_DETECT；**F405/F407/H743 实机 NOT VERIFIED** | `middleware/Kestrelos-adapter/src/`、`Cargo.toml`、`guide.md`、`conformance/`（装配固件）、`evidence/` |
| O3 | Middleware 基础框架（模块公共接口） | **未开始** | — |
| M1 | Message Bus | **未开始** | `middleware/guide.md` §3 |
| M2 | Device Manager | **未开始** | 同上 |
| M3 | Work Queue | **未开始** | 同上 |
| M4 | Parameter System | **未开始** | 同上 |
| M5 | Time Service & Health Monitor | **未开始** | 同上 |
| O4 | 第二个 OS Adapter（验证跨 OS 可移植） | **未开始** | — |

边界约束（门禁，尚需机械检查）：`src/kernel/`、`src/arch/` **不得**引用 `kestrel_osal` 或 Adapter；
Middleware Core **不得**直接 `use kestrel::kernel::*`，只依赖 `kestrel_osal`。当前三条都成立：
① `src/kernel/`、`src/arch/` 无 `kestrel_osal` 引用；② 根 crate `Cargo.toml` 无 `kestrel-osal`、无 `osal` feature，
`src/lib.rs` 无 Adapter 挂载（Adapter 是独立 lib crate，依赖 `kestrel` + `kestrel-osal`）；③ Adapter 之外还没有
Middleware 代码。`./run.sh --check` 尚未纳入这条 grep（见 §8 ⑩）。
