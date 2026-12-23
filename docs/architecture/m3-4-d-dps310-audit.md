# M3-4-D 阶段 A 审计：DPS310 驱动实现前的接口与设施核查

本文件是 M3-4-D（首个真实传感器驱动 + 工程教学文档）**阶段 A** 的交付物：在写任何驱动代码
之前，核对 HAL / Board / Driver / 测试设施是否够用，列出**必须补齐的最小缺口**与已定下的
实现方案。范围只到"接口可用性"，不写实现细节。

> 证据口径：本文的"可用/不可用"来自对当前工作树（`f610890` 之后、M3-4-C 已合入）的**读码**；
> 未做任何硬件访问（硬件事实见 §1，由用户确认，不是本次探测得到）。

---

## 1. 已确认硬件事实（用户提供，**不再猜测**）

| 项目 | 值 | 用途 |
| --- | --- | --- |
| MCU | STM32F405RGT6（LQFP64） | 平台 `platform-stm32f405` |
| 器件 | Infineon DPS310XTSA1（气压计） | 驱动型号 |
| 接口 | I2C | `embedded_hal::i2c::I2c<SevenBitAddress>` |
| 实例 | I2C1 | `platform::stm32f4::i2c::Instance::I2c1` |
| SCL | **PB8** | 板级 `I2C1_SCL` |
| SDA | **PB7** | 板级 `I2C1_SDA` |
| SDO | 10 kΩ 下拉到 GND | 决定地址最低位为 0 |
| 7 位地址 | **0x76** | `DeviceSpec.link = DeviceLink::I2c { .., addr7: 0x76 }` |

**不得**为了确认地址再扫描任何其他 I2C 地址；**不得**改猜引脚/型号。

---

## 2. HAL 设施核查（结论：够用，缺 1 个小 trait）

| 需要的能力 | 现有设施 | 结论 |
| --- | --- | --- |
| 打开 I2C1（PB8/PB7，100 kHz） | `hal::stm32f4::I2c::init(inst, scl, sda, hz)`；`platform::stm32f4::pinmux::i2c_pins(I2c1, PB8, PB7) == true`（SCL ∈ {PB6,PB8}，SDA ∈ {PB7,PB9}，AF4） | **可用** |
| 设备句柄（绑定地址） | `SharedI2c::device(addr7) -> I2cDevice`（`I2cDevice::address()`、`transaction`、`transaction_timeout`） | **可用** |
| 事务（写寄存器/读寄存器/连续读） | `I2c::transaction(addr, &mut [Write, Read])`；相邻 `Write→Read` 合并为 repeated START（`should_merge_write_read`），事务整段持 `BusLock` | **可用** |
| 等锁超时 | `I2cDevice::transaction_timeout(Timeout, ..)`（M3-4-C C1） | **可用** |
| 总线恢复 | `SharedI2c::recover()` / `RecoverableBus`（M3-4-C C3）；SPI 侧 `NOT IMPLEMENTED` | **可用**（仅 I2C） |
| 延时（测量等待） | `embedded_hal::delay::DelayNs`：`hal::stm32f4::DwtDelay`（实机）、`hal::mock::MockDelay`（主机/QEMU，只计数不真等） | **可用** |
| 有界等待语义 | `hal::block::{wait_until, WaitMode}`（M3-3） | 可用（本驱动用自有有界轮询，见 §4） |
| 驱动取"绑定地址" | **没有**：`embedded_hal::i2c::I2c::transaction(address, ops)` 每次都要传地址，但驱动不应持有"这块板接在哪个地址"这个板级事实 | **缺口 1** |
| 设备状态/健康度 | `drivers::device::{DeviceState, DeviceHealth}`（M3-4-C C5） | **可用** |
| 共享总线静态存放 | `hal::slot::SharedSlot<T>`（M3-4-C C2） | 可用（驱动不需要，应用按需） |

### 缺口 1：`I2cTarget`（最小补充，HAL）

在 `src/hal/i2c.rs` 增一个**一方法** trait（并导出）、为 `I2cDevice<'_, B>`、`hal::mock::MockI2c`
与 `&mut T` 实现：

```rust
pub trait I2cTarget: embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress> {
    /// 本句柄固定的 7 位地址（驱动把它原样回填给事务，不参与"选哪个器件"的决策）。
    fn addr7(&self) -> u8;
}
```

- **为什么不是把地址塞进驱动 `Config`**：地址是**连接事实**（Board/应用侧），协议参数才是驱动配置
  （`docs/architecture/m3-4-driver-design.md` §6.1 归属表）。塞进 `Config` 会把板级事实写进驱动。
- **为什么不是驱动自己构造 `I2cDevice`**：那要驱动依赖 `SharedI2c` 的具体泛型（反而更紧）。
- **为什么不是 `new(dev, addr7, cfg)` 传地址**：与 `I2cDevice` 已绑定的地址重复，且两者不一致时
  `I2cDevice::transaction` 会返回 `HalError::Config`，属于可避免的自相矛盾。
- 规模：trait 1 个方法 + 3 个实现（`I2cDevice`、`&mut T`、`MockI2c`），不改任何既有行为。

## 3. Board 侧核查（结论：**必须改**，与已确认硬件不一致）

| 项 | 现状 | 应改为 | 影响 |
| --- | --- | --- | --- |
| `boards/kestrel_f405/pins.rs::I2C1_SCL` | **PB6** | **PB8**（SDA 仍 PB7） | 板级文档表、`peripherals.rs` 注释同步 |
| `boards/kestrel_f405/config.rs::has_i2c_devices` | `false` | `true` | 该字段语义是"板上是否已确认连接 I2C 从器件" |
| `boards/kestrel_f405/devices.rs::DEVICES` | `&[]`（空表） | 1 条 `dps310` 记录（`name`/`driver: "dps310"`/`DeviceLink::I2c{I2c1, 0x76}`/`irq: None`） | 表从"空"变"1 条" |
| `boards/kestrel_f405` 模块文档表 | I2C1 PB6/PB7；"未验证任何 I2C 从器件" | PB8/PB7；DPS310@0x76 已确认 | 文档与代码一致 |
| `selftest::m34::check_board_devices` | 断言 `DEVICES.is_empty()` | 断言表里恰好 1 条且字段符合 0x76/I2C1/无 IRQ | 断言名不变、计数不变 |
| `selftest::m34::check_i2c_recover_hw` | 硬编码 PB6/PB7 | PB8/PB7（与真实接线一致） | 断言名不变、计数不变 |
| `selftest::m7`/`m2` 的 I2C1 断言 | PB6/PB7 | **不改**（它们只验证外设寄存器配置，PB6/PB7 仍是合法 AF4 组合；历史证据不被改写） | 无 |

> 说明：`has_i2c_devices` 目前没有断言读取它（读码确认）；改值只影响语义与文档。

## 4. 测试设施核查（结论：缺 2 项，都是 mock 侧）

| 需要 | 现状 | 缺口 |
| --- | --- | --- |
| DPS310 寄存器空间 | `MockI2c.regs: [u8; 8]`，指针 `& 7` 回绕 | **缺口 2a**：寄存器到 0x28、校准系数块 0x10..0x21 共 18 字节，8 字节放不下 |
| 总线错误注入 | `MockI2c` 无故障注入（`MockSpiBus` 有 `fail_next`） | **缺口 2b**：无法从 mock 侧制造 `Error::Bus` |
| 测量未完成/超时 | 由"就绪位一直为 0"自然构造 | 够用（无需新设施） |
| 独立算法向量 | 主机侧 Python 精确有理数计算（`fractions.Fraction`） | 需在 D 阶段生成并落证据（见 §6） |

最小改动（`src/hal/mock.rs`，不改字段语义）：

- `regs: [u8; 8]` → `regs: [u8; 128]`（指针按长度回绕）；`MockI2c::new` 仍全 0；
- 加 `fail_next: bool`（下一次事务返回 `Err(HalError::Bus)`）、`reg_value(reg)`/`set_reg(reg, v)`/`set_regs(&[(u8,u8)])`；
- 实现 `I2cTarget`（`addr7() -> self.addr`）。

既有自测只用寄存器 0..7 的读写，扩大文件不改变其期望；`hal.mock_traits` 与 `m2`/`m34` 断言
须重跑确认。

## 5. 驱动模块划分（阶段 B 落地，`drivers/official/dps310/`）

任务书"建议目录 `src/drivers/dps310/`"与仓库现状（源码根下 `drivers/official/<name>/`）不同：
按仓库既有布局落在 **`drivers/official/dps310/`**（与 `drivers/official/jedec_id.rs` 同级），
在 `drivers/official/mod.rs` 挂 `pub mod dps310;`。

| 文件 | 职责 | 不含 |
| --- | --- | --- |
| `regs.rs` | 寄存器地址、位掩码、产品/修订 ID 掩码、采样率/过采样枚举与寄存器编码、比例因子表、忙时公式、24-bit 原始值解析 | 补偿数学、设备生命周期 |
| `calib.rs` | 18 字节校准块解码（位拼接 + 有符号扩展）、合理性检查、`Coefficients` | 总线访问 |
| `calc.rs` | 温度/压力补偿（纯函数，整数精确有理数）、单位类型 `Temperature`（m°C）/`Pressure`（Pa） | 寄存器、总线 |
| `config.rs` | `Config`（过采样/采样率/模式/轮询策略）+ `Default` + 配置合法性检查 | 总线访问 |
| `error.rs` | `Error<E>`、`ConfigError`、`CalibrationError`、`Phase`、`Channel` | — |
| `mod.rs` | `DRIVER` 常量、设备句柄 `Dps310<D, DL>`（`new`/`identify`/`init`/`read_raw`/`sample`/`recover`/`state`/`health`/`coefficients`/`config`），数据手册约定与本层边界说明 | 板级引脚/地址/实例 |

驱动只依赖 `hal::{I2c, I2cTarget, DelayNs, I2cOperation, SevenBitAddress}` 与 `drivers::device`；
不出现 `platform::`、`stm32`、寄存器地址（0x400/0xE000）、`board`、`kernel`。

### 5.1 DPS310 关键事实（来源：官方数据手册 + 两个独立参考实现，均为公开源码）

来源（只用于**核对寄存器/公式**，不进代码注释之外的依赖）：

- Infineon 官方 Arduino 库 `DPS310-Pressure-Sensor`（`DpsClass.cpp`/`Dps310.cpp`/`util/dps310_config.h`/`dps_config.h`）；
- Linux `drivers/iio/pressure/dps310.c`；Zephyr `drivers/sensor/infineon/dps310/dps310.c`。

| 事实 | 值 |
| --- | --- |
| 数据寄存器 | 0x00..0x02 压力（大端 24-bit 有符号）、0x03..0x05 温度 |
| 配置 | 0x06 PRS_CFG（rate bit6:4、osr bit3:0）、0x07 TMP_CFG（bit7 TEMP_SENSOR、rate 6:4、osr 3:0） |
| 测量/状态 | 0x08 MEAS_CFG（CTRL 2:0；TMP_RDY bit5、PRS_RDY bit4、SENSOR_RDY bit6、COEF_RDY bit7） |
| 其他配置 | 0x09 CFG_REG（TEMP_SE bit3、PRS_SE bit2、FIFO_EN bit1、SPI_EN bit0） |
| 复位 | 0x0C 写 0x09（数据手册：约 15 ms 后可访问；Linux 等 15–55 ms） |
| 身份 | 0x0D：**PROD_ID = bit3:0（掩码 0x0F）**，**REV_ID = bit7:4（掩码 0xF0）**；DPS310 的 PROD_ID = 0x00（DPS422 = 0x0A） |
| 校准 | 0x10..0x21 共 18 字节；`c0/c1` 12-bit 有符号，`c00/c10` 20-bit，`c01/c11/c20/c21/c30` 16-bit |
| 校准来源 | 0x28 COEF_SRCE bit7 指示校准用的温度传感器（须写进 TMP_CFG bit7） |
| 过采样/采样率档 | 0..7 对应 1/2/4/8/16/32/64/128 |
| 比例因子 | 524288, 1572864, 3670016, 7864320, 253952, 516096, 1040384, 2088960（按 OSR 档 0..7） |
| 测量忙时（Infineon 公式） | `((20 << mr) + (16 << (osr + mr))) × 0.1 ms`；超过 990 ms 的连续配置被官方库拒绝 |
| 温度补偿 | `T(°C) = c0/2 + c1 · T_raw/kT` |
| 压力补偿 | `P(Pa) = c00 + P_raw/kP · (c10 + P_raw/kP · (c20 + P_raw/kP · c30)) + T_raw/kT · (c01 + P_raw/kP · (c11 + P_raw/kP · c21))` |
| 位移位 | OSR 档 > 3（>8×）时置 TEMP_SE/PRS_SE，否则清 0 |
| 已知芯片缺陷 | 部分批次温度偏高约 40 °C；官方库写 0x0E/0x0F/0x62 五个寄存器修正（Linux 先读 0x32 bit1 判断是否已修正） |

**温度/压力公式必须用整数精确有理数实现**（`i128` 分子/分母、对称四舍五入），不用浮点：
`no_std` + 无 FPU 假设、结果可逐位复现、可写独立精确向量（见 §6）。

## 6. 测试与验证方案（阶段 D 落地）

| 测试面 | 载体 | 断言/证据 |
| --- | --- | --- |
| 寄存器读写、连续读、ID 正确/错误、校准解析、24-bit 解析、温度/压力补偿、非法配置、总线错误、未就绪、超时、恢复 | `src/selftest.rs` 新增 `m34d` 模块（`MockI2c` + `MockDelay`，双 ISA） | `m34d.*` 断言；QEMU ARM 与 RISC-V 侧（RISC-V 无 `hal` 不编译本模块） |
| 独立算法向量 | 主机 Python `fractions.Fraction` 按数据手册公式算精确值，写成 `docs/evidence/m3-4-d-dps310-algorithm-vectors-*.log`（含脚本与输出），常量进 `m34d` 断言 | 温度/压力与精确有理数解一致（含舍入边界、溢出边界） |
| 真实硬件 | (a) 自测新增 `m34d.dps310_hw`（F405 限定）：I2C1@PB8/PB7、0x76、读 ID、读校准、init、温度/压力合理性、连续 N 次采样稳定性；(b) 应用示例任务 `applications/examples/baro_logger.rs`（仅 `board-kestrel-f405`）：`hw.sh --chip f405 --app` 的 RTT 日志 | `docs/evidence/f405-selftest-d-round{1,2,3}.log`、`f405-app-dps310-*.log` |
| 编译 | `./run.sh --check`（含跨 ISA 驱动独立性）、F405 release、`./scripts/status.sh --check` | 证据日志 |
| 不回归 | F405 selftest 3× 连续全过（计数 73 → N，按 Q7 先例重绑 commit）；IWDG 负向；QEMU ARM/RISC-V | 新基线写回 STATUS.md |

**基线计数会变**（73 → N、51 → M）：按 M3-4-C 已批准的 Q7 口径，新断言随新 commit 重跑并记录，
旧 73/73 与 51/51 保留为历史。

## 7. 已识别的风险 / 待实测项

1. **产品 ID 实际值**：按数据手册/Infineon 掩码，DPS310 的 `PROD_ID` 字段应为 **0x00**（`0x0D & 0x0F`）。
   Zephyr 用整字节 `== 0x10` 判断，等价于"PROD_ID=0 && REV_ID=1"，对不同修订会误判——本驱动按
   字段比较（`prod_id == 0x00`），并在实机日志里记录整字节以便对照。**实机读到什么就是证据**。
2. **温度修正序列**：若实机温度明显偏高（~60 °C），按官方库的 5 寄存器序列修正（读 0x32 bit1 判断），
   该寄存器未在数据手册公开，驱动里作为**显式可选操作**（不放进 `init()` 自动执行），文档如实标注。
3. **忙时/轮询策略**：等待用 Infineon 忙时公式 + 有界轮询（次数与间隔在 `Config` 里），不做无界重试。
4. **总线恢复边界**：`recover()` 只做外设 SWRST+重写配置，不含 9 脉冲消死锁（继承 M3-4-C 结论）。
5. **板级引脚改动**会影响 F405 自测里所有 I2C1 断言：必须整轮重跑并留日志。
6. **不新增/不修改 Kernel**；若新增静态对象再次耗尽固定表（M3-4-C 曾发生），**暂停并报告**，不擅改内核。

---

## 8. 阶段 F 回填：实现结果与本审计计划的差异（2026-12-23，`eaef34a`）

审计当时列出的两个缺口都按计划补了（`hal::i2c::I2cTarget`、`MockI2c` 128 字节 + 错误注入 + 访问器）。
实现过程中又出现了三处**审计时没有预见**的改动，如实记在这里：

| 新增 | 触发 | 位置 |
| --- | --- | --- |
| selftest 内自带寄存器桩 `m34d::stub`（寄存器在 `static` 原子量里） | 驱动独占句柄后测试仍需在两次调用之间改寄存器（单次模式状态机、就绪位先后）；`MockI2c` 的寄存器在对象里够不到，把 `SharedI2c` 放栈上又会让内核已登记锁表记录栈地址 | `src/selftest.rs`（`mod m34d`） |
| `MEAS_CFG` 两次写间隔 1 ms + 回读控制位校验 + `Error::ModeRejected` | **实机偶发失败**：F405 自测第 2 轮 86/87，现场读回 `MEAS_CFG = 0xC0`（控制位 0 = 目标模式未生效） | `drivers/official/dps310/{regs,mod,error}.rs`；记录 `docs/evidence/f405-selftest-d-round2-anomaly-2026-12-23.md` |
| `Dps310::reset()`（软复位 `0x0C=0x09` → 15 ms → `init`） | 官方库/Linux 对"等就绪超时"的处置就是复位+重新初始化；作为设备级恢复 API 提供，并供实机断言在超时时记录现场后重试 | `drivers/official/dps310/mod.rs` |

计数结果（与审计 §6 的预估不同）：F405 **89/89**（73 + 16）、QEMU ARM **66/66**（51 + 15）、RISC-V 35/35。
断言比预估多两条：`m34d.reset`、`m34d.mode_rejected`（都对应上面新增的能力）。

其它与审计一致的结论：

- 未修改 Kernel，固定容量表容量未动（本阶段新增的 `SharedI2c` 都在 `SharedSlot`/静态槽里发布一次，未新增静态锁）；
- 产品 ID 按字段比较（实测 `0x0D = 0x10`，产品字段 0x00、修订 1），未按整字节写死——审计 §7 的预判成立；
- 温度修正序列未在实机触发（实测 `0x32 = 0x02`，bit1=1）——审计 §7 的预判成立；
- 实机未做错误注入（审计 §6 已列），由 mock 断言覆盖。
