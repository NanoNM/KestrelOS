//! DPS310 协议配置（**Driver 层**：换器件型号才改的东西）。
//!
//! # 归属（`docs/architecture/m3-4-driver-design.md` §6.1）
//!
//! 本文件只放"换一个器件型号才会改"的参数：测量模式、过采样、采样率、轮询策略。
//! **不放**：I2C 实例/引脚/7 位地址（Board 的连接事实）、总线时钟（HAL/Platform 配置）、
//! 采样周期/阈值/重试策略（Application）。
//!
//! # 档位与数据手册的对应
//!
//! 过采样与采样率都是 0..=7 的索引，含义完全相同：`1/2/4/8/16/32/64/128`
//! （过采样 = 每次结果的采样次数；采样率 = 每秒测量次数）。索引值本身来自数据手册 Table 9/Table 16，
//! 编码见 [`super::regs::cfg_byte`]。
//!
//! # 为什么"非法配置"是一个显式错误
//!
//! 数据手册对"采样率 × 过采样"有硬限制：一个测量周期必须装进每秒的预算里（留 10 ms 余量 →
//! 990 ms）。超过限制的组合在器件上会持续丢样本，表现为"永远等不到就绪位"。本驱动按官方库
//! 的忙时公式（[`super::regs::busy_time_us`]）算出周期长度，在**构造句柄时**就拒绝这类组合，
//! 而不是等到运行时超时。轮询预算小于一个完整测量周期同样必然超时，也一并拒绝。

use core::fmt;

use super::regs::{self, MAX_BUSY_TIME_US};

/// 过采样档位（数据手册 Table 9；编码 = 索引 0..=7）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oversampling {
    /// 1×（最高速、最低噪声抑制）。
    X1,
    /// 2×。
    X2,
    /// 4×。
    X4,
    /// 8×。
    X8,
    /// 16×（此档起器件对结果做位移位，`CFG_REG` 的 shift enable 必须置位）。
    X16,
    /// 32×。
    X32,
    /// 64×。
    X64,
    /// 128×（最慢、最低噪声）。
    X128,
}

impl Oversampling {
    /// 寄存器编码值（0..=7）。
    pub const fn index(self) -> u8 {
        match self {
            Oversampling::X1 => 0,
            Oversampling::X2 => 1,
            Oversampling::X4 => 2,
            Oversampling::X8 => 3,
            Oversampling::X16 => 4,
            Oversampling::X32 => 5,
            Oversampling::X64 => 6,
            Oversampling::X128 => 7,
        }
    }

    /// 补偿用比例因子（数据手册 Table 9）。
    pub const fn scale_factor(self) -> u32 {
        match regs::scale_factor(self.index()) {
            Some(v) => v,
            // 索引由本枚举给出，恒在 0..=7，这里只是把 `Option` 收敛掉（不 panic）。
            None => regs::SCALE_FACTORS[0],
        }
    }

    /// 过采样倍数（1/2/4/8/16/32/64/128，诊断与日志用）。
    pub const fn factor(self) -> u32 {
        1u32 << self.index()
    }
}

impl Default for Oversampling {
    /// 数据手册推荐的通用默认：8×（速度与噪声抑制的折中）。
    fn default() -> Self {
        Oversampling::X8
    }
}

/// 采样率档位（数据手册 Table 16；编码 = 索引 0..=7，对应 1..128 Hz）。
///
/// **只在连续（背景）模式下生效**：命令（单次）模式由驱动固定按 1 Hz 配置（与官方库一致），
/// 避免与命令序列冲突。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    /// 1 Hz。
    Hz1,
    /// 2 Hz。
    Hz2,
    /// 4 Hz。
    Hz4,
    /// 8 Hz。
    Hz8,
    /// 16 Hz。
    Hz16,
    /// 32 Hz。
    Hz32,
    /// 64 Hz。
    Hz64,
    /// 128 Hz。
    Hz128,
}

impl Rate {
    /// 寄存器编码值（0..=7）。
    pub const fn index(self) -> u8 {
        match self {
            Rate::Hz1 => 0,
            Rate::Hz2 => 1,
            Rate::Hz4 => 2,
            Rate::Hz8 => 3,
            Rate::Hz16 => 4,
            Rate::Hz32 => 5,
            Rate::Hz64 => 6,
            Rate::Hz128 => 7,
        }
    }

    /// 每秒测量次数。
    pub const fn hz(self) -> u32 {
        1u32 << self.index()
    }
}

impl Default for Rate {
    fn default() -> Self {
        Rate::Hz4
    }
}

/// 测量模式（DPS310 支持的三种运行方式）。
///
/// 数据手册里没有"一次命令同时测温度 + 压力"的模式（`0x03` 是同族 DPS422 专有），因此 DPS310 若要
/// 一次拿到两个结果，只能：① 背景模式连续测（[`Mode::Continuous`]）；或 ② 依次发两条命令
/// （[`Mode::Single`]：先温度、后压力）。两种都由本驱动实现，**不伪造**一条 DPS310 上不存在的命令。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 空闲/待机：不测量；`read_raw` 返回未就绪。
    Idle,
    /// 单次（命令模式）：每次 `read_raw` 依次触发一次温度测量与一次压力测量。
    Single,
    /// 背景连续模式：器件按 `Rate` 连续测量温度 + 压力，`read_raw` 只等最新结果。
    Continuous,
}

impl Mode {
    /// 该模式是否需要温度结果（压力补偿依赖温度原始值）。
    pub const fn needs_temperature(self) -> bool {
        !matches!(self, Mode::Idle)
    }

    /// 该模式是否需要压力结果。
    pub const fn needs_pressure(self) -> bool {
        !matches!(self, Mode::Idle)
    }

    /// 是否背景（连续）模式。
    pub const fn is_continuous(self) -> bool {
        matches!(self, Mode::Continuous)
    }
}

impl Default for Mode {
    fn default() -> Self {
        Mode::Continuous
    }
}

/// 一个通道（温度或压力）的测量配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelConfig {
    /// 采样率（仅连续模式生效）。
    pub rate: Rate,
    /// 过采样档位（决定测量时间与比例因子）。
    pub oversampling: Oversampling,
}

impl ChannelConfig {
    /// 新建（`const`，便于 `static`/常量配置）。
    pub const fn new(rate: Rate, oversampling: Oversampling) -> Self {
        Self { rate, oversampling }
    }

    /// 该通道一次测量的忙时（微秒）。`continuous = false` 时按单次模式固定 1 Hz 计算。
    pub const fn busy_time_us(&self, continuous: bool) -> u32 {
        let rate_index = if continuous { self.rate.index() } else { 0 };
        regs::busy_time_us(rate_index, self.oversampling.index())
    }
}

impl Default for ChannelConfig {
    fn default() -> Self {
        Self {
            rate: Rate::Hz4,
            oversampling: Oversampling::X8,
        }
    }
}

/// 轮询策略：等一个测量周期的做法（有界，绝不无限等待）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollPolicy {
    /// 两次轮询之间的延时（微秒）。数据手册/官方库口径：≤ 30 ms（Linux 把轮询 sleep 上限压在 30 ms）。
    pub interval_us: u32,
    /// 最多轮询次数（含第一次读就绪位）。
    pub max_attempts: u16,
}

impl PollPolicy {
    /// 新建。
    pub const fn new(interval_us: u32, max_attempts: u16) -> Self {
        Self {
            interval_us,
            max_attempts,
        }
    }

    /// 轮询预算总时长（微秒）。
    pub const fn budget_us(&self) -> u32 {
        self.interval_us * self.max_attempts as u32
    }
}

impl Default for PollPolicy {
    /// 5 ms × 64 = 320 ms：覆盖默认配置（4 Hz / 8×，两通道共约 119 ms）并留有 2 倍余量。
    fn default() -> Self {
        Self {
            interval_us: 5_000,
            max_attempts: 64,
        }
    }
}

/// DPS310 协议配置（驱动侧唯一配置入口）。
///
/// 字段公开是为了让应用能写字面量配置；**合法性由 [`Config::validate`] 统一检查**，`Dps310::new`
/// 会先校验再构造句柄，所以非法配置无法变成可用的驱动实例。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// 测量模式。
    pub mode: Mode,
    /// 温度通道配置。
    pub temperature: ChannelConfig,
    /// 压力通道配置。
    pub pressure: ChannelConfig,
    /// 轮询策略。
    pub poll: PollPolicy,
}

impl Config {
    /// 该配置下"一次 `read_raw` 至少要等多久"（微秒）。
    ///
    /// - 连续模式：本轮温度 + 压力测量周期之和（器件并发测量，官方库按两者之和算忙时）；
    /// - 单次模式：两次命令测量（温度 + 压力）的忙时之和；
    /// - 空闲模式：0（不测量）。
    pub const fn required_wait_us(&self) -> u32 {
        if matches!(self.mode, Mode::Idle) {
            return 0;
        }
        let continuous = self.mode.is_continuous();
        let mut total = 0u32;
        if self.mode.needs_temperature() {
            total += self.temperature.busy_time_us(continuous);
        }
        if self.mode.needs_pressure() {
            total += self.pressure.busy_time_us(continuous);
        }
        total
    }

    /// 检查配置合法性；返回第一个不满足的约束（不会给出"看起来还行"的宽松结论）。
    ///
    /// 约束（全部来自数据手册/官方库）：
    /// 1. 连续模式的忙时合计不得超过 990 ms；
    /// 2. 轮询间隔 ∈ 1..=30_000 µs（官方库/内核驱动都把轮询 sleep 压在 30 ms 以内）；
    /// 3. 轮询次数 ∈ 1..=64；
    /// 4. 轮询预算必须 ≥ 一个完整测量周期（否则每次读取都必然超时，属于永远不可能成功的配置）。
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.mode.is_continuous() {
            let busy = self.required_wait_us();
            if busy > MAX_BUSY_TIME_US {
                return Err(ConfigError::ContinuousTooSlow {
                    busy_us: busy,
                    limit_us: MAX_BUSY_TIME_US,
                });
            }
        }
        if self.poll.interval_us == 0 || self.poll.interval_us > 30_000 {
            return Err(ConfigError::PollIntervalOutOfRange {
                interval_us: self.poll.interval_us,
            });
        }
        if self.poll.max_attempts == 0 || self.poll.max_attempts > 64 {
            return Err(ConfigError::PollAttemptsOutOfRange {
                attempts: self.poll.max_attempts,
            });
        }
        let required = self.required_wait_us();
        if self.poll.budget_us() < required {
            return Err(ConfigError::PollBudgetBelowBusyTime {
                budget_us: self.poll.budget_us(),
                busy_us: required,
            });
        }
        Ok(())
    }
}

impl Default for Config {
    /// 上电默认值：连续模式 + 温度/压力各 4 Hz、8× 过采样 + 5 ms × 64 次轮询。
    ///
    /// 依据：8× 过采样是数据手册推荐的通用折中（对应约 59 ms 单次测量时间），4 Hz 留出 250 ms
    /// 周期；轮询预算 320 ms 覆盖两个通道的忙时之和（约 119 ms）。
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            temperature: ChannelConfig::default(),
            pressure: ChannelConfig::default(),
            poll: PollPolicy::default(),
        }
    }
}

/// 配置错误（由 [`Config::validate`] 返回，`Dps310::new` 在此之前拒绝构造句柄）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    /// 连续模式下温度 + 压力的忙时合计超过数据手册允许的 990 ms。
    ContinuousTooSlow {
        /// 本配置算出的忙时（微秒）。
        busy_us: u32,
        /// 上限（微秒）。
        limit_us: u32,
    },
    /// 轮询间隔不在 1..=30_000 µs 内。
    PollIntervalOutOfRange {
        /// 配置的间隔（微秒）。
        interval_us: u32,
    },
    /// 轮询次数不在 1..=64 内。
    PollAttemptsOutOfRange {
        /// 配置的次数。
        attempts: u16,
    },
    /// 轮询预算小于一个完整测量周期（每次读取都必然超时）。
    PollBudgetBelowBusyTime {
        /// 轮询预算（微秒）。
        budget_us: u32,
        /// 一个完整测量周期（微秒）。
        busy_us: u32,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::ContinuousTooSlow { busy_us, limit_us } => {
                write!(f, "measurement cycle {busy_us} us exceeds limit {limit_us} us")
            }
            ConfigError::PollIntervalOutOfRange { interval_us } => {
                write!(f, "poll interval {interval_us} us out of range 1..=30000")
            }
            ConfigError::PollAttemptsOutOfRange { attempts } => {
                write!(f, "poll attempts {attempts} out of range 1..=64")
            }
            ConfigError::PollBudgetBelowBusyTime { budget_us, busy_us } => {
                write!(
                    f,
                    "poll budget {budget_us} us shorter than measurement cycle {busy_us} us"
                )
            }
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Mode::Idle => "idle",
            Mode::Single => "single",
            Mode::Continuous => "continuous",
        };
        f.write_str(s)
    }
}
