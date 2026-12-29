//! # DPS310 气压计驱动（M3-4-D：KestrelOS 第一个真实传感器驱动）
//!
//! 器件：Infineon DPS310XTSA1（气压 + 温度）；总线：I2C（7 位地址由句柄绑定，本模块不知道具体地址）；
//! 开发板：F405（`boards/kestrel_f405`）。寄存器事实见 [`regs`]、校准解码见 [`calib`]、
//! 补偿数学见 [`calc`]、协议配置见 [`config`]、错误类型见 [`error`]。
//!
//! # 分层（`docs/architecture/m3-4-driver-design.md` §3/§4）
//!
//! ```text
//! Application  —— 取 Board 的 I2C 资源 → SharedI2c::device(addr7) → Dps310::new → 显式 identify()/init()
//!   ↓ 泛型参数 D: I2cTarget（已绑定 7 位地址的 HAL 句柄）+ DL: DelayNs（有界等待用的延时）
//! Driver（本模块）—— 寄存器序列、身份校验、校准系数、补偿、错误分类；**只依赖 hal trait 与
//!                    drivers::device::{DeviceState, DeviceHealth}**，不碰平台/引脚/总线时钟/内核
//!   ↓
//! HAL —— SharedI2c / I2cDevice（持锁 + 地址绑定 + 错误透传），实机为 STM32 I2C，测试为 MockI2c
//! ```
//!
//! **本模块不知道**：这块板把 DPS310 接在 I2C1 的哪个地址、SCL/SDA 是哪两个引脚、总线跑多少赫兹
//! （Board/HAL 的职责）；也**不提供** `Board::claim()`/`kernel`/任务调度（Application 的职责）。
//!
//! # 设备句柄契约（M3-4-B §4.3）
//!
//! | 契约项 | 本驱动的实现 |
//! | --- | --- |
//! | 身份常量 | [`DRIVER`] = `"dps310"` |
//! | 协议配置 | [`Config`] + `Default` |
//! | 设备句柄 | [`Dps310<D, DL>`]（`!Copy`、字段私有、内嵌 [`DeviceHealth`]） |
//! | 构造 | [`Dps310::new`]（校验配置；不访问总线、不 panic） |
//! | 识别 | [`Dps310::identify`]（读 0x0D，字段比较；不符即 [`Error::Identity`]） |
//! | 初始化 | [`Dps310::init`]（写协议配置 → 等就绪 → 读校准；成功 `mark_ready`） |
//! | 数据访问 | [`Dps310::read_raw`]（阻塞有界）/ [`Dps310::poll_raw`]（非阻塞） |
//! | 解析 | [`Dps310::sample`]、[`Dps310::poll_sample`]（补偿后带单位） |
//! | 健康/恢复 | [`Dps310::state`]、[`Dps310::health`]、[`Dps310::recover`]（= 重新 `init`，幂等） |
//!
//! **与 §4.3 的一处有意偏差（如实记录）**：`new` 返回 `Result<Self, ConfigError>` 而不是裸 `Self`。
//! 原因是配置合法性必须能在触碰总线前失败（任务书 §4.4/§4.6 要求"非法配置"是显式错误），
//! 而一个"配置非法但已构造"的句柄没有可用语义。
//!
//! # 典型用法（Application 侧）
//!
//! ```ignore
//! let res = board.split();
//! let bus = res.i2c1.into_i2c_default()?;            // HAL：占用 I2C1（引脚/时钟由 Board+Platform 决定）
//! let shared = hal::SharedI2c::new(bus);
//! let mut baro = Dps310::new(
//!     shared.device(0x76),                          // 连接事实（地址）由 Board 的器件表给出
//!     DwtDelay,                                     // DelayNs：实机用 DWT，QEMU/mock 用 MockDelay
//!     Config::default(),
//! )?;
//! baro.identify()?;                                  // 身份不符 → Err(Error::Identity)
//! baro.init()?;                                      // 显式初始化（Q9：Board/Runtime 不自动初始化）
//! let sample = baro.sample()?;                       // 温度 m°C、压力 Pa
//! ```
//!
//! # 文档未验证项（如实标注）
//!
//! - 宏单元层面：本驱动没有中断/DRDY 引脚支持（DRDY 未接线，`DeviceSpec.irq = None`），也没有 FIFO、
//!   SPI 模式、其它 DPS3xx 器件支持；
//! - 温度修正序列写的是**数据手册未公开寄存器**（照抄 Infineon 官方库），只在显式调用时执行；
//! - 实机证据（`docs/evidence/f405-selftest-d-round*.log`、`f405-app-*.log`）与 mock 证据
//!   （`m34d.*` 断言）在文档里分开标注，**不混用**。

use crate::drivers::device::{DeviceHealth, DeviceState};
use crate::hal::{DelayNs, I2cOperation, I2cTarget};

pub mod calib;
pub mod calc;
pub mod config;
pub mod error;
pub mod regs;

pub use calib::Coefficients;
pub use calc::{Pressure, Temperature};
pub use config::{ChannelConfig, Config, ConfigError, Mode, Oversampling, PollPolicy, Rate};
pub use error::{Activity, CalibrationError, Error};

/// 驱动模块名（诊断/日志用字符串，**不是类型**；Board 的器件表用同一个字符串）。
pub const DRIVER: &str = "dps310";

/// 设备身份（0x0D）：产品 ID 字段 + 修订 ID 字段 + 原始字节。
///
/// 字段拆分按数据手册与 Infineon 官方库掩码表：产品 ID = bit3:0、修订 ID = bit7:4。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    /// 产品 ID 字段（`0x0D & 0x0F`）；DPS310 应为 [`regs::PRODUCT_ID_DPS310`]（0x00）。
    pub product_id: u8,
    /// 修订 ID 字段（`0x0D >> 4`）——随批次变化，不参与身份判定。
    pub revision_id: u8,
    /// 0x0D 的原始字节（日志/对照用）。
    pub raw: u8,
}

/// 一次测量的**原始** 24 位结果（未补偿，**不是**温度/压力）。
///
/// 只有 [`Dps310::sample`]/[`Dps310::poll_sample`] 才做补偿并返回带单位的
/// [`Temperature`]/[`Pressure`]；原始值不会伪装成物理量。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawSample {
    /// 温度原始值（0x03..0x05，24 位有符号补码）。
    pub temperature_raw: i32,
    /// 压力原始值（0x00..0x02，24 位有符号补码）。
    pub pressure_raw: i32,
}

/// 一次经过补偿的测量结果（单位明确）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    /// 温度（毫摄氏度）。
    pub temperature: Temperature,
    /// 压力（帕斯卡）。
    pub pressure: Pressure,
}

/// 温度修正序列的执行结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemperatureCorrection {
    /// 芯片状态寄存器表明修正已存在（未写任何寄存器）。
    AlreadyApplied,
    /// 已写入官方修正序列（后续测量才反映修正后的温度）。
    Applied,
}

/// DPS310 设备句柄（`!Copy`；由 Application 创建并独占持有）。
///
/// `D` 是 HAL 的 I2C 设备句柄（实机 `hal::i2c::I2cDevice`，测试 `hal::mock::MockI2c`），
/// `DL` 是延时实现（实机用平台 HAL 提供的 DWT 延时类型，测试用 `hal::mock::MockDelay`）。
pub struct Dps310<D, DL> {
    dev: D,
    delay: DL,
    cfg: Config,
    identity: Option<Identity>,
    coeffs: Option<Coefficients>,
    /// `init()` 是否成功过（失败即清掉，读取数据会得到 `NotInitialized`）。
    initialized: bool,
    /// 单次模式非阻塞路径的内部状态：已拿到的温度原始值（None = 还没拿到）。
    single_temperature_raw: Option<i32>,
    /// 单次模式：温度测量命令是否已发出（等待 `TMP_RDY`）。
    single_temperature_started: bool,
    /// 单次模式：压力测量命令是否已发出（等待 `PRS_RDY`）。
    single_pressure_started: bool,
    health: DeviceHealth,
}

impl<D, DL> Dps310<D, DL> {
    /// 构造句柄：**先校验配置**，不访问总线、不 panic、不分配。
    ///
    /// 配置非法返回 `Err(ConfigError)`（见 [`Config::validate`]）；这是任务书 §4.4/§4.6 要求的
    /// "非法配置"显式错误，也是本驱动与 M3-4-B §4.3 `new -> Self` 的唯一有意偏差。
    pub fn new(dev: D, delay: DL, cfg: Config) -> Result<Self, ConfigError> {
        cfg.validate()?;
        Ok(Self {
            dev,
            delay,
            cfg,
            identity: None,
            coeffs: None,
            initialized: false,
            single_temperature_raw: None,
            single_temperature_started: false,
            single_pressure_started: false,
            health: DeviceHealth::new(),
        })
    }

    /// 当前协议配置（只读）。
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// 最近一次成功 `identify()` 读到的身份（未识别过为 `None`）。
    pub fn identity(&self) -> Option<Identity> {
        self.identity
    }

    /// 最近一次成功 `init()` 读到并解码的校准系数（未初始化为 `None`）。
    pub fn coefficients(&self) -> Option<&Coefficients> {
        self.coeffs.as_ref()
    }

    /// 设备生命周期状态（`drivers::device::DeviceState`）。
    pub fn state(&self) -> DeviceState {
        self.health.state()
    }

    /// 设备健康度快照（成功/失败计数 + 状态）。
    pub fn health(&self) -> DeviceHealth {
        self.health
    }

    /// `init()` 是否成功过。
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }
}

// ---- 硬件访问的统一记账：成功 note_ok、失败 note_err（不吞错误；用法错误不记账） ----
impl<D, DL> Dps310<D, DL>
where
    D: I2cTarget,
    DL: DelayNs,
{
    fn track<T>(&mut self, result: Result<T, Error<D::Error>>) -> Result<T, Error<D::Error>> {
        match &result {
            Ok(_) => self.health.note_ok(),
            // 用法错误（配置/未初始化）不是硬件故障：不污染健康度。
            Err(Error::Config(_)) | Err(Error::NotInitialized) => {}
            Err(_) => self.health.note_err(),
        }
        result
    }
}

impl<D, DL> Dps310<D, DL>
where
    D: I2cTarget,
    DL: DelayNs,
{
    // ------------------------------------------------------------------
    // 寄存器访问（每个动作一个固定切片：写 = 1 个 Write 操作；读 = Write 指针 + Read）
    // ------------------------------------------------------------------

    /// 写一个寄存器：`[reg, value]` 一次写事务。
    fn write_reg(&mut self, reg: u8, value: u8) -> Result<(), Error<D::Error>> {
        let addr = self.dev.addr7();
        let bytes = [reg, value];
        let mut ops = [I2cOperation::Write(&bytes)];
        self.dev.transaction(addr, &mut ops).map_err(Error::Bus)
    }

    /// 连续读若干寄存器：`Write([reg]) + Read(buf)` —— 相邻 `Write → Read` 在 HAL 上合并为
    /// **一次** repeated START 事务（`hal::i2c::should_merge_write_read`），指针由器件自增。
    fn read_regs(&mut self, reg: u8, buf: &mut [u8]) -> Result<(), Error<D::Error>> {
        let addr = self.dev.addr7();
        let reg_bytes = [reg];
        let mut ops = [I2cOperation::Write(&reg_bytes), I2cOperation::Read(buf)];
        self.dev.transaction(addr, &mut ops).map_err(Error::Bus)
    }

    /// 读一个寄存器。
    fn read_reg(&mut self, reg: u8) -> Result<u8, Error<D::Error>> {
        let mut buf = [0u8; 1];
        self.read_regs(reg, &mut buf)?;
        Ok(buf[0])
    }

    /// 在轮询预算内等 `mask` 里的所有就绪位都置位（每轮读一次 0x08，未就绪则延时）。
    ///
    /// 返回 `Ok(true)` = 就绪；`Ok(false)` = 预算用尽仍未就绪（由调用方映射成"校准未就绪"或
    /// "测量超时"）；`Err` = 总线错误。**只等有限次**，不做无界重试。
    fn wait_mask(&mut self, mask: u8) -> Result<bool, Error<D::Error>> {
        for _ in 0..self.cfg.poll.max_attempts {
            let meas = self.read_reg(regs::REG_MEAS_CFG)?;
            if meas & mask == mask {
                return Ok(true);
            }
            self.delay.delay_us(self.cfg.poll.interval_us);
        }
        Ok(false)
    }

    // ------------------------------------------------------------------
    // 身份与初始化
    // ------------------------------------------------------------------

    fn read_identity(&mut self) -> Result<Identity, Error<D::Error>> {
        let raw = self.read_reg(regs::REG_PRODUCT_ID)?;
        let product_id = raw & regs::PRODUCT_ID_MASK;
        let revision_id = raw >> regs::REVISION_ID_SHIFT;
        if product_id != regs::PRODUCT_ID_DPS310 {
            // 身份不符：不静默继续，也不写任何配置寄存器。
            return Err(Error::Identity {
                expected: regs::PRODUCT_ID_DPS310,
                found: product_id,
            });
        }
        let identity = Identity {
            product_id,
            revision_id,
            raw,
        };
        self.identity = Some(identity);
        Ok(identity)
    }

    /// 识别：读 0x0D 并校验产品 ID 字段（DPS310 = 0x00；不符返回 [`Error::Identity`]）。
    ///
    /// 只读一个寄存器，不写任何配置；`init()` 内部也会先做这一步。
    pub fn identify(&mut self) -> Result<Identity, Error<D::Error>> {
        let result = self.read_identity();
        self.track(result)
    }

    /// 显式初始化（由 Application 调用；Board/Runtime 不自动调用）。
    ///
    /// 顺序（依据数据手册 §4.5/§4.8 与两个参考驱动，见 `docs/architecture/m3-4-d-dps310-audit.md` §5.1）：
    ///
    /// 1. 校验身份（不符即 [`Error::Identity`]，不写配置）；
    /// 2. 读 0x28 bit7：确定"校准所用的温度传感器"，并写进 0x07 bit7；
    /// 3. 写 0x06 PRS_CFG / 0x07 TMP_CFG（过采样 + 采样率；单次模式的采样率固定 1 Hz）；
    /// 4. 读改写 0x09 CFG_REG：过采样 > 8× 时置位移位使能，否则清 0（其余位保持不动）；
    /// 5. 0x08 MEAS_CFG：先把控制位清 0（器件要求），再按模式写：连续 → `0x07`；单次/空闲 → `0x00`；
    ///    两次写之间留 [`regs::MEAS_MODE_SWITCH_DELAY_US`]，写完**回读校验**控制位（不一致重试一次，
    ///    仍不一致 → [`Error::ModeRejected`]；实机出现过"写成功但没生效"）；
    /// 6. 有界等待 `SENSOR_RDY` 与 `COEF_RDY`（上电/复位后约 40 ms 置位）；
    /// 7. 连续读 0x10..0x21 共 18 字节 → 解码校准系数并保存；
    /// 8. 成功则 `DeviceHealth::mark_ready()`。
    ///
    /// 任何一步失败都会清掉"已初始化"标志并把错误**原样返回**（不留下半可用状态）。
    pub fn init(&mut self) -> Result<(), Error<D::Error>> {
        self.initialized = false;
        let result = self.init_inner();
        self.track(result)
    }

    fn init_inner(&mut self) -> Result<(), Error<D::Error>> {
        let _ = self.read_identity()?;

        // 校准所用温度传感器（0x28 bit7）→ 写进 TMP_CFG bit7（数据手册：必须用同一传感器的校准系数）
        let source = self.read_reg(regs::REG_COEF_SRCE)?;
        let sensor_bit = source & regs::TMP_CFG_SENSOR_BIT;

        let continuous = self.cfg.mode.is_continuous();
        let prs_rate = if continuous {
            self.cfg.pressure.rate.index()
        } else {
            0
        };
        let tmp_rate = if continuous {
            self.cfg.temperature.rate.index()
        } else {
            0
        };
        self.write_reg(
            regs::REG_PRS_CFG,
            regs::cfg_byte(prs_rate, self.cfg.pressure.oversampling.index()),
        )?;
        self.write_reg(
            regs::REG_TMP_CFG,
            sensor_bit | regs::cfg_byte(tmp_rate, self.cfg.temperature.oversampling.index()),
        )?;

        // 位移位使能：只在需要时置位，不需要时清 0（保留 CFG_REG 的其它位）
        let cfg_now = self.read_reg(regs::REG_CFG_REG)?;
        let mut cfg_new = cfg_now & !(regs::CFG_TEMP_SHIFT_EN | regs::CFG_PRS_SHIFT_EN);
        if regs::shift_enable(self.cfg.temperature.oversampling.index()) {
            cfg_new |= regs::CFG_TEMP_SHIFT_EN;
        }
        if regs::shift_enable(self.cfg.pressure.oversampling.index()) {
            cfg_new |= regs::CFG_PRS_SHIFT_EN;
        }
        if cfg_new != cfg_now {
            self.write_reg(regs::REG_CFG_REG, cfg_new)?;
        }

        // MEAS_CFG：控制位先写 0，再写目标模式（器件要求；Linux 驱动同一条注释）。
        // 两次写之间留固定间隔（见 regs::MEAS_MODE_SWITCH_DELAY_US 的实测说明），
        // 写完回读校验——实机上出现过"写成功但没生效"（读回控制位仍为 0），
        // 不校验就会变成后续"等不到就绪位"的难查故障。校验失败重试一次，仍失败即报错。
        let ctrl = if continuous {
            regs::CTRL_CONTINUOUS_BOTH
        } else {
            regs::CTRL_IDLE
        };
        let mut mode_ok = false;
        let mut mode_got = 0u8;
        for _ in 0..2 {
            let meas_now = self.read_reg(regs::REG_MEAS_CFG)?;
            self.write_reg(regs::REG_MEAS_CFG, meas_now & !regs::MEAS_CTRL_MASK)?;
            self.delay.delay_us(regs::MEAS_MODE_SWITCH_DELAY_US);
            self.write_reg(regs::REG_MEAS_CFG, ctrl)?;
            self.delay.delay_us(regs::MEAS_MODE_SWITCH_DELAY_US);
            mode_got = self.read_reg(regs::REG_MEAS_CFG)? & regs::MEAS_CTRL_MASK;
            if mode_got == ctrl {
                mode_ok = true;
                break;
            }
        }
        if !mode_ok {
            return Err(Error::ModeRejected {
                wanted: ctrl,
                got: mode_got,
            });
        }

        if !self.wait_mask(regs::MEAS_SENSOR_RDY | regs::MEAS_COEF_RDY)? {
            return Err(Error::Calibration(CalibrationError::NotReady));
        }

        // 校准块：18 字节一次连续读
        let mut raw = [0u8; regs::COEF_LEN];
        self.read_regs(regs::REG_COEF_BASE, &mut raw)?;
        let coeffs = Coefficients::from_bytes(&raw).map_err(Error::Calibration)?;
        self.coeffs = Some(coeffs);

        self.initialized = true;
        Ok(())
    }

    /// 恢复：重新 `init()`（幂等）。
    ///
    /// 推荐应用序列（设计 §5.5）：读取失败 → `recover()` → 仍失败且错误是总线类 → 调总线
    /// `SharedI2c::recover()` → 再 `recover()` → 仍失败则降级/停机。本方法不做重试策略、不碰总线锁。
    pub fn recover(&mut self) -> Result<(), Error<D::Error>> {
        self.init()
    }

    /// 软复位后重新初始化（设备级恢复）。
    ///
    /// 顺序（数据手册 §4.8）：写 `RESET` 寄存器 = 0x09 → 等 [`regs::RESET_WAIT_US`]（15 ms）→ `init()`。
    ///
    /// # 什么时候用它（而不是 [`Dps310::recover`]）
    ///
    /// 当器件"卡住"——配置写不进去、就绪位再也不来（[`Error::Timeout`]）——只重写配置不一定能把它
    /// 拉回来。**Linux 内核对这颗芯片就是这么处理的**：轮询就绪超时后 `dps310_reset_reinit()`
    /// （复位 + 重新初始化）再等一次。所以本驱动把这条官方处置显式化，由应用决定何时调用。
    ///
    /// # 边界
    ///
    /// - 复位会丢掉器件里的测量状态（校准系数会在 `init()` 里重新读出，不会用旧的）；
    /// - 失败时保持 `Faulted`（`initialized = false`），错误原样返回；
    /// - 不在这里做重试策略（重试次数/退避是应用的事）。
    pub fn reset(&mut self) -> Result<(), Error<D::Error>> {
        self.initialized = false;
        let result = self.reset_inner();
        self.track(result)
    }

    fn reset_inner(&mut self) -> Result<(), Error<D::Error>> {
        self.write_reg(regs::REG_RESET, regs::RESET_MAGIC)?;
        self.delay.delay_us(regs::RESET_WAIT_US);
        self.init_inner()
    }

    /// 应用新配置并重新初始化（先校验配置；非法配置**不触碰总线**、不改动当前配置）。
    pub fn reconfigure(&mut self, cfg: Config) -> Result<(), Error<D::Error>> {
        if let Err(e) = cfg.validate() {
            return Err(Error::Config(e));
        }
        self.cfg = cfg;
        self.init()
    }

    /// 显式执行官方温度修正序列（**未公开寄存器**，见 [`regs::TEMPERATURE_CORRECTION_SEQUENCE`]）。
    ///
    /// 只对"温度读数异常偏高约 40 °C"的批次芯片有意义；先读 0x32 bit1，已修正则什么都不写。
    /// `init()` **不**自动调用本方法：写未公开寄存器应由应用显式决定。
    pub fn apply_temperature_correction(&mut self) -> Result<TemperatureCorrection, Error<D::Error>> {
        let result = self.apply_temperature_correction_inner();
        self.track(result)
    }

    fn apply_temperature_correction_inner(
        &mut self,
    ) -> Result<TemperatureCorrection, Error<D::Error>> {
        if !self.initialized {
            return Err(Error::NotInitialized);
        }
        let status = self.read_reg(regs::REG_FUSE_STATUS)?;
        if status & regs::FUSE_STATUS_FIXED != 0 {
            return Ok(TemperatureCorrection::AlreadyApplied);
        }
        for (reg, value) in regs::TEMPERATURE_CORRECTION_SEQUENCE {
            self.write_reg(reg, value)?;
        }
        Ok(TemperatureCorrection::Applied)
    }

    // ------------------------------------------------------------------
    // 原始数据读取
    // ------------------------------------------------------------------

    /// 阻塞读一次原始结果：按模式触发/等待（有界）后读结果寄存器。
    ///
    /// - 连续模式：等 `TMP_RDY` 与 `PRS_RDY`，然后 **一次 6 字节连续读**（0x00..0x05，压力在前、温度在后）；
    /// - 单次模式：先写温度命令（`0x02`）等 `TMP_RDY` 读温度，再写压力命令（`0x01`）等 `PRS_RDY` 读压力；
    /// - 空闲模式：直接 [`Error::NotReady`]。
    ///
    /// 等待用尽 → [`Error::Timeout`]（指明是温度还是压力）；未初始化 → [`Error::NotInitialized`]。
    pub fn read_raw(&mut self) -> Result<RawSample, Error<D::Error>> {
        let result = self.read_raw_inner();
        self.track(result)
    }

    fn read_raw_inner(&mut self) -> Result<RawSample, Error<D::Error>> {
        if !self.initialized {
            return Err(Error::NotInitialized);
        }
        // 新的阻塞读取从干净的单次状态开始。
        self.single_temperature_raw = None;
        self.single_temperature_started = false;
        self.single_pressure_started = false;

        match self.cfg.mode {
            Mode::Idle => Err(Error::NotReady(Activity::Sensor)),
            Mode::Single => self.read_single_blocking(),
            Mode::Continuous => self.read_continuous_blocking(),
        }
    }

    /// 非阻塞读一次原始结果（单次模式也会发命令，但本次调用不等待）。
    ///
    /// 就绪位未置 → [`Error::NotReady`]（指明卡在哪个通道），应用可以下一轮再调；已就绪则返回结果。
    /// 单次模式下：第一次调用发温度命令并返回 `NotReady(Temperature)`；温度就绪后读走温度、发压力
    /// 命令并返回 `NotReady(Pressure)`；压力就绪后返回完整结果。这样"测量未完成"有明确返回值，
    /// 不需要应用自己猜时序。
    pub fn poll_raw(&mut self) -> Result<RawSample, Error<D::Error>> {
        let result = self.poll_raw_inner();
        self.track(result)
    }

    fn poll_raw_inner(&mut self) -> Result<RawSample, Error<D::Error>> {
        if !self.initialized {
            return Err(Error::NotInitialized);
        }
        match self.cfg.mode {
            Mode::Idle => Err(Error::NotReady(Activity::Sensor)),
            Mode::Single => self.poll_single(),
            Mode::Continuous => {
                let meas = self.read_reg(regs::REG_MEAS_CFG)?;
                if meas & regs::MEAS_TMP_RDY == 0 {
                    return Err(Error::NotReady(Activity::Temperature));
                }
                if meas & regs::MEAS_PRS_RDY == 0 {
                    return Err(Error::NotReady(Activity::Pressure));
                }
                self.read_both_registers()
            }
        }
    }

    /// 连续模式的阻塞等待：分别等温度/压力就绪（各自有界），再一次性读 6 字节。
    fn read_continuous_blocking(&mut self) -> Result<RawSample, Error<D::Error>> {
        if !self.wait_mask(regs::MEAS_TMP_RDY)? {
            return Err(Error::Timeout(Activity::Temperature));
        }
        if !self.wait_mask(regs::MEAS_PRS_RDY)? {
            return Err(Error::Timeout(Activity::Pressure));
        }
        self.read_both_registers()
    }

    /// 单次模式的阻塞序列：温度命令 → 等 → 读；压力命令 → 等 → 读。
    fn read_single_blocking(&mut self) -> Result<RawSample, Error<D::Error>> {
        self.write_reg(regs::REG_MEAS_CFG, regs::CTRL_MEASURE_TEMP)?;
        self.single_temperature_started = true;
        if !self.wait_mask(regs::MEAS_TMP_RDY)? {
            return Err(Error::Timeout(Activity::Temperature));
        }
        let mut tmp = [0u8; 3];
        self.read_regs(regs::REG_TEMPERATURE, &mut tmp)?;
        let temperature_raw = regs::parse_i24(tmp);
        self.single_temperature_raw = Some(temperature_raw);
        self.single_temperature_started = false;

        self.write_reg(regs::REG_MEAS_CFG, regs::CTRL_MEASURE_PRS)?;
        self.single_pressure_started = true;
        if !self.wait_mask(regs::MEAS_PRS_RDY)? {
            return Err(Error::Timeout(Activity::Pressure));
        }
        let mut prs = [0u8; 3];
        self.read_regs(regs::REG_PRESSURE, &mut prs)?;
        let pressure_raw = regs::parse_i24(prs);
        self.single_pressure_started = false;
        self.single_temperature_raw = None;
        Ok(RawSample {
            temperature_raw,
            pressure_raw,
        })
    }

    /// 单次模式的非阻塞状态机（见 [`Dps310::poll_raw`]）。
    fn poll_single(&mut self) -> Result<RawSample, Error<D::Error>> {
        match self.single_temperature_raw {
            None => {
                if !self.single_temperature_started {
                    self.write_reg(regs::REG_MEAS_CFG, regs::CTRL_MEASURE_TEMP)?;
                    self.single_temperature_started = true;
                }
                let meas = self.read_reg(regs::REG_MEAS_CFG)?;
                if meas & regs::MEAS_TMP_RDY == 0 {
                    return Err(Error::NotReady(Activity::Temperature));
                }
                let mut tmp = [0u8; 3];
                self.read_regs(regs::REG_TEMPERATURE, &mut tmp)?;
                self.single_temperature_raw = Some(regs::parse_i24(tmp));
                self.single_temperature_started = false;
                // 温度到手，立刻发压力命令；本次调用仍报告"压力未完成"。
                self.write_reg(regs::REG_MEAS_CFG, regs::CTRL_MEASURE_PRS)?;
                self.single_pressure_started = true;
                Err(Error::NotReady(Activity::Pressure))
            }
            Some(temperature_raw) => {
                if !self.single_pressure_started {
                    self.write_reg(regs::REG_MEAS_CFG, regs::CTRL_MEASURE_PRS)?;
                    self.single_pressure_started = true;
                }
                let meas = self.read_reg(regs::REG_MEAS_CFG)?;
                if meas & regs::MEAS_PRS_RDY == 0 {
                    return Err(Error::NotReady(Activity::Pressure));
                }
                let mut prs = [0u8; 3];
                self.read_regs(regs::REG_PRESSURE, &mut prs)?;
                let pressure_raw = regs::parse_i24(prs);
                self.single_temperature_raw = None;
                self.single_pressure_started = false;
                Ok(RawSample {
                    temperature_raw,
                    pressure_raw,
                })
            }
        }
    }

    /// 一次 6 字节突发读：0x00..0x02 压力、0x03..0x05 温度（连续模式用）。
    fn read_both_registers(&mut self) -> Result<RawSample, Error<D::Error>> {
        let mut buf = [0u8; 6];
        self.read_regs(regs::REG_PRESSURE, &mut buf)?;
        Ok(RawSample {
            pressure_raw: regs::parse_i24([buf[0], buf[1], buf[2]]),
            temperature_raw: regs::parse_i24([buf[3], buf[4], buf[5]]),
        })
    }

    // ------------------------------------------------------------------
    // 补偿（原始值 → 带单位的物理量）
    // ------------------------------------------------------------------

    /// 阻塞采样：`read_raw` + 补偿，返回温度（m°C）与压力（Pa）。
    pub fn sample(&mut self) -> Result<Sample, Error<D::Error>> {
        let raw = self.read_raw()?;
        self.compensate(&raw)
    }

    /// 非阻塞采样：`poll_raw` + 补偿；未就绪时返回 [`Error::NotReady`]。
    pub fn poll_sample(&mut self) -> Result<Sample, Error<D::Error>> {
        let raw = self.poll_raw()?;
        self.compensate(&raw)
    }

    /// 补偿：用保存的真实校准系数与配置的过采样比例因子（kT/kP）计算温度与压力。
    ///
    /// 越界（数据手册工作范围外）→ [`Error::InvalidData`]，不返回伪造数值。
    fn compensate(&mut self, raw: &RawSample) -> Result<Sample, Error<D::Error>> {
        let Some(coeffs) = self.coeffs else {
            return Err(Error::NotInitialized);
        };
        let kt = self.cfg.temperature.oversampling.scale_factor();
        let kp = self.cfg.pressure.oversampling.scale_factor();
        let temperature = calc::temperature_milli_celsius(&coeffs, raw.temperature_raw, kt)
            .ok_or(Error::InvalidData(Activity::Temperature))?;
        let pressure = calc::pressure_pascal(&coeffs, raw.temperature_raw, raw.pressure_raw, kt, kp)
            .ok_or(Error::InvalidData(Activity::Pressure))?;
        Ok(Sample {
            temperature,
            pressure,
        })
    }
}
