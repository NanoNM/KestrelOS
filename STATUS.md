# KestrelOS 状态（SSOT —— Single Source of Truth）

> **本文件是唯一的当前状态入口。** 当前分支/HEAD、完成度、构建与测试口径都在这里维护；
> 其它文档一律引用本文件，不再各自维护"当前状态"。
> 最近一次人工更新：2026-12-28（KestrelOS-SKYWARD 1.0.0 发布）。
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
| 项目版本 | **`1.0.0`** —— 「KestrelOS-SKYWARD 红隼RTOS-1.0-天际」，tag `v1.0-skyward`（变更见 `CHANGELOG.md` `[1.0.0] - 2026-12-28`） |
| 当前分支 | `KestrelOS1.0-SKYWARD`（由 `release/1.0-completion@85eb8d8` 切出） |
| 被测源码（本文件更新时的 HEAD） | `85eb8d8`（RT-02.4 优化代码；其后 `ec5f0e8` 起为版本号与发布文档提交，不改源码） |
| 远端 | `https://github.com/NanoNM/KestrelOS.git`；`release/1.0-completion` 已同步到 `85eb8d8`；发布分支 `KestrelOS1.0-SKYWARD` 与 tag `v1.0-skyward` 随 1.0.0 发布推送（见 §9） |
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

> 上表为 1.0.0 发布时（`85eb8d8`）有日志的最近结果；H743 为实机、QEMU 为仿真，分列不混。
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

## 8. 下一步（按任务书）

P0–P6 与 M1、RT-02 / RT-02.4 已全部完成，并以 `1.0.0`（tag `v1.0-skyward`）发布。后续建议顺序：
① RT-02.7：H7 400 MHz VOS0 排查（或把板级 `CLOCK` 改回 64 MHz 后重测）；② RT-02.4 余项：`exit_current` 回收结构、`hi_prio` 口径对齐；
③ F407/F405 接板后补实机回归；④ 飞控业务（PWM/DShot/RC/姿态）为 DEFERRED。

## 9. 远端状态

- `origin/main` 落后本地 `main` 20 个提交（本地 `main` 未推送，`main` 未被本轮改动）。
- `release/1.0-completion` **已推送**并同步到 `85eb8d8`（含 `6853ec7` M1、`34ef360` RT-02、`85eb8d8` RT-02.4）。
- **1.0.0 发布**：分支 `KestrelOS1.0-SKYWARD`（`ec5f0e8` 版本号 + `[1.0.0]` CHANGELOG/STATUS 发布文档）与 tag `v1.0-skyward`
  → 发布时 `git push origin KestrelOS1.0-SKYWARD`、`git push origin v1.0-skyward`，推送后以 `git ls-remote` 复核。
- 不直接改写 `main`（`main` 保持 `0d454f2`，除非最终合并时再处理）。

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
