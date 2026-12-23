# F405 真实硬件盘点（只读测量记录，2026-12-23，M3-4-A）

> 本文件记录 M3-4-A（Driver 生态建设·现状审计与真实硬件盘点）在**真实开发板**上执行的**只读**测量：
> 只有 SWD 寄存器读取与 Flash 读取，**未烧录新固件、未修改芯片状态**。
> 这些是**硬件事实**，不是测试结果；不产生 `results.jsonl` 行（不是自测判定）。
> 结论汇总见 [`../../architecture/m3-4-driver-audit.md`](../../architecture/m3-4-driver-audit.md) §5。

## 0. 环境

| 项 | 值 |
| --- | --- |
| 日期时间 | 2026-12-23 14:24–14:29 (Asia/Shanghai) |
| 探针 | J-Link `1366:0101:000000123456`（`probe-rs list` 识别） |
| 工具 | probe-rs 0.32.0（`C:\Users\wfpri\Tools\probe-rs-0.32.0\probe-rs.exe`） |
| 芯片名（probe-rs） | `STM32F405RG`（probe-rs 侧名称；见 §2 关于封装的未确认项） |
| 协议 / 速度 | `--protocol swd`，读寄存器 200 kHz，读 Flash 1000 kHz |
| 读取时目标状态 | 上一轮自测固件仍在 Flash 中（最后烧录 = `87e0f20` 的 release selftest，见 `docs/evidence/f405-selftest-round3.log`），未重新烧录 |

## 1. 寄存器读取（原始输出）

```text
$ probe-rs read --chip STM32F405RG --protocol swd --speed 200 b32 0xE0042000 1
e0042000: 10076413

$ probe-rs read --chip STM32F405RG --protocol swd --speed 200 b16 0x1FFF7A22 1
1fff7a22: 0400

$ probe-rs read --chip STM32F405RG --protocol swd --speed 200 b8 0x1FFF7A10 12
1fff7a10: 28 00 21 00 11 50 33 4d
1fff7a18: 33 38 33 20

$ probe-rs read --chip STM32F405RG --protocol swd --speed 200 b32 0xE000ED00 1
e000ed00: 410fc241
```

| 地址 | 寄存器 | 读回 | 解释 |
| --- | --- | --- | --- |
| `0xE0042000` | `DBGMCU_IDCODE` | `0x10076413` | `DEV_ID=0x413`（REV_ID=0x1007）。`0x413` 为 STM32F405/F407/F415/F417 **共用**的 DEV_ID → 只能确认到"F4x5/F4x7 类"，不能仅凭它区分 F405 与 F407 |
| `0xE000ED00` | `CPUID` | `0x410FC241` | Cortex-M4 r0p1（与 F405/F407 一致） |
| `0x1FFF7A22` | `FLASH_SIZE`（单位 KiB） | `0x0400` = **1024 KiB** | 1 MB Flash → F405x**G**（RG/VG/ZG/IG 都为 1 MB，**无法据此确定封装与引脚数**） |
| `0x1FFF7A10` | `UID`（96 位） | `28 00 21 00 11 50 33 4d 33 38 33 20` | 芯片唯一 ID（可作"确实是同一块板"的锚点） |

> 注：`docs/hardware-validation.md` §3.5 记录过"运行中读 `0x1FFF7A20/22` 读回 0"。本次 `probe-rs read`（会短暂 halt 内核）读回 `0x0400`，
> 与前者不矛盾，但说明"运行中读回 0"不可作为 Flash 容量依据。**容量以本次 `0x0400` 为准。**

## 2. Flash 读取（判断板上是否残留厂商固件/配置）

```text
$ probe-rs read --chip STM32F405RG --protocol swd --speed 1000 b8 0x08000000 917504 -o main.bin -f binary   # 0x08000000..0x080DFFFF
$ probe-rs read --chip STM32F405RG --protocol swd --speed 200  b8 0x080E0000 131072 -o tail.bin -f binary   # 0x080E0000..0x080FFFFF
```

| 文件 | 范围 | SHA256 | 大小 |
| --- | --- | --- | --- |
| `main.bin` | `0x08000000..0x080DFFFF` | `054EB36A18B3C0FCC531F6FC589A9E85535FE900076E4CA52BCFE445A2A1482E` | 917 504 B |
| `tail.bin` | `0x080E0000..0x080FFFFF` | `B5A41C3758763BBEC72769FAB4A2533BF2DB0B6312D93D25A695F9E4B9E02260` | 131 072 B |

分析结果（对 `main.bin` + `tail.bin` 全量做可打印 ASCII 串扫描与字节分布统计）：

- 非擦除（非 `0xFF`）字节 **264 213** 个，全部落在 **`0x08000000..0x08040EBB`**；`0x08040EBC..0x080FFFFF` **全部 `0xFF`**（已擦除）。
- `tail.bin` 131 072 字节**全为 `0xFF`**（无任何可打印串）。
- `main.bin` 中 742 条可打印串全部是当前 KestrelOS release 固件与其常量/符号噪声；**未发现任何厂商固件或配置残留**
  （未出现 `BTFL` / `Betaflight` / 板名 / 传感器型号等标识串）。

结论：**板上 Flash 不提供任何"这块板原本是什么、焊了什么器件"的线索**（芯片曾被整片擦除后再烧 KestrelOS）。
该测量排除了"从旧固件配置反推板型/器件"的路径，不产生任何器件型号结论。

## 3. 与既有实机证据的一致性（不重复测量，引用归档日志）

| 事实 | 证据（归档日志） |
| --- | --- |
| HSE 8 MHz → PLL 168 MHz 已锁定（说明 8 MHz 晶振实物存在且起振） | `docs/evidence/f405-selftest-round3.log`：`[diag] clock src=HsePll sysclk=168000000 … hserdy=true pllrdy=true sws_pll=true … ok=true` |
| I2C1（PB6/PB7）：上拉有效、总线空闲为高、`probe(0x3C)=NoAck` | 同上：`[diag] i2c timing_ok=true … scl_high=true sda_high=true probe_3c=NoAck sr1=0x0000 sr2=0x0000 ok=true` |
| SPI1（PA5/6/7 + 软件片选 PA4）：配置/发送通路 OK；MISO 未被任何器件驱动（读到 0x00）；PA7–PA6 未短接 | 同上：`[diag] spi cr1=0x035c … sent=4 got=0x00,0x00,0x00,0x00 … wired=false ok=true` |
| USART1（PA9/PA10）：发送 OK；无外部设备应答（`wired=false`，PA9–PA10 未短接） | 同上：`[diag] uart … sent=4 recv=0 … wired=false ok=true` |
| 板载 LED1（PB12，低有效）经 Board 句柄读回为高（熄灭） | 同上：`[diag] board_driver board=true(kestrel-f405 …)`（selftest 的 Board 段只断言 `led1` 与 `button`） |
| 调试/控制台：J-Link SWD + RTT | `src/rtt.rs`、`docs/hardware-validation.md` §1 |

## 4. 边界（本次测量**没有**做的事）

- 未做 I2C **全地址扫描**（固件里只有 `probe(0x3C)` 一处地址，见 `src/selftest.rs` `check_i2c`）；除 `0x3C` 外**没有任何地址被探测过**。
- 未对 SPI1 的任何片选（PA4 及其他候选引脚）做"从设备是否存在/ID 是什么"的探测（需要器件协议知识，超出只读盘点范围）。
- 未做任何物理外观检查（板型丝印、芯片封装、元件位号、原理图）——这只能由持有开发板的人提供。
- 未测量电源轨、上拉阻值、总线电容、中断引脚连线。
- 未烧录任何新固件。
