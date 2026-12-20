# 测试规范（方法、命令、验收标准、记录规则）

> 本文只写「怎么测、怎么判、怎么记录」。**当前测试基线与数字只在 [`STATUS.md`](../STATUS.md) 维护**；原始日志在 `docs/evidence/`。

## 1. 测试层次

| 层次 | 测什么 | 命令 | 判定 |
| --- | --- | --- | --- |
| 内核纯度检查 | `src/kernel/` 不含架构/平台专名 | `./run.sh --check` | 输出 `OK: kernel 无架构/平台依赖` |
| QEMU ARM 自测 | 39/40 条断言（调度/IPC/同步/定时器/FPU/tickless/统计/护栏/故障/终止/非特权） | `./run.sh --check --selftest`（debug；`--release`、`--lang en` 可选） | 退出码 0 + `自测结果 N/N 通过` + `自测结论：全部通过` |
| QEMU RISC-V 自测 | 共享内核回归（32 条，T38–T40 为 ARM 专属） | `./run.sh --arch riscv --selftest`（可 `--release`） | 同上 |
| 负向测试 | 违约必须 `FAIL-FAST` 停机而非静默放过 | `./run.sh --check --neg <case>`；实机 `./scripts/hw.sh --neg <case>` | 日志有 `FAIL-FAST` 且无 `NEG_NOT_DETECTED`；QEMU 退出码 1 也是预期（停机） |
| 实时性探针 | DWT 周期数（仅真实芯片有计数器） | `./scripts/hw.sh --realtime` | 打印 `[RT]` 统计行；QEMU 不伪造数据 |
| 实机自测 | 与 QEMU 同一份 `src/selftest.rs` 断言 + 芯片差异（MPU/FPU/时钟） | `./scripts/hw.sh --selftest` / `--debug --selftest` | RTT 日志含 `自测结论：全部通过` 且无 `[失败]` |
| 演示 / 应用固件 | 用户代码运行 | `./run.sh --app --timeout 3`、`./scripts/hw.sh --app` | 启动横幅、无失败行 |

负向用例名：ARM `recursive`、`unlock-not-owner`、`mpu-guard`、`unpriv`、`stack-overflow`、`usage-fault`；RISC-V `mpu-guard`、`stack-overflow`。

## 2. 执行纪律（用户 2026-12-20 约定）

1. **每个自测项目跑一次即可**：改完相关代码跑一次对应回归（实机同样一次），不做重复连跑/压测以"再确认"；除非用户明确要求压测。
2. **系统为硬件设计**：只有可能影响硬件设备的错误才是「有效错误」并优先修复；QEMU 偶发错误归档（KI-035 不修）。
3. **按改动范围选最小回归集**：
   - 只改 `src/kernel/`：`./run.sh --check --selftest` + `./run.sh --arch riscv --selftest`（必要时 release 一次）；
   - 改锁/MPU/故障/队列：加跑相关 `--neg <case>` 一次；
   - 改 `src/arch/armv7m/` 或 `src/platform/stm32*`：QEMU 自测一次 + `./scripts/hw.sh --selftest`（F407）一次；
   - 只改文档：不跑测试（可用 `bash -n` 校验脚本改动）。
4. 结论必须有构建输出与日志；不接受"未实测写成已修复"。

## 3. 证据记录规范

- 原始日志放 `docs/evidence/`，**只追加不改写**；命名建议 `<chip|qemu>-<mode>-<result>-<YYYY-MM-DD>.log`（例：`f407-release-selftest-40-2026-12-20.log`）。
- 每条结果必须能绑定：**日期、commit（被测源码）、构建（debug/release）、平台/芯片、命令、日志路径**。
- 历史数字（`known-issues.md` §3、端口日志、checkpoint）不回写，只标注「当时」；当前基线只看 `STATUS.md`。
- 未验证项写 `NOT VERIFIED`（不要留空、不要用"应该/预期"代替）。

## 4. 验收标准（写代码前先定）

- 新断言必须有诊断行 `[diag] …` 打印关键中间量；失败时能定位是哪一项条件。
- 判据不能依赖不可控时序：优先状态驱动轮询（上限次数）而非固定 `delay`；时间窗口内的合法边界值（如阻塞首拍记账）必须容忍或测量避开（KI-027/KI-029/KI-035 的教训）。
- 新增断言同步 `Tally` 总数与 `STATUS.md` 的计数（数字只有一个来源）。
- 实机测试：先 `probe-rs read` 确认 SWD 可达；`--neg` 用 `./scripts/hw.sh --neg` 正规收尾，**不要 `pkill probe-rs attach`**（会让目标进入 SWD `WAIT`，见 `docs/stm32f407-port-log.md` §8）。

## 5. 更新 STATUS 的流程（人工，第一步）

1. 跑一次对应回归，保存日志到 `docs/evidence/`；
2. 只改 `STATUS.md` 对应行：结果、`commit`（`git rev-parse --short HEAD`，即被测源码版本）、日期、证据路径；必要时改 §8 完成模块 / §9 正在开发 / §10 阻塞 / §11 下一阶段；
3. 改 §12 最近更新时间；
4. 在 `CHANGELOG.md` `[Unreleased]`、`docs/known-issues.md` §3（如有缺陷变化）、`docs/development-roadmap.md` §8 追加记录——**不要**在其它文档再抄一份测试数量。

## 6. 自动同步机制（第二步，计划）

- `scripts/status.sh`：校验 `STATUS.md` 的 AUTOGEN 区块、检测其它文档里的旧测试数字/陈旧引用（CI 门禁：`./scripts/status.sh --check`）。约定：AUTOGEN 记录的是生成时的 HEAD 快照（提交自身哈希不可能写入自身）；被测源码 commit 单独记录在 §1/§3–§6 的 `commit` 列，docs-only 提交不改变它。
- `scripts/hw.sh` / `run.sh` 增加 `--update-status`（或写 `docs/evidence/last-result.json`）：测试脚本把「日期/commit/构建/平台/结果/日志路径」交给 `scripts/status.sh` 生成/更新 `STATUS.md` AUTOGEN 区，避免手抄漂移。
- CI（GitHub Actions）：QEMU ARM + RISC-V 自测各一次 + `status.sh --check`；实机结果由人工脚本回填。
- 在此之前：`scripts/hw.sh` 的注释与提示只写「见 STATUS.md」，不写死断言数字（已做）。
