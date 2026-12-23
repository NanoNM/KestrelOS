//! DPS310 错误类型（**Driver 层**，只依赖 `core`）。
//!
//! # 为什么要区分这些种类（任务书 §4.6）
//!
//! 应用对它们的处置不同：总线错误要重试/恢复总线；身份错误说明接错型号（不该重试）；
//! 校准错误说明器件未校准或读到无效块（停机/换板）；配置错误是应用写错了参数（改代码）；
//! 未就绪/超时是多等一会儿或降速；无效数据说明本次换算结果越界（丢弃本次样本）。
//! 因此**不用一个笼统的 `Error` 字符串**，也不为抽象而抽象：只有一个泛型枚举
//! [`Error`] + 三个小枚举（活动阶段、校准错误、配置错误）。
//!
//! # 泛型 `E` 是什么
//!
//! 驱动不定义总线错误类型：`E` 就是 HAL 设备句柄的 `Error`（实机是 `hal::HalError`，mock 也是
//! `HalError`）。总线错误**原样透传**在 [`Error::Bus`] 里，不做二次映射、不吞掉。

use core::fmt;

use super::config::ConfigError;

/// 发生"未就绪/超时/数据无效"时正在做的事（定位用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    /// 传感器自检/初始化就绪（`SENSOR_RDY` / `COEF_RDY`）。
    Sensor,
    /// 校准系数读取。
    Calibration,
    /// 温度结果。
    Temperature,
    /// 压力结果（含依赖温度补偿的那一步）。
    Pressure,
}

/// 校准相关的失败原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationError {
    /// 校准就绪位（`COEF_RDY` / `SENSOR_RDY`）在轮询预算内没有置位：等不到真实校准数据。
    NotReady,
    /// 读到的 18 字节校准块全 `0x00` 或全 `0xFF`（总线悬空/器件未校准的典型值）。
    DegenerateRead,
}

/// DPS310 驱动的统一错误类型。
///
/// `E` 是底层总线句柄的错误类型（实机/mock 都是 `hal::HalError`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error<E> {
    /// **I2C 总线错误**：`embedded_hal::i2c::I2c::transaction` 返回的错误原样透传
    /// （无应答 `NoAck`、总线错误 `Bus`、外设等待超时 `Timeout` 等）。
    Bus(E),
    /// **设备身份错误**：读到的产品 ID 字段与 DPS310 不一致（`expected`/`found` 都是
    /// `0x0D & 0x0F` 的字段值，不是整字节）。绝不静默继续初始化。
    Identity {
        /// 期望的产品 ID 字段（[`super::regs::PRODUCT_ID_DPS310`]）。
        expected: u8,
        /// 实际读到的产品 ID 字段。
        found: u8,
    },
    /// **配置未生效**：写入 `MEAS_CFG` 后回读的控制位与目标模式不一致（重试一次仍不一致）。
    ///
    /// 实机出现过这种"写成功但没生效"（读回控制位仍为 0）——不校验就会变成后续
    /// "等不到就绪位"的难查故障。处置：调用 [`super::Dps310::reset`] 做设备级复位后重试。
    ModeRejected {
        /// 目标控制位（0x08 bit2:0）。
        wanted: u8,
        /// 回读到的控制位。
        got: u8,
    },
    /// **尚未初始化**：`init()`/`recover()` 还没有成功过就要求读数据（不访问总线）。
    NotInitialized,
    /// **校准参数错误**（见 [`CalibrationError`]）。
    Calibration(CalibrationError),
    /// **非法配置**（见 [`ConfigError`]）。
    Config(ConfigError),
    /// **测量未完成**：非阻塞读取（[`super::Dps310::poll_raw`]）时器件就绪位尚未置位。
    NotReady(Activity),
    /// **等待超时**：有界轮询（[`super::Dps310::read_raw`]）用尽了 `Config.poll` 的预算。
    Timeout(Activity),
    /// **数据无效**：原始值换算出的温度/压力超出数据手册的工作范围，或本次补偿不可信
    /// （例如压力模式还没有可用的温度原始值）。
    InvalidData(Activity),
}

impl<E: fmt::Display> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Bus(e) => write!(f, "i2c bus error: {e}"),
            Error::Identity { expected, found } => {
                write!(f, "unexpected product id: found {found:#04x}, expected {expected:#04x}")
            }
            Error::NotInitialized => f.write_str("device not initialized"),
            Error::ModeRejected { wanted, got } => {
                write!(f, "measurement mode rejected: wanted {wanted:#04x}, read back {got:#04x}")
            }
            Error::Calibration(CalibrationError::NotReady) => f.write_str("calibration not ready"),
            Error::Calibration(CalibrationError::DegenerateRead) => {
                f.write_str("calibration block looks empty (all 0x00 or all 0xFF)")
            }
            Error::Config(e) => write!(f, "invalid configuration: {e}"),
            Error::NotReady(what) => write!(f, "not ready while reading {what}"),
            Error::Timeout(what) => write!(f, "timed out while reading {what}"),
            Error::InvalidData(what) => write!(f, "invalid data for {what}"),
        }
    }
}

impl fmt::Display for Activity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Activity::Sensor => "sensor readiness",
            Activity::Calibration => "calibration",
            Activity::Temperature => "temperature",
            Activity::Pressure => "pressure",
        };
        f.write_str(s)
    }
}
