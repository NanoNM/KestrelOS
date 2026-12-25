# 离线编译与静态验证记录（ARCH-PORT-001）

> 日期：2026-12-25 ｜ 基线：`refactor/architecture-m1` @ `23e688e` ｜ **无硬件**
> 原始输出：`docs/evidence/port-001-offline-verification-2026-12-25.log`
> 说明：本任务**不修改代码**；以下命令只做只读编译/静态检查与 QEMU ARM 自测（非实机）。

## 1. 环境

- 工具链：`cargo +stable`（`run.sh` 的约定；`rustc 1.99.1`）；QEMU ARM/RISC-V 随 `run.sh`。
- 代理：`http_proxy`/`https_proxy` 已清空（离线构建）。
- 硬件：`probe-rs list` → `No debug probes were found`（**无板**）。

## 2. 执行命令与结果

### 2.1 功能组合编译矩阵（`cargo +stable check --no-default-features --features ...`）

| # | 组合（features） | 期望 | 实际 |
| ---: | --- | --- | --- |
| 1 | `platform-stm32f405,hal,board-kestrel-f405,selftest` | 通过 | ✅ exit 0 |
| 2 | `platform-stm32f407,hal,board-kestrel-f405,selftest` | 通过 | ✅ exit 0 |
| 3 | `platform-stm32f405,hal,board-kestrel-f405,app` | 通过 | ✅ exit 0 |
| 4 | `platform-stm32f405,hal,board-kestrel-f405,iwdg-negative` | 通过 | ✅ exit 0 |
| 5 | `platform-stm32h743,hal,selftest` | 通过 | ✅ exit 0 |
| 6 | `platform-stm32h743,hal,realtime` | 通过 | ✅ exit 0 |
| 7 | `arch-armv7m,platform-qemu-mps2-an386,hal,board-qemu-mock,selftest` | 通过 | ✅ exit 0 |
| 8 | `arch-riscv32,platform-qemu-virt-riscv32,selftest` | 通过（仅编译，不跑） | ✅ exit 0 |
| 9 | `arch-riscv32,platform-qemu-virt-riscv32,hal,board-qemu-mock,app` | 通过（仅编译） | ✅ exit 0 |

> 按 2026-12-24 新规定（不改内核不做 RISC-V 回归），第 8/9 项**只做编译检查**，不运行 QEMU RISC-V。

### 2.2 非法 feature 组合必须被拒绝（`compile_error!`）

| # | 组合 | 期望错误 | 实际 |
| ---: | --- | --- | --- |
| 10 | `platform-stm32f405,hal,board-qemu-mock,selftest` | 硬件平台 + mock 板 | ✅ exit 101：`board-qemu-mock 是仅仿真的 Mock Board，不能用于硬件平台构建…` |
| 11 | `platform-stm32f405,platform-stm32h743,hal,selftest` | 平台互斥 | ✅ exit 101：`platform feature 互斥：每次构建只能选择一个平台` |
| 12 | `platform-stm32f405,hal,app` | `app` 无 Board | ✅ exit 101：`应用固件（app feature）必须显式选择一个 Board…` |
| 13 | `arch-armv7m,platform-qemu-mps2-an386,hal,board-kestrel-f405,board-qemu-mock,app` | 两个 Board 同时 | ✅ exit 101：`Board feature 互斥：一个构建目标只能选择一个 Board…` |

（第 13 项另有连带错误 `board-kestrel-f405 需要 … platform-stm32f405/platform-stm32f407`，
属预期：该板不适用 qemu 平台。）

### 2.3 分层纯度检查 + QEMU ARM 自测（非实机）

命令：`KESTREL_NO_RECORD=1 ./run.sh --check --selftest`

输出要点：

```
OK: kernel 无架构/平台依赖
OK: arch/kernel 不依赖 HAL；HAL 门面与 mock 无寄存器/架构依赖；platform 不依赖 HAL/Board
OK: drivers 只依赖 HAL；boards 无寄存器访问；applications 不碰平台寄存器/裸引脚且不自行获取 Board
OK: drivers 在 RISC-V + hal 目标上编译通过（不依赖 STM32/ARM 专属 API）
  自测结果     : 66/66 通过
自测结论：全部通过
OK: 自测通过
```

> 这是 **QEMU ARM 仿真**，属于 L1 证据，**不是**实机通过。

### 2.4 文档/证据一致性门禁

```
./scripts/status.sh --check
OK: AUTOGEN 快照（0a5b827）之后的提交只涉及文档/脚本，被测源码未变（HEAD 23e688e）
OK: 当前文档未写死测试数量
OK: 链接与证据路径均存在
!! 以下已记录的测试结果没有出现在 STATUS.md（需人工补行或用 --write 同步）：
   h743 release selftest → 66/66（commit 23e688e）   ×8
   f407 release selftest → FAIL（commit 23e688e）    ×1
```

**说明**：这 9 条是**本地未提交**的 `results.jsonl` 记录（`hw.sh` 于 2026-12-25 生成、无日志文件，
见审查报告 §1.4）。它们不是本任务产生的；本任务**没有修改**它们，也不把它们当作硬件证据。
建议由负责人补齐日志/补 `STATUS.md` 行，或确认后删除；工具缺口见 `port-001-issue-priority.md` P-21。

## 3. 结论（按证据等级）

| 等级 | 结论 |
| --- | --- |
| L0 编译 | **全部合法组合通过；4 类非法组合按预期被拒绝**（上表 1–13） |
| STATIC | 纯度检查 4 项全部 OK（kernel/arch/hal/platform/board/driver/application 的分层规则未被破坏） |
| L1 仿真 | QEMU ARM 自测 66/66；RISC-V 仅编译（按新规定不跑） |
| L2/L3 实机 | **无**（无下载器）；所有实机结论都是历史证据，不代表当前 HEAD |

## 4. 未做的检查与原因

| 检查 | 未做原因 |
| --- | --- |
| H743/F407/F405 实机自测、`--app`、`--iwdg-neg`、`--neg` | 无板（`probe-rs list` 空）；等下载器恢复，清单见 `port-001-hw-verification-checklist.md` |
| `cargo test`（host 单元测试） | 仓库无 `#[test]`（P-19）；"单元测试"由 QEMU 自测承担 |
| `cargo fmt --check` 全仓 | 基线本就不干净（`src/` 大量既有格式差异，见历史记录）；本任务未改代码，无需重跑 |
| 新 H743 行为验证 | H743 尚无外设实现（P-03/P-04），无行为可验证 |
