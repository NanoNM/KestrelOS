# 从硬件到驱动：KestrelOS 的第一个真实传感器驱动（DPS310）

> 本文是一份**可以独立阅读、跟着复现**的工程教程：从 STM32F405 与 DPS310 的接线、I2C 帧格式、
> 数据手册里的补偿公式，一直讲到 KestrelOS 的分层、代码实现、mock/算法/实机验证与排障。
>
> 读完之后你应当能够：看懂一个 MEMS 气压计的数据手册、写一个符合 KestrelOS 分层约束的驱动、
> 用独立向量验证算法、并在真实开发板上自证"读取到的确实是真实温度与气压"。

---

## 0. 阅读须知（证据口径、版本与产物）

| 项 | 值 |
| --- | --- |
| 代码基线 | M3-4-D（驱动实现在 `drivers/official/dps310/`，应用示例在 `applications/examples/baro_logger.rs`） |
| 硬件事实（用户确认，非本文探测） | STM32F405RGT6（LQFP64）+ DPS310XTSA1；I2C1；**SCL=PB8、SDA=PB7**；SDO 经 10 kΩ 下拉到 GND；7 位地址 **0x76** |
| 设计依据 | 数据手册（DPS310/DPS368 Digital Pressure Sensor）§4 寄存器、§4.9 补偿公式、Table 9 比例因子、Table 16 测量时间；Infineon 官方驱动库 `DPS310-Pressure-Sensor`；Linux `drivers/iio/pressure/dps310.c`、Zephyr `drivers/sensor/infineon/dps310/dps310.c`（后三者用于交叉核对寄存器与序列） |
| 架构依据 | [`docs/architecture/m3-4-driver-design.md`](../architecture/m3-4-driver-design.md)（设备/总线/配置模型）；阶段 A 审计 [`m3-4-d-dps310-audit.md`](../architecture/m3-4-d-dps310-audit.md) |

**三类验证必须分开看**（本文任何地方都不会把一类说成另一类）：

| 类别 | 载体 | 能证明什么 | 不能证明什么 |
| --- | --- | --- | --- |
| 算法/主机向量 | `docs/evidence/gen_dps310_vectors.py`（Python 精确有理数）→ `docs/evidence/m3-4-d-dps310-algorithm-vectors-2026-12-23.log` | 补偿数学与数据手册一致、舍入与边界正确 | 不代表硬件行为 |
| mock 断言 | `src/selftest.rs` 的 `m34d.*`（`MockDelay` + 自建寄存器桩），在 **QEMU ARM 与 F405** 上都会跑 | 寄存器序列、状态机、错误分类、身份/校准解析逻辑正确 | 不代表真实器件能应答 |
| 实机 | `m34d.dps310_hw` 断言（F405 自测内）+ `hw.sh --chip f405 --app` 的 RTT 日志 | 真实 DPS310 在真实 I2C1 上被正确初始化并读到合理的温度/气压 | 错误注入（实机无法安全制造总线故障） |
| 交叉编译/纯度 | `./run.sh --check`（grep + RISC-V+hal 编译） | 驱动不依赖平台/寄存器/Board，分层方向正确 | 不代表运行正确 |

---

## 第一章 项目背景

### 1.1 为什么选 DPS310

KestrelOS 之前只有一个**示例级**驱动（`drivers/official/jedec_id.rs`，读 SPI NOR Flash 的 JEDEC ID，
纯 mock 验证）。要让"驱动生态"从基础设施变成真实能力，需要一个**真器件**来跑通全链路。DPS310 合适在：

- 它**真的在板子上**（M3-4-A 审计阶段板上还确认不了任何器件，M3-4-D 由用户给出了确定接线）；
- I2C 协议简单（写 = `[寄存器, 值]`；读 = `[寄存器] + repeated START + n 字节`），能把学习重点放在
  "寄存器编排 + 校准数据解析 + 补偿算法 + 错误处理"，而不是总线细节；
- 它有一个**必须自己算**的补偿过程（24 位原始值不是物理量！），是讲"驱动算法"的好素材；
- 它有几个**容易踩的坑**：产品 ID 字段与整字节的混淆、过采样档位与比例因子/位移位的联动、
  连续模式忙时限制、`MEAS_CFG` 控制位要先清 0 才能写入、部分批次芯片的温度缺陷。

### 1.2 KestrelOS 当前架构（与本项目相关的部分）

```text
Application（applications/）  —— 决定采样周期、错误策略，显式初始化设备
      │  只看到 Board 的资源句柄 + HAL trait + Driver API
      ▼
Board（boards/kestrel_f405/） —— 板级事实：引脚、外设实例、器件连接表（地址/片选/IRQ）
      │  不写寄存器、不管协议、不依赖 Driver
      ▼
HAL（src/hal/）              —— 平台无关总线能力：I2c/I2cTarget/SharedI2c/I2cDevice、DelayNs、
      │                         DeviceHealth（stored in drivers）…；总线锁在 HAL
      ▼
Platform（src/platform/）    —— 芯片寄存器操作（GPIO/AF、I2C 外设、DWT 延时）
      ▼
Hardware（STM32F405 + DPS310）
```

而且这些**分层约束是被机械检查的**（`./run.sh --check`）：`drivers/` 里不能出现平台/寄存器/芯片符号，
`boards/` 里不能出现 `crate::drivers`，`applications/` 里不能出现 `hal::stm32f4`/`Board::claim` 等；
驱动还要在 RISC-V + `hal` 目标上**真的编译通过**（证明它只依赖 HAL trait，而不是只靠 grep 躲检查）。

### 1.3 传感器驱动在 RTOS 里的作用

传感器驱动是"物理世界 → 有单位数字"的那一层。它要做四件事，缺一不可：

1. **协议**：把数据手册的寄存器序列翻译成总线事务（哪些寄存器先写、等什么状态位、何时读）；
2. **数据**：把原始字节解成有符号整数，再把校准系数与原始值算成带单位的物理量；
3. **边界**：区分"总线出错/没初始化/身份不对/配置非法/未就绪/超时/数据无效"，让上层能正确处置；
4. **所有权与隔离**：谁持有总线、谁初始化、谁决定采样周期。RTOS 里这些不能混：多个任务共享一条
   总线需要互斥；设备的初始化必须由**持有它的任务**显式做，而不是在某个"驱动注册表"里偷偷做。

### 1.4 本项目最终要实现什么

- `drivers/official/dps310/`：寄存器、校准、补偿、配置、错误、设备句柄六个模块；
- `boards/kestrel_f405/devices.rs`：DPS310 的连接事实（I2C1、0x76、无 IRQ）；
- `applications/examples/baro_logger.rs`：应用示例（取资源、建驱动、显式 init、周期采样、错误恢复）；
- 验证：13 条 mock/算法断言 + 1 条实机断言，F405 自测连续 3 次全过；QEMU ARM/RISC-V 不回归；
  IWDG 负向测试不回归；一份算法独立向量日志与一份实机 RTT 日志。

---

## 第二章 硬件基础

### 2.1 STM32F405RGT6（本板）

- Cortex-M4F，最高 168 MHz；本板时钟：8 MHz HSE → PLL → 168 MHz（见 `boards/kestrel_f405/config.rs`）。
- I2C1 是"复用功能"外设：引脚不是固定的 GPIO，而是要把 GPIO 配成**复用功能 + 开漏 + 上拉**，
  再由 `AF4` 把引脚连到 I2C1 外设（`src/platform/stm32f4/pinmux.rs` 的 `af_for_i2c = 4`）。
- I2C 时钟来自 PCLK1（42 MHz）。100 kHz 标准模式时 `CCR = PCLK1/(2·100k) = 210`
  （自测断言 `m34.i2c_recover_hw` 里的 `ccr_ok` 就是在验证这个值）。

### 2.2 DPS310 是什么

Infineon DPS310 是一颗气压 + 温度传感器：

- 气压部分是一个**电容式 MEMS 膜片**，压力改变膜片形变 → 电容变化 → 读出电路；
- 温度部分有一个内部传感器，芯片同时支持**外接（MEMS）温度传感器**测量（`TMP_CFG` bit7）；
- 内部 ADC 输出 **24 位有符号原始值**（`P_raw`、`T_raw`），不是物理量；
- 出厂时每颗芯片都写了**校准系数**（9 个整数，存在寄存器 0x10..0x21），补偿公式必须用它们；
- 采样率与过采样档位可配（1..128），过采样越高越准、越慢（Table 16）。

> 关键认识：**"读出 24 位整数" ≠ "得到气压"**。原始值与物理量之间差一个由校准系数和比例因子
> 决定的非线性补偿（第四章）。驱动必须把这步做完，才能返回 `Pressure`/`Temperature`。

### 2.3 I2C 通信原理（只讲本项目用到的部分）

```text
            ┌──── 一次"写寄存器"事务（DPS310） ────┐
SDA:  S  A6 A5 A4 A3 A2 A1 A0 W [ACK]  R7..R0 [ACK] D7..D0 [ACK]  P
SCL:  ─┐ ┌─┐ ┌─ …                                                       ─┐ ┌─
       └─┘ └─┘

            ┌──── 一次"读寄存器"事务：repeated START ────┐
SDA:  S  0x76+W [ACK]  reg [ACK]  Sr  0x76+R [ACK]  data [ACK]  P
                       ^^^^^^^^^^^^^^^^^^^^^^^^^^^^
                       读指针写完不 STOP，直接 Sr 转入读方向
```

- **START (S)**：SCL 高时 SDA 下降；**STOP (P)**：SCL 高时 SDA 上升；
- **地址字节**：7 位地址 + 1 位读写位（0=写、1=读）；从设备应答 = 第 9 个时钟拉低 **ACK**；
- **repeated START (Sr)**：不发 STOP 直接再发 START，用于"先写寄存器指针、紧接着读数据"，
  防止别的设备抢总线（KestrelOS 的 HAL 在相邻 `Write → Read` 操作时自动合并成这种事务，
  判定函数是 `src/hal/i2c.rs::should_merge_write_read`）。

KestrelOS 的 HAL 把_I2C 事务抽象成 `embedded_hal::i2c::I2c::transaction(address, &mut [Operation])`：
`Transaction` 的一个切片就是"一次持锁的完整会话"。本驱动只发两种切片：

```rust
// 写一个寄存器
&mut [Operation::Write(&[reg, value])]
// 连续读 n 个寄存器（Write→Read 会被 HAL 合并成 repeated START）
&mut [Operation::Write(&[reg]), Operation::Read(&mut buf)]
```

### 2.4 I2C 地址是怎么来的（SDO 下拉 → 0x76）

DPS310 的 7 位地址是 **6 位固定前缀 + 1 位 SDO 电平**：

```text
7 位地址 = 1110_11 [SDO]      // 地址字节 = 0x70 | (SDO << 1)
SDO = GND（本板 10 kΩ 下拉）→ 0b1110110 = 0x76
SDO = VDD                   → 0b1110111 = 0x77
```

所以"地址 0x76"不是软件随便选的，而是**接线决定**的：10 kΩ 下拉把 SDO 拉到低电平。
这也是为什么任务书要求"不得为了验证地址而扫描其他地址"——地址由硬件事实给出，扫描既不必要也不安全。

### 2.5 PB8/PB7 与 AF4 复用关系

```text
STM32F405RGT6
  PB8 ── AF4 ── I2C1_SCL      PB7 ── AF4 ── I2C1_SDA
   │                             │
   └── 4.7kΩ 上拉到 3V3 ─────────┴── DPS310 SCL/SDA
                                     DPS310 VDD/VDDIO → 3V3, GND → GND,
                                     SDO → 10 kΩ → GND（地址 0x76）
```

- **为什么是 AF4**：STM32F4 的复用功能号是芯片固定的，I2C1 在 AF4 上（`pinmux::af_for_i2c` 返回 4）；
- **为什么开漏 + 上拉**：I2C 是"线与"总线，任何设备都可以拉低，所以必须开漏并加上拉电阻；
- **PB8 还是 PB6**：I2C1_SCL 在 STM32F405 上**可以是 PB6 或 PB8**（`pinmux::i2c_pins` 同时接受两者）。
  本板实际走的是 PB8——这正是 M3-4-D 修正 `boards/kestrel_f405/pins.rs` 的原因：板级描述必须
  跟真实接线一致，否则 HAL 会把引脚配到没接线的 PB6 上。

---

## 第三章 DPS310 通信协议（数据手册 §4）

### 3.1 寄存器组织

| 地址 | 名称 | 本项目用途 |
| --- | --- | --- |
| 0x00..0x02 | `PRS_B2..B0` | 压力结果，24 位有符号、大端（0x00 是最高字节） |
| 0x03..0x05 | `TMP_B2..B0` | 温度结果，同上 |
| 0x06 | `PRS_CFG` | bit6:4 采样率、bit3:0 过采样 |
| 0x07 | `TMP_CFG` | bit7 温度传感器选择、bit6:4 采样率、bit3:0 过采样 |
| 0x08 | `MEAS_CFG` | bit7 COEF_RDY、bit6 SENSOR_RDY、bit5 TMP_RDY、bit4 PRS_RDY、**bit2:0 控制位** |
| 0x09 | `CFG_REG` | bit3 TMP_SHIFT_EN、bit2 PRS_SHIFT_EN、bit1 FIFO_EN、bit0 SPI_EN |
| 0x0C | `RESET` | 写 0x09 触发软件复位（约 15 ms 后才能再访问） |
| 0x0D | `PRODUCT_ID/REV` | bit3:0 产品 ID、bit7:4 修订 ID |
| 0x10..0x21 | `COEF`（18 字节） | 校准系数（见第四章） |
| 0x28 | `COEF_SRCE` | bit7：校准所用的温度传感器来源 |

### 3.2 产品 ID：字段，不是整字节

```text
0x0D = [REV_ID(4 位)] [PROD_ID(4 位)]
DPS310 的 PROD_ID 字段 = 0x00；DPS422 = 0x0A
```

**坑**：有的开源代码拿整字节跟 `0x10` 比（等价于"修订号 1 + 产品 0"）。本板实测 `0x0D = 0x10`，
整字节比较**恰好**成立；但换一个修订批次（比如 `0x50`）就会误判。因此驱动只比较低 4 位
（`regs::PRODUCT_ID_DPS310 = 0x00`，掩码 `PRODUCT_ID_MASK = 0x0F`），并把修订号记录到 `Identity`。
自测 `m34d.identity` 专门覆盖"修订号变了仍要接受"这一条。

### 3.3 校准寄存器（0x10..0x21 共 18 字节的位布局）

| 系数 | 位宽 | 有符号 | 来源字节 | 拼接 |
| --- | --- | --- | --- | --- |
| c0 | 12 | 是 | 0,1 | `(b0 << 4) \| (b1 >> 4)` |
| c1 | 12 | 是 | 1,2 | `((b1 & 0x0F) << 8) \| b2` |
| c00 | 20 | 是 | 3,4,5 | `(b3 << 12) \| (b4 << 4) \| (b5 >> 4)` |
| c10 | 20 | 是 | 5,6,7 | `((b5 & 0x0F) << 16) \| (b6 << 8) \| b7` |
| c01 | 16 | 是 | 8,9 | 大端 |
| c11 | 16 | 是 | 10,11 | 大端 |
| c20 | 16 | 是 | 12,13 | 大端 |
| c21 | 16 | 是 | 14,15 | 大端 |
| c30 | 16 | 是 | 16,17 | 大端 |

注意 `c00` 与 `c10` **共用字节 5**（高 4 位给 c00、低 4 位给 c10）——这是最容易写错的地方，
自测用一组"全部取补码边界"的字节（`COEF_EXT`）逐字段验证。

### 3.4 测量配置与状态

- `PRS_CFG` / `TMP_CFG`：低 4 位 = 过采样档位、bit6:4 = 采样率档位；档位 0..7 = 1/2/4/8/16/32/64/128；
- `TMP_CFG` bit7：**必须**与 `COEF_SRCE` bit7 一致（用校准时的同一个温度传感器），否则系数不适用；
- `CFG_REG` bit3/bit2：过采样 > 8×（档位索引 > 3）时置位，否则清零（器件对结果做了位移位，
  比例因子随之变小——见第四章）；
- `MEAS_CFG` bit2:0：`0x00` 空闲；`0x02` 单次温度；`0x01` 单次压力；`0x07` 背景连续（温度+压力）。
  **写入前先把控制位清 0**（Linux 驱动的注释："MEAS_CFG doesn't update correctly unless first written
  with 0"）；
- `MEAS_CFG` bit7 COEF_RDY / bit6 SENSOR_RDY：上电/复位后约 40 ms 置位；
- `MEAS_CFG` bit5 TMP_RDY / bit4 PRS_RDY：结果就绪，读走结果后由器件清零。

### 3.5 数据读取流程（连续模式）

```text
写 PRS_CFG / TMP_CFG / CFG_REG（shift 位）
写 MEAS_CFG = 0 → 写 MEAS_CFG = 0x07（背景连续）
读 MEAS_CFG 直到 (COEF_RDY & SENSOR_RDY)
连续读 0x10..0x21（18 字节）→ 解码校准系数
    ↓（此后每次采样）
读 MEAS_CFG 直到 TMP_RDY
读 MEAS_CFG 直到 PRS_RDY
连续读 0x00..0x05（6 字节）：[压力 3 字节][温度 3 字节]
    ↓
补偿 → 温度(m°C) + 压力(Pa)
```

命令（单次）模式则是：写 `MEAS_CFG=0x02` → 等 `TMP_RDY` → 读 3 字节温度；写 `MEAS_CFG=0x01` →
等 `PRS_RDY` → 读 3 字节压力。（DPS310 没有"一条命令同时测两者"——`0x03` 是同族 DPS422 专有，
所以本驱动不伪造它。）

### 3.6 时序约束（本驱动建立在这些数字上）

| 约束 | 值 | 来源/用途 |
| --- | --- | --- |
| 软件复位后到可访问 | 约 15 ms（官方库等 15–55 ms） | `RESET` 寄存器；本驱动不在 `init()` 里复位 |
| COEF_RDY / SENSOR_RDY | 上电/启动后约 40 ms | `init()` 有界等待 |
| 单次测量忙时 | `((20 << mr) + (16 << (osr + mr))) × 0.1 ms` | Infineon `calcBusyTime()`；`mr=0` 时与 Table 16 一致：OSR 1×≈3.6 ms、8×≈14.8 ms、128×≈206.8 ms |
| 连续模式周期上限 | 990 ms（每秒预算留 10 ms 余量） | Infineon 官方库的 `MAX_BUSYTIME`；超限的组合被平台拒绝 |
| 轮询间隔上限 | 30 ms | 官方库/Linux 都把轮询 sleep 压在 30 ms 内 |

本驱动的默认配置（连续、4 Hz、8×）算下来：`busy = ((20<<2)+(16<<5))×0.1ms = 59.2 ms`/通道，
两通道 118.4 ms；轮询预算 5 ms × 64 = 320 ms ≥ 118.4 ms ✓。

### 3.7 未公开寄存器（如实标注）

部分批次的 DPS310 温度会偏高约 40 °C。Infineon 官方库与 Linux 驱动的修正办法是先读 `0x32`
的 bit1（已修正则跳过），否则写 5 个寄存器：`0x0E=0xA5, 0x0F=0x96, 0x62=0x02, 0x0E=0x00, 0x0F=0x00`。
这 5 个寄存器**不在数据手册的寄存器表里**。本驱动把它做成**显式可选 API**
（`Dps310::apply_temperature_correction()`），`init()` 不自动执行；自测里的实机断言只**读**
`0x32` 记录状态，不写这些寄存器（避免对无需修正的芯片做未公开写入）。

---

## 第四章 气压测量原理（数据手册 §4.9）

### 4.1 原始 ADC 值的含义

结果寄存器给出 24 位**二进制补码**整数（`parse_i24` 做符号扩展）：

```rust
// drivers/official/dps310/regs.rs
pub const fn parse_i24(bytes: [u8; 3]) -> i32 {
    let raw = ((bytes[0] as i32) << 16) | ((bytes[1] as i32) << 8) | (bytes[2] as i32);
    if raw & 0x0080_0000 != 0 { raw - 0x0100_0000 } else { raw }
}
```

范围 −8388608..8388607。它是"ADC 读数"，不是气压/温度；量纲靠比例因子归一：

```text
k = 比例因子（Table 9，由过采样档位查表）
T_sc = T_raw / kT        P_sc = P_raw / kP
```

比例因子表（档位 0..7）：`524288, 1572864, 3670016, 7864320, 253952, 516096, 1040384, 2088960`。
注意 16× 以上的因子**变小**了：这些档位器件会右移结果（需要 `CFG_REG` 的 shift enable），
所以 `T_sc = T_raw/kT` 仍然被归一化到相近的范围。**档位与因子必须配对**，否则补偿结果会差好几个数量级。

### 4.2 温度补偿

```text
T[°C] = c0 / 2 + c1 · (T_raw / kT)
```

- `c0`：温度**偏置**（12 位有符号）。除以 2 是因为数据手册把 c0 的一半编码进系数；
- `c1`：温度**灵敏度**（12 位有符号）：原始值每归一化 1 个单位对应多少摄氏度；
- `T_raw/kT`：归一化后的温度读数。

本驱动返回**毫摄氏度**，把公式整体乘 1000 再通分，只做一次舍入：

```text
T[m°C] = round( 1000·(c0/2 + c1·T_raw/kT) )
       = round( 500·(c0·kT + 2·c1·T_raw) / kT )
```

> **不要**先把 `c0/2` 整除（Infineon 早期库的 `m_c0Half = c0/2` 就是这么做的）：奇数 c0 会丢 0.5 °C。
> 自测 `m34d.temperature` 里 `odd_c0` 一项就验证 c0=41 → 20.5 °C（20500 m°C）而不是 20000。

### 4.3 压力补偿（七项多项式）

```text
P[Pa] = c00
      + P_sc · (c10 + P_sc · (c20 + P_sc · c30))
      + T_sc · (c01 + P_sc · (c11 + P_sc · c21))
```

逐项含义：

| 项 | 含义 |
| --- | --- |
| `c00` | 零压偏置（20 位有符号，单位 Pa） |
| `c10` | 一阶灵敏度（20 位有符号）：压力读数对气压的主增益 |
| `c20`、`c30` | 二阶/三阶**非线性**校正（16 位有符号） |
| `c01` | 压力读数的**温度偏置**漂移（16 位） |
| `c11` | 灵敏度随温度的变化（16 位） |
| `c21` | 非线性随温度的变化（16 位） |

压力**必须**用温度一起补偿（所以本驱动的 `Sample` 同时给出两者；`read_raw` 一次读 6 字节）。

### 4.4 为什么用整数精确有理数（通分推导）

把 `P_sc = P_raw/kP`、`T_sc = T_raw/kT` 代进去，取公分母 `D = kT·kP³`：

```text
分子 N = c00·D
       + P_raw·c10·kT·kP²
       + P_raw²·c20·kT·kP
       + P_raw³·c30·kT
       + T_raw·c01·kP³
       + T_raw·P_raw·c11·kP²
       + T_raw·P_raw²·c21·kP

P[Pa] = round(N / D)
```

- 分母恒正（kT、kP 来自白名单）；舍入规则 = **四舍五入、半值远离零**（`div_round_i128`）；
- 中间量最大量级（用极端系数与满量程原始值算）：`D ≈ 3.9e27`、`|N| ≈ 4.9e33`，`i128` 上限 1.7e38 → 不溢出；
- 温度侧中间量 `(c0·kT + 2·c1·T_raw)·500` 约 2.6e13，`i64` 足够。

主机侧 Python 的精确向量里给出了每个向量的分母/分子量级（`< 2^127: True`），
`m34d.precision` 又用极端系数断言"不 panic、不溢出、越界即 `None`"。

### 4.5 一个完整的算例（独立向量 v1）

系数（`COEF_BASE` 解码结果）：
`c0=80, c1=-100, c00=70000, c10=62650, c01=-100, c11=200, c20=-100, c21=50, c30=-30`；
原始值 `T_raw=104857, P_raw=262144`；过采样 1× → `kT=kP=524288`。

```text
T = 80/2 + (-100)·(104857/524288) = 40 - 20 = 20 °C  → 20000 m°C
P_sc = 262144/524288 = 0.5      T_sc = 104857/524288 = 0.2
P = 70000 + 0.5·(62650 + 0.5·(-100 + 0.5·(-30)))
        + 0.2·(-100 + 0.5·(200 + 0.5·50))
  = 70000 + 0.5·62613.75 + 0.2·12.5
  = 101298.749986... Pa  → 四舍五入 101299 Pa
```

注意末尾的 `.749986`：**截断**的实现会得到 101298，而正确舍入是 101299——`m34d.precision` 正是用这个向量
把"精确有理数"和"提前截断"区分开。v2（同一物理量、把原始值乘 15、kT/kP 换成 8× 的因子）也必须是
101299 Pa，证明"比例因子 + 舍入"在档位之间一致。

### 4.6 有符号数据的处理

- 原始值：24 位补码（`parse_i24`）；
- 系数：12/20/16 位补码，`calib::sign_extend(value, bits)`：
  `masked = value & ((1<<bits)-1); (masked << (32-bits)) >> (32-bits)`；
- 补偿中的中间量：`i64`/`i128` 有符号运算，负数除法按"半值远离零"处理。

---

## 第五章 KestrelOS 驱动架构

### 5.1 四层职责（本项目实际写到的东西）

| 层 | 干什么 | 本项目位置 |
| --- | --- | --- |
| Board | 声明板上有哪些外设/器件、怎么接线（引脚、实例、地址）、把资源交给应用 | `boards/kestrel_f405/{pins,peripherals,devices,mod}.rs` |
| HAL | 提供"已绑定地址的总线句柄"、"共享总线 + 锁"、"延时"等能力；不知道器件 | `src/hal/{i2c,mock,slot,bus,delay…}.rs` |
| Driver | 器件协议：寄存器序列、身份、校准、补偿、错误分类；只认 HAL trait | `drivers/official/dps310/` |
| Application | 取资源、建驱动、显式初始化、决定配置/周期、处理错误 | `applications/examples/baro_logger.rs` |

### 5.2 为什么协议放 Driver，而不是 Application

- **复用**：换一块板、换一个任务，只要拿到 `I2cTarget` 句柄就能用；协议写一次；
- **纯度检查**：驱动里出现 `platform::`、`stm32`、`0x400` 之类会被 `./run.sh --check` 拒绝，
  并且驱动要能在 RISC-V 上编译——这迫使"协议"和"平台"真的分开；
- **可测**：`Dps310<D, DL>` 对 `D`、`DL` 泛型，mock 句柄和真实句柄用同一套代码路径测试；
- **归属清晰**（`m3-4-driver-design.md` §6.1）：地址属于 Board（连接事实），协议参数属于 Driver
  （换器件才改），采样周期/错误策略属于 Application（只有应用关心）。

### 5.3 I2cDevice 与 SharedI2c 的使用方式

```rust
let bus    = res.i2c1.into_i2c_default()?;        // Board → HAL 句柄（占用 PB8/PB7，100 kHz）
let shared = SharedI2c::new(bus);                 // 把独占句柄包成可共享总线
let dev    = shared.device(0x76);                 // 绑定 7 位地址的设备句柄
let mut baro = Dps310::new(dev, HAL_DELAY, Config::default())?;
```

- `SharedI2c::device(addr7)` 返回 `I2cDevice`：它**固定**了地址（`transaction` 时传别的地址会返回
  `HalError::Config`），每次事务整段持有 `BusLock`（内核互斥锁，带优先级继承）；
- 驱动只需要"已绑定地址的句柄"（`hal::i2c::I2cTarget::addr7()`），不需要自己知道地址——
  这样"板子上接在哪"不会渗进驱动；
- 多任务共享同一条总线时用 `hal::slot::SharedSlot` 把 `SharedI2c` 发布成 `'static` 引用
  （`baro_logger` 就是这么做的）；单任务场景可直接在任务栈上持有。

### 5.4 设备所有权与共享总线机制

```text
Board::claim()  → 唯一 Board（全局仅一次） → split() → BoardResources（move-only）
                                                    │ 每个资源只能消费一次
                                                    ├─ led1/led2/button → 无应用使用（原 my_led 已于 2026-12-24 删除）
                                                    └─ i2c1 → baro_logger → SharedI2c → I2cDevice → Dps310
```

- **谁持有谁负责**：`Dps310` 是 `!Copy` 的，字段私有，只能被一个任务持有；
- **共享总线**：`SharedI2c` 持有 `BusLock`，设备句柄通过 `&SharedI2c` 借用它，因此多个设备（多个地址）
  可以共享一条总线而不互相打断事务；
- **总线恢复**：`SharedI2c::recover()`（SWRST + 重写配置）在锁内执行，不会插进别人的事务中间；
- **任务终止**：持有设备句柄的任务不应被终止（栈上句柄不会 drop，占用直到复位为止）；这是 M1.2
  的既有约束，本例的气压计任务常驻。

### 5.5 驱动实例生命周期

| 阶段 | 谁 | 说明 |
| --- | --- | --- |
| 构造 | Application：`Dps310::new(dev, delay, cfg)` | 校验配置；**不访问总线**、不 panic |
| 识别 | Application：`identify()`（`init()` 内部也会先做） | 读 0x0D；不符 → `Error::Identity`，不写配置 |
| 初始化 | Application：`init()` | 写配置 → 等就绪 → 读校准；成功 `mark_ready` |
| 运行 | 应用任务循环 `sample()` / `poll_sample()` | 每次成功/失败更新 `DeviceHealth` |
| 恢复 | 应用：`recover()`（= 重新 `init`，幂等） | 失败保持 `Faulted`；总线类错误先 `shared.recover()` |
| 析构 | 句柄离开作用域 | 释放 HAL 占用 |

**为什么 Board 不自动初始化**（M3-4-B Q9）：初始化会访问总线、可能需要等待、可能失败——这些都属于
"持有设备的那个任务"的上下文，Board 只描述事实。

---

## 第六章 代码实现教学

### 6.1 模块组织

```text
drivers/official/dps310/
├── mod.rs      设备句柄 Dps310<D, DL>：new/identify/init/recover/reconfigure/read_raw/poll_raw/
│               sample/poll_sample/state/health/coefficients；总线读写辅助；健康度记账
├── regs.rs     寄存器地址、位掩码、产品 ID 掩码、档位/比例因子表、忙时公式、24 位解析、未公开修正序列
├── calib.rs    Coefficients + sign_extend + 18 字节解码（含"全 0/全 0xFF"拒绝）
├── calc.rs     Temperature/Pressure 类型 + 温度/压力补偿（整数精确有理数）
├── config.rs   Config/ChannelConfig/PollPolicy/Oversampling/Rate/Mode + ConfigError + validate()
└── error.rs    Error<E>、Activity、CalibrationError
```

依赖方向：`mod.rs → {regs, calib, calc, config, error}`；`calc → calib`；`calib/error → regs` 的常量。
**没有任何文件**引用 `platform::*`、`board::*`、`kernel`、`tasks` 或寄存器地址之外的东西。

### 6.2 寄存器定义（`drivers/official/dps310/regs.rs`）

只放"数据手册说了什么"。几个关键点：

- `PRODUCT_ID_MASK = 0x0F`、`REVISION_ID_SHIFT = 4`、`PRODUCT_ID_DPS310 = 0x00`（字段值！）；
- `MEAS_*` 位掩码与 `CTRL_*` 控制字节（`CTRL_CONTINUOUS_BOTH = 0x07`）；
- `SCALE_FACTORS: [u32; 8]` 与 `scale_factor(index) -> Option<u32>`；
- `cfg_byte(rate_index, osr_index)`；
- `busy_time_us(rate_index, osr_index)`（可 `const` 求值）；`MAX_BUSY_TIME_US = 990_000`；
- `parse_i24([u8; 3]) -> i32`（符号扩展）；
- `REG_FUSE_STATUS = 0x32`、`FUSE_STATUS_FIXED = 0x02`、`TEMPERATURE_CORRECTION_SEQUENCE`
  （都标注为**未公开寄存器**）。

**输入/输出/约束**：纯常量与纯函数，无副作用；所有函数都可在 `const` 上下文或主机侧复算。

### 6.3 校准系数解码（`drivers/official/dps310/calib.rs`）

```rust
pub const fn sign_extend(value: i32, bits: u32) -> i32 {
    let shift = 32 - bits;
    let masked = if bits == 32 { value } else { value & ((1i32 << bits) - 1) };
    (masked << shift) >> shift
}
```

```rust
pub fn from_bytes(raw: &[u8; COEF_LEN]) -> Result<Self, CalibrationError> {
    let all_zero = raw.iter().all(|&b| b == 0x00);
    let all_ones = raw.iter().all(|&b| b == 0xFF);
    if all_zero || all_ones { return Err(CalibrationError::DegenerateRead); }
    Ok(Self::decode_unchecked(raw))
}
```

- **为什么拒绝全 0/全 0xFF**：这是总线悬空或器件未校准时的典型读数，解出来系数全 0/-1 会让补偿
  "看起来算得出来"却毫无意义；任务书明确禁止用伪造/默认校准顶替真实数据；
- **为什么不加更多阈值**：数据手册没有给出系数取值范围，驱动不臆造判据；
- `decode_unchecked` 是逐位布局的 `const` 实现，自测用独立生成的两组 18 字节（`COEF_BASE`/`COEF_EXT`）
  验证每个字段，尤其 c00/c10 共用字节 5 与符号扩展。

### 6.4 补偿（`drivers/official/dps310/calc.rs`）

```rust
pub fn temperature_milli_celsius(coeffs: &Coefficients, tmp_raw: i32, kt: u32) -> Option<Temperature> {
    if kt == 0 { return None; }
    let kt = kt as i64;
    let numerator = (coeffs.c0 as i64 * kt + 2 * coeffs.c1 as i64 * tmp_raw as i64) * 500;
    let milli = div_round_i128(numerator as i128, kt as i128) as i64;
    ...
    Temperature::from_milli_celsius(milli as i32)   // 越界 → None
}

pub fn pressure_pascal(coeffs, tmp_raw, prs_raw, kt, kp) -> Option<Pressure> {
    // 见 §4.4 的通分；一次四舍五入除法；越界 → None
}
```

- **单位类型**：`Temperature` 只能由补偿结果构造（`from_milli_celsius` 做范围检查），`Pressure` 同理。
  所以**类型上就不允许**把原始 24 位值当成温度/压力；
- **返回 `Option`**：越界（温度 −40..+85 °C、压力 30 000..120 000 Pa）或分母为 0 时返回 `None`，
  由设备句柄映射为 `Error::InvalidData(Activity)`；
- **舍入**：`div_round_i128(num, den)` = 正数 `(num + den/2)/den`、负数 `(num - den/2)/den`。

### 6.5 协议配置与校验（`drivers/official/dps310/config.rs`）

`Config { mode, temperature: ChannelConfig{rate, oversampling}, pressure, poll: PollPolicy{interval_us,
max_attempts} }`，`Default` = 连续模式 + 4 Hz + 8× + 5 ms×64。

`Config::validate()` 四条约束（全部有出处）：

1. 连续模式忙时合计 ≤ 990 ms（官方库 `MAX_BUSYTIME`）；
2. `interval_us` ∈ 1..=30 000（官方库/Linux 的轮询 sleep 上限 30 ms）；
3. `max_attempts` ∈ 1..=64；
4. `poll.budget_us() ≥ required_wait_us()`（否则每次读取必然超时，是"永远不可能成功"的配置）。

`required_wait_us()`：连续模式按"温度忙时 + 压力忙时"（官方库同样按两者之和算）；
**单次模式固定按 1 Hz 算**（命令模式由驱动固定写 `rate=0`，与官方库一致）。

`Dps310::new()` 先校验再构造：非法配置返回 `Err(ConfigError)`，**一个总线事务都不会发生**
（自测 `m34d.config_validation` 的 `new_rejected && no_bus`）。

### 6.6 错误类型（`drivers/official/dps310/error.rs`）

```rust
pub enum Error<E> {
    Bus(E),                       // 总线错误原样透传
    Identity { expected, found }, // 0x0D 的产品 ID 字段不符
    NotInitialized,
    Calibration(CalibrationError),// NotReady / DegenerateRead
    Config(ConfigError),
    ModeRejected { wanted, got }, // MEAS_CFG 写入后回读不一致（写成功但没生效）
    NotReady(Activity),           // 非阻塞读：就绪位未置
    Timeout(Activity),            // 阻塞读：轮询预算用尽
    InvalidData(Activity),        // 换算越界 / 依赖温度缺失
}
```

`Activity` 指"卡在哪个阶段"（Sensor/Calibration/Temperature/Pressure），让日志能定位。`E` 是总线句柄的
错误类型（实机/mock 都是 `hal::HalError`），驱动不定义自己的总线错误，也不吞错误。

### 6.7 设备句柄（`drivers/official/dps310/mod.rs`）

**总线访问辅助**（每个动作一个固定切片）：

```rust
fn write_reg(&mut self, reg: u8, value: u8) -> Result<(), Error<D::Error>> {
    let addr = self.dev.addr7();
    let bytes = [reg, value];
    let mut ops = [I2cOperation::Write(&bytes)];
    self.dev.transaction(addr, &mut ops).map_err(Error::Bus)
}

fn read_regs(&mut self, reg: u8, buf: &mut [u8]) -> Result<(), Error<D::Error>> {
    let addr = self.dev.addr7();
    let reg_bytes = [reg];
    let mut ops = [I2cOperation::Write(&reg_bytes), I2cOperation::Read(buf)];
    self.dev.transaction(addr, &mut ops).map_err(Error::Bus)
}
```

**身份**（`read_identity`）：读 0x0D → `product_id = raw & 0x0F`、`revision_id = raw >> 4`；
不符 → `Error::Identity { expected, found }`，**不写任何配置**（`m34d.identity` 断言验证寄存器内容未变）。

**初始化**（`init_inner`，逐步）：

1. `read_identity()`：身份不符直接失败；
2. 读 0x28，取 bit7 作为 `TMP_CFG` bit7（校准来源传感器）；
3. 写 `PRS_CFG`、`TMP_CFG`（连续用配置的 rate，单次固定 rate=0）；
4. 读改写 `CFG_REG`：按过采样是否 >8× 置/清 shift 位，**保留其它位**（`m34d.reg_rw` 预置了 FIFO_EN 验证保留）；
5. `MEAS_CFG`：先写 `meas & !0x07`（控制位清 0），**等 1 ms**，再按模式写 `0x07`（连续）或 `0x00`
   （单次/空闲），**再等 1 ms 后回读控制位校验**；不一致重试一次，仍不一致 →
   `Error::ModeRejected { wanted, got }`（见 §7.8：实机上出现过"写成功但没生效"）；
6. `wait_mask(SENSOR_RDY | COEF_RDY)`：有界轮询，超时 → `Error::Calibration(NotReady)`；
7. 连续读 18 字节 → `Coefficients::from_bytes`：全 0/全 0xFF → `Error::Calibration(DegenerateRead)`；
8. 成功 → `DeviceHealth::mark_ready()`。

任何一步失败都会把 `initialized` 置 `false` 并原样返回错误（不会留下"半个可用"的状态）。
`recover()` 就是再一次 `init()`；`reconfigure(cfg)` 先校验再替换配置并 `init()`；
`reset()` 是**设备级**恢复：写 `RESET=0x09` → 等 15 ms → `init()`（依据见 §6.8）。

### 6.8 一次真实的排障：`MEAS_CFG` 模式写入丢失（`ModeRejected` 的由来）

这是本项目里**唯一一次实机失败**，也是最有教学价值的一段：

1. **现象**：F405 自测偶发 86/87，`m34d.dps310_hw` 报 `timed out while reading temperature`
   （连续模式，预算 64×5 ms = 320 ms）；同一固件其它轮次全部通过；
2. **现场**：断言在失败时读 `MEAS_CFG`，得到 **0xC0**——状态位 `SENSOR_RDY|COEF_RDY` 正常，
   但**控制位 bit2:0 = 0**。含义是目标模式 `0x07` 没被器件接受、器件停在空闲态，
   于是永远不会有 `TMP_RDY`：这不是"等得不够久"，而是"根本没在测"；
3. **依据**：Linux 内核驱动对"等就绪超时"的处置是**复位 + 重新初始化**（说明这类停摆是该芯片
   已知行为）；而 Linux/Infineon 写 `MEAS_CFG` 都是 read-modify-write 独立事务，两次写之间有
   明显间隔；本驱动原先在 100 kHz 下紧挨着发两次写（约 0.3 ms）；
4. **修复**：两次写之间加 1 ms（`regs::MEAS_MODE_SWITCH_DELAY_US`）+ **回读控制位校验** +
   新增 `Error::ModeRejected` + 新增官方处置 `Dps310::reset()`；实机断言记录 `stalls`/`stall_meas`，
   **不静默重试**；
5. **结果**：修复后三轮连续 **89/89**，`stalls=0`。完整记录（含一次证据保管失误的说明）见
   `docs/evidence/f405-selftest-d-round2-anomaly-2026-12-23.md`。

教学要点：**"写成功"不等于"生效"**。对 MCU 外设和传感器都一样——写配置后应回读校验，把
"静默失效"变成"可定位的错误"；否则它会以远处一个超时的形式出现，极难查。

**等待**（`wait_mask`）：

```rust
fn wait_mask(&mut self, mask: u8) -> Result<bool, Error<D::Error>> {
    for _ in 0..self.cfg.poll.max_attempts {
        let meas = self.read_reg(regs::REG_MEAS_CFG)?;
        if meas & mask == mask { return Ok(true); }
        self.delay.delay_us(self.cfg.poll.interval_us);
    }
    Ok(false)   // 预算用尽；调用方决定是"校准未就绪"还是"测量超时"
}
```

`Ok(false)` 的两种映射：`init()` 里 → `Calibration(NotReady)`；`read_raw()` 里 → `Timeout(Activity)`。

**读取**（三种模式）：

- `read_raw()`（阻塞）：连续模式 → 等 `TMP_RDY` 再等 `PRS_RDY` → 一次 6 字节突发读（0x00..0x05）；
  单次模式 → 写 `0x02` 等 `TMP_RDY` 读温度 → 写 `0x01` 等 `PRS_RDY` 读压力；空闲模式 → `NotReady`；
- `poll_raw()`（非阻塞）：连续模式读一次 `MEAS_CFG`，缺哪个就绪位就返回 `NotReady(那个阶段)`；
  单次模式维护两阶段状态机（`single_temperature_raw`/`single_temperature_started`/
  `single_pressure_started`）：第一次调用发温度命令并返回 `NotReady(Temperature)`，温度就绪后读走、
  发压力命令并返回 `NotReady(Pressure)`，压力就绪后返回完整结果；
- `sample()` = `read_raw()` + `compensate()`；`poll_sample()` = `poll_raw()` + `compensate()`。

**补偿**（`compensate`）：用 `self.coeffs` + 当前配置的 `oversampling.scale_factor()`（kT/kP）算温度与压力；
未初始化 → `NotInitialized`；温度越界 → `InvalidData(Temperature)`；压力越界 → `InvalidData(Pressure)`。

**健康度记账**（`track`）：所有硬件访问方法的 `Result` 都过一遍 `track`——成功 `note_ok()`，
失败 `note_err()`；但 `Config`/`NotInitialized` 属于**用法错误**，不污染健康度（不把"参数写错"记成硬件故障）。

### 6.9 与设计契约的一处有意偏差（如实记录）

`m3-4-driver-design.md` §4.3 写 `new(dev, cfg) -> Self`。本驱动是
`new(dev, delay, cfg) -> Result<Self, ConfigError>`：

- 多一个 `delay` 参数：测量等待需要 `DelayNs`，由应用注入（实机 DWT、测试 `MockDelay`）；
- 返回 `Result`：非法配置必须在触碰总线前失败（任务书 §4.4/§4.6 的"非法配置"错误），
  而"配置非法却已构造"的句柄没有可用语义。

### 6.10 Application 调用（`applications/examples/baro_logger.rs`）

关键步骤（与 §5.3 对应）：

```rust
let mut baro = Dps310::new(shared.device(addr7), HAL_DELAY, Config::default())?; // 不碰总线
baro.init()?;                                    // 显式初始化（失败按次数放弃）
for _ in 0..8 { let s = baro.sample()?; ... }    // 周期采样：T(m°C) + P(Pa)
```

应用层的决定：采样周期 `SAMPLE_PERIOD_MS = 200`、失败退避 `BACKOFF_MS = 1000`、错误策略
（`Error::Bus` → 先 `shared.recover()` 再 `baro.recover()`；其它错误直接 `baro.recover()`；连续失败退避）。

`applications/mod.rs` 负责"查表拿地址 → 拆分资源 → 分发"：

```rust
for spec in board.devices() {
    if spec.driver == "dps310" {
        if let crate::board::DeviceLink::I2c { addr7, .. } = spec.link { found = Some(addr7); break; }
    }
}
let resources = board.split();
...
baro_logger::start(i2c1, addr7)
```

注意应用代码里**没有** `hal::stm32f4`、`board::pins`、`Pin::new`、`Board::claim`——
总线句柄类型由 Board 的别名（`board::HalI2cBus`）与延时值（`board::HAL_DELAY`）给出，
`./run.sh --check` 的 `applications/` 纯度检查保证这一点不被破坏。

---

## 第七章 测试教学

### 7.1 为什么需要 Mock

驱动要测的逻辑大部分是"对总线读写的反应"：身份不对要拒绝、就绪位没来要超时、校准块全 0 要报错……
这些在真实器件上**没法稳定复现**（不能拔线、不能把芯片换成别的型号、不能禁止它就绪）。所以：

- **算法**：主机 Python 精确有理数独立算（不复用 Rust 实现）；
- **协议/状态机**：寄存器桩（mock）——想让它回什么就回什么，想让它什么时候就绪就什么时候就绪；
- **真实器件**：只用来证明"在真实硬件上确实能读到合理数据"。

### 7.2 如何模拟 I2C 寄存器

`src/selftest.rs` 的 `m34d::stub` 就是一个**寄存器文件在 `static` 原子量里的 DPS310 从设备**：

- 实现 `embedded_hal::i2c::I2c<SevenBitAddress>` 与 `hal::I2cTarget`（对驱动来说与真实句柄无差别）；
- 事务语义与真实器件一致：`Write([reg, data...])` 设指针并写；`Read(buf)` 从指针读并自增；
- **`MEAS_CFG`（0x08）模拟只读状态位**：写入只影响 bit2:0，bit7:3 由"器件"维护——否则驱动的
  `MEAS_CFG` 写入会把 `COEF_RDY` 抹掉，测出的行为就与真实器件不一致；
- 测试可以随时 `stub::set(reg, value)` 改寄存器（驱动持有句柄时也能改），因此能脚本化
  "先没就绪、再就绪"这类跨调用状态；`stub::fail_next()` 注入一次总线错误。

为什么不用 `hal::mock::MockI2c` 的实例？因为它的寄存器文件在对象里，句柄被驱动 `move` 进去后测试就改不到了；
而把 `SharedI2c` 放在栈上会让内核的已登记锁表记录栈地址（见 `src/kernel/sync.rs` 的表语义）。
`MockI2c` 仍被 `hal.mock_traits` 与 `m34.*` 的总线断言使用；M3-4-D 给它加了 128 字节寄存器文件、
`fail_next` 与 `set_reg`/`reg_value`/`set_regs`。

### 7.3 如何测校准参数解析

主机 Python 按位布局（§3.3 的表）生成 18 字节：

- `COEF_BASE` → 期望 `c0=80, c1=-100, c00=70000, c10=62650, c01=-100, c11=200, c20=-100, c21=50, c30=-30`；
- `COEF_EXT`（每个字段取到补码边界）→ 期望 `c0=-2048, c1=-1, c00=-524288, c10=-1, c01=-1, c11=-32768, c20=-32768, c21=-1, c30=-32768`。

断言 `m34d.calib_decode` 还会逐字段检查 `EXT`（防止"整体恰好相等"掩盖单字段错误）、检查
`sign_extend` 的 12/20/16 位边界、检查全 `0x00`/全 `0xFF` 被拒绝。

### 7.4 如何验证补偿算法

`docs/evidence/gen_dps310_vectors.py` 用 `fractions.Fraction` 按数据手册公式算精确有理数解，
再按"四舍五入、半值远离零"取整。向量与断言：

| 向量 | 输入 | 期望 |
| --- | --- | --- |
| v1 | `BASE`, T=104857, P=262144, kT=kP=524288 | T=20000 m°C, P=101299 Pa（精确值 101298.749986） |
| v2 | 同一物理量、原始值 ×15、kT=kP=7864320 | T=20000, P=101299 |
| v3/v4 | `c0=0,c1=±1,T=32768,kT=524288` | ±63（±62.5 半值远离零） |
| v5 | kT=7864320, kp=1040384（=2^13×127，非 2 的幂分母） | T=20000, P=101299 |
| v6 | 极端系数 + 满量程原始值 | 越界 → `None`（且 `i128` 不溢出） |
| odd_c0 | `c0=41`（奇数） | 20500 m°C（不是先整除的 20000） |

`m34d.pressure` 还验证只置 `c00=101325` 的退化系数算出来就是 101325 Pa（七项里其余为 0）。

### 7.5 如何进行交叉编译与纯度检查

```bash
./run.sh --check --selftest     # 纯度 grep + RISC-V+hal 驱动独立性编译 + QEMU ARM 自测
./run.sh --arch riscv --selftest
./scripts/status.sh --check     # 证据台账一致性（每条 results.jsonl 记录都要在 STATUS.md 有对应）
```

`./run.sh --check` 对驱动的两层检查（`docs/architecture/m3-4-driver-design.md` §7）：

- **grep**：`drivers/` 禁 `platform::|stm32|qemu|0x400|0xE000|volatile|cortex_m` 与 `crate::board|board::`；
- **跨 ISA 编译**：`cargo check --target riscv32imac-unknown-none-elf --no-default-features
  --features arch-riscv32,platform-qemu-virt-riscv32,hal`——在非 STM32 目标上真的编译驱动，
  引用 `platform::stm32f4::*` 会编译失败（审计里做过负例注入验证，见
  `docs/evidence/m3-4-b-driver-independence-method-2026-12-23.log`）。

### 7.6 如何进行 F405 实机验证

```bash
# 自测（含 m34d.* mock 断言 + m34d.dps310_hw 实机断言）
./scripts/hw.sh --chip f405 --selftest --speed 200 --timeout 60 --log <日志>
# 应用示例（RTT 日志里的 [baro] 行就是实机采样）
./scripts/hw.sh --chip f405 --app --speed 200 --timeout 8 --log <日志>
# IWDG 负向测试（确认不回归；会真实复位芯片，破坏性）
./scripts/hw.sh --chip f405 --iwdg-neg --speed 200 --timeout 20 --log <日志>
```

`hw.sh` 会自动在 `docs/evidence/results.jsonl` 追加一条机器记录（`commit` 取当前 `HEAD`），
所以**先提交代码、再跑取证**，证据才绑定到正确的提交。

实机断言的判据（`m34d.dps310_hw`）：产品 ID 字段 0x00；`init()` 成功；校准系数非全 0；
8 次 `sample()` 成功且温度极差 ≤ 1.000 °C、压力极差 ≤ 200 Pa；再 `recover()` 成功。
日志里还会记录真实系数、温度/压力区间与 `0x32` 状态字节（只读诊断）。

### 7.7 如何判断测量结果是否合理

| 量 | 合理范围（本板在室内桌面） | 备注 |
| --- | --- | --- |
| 温度 | 约 5..35 °C（本机实测约 7.7–10.3 °C，室温环境） | 若读到 ~60 °C 以上，考虑 §3.7 的批次缺陷（用 `apply_temperature_correction()`；本机 `0x32 = 0x02`，bit1=1 表示该芯片已带修正，无需写修正序列） |
| 气压 | 约 95 000..105 000 Pa（海拔/天气影响） | 本机实测约 102 300 Pa（≈1023 hPa） |
| 稳定性 | 短时间温度抖动 < 0.1 °C、压力抖动 < 几 Pa | 缓慢漂移（自热）正常；跳变说明配置/时序有问题 |
| 物理自检 | 手按压传感器的开孔时压力应明显上升 | 用于确认读的是真实器件而不是常量 |

---

## 第八章 完整运行流程（启动到第一笔有效气压）

### 8.1 调用链

```text
reset → 启动代码 → runtime::boot()
  ├─ 横幅 + platform::current::init()（时钟/节拍/端口钩子）
  ├─ hal::reclaim::install()
  ├─ timing_check()
  ├─ Board::claim()                         // boards/kestrel_f405：返回唯一 Board
  ├─ application::main(board)
  │    ├─ board.devices() → 找到 driver=="dps310" 的条目 → addr7 = 0x76
  │    ├─ board.split() → BoardResources
  │    │    ├─ led1/led2/button → 无应用使用（原 my_led 已于 2026-12-24 删除）
  │    │    └─ i2c1 → baro_logger::start(i2c1, 0x76) → task_create("baro", 1024, prio 2)
  │    └─ start_scheduler()
  └─ baro_task 开始运行：
       ├─ I2C_SLOT.take() → (bus, 0x76)
       ├─ I2C_BUS.publish(SharedI2c::new(bus)) → shared
       ├─ Dps310::new(shared.device(0x76), HAL_DELAY, Config::default())
       ├─ baro.init()
       │     ├─ read 0x0D → 身份校验（product_id == 0x00）
       │     ├─ read 0x28 → TMP_CFG 的传感器来源位
       │     ├─ write 0x06 / 0x07 / 0x09（shift）/ 0x08（控制位先清 0 再 0x07）
       │     ├─ poll 0x08 直到 SENSOR_RDY|COEF_RDY（最多 64 次 × 5 ms）
       │     ├─ read 0x10..0x21（18 字节）→ Coefficients::from_bytes
       │     └─ health.mark_ready()
       └─ 循环：baro.sample() → 打印 "[baro] #n T=x.xxxC P=yyyyyPa" → delay 200 ms
```

### 8.2 时序（第一笔数据）

```text
时间轴（示意；tick=1 ms，实际时间取决于总线与轮询）
  0 ms     baro_task 启动：I2C1 初始化（PB8/PB7 → AF4 开漏，CCR=210）
  ~1 ms    identify：S 0x76+W reg=0x0D Sr 0x76+R [0x10] P     → PROD_ID=0x00 REV=0x01
  ~2 ms    read 0x28 → 0x80
  ~3..6ms  write 0x06=0x23, 0x07=0xA3, 0x09(shift 清), 0x08=0x00, 0x08=0x07
  ~7..20ms poll 0x08：SENSOR_RDY|COEF_RDY 已置位（无需等待）
  ~21ms    read 0x10..0x21（18 字节，单次 19 字节读事务）
  ~22ms    init 返回 Ok；打印身份与校准系数
  第一轮采样（连续模式，4 Hz / 8×）：
    等 TMP_RDY（本周期约 59.2 ms 后置位）→ 等 PRS_RDY → 读 0x00..0x05（6 字节）→ 补偿
  ~80 ms   打印 "[baro] #1 ..."
  之后每 200 ms 一次（周期由应用决定；器件每 250 ms 产出一组新数据）
```

> 上表时间是**示意性**的（各步骤耗时取决于 I2C 时钟与器件内部时序）；实机看到的真实节奏见
> `docs/evidence/f405-app-dps310-2026-12-23.log`：应用以 200 ms 周期打印，39 笔样本
> `T≈8.95..9.14 °C`、`P=102323 Pa`，身份 `0x0D=0x10`、校准系数为真实读数。

---

## 第九章 常见问题与排障

| 现象 | 可能原因 | 怎么查/怎么修 |
| --- | --- | --- |
| `Error::Bus(NoAck)`（无应答） | 地址不对、接线不对、器件没供电、SDA/SCL 没上拉、引脚不是 PB8/PB7 | 核对 `boards/kestrel_f405/pins.rs` 与 `devices.rs`；`m34d.dps310_hw` 用的是同一组常量；检查上拉与焊接。**不要**通过扫描其他地址"找器件" |
| 地址错误 | SDO 悬空/接高 → 0x77 | 量 SDO 对地电阻（10 kΩ 下拉）；本板固定 0x76 |
| `Error::Identity` | 接错型号（DPS422 等）、读到的不是 ID 寄存器 | 用 `identity()` 看 `product_id`/`revision_id`/`raw`；本机实测 `0x0D=0x10`（产品 0x00、修订 1） |
| `Error::Calibration(DegenerateRead)` | 读到的 18 字节全 0 或全 0xFF（总线悬空/器件未校准/读了错误地址） | 看总线电平与地址；重试 `init()`；仍失败则硬件问题 |
| 校准系数解析错误 | 位拼接/符号扩展实现错（c00/c10 共用字节 5） | 跑 `m34d.calib_decode`；对照 §3.3 表 |
| 原始数据异常（跳变/常量） | 采样率 × 过采样超限（忙时 > 990 ms）、模式不对、没等就绪 | 看 `Config::validate()` 是否通过；用默认配置先跑；确认 `MEAS_CFG` 控制位写对 |
| 温度/气压数值离谱 | **kT/kP 与配置的过采样档位不一致**（改配置却没同步比例因子）、用了错误档位的位移位设置、温度批次缺陷 | 驱动用 `cfg.*.oversampling.scale_factor()` 自动配对；确认 `CFG_REG` shift 位；温度持续偏高 ~40 °C 时用 `apply_temperature_correction()`（§3.7） |
| `Error::NotReady(阶段)` | 非阻塞读取时结果还没好 | 换 `sample()`（有界等待），或下一轮再 `poll_sample()`；这是正常状态，不是错误 |
| `Error::Timeout(阶段)` | 轮询预算小于一个测量周期、器件没在测量（空闲模式）、采样率太高 | 看 `Config::required_wait_us()` 与 `poll.budget_us()`；加大 `max_attempts` 或降采样率 |
| 等锁超时（`HalError::Timeout`，日志里是 `Error::Bus(Timeout)`） | 别的任务长时间持有总线锁 | 这是 HAL 层语义（`SharedI2c::lock_timeouts()` 计数）；用 `I2cDevice::transaction_timeout` 给等锁设上限；参考 `m34.lock_timeout` 断言 |
| 初始化后完全无数据 | `MEAS_CFG` 写入了控制位但模式是空闲（单次模式下不会自动连续测） | 单次模式用 `sample()`（内部会发命令）；连续模式确认 `Mode::Continuous` |
| 应用任务拿到句柄为 `None` | `DeviceSlot` 已被取走/重复启动 | 见 `applications/mod.rs` 的资源分发；一个槽只能交接一次 |

**排障时常用的观测点**：

- `Dps310::state()` / `health()`：`Ready/Faulted` + 成功/失败计数（区分"一直是硬件错误"和"偶发一次"）；
- `Dps310::identity()` / `coefficients()`：实机读到的真实身份与校准（不是常量）；
- `SharedI2c::lock_timeouts()` / `contention()`：总线锁竞争与超时；
- `stub`/`MockI2c` 上的 `writes`/`reads`：mock 层面的"到底发了哪些事务"。

---

## 第十章 后续扩展：把这套方法用到别的 I2C 传感器

不实现别的器件，只总结方法论。给下一个传感器（比如另一个气压/温度/惯性器件的 I2C 型号）时：

### 10.1 步骤清单

1. **先拿硬件事实**：型号、接口、实例、引脚、地址（或片选）、有没有 IRQ。没有实机证据或用户确认就
   不要写进 Board——这是 M3-4-A 的教训。
2. **读数据手册，抄事实**（放进 `regs.rs`）：寄存器表、位掩码、ID 字段、量程/档位表、时间约束。
   把"字段"与"整字节"分清（本项目的产品 ID 教训）；把"未公开寄存器"单独标出来。
3. **校准/系数解码**（`calib.rs`）：找位布局表，写 `sign_extend` + 跨字节拼接；用独立生成的字节验证；
   拒绝明显的无效读数（全 0 / 全 0xFF）。
4. **补偿数学**（`calc.rs`）：先写成精确有理数（Python `Fraction`）做向量，再在 Rust 里用
   `i64`/`i128` 通分实现；定义单位类型（`Temperature`/`Pressure` 之类）让"原始值"和"物理量"在类型上分开；
   想清楚越界时返回什么（本项目返回 `None` → `InvalidData`）。
5. **配置与校验**（`config.rs`）：把"换器件才改"的参数集中；按数据手册的硬限制写 `validate()`
   （忙时/速率/范围），并在构造时就拒绝非法配置。
6. **错误分类**（`error.rs`）：至少区分总线错误、身份错误、配置错误、未就绪/超时、数据无效；
   如果器件有"校准/自检未就绪"，单独一类。
7. **设备句柄**（`mod.rs`）：遵守 `m3-4-driver-design.md` §4.3 的九条契约；`!Copy`、静态、无 trait object；
   只用 `hal` trait（`I2cTarget` + `DelayNs` 或 `SpiDevice` + `DelayNs`）；健康度用
   `drivers::device::DeviceHealth`；把 `new → identify → init → read/sample → recover` 的生命周期
   写清楚。
8. **Board 注册一行**：`devices.rs` 的 `DEVICES` 加 `DeviceSpec`（连接事实）；如果用了新总线/新引脚，
   补 `peripherals.rs` / `pins.rs`。**不**在 Board 里写协议。
9. **应用集成**：在 `applications/` 里查表拿地址 → 取资源 → 建句柄 → **显式初始化** → 周期采样 →
   自己的错误策略。
10. **验证**：
    - 主机独立向量（Python）；
    - mock 断言（寄存器、身份、解析、补偿、配置、未就绪/超时、总线错误、初始化序列）；
    - `./run.sh --check` 与跨 ISA 编译；
    - 实机断言 + 应用 RTT 日志 + 连续 3 次全过的基线；证据绑定提交（`results.jsonl` + `STATUS.md`）。

### 10.2 不要做的事（M3-4 的既有裁决）

- 不造 `trait Device` 框架 / 设备注册表 / `dyn` 对象（`m3-4-driver-design.md` §4.1）；
- 不把地址、引脚、实例写进 Driver 的 `Config`；
- 不在 HAL 里放器件寄存器（HAL 不知道"器件"）；
- 不在 Board 里写协议序列，也不让 Board 依赖驱动类型（`run.sh --check` 会拒绝；
  Board 用字符串名 + `DeviceSpec`）；
- 不为"看起来通用"而给只有一个器件的场景加通用层；
- 不把 mock/QEMU 结果说成实机验证；
- 不在实机上扫描地址、不修改无关驱动、不推送远端。

### 10.3 可以沿用的现成设施

- `hal::SharedI2c` / `hal::I2cDevice` / `hal::i2c::I2cTarget`：共享总线 + 地址绑定 + 事务持锁；
- `hal::slot::SharedSlot`：共享总线/设备发布成 `'static`；
- `hal::mock::{MockI2c, MockDelay}`：HAL 层通用 mock（128 字节寄存器文件 + 错误注入）；
- `drivers::device::{DeviceState, DeviceHealth}`：设备状态与健康度；
- `applications::DeviceSlot`：把资源一次性交给任务的模式；
- `m34d` 断言与测试桩（`src/selftest.rs`）：本项目的协议测试模板。

---

## 附录 A：文件与断言速查

| 文件 | 作用 |
| --- | --- |
| `drivers/official/dps310/{mod,regs,calib,calc,config,error}.rs` | 驱动实现（约 1000 行含注释） |
| `boards/kestrel_f405/{pins,peripherals,devices,config,mod}.rs` | 板级事实（PB8/PB7、DPS310@0x76、`DEVICES`） |
| `applications/examples/baro_logger.rs`、`applications/mod.rs` | 应用示例与资源分发 |
| `src/hal/i2c.rs`（`I2cTarget`）、`src/hal/mock.rs`（MockI2c 128 字节/错误注入） | M3-4-D 的 HAL 小补齐 |
| `src/selftest.rs`（`m34d` 模块） | 13 条 mock/算法断言 + 1 条实机断言 |
| `docs/evidence/gen_dps310_vectors.py` + `m3-4-d-dps310-algorithm-vectors-2026-12-23.log` | 独立算法向量与输出 |
| `docs/evidence/f405-selftest-d3-round1.log`、`docs/evidence/f405-selftest-d3-round2.log`、`docs/evidence/f405-selftest-d3-round3.log`（最终三轮）、`f405-app-dps310-2026-12-23.log`（应用 RTT）、`f405-iwdg-neg-d-2026-12-23.log`（IWDG 负向）、`f405-selftest-d-round2-anomaly-2026-12-23.md`（实机偶发失败记录与修复） | 实机证据 |
| `docs/evidence/qemu-{arm,riscv}-selftest-m3-4-d-*.log` | QEMU 证据 |
| `docs/architecture/m3-4-d-dps310-audit.md`、`m3-4-driver-design.md` | 审计与设计 |

### 断言清单（`m34d.*`）

| 断言 | 证明了什么 |
| --- | --- |
| `m34d.identity` | 产品 ID 字段比较（修订号无关）、身份不符不写配置、健康度记账 |
| `m34d.reg_rw` | 初始化写出的配置字节（PRS_CFG/TMP_CFG）、CFG_REG 读改写保留其它位、shift 位切换、单次模式 rate 固定 1 Hz |
| `m34d.burst_read` | 6 字节突发读（压力+温度）、24 位有符号解析、补偿后的单位结果（v1） |
| `m34d.calib_decode` | 18 字节解码（12/20/16 位）、符号扩展、拒绝全 0/全 0xFF |
| `m34d.raw24` | 24 位有符号解析边界（±8388608、-1、0、±65536） |
| `m34d.temperature` | 温度补偿独立向量（含半值舍入方向、奇数 c0、越界、kt=0） |
| `m34d.pressure` | 压力补偿独立向量（七项、不同 kT/kP、退化系数、越界、kp=0） |
| `m34d.precision` | 舍入 vs 截断（101299 vs 101298）、档位间一致、极端系数不溢出 |
| `m34d.config_validation` | 忙时超限/轮询越界/预算不足被拒；非法配置不触碰总线 |
| `m34d.init_sequence` | 身份/系数保存/健康度/`recover()` 幂等；校准块无效/未就绪时失败且不留已初始化状态 |
| `m34d.bus_error` | 总线错误透传为 `Error::Bus`、Faulted、恢复 Ready、init/read 路径 |
| `m34d.not_ready` | 非阻塞：连续模式两就绪位、空闲模式、单次模式两阶段状态机 |
| `m34d.timeout` | 阻塞：就绪位永不来 → `Timeout(阶段)`、轮询次数有界、单次模式完整序列 |
| `m34d.reset` | 软复位：写 `RESET=0x09`、等待 ≥15 ms、重新 `init()` 后回到 `Ready` 并重读校准系数 |
| `m34d.mode_rejected` | `MEAS_CFG` 写入"不生效"（实机现象）→ `init()` 报 `ModeRejected`、不留已初始化状态；解除后 `reset()` 恢复 |
| `m34d.dps310_hw`（实机） | 真实器件：身份、真实校准、init、8 次采样合理性与稳定性、`recover()` |

> 断言计数会随阶段变化：M3-4-C 时 F405 为 73/73、QEMU ARM 为 51/51；M3-4-D 后为
> F405 **89/89**、QEMU ARM **66/66**、QEMU RISC-V **35/35**（RISC-V 无 `hal`，不编译 `m34d`）。
> 基线以 `STATUS.md` 为准。
