# M3 收尾 与 M4 实施记录

这个目录按**步骤**记录 M4 的每一次改动。每一步都遵循同一条纪律：

> **一次只加一个能被观测否证的东西；改完立刻跑一次 QEMU，把输出粘进对应的 MD。**

## 步骤索引

| 步骤 | 内容 | 记录 | 状态 |
| --- | --- | --- | --- |
| 0 | M3 收尾：修正陈旧注释、确认回归基线 | [01-m3-finish.md](01-m3-finish.md) | 已完成 |
| 1 | 初始栈帧扩展 R4–R11；首次启动与切换共用同一恢复约定 | [02-frame-r4-r11.md](02-frame-r4-r11.md) | 已完成 |
| 2 | PendSV 保存/恢复上下文（单任务往返） | [03-pendsv-single.md](03-pendsv-single.md) | 已完成 |
| 3 | 多任务：task0 / task1 / idle，轮转切换 | [04-multitask.md](04-multitask.md) | 已完成 |

## 为什么是这个顺序

M4 同时涉及三件事（帧布局、PendSV 汇编、调度决策）。三件一起改，出问题时无法区分
"帧算错"还是"汇编写错"还是"决策错"。所以：

1. 先让**帧**变对，此时行为完全不变（单任务照跑）——零风险增量；
2. 再让 PendSV **存/取同一个任务**，验证"保存-恢复"这对操作自洽；
3. 最后才引入**第二个任务**，此时若有问题，只可能是调度决策。

## 每一步的固定验收动作

```bash
cd /Users/wang/projs/KestrelOS
cargo +stable build            # 必须无 warning
./run.sh --check --timeout 3   # 含内核架构解耦 grep 检查
```

验收判据一律用**相对性质**（差值、包含、单调性），不用绝对地址 ——
debug 与 release 的链接布局不同，写死地址的断言在下一次构建就会误报。

## 本目录之外的相关文档

- M5/M6（固定优先级调度 + 有界异步 IPC）实施记录：`docs/logs/m5-m6-log.md`
- 第二 ISA（RISC-V RV32IMAC / QEMU virt）端口记录：`docs/riscv-port-log.md`
- 当前整体架构与端口契约：`docs/architecture.md`
- IPC 语义、实时性说明、移植指南：`docs/ipc.md`、`docs/realtime.md`、`docs/porting-guide.md`

- [how-rtos-works.md](../../how-rtos-works.md)：RTOS 运行原理通读指南（含 M4/M5 设计）
- [../../KestrelOS_handover.md](../../../KestrelOS_handover.md)：项目交接文档（里程碑总表）
