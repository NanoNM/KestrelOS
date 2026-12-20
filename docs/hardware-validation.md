# 实机验证记录（F407 / H743 证据索引）

> 本文件只记录**实机**（真实芯片 + J-Link/probe-rs + RTT）的证据与实机边界；**当前测试基线与完成度只在 [`STATUS.md`](../STATUS.md)**。
> 每条证据绑定：日期 / commit（被测源码）/ 构建 / 命令 / 日志路径。原始日志只追加不改写，放 `docs/evidence/`。
> QEMU 结果不写入本文件（QEMU 见 `STATUS.md` §3/§4 与 `run.sh`）。

## 1. 硬件事实（不是测试结果）

| 项 | STM32F407 | STM32H743 |
| --- | --- | --- |
| 芯片 | STM32F407（Cortex-M4F；`probe-rs --chip STM32F407VE`） | STM32H743IIT6（Cortex-M7；`--chip STM32H743ZI`） |
| 复位默认时钟 | HSI 16 MHz（未切 PLL） | HSI 64 MHz（未切 PLL）；板载 HSE 25 MHz 已确认但**未启用**（M9 后续） |
| 板载晶振（用户 2026-12-20 确认） | **8 MHz = HSE（系统时钟源）**；**32.768 kHz = LSE（RTC 低速）** | **25 MHz = HSE（系统时钟源）**；**32.768 kHz = LSE（RTC 低速）**（用户 2026-12-20 17:04 告知：H743 已接入，带 25 MHz + 32.768 kHz 晶振） |
| 节拍 | 1 kHz SysTick（HSI 16 MHz / 16_000） | 1 kHz SysTick（64 MHz / 64_000） |
| 控制台 | SEGGER RTT（`src/rtt.rs`；8 KiB 上行缓冲，F407 放 CCM） | 同（RTT） |
| 周期计数器 | DWT CYCCNT（`platform::cycles()`） | 同 |
| Flash / SRAM | 512 K / 128 K SRAM + 64 K CCM | 1024 K / 512 K AXI SRAM |
| 链接注意 | `UAPP_STACK`/`UserStack1024` 放 `.ccmram`（CCM 不受 MPU 检查，也不能 DMA） | 无 CCM 布局差异 |
| 调试器 | J-Link（`1366:0101:000000123456`）、probe-rs 0.32.0 | 同 |

## 2. F407 证据索引

| 日期 | commit | 构建 | 命令 | 结果 | 日志 |
| --- | --- | --- | --- | --- | --- |
| 2026-12-20 04:11 | 3ceb818 | release | `./scripts/hw.sh --selftest --speed 1000 --timeout 25` | **40/40** 通过 | `docs/evidence/f407-release-selftest-40-2026-12-20.log` |
| 2026-12-20 04:07 | 3ceb818（早于 fault.rs 文案小修） | debug（`opt-level=1`） | `./scripts/hw.sh --debug --selftest --speed 1000 --timeout 25` | **40/40**；`tick_load samples=150 last=2165 max=5128 budget=16000 overruns=0` | `docs/evidence/f407-debug-selftest-40-2026-12-20.log` |
| 2026-12-20 04:09 | 3ceb818 | release | `./scripts/hw.sh --neg usage-fault --speed 1000 --timeout 10` | 负向通过：`FAIL-FAST: UsageFault…`、`CFSR=0x00010000`、`HFSR=0x0`、`MMFAR/BFAR 不可用（VALID=0）`；停机后 `ICSR=0x0400F806` 仍可读 | `docs/evidence/f407-neg-usage-fault-2026-12-20.log` |
| 2026-12-20 | 3ceb818 | release | `./scripts/hw.sh --app --speed 1000 --timeout 6` | 烧录运行正常（日志仅横幅；`user/my_led` 无打印） | `docs/evidence/f407-app-2026-12-20.log` |
| 2026-12-20 02:06 | 修 KI-033 后 | release | `./scripts/hw.sh --selftest --speed 1000` | 37/37（当时断言数） | `docs/evidence/f407-release-selftest-after-tex-fix-2026-12-20.log` |
| 2026-12-20（更早） | K13 时点 | release / debug | `./scripts/hw.sh --selftest` | 38/38（当时断言数） | `docs/evidence/f407-{release,debug}-selftest-k13-2026-12-20.log` |
| 2026-12-19 | M8 后 | release | `./scripts/hw.sh --realtime` | DWT 统计：节拍抖动 12 周期（750 ns）、IPC 唤醒 avg 110.6 µs / max 139.7 µs | `docs/realtime-measurements-f407.md` |

## 3. H743 证据索引

| 日期 | commit | 构建 | 命令 | 结果 | 日志 |
| --- | --- | --- | --- | --- | --- |
| 2026-12-20 01:59 | 修 KI-033 后 | release | `./scripts/hw.sh --chip h743 --selftest --speed 1000` | 37/37 通过（当时断言数） | `docs/evidence/h743-*.log`、`docs/stm32h743-port-log.md` §5.2 |
| 2026-12-20 更早 | 修 KI-033 前 | release / debug | 同上 | 停在 `unprivileged_task_syscalls` 后 HardFault（`CFSR=0x01000082`、`MMFAR=0x20000000`、`SHCSR` 只有 `MEMFAULTENA`） → 修 `TEX=0b001` | `docs/evidence/h743-release-selftest-prefix-2026-12-20.log` |
| **待复测（板子已于 2026-12-20 17:04 接回，用户告知）** | — | release / debug / 负向 / 实时性 | `./scripts/hw.sh --chip h743 --selftest`、`--debug --selftest`、`--neg usage-fault`、`--realtime`（**各跑一次**） | `NOT VERIFIED`：K13 后 40 条基线、负向、实时性均未复测（KI-031 待转 🟩） | 复测后把日志放 `docs/evidence/h743-*-2026-12-20.log` 并更新本表 + `STATUS.md` |

## 4. 实机边界（不得越过）

- **F407 的 T40（非特权应用）**只证明**数据区**（SRAM，MPU 区域 5）受控；该任务栈在 CCM，CCM 不受 MPU 检查 → 栈隔离由 QEMU/H743 证明。
- **debug 构建不代表实时性能**：K13 前 debug 每拍开销 > 1 ms 周期导致线程饿死（KI-031）；F407 已缓解（`opt-level=1`），H743 待复测。
- **HSI ±1%** 相对绝对时间未校准；M9 切 8 MHz HSE → PLL 168 MHz 后才有可校准基准（未做）。
- 单次运行中 `probe-rs read` 结果不可靠（halt 后读才准）；`download` 偶报 `Target device did not respond` → 先 `reset` 重试一次。
- **SWD `WAIT` 恢复手册**：见 `docs/stm32f407-port-log.md` §8（不要 `pkill probe-rs attach`；用 `./scripts/hw.sh --neg`/`--selftest` 正规收尾）。
- 一次测试记录一次即可，不做重复连跑（用户约定）。

## 5. 待补的实机证据（配合路线图）

1. H743：K13 后 release/debug 各一次 + `--neg usage-fault` + `realtime`。
2. F407：M9 168 MHz 下的 `realtime` 测数（每拍 DWT 周期、1000 拍 drift、`RCC_CFGR` 读回值）。
3. F407：M10 的 SPI / I2C / UART 各一次（环回或读器件 ID / 地址扫描 / 回显）。
4. F407/H743：外部中断延迟、最长关中断、最长临界区、高负载最坏切换（M12）。
