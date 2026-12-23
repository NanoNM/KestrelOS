# M3-4-D 实机偶发失败记录（2026-12-23，commit `7cc6f5b`）

> **口径**：本文件记录一次**真实发生过的失败**，不是"复跑通过后删掉"的东西。原始日志当时被同一批次脚本
> 覆盖（文件名拼接错误，已修正并在下文如实说明），因此下文的诊断行是**从那次运行的终端输出转录**的，
> 不是从保存的日志文件里摘的；随后又用**同一份固件（`7cc6f5b`）**做了复现与修复验证，那些复跑的日志
> 是完整保存的（见 §3）。

## 1. 现象

F405 实机自测（`hw.sh --chip f405 --selftest`，release，`7cc6f5b`）连续三轮：

| 轮次 | 结果 | 日志 |
| --- | --- | --- |
| 1 | **87/87 通过** | `docs/evidence/f405-selftest-d-round1.log` |
| 2 | **86/87**（`m34d.dps310_hw` 失败） | 原始文件被第 3 轮覆盖（见 §2） |
| 3 | **87/87 通过** | `docs/evidence/f405-selftest-d-round3.log` |

第 2 轮失败时终端里的诊断行（转录）：

```text
  [diag] m34d_dps310_hw sample failed: timed out while reading temperature
  自测结果     : 86/87 通过
```

也就是说：**驱动在真实器件上偶尔等不到 `TMP_RDY`（连续模式，预算 64 次 × 5 ms = 320 ms）**。
第 1、3 轮同一固件、同一接线、同一份配置却全部通过 → 这是**偶发**行为，不是配置必然失败。

## 2. 证据保管失误（如实记录）

当时的复跑脚本对日志文件名用了 `round\$r.log` 的写法，`$r` 在传给 bash 前已被外层 shell 展开，
于是第 2、3 轮都写进了同一个 `f405-selftest-d-round.log`：第 3 轮（通过）的内容覆盖了第 2 轮（失败）的。
`docs/evidence/results.jsonl` 里因此出现两条指向同一路径的记录（一条 FAIL、一条 87/87）。

处置：

- 第 3 轮的完整日志另存为 `f405-selftest-d-round3.log`（内容即 `round.log` 当时的内容）；
- 第 2 轮的原始日志**无法恢复**，本文件只保留转录的诊断行——**不伪造一份"看起来像原始日志"的文件**；
- 命名错误的脚本已不再使用；后续复跑一律显式写死三个不同文件名。

## 3. 根因分析与修复（依据官方实现 + 实机现场）

排查用到的现场信号（修复后的第 2 轮把现场读出来了，见 `f405-selftest-d2-round2.log`）：

```text
  [diag] m34d_dps310_hw sample failed (attempt 1): timed out while reading temperature ; meas_cfg=0xC0 id=0x10 read_ok=true
  [diag] m34d_dps310_hw sample failed (attempt 2): timed out while reading temperature ; meas_cfg=0xC0 id=0x10 read_ok=true
  [diag] m34d_dps310_hw sample still failing after resets (stalls=1)
```

`MEAS_CFG = 0xC0` 的含义：状态位 `SENSOR_RDY|COEF_RDY` 正常、**控制位 bit2:0 = 0**——
也就是"目标模式 0x07（背景连续，温度+压力）没有被器件接受"，器件停留在空闲态，因此**永远不会有
TMP_RDY**。这不是"等得不够久"，而是**模式切换没生效**。复位 + 重新初始化后仍复现同一现场，
说明问题出在本驱动的写入时序，而不是器件的偶发死锁。

排查方向与依据：

- Linux 内核驱动 `drivers/iio/pressure/dps310.c` 的 `dps310_ready()` 里有一个专门处理：
  等就绪超时 → 复位芯片（写 0x0C = 0x09）+ 重新初始化 → 再等一次。这说明"等不到就绪"是该器件的
  已知行为，官方处置是**设备级复位再初始化**；
- 而 Linux/Infineon 写 `MEAS_CFG` 都是 **read-modify-write 独立事务**，两次写（先清 0、再写模式）
  之间隔着明显的总线/软件间隔；本驱动原先在同一任务里紧挨着发两次写（100 kHz 下约 0.3 ms），
  实测会偶发丢第二次写；
- 数据手册 §4.8：写 `RESET` 寄存器（0x0C）写 0x09 触发软复位，之后约 15 ms 才能再访问。

修复（阶段 D 的两次代码改动）：

1. **写间隔**：`MEAS_CFG` 两次写之间加 `regs::MEAS_MODE_SWITCH_DELAY_US = 1 ms`（工程间隔，
   文档注明"数据手册无此数字，来自实测"）；
2. **回读校验**：写完控制位后回读 `MEAS_CFG & 0x07`，与目标模式比对；不一致重试一次，
   仍不一致返回新增的 `Error::ModeRejected { wanted, got }`——**把"写成功但没生效"从"后面等不到
   就绪位的难查故障"变成初始化阶段就能定位的明确错误**；
3. **官方处置能力**：新增 `Dps310::reset()`：写 `RESET_MAGIC` → 等 `RESET_WAIT_US`（15 ms）→ `init()`；
4. **实机断言不隐藏**：`m34d.dps310_hw` 在采样失败时先读 `MEAS_CFG`/身份记录现场，再 `reset()` 重试
   （每样本最多 2 次），日志里固定打印 `stalls`/`stall_meas`；停摆次数不为 0 时仍必须看到现场值。

## 4. 修复后的实测（三轮连续，commit `eaef34a`）

| 轮次 | 结果 | `stalls` | 日志 |
| --- | --- | --- | --- |
| 1 | **89/89 通过** | 0 | `docs/evidence/f405-selftest-d3-round1.log` |
| 2 | **89/89 通过** | 0 | `docs/evidence/f405-selftest-d3-round2.log` |
| 3 | **89/89 通过** | 0 | `docs/evidence/f405-selftest-d3-round3.log` |

三轮的实机断言诊断行（温度/压力/校准系数全部来自真实器件）：

```text
round1: prod_id=0x00 rev_id=0x01 c0=199 c1=-255 c00=78232 c10=-49510 tmp_mc=[8798,8886] prs_pa=[102317,102317] samples=8 stalls=0 fuse32=0x02
round2: prod_id=0x00 rev_id=0x01 c0=199 c1=-255 c00=78232 c10=-49510 tmp_mc=[8242,8364] prs_pa=[102321,102323] samples=8 stalls=0 fuse32=0x02
round3: prod_id=0x00 rev_id=0x01 c0=199 c1=-255 c00=78232 c10=-49510 tmp_mc=[7727,7870] prs_pa=[102322,102323] samples=8 stalls=0 fuse32=0x02
```

同时：IWDG 负向测试 PASS（`f405-iwdg-neg-d-2026-12-23.log`）；应用示例 RTT 日志 39 笔有效样本
（`f405-app-dps310-2026-12-23.log`）。

## 5. 结论

- 偶发失败**有确定根因**（模式写入丢失）并已被"写间隔 + 回读校验 + 明确错误"消除；
- 修复前后共 6 轮实机运行里，修复后 3 轮连续 89/89、`stalls=0`；修复前 3 轮里 1 轮失败；
- 保留 `reset()`（官方处置）与停摆现场记录能力：将来若再出现，日志会直接给出 `meas_cfg` 现场，
  不会再是"只报一句超时"。

