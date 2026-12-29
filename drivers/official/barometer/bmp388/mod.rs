
// BMP388 气压计 I2C 驱动入口。
// 负责设备初始化、配置、数据读取和设备状态管理。
// 寄存器定义、校准补偿分别由子模块负责。

use crate::drivers::device::{DeviceHealth, DeviceState};
use crate::hal::{DelayNs, I2cOperation, I2cTarget};

pub mod calibration;
pub mod config;
pub mod error;
pub mod regs;

pub use calibration::CalibrationData;
pub use config::{
    Config,
    ConfigError,
    IirFilter,
    Mode,
    Oversampling,
    PollPolicy,
    Rate,
};
pub use error::{Activity, Error};

pub const DRIVER: &str = "bmp388";
pub const CHIP_ID: u8 = 0x50;

/// BMP388 芯片身份。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub chip_id: u8,
}

/// 未补偿的原始测量数据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawData {
    pub pressure: u32,
    pub temperature: u32,
}

/// 补偿后的测量数据。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SensorData {
    /// 温度，单位 ℃。
    pub temperature: f32,
    /// 气压，单位 Pa。
    pub pressure: f32,
}

/// Forced 模式内部测量状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ForcedState {
    Idle,
    Measuring,
}

/// BMP388 驱动实例。
pub struct Bmp388<I2C, D> {
    i2c: I2C,
    delay: D,
    config: Config,
    identity: Identity,
    calibration: Option<CalibrationData>,
    forced_state: ForcedState,
    health: DeviceHealth,
}

impl<I2C, D> Bmp388<I2C, D> {
    /// 创建驱动实例。
    ///
    /// 只初始化软件状态，不访问硬件。
    pub fn new(
        dev: I2C,
        delay: D,
        cfg: Config,
    ) -> Result<Self, ConfigError> {
        cfg.validate()?;

        Ok(Self {
            i2c: dev,
            delay,
            config: cfg,
            identity: Identity { chip_id: 0 },
            calibration: None,
            forced_state: ForcedState::Idle,
            health: DeviceHealth::new(),
        })
    }

    /// 当前配置。
    pub const fn config(&self) -> &Config {
        &self.config
    }

    /// 当前芯片身份。
    pub const fn identity(&self) -> Identity {
        self.identity
    }

    /// 是否已经完成初始化。
    pub fn is_initialized(&self) -> bool {
        self.calibration.is_some()
    }

    /// 当前设备健康状态。
    pub fn state(&self) -> DeviceState {
        self.health.state()
    }
}

impl<I2C, D> Bmp388<I2C, D>
where
    I2C: I2cTarget,
    D: DelayNs,
{
    // ---------------------------------------------------------
    // I2C 寄存器访问
    // ---------------------------------------------------------

    /// 写入一个寄存器。
    fn write_reg(
        &mut self,
        reg: u8,
        value: u8,
    ) -> Result<(), Error<I2C::Error>> {
        let addr = self.i2c.addr7();
        let bytes = [reg, value];

        let mut ops = [
            I2cOperation::Write(&bytes),
        ];

        self.i2c
            .transaction(addr, &mut ops)
            .map_err(Error::Bus)
    }

    /// 读取一个寄存器。
    fn read_reg(
        &mut self,
        reg: u8,
    ) -> Result<u8, Error<I2C::Error>> {
        let mut value = [0u8; 1];

        self.read_regs(reg, &mut value)?;

        Ok(value[0])
    }

    /// 从指定寄存器开始连续读取。
    fn read_regs(
        &mut self,
        reg: u8,
        buf: &mut [u8],
    ) -> Result<(), Error<I2C::Error>> {
        if buf.is_empty() {
            return Ok(());
        }

        let addr = self.i2c.addr7();
        let reg_bytes = [reg];

        let mut ops = [
            I2cOperation::Write(&reg_bytes),
            I2cOperation::Read(buf),
        ];

        self.i2c
            .transaction(addr, &mut ops)
            .map_err(Error::Bus)
    }

    // ---------------------------------------------------------
    // 健康状态统计
    // ---------------------------------------------------------

    /// 统一记录公开硬件操作的执行结果。
    fn track<T>(
        &mut self,
        result: Result<T, Error<I2C::Error>>,
    ) -> Result<T, Error<I2C::Error>> {
        match &result {
            Ok(_) => self.health.note_ok(),

            Err(Error::Config(_))
            | Err(Error::NotInitialized) => {}

            Err(_) => self.health.note_err(),
        }

        result
    }

    // ---------------------------------------------------------
    // 芯片身份识别
    // ---------------------------------------------------------

    /// 读取并验证芯片身份。
    pub fn identify(
        &mut self,
    ) -> Result<Identity, Error<I2C::Error>> {
        let result = self.identify_inner();
        self.track(result)
    }

    /// 身份识别内部实现。
    fn identify_inner(
        &mut self,
    ) -> Result<Identity, Error<I2C::Error>> {
        let chip_id = self.read_reg(regs::REG_CHIP_ID)?;

        if chip_id != CHIP_ID {
            return Err(Error::Identity {
                expected: CHIP_ID,
                found: chip_id,
            });
        }

        self.identity = Identity { chip_id };

        Ok(self.identity)
    }

    // ---------------------------------------------------------
    // 等待寄存器状态
    // ---------------------------------------------------------

    /// 等待寄存器满足指定条件。
    fn wait_mask(
        &mut self,
        reg: u8,
        mask: u8,
        expected: u8,
        activity: Activity,
    ) -> Result<(), Error<I2C::Error>> {
        for _ in 0..self.config.poll.max_attempts {
            let value = self.read_reg(reg)?;

            if value & mask == expected {
                return Ok(());
            }

            self.delay.delay_us(self.config.poll.interval_us);
        }

        Err(Error::Timeout(activity))
    }

    // ---------------------------------------------------------
    // 初始化
    // ---------------------------------------------------------

    /// 初始化 BMP388。
    pub fn init(&mut self) -> Result<(), Error<I2C::Error>> {
        let result = self.init_inner();
        self.track(result)
    }

    /// 初始化内部实现。
    fn init_inner(&mut self) -> Result<(), Error<I2C::Error>> {
        // 清除旧状态。
        self.identity = Identity { chip_id: 0 };
        self.calibration = None;
        self.forced_state = ForcedState::Idle;

        self.config.validate().map_err(Error::Config)?;

        // 1. 软件复位。
        self.write_reg(
            regs::REG_CMD,
            regs::CMD_SOFT_RESET,
        )?;

        // 2. 等待复位完成。
        self.delay.delay_us(10_000);

        // 3. 等待命令就绪。
        self.wait_mask(
            regs::REG_STATUS,
            regs::STATUS_CMD_RDY,
            regs::STATUS_CMD_RDY,
            Activity::Command,
        )?;

        // 4. 验证芯片身份。
        self.identify_inner()?;

        // 5. 读取校准数据。
        let mut calib_bytes = [0u8; regs::CALIB_DATA_LEN];

        self.read_regs(
            regs::REG_CALIB_DATA,
            &mut calib_bytes,
        )?;

        let calibration =
            CalibrationData::from_bytes(&calib_bytes);

        // 6. 配置温度和压力过采样。
        let osr =
            (self.config.temperature_osr.index() << 3)
            | self.config.pressure_osr.index();

        self.write_reg(regs::REG_OSR, osr)?;

        // 7. 配置输出数据率。
        self.write_reg(
            regs::REG_ODR,
            self.config.rate.index(),
        )?;

        // 8. 配置 IIR 滤波。
        let filter = self.config.filter.index() << 1;

        self.write_reg(regs::REG_CONFIG, filter)?;

        // 9. 配置测量通道和工作模式。
        // Forced 模式初始化时保持 Sleep，
        // 由 read_raw() 触发测量。
        let mode_bits = match self.config.mode {
            Mode::Sleep | Mode::Forced => 0x00,
            Mode::Normal => 0x30,
        };

        let power =
            regs::PWR_CTRL_TEMP_EN
            | regs::PWR_CTRL_PRESS_EN
            | mode_bits;

        self.write_reg(regs::REG_PWR_CTRL, power)?;

        // 10. 保存校准数据。
        self.calibration = Some(calibration);

        Ok(())
    }

    // ---------------------------------------------------------
    // 原始数据读取
    // ---------------------------------------------------------

    /// 读取原始温度和压力数据。
    pub fn read_raw(
        &mut self,
    ) -> Result<RawData, Error<I2C::Error>> {
        let result = self.read_raw_inner();
        self.track(result)
    }

    /// 原始数据读取内部实现。
    fn read_raw_inner(
        &mut self,
    ) -> Result<RawData, Error<I2C::Error>> {
        if self.calibration.is_none() {
            return Err(Error::NotInitialized);
        }

        match self.config.mode {
            Mode::Sleep => {
                return Err(Error::NotReady(Activity::Sensor));
            }

            Mode::Normal => {}

            Mode::Forced => {
                if self.forced_state == ForcedState::Idle {
                    let power =
                        regs::PWR_CTRL_TEMP_EN
                        | regs::PWR_CTRL_PRESS_EN
                        | 0x10;

                    self.write_reg(regs::REG_PWR_CTRL, power)?;

                    self.forced_state = ForcedState::Measuring;
                }
            }
        }

        // 等待温度和压力数据同时就绪。
        let ready_mask =
            regs::STATUS_DRDY_TEMP
            | regs::STATUS_DRDY_PRESS;

        let result = self.wait_mask(
            regs::REG_STATUS,
            ready_mask,
            ready_mask,
            Activity::Sensor,
        );

        if let Err(e) = result {
            if self.config.mode == Mode::Forced {
                self.forced_state = ForcedState::Idle;
            }

            return Err(e);
        }

        // 一次连续读取 6 字节。
        let mut bytes = [0u8; 6];

        self.read_regs(
            regs::REG_PRESS_XLSB,
            &mut bytes,
        )?;

        // 24 位小端数据。
        let pressure =
            (bytes[0] as u32)
            | ((bytes[1] as u32) << 8)
            | ((bytes[2] as u32) << 16);

        let temperature =
            (bytes[3] as u32)
            | ((bytes[4] as u32) << 8)
            | ((bytes[5] as u32) << 16);

        if self.config.mode == Mode::Forced {
            self.forced_state = ForcedState::Idle;
        }

        Ok(RawData {
            pressure,
            temperature,
        })
    }

    // ---------------------------------------------------------
    // 温度和压力补偿
    // ---------------------------------------------------------

    /// 读取并补偿温度、压力。
    pub fn sample(
        &mut self,
    ) -> Result<SensorData, Error<I2C::Error>> {
        let raw = self.read_raw()?;

        let calibration = self
            .calibration
            .as_ref()
            .ok_or(Error::CalibrationNotReady)?;

        let temperature =
            calibration.compensate_temper(raw.temperature);

        let pressure =
            calibration.compensate_pressure(
                raw.pressure,
                temperature,
            );

        Ok(SensorData {
            temperature,
            pressure,
        })
    }
}
