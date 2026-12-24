# 测试规范（方法、命令、验收标准、记录规则）

> 本文只写「怎么测、怎么判、怎么记录」。**当前测试基线与数字只在 [`STATUS.md`](../STATUS.md) 维护**；原始日志在 `docs/evidence/`。

## 1. 测试层次

| 层次 | 测什么 | 命令 | 判定 |
| --- | --- | --- | --- |
| 内核纯度检查 | `src/kernel/` 不含架构/平台专名 | `./run.sh --check` | 输出 `OK: kernel 无架构/平台依赖` |
| QEMU ARM 自测 | 全部断言（调度/IPC/同步/定时器/FPU/tickless/统计/护栏/故障/终止/非特权；计数见 `STATUS.md`） | `./run.sh --check --selftest`（debug；`--release`、`--lang en` 可选） | 退出码 0 + `自测结果 N/N 通过` + `自测结论：全部通过` |
| QEMU RISC-V 自测 | 共享内核回归（计数见 `STATUS.md` §4；T38–T40 为 ARM 专属；**仅在改内核/arch/RISC-V 端口时跑，见 §2.3**） | `./run.sh --arch riscv --selftest`（可 `--release`） | 同上 |
| 负向测试 | 违约必须 `FAIL-FAST` 停机而非静默放过 | `./run.sh --check --neg <case>`；实机 `./scripts/hw.sh --neg <case>` | 日志有 `FAIL-FAST` 且无 `NEG_NOT_DETECTED`；QEMU 退出码 1 也是预期（停机） |
| 实时性探针 | DWT 周期数（仅真实芯片有计数器） | `./scripts/hw.sh --realtime` | 打印 `[RT]` 统计行；QEMU 不伪造数据 |
| 实机自测 | 与 QEMU 同一份 `src/selftest.rs` 断言 + 芯片差异（MPU/FPU/时钟） | `./scripts/hw.sh --selftest` / `--debug --selftest` | RTT 日志含 `自测结论：全部通过` 且无 `[失败]` |
| 演示 / 应用固件 | 用户代码运行 | `./run.sh --app --timeout 3`、`./scripts/hw.sh --app` | 启动横幅、无失败行 |

负向用例名：ARM `recursive`、`unlock-not-owner`、`mpu-guard`、`unpriv`、`stack-overflow`、`usage-fault`；RISC-V `mpu-guard`、`stack-overflow`。

## 2. 执行纪律（用户 2026-12-20 约定）

1. **每个自测项目跑一次即可**：改完相关代码跑一次对应回归（实机同样一次），不做重复连跑/压测以"再确认"；除非用户明确要求压测。
2. **系统为硬件设计**：只有可能影响硬件设备的错误才是「有效错误」并优先修复；QEMU 偶发错误归档（KI-035 不修）。
3. **按改动范围选最小回归集**：
   - 改 `src/kernel/`、`src/arch/`、`src/tasks.rs`、`src/runtime.rs` 或 RISC-V 端口：`./run.sh --check --selftest` + `./run.sh --arch riscv --selftest`（必要时 release 一次）；**不修改内核的改动不做 QEMU RISC-V 回归（用户 2026-12-24 新规定）**；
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

## 6. 自动同步机制（第二步，**已实现**）

- **`scripts/status.sh`**（唯一状态工具）：
  - `--check`（默认，CI 门禁）：① `STATUS.md` 的 AUTOGEN 快照是否落后（快照之后的提交若只涉及文档/脚本则放行，涉及 `src/ Cargo.* build.rs user link*` 则要求 `--write`）；② 当前文档（README、development-roadmap、testing、architecture、hardware-validation、hw.sh、run.sh、scripts/hw.sh）不得写死测试数量（历史行需带「当时/历史」或改指向 STATUS）；③ README/STATUS/testing/roadmap/hardware-validation 的相对链接与 STATUS 引用的 `docs/evidence/...` 证据存在（支持通配）；④ `docs/evidence/results.jsonl` 里每条数字结果（commit + N/N）必须能在 STATUS.md 找到。
  - `--write`：重新生成 `STATUS.md` 顶部 AUTOGEN 区块（时间、分支、HEAD 短/全哈希、Cargo 版本、最近结果一览）。
  - `--record k=v …`：追加一条机器结果到 `docs/evidence/results.jsonl`（字段 `platform/build/mode/result/commit/date/log/note`），并自动刷新 AUTOGEN。`commit` 默认取当前 `git rev-parse --short HEAD`。
  - `--aggregate` 打印各 (platform,build,mode) 最近结果；`--candidates` 只列陈旧数字候选；`--strict` 同 `--check`。
- **`run.sh` 与 `scripts/hw.sh` 自动记录**：每次自测/负向/实时性判定后调用 `scripts/status.sh --record`（QEMU：`platform=qemu-arm|qemu-riscv`；实机：`platform=f407|h743`；`mode=selftest|neg:<case>|realtime|app`；`result` 取自日志的 `自测结果 N/N` 或判定结果）。设 `KESTREL_NO_RECORD=1` 可关闭（CI 已设）。根 `hw.sh` 垫片转发到 `scripts/hw.sh`，同样生效。
- **CI**：工作流模板在 `ci/github-actions.yml`（push `main` / PR）：`scripts/status.sh --check` → `./run.sh --check --selftest` → `./run.sh --arch riscv --selftest`，各一次。（**注意**：仓库当前使用的 PAT 无 `workflow` 权限，GitHub 拒绝直接推送 `.github/workflows/`；因此工作流以模板形式保存在 `ci/github-actions.yml`。启用方式：把该文件复制为 `.github/workflows/ci.yml` 后用带 `workflow` scope 的 token 推送，或在 GitHub 网页上创建。）实机结果由 `scripts/hw.sh` 在本机自动记录后人工确认 `STATUS.md`（CI 不连硬件）。
- **快照约定**：AUTOGEN 记录生成时 HEAD（提交哈希不可能写进自身）；被测源码 commit 单独记录在 §1/§3–§6 的 `commit` 列与 results.jsonl 里；docs/脚本-only 提交不改变被测源码 commit。
- **人工仍需做的**：`STATUS.md` §3–§6 的表格行（证据/诊断摘要）与 §9/§10/§11 的阶段判断；跑完测试后核对 `scripts/status.sh --check` 通过再提交。
