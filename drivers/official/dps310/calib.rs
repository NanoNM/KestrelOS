//! DPS310 校准系数解码（**Driver 层**，纯函数，无总线/无寄存器访问）。
//!
//! # 为什么单独一个模块
//!
//! 校准块（0x10..0x21，18 字节）是**跨字节拼接 + 有符号补码**编码：三个 12 位（c0、c1）、
//! 两个 20 位（c00、c10）、五个 16 位（c01、c11、c20、c21、c30）。这是最容易写错、也最容易
//! 在"看起来算得出来"的情况下悄悄错一位的地方，因此独立成模块并用独立测试向量验证
//! （见 `src/selftest.rs` 的 `m34d.calib_decode`）。
//!
//! # 位布局（数据手册 §4.9 / Table 8，与 Infineon 官方库 `Dps310::readcoeffs()` 一致）
//!
//! | 系数字段 | 位宽 | 有符号 | 来源字节 | 拼接方式 |
//! | --- | --- | --- | --- | --- |
//! | c0 | 12 | 是 | 0,1 | `(b0 << 4) \| (b1 >> 4)` |
//! | c1 | 12 | 是 | 1,2 | `((b1 & 0x0F) << 8) \| b2` |
//! | c00 | 20 | 是 | 3,4,5 | `(b3 << 12) \| (b4 << 4) \| (b5 >> 4)` |
//! | c10 | 20 | 是 | 5,6,7 | `((b5 & 0x0F) << 16) \| (b6 << 8) \| b7` |
//! | c01 | 16 | 是 | 8,9 | 大端 |
//! | c11 | 16 | 是 | 10,11 | 大端 |
//! | c20 | 16 | 是 | 12,13 | 大端 |
//! | c21 | 16 | 是 | 14,15 | 大端 |
//! | c30 | 16 | 是 | 16,17 | 大端 |
//!
//! 系数本身没有物理单位：它们只是数据手册补偿公式（[`super::calc`]）里的整数权重，
//! 量纲由公式里的比例因子（kT/kP）承担。

use super::error::CalibrationError;
use super::regs::COEF_LEN;

/// DPS310 的 9 个校准系数（原始整数，已做符号扩展）。
///
/// 数值范围（由位宽决定）：`c0`/`c1` ∈ [-2048, 2047]；`c00`/`c10` ∈ [-524288, 524287]；
/// `c01`/`c11`/`c20`/`c21`/`c30` ∈ [-32768, 32767]。用 `i32` 统一存放，避免处处转换。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Coefficients {
    /// 温度偏置（12 位有符号）。
    pub c0: i32,
    /// 温度灵敏度（12 位有符号）。
    pub c1: i32,
    /// 压力偏置（20 位有符号）。
    pub c00: i32,
    /// 压力一阶灵敏度（20 位有符号）。
    pub c10: i32,
    /// 压力温度交叉项（16 位有符号）。
    pub c01: i32,
    /// 压力二阶交叉项（16 位有符号）。
    pub c11: i32,
    /// 压力二阶灵敏度（16 位有符号）。
    pub c20: i32,
    /// 压力温度·二阶交叉项（16 位有符号）。
    pub c21: i32,
    /// 压力三阶灵敏度（16 位有符号）。
    pub c30: i32,
}

/// 对一个 `bits` 位宽的补码整数做符号扩展（输入是右对齐、低 `bits` 位有效）。
///
/// 例：`sign_extend(0xFFF, 12) == -1`；`sign_extend(0x800, 12) == -2048`。
/// 输入超出 `bits` 位的部分会被忽略（先掩码再扩展），因此调用方不必自己截断。
pub const fn sign_extend(value: i32, bits: u32) -> i32 {
    let shift = 32 - bits;
    let masked = if bits == 32 {
        value
    } else {
        // 只保留低 bits 位（bits ∈ 1..32，由调用方常量保证；掩码写法对 1..=31 都成立）。
        value & ((1i32 << bits) - 1)
    };
    (masked << shift) >> shift
}

impl Coefficients {
    /// 从 18 字节校准块解码。
    ///
    /// # 错误
    ///
    /// 只拒绝**明显无效的读取**：18 字节全 `0x00` 或全 `0xFF`。这两种是总线悬空/器件未校准时的
    /// 典型值，解出来的系数全是 0 或全是 -1，会让补偿结果看起来"正常"但毫无意义，因此必须拒绝，
    /// 不允许用伪造/默认系数顶替真实校准数据。**其余任何字节组合都按位布局如实解码**——
    /// 数据手册没有给出系数取值范围的判据，本驱动不臆造额外阈值。
    pub fn from_bytes(raw: &[u8; COEF_LEN]) -> Result<Self, CalibrationError> {
        let all_zero = raw.iter().all(|&b| b == 0x00);
        let all_ones = raw.iter().all(|&b| b == 0xFF);
        if all_zero || all_ones {
            return Err(CalibrationError::DegenerateRead);
        }
        Ok(Self::decode_unchecked(raw))
    }

    /// 按位布局解码，不做任何合法性判断（供 [`Self::from_bytes`] 与单元测试使用）。
    pub const fn decode_unchecked(raw: &[u8; COEF_LEN]) -> Self {
        let c0 = sign_extend(((raw[0] as i32) << 4) | ((raw[1] >> 4) as i32), 12);
        let c1 = sign_extend((((raw[1] & 0x0F) as i32) << 8) | (raw[2] as i32), 12);
        let c00 = sign_extend(
            ((raw[3] as i32) << 12) | ((raw[4] as i32) << 4) | ((raw[5] >> 4) as i32),
            20,
        );
        let c10 = sign_extend(
            (((raw[5] & 0x0F) as i32) << 16) | ((raw[6] as i32) << 8) | (raw[7] as i32),
            20,
        );
        let c01 = sign_extend(((raw[8] as i32) << 8) | (raw[9] as i32), 16);
        let c11 = sign_extend(((raw[10] as i32) << 8) | (raw[11] as i32), 16);
        let c20 = sign_extend(((raw[12] as i32) << 8) | (raw[13] as i32), 16);
        let c21 = sign_extend(((raw[14] as i32) << 8) | (raw[15] as i32), 16);
        let c30 = sign_extend(((raw[16] as i32) << 8) | (raw[17] as i32), 16);
        Self {
            c0,
            c1,
            c00,
            c10,
            c01,
            c11,
            c20,
            c21,
            c30,
        }
    }
}
