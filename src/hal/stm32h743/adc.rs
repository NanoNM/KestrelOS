//! STM32H743 HAL 的 ADC（`Adc1`：单通道 12 位单次/连续转换）。
//!
//! 2026-12-26 新增（1.0 P2）。底层是 `platform::stm32h743::adc`（H7 新 ADC：`ISR/CR/CFGR/SMPR/SQR/DR` + `ADC12_COMMON.CCR`）。
//!
//! # 能力与限制（如实）
//!
//! - 独占 **ADC1**（`PeripheralClaim::Adc`，实例序号 0）。`Drop` 释放占用并停转换。
//! - 只做**单通道、12 位（16 位数据寄存器右对齐）、轮询**：`read_once()`（软件触发 + 等 `EOC`）与
//!   `start_continuous()/read_continuous()/stop()`。
//! - **没有** DMA、中断、看门狗、注入组、多重模式、差分输入。
//! - **引脚模拟配置不在这里做**：调用方需先把引脚配成模拟（`platform::gpio`），因为引脚↔通道
//!   映射与板级接线有关，本板未声明 ADC 引脚。
//! - **未实机验证**：没有接任何模拟输入。
//!
//! # `embedded-hal` 的定位
//!
//! `embedded-hal 1.0` **没有 ADC trait**（只有 `embedded-hal` 生态里的 `nb`/厂商 crate 自定义）。
//! 因此本适配器提供**自研形状的稳定 API**（`Adc1::new`/`read_once`/`read_millivolts`），
//! 不假装实现一个不存在的标准 trait。

use crate::hal::pin::{PeripheralClaim, PeripheralKind};
use crate::hal::reclaim::Tracked;
use crate::hal::HalError;
use crate::platform::stm32h743::adc;

use super::ownership::{pack, release_adc, track};

/// 参考电压（毫伏）。板级未提供 VREF 实测值，用 3.3 V 供电下的 3300 mV
/// 作为**名义值**（换算用；**未校准**）。
pub const VREF_MV_NOMINAL: u32 = 3300;

/// HAL 的 ADC1 句柄（`!Copy`/`!Clone`）。
pub struct Adc1 {
    adc: adc::Adc,
    claim: PeripheralClaim,
    reclaim: Option<Tracked>,
    channel: u8,
}

impl core::fmt::Debug for Adc1 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Adc1")
            .field("channel", &self.channel)
            .field("adcclk_hz", &self.adc.adcclk_hz())
            .finish()
    }
}

impl Adc1 {
    /// 占用 ADC1，按 `sample` 采样时间初始化并配置 `channel`（0..=19，单通道序列）。
    pub fn new(channel: u8, sample: adc::SampleTime) -> Result<Self, HalError> {
        let claim = PeripheralClaim::claim(PeripheralKind::Adc, 0)?;
        let mut adc = adc::init(sample).map_err(map_adc_error)?;
        adc.configure_channel(channel).map_err(map_adc_error)?;
        let reclaim = track(pack([0, channel, 9, 0]), release_adc);
        Ok(Self {
            adc,
            claim,
            reclaim,
            channel,
        })
    }

    /// 通道号。
    pub fn channel(&self) -> u8 {
        self.channel
    }

    /// ADCCLK（Hz）。
    pub fn adcclk_hz(&self) -> u32 {
        self.adc.adcclk_hz()
    }

    /// 一次转换的时间估算（纳秒）。
    pub fn conversion_ns(&self) -> u32 {
        self.adc.conversion_ns()
    }

    /// 换到另一个通道（重配 `SMPR`/`SQR`）。
    pub fn set_channel(&mut self, channel: u8) -> Result<(), HalError> {
        self.adc.configure_channel(channel).map_err(map_adc_error)?;
        self.channel = channel;
        Ok(())
    }

    /// 单次转换：返回 12 位原始值（`DR` 低 16 位，未右移）。
    pub fn read_once(&mut self) -> Result<u16, HalError> {
        self.adc.poll_once().map_err(map_adc_error)
    }

    /// 单次转换并按名义 VREF 换算成毫伏（**未校准**）。
    pub fn read_millivolts(&mut self) -> Result<u32, HalError> {
        let raw = self.read_once()? as u32;
        Ok(raw * VREF_MV_NOMINAL / 4095)
    }

    /// 启动连续转换。
    pub fn start_continuous(&mut self) -> Result<(), HalError> {
        self.adc.start_continuous().map_err(map_adc_error)
    }

    /// 读一个连续转换结果。
    pub fn read_continuous(&mut self) -> Result<u16, HalError> {
        self.adc.read_continuous().map_err(map_adc_error)
    }

    /// 停止连续转换。
    pub fn stop(&mut self) {
        self.adc.stop();
    }

    /// 读回 `(CR, ISR)`（诊断）。
    pub fn registers(&self) -> (u32, u32) {
        (self.adc.cr(), self.adc.isr())
    }

    /// 显式关闭：停转换、清 `ADON`、关时钟门控、释放占用。
    pub fn close(self) -> Result<(), HalError> {
        self.adc.deinit();
        crate::kernel::port::critical(|| release_adc(pack([0, self.channel, 9, 0])));
        core::mem::forget(self);
        Ok(())
    }
}

impl Drop for Adc1 {
    fn drop(&mut self) {
        // 保守：`Drop` 不关时钟（可能是任务退役），只清 ADON/停转换。
        self.adc.stop();
        let _ = (&self.claim, &self.reclaim);
    }
}

impl crate::hal::reclaim::TrackedResource for Adc1 {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

/// 平台 ADC 错误 → [`HalError`]。
fn map_adc_error(e: adc::AdcError) -> HalError {
    match e {
        adc::AdcError::Channel | adc::AdcError::Clock | adc::AdcError::Ready => HalError::Config,
        adc::AdcError::Timeout => HalError::Timeout,
        adc::AdcError::Overrun => HalError::Overrun,
    }
}
