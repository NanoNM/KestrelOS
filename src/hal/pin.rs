//! 平台无关的**资源占用注册表**（M1.2 资源所有权）：保证同一物理引脚 / 同一外设实例同一时刻
//! 只有一个所有者。
//!
//! 这是运行期防线（类型层防线是"句柄 `!Copy` + 消费式转换"，见
//! `docs/architecture/m1-2-ownership-design.md` §2）。典型误用路径是绕过 Board 直接从 HAL 适配器
//! 构造句柄，或把同一引脚描述交给两个驱动初始化 —— 这里都会以 `Err(HalError::Config)` 拒绝。
//!
//! # 规则
//!
//! - 引脚：键 = `(Port, 0..=15)`；表 = 每端口一个 `AtomicU32` 位图（`Port` A..K 共 11 个）。
//! - 外设实例：[`PeripheralClaim`] 按"外设类别 + 实例序号"登记（SPI1..3 / USART1..3 / I2C1..3）。
//!   只靠引脚位图挡不住"同一 USART 换一组复用引脚再 `init`"，因此实例级登记是必需的。
//! - [`PinClaim::claim`] 置位，[`PinClaim`] 的 `Drop` 清位；失败返回 `Err(HalError::Config)`（不 panic）。
//! - 引脚所有权**只在占用期间**存在：句柄 `Drop` 后引脚可再次被占用（例如把 LED 引脚改作它用）。
//!   输入/输出模式转换**不应**先释放再占用（那会给第三方插入窗口），而应使用句柄的
//!   `into_input`/`into_output`（消费旧句柄、保留同一个 claim）。
//! - QEMU mock 引脚**不参与**本注册表（没有物理引脚，状态只在内存里）；仿真下的唯一性由类型层
//!   保证。不得据此声称硬件引脚已被保护。
//!
//! 单核假设：`AtomicU32` 位图只提供单核内互斥；SMP 需要跨核互斥约定（M1.2 不实现）。

use core::sync::atomic::{AtomicU32, Ordering};

use super::HalError;

/// `Port` A..K 的数量（`Port::index()` 返回 0..=10）。
const PORTS: usize = 11;
/// 每个端口的引脚数量（STM32 GPIO 每口 16 个引脚）。
const PINS_PER_PORT: u8 = 16;

static CLAIMED: [AtomicU32; PORTS] = [const { AtomicU32::new(0) }; PORTS];

/// 把（端口下标, 引脚号）翻译成（端口下标, 位掩码）；越界返回 `None`。
fn locate(port: u8, pin: u8) -> Option<(usize, u32)> {
    let port = port as usize;
    if port >= PORTS || pin >= PINS_PER_PORT {
        return None;
    }
    Some((port, 1u32 << pin))
}

/// 一次引脚占用；`!Copy`/`!Clone`，`Drop` 释放。
///
/// 它本身**不做** GPIO 配置：配置由 HAL 适配器在占用之后完成（见
/// [`crate::hal::stm32f4::GpioOutput`]/`GpioInput` 与外设 `init`）。
/// 注册表只认"端口下标 + 引脚号"两个原始数字（不依赖 `platform::Pin`，保持 HAL 门面平台无关）；
/// HAL 适配器负责把 `platform::Pin` 翻译过来。
#[derive(Debug)]
pub struct PinClaim {
    port: u8,
    pin: u8,
}

impl PinClaim {
    /// 占用引脚 `(port_index, pin_number)`：已被占用或编号非法 → `Err(HalError::Config)`。
    ///
    /// `port_index`：Port A=0、B=1 … K=10；`pin_number`：0..=15。
    pub fn claim(port_index: u8, pin_number: u8) -> Result<PinClaim, HalError> {
        let (port, mask) = locate(port_index, pin_number).ok_or(HalError::Config)?;
        let bits = &CLAIMED[port];
        let mut cur = bits.load(Ordering::Acquire);
        loop {
            if cur & mask != 0 {
                return Err(HalError::Config);
            }
            match bits.compare_exchange(cur, cur | mask, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => {
                    return Ok(PinClaim {
                        port: port_index,
                        pin: pin_number,
                    });
                }
                Err(observed) => cur = observed,
            }
        }
    }

    /// 被占用的端口下标（A=0）。
    pub fn port_index(&self) -> u8 {
        self.port
    }
    /// 被占用的引脚号（0..=15）。
    pub fn pin_number(&self) -> u8 {
        self.pin
    }
}

impl Drop for PinClaim {
    fn drop(&mut self) {
        if let Some((port, mask)) = locate(self.port, self.pin) {
            CLAIMED[port].fetch_and(!mask, Ordering::AcqRel);
        }
    }
}

impl PinClaim {
    /// M2-09 回收路径专用：清掉 `(port,pin)` 的占用位（不要求持有原 `PinClaim`）。
    ///
    /// `pub(crate)`：只有 `hal::stm32f4` 的回收释放函数调用；普通代码通过 Drop 归还。
    /// 调用前提：原所有者任务已终止或句柄已被 `close()` 消费，原 `PinClaim` 不会再被 Drop。
    pub(crate) fn raw_release(port_index: u8, pin_number: u8) {
        if let Some((port, mask)) = locate(port_index, pin_number) {
            CLAIMED[port].fetch_and(!mask, Ordering::AcqRel);
        }
    }
}

/// 该引脚当前是否被占用（诊断/自测断言用）。
pub fn is_claimed(port_index: u8, pin_number: u8) -> bool {
    match locate(port_index, pin_number) {
        Some((port, mask)) => CLAIMED[port].load(Ordering::Acquire) & mask != 0,
        None => false,
    }
}

// ---------------------------------------------------------------------------
// 外设实例占用（SPI / USART / I2C）
// ---------------------------------------------------------------------------

/// 外设类别（用于实例位图的命名空间）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeripheralKind {
    /// SPI 主机（SPI1..SPI3）。
    Spi,
    /// USART（USART1..USART3）。
    Usart,
    /// I2C（I2C1..I2C3）。
    I2c,
    /// 硬件定时器（TIM2..TIM5；实例序号 = `timer::Instance::index()`）。
    Timer,
    /// ADC（ADC1；1.0 P2 新增。实例序号 0 = ADC1）。
    Adc,
    /// RTC（RTC 备份域；1.0 P2 新增。只有一个实例，序号 0）。
    Rtc,
}

impl PeripheralKind {
    fn index(self) -> usize {
        match self {
            PeripheralKind::Spi => 0,
            PeripheralKind::Usart => 1,
            PeripheralKind::I2c => 2,
            PeripheralKind::Timer => 3,
            PeripheralKind::Adc => 4,
            PeripheralKind::Rtc => 5,
        }
    }
}

/// 每类外设的实例数量上限（STM32F4：SPI/SPI2/SPI3、USART1..3、I2C1..3 都是 3 个；Timer 4 个）。
const PERIPHERALS_PER_KIND: u8 = 8;

static PERIPHERAL_CLAIMED: [AtomicU32; 6] = [const { AtomicU32::new(0) }; 6];

/// 一次**外设实例**占用；`!Copy`/`!Clone`，`Drop` 释放。
///
/// 与 [`PinClaim`] 一起构成"外设 + 引脚"两层登记：同一 USART 换一组复用引脚也不能再被初始化。
#[derive(Debug)]
pub struct PeripheralClaim {
    kind: PeripheralKind,
    instance: u8,
}

impl PeripheralClaim {
    /// 占用 `kind` 的第 `instance` 号实例（下表 0 基）：已被占用或越界 → `Err(HalError::Config)`。
    pub fn claim(kind: PeripheralKind, instance: u8) -> Result<PeripheralClaim, HalError> {
        if instance >= PERIPHERALS_PER_KIND {
            return Err(HalError::Config);
        }
        let bits = &PERIPHERAL_CLAIMED[kind.index()];
        let mask = 1u32 << instance;
        let mut cur = bits.load(Ordering::Acquire);
        loop {
            if cur & mask != 0 {
                return Err(HalError::Config);
            }
            match bits.compare_exchange(cur, cur | mask, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return Ok(PeripheralClaim { kind, instance }),
                Err(observed) => cur = observed,
            }
        }
    }

    /// 被占用的类别。
    pub fn kind(&self) -> PeripheralKind {
        self.kind
    }
    /// 被占用的实例序号（0 基）。
    pub fn instance(&self) -> u8 {
        self.instance
    }
}

impl Drop for PeripheralClaim {
    fn drop(&mut self) {
        if self.instance < PERIPHERALS_PER_KIND {
            PERIPHERAL_CLAIMED[self.kind.index()]
                .fetch_and(!(1u32 << self.instance), Ordering::AcqRel);
        }
    }
}

impl PeripheralClaim {
    /// M2-09 回收路径专用：清掉外设实例占用位。`pub(crate)`，仅由回收释放函数调用。
    pub(crate) fn raw_release(kind: PeripheralKind, instance: u8) {
        if instance < PERIPHERALS_PER_KIND {
            PERIPHERAL_CLAIMED[kind.index()].fetch_and(!(1u32 << instance), Ordering::AcqRel);
        }
    }
}

/// 该外设实例当前是否被占用（诊断/自测断言用）。
pub fn is_peripheral_claimed(kind: PeripheralKind, instance: u8) -> bool {
    if instance >= PERIPHERALS_PER_KIND {
        return false;
    }
    PERIPHERAL_CLAIMED[kind.index()].load(Ordering::Acquire) & (1u32 << instance) != 0
}

/// 当前被占用的引脚总数（诊断用）。
pub fn claimed_count() -> u32 {
    let mut n = 0u32;
    for bits in CLAIMED.iter() {
        n += bits.load(Ordering::Acquire).count_ones();
    }
    n
}

/// 强制释放引脚占用位（M2-09 回收路径；`pub(crate)`）。
pub(crate) fn raw_release_pin(port_index: u8, pin_number: u8) {
    PinClaim::raw_release(port_index, pin_number);
}

/// 强制释放外设实例占用位（M2-09 回收路径；`pub(crate)`）。
pub(crate) fn raw_release_peripheral(kind: PeripheralKind, instance: u8) {
    PeripheralClaim::raw_release(kind, instance);
}
