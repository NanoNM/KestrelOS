# 全部目标编译验收记录（任务书 §四.5）

> 时间：2026-12-26；工具链 `cargo 1.99.1 / rustc 1.99.1`（`+stable`）；平台 Windows + Git Bash。
> 命令模板：`cargo +stable check --no-default-features --features <F> --target <T>`（`-j 1`，
> 规避本机并行构建偶发的 rustc 0xC0000409 崩溃；该崩溃重跑即过，与本仓库代码无关）。
> 每条日志：`docs/evidence/compile-logs/<编号>.log`，汇总：`compile-logs/SUMMARY.txt`。

## 1. 结果总计

13 组组合 + 1 个独立 Cargo 应用全部 `rc=0`（无 error）。

> **2026-12-26 追加（H7 外设第二批 USART/SPI/TIM/Clock 之后；第三批 EXTI/IWDG 之后组合 05/06/08/09/11/13/14 再次重跑 rc=0）**：组合 08/09/11/13/14 已**重跑**
> `rc=0`，日志同名覆盖；F4 侧代码本轮未改动，05/06/07/10/12 沿用同日记录。
> H7 新增外设全部 `NOT VERIFIED`（无器件、无探针），限制清单见
> `docs/architecture/stm32h743-peripherals-20261226.md`。

| 编号 | 目标三元组 | features | 对应验收项 | 结果 |
| --- | --- | --- | --- | --- |
| 01 | `riscv32imac-unknown-none-elf` | `platform-qemu-virt-riscv32,selftest` | Kernel + RISC-V 端口（第二 ISA） | rc=0 |
| 02 | riscv | `platform-qemu-virt-riscv32` | 同上（默认演示构建） | rc=0 |
| 03 | riscv | `platform-qemu-virt-riscv32,cs-impl` | `critical-section` 适配（RISC-V 侧） | rc=0 |
| 04 | `thumbv7em-none-eabihf` | `platform-qemu-mps2-an386,hal,selftest,board-qemu-mock` | QEMU ARM + HAL mock | rc=0 |
| 05 | ARM | `platform-stm32f405,hal,app,board-kestrel-f405` | F4 Platform/HAL/Board/Driver（app 路径） | rc=0 |
| 06 | ARM | `platform-stm32f405,hal,selftest,board-kestrel-f405` | F4 自测固件 | rc=0 |
| 07 | ARM | `platform-stm32f407,hal,selftest,board-kestrel-f405` | F407 自测固件 | rc=0 |
| 08 | ARM | `platform-stm32h743,hal,app,board-xh-h743` | H7 Platform/HAL/Board（app 路径） | rc=0 |
| 09 | ARM | `platform-stm32h743,hal,selftest,board-xh-h743` | H7 自测固件 | rc=0 |
| 10 | ARM | `platform-stm32f405,hal,app,board-kestrel-f405,storage-all` | 存储子系统（F4） | rc=0 |
| 11 | ARM | `platform-stm32h743,hal,app,board-xh-h743,storage-all` | 存储子系统（H7） | rc=0 |
| 12 | ARM | `platform-stm32f405,hal,board-kestrel-f405,cs-impl` | `critical-section` 适配（ARM） | rc=0 |
| 13 | ARM | `platform-stm32h743,hal,board-xh-h743,cs-impl` | `critical-section` 适配（ARM/H7） | rc=0 |
| 14 | ARM | `--manifest-path examples/standalone-app/Cargo.toml` | 独立 Cargo 应用接入 | rc=0 |
| 15 | ARM | `platform-qemu-mps2-an386,hal,selftest,board-qemu-mock,storage-all` | 存储子系统（QEMU 自测固件） | rc=0 |

## 2. 与任务书验收清单的对应

| 验收项 | 对应构建 | 结果 |
| --- | --- | --- |
| Kernel 独立编译通过 | 01/02（RISC-V 端口，无 `hal`/平台 HAL 依赖）+ 06/07/09（含 ARM 端口） | ✅ |
| STM32F4 Platform/HAL/Board 编译 | 05/06/07/10/12 | ✅ |
| STM32H7 Platform/HAL/Board 编译 | 08/09/11/13 | ✅ |
| 所有正式 Driver 编译通过 | 05/06/07/08/09（`drivers/official/{jedec_id,bmp388,dps310}` 随 `hal` 编译） | ✅ |
| TF 卡 FAT32 模块编译 | 10/11（`storage-all` 含 `storage-sdcard`） | ✅ |
| NOR LittleFS 模块编译 | 10/11（`storage-nor`） | ✅ |
| NAND 抽象/管理模块编译 | 10/11（`storage-nand`） | ✅ |
| VFS 编译 | 10/11 | ✅ |
| 独立 Cargo 应用接入编译 | 14 | ✅ |
| 所有正式目标组合无编译错误 | 01–14 | ✅ |

## 3. 已知告警（未消除，如实）

- `src/hal/stm32h743/ownership.rs: unused import code_parts`
- `src/hal/mock.rs: unused import serial`（Task 3 迁移后残留）
- `src/platform/stm32h743/clock.rs: PWR_CSR1 / PLLSRC_HSI never used`（预留常量）
- `src/selftest.rs: value assigned to dt is never read`（既有）
- 任务书 §二 允许"合理 unused warning，不得为消除 warning 删除必要预留结构"，故未清理。

## 4. 未跑的验证（如实）

- **没有任何实机烧录/运行**（本轮 `probe-rs list` 返回 "No debug probes were found"，
  板子未接入；任务书修订版也不要求）。
- **没有跑 QEMU 自测**（本轮改动未触及 `src/kernel/`、`src/arch/`、`src/tasks.rs`、
  `src/runtime.rs`；但 `src/hal/serial.rs` 与 `src/hal/*/serial.rs` 已改动 → 按用户规则
  "不修改内核则 QEMU RISC-V 不回归"。QEMU ARM 回归本应做一次，但本轮未做，**记为待办**）。
- 存储子系统的行为自测（内存介质上的 LittleFS/FAT32/NAND/参数存储/VFS）**未接入**
  `src/selftest.rs`，目前只有编译证据（见 `docs/architecture/storage-design.md` §6.1）。

## 5. 存储行为断言（QEMU ARM，debug，`selftest,storage-all`）

`storage.probe_done`、`storage.ram_nor_semantics`、`storage.littlefs_roundtrip`、`storage.vfs_roundtrip`、`storage.nand_ecc`、`storage.nand_ftl`、`storage.params`、`storage.fat32_roundtrip`、`storage.spi_nor` 全部通过；日志 `docs/evidence/qemu-arm-selftest-storage-20261226.log`（退出码 0）。

