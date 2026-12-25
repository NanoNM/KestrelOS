
 //! BMP388 协议配置
 //!
 //! 包含工作模式、过采样、输出速率、IIR 滤波和有界轮询策略。

/// BMP388 工作模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 休眠，不执行测量。
    Sleep,
    /// 强制测量，完成后返回 Sleep。
    Forced,
    /// 连续测量。
    Normal,
}

/// 过采样配置。
///
/// 对应 OSR 寄存器编码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Oversampling {
    X1 = 0,
    X2 = 1,
    X4 = 2,
    X8 = 3,
    X16 = 4,
    X32 = 5,
}

impl Oversampling {
    /// OSR 寄存器编码。
    pub const fn index(self) -> u8 {
        self as u8
    }

    /// 过采样倍率。
    pub const fn multiplier(self) -> u8 {
        1 << self.index()
    }
}

/// 输出数据率。
///
/// 对应 ODR 寄存器低 5 位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Rate {
    Hz200 = 0,
    Hz100 = 1,
    Hz50 = 2,
    Hz25 = 3,
    Hz12_5 = 4,
    Hz6_25 = 5,
    Hz3_1 = 6,
    Hz1_5 = 7,
    Hz0_78 = 8,
    Hz0_39 = 9,
    Hz0_2 = 10,
    Hz0_1 = 11,
    Hz0_05 = 12,
    Hz0_02 = 13,
    Hz0_01 = 14,
    Hz0_006 = 15,
    Hz0_003 = 16,
    Hz0_0015 = 17,
}

impl Rate {
    pub const fn index(self) -> u8 {
        self as u8
    }
}

/// IIR 滤波配置。
///
/// 对应 CONFIG 寄存器 bits[3:1]。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum IirFilter {
    Off = 0,
    Coeff1 = 1,
    Coeff3 = 2,
    Coeff7 = 3,
    Coeff15 = 4,
    Coeff31 = 5,
    Coeff63 = 6,
    Coeff127 = 7,
}

impl IirFilter {
    pub const fn index(self) -> u8 {
        self as u8
    }
}

/// 有界轮询策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollPolicy {
    /// 最大轮询次数。
    pub max_attempts: u32,
    /// 每次轮询间隔，单位 us。
    pub interval_us: u32,
}

impl Default for PollPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 100,
            interval_us: 100,
        }
    }
}

/// BMP388 协议配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub pressure_osr: Oversampling,
    pub temperature_osr: Oversampling,
    pub rate: Rate,
    pub filter: IirFilter,
    pub mode: Mode,
    pub poll: PollPolicy,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            pressure_osr: Oversampling::X4,
            temperature_osr: Oversampling::X2,
            rate: Rate::Hz50,
            filter: IirFilter::Coeff3,
            mode: Mode::Normal,
            poll: PollPolicy::default(),
        }
    }
}

/// 配置校验错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    /// 轮询次数不能为零。
    ZeroPollAttempts,

    /// 轮询间隔不能为零。
    ZeroPollInterval,

    /// 过采样配置与输出数据率不匹配。
    InvalidOsrOdr,
}

impl Rate {
    /// ODR 对应的采样周期，单位 µs。
    pub const fn period_us(self) -> u32 {
        match self {
            Self::Hz200 => 5_000,
            Self::Hz100 => 10_000,
            Self::Hz50 => 20_000,
            Self::Hz25 => 40_000,
            Self::Hz12_5 => 80_000,
            Self::Hz6_25 => 160_000,
            Self::Hz3_1 => 320_000,
            Self::Hz1_5 => 640_000,
            Self::Hz0_78 => 1_280_000,
            Self::Hz0_39 => 2_560_000,
            Self::Hz0_2 => 5_120_000,
            Self::Hz0_1 => 10_240_000,
            Self::Hz0_05 => 20_480_000,
            Self::Hz0_02 => 40_960_000,
            Self::Hz0_01 => 81_920_000,
            Self::Hz0_006 => 163_840_000,
            Self::Hz0_003 => 327_680_000,
            Self::Hz0_0015 => 655_360_000,
        }
    }
}

impl Config {
    /// 校验配置，不访问硬件。
    pub fn validate(&self) -> Result<(), ConfigError> {
    // 原有参数检查

        let measurement_us =
            234
            + (392 + (1u32 << self.pressure_osr.index()) * 2000)
            + (313 + (1u32 << self.temperature_osr.index()) * 2000);

        let period_us = self.rate.period_us();

        if measurement_us >= period_us {
            return Err(ConfigError::InvalidOsrOdr);
        }

        Ok(())
    }
}
