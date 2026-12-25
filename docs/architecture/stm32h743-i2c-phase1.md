# STM32H743 I2C 驱动 · 阶段一（初始化/时序/回读）+ 阶段二（主机传输，§6）

**日期**：2026-12-26　**平台**：STM32H743IIT6 核心板（Cortex-M7，SYSCLK = HSE 8 MHz → PLL1 → 64 MHz）
**范围**：阶段一 = 初始化；阶段二（§6）= probe / write / read / write_read(repeated START) / recover
**状态**：编译通过 + **实机 70/70 通过**（`m7h.i2c_config` + `m7h.i2c_transfer`；0x76 上实测有从设备应答，CHIP_ID 0x50）

---

## 1. 交付物与验收对照

| 验收项 | 落地位置 | 证据 |
| --- | --- | --- |
| I2C1–I2C4 实例映射 | `src/platform/stm32h743/i2c.rs::Instance`（基址 / 序号 / RCC 外设 / 引脚表映射） | 本文件 §2；`i2c.rs` 模块文档表 |
| 寄存器基址、偏移、位域 | `i2c.rs`：CR1/CR2/OAR1/OAR2/TIMINGR/TIMEOUTR/ISR/ICR/PECR/RXDR/TXDR + `CR1_PE`/`CR1_ANFOFF`/`CR1_DNF`/`ISR_BUSY`/`ISR_NACKF` | §2 |
| 内核时钟取自 `clock`（不写死 PCLK1） | `clock::i2c_kernel_hz(I2cClockInstance)` 读 `RCC_D2CCIP2R.I2C123SEL` / `RCC_D3CCIPR.I2C4SEL` + 读回分频算 PCLK1/PCLK4 | 实机 `kernel_hz=64000000`（由 `info()` 读 D1CFGR/D2CFGR/D3CFGR 得出） |
| RCC 使能 + 复位 | `rcc::Peripheral::I2c1..I2c4` → `enable()` + `reset()`（APB1LENR 21/22/23、APB4ENR 7 及对应 RSTR） | §2.3 |
| GPIO AF / 开漏 / 上拉 / 速度 | `gpio::init_alt(pin, af, OpenDrain, Up, VeryHigh)`；`pinmux::af_for_pins()` 给出 AF4（I2C4 的 PB6/PB7 = AF6） | 实机 `cfg_ok=true`（MODER/OTYPER/PUPDR/OSPEEDR/AFR 位段回读） |
| 100 kHz / 400 kHz 的 `TIMINGR` | `i2c::timing(kernel_hz, speed_hz, BusParams)` | §3 推导 + 实机 `timingr_100k=0x1095a49e`、`timingr_400k=0x009a3859` |
| 初始化后回读 CR1/TIMINGR | `init()` 步骤 6：`CR1.PE==1`、`TIMINGR==计算值`、`ANFOFF==0`、`DNF==0`，否则 `Err(Verify)` | 实机 `cr1_100k=cr1_400k=0x00000001` |
| 无从设备时总线空闲 | `I2c::is_idle()`（`ISR.BUSY==0`）+ GPIO `IDR` 读 SCL/SDA 为高 | 实机 `isr_*=0x00000001`（BUSY=0）、`idle_ok=true` |

**约束遵守**：未改 `src/platform/stm32f4*` 与 F4 `i2c.rs` 的任何一行；未引用 F4 的 CCR/TRISE/SR1/SR2；
驱动内不出现 `64_000_000` 之类频率字面量（内核时钟全部来自 `clock`）；结构保留扩展位（`Instance` 四实例 +
`BusParams` 可调电气参数 + `I2c` 句柄留着阶段二挂事务）；未改 HAL 公共接口（`src/hal/**` 零改动）。

---

## 2. 映射（RM0433 §53 + 数据手册 AF 表）

### 2.1 实例与总线

| 实例 | 基址 | RCC 总线 | 内核时钟选择 | 使能 / 复位 |
| --- | --- | --- | --- | --- |
| I2C1 | `0x4000_5400` | APB1 | `D2CCIP2R.I2C123SEL[13:12]=00` → PCLK1 | `APB1LENR` bit21 / `APB1LRSTR` bit21 |
| I2C2 | `0x4000_5800` | APB1 | 同上 | `APB1LENR` bit22 / `APB1LRSTR` bit22 |
| I2C3 | `0x4000_5C00` | APB1 | 同上 | `APB1LENR` bit23 / `APB1LRSTR` bit23 |
| I2C4 | `0x5800_1C00` | APB4 | `D3CCIPR.I2C4SEL[21:20]=00` → PCLK4 | `APB4ENR` bit7 / `APB4RSTR` bit7 |

`I2C123SEL` 其它取值（PLL3_R=01、HSI=10、CSI=11）在本模块里：HSI 可直接给出频率（64 MHz），
PLL3_R / CSI 因本工程未配置 → `i2c_kernel_hz()` 返回 `None` → `init()` 返回 `Err(KernelClock)`，
**不猜频率**。

### 2.2 寄存器偏移与用到的位域（I2C v2，不是 F4 的 v1）

| 偏移 | 寄存器 | 用到的位域 |
| --- | --- | --- |
| +0x00 | CR1 | `PE` bit0、`ANFOFF` bit12（0=模拟滤波开）、`DNF[11:8]`（0=数字滤波关） |
| +0x04 | CR2 | 阶段二：`SADD/NBYTES/START/RD_WRN` |
| +0x08 / +0x0C | OAR1 / OAR2 | 从机地址（阶段二） |
| +0x10 | **TIMINGR** | `PRESC[31:28]`、`SCLDEL[23:20]`、`SDADEL[19:16]`、`SCLH[15:8]`、`SCLL[7:0]` |
| +0x14 | TIMEOUTR | 超时（阶段二） |
| +0x18 | ISR | `BUSY` bit15（阶段一判空闲）、`NACKF` bit4（阶段二） |
| +0x1C | ICR | 初始化时清残留标志（写 `0x3F38`） |
| +0x20 | PECR | — |
| +0x24 / +0x28 | RXDR / TXDR | 阶段二 |

### 2.3 GPIO（I2C1 = PB6/PB7，AF4）

`gpio::init_alt()` 依次写：`RCC_AHB4ENR` 端口位 → `MODER=10`（复用）→ `OTYPER=1`（开漏）→
`PUPDR=01`（内部上拉）→ `OSPEEDR=11`（极高速，压下降沿）→ `AFR[0/1]` 对应 4 位 = 4。
开漏 + 上拉是无从设备时 SCL/SDA 保持高电平（总线空闲）的原因；外部上拉仍是必要的（内部上拉偏弱）。

---

## 3. `TIMINGR` 推算依据

记 `t_I2CCLK = 1/kernel_hz`、`t_PRESC = (PRESC+1)·t_I2CCLK`。每条计数对应的时间：

```text
t_SCLL   = (SCLL+1)·t_PRESC      驱动 SCL 低电平（含下降沿）
t_SCLH   = (SCLH+1)·t_PRESC      释放 SCL 到下一次拉低
t_SDADEL =  SDADEL ·t_PRESC      SCL 下降沿 → SDA 变化（数据保持）
t_SCLDEL = (SCLDEL+1)·t_PRESC    SDA 变化 → SCL 上升沿（数据建立）
```

开漏总线的**上升沿由外部上拉决定**，外设只能决定"拉低"和"释放"的时刻，因此周期与规范量的关系是：

```text
t_LOW  = t_SCLL              （低电平由外设主动压低）
t_HIGH = t_SCLH + t_rise     （释放后先上升 t_rise，再保持到下次拉低）
T      = t_SCLL + t_SCLH + t_rise
```

步骤（`i2c::timing()`）：

1. **PRESC**：取满足三条**字段容量下限**的最小 `t_PRESC`（分辨率最好），再按 `t_I2CCLK` 向上取整：
   `t_PRESC ≥ (t_LOW_min+t_filter)/256`（SCLL 8 位）、`≥ (t_su_dat+t_filter)/16`（SCLDEL 4 位）、
   `≥ (t_fall+t_filter)/15`（SDADEL 4 位且无 +1）；`PRESC ≤ 15`。
2. `SCLL = ceil((t_LOW_min + t_filter)/t_PRESC) − 1`
3. `SCLH = ceil((T − t_SCLL − t_rise)/t_PRESC) − 1`
4. `SDADEL = ceil((t_fall + t_filter)/t_PRESC)`（上限 15）
5. `SCLDEL = ceil((t_su_dat + t_filter)/t_PRESC) − 1`（上限 15）

规范最小值：标准模式 100 kHz → t_LOW 4700 ns、t_HIGH 4000 ns、t_su_dat 250 ns；
快速模式 400 kHz → t_LOW 1300 ns、t_HIGH 600 ns、t_su_dat 100 ns。
电气参数默认 `BusParams { rise=300, fall=100, filter=50 }`（`filter` = 模拟滤波器典型延迟，
因为 `ANFOFF=0` 保持开）。算完再**回代校验**：`t_SCLL ≥ t_LOW_min`、`t_SCLH + t_rise ≥ t_HIGH_min`、
`f_SCL = 1/T` 与目标偏差 ≤ ±20%、各字段不溢出，否则返回 `None`（不写寄存器）。

### 3.1 本板实算（kernel_hz = 64 MHz，`BusParams::default()`）

| 速率 | PRESC | SCLDEL | SDADEL | SCLH | SCLL | t_LOW | t_HIGH | 实际 f_SCL | TIMINGR |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 100 kHz | 1（t_PRESC=30 ns） | 9 | 5 | 164 | 158 | 4770 ns | 4950+300 = 5250 ns | 99.80 kHz（−2‰） | `0x1095a49e` |
| 400 kHz | 0（t_PRESC=15 ns） | 9 | 10 | 56 | 89 | 1350 ns | 855+300 = 1155 ns | 399.2 kHz（−1‰） | `0x009a3859` |

两行数值与**实机回读完全一致**（见 §4）。换 PCLK 或换内核时钟源后不用改代码：`t_i2c` 变化 →
PRESC/SCLL/SCLH 自动重算（例：kernel 100 MHz → 100 kHz 得 `0x10e8f6ed`、400 kHz 得 `0xef5486`）。

---

## 4. 实机验证记录

**命令**：`./scripts/hw.sh --chip h743 --selftest`（release，探针 STLink V2，`probe-rs`）
**结果**：**69/69 通过**（`自测结论：全部通过`），新断言 `m7h.i2c_config` = `[通过]`
**日志**：`docs/evidence/h743-release-selftest-20261226-031957.log`

```text
[diag] h7_i2c inst=i2c1 scl=PB6 sda=PB7 af=4 kernel_hz=64000000
       timingr_100k=0x1095a49e timingr_400k=0x009a3859
       cr1_100k=0x00000001 cr1_400k=0x00000001
       isr_100k=0x00000001 isr_400k=0x00000001
       init_ok=true cfg_ok=true idle_ok=true clock_ok=true distinct_ok=true ok=true
```

断言覆盖（`src/selftest.rs::check_h7_i2c`，100 kHz 与 400 kHz 各一次，测完 `deinit()`）：

- `init_ok`：`init()` 返回 Ok；`TIMINGR` 回读 == 计算值；`CR1 == 0x1`（只有 `PE`）；`ISR.BUSY == 0`。
- `cfg_ok`：PB6/PB7 回读 MODER=10、OTYPER=开漏、PUPDR=上拉、OSPEEDR=极高速、AFR=4。
- `idle_ok`：PB6、PB7 的 `IDR` 均为高（开漏 + 上拉 + 无从设备 → 总线空闲）。
- `clock_ok`：两次初始化取到的内核时钟相同且非 0（= PCLK1 64 MHz，来自寄存器读回而非常量）。
- `distinct_ok`：两种速率算出的 `TIMINGR` 互不相同（证明是按速率算的，不是常量）。
- 时钟树同时复验：`[diag] h7_clock src=HsePll sysclk=64000000 … dev_permille=-12 ok=true`。

**波形/电平证据（阶段一）**：无收发事务 → SCL/SDA 不产生时钟脉冲，只有"空闲高电平"这一静态事实。
① 寄存器侧：`ISR.BUSY=0` + PB6/PB7 的 `IDR` 回读为高（`idle_ok=true`）；
② 引脚侧：**2026-12-26 用户实测 PB6(SCL)/PB7(SDA) 空闲电平均为 3.3 V 正常**（仪器读数，非代码回读）。
动态波形（上升/下降时间、t_LOW/t_HIGH、SCL 频率）**尚无事务 → NOT VERIFIED**，留到阶段二。

---

## 5. 边界（阶段一）

- 只有初始化/关闭（`deinit()`：清 `CR1.PE` + 关外设时钟）；**没有** START/地址/读写/PEC/超时/从机模式。
- 未做：外部上拉阻值实测、`TIMEOUTR` 硬件超时、多主仲裁、`DNF` 数字滤波（默认关）。
- 阶段二（主机传输）已实现在同一批文件里，见 §6。

---

## 6. 阶段二：主机传输（2026-12-26 已实现 + 实机验证）

### 6.1 API（`src/platform/stm32h743/i2c.rs`）

| 方法 | 做什么 | 结束方式 |
| --- | --- | --- |
| `probe(addr7)` | `START + addr(RD_WRN=1) + NBYTES=1`，读到 1 字节后丢弃（不写任何寄存器） | `AUTOEND` 自动 STOP；`Ok(())` = 有器件应答，`Err(NoAck)` = 无器件 |
| `write(addr7, data)` | `START + addr(W) + data` | `AUTOEND` 自动 STOP |
| `read(addr7, buf)` | `START + addr(R) + buf.len()` | `AUTOEND` 自动 STOP |
| `write_read(addr7, wr, rd)` | `START + addr(W) + wr`，**不发 STOP**，再置 `START + RD_WRN` → **repeated START** + `addr(R) + rd` | 第二段 `AUTOEND` 自动 STOP |
| `recover()` | 总线恢复：`PE=0` → 两脚切开漏 GPIO 输出 → 敲 9 个 SCL + 手工 STOP → 回 AF + 重写 `TIMINGR` + `PE=1` + 回读校验 | — |
| `set_timeout_us(us)` | 等标志预算（默认 `DEFAULT_TIMEOUT_US = 25_000`，按 I2C 规范 25 ms 量级） | — |

错误类型新增：`Addr`（地址 > 0x7F）、`NoAck`、`Timeout`、`Bus`（`BERR/ARLO/OVR/TIMEOUT` 或传输前 `BUSY`）、
`TooLong`（>255 字节，`CR2.NBYTES` 只有 8 位；`RELOAD` 分段留阶段三）。

机制要点（都是实机撞出来的，不是照抄文档）：

- **完成判据**：`AUTOEND=1` 时硬件置的是 `STOPF`，不是 `TC`；`TC` 只在 `AUTOEND=0`（总线被保住、准备
  repeated START）时出现。所以正常传输等 `STOPF`，`write_read` 的第一段等 `TC`。
- **repeated START 必须重新置 `START`**：只写 `RD_WRN+NBYTES` 会让外设直接收尾（实测 `STOPF=1` 然后超时）。
- 每次传输前 `begin()`：确认 `PE=1`、写 `ICR=0x3F38` 清残留标志、`ISR.BUSY` 必须为 0，否则 `Err(Bus)`。
- 失败收尾 `abort()`：只在"仍 `BUSY` 且没有 `STOPF`"时补 `CR2.STOP`（短等）、读走残留 `RXDR`、清 `ICR`，
  保证任何失败路径都不会把总线留在占用状态。
- 超时预算用 `clock::sysclk_hz()` 折算（不写死频率），每轮约 1/4 指令周期保守估。

### 6.2 实机验证

**命令**：`./scripts/hw.sh --chip h743 --selftest`　**断言**：`m7h.i2c_transfer`（H743 断言 69 → **70**）
**日志**：`docs/evidence/h743-release-selftest-20261226-040137.log`　**结果：70/70 通过**

```text
[diag] h7_i2c_data addr=0x76 reg=0x00 rd=[0x50, 0x03] device=true ident=0x50 data_ok=true (diag)
[diag] h7_i2c_transfer inst=i2c1 scl=PB6 sda=PB7 addr=0x76 probe=ok write=ok write_read=ok
       read=ok recover=ok burst_ok=true counts=10,10 device=true ident=0x50 data_ok=true
       op_ok=true clean_ok=true recover_ok=true isr_after=0x00000001,0x00000001 ok=true
```

**总线上确实有从设备**：地址 `0x76` 应答，寄存器 `0x00` 读回 `0x50` —— 与 **BMP388** 数据手册的
CHIP_ID（0x50）一致（`0x76` = BMP388 SDO 拉低地址）。**用户已确认（2026-12-26）：`0x76` 就是其气压计**
（即这块板上的 BMP388）。因此这次不只是"构造不出 NACK"，而是有真器件的
ACK + 真实数据回读：

- `probe=ok`（地址 ACK）、`write=ok`（写 1 字节内部地址）、`write_read=ok`（repeated START 读 2 字节）、
  `read=ok`、`recover=ok`（9 clock + STOP 后重新初始化成功）；
- `data_ok=true`：对同一寄存器 `0x00` 做两次 `write_read`，两次读到的字节相同（证明数据稳定、不是残留/垃圾）；
  读到的 `ident=0x50` 与 BMP388 手册一致（**人工核对**；断言只要求"两次一致 + 读成功"，不绑定具体器件型号，
  换别的传感器也不会假失败）；
- `clean_ok=true`：每次操作后 `BUSY=0`、`NACKF/STOPF/TC` 与错误标志全清（`isr_after=0x00000001` = 只有 `TXE`）；
- `burst_ok=true`：每个速率连打 10 次 `probe`（`counts=10,10`）全部成功；
- 无从设备场景同样成立：`probe/write/read/write_read` 对空地址返回 `NoAck`，而不是 `Timeout`（不会挂死）
  —— 单板上没有器件时断言依然通过（`device=false` 分支）。

**波形**：阶段二开始有真实 SCL 脉冲了。自测里每个速率有 10 次探测的脉冲串（`counts=10,10`）可抓；
需要用户用示波器/逻辑分析仪实测 **SCL 频率 ≈ 100 kHz / 400 kHz**、START/STOP 与 repeated START 形态，
与 §3 的 `TIMINGR` 计算对照。在用户给出读数之前，**SCL 频率实测仍是 NOT VERIFIED**。

### 6.3 阶段二边界

- 仍是轮询（无中断/DMA）；无 `TIMEOUTR` 硬件超时（用软件预算）；无 10 位地址；无 `PEC`；无从机模式；
  单段 ≤ 255 字节（`RELOAD` 分段未做）。
- `read()` 不带内部寄存器地址（就是读当前指针），读寄存器请用 `write_read()`。
- 未接 HAL 适配器（`embedded_hal::i2c::I2c` / `I2cTarget` 的 H743 实现）与 Board（`--app` 仍拒绝）。
- 用户已确认 BMP388 驱动"先不急"→ 本轮不写 `drivers/official/bmp388`（那是用户自己的代码）。
