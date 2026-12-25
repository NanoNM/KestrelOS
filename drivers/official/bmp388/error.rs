
 //! BMP388 驱动错误类型。

/// 当前执行操作的阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    /// 芯片整体状态。
    Sensor,

    /// 温度测量。
    Temperature,

    /// 压力测量。
    Pressure,

    /// 校准数据读取或校验。
    Calibration,

    /// 芯片命令执行。
    Command,
}

/// BMP388 驱动错误。
///
/// E 为底层 HAL I2C 错误类型。
#[derive(Debug)]
pub enum Error<E> {
    /// I2C 总线错误。
    Bus(E),

    /// 配置错误。
    Config(super::config::ConfigError),

    /// 尚未成功初始化。
    NotInitialized,

    /// 芯片身份不匹配。
    Identity {
        expected: u8,
        found: u8,
    },

    /// 当前数据尚未就绪。
    NotReady(Activity),

    /// 有界等待超时。
    Timeout(Activity),

    /// 测量数据无效。
    InvalidData(Activity),

    /// 校准数据未就绪或无效。
    CalibrationNotReady,

    /// 芯片命令未就绪。
    CommandNotReady,
}

impl core::fmt::Display for Activity {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Activity::Sensor => write!(f, "sensor"),
            Activity::Temperature => write!(f, "temperature"),
            Activity::Pressure => write!(f, "pressure"),
            Activity::Calibration => write!(f, "calibration"),
            Activity::Command => write!(f, "command"),
        }
    }
}

impl<E> core::fmt::Display for Error<E>
where
    E: core::fmt::Display,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::Bus(e) => write!(f, "BMP388 I2C bus error: {}", e),

            Error::Config(e) => write!(f, "BMP388 configuration error: {:?}", e),

            Error::NotInitialized => {
                write!(f, "BMP388 not initialized")
            }

            Error::Identity { expected, found } => {
                write!(
                    f,
                    "BMP388 identity mismatch: expected 0x{:02X}, found 0x{:02X}",
                    expected,
                    found
                )
            }

            Error::NotReady(activity) => {
                write!(f, "BMP388 {} data not ready", activity)
            }

            Error::Timeout(activity) => {
                write!(f, "BMP388 {} operation timeout", activity)
            }

            Error::InvalidData(activity) => {
                write!(f, "BMP388 invalid {} data", activity)
            }

            Error::CalibrationNotReady => {
                write!(f, "BMP388 calibration data not ready")
            }

            Error::CommandNotReady => {
                write!(f, "BMP388 command not ready")
            }
        }
    }
}