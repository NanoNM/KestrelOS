//! H1/H2/H3：STM32F4 时钟树（HSI / HSE / PLL / AHB / APB）+ 初始化超时回退 + 运行时频率读数。
//!
//! # 配置（F405，HSE = 8 MHz —— 用户 2026-12-20 确认板载晶振）
//!
//! 目标：SYSCLK 168 MHz ← PLL：`PLLM=8`（8 MHz / 8 = 1 MHz 基准）、`PLLN=336`（VCO 336 MHz）、
//! `PLLP=2`（336 / 2 = 168 MHz）、`PLLQ=7`（336 / 7 = 48 MHz）；`PLLSRC=HSE`。
//! 总线：AHB `/1` = 168 MHz、APB1 `/4` = 42 MHz、APB2 `/2` = 84 MHz；
//! Flash 5 个等待周期（168 MHz @ 3.3 V 要求 5 WS）+ 预取/指令缓存/数据缓存使能。
//!
//! # 安全顺序（RM0090 时钟配置流程）
//!
//! 1. 若当前在 PLL：先切回 HSI 并等 `SWS`；关 PLL 等 `PLLRDY=0`；
//! 2. 开 HSE 等 `HSERDY`（**有界**等待，超时 → H2 回退 HSI 16 MHz 并记录 `HseTimeout`）；
//! 3. 写 `FLASH_ACR`（先加等待周期再加频率，绝不能反过来）；
//! 4. 写 `PLLCFGR` → 开 PLL 等 `PLLRDY`（超时 → 回退，`PllTimeout`）；
//! 5. 写 `CFGR`（AHB/APB 分频 + `SW=PLL`）等 `SWS=PLL`（超时 → 回退，`SwitchTimeout`）。
//!
//! 回退路径（[`enter_hsi_fallback`]）：`SW=HSI` → 等 `SWS` → 关 PLL/HSE → `FLASH_ACR` 清 0 WS →
//! `SYSCLK_HZ=HSI_HZ`、`SOURCE=HsiFallback`。系统仍可运行（节拍按实际频率重装）。

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicU32, AtomicU8, Ordering};

use crate::platform::config::ClockSpec;

/// 内部 HSI 频率（复位默认 SYSCLK）。
pub const HSI_HZ: u32 = 16_000_000;
/// 板载 HSE 晶振频率：**用户 2026-12-20 确认 F405 板为 8 MHz**（F4 的 HSE 范围 4–26 MHz）。
pub const HSE_HZ: u32 = 8_000_000;
/// PLL 分频/倍频参数（与手册公式一致：`f_VCO = HSE / PLLM * PLLN`，`SYSCLK = f_VCO / PLLP`）。
pub const PLL_M: u32 = 8;
pub const PLL_N: u32 = 336;
pub const PLL_P: u32 = 2;
pub const PLL_Q: u32 = 7;
/// PLL 输出（目标 SYSCLK）。
pub const SYSCLK_PLL_HZ: u32 = HSE_HZ / PLL_M * PLL_N / PLL_P; // 168_000_000
/// 总线频率：AHB /1、APB1 /4、APB2 /2。
pub const HCLK_PLL_HZ: u32 = SYSCLK_PLL_HZ;
pub const PCLK1_PLL_HZ: u32 = HCLK_PLL_HZ / 4;
pub const PCLK2_PLL_HZ: u32 = HCLK_PLL_HZ / 2;
/// 168 MHz 所需的 Flash 等待周期（3.3 V 供电档）。
pub const FLASH_LATENCY_168MHZ: u32 = 5;

/// PLL 方案（由板级 [`ClockSpec`] 推导；`hse_hz == 0` 表示纯 HSI、不使用 PLL）。
///
/// ARCH-PORT-001 S1（P-01）：`HSE_HZ`/`PLL_*`/`SYSCLK_PLL_HZ` 仍是**默认板**（F405/F407 = 8 MHz →
/// 168 MHz）的取值来源（供 `DEFAULT_CLOCK` 引用），但 `init*` 不再直接使用这些常量，而是用
/// [`plan_for`] 按传入的 `ClockSpec` 取方案。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ClockPlan {
    /// 外部晶振频率（0 = 纯 HSI）。
    pub hse_hz: u32,
    /// 目标 SYSCLK。
    pub sysclk_hz: u32,
    /// PLL M/N/P/Q（纯 HSI 时为 0）。
    pub m: u32,
    pub n: u32,
    pub p: u32,
    pub q: u32,
}

/// 由板级时钟声明推导 PLL 方案。当前支持的组合：
/// - `hse 8 MHz → SYSCLK 168 MHz`（F405/F407 板：HSE + PLL，M=8/N=336/P=2/Q=7）；
/// - `hse 0（纯 HSI）→ SYSCLK 16 MHz`（无外部晶振）。
///
/// 其余组合返回 `None` → [`spec_supported`] 为 `false`（Board 的编译期断言会拦住；运行期
/// 走 `ClockError::UnsupportedSpec` 并回退 HSI）。
pub const fn plan_for(spec: &ClockSpec) -> Option<ClockPlan> {
    if spec.hse_hz == HSE_HZ && spec.sysclk_hz == SYSCLK_PLL_HZ {
        return Some(ClockPlan {
            hse_hz: HSE_HZ,
            sysclk_hz: SYSCLK_PLL_HZ,
            m: PLL_M,
            n: PLL_N,
            p: PLL_P,
            q: PLL_Q,
        });
    }
    if spec.hse_hz == 0 && spec.sysclk_hz == HSI_HZ {
        return Some(ClockPlan { hse_hz: 0, sysclk_hz: HSI_HZ, m: 0, n: 0, p: 0, q: 0 });
    }
    None
}

/// 该时钟声明是否被 STM32F4 平台支持（Board 用它做编译期断言）。
pub const fn spec_supported(spec: &ClockSpec) -> bool {
    plan_for(spec).is_some()
}

const RCC_BASE: u32 = 0x4002_3800;
const RCC_CR: u32 = RCC_BASE + 0x00;
const RCC_PLLCFGR: u32 = RCC_BASE + 0x04;
const RCC_CFGR: u32 = RCC_BASE + 0x08;
const RCC_CSR: u32 = RCC_BASE + 0x74;
const FLASH_ACR: u32 = 0x4002_3C00;
const FLASH_ACR_DEFAULT: u32 = 0;

const CR_HSION: u32 = 1 << 0;
const CR_HSIRDY: u32 = 1 << 1;
const CR_HSEON: u32 = 1 << 16;
const CR_HSERDY: u32 = 1 << 17;
const CR_PLLON: u32 = 1 << 24;
const CR_PLLRDY: u32 = 1 << 25;

/// `RCC_CFGR.SW` 写入值：HSI。
const SW_HSI: u32 = 0;
/// `RCC_CFGR.SW` 写入值：PLL。
const SW_PLL: u32 = 2;

/// 默认 `HSERDY`/`PLLRDY`/`SWS` 等待上限（空循环次数；16 MHz 下 8 MHz 晶振典型起振 < 2 ms）。
pub const DEFAULT_TIMEOUT_ITERS: u32 = 400_000;

/// 时钟源（运行期读数；[`ClockInfo::source`]）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClockSource {
    /// 复位默认 HSI 16 MHz（未调用 `init` 前）。
    Hsi,
    /// HSE → PLL → 168 MHz（正常路径）。
    HsePll,
    /// HSE/PLL 初始化失败 → 保持/回退 HSI 16 MHz（H2）。
    HsiFallback,
}

/// 时钟树初始化失败原因（H2：每一种都意味着已回退到 HSI 16 MHz）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClockError {
    /// `HSERDY` 在超时内没有置位（晶振未起振、引脚未接、频率不符等）。
    HseTimeout,
    /// `PLLRDY` 在超时内没有置位。
    PllTimeout,
    /// `SWS` 在超时内没有切到 PLL。
    SwitchTimeout,
    /// 板级 `ClockSpec` 不合法或本平台不支持该组合（`ARCH-PORT-001 S1`；已回退 HSI）。
    UnsupportedSpec,
}

/// 运行期时钟树读数。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ClockInfo {
    pub source: ClockSource,
    pub sysclk_hz: u32,
    pub hclk_hz: u32,
    pub pclk1_hz: u32,
    pub pclk2_hz: u32,
}

static SYSCLK_HZ: AtomicU32 = AtomicU32::new(HSI_HZ);
static SOURCE: AtomicU8 = AtomicU8::new(0);
static LAST_ERROR: AtomicU8 = AtomicU8::new(0);

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: RCC/FLASH 寄存器为固定内存映射地址，读写仅影响时钟配置。
    unsafe { read_volatile(addr as *const u32) }
}
#[inline]
fn wr(addr: u32, value: u32) {
    // SAFETY: 同上。
    unsafe { write_volatile(addr as *mut u32, value) }
}

fn wait_set(reg: u32, mask: u32, timeout: u32) -> bool {
    let mut n = timeout;
    loop {
        if rd(reg) & mask == mask {
            return true;
        }
        if n == 0 {
            return false;
        }
        n -= 1;
    }
}

fn wait_clear(reg: u32, mask: u32, timeout: u32) -> bool {
    let mut n = timeout;
    loop {
        if rd(reg) & mask == 0 {
            return true;
        }
        if n == 0 {
            return false;
        }
        n -= 1;
    }
}

/// `RCC_CFGR.SWS` 是否等于 `want`。
fn sws_is(want: u32, timeout: u32) -> bool {
    let mut n = timeout;
    loop {
        if (rd(RCC_CFGR) >> 2) & 0x3 == want {
            return true;
        }
        if n == 0 {
            return false;
        }
        n -= 1;
    }
}

fn source_code(s: ClockSource) -> u8 {
    match s {
        ClockSource::Hsi => 0,
        ClockSource::HsePll => 1,
        ClockSource::HsiFallback => 2,
    }
}

fn code_source(c: u8) -> ClockSource {
    match c {
        1 => ClockSource::HsePll,
        2 => ClockSource::HsiFallback,
        _ => ClockSource::Hsi,
    }
}

/// 当前 SYSCLK（Hz）。
#[inline]
pub fn sysclk_hz() -> u32 {
    SYSCLK_HZ.load(Ordering::Acquire).max(1)
}

/// 当前时钟源。
#[inline]
pub fn source() -> ClockSource {
    code_source(SOURCE.load(Ordering::Acquire))
}

/// 最近一次初始化失败的错误码（0 = 无；1 = HseTimeout；2 = PllTimeout；3 = SwitchTimeout）。
#[inline]
pub fn last_error_code() -> u8 {
    LAST_ERROR.load(Ordering::Acquire)
}

/// 由 `RCC_CFGR` 的分频位算出 AHB/APB 实际分频。
fn prescaler(bits: u32, table: &[u32; 16]) -> u32 {
    table[(bits & 0xF) as usize]
}

/// 读回 `RCC_CFGR` 计算各总线频率（运行时读数，不是查常量表）。
pub fn info() -> ClockInfo {
    let cfgr = rd(RCC_CFGR);
    let sys = sysclk_hz();
    let hpre: [u32; 16] = [1, 1, 1, 1, 1, 1, 1, 1, 2, 4, 8, 16, 64, 128, 256, 512];
    let ppre: [u32; 16] = [1, 1, 1, 1, 2, 4, 8, 16, 1, 1, 1, 1, 1, 1, 1, 1];
    let h = sys / prescaler((cfgr >> 4) & 0xF, &hpre);
    let p1 = h / prescaler((cfgr >> 10) & 0x7, &ppre);
    let p2 = h / prescaler((cfgr >> 13) & 0x7, &ppre);
    ClockInfo {
        source: source(),
        sysclk_hz: sys,
        hclk_hz: h,
        pclk1_hz: p1,
        pclk2_hz: p2,
    }
}

/// 把当前运行的时钟切回 HSI（H2 回退 / 重配 PLL 的前置步骤）：`SW=HSI` → 等 `SWS` → 关 PLL、HSE
/// → `FLASH_ACR` 清等待周期 → 记账 `HsiFallback`。
pub fn enter_hsi_fallback() {
    // 若当前在 PLL，先切回 HSI（HSI 始终在跑，切换是安全的）。
    if (rd(RCC_CFGR) >> 2) & 0x3 != SW_HSI {
        let cfgr = rd(RCC_CFGR);
        wr(RCC_CFGR, (cfgr & !0x7) | SW_HSI);
        let _ = sws_is(SW_HSI, DEFAULT_TIMEOUT_ITERS);
    }
    let cr = rd(RCC_CR);
    if cr & CR_PLLON != 0 {
        wr(RCC_CR, cr & !CR_PLLON);
        let _ = wait_clear(RCC_CR, CR_PLLRDY, DEFAULT_TIMEOUT_ITERS);
    }
    let cr = rd(RCC_CR);
    if cr & CR_HSEON != 0 {
        wr(RCC_CR, cr & !CR_HSEON);
        let _ = wait_clear(RCC_CR, CR_HSERDY, DEFAULT_TIMEOUT_ITERS);
    }
    wr(FLASH_ACR, FLASH_ACR_DEFAULT);
    SYSCLK_HZ.store(HSI_HZ, Ordering::Release);
    SOURCE.store(source_code(ClockSource::HsiFallback), Ordering::Release);
}

/// 用默认超时初始化时钟树（ARCH-PORT-001 S1：按板级 [`ClockSpec`] 推导方案；
/// 默认板 = HSE 8 MHz → PLL → 168 MHz / AHB 168 / APB1 42 / APB2 84）。
pub fn init(spec: &ClockSpec) -> Result<ClockInfo, ClockError> {
    init_with_timeout(spec, DEFAULT_TIMEOUT_ITERS)
}

/// H1/H2：带超时的时钟树初始化。任何一步失败（含 `ClockSpec` 不支持）都会回退到
/// HSI 16 MHz 并返回对应错误。
///
/// `spec.sysclk_hz == 0` 不适用于本平台（真实芯片要求给出具体目标频率）→ `UnsupportedSpec`。
pub fn init_with_timeout(spec: &ClockSpec, timeout: u32) -> Result<ClockInfo, ClockError> {
    // 0) 先按板级声明推导方案；非法/不支持的组合直接回退并报错（不在寄存器上乱试）。
    let plan = match spec.validate() {
        Ok(()) => plan_for(spec),
        Err(_) => None,
    };
    let Some(plan) = plan else {
        enter_hsi_fallback();
        LAST_ERROR.store(4, Ordering::Release);
        return Err(ClockError::UnsupportedSpec);
    };

    // 1) 若在 PLL 上：先切回 HSI，再关 PLL（改 PLLCFGR 的硬性前提）。
    if (rd(RCC_CFGR) >> 2) & 0x3 != SW_HSI {
        let cfgr = rd(RCC_CFGR);
        wr(RCC_CFGR, (cfgr & !0x7) | SW_HSI);
        let _ = sws_is(SW_HSI, DEFAULT_TIMEOUT_ITERS);
    }
    let cr = rd(RCC_CR);
    if cr & CR_PLLON != 0 {
        wr(RCC_CR, cr & !CR_PLLON);
        let _ = wait_clear(RCC_CR, CR_PLLRDY, DEFAULT_TIMEOUT_ITERS);
    }
    // 确保 HSI 开且就绪（复位默认已开；若曾回退也保持开）。
    let cr = rd(RCC_CR);
    if cr & CR_HSION == 0 {
        wr(RCC_CR, cr | CR_HSION);
        let _ = wait_set(RCC_CR, CR_HSIRDY, DEFAULT_TIMEOUT_ITERS);
    }

    // 1.5) 纯 HSI 方案（无外部晶振）：不需要 HSE/PLL，保持 0 WS。
    if plan.hse_hz == 0 {
        wr(FLASH_ACR, FLASH_ACR_DEFAULT);
        SYSCLK_HZ.store(HSI_HZ, Ordering::Release);
        SOURCE.store(source_code(ClockSource::Hsi), Ordering::Release);
        LAST_ERROR.store(0, Ordering::Release);
        return Ok(info());
    }

    // 2) 开 HSE 等 HSERDY（有界等待）。
    let cr = rd(RCC_CR);
    if cr & CR_HSEON == 0 {
        wr(RCC_CR, cr | CR_HSEON);
    }
    if !wait_set(RCC_CR, CR_HSERDY, timeout) {
        enter_hsi_fallback();
        LAST_ERROR.store(1, Ordering::Release);
        return Err(ClockError::HseTimeout);
    }

    // 3) 先加 Flash 等待周期（5 WS）+ 预取/指令/数据缓存，再升频。
    wr(FLASH_ACR, FLASH_LATENCY_168MHZ | (1 << 8) | (1 << 9) | (1 << 10));
    if rd(FLASH_ACR) & 0x7 != FLASH_LATENCY_168MHZ {
        enter_hsi_fallback();
        LAST_ERROR.store(1, Ordering::Release);
        return Err(ClockError::HseTimeout);
    }

    // 4) 写 PLLCFGR：PLLSRC=HSE(bit22)、PLLM/PLLN/PLLP/PLLQ（取自已校验的 ClockPlan）。
    //    PLLP 编码：00 = /2，01 = /4，10 = /6，11 = /8。
    let p_bits = match plan.p {
        2 => 0b00,
        4 => 0b01,
        6 => 0b10,
        _ => 0b11,
    };
    let pllcfgr = (plan.m & 0x3F)
        | ((plan.n & 0x1FF) << 6)
        | (p_bits << 16)
        | (1 << 22)
        | ((plan.q & 0xF) << 24);
    wr(RCC_PLLCFGR, pllcfgr);
    let cr = rd(RCC_CR);
    wr(RCC_CR, cr | CR_PLLON);
    if !wait_set(RCC_CR, CR_PLLRDY, timeout) {
        enter_hsi_fallback();
        LAST_ERROR.store(2, Ordering::Release);
        return Err(ClockError::PllTimeout);
    }

    // 5) CFGR：HPRE=/1(0000)、PPRE1=/4(101)、PPRE2=/2(100)、SW=PLL(10)。
    let cfgr = (0 << 4) | (0b101 << 10) | (0b100 << 13) | SW_PLL;
    wr(RCC_CFGR, cfgr);
    if !sws_is(SW_PLL, timeout) {
        enter_hsi_fallback();
        LAST_ERROR.store(3, Ordering::Release);
        return Err(ClockError::SwitchTimeout);
    }

    SYSCLK_HZ.store(plan.sysclk_hz, Ordering::Release);
    SOURCE.store(source_code(ClockSource::HsePll), Ordering::Release);
    LAST_ERROR.store(0, Ordering::Release);
    Ok(info())
}

/// H2 自检注入点：把系统退回 HSI、关闭 HSE，然后以 **0 超时**跑一遍默认时钟声明 —— 必须识别为
/// `HseTimeout` 并停留在 `HsiFallback`（验证回退路径本身，不需要拔晶振）。
/// 调用方随后应再调 [`init`] 恢复 HSE+PLL。
pub fn selftest_fallback_probe() -> bool {
    enter_hsi_fallback();
    let r = init_with_timeout(&super::DEFAULT_CLOCK, 0);
    r == Err(ClockError::HseTimeout)
        && source() == ClockSource::HsiFallback
        && sysclk_hz() == HSI_HZ
        && last_error_code() == 1
}

/// 诊断：直接读硬件寄存器（`RCC_CR`、`RCC_PLLCFGR`、`RCC_CFGR`、`FLASH_ACR`）。
pub fn registers() -> (u32, u32, u32, u32) {
    (rd(RCC_CR), rd(RCC_PLLCFGR), rd(RCC_CFGR), rd(FLASH_ACR))
}

/// 复位原因（H11 预留读数；`RCC_CSR` 高字节标志）。
pub fn reset_flags() -> u32 {
    rd(RCC_CSR) & 0xFE00_0000
}

// ---------------------------------------------------------------------------
// M2-06：定时器时钟换算（Clock Tree 对外设频率的影响）
// ---------------------------------------------------------------------------

/// 定时器内核时钟（Hz）：APB1/APB2 定时器组。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TimerClocks {
    /// APB1 定时器（TIM2..TIM7）的计数时钟。
    pub apb1_timer_hz: u32,
    /// APB2 定时器（TIM1、TIM8..TIM11）的计数时钟。
    pub apb2_timer_hz: u32,
}

/// 由运行期读回的 `RCC_CFGR` 与总线频率换算定时器时钟。
///
/// STM32F4 规则（RM0090 §7.3.3）：APB 预分频为 1 时定时器时钟 = PCLK；否则为 2×PCLK。
/// 当前 PLL 配置（APB1 /4、APB2 /2）→ TIM2..5 时钟 84 MHz；HSI 回退态（APB1 /4 → 4 MHz、
/// APB2 /2 → 8 MHz）→ 定时器时钟 8 MHz / 16 MHz —— 因此驱动必须在运行期读本函数的结果
/// 而不是写死常量。
pub fn timer_clocks() -> TimerClocks {
    let info = info();
    let cfgr = rd(RCC_CFGR);
    let ppre1_div = ((cfgr >> 10) & 0x7) != 0;
    let ppre2_div = ((cfgr >> 13) & 0x7) != 0;
    let apb1_timer_hz = if ppre1_div { info.pclk1_hz * 2 } else { info.pclk1_hz };
    let apb2_timer_hz = if ppre2_div { info.pclk2_hz * 2 } else { info.pclk2_hz };
    TimerClocks {
        apb1_timer_hz,
        apb2_timer_hz,
    }
}
