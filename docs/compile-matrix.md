# 编译验收矩阵（KestrelOS 1.0，任务书 §八）

> 时间：2026-12-26；分支 `release/1.0-completion`；工具链 `cargo/rustc 1.99.1`；Windows + PowerShell。
> 命令模板：`cargo check [--release] --no-default-features --features <F> --target <T> -j 1`
> （`-j 1` 规避本机并行构建偶发的 rustc `0xC0000409` 崩溃，与本仓库代码无关）。
> 每条日志：`docs/evidence/compile-logs/<编号>.log`；汇总：`docs/evidence/compile-logs/SUMMARY.txt`。
> 说明：1.0 验收口径为 **代码实现 + 目标编译（含 release）+ 静态检查**，**不要求**烧录/实机；
> `COMPILE PASS` 不等于硬件验证通过（硬件证据见 `STATUS.md` §2）。

## 1. Debug `cargo check`（默认 feature + 15 组组合 + 独立应用）

| 编号 | 目标三元组 | features | 对应验收项 | 结果 |
| --- | --- | --- | --- | --- |
| D00 | `thumbv7em-none-eabihf` | **默认 feature**（`arch-armv7m,platform-qemu-mps2-an386,hal,board-qemu-mock`） | 默认构建可用 | 见日志 |
| 01 | `riscv32imac-unknown-none-elf` | `platform-qemu-virt-riscv32,selftest` | Kernel 独立（无 `hal`）+ RISC-V 端口 | 见日志 |
| 02 | riscv | `platform-qemu-virt-riscv32` | 同上（演示构建） | 见日志 |
| 03 | riscv | `platform-qemu-virt-riscv32,cs-impl` | `critical-section`（RISC-V 侧） | 见日志 |
| 04 | ARM | `platform-qemu-mps2-an386,hal,selftest,board-qemu-mock` | QEMU ARM + HAL mock | 见日志 |
| 05 | ARM | `platform-stm32f405,hal,app,board-kestrel-f405` | STM32F405 app 路径 | 见日志 |
| 06 | ARM | `platform-stm32f405,hal,selftest,board-kestrel-f405` | STM32F405 自测固件 | 见日志 |
| 07 | ARM | `platform-stm32f407,hal,selftest,board-kestrel-f405` | STM32F407 自测固件 | 见日志 |
| 08 | ARM | `platform-stm32h743,hal,app,board-xh-h743` | STM32H743 app 路径 | 见日志 |
| 09 | ARM | `platform-stm32h743,hal,selftest,board-xh-h743` | STM32H743 自测固件 | 见日志 |
| 10 | ARM | `platform-stm32f405,hal,app,board-kestrel-f405,storage-all` | Storage/VFS（F4） | 见日志 |
| 11 | ARM | `platform-stm32h743,hal,app,board-xh-h743,storage-all` | Storage/VFS（H7） | 见日志 |
| 12 | ARM | `platform-stm32f405,hal,board-kestrel-f405,cs-impl` | `critical-section`（ARM） | 见日志 |
| 13 | ARM | `platform-stm32h743,hal,board-xh-h743,cs-impl` | `critical-section`（ARM/H7） | 见日志 |
| 14 | ARM | `--manifest-path examples/standalone-app/Cargo.toml` | 独立 Cargo 应用接入 | 见日志 |
| 15 | ARM | `platform-qemu-mps2-an386,hal,selftest,board-qemu-mock,storage-all` | Storage/VFS（QEMU 自测固件） | 见日志 |

## 2. Release `cargo check --release`（任务书 §八：release 构建）

| 编号 | 目标 | features | 结果 |
| --- | --- | --- | --- |
| R01 | riscv | `platform-qemu-virt-riscv32,selftest` | 见日志 |
| R02 | ARM | `platform-qemu-mps2-an386,hal,selftest,board-qemu-mock` | 见日志 |
| R03 | ARM | `platform-stm32f405,hal,selftest,board-kestrel-f405` | 见日志 |
| R04 | ARM | `platform-stm32f407,hal,selftest,board-kestrel-f405` | 见日志 |
| R05 | ARM | `platform-stm32h743,hal,selftest,board-xh-h743` | 见日志 |
| R06 | ARM | `platform-stm32h743,hal,app,board-xh-h743,storage-all` | 见日志 |
| R07 | ARM | `--release --manifest-path examples/standalone-app/Cargo.toml` | 见日志 |

> 以上 `rc` 逐条在 `docs/evidence/compile-logs/SUMMARY.txt` 里（`rc=0` 即通过）。
> 本轮 P6 的实际结果见该 SUMMARY 首行与各日志末尾 `exit_code=`。

## 3. 其它静态检查

| 检查 | 说明 |
| --- | --- |
| `no_std` | 库本身就是 `#![no_std]`（`src/lib.rs`），所有组合编译通过即 `no_std` 成立；无 `alloc` |
| 引擎/依赖 | 所有第三方依赖都是可选的（feature 门控）；不启用时默认构建不链接它们 |
| 分层纯度 | kernel/arch 不引用 HAL/平台/板；platform 不引用 board；hal 不引用 board；drivers 不引用寄存器；storage 不引用平台（见 `docs/architecture/audit.md` §4；`./run.sh --check` 的 purity 段另作门禁） |
| 警告 | 允许合理的 unused warning（任务书 §八）；**没有**为消除警告删除保留结构。P6 日志里记录各组合的 warning 计数（见各日志末尾的 `generated N warnings`） |

### 3.1 警告统计（P6 实测）

下表为 23 组日志里 `warning:` 行数与 cargo 末尾 `generated N warnings` 的实测值（同一组合可能多次输出，取计数最大者）。
**没有为消除警告而删除任何预留结构**；未使用的 `pub` 项、预留枚举变体、只读诊断入口一律保留。

| 组合 | `warning:` 行数 | `generated N warnings` |
| --- | --- | --- |
| D00 默认 feature | 0 | 无（0） |
| 01 / 02 / 03 RISC-V | 6 | 5 |
| 04 QEMU ARM selftest | 0 | 无（0） |
| 05 / 06 F405 app / selftest | 35 | 34 |
| 07 F407 selftest | 32 | 31 |
| 08 H743 app | 9 | 8 |
| 09 / 13 H743 selftest / cs-impl | 5 | 4 |
| 10 F405 storage-all | 65 | 64 |
| 11 H743 storage-all | 39 | 38 |
| 12 F405 cs-impl | 35 | 34 |
| 14 / R07 standalone app | 33 | 32 |
| 15 QEMU ARM selftest+storage-all | 31 | 30 |
| R01 RISC-V selftest rel | 6 | 5 |
| R02 QEMU ARM selftest rel | 0 | 无（0） |
| R03 F405 selftest rel | 35 | 34 |
| R04 F407 selftest rel | 32 | 31 |
| R05 H743 selftest rel | 5 | 4 |
| R06 H743 storage-all rel | 39 | 38 |

警告类别以 `unused` 为主（未使用的常量/函数/枚举变体/字段、未读的赋值），另有存储/外设模块里
"预留但 1.0 未接线"的 `dead_code`。**没有**编译错误（`rc=0` 全部 23 组）。

## 4. 与旧版矩阵的差异

- 旧版（Task 1/4 阶段）只列 13 组 debug 组合；本版新增：
  - `D00` 默认 feature 组合（任务书 §八"默认 feature"要求）；
  - `R01–R07` release 组合（任务书 §八"release 构建"要求）；
  - `14` 独立 Cargo 应用与 `15` QEMU ARM storage-all 保留。
- 旧版曾提"F4 组合本轮未触及 F4 代码，沿用同日记录"——本版全部重跑（P2 改了 F4 的 TIM/RCC/platform mod）。
