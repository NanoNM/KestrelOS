//! DPS310 温度/压力补偿（数据手册 §4.9；**纯整数、精确有理数**，无浮点、无总线）。
//!
//! # 公式（数据手册 §4.9.1 / §4.9.2）
//!
//! 记 `T_raw`、`P_raw` 为 24 位有符号原始值，`kT`、`kP` 为比例因子（Table 9，由过采样档位决定，
//! 见 [`super::config::Oversampling::scale_factor`]）：
//!
//! ```text
//! 温度：  T[°C] = c0 / 2 + c1 · (T_raw / kT)
//! 压力：  P[Pa] = c00
//!               + (P_raw/kP) · (c10 + (P_raw/kP) · (c20 + (P_raw/kP) · c30))
//!               + (T_raw/kT) · (c01 + (P_raw/kP) · (c11 + (P_raw/kP) · c21))
//! ```
//!
//! 每个变量的来源见 [`super::calib`] 与 [`super::regs`]：`c*` 是器件出厂校准系数（0x10..0x21 读出），
//! `T_raw`/`P_raw` 是 0x03..0x05 / 0x00..0x02 的结果寄存器，`kT`/`kP` 由配置的过采样档位查 Table 9。
//!
//! # 为什么用整数精确有理数，而不是 `f32`
//!
//! 1. `no_std` + 不假设硬件 FPU：浮点会把"结果依赖编译器/优化级别"带进驱动；
//! 2. 数据手册公式全是**有理数**（分母只有 kT、kP），用整数分子/分母可以做到**零舍入中间误差**，
//!    结果只取决于最后一步"四舍五入到 0.001 °C / 1 Pa"；
//! 3. 便于写独立测试向量（主机侧 Python `fractions.Fraction` 精确算，逐位比对）。
//!
//! # 舍入与溢出边界
//!
//! - 舍入：四舍五入、半值远离零（`div_round`）；分母（kT/kP）都是偶数，因此不存在"奇数分母半值"歧义；
//! - 温度中间量：`(c0·kT + 2·c1·T_raw)·500` 最大约 2.6e13，`i64` 足够（上限 9.2e18）；
//! - 压力中间量：通分后分母 `kT·kP³` 最大约 3.9e27，分子最大约 2e33，`i128` 足够（上限 1.7e38），
//!   因此**不会**溢出；`m34d.precision` 断言用极端系数验证这个上界；
//! - 范围：换算结果超出数据手册的工作范围（温度 −40..+85 °C、压力 30 000..120 000 Pa）时返回
//!   `None`，由驱动映射为"数据无效"，绝不把越界值当有效样本返回。

use super::calib::Coefficients;

/// 数据手册工作温度下限（毫摄氏度）。
pub const TEMPERATURE_MIN_MILLI_CELSIUS: i32 = -40_000;
/// 数据手册工作温度上限（毫摄氏度）。
pub const TEMPERATURE_MAX_MILLI_CELSIUS: i32 = 85_000;
/// 数据手册工作压力下限（Pa，300 hPa）。
pub const PRESSURE_MIN_PASCAL: i32 = 30_000;
/// 数据手册工作压力上限（Pa，1200 hPa）。
pub const PRESSURE_MAX_PASCAL: i32 = 120_000;

/// 温度结果：单位**毫摄氏度**（0.001 °C）。
///
/// 只有经过补偿（[`temperature_milli_celsius`]）的数值才能构造它——原始 24 位值不是温度，
/// 类型上就不允许把二者混用。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Temperature {
    milli_celsius: i32,
}

impl Temperature {
    /// 从毫摄氏度构造；超出数据手册工作范围返回 `None`。
    pub const fn from_milli_celsius(value: i32) -> Option<Self> {
        if value < TEMPERATURE_MIN_MILLI_CELSIUS || value > TEMPERATURE_MAX_MILLI_CELSIUS {
            None
        } else {
            Some(Self {
                milli_celsius: value,
            })
        }
    }

    /// 毫摄氏度（0.001 °C）。
    pub const fn milli_celsius(self) -> i32 {
        self.milli_celsius
    }
}

/// 压力结果：单位**帕斯卡**（Pa）。
///
/// 与 [`Temperature`] 同理：只有补偿后的数值才能构造。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pressure {
    pascal: i32,
}

impl Pressure {
    /// 从帕斯卡构造；超出数据手册工作范围返回 `None`。
    pub const fn from_pascal(value: i32) -> Option<Self> {
        if value < PRESSURE_MIN_PASCAL || value > PRESSURE_MAX_PASCAL {
            None
        } else {
            Some(Self { pascal: value })
        }
    }

    /// 帕斯卡（Pa）。
    pub const fn pascal(self) -> i32 {
        self.pascal
    }
}

/// 有符号除法，四舍五入、半值远离零（`den` 必须为正）。
///
/// `debug_assert` 在 release 下移除；`den == 0` 的下标在调用方已排除（kT/kP 来自白名单）。
fn div_round_i128(num: i128, den: i128) -> i128 {
    if num >= 0 {
        (num + den / 2) / den
    } else {
        (num - den / 2) / den
    }
}

/// 温度补偿：`T[m°C] = 500 · (c0 · kT + 2 · c1 · T_raw) / kT`。
///
/// 等价于数据手册的 `c0/2 + c1·T_raw/kT` 乘以 1000（毫摄氏度），并且**没有**把 `c0/2` 提前整除
/// （Infineon 库早期版本先把 `c0/2` 截断再算，会丢掉 0.5 °C 的分辨率；这里保留 c0 原值，最后一步
/// 才舍入）。
///
/// 返回 `None`：`kT == 0`，或结果超出数据手册工作范围（−40..+85 °C）。
pub fn temperature_milli_celsius(
    coeffs: &Coefficients,
    tmp_raw: i32,
    kt: u32,
) -> Option<Temperature> {
    if kt == 0 {
        return None;
    }
    let kt = kt as i64;
    let numerator = (coeffs.c0 as i64 * kt + 2 * coeffs.c1 as i64 * tmp_raw as i64) * 500;
    let milli = div_round_i128(numerator as i128, kt as i128) as i64;
    // i64 → i32 收窄前先判范围（数据手册范围远小于 i32）。
    if milli < TEMPERATURE_MIN_MILLI_CELSIUS as i64 || milli > TEMPERATURE_MAX_MILLI_CELSIUS as i64
    {
        return None;
    }
    Temperature::from_milli_celsius(milli as i32)
}

/// 压力补偿：数据手册 §4.9.1，通分后一次性精确计算。
///
/// 记 `D = kT · kP³`，则
///
/// ```text
/// P[Pa] = ( c00 · D
///         + P_raw · c10 · kT · kP²
///         + P_raw² · c20 · kT · kP
///         + P_raw³ · c30 · kT
///         + T_raw · c01 · kP³
///         + T_raw · P_raw · c11 · kP²
///         + T_raw · P_raw² · c21 · kP ) / D
/// ```
///
/// 七项对应数据手册压力公式的七项，逐项乘上公分母，最后只做一次四舍五入除法。
///
/// 返回 `None`：`kT == 0` 或 `kP == 0`，或结果超出数据手册工作范围（30 000..120 000 Pa）。
pub fn pressure_pascal(
    coeffs: &Coefficients,
    tmp_raw: i32,
    prs_raw: i32,
    kt: u32,
    kp: u32,
) -> Option<Pressure> {
    if kt == 0 || kp == 0 {
        return None;
    }
    let kt = kt as i128;
    let kp = kp as i128;
    let t = tmp_raw as i128;
    let p = prs_raw as i128;
    let kp2 = kp * kp;
    let kp3 = kp2 * kp;
    let den = kt * kp3;
    let num = (coeffs.c00 as i128) * den
        + p * (coeffs.c10 as i128) * kt * kp2
        + p * p * (coeffs.c20 as i128) * kt * kp
        + p * p * p * (coeffs.c30 as i128) * kt
        + t * (coeffs.c01 as i128) * kp3
        + t * p * (coeffs.c11 as i128) * kp2
        + t * p * p * (coeffs.c21 as i128) * kp;
    let pa = div_round_i128(num, den);
    if pa < PRESSURE_MIN_PASCAL as i128 || pa > PRESSURE_MAX_PASCAL as i128 {
        return None;
    }
    Pressure::from_pascal(pa as i32)
}
