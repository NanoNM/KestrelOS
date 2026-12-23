//! DPS310 寄存器与协议常量（**Driver 层**，只依赖数据手册事实）。
//!
//! 本模块只放"数据手册说了什么"：寄存器地址、位掩码、产品/修订 ID 编码、过采样/采样率档位编码、
//! 补偿用比例因子表、单次测量忙时公式、24 位有符号原始值解析。它**不含**补偿数学
//! （[`super::calc`]）、**不含**设备生命周期（[`super`]）、不出现任何平台/引脚/总线类型。
//!
//! # 事实来源
//!
//! - Infineon《DPS310 / DPS368 Digital Pressure Sensor》数据手册：§4 寄存器映射、§4.9 补偿公式、
//!   Table 9（比例因子）、Table 16（测量时间）；
//! - Infineon 官方驱动库 `DPS310-Pressure-Sensor`（`src/util/dps310_config.h`、`dps_config.h`）：
//!   位掩码与产品 ID 字段位置；
//! - Linux `drivers/iio/pressure/dps310.c`、Zephyr `drivers/sensor/infineon/dps310/dps310.c`：
//!   初始化序列与轮询口径（交叉核对用，未复制代码）。
//!
//! **注意**：本模块的地址是**器件寄存器地址**，与 MCU 外设地址无关（分层检查禁止驱动出现平台地址）。

// ---------------------------------------------------------------------------
// 寄存器地址（数据手册 §4 寄存器映射）
// ---------------------------------------------------------------------------

/// 压力结果寄存器块首字节（0x00..0x02，大端 24 位；0x00 为最高字节）。
pub const REG_PRESSURE: u8 = 0x00;
/// 温度结果寄存器块首字节（0x03..0x05，大端 24 位；0x03 为最高字节）。
pub const REG_TEMPERATURE: u8 = 0x03;
/// 压力配置寄存器：采样率 bit6:4、过采样 bit3:0。
pub const REG_PRS_CFG: u8 = 0x06;
/// 温度配置寄存器：bit7 温度传感器选择、采样率 bit6:4、过采样 bit3:0。
pub const REG_TMP_CFG: u8 = 0x07;
/// 测量配置/状态寄存器：控制 bit2:0、就绪/自检标志 bit4..bit7。
pub const REG_MEAS_CFG: u8 = 0x08;
/// 通用配置寄存器：位移位使能 bit3:bit2、FIFO bit1、SPI 模式 bit0。
pub const REG_CFG_REG: u8 = 0x09;
/// FIFO 状态寄存器（本驱动不启用 FIFO，仅文档说明）。
pub const REG_FIFO_STS: u8 = 0x0B;
/// 复位寄存器：写 [`RESET_MAGIC`] 触发软件复位。
pub const REG_RESET: u8 = 0x0C;
/// 产品与修订 ID 寄存器。
pub const REG_PRODUCT_ID: u8 = 0x0D;
/// 校准系数块首字节（0x10..0x21，共 [`COEF_LEN`] 字节）。
pub const REG_COEF_BASE: u8 = 0x10;
/// 校准系数来源寄存器：bit7 指出校准所用的温度传感器（内部/外部）。
pub const REG_COEF_SRCE: u8 = 0x28;

// ---------------------------------------------------------------------------
// 位掩码与编码值
// ---------------------------------------------------------------------------

/// 复位寄存器的魔数（数据手册：写 0x09；之后约 15 ms 才能再次访问）。
pub const RESET_MAGIC: u8 = 0x09;
/// 软复位后到可以再次访问器件的最短等待（微秒）——数据手册 §4.8 的"约 15 ms"。
pub const RESET_WAIT_US: u32 = 15_000;
/// `MEAS_CFG` 两次写（先清控制位、再写目标模式）之间的间隔（微秒）。
///
/// 数据手册/官方库没有给出数字；这里是**实测得出的工程间隔**：Linux 驱动的注释指出
/// "MEAS_CFG 必须先写 0 才会正确更新"，而它用 read-modify-write + 独立事务（间隔数百微秒）。
/// 本驱动在 100 kHz 下把两次写紧挨着发（间隔约 0.3 ms）时，实机偶发模式写入未生效
/// （读回 `MEAS_CFG = 0xC0`：控制位仍为 0；证据见
/// `docs/evidence/f405-selftest-d-round2-anomaly-2026-12-23.md`），因此留 1 ms。
pub const MEAS_MODE_SWITCH_DELAY_US: u32 = 1_000;

/// 产品 ID 字段掩码（0x0D bit3:0）。
pub const PRODUCT_ID_MASK: u8 = 0x0F;
/// 修订 ID 字段右移位数（0x0D bit7:4）。
pub const REVISION_ID_SHIFT: u32 = 4;

/// DPS310 的产品 ID 字段值（0x0D & 0x0F）。
///
/// 这是**字段**值而不是整字节值：0x0D 的高 4 位是修订号，不同批次会变；把整字节固定成某个值
/// （例如要求 `0x0D == 0x10`）会把"修订号 1 + 产品 0"绑死，换批次就误判。因此本驱动只比较低 4 位。
pub const PRODUCT_ID_DPS310: u8 = 0x00;
/// DPS310 **不**使用的同族产品 ID（DPS422），仅用于错误信息里区分"接错了型号"。
pub const PRODUCT_ID_DPS422: u8 = 0x0A;

/// MEAS_CFG：温度测量使能（命令模式与背景模式共用）。
pub const MEAS_TEMP_EN: u8 = 0b0000_0010;
/// MEAS_CFG：压力测量使能。
pub const MEAS_PRS_EN: u8 = 0b0000_0001;
/// MEAS_CFG：背景模式位（0 = 命令模式，1 = 连续背景测量）。
pub const MEAS_BACKGROUND: u8 = 0b0000_0100;
/// MEAS_CFG：控制位掩码（bit2:0）。
pub const MEAS_CTRL_MASK: u8 = 0b0000_0111;
/// MEAS_CFG：压力结果就绪标志（读走结果后由器件清零）。
pub const MEAS_PRS_RDY: u8 = 0b0001_0000;
/// MEAS_CFG：温度结果就绪标志（读走结果后由器件清零）。
pub const MEAS_TMP_RDY: u8 = 0b0010_0000;
/// MEAS_CFG：传感器自检完成标志。
pub const MEAS_SENSOR_RDY: u8 = 0b0100_0000;
/// MEAS_CFG：校准系数就绪标志（上电/复位后约 40 ms 置位）。
pub const MEAS_COEF_RDY: u8 = 0b1000_0000;

/// TMP_CFG bit7：温度测量使用"校准所用的传感器"时为 1（外部 MEMS）。
pub const TMP_CFG_SENSOR_BIT: u8 = 0x80;

/// CFG_REG bit3：温度结果位移位使能（过采样档 > 8× 时必须置位）。
pub const CFG_TEMP_SHIFT_EN: u8 = 0b0000_1000;
/// CFG_REG bit2：压力结果位移位使能（过采样档 > 8× 时必须置位）。
pub const CFG_PRS_SHIFT_EN: u8 = 0b0000_0100;

/// 控制字节：全部停（空闲/待机）。
pub const CTRL_IDLE: u8 = 0x00;
/// 控制字节：单次温度测量（命令模式）。
pub const CTRL_MEASURE_TEMP: u8 = MEAS_TEMP_EN;
/// 控制字节：单次压力测量（命令模式）。
pub const CTRL_MEASURE_PRS: u8 = MEAS_PRS_EN;
/// 控制字节：背景模式连续测量温度 + 压力。
pub const CTRL_CONTINUOUS_BOTH: u8 = MEAS_BACKGROUND | MEAS_TEMP_EN | MEAS_PRS_EN;

/// 校准系数块长度（字节）。
pub const COEF_LEN: usize = 18;

/// 过采样/采样率档位索引的最大值（0..=7 对应 1/2/4/8/16/32/64/128）。
pub const INDEX_MAX: u8 = 7;

/// 补偿用比例因子表（Table 9）：索引 = 过采样档位索引（0..7）。
///
/// 为什么档位 4..7（16×..128×）的因子反而变小：这些档位的原始结果被器件右移了若干位
/// （`CFG_REG` 的位移位使能），因子随之缩小以保持补偿公式的量纲一致。
pub const SCALE_FACTORS: [u32; 8] = [
    524_288, 1_572_864, 3_670_016, 7_864_320, 253_952, 516_096, 1_040_384, 2_088_960,
];

/// 取过采样档位索引对应比例因子（越界返回 `None`，不 panic）。
pub const fn scale_factor(index: u8) -> Option<u32> {
    if index <= INDEX_MAX {
        Some(SCALE_FACTORS[index as usize])
    } else {
        None
    }
}

/// 该过采样档位是否需要置位移位使能（数据手册：过采样 > 8× 即档位索引 > 3）。
pub const fn shift_enable(index: u8) -> bool {
    index > 3
}

/// 拼一个配置寄存器字节：采样率索引放 bit6:4，过采样索引放 bit3:0。
pub const fn cfg_byte(rate_index: u8, osr_index: u8) -> u8 {
    ((rate_index & 0x07) << 4) | (osr_index & 0x07)
}

/// 单次测量忙时（微秒），Infineon 官方库 `calcBusyTime()` 的公式：
/// `((20 << rate) + (16 << (osr + rate))) × 0.1 ms`。
///
/// 该值来自数据手册 Table 16：`rate = 0`（1 Hz）时与手册的"测量时间"一致
/// （OSR 1× ≈ 3.6 ms、OSR 128× ≈ 206.8 ms）。连续模式用它算一个完整测量周期的长度。
pub const fn busy_time_us(rate_index: u8, osr_index: u8) -> u32 {
    let mr = (rate_index & 0x07) as u32;
    let osr = (osr_index & 0x07) as u32;
    ((20u32 << mr) + (16u32 << (osr + mr))) * 100
}

/// 连续模式允许的最大忙时（微秒）：官方库取 `(1000 - 10) × 0.1 ms = 990 ms`，
/// 即"每秒测量预算里留 10 ms 余量"。超过它的采样率 + 过采样组合在器件上无法稳定工作。
pub const MAX_BUSY_TIME_US: u32 = 990_000;

/// 温度自校准状态寄存器（**数据手册未公开**，Infineon 官方库与 Linux 驱动用它判断芯片是否需要
/// 下述修正；本驱动只读它，不依赖其它未公开位）。
pub const REG_FUSE_STATUS: u8 = 0x32;
/// `REG_FUSE_STATUS` 的 bit1：为 1 表示芯片已带修正，无需写修正序列。
pub const FUSE_STATUS_FIXED: u8 = 0x02;
/// 温度修正序列（**未公开寄存器**，照抄 Infineon 官方库 `DpsClass::correctTemp()`）：部分批次芯片
/// 温度偏高约 40 °C，写这 5 个寄存器后修正。仅在 `Dps310::apply_temperature_correction()` 显式
/// 调用时执行，`init()` 不自动做。
pub const TEMPERATURE_CORRECTION_SEQUENCE: [(u8, u8); 5] = [
    (0x0E, 0xA5),
    (0x0F, 0x96),
    (0x62, 0x02),
    (0x0E, 0x00),
    (0x0F, 0x00),
];

/// 把 3 个字节按大端拼成 24 位有符号原始值（数据手册：结果为 24 位补码）。
pub const fn parse_i24(bytes: [u8; 3]) -> i32 {
    let raw = ((bytes[0] as i32) << 16) | ((bytes[1] as i32) << 8) | (bytes[2] as i32);
    // 符号扩展：bit23 为符号位。用减法而不是移位，避免依赖 i32 移位的有符号实现细节。
    if raw & 0x0080_0000 != 0 {
        raw - 0x0100_0000
    } else {
        raw
    }
}
