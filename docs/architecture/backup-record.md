# 原始项目备份记录（Architecture Refactoring M1）

> 任务：KestrelOS Architecture Refactoring M1 —— 第一阶段强制备份。备份在任何项目文件修改之前完成并经校验。
> 记录时间：2026-12-22 04:19 (Asia/Shanghai)。备份目录 `backup/` 已加入 `.gitignore`，**不进入版本库、不得删除或覆盖**。

## 1. 备份前 Git 状态（2026-12-22 04:17:49 CST 记录）

| 项 | 值 |
| --- | --- |
| 当前分支 | `main` |
| 原始 HEAD | `938445ff772940eef5894f7bad29df4526221337`（`docs(hal): reference research on ChibiOS/HAL 9.1.0 and FreeRTOS ecosystem …`） |
| 提交数（`git rev-list --count HEAD`） | 77 |
| 最近提交 | `938445f docs(hal): …` ← `adeda0a chore(status): refresh AUTOGEN after SpiDevice commit` ← `db1225c feat(hal): SpiDevice<u8> with software chip-select …` ← `9c18547 chore(status): …` ← `bb933c7 feat(user): rewrite my_led app on the HAL facade …` |
| 工作区 | **干净**：`git status --short` 无输出；无未提交修改、无未跟踪文件（`--untracked-files=all` 也为空）、无暂存内容 |
| Stash | 无 |
| 子模块 | 无 `.gitmodules` |
| Git LFS | 无 LFS 属性（`.gitattributes` 不存在） |
| 引用 | `refs/heads/main 938445f`、`refs/remotes/origin/main adeda0a`（本地 `main` 比 `origin/main` 多 1 个未推送的 docs-only 提交 `938445f`；本次未推送） |
| 原始状态留档 | `backup/pre-backup-git-state.txt`（分支/HEAD/`git status --porcelain`/`git for-each-ref` 原始输出） |

因工作区完全干净，**无需额外保存未提交补丁或未跟踪文件**；Git Bundle 与源码快照均完整包含 `938445f` 的全部内容。

## 2. 备份产物

| 备份 | 路径（相对仓库根） | 大小 | 说明 |
| --- | --- | --- | --- |
| A：Git Bundle | `backup/kestrelos-original-20261222-041756.bundle` | 3.0 MiB | `git bundle create … --all HEAD`，含完整历史、`refs/heads/main`、`refs/remotes/origin/main`、`HEAD` |
| B：完整源码快照 | `backup/kestrelos-original-20261222-041756/` | 18 MiB | `rsync -a --exclude=/backup --exclude=/target ./ backup/kestrelos-original-<ts>/`；含源码、文档、脚本、隐藏配置（`.cargo`、`.gitignore`、`.git` 等），不含 `backup/` 自身与 `target/` 构建产物 |

时间戳：`20261222-041756`（生成于 2026-12-22 04:17:56 CST）。

## 3. 校验结果（全部通过）

| 校验项 | 命令 | 结果 |
| --- | --- | --- |
| Bundle 列出引用 | `git bundle list-heads backup/kestrelos-original-20261222-041756.bundle` | `938445f… refs/heads/main`、`adeda0a… refs/remotes/origin/main`、`938445f… HEAD` |
| Bundle 自校验 | `git bundle verify …` | `The bundle records a complete history.`（exit 0） |
| Bundle 独立克隆 | `git clone <bundle> /tmp/kestrel-verify-20261222-041756/clone && git checkout main` | 成功；`git status` 0 处变更；`git fsck --full`（`fsck --no-progress`）exit 0 |
| 克隆 HEAD == 原始 HEAD | `git rev-parse HEAD` | 均 `938445ff772940eef5894f7bad29df4526221337` |
| 克隆树 == 原始树 | `git rev-parse HEAD^{tree}` | 均 `aeb3e042f71c6f64f85b01fd3055a27316e25992` |
| 历史完整 | `git rev-list --count HEAD` | 克隆 77 == 原始 77 |
| 快照 HEAD == 原始 HEAD | `git -C backup/… rev-parse HEAD` | `938445ff772940eef5894f7bad29df4526221337` |
| 快照工作区干净 | `git -C backup/… status --porcelain` | 0 行 |
| 快照内容与原始逐字节一致 | `rsync -rcn --exclude=/backup --exclude=/target ./ backup/kestrelos-original-<ts>/` | 无输出（dry-run 校验和对比全部一致） |
| 文件数 | `git ls-files | wc -l` vs 快照工作树文件数（排除 `.git`/`backup`/`target`） | 均 148 |
| 未提交/未跟踪内容 | 备份前 `git status --porcelain` | 空 → 无需补丁/未跟踪清单 |

## 4. 恢复方法

**方式一：从 Git Bundle 恢复（推荐，含完整历史）**

```bash
cd /path/to/restore
git clone /path/to/KestrelOS/backup/kestrelos-original-20261222-041756.bundle kestrelos-restored
cd kestrelos-restored
git checkout main                      # 原始分支 main @ 938445f
git rev-parse HEAD                     # 应为 938445ff772940eef5894f7bad29df4526221337
git fsck --full                        # 应无错误
```

若只需原始 `origin/main` 快照：`git checkout adeda0a69aefd92d6afb2a488f84776b758b7c49`。
恢复 `origin/main` 远端跟踪引用：克隆后执行 `git update-ref refs/remotes/origin/main adeda0a69aefd92d6afb2a488f84776b758b7c49`（`git clone <bundle>` 默认只建 `refs/heads/main`）。

**方式二：从源码快照恢复（含 `.git`，可直接当仓库用）**

```bash
cp -a /path/to/KestrelOS/backup/kestrelos-original-20261222-041756 /path/to/kestrelos-restored
cd /path/to/kestrelos-restored
git rev-parse HEAD                     # 938445ff772940eef5894f7bad29df4526221337
git status --short                     # 应为空
```

**方式三：只取单个文件**：直接从快照目录按相对路径复制。

## 5. 约束与后续动作

- 备份位于仓库根 `backup/`（已在 `.gitignore` 中忽略），**整个任务期间与之后不得删除、移动或覆盖**；不要对 `backup/` 执行格式化/清理脚本。
- 重构工作在独立分支 `refactor/architecture-m1` 上进行（由 `main` @ `938445f` 切出）；`main` 保持原样、不合并、不 Push（用户 2026-12-22 规范）。
- 快照排除了 `target/`（构建产物可再生），其余与原始工作区一致。
- 校验用临时目录 `/tmp/kestrel-verify-20261222-041756/` 可随时删除，不影响备份本身。
