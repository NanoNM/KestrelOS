# 待下载器恢复后的实机验证清单（ARCH-PORT-001）

> 日期：2026-12-25 ｜ 用途：**下载器/探针恢复后**按本清单执行；本阶段（无板）**全部未执行**。
> 每条都写：目的、命令、判据、产物。**没有日志不算通过**；`hw.sh` 务必带 `--log`（P-21）。

## 0. 前置检查（先做，不做业务验证）

| # | 检查 | 命令 | 判据 |
| ---: | --- | --- | --- |
| 0.1 | 探针可见 | `probe-rs list`（或 `C:\Users\wfpri\Tools\probe-rs-0.32.0\probe-rs.exe list`） | 列出目标板（J-Link / ST-Link） |
| 0.2 | 能读芯片 | `probe-rs read --chip STM32F405RG 0xE0042000 4`（F4 DBGMCU_IDCODE） | 返回 `0x10076413` 类值（DEV_ID 0x413） |
| 0.3 | 基线自测 | `./scripts/hw.sh --chip f405 --selftest --speed 200 --timeout 60 --log docs/evidence/<name>.log` | `自测结果 89/89 通过` + `自测结论：全部通过`（数据见 `STATUS.md` §5.1） |
| 0.4 | 清理未核实记录 | 处理工作区 9 条无日志 `results.jsonl`（审查报告 §1.4） | `./scripts/status.sh --check` 四项 OK |

> 预期基线（历史证据，`eaef34a`）：F405 89/89 ×3；QEMU ARM 66/66；RISC-V 35/35。
> 若数字不同，先查明是否 `src/selftest.rs` 新增/门控变化（**不要**改期望值迁就实现）。

## 1. F405（当前唯一有 Board 的实机目标）

| # | 验证项 | 命令 | 判据 | 覆盖的架构风险 |
| ---: | --- | --- | --- | --- |
| 1.1 | 基线自测（含 `m34d.*` 与 `m34d.dps310_hw`） | `./scripts/hw.sh --chip f405 --selftest --speed 200 --timeout 60 --log docs/evidence/f405-selftest-port001-<date>.log` | 全部通过；`m34d.dps310_hw` 的 `stalls=0`；`0x0D=0x10` | 确认 P-01/P-12 的潜在改动没有破坏时钟/节拍（`m7.delay`/`m2.*`） |
| 1.2 | 应用固件（`baro_logger`） | `./scripts/hw.sh --chip f405 --app --timeout 8 --log docs/evidence/f405-app-port001-<date>.log` | RTT 有 `[baro]` 样本、身份/校准行；无 `[baro] 采样失败` | Application → Driver → HAL → Platform 链路 |
| 1.3 | IWDG 负向 | `./scripts/hw.sh --chip f405 --iwdg-neg --timeout 20 --log docs/evidence/f405-iwdg-neg-port001-<date>.log` | `IWDG_NEG_RESULT: PASS` | 破坏性模式；不进常规自测 |
| 1.4 | 负向用例（按需） | `./scripts/hw.sh --chip f405 --neg usage-fault --timeout 20 --log ...` | `FAIL-FAST` + 无 `NEG_NOT_DETECTED` | 故障处理不被平台改动破坏 |
| 1.5 | SPI/I2C 配置改动回归（若 S3 落地） | 同 1.1 + 1.2 | `m7.spi_config`/`m7.i2c_bus_probe` 仍通过；DPS310 仍能读 | P-07/P-08/P-09 |

**S1/P-01 落地后的专项**（只在实施后执行）：
- `m7.delay`/`m2.tick_accuracy` 必须在 168 MHz 与回退 16 MHz 两种情形下都成立；
- 回退路径需要一次**有意的**外部晶振缺失/失败测试（若可安全制造），记录 `ClockError` 与 `sysclk_hz()`；
- 产物：`docs/evidence/f405-selftest-port001-<date>.log` + `results.jsonl`（带日志）+ `STATUS.md` 行。

## 2. F407（同 family，无自有 Board，用 `board-kestrel-f405`）

| # | 验证项 | 命令 | 判据 |
| ---: | --- | --- | --- |
| 2.1 | 基线自测 | `./scripts/hw.sh --chip f407 --selftest --speed 200 --timeout 60 --log docs/evidence/f407-selftest-port001-<date>.log` | 历史基线 55/55（`d6e98bb` 时点）；计数按当前源码为准，需在 `STATUS.md` 记录 commit |
| 2.2 | 应用（若需要） | `./scripts/hw.sh --chip f407 --app --timeout 8 --log ...` | 仅当 board 适用时（f407 用 `board-kestrel-f405`，需确认引脚/晶振与本板一致——**不一致则不得声称适用**） |

## 3. H743（**当前不可执行**：无 Board、无 HAL 适配器、无外设实现）

| # | 前置条件 | 验证项 | 判据 |
| ---: | --- | --- | --- |
| 3.1 | 仅 S5 的 P-03/P-04 完成后 | `cargo +stable check --no-default-features --features platform-stm32h743,hal,selftest` | L0 通过（当前已通过：无 HAL 句柄） |
| 3.2 | 需 `boards/kestrel_h743`（P-05） | `./scripts/hw.sh --chip h743 --selftest --log ...` | 历史基线 66/66（`cc26aef` 时点）；**当前 HEAD 无新证据** |
| 3.3 | 同上 | `--app`（Board 就绪后） | RTT 输出 + 无错误行 |
| 3.4 | H7 时钟/PLL/Cache 实现后 | `--realtime` + `m2.tick_accuracy` | DWT 周期数可读、节拍不漂移（需人工核对数值） |
| 3.5 | H7 DMA 实现后 | `m7.dma_mem2mem` 等价断言 | 通过（需注意 DTCM 不能做 DMA 源/目的：`stm32h743.rs:20-22`） |

**H743 特别风险（实施时必查）**
- `install_in_isr` 必须安装（历史上漏装导致 `in_isr()` 恒 false；已在 `stm32h743.rs:133` 修复，勿回退）；
- Cache 与 DMA 一致性（DTCM 不接 DMA）；
- 若采用 `--chip h743` 烧录：probe-rs 芯片名 `STM32H743ZI`（`scripts/hw.sh:113`）与本板 `H743IIT6`
  是否兼容，需先确认（历史记录已用该名，但本次无板无法确认）。

## 4. 每次实机验证后的收尾（强制）

1. 日志写入 `docs/evidence/`（**有日志才记录**）；
2. `docs/evidence/results.jsonl` 追加（`hw.sh --log` 会自动记录；确认 `log` 字段是真实路径）；
3. `STATUS.md` §5.1/§6 补行（commit = 被测源码，不是 docs commit）；
4. `./scripts/status.sh --check` 四项 OK；
5. 如实标注：本次验证覆盖了哪些能力、哪些仍是 `NOT VERIFIED`（例如 SPI 数据面仍无外部从设备）。

## 5. 本阶段明确未执行的事项（再列一遍）

- 没有连接任何开发板；没有执行任何 `hw.sh` 命令；
- 没有宣称 F405/F407/H743 实机通过；
- 没有把 QEMU/ mock 结果当硬件验证；
- 没有虚构 H743 板载 DPS310（`boards/kestrel_h743` 不存在，`DEVICES` 不存在）；
- 没有修改任何代码（本任务 Phase 1 只交付文档）。
