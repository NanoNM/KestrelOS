//! STM32H743 时钟树（HSI 64 MHz / **HSE 8 MHz → PLL1**）。
//!
//! writer NanoNM（人类）2026年12月25日（初始常量与 400 MHz 方案）；
//! 寄存器序列、回退路径与自测钩子：2026-12-26 补齐。
//!
//! # 板级事实
//!
//! 板载晶振 = **8 MHz HSE**（用户 2026-12-25 更正；早期文档写的 25 MHz 不适用当前板）。
//!
//! # 两个方案（由板级 [`ClockSpec`] 选择）
//!
//! - **64 MHz（默认，已实机验证）**：`HSE 8 MHz → PLL1`：M=1（8 MHz 基准）、
//!   N=32（VCO 256 MHz，wide）、P=4 → SYSCLK 64 MHz；分频器全 /1（CPU/AHB/APB 都 64 MHz）；
//!   **不改** `FLASH_ACR` 与 `PWR` 电压档（目标频率 = 复位默认 HSI 频率）。
//! - **400 MHz（设计目标，尚未实机验证）**：`HSE 8 MHz → PLL1`：M=1、N=100（VCO 800 MHz，
//!   wide VCO 上限 836 MHz）、P=2 → SYSCLK 400 MHz；`D1CPRE=/1`（CPU 400）、`D1HPRE=/2`
//!   （AXI/AHB 200）、`APB1~4 = /2`（各 100 MHz）；需要 `PWR VOS = SCALE1` 与
//!   `FLASH_ACR` 等待周期（下表为保守值：`LATENCY=6`、`WRHIGHFREQ=2`，写后**回读校验**）。
//!   任何回读不符 → 立即回退 HSI 64 MHz（不改半截）。
//!
//! # 失败与回退
//!
//! 每一步都是**有界等待**（`DEFAULT_TIMEOUT_ITERS` 空循环）；晶振不起振 / PLL 不锁定 /
//! 切换超时 / 规格不支持 → 回退 HSI 64 MHz，记录错误码
//! （1=HseTimeout，2=PllTimeout，3=SwitchTimeout，4=UnsupportedSpec）。
//! 64 MHz 与回退后的 HSI 同频，所以 64 MHz 方案的回退对节拍/换算**完全透明**。
//!
//! # 实测结论（2026-12-26，H743 实物）
//!
//! - **64 MHz 方案（HSE 8 MHz → PLL1）实机通过**：`m7h.clock_hse_pll` 通过，DWT 实测
//!   63663 周期/拍（标称 64000，−5‰）；日志 `docs/evidence/h743-release-selftest-20261226-005820.log`。
//! - **400 MHz 方案：两次尝试都因 VOS（PWR 电压档）设置失败而安全回退 HSI 64 MHz。**
//!   - 第 1 次（01:01，日志 `…20261226-010154.log`）：误把 `VOS = 0b11` 当 SCALE1（出自
//!     libopencm3 头里的枚举顺序）。本板读回 `PWR_D3CR = 0x0000_6000`（VOS=0b01）——
//!     按 **ST HAL**（`stm32h7xx_hal_pwr.h`：`SCALE0=0b11`、`SCALE1=0b10`、`SCALE2=0b01`、
//!     `SCALE3=0b00`）这是 **SCALE2**；因此 `0b11` 实际是 SCALE0（H743 上还需 `SYSCFG.ODEN`），
//!     `VOSRDY` 自然不置位。
//!   - 第 2 次：改按 ST HAL 编码写 `SCALE1 = 0b10` 后，**探针 USB 异常**（烧录报 RAM 校验/`SwdDpFault`，
//!     之后 `JtagGetIdcodeError`），**未能上机验证**（NOT VERIFIED）。代码留在 400 MHz 分支里，
//!     默认仍是 64 MHz；待探针恢复后把 `DEFAULT_CLOCK.sysclk_hz` 临时指向 `SYSCLK_PLL400_HZ` 跑一次即可。
//! - 若 400 MHz 仍不通，下一步排查：`SYSCFG_PWRCR.ODEN`（SCALE0 需要）、`PWR_CR3` 供电模式
//!   （本板读回 `0x46`：LDOEN=1、SMCR 相关位也置位）、`FLASH_ACR` 的 `LATENCY/WRHIGHFREQ`
//!   在 SCALE1 + AXI 200 MHz 下的推荐值。

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicU32, AtomicU8, Ordering};

use crate::platform::config::ClockSpec;

/// HSI 内部时钟（复位默认 SYSCLK）。
pub const HSI_HZ: u32 = 64_000_000;

/// HSE 晶振（用户 2026-12-25 确认：8 MHz）。
pub const HSE_HZ: u32 = 8_000_000;

// ---------------------------------------------------------------------------
// 64 MHz 方案（HSE → PLL1，默认；已实机验证）
// ---------------------------------------------------------------------------

/// PLL1 参数（64 MHz 方案）。
pub const PLL_M: u32 = 1;
pub const PLL_N: u32 = 32;
pub const PLL_P: u32 = 4;
/// PLL1 VCO（64 MHz 方案）= 8 MHz / 1 * 32 = 256 MHz。
pub const PLL_VCO_HZ: u32 = HSE_HZ / PLL_M * PLL_N;
/// PLL1 输出（64 MHz 方案）= 256 / 4 = 64 MHz。
pub const SYSCLK_PLL_HZ: u32 = PLL_VCO_HZ / PLL_P;

// ---------------------------------------------------------------------------
// 400 MHz 方案（原始草稿参数：以 HSI 64 MHz 作 PLL 参考；保留以便对照）
// ---------------------------------------------------------------------------
//
// 草稿（`writer NanoNM（人类）2026-12-25 19:09`）的取值：`HSI 64 MHz / M=4 → 16 MHz 基准`、
// `N=50 → VCO 800 MHz`、`P=2 → 400 MHz`，`Q=/4 → 200 MHz`、`R=/4 → 200 MHz`。
// 本模块实现的 400 MHz 方案改用 **HSE 8 MHz**（晶振精度优于内部 RC）作参考：
// `M=1 → 8 MHz 基准`、`N=100 → VCO 800 MHz`（与草稿同一个 VCO）、`P=2 → 400 MHz`。
// 两者输出频率完全相同，只是参考源不同；Q/R 输出暂不启用（将来给外设时钟用）。
pub const HSI_PLL400_M: u32 = 4;
pub const HSI_PLL400_N: u32 = 50;
pub const HSI_PLL400_P: u32 = 2;
pub const HSI_PLL400_Q: u32 = 4;
pub const HSI_PLL400_R: u32 = 4;
/// 分频器（64 MHz 方案）：全部 /1。
pub const D1CPRE_DIV: u32 = 1;
pub const HPRE_DIV: u32 = 1;
pub const PCLK1_PLL_HZ: u32 = SYSCLK_PLL_HZ / HPRE_DIV ;
pub const PCLK2_PLL_HZ: u32 = SYSCLK_PLL_HZ / HPRE_DIV ;

// ---------------------------------------------------------------------------
// 400 MHz 方案（设计目标；回读校验 + 失败回退，**待实机验证**）
// ---------------------------------------------------------------------------

/// 400 MHz 方案的 PLL1 参数：M=1（8 MHz 基准）、N=100（VCO 800 MHz）、P=2 → 400 MHz。
pub const HSE_PLL400_M: u32 = 1;
pub const HSE_PLL400_N: u32 = 100;
pub const HSE_PLL400_P: u32 = 2;
/// 400 MHz 方案的 VCO / SYSCLK。
pub const PLL400_VCO_HZ: u32 = HSE_HZ / HSE_PLL400_M * HSE_PLL400_N; // 800 MHz
pub const SYSCLK_PLL400_HZ: u32 = PLL400_VCO_HZ / HSE_PLL400_P; // 400 MHz
/// 400 MHz 方案的分频：CPU /1（400）、AHB /2（200）、APB1~4 /2（100）。
pub const D1CPRE_DIV_400: u32 = 1;
pub const HPRE_DIV_400: u32 = 2;
pub const PCLK1_PLL400_HZ: u32 = SYSCLK_PLL400_HZ / HPRE_DIV_400 / 2;
pub const PCLK2_PLL400_HZ: u32 = SYSCLK_PLL400_HZ / HPRE_DIV_400 / 2;
/// 400 MHz 方案所需的 Flash 等待周期与 `WRHIGHFREQ`（SCALE1、AXI 200 MHz：保守取 6 / 2）。
pub const FLASH_LATENCY_400MHZ: u32 = 6;
pub const FLASH_WRHIGHFREQ_400MHZ: u32 = 2;
/// 400 MHz 需要的电压档：`SCALE1`（`PWR_D3CR.VOS = 0b11`）。
///
/// 说明：H743 的 VOS 编码是 `0b00`=SCALE0、`0b01`=SCALE3、`0b10`=SCALE2、`0b11`=SCALE1
/// （libopencm3 `stm32/h7/pwr.h`）；SCALE0（可到 480 MHz）在 H743 上是
/// "SCALE1 + `SYSCFG.ODEN`"，本模块用 SCALE1（400 MHz 足够），不动 SYSCFG。
pub const VOS_SCALE_FOR_400MHZ: u32 = VOS_SCALE_1;

/// PLL 方案（由板级 [`ClockSpec`] 推导）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ClockPlan {
    /// 外部晶振频率（0 = 纯 HSI）。
    pub hse_hz: u32,
    /// 目标 SYSCLK。
    pub sysclk_hz: u32,
    pub m: u32,
    pub n: u32,
    pub p: u32,
    /// 是否走「高频」路径：需要写 PWR VOS / FLASH_ACR / 总线分频（64 MHz 不需要）。
    pub high_speed: bool,
}

/// 由板级时钟声明推导 PLL 方案。当前支持：
/// - `hse 8 MHz → 64 MHz`（HSE → PLL1 M=1/N=32/P=4，默认方案；实机验证过）；
/// - `hse 8 MHz → 400 MHz`（HSE → PLL1 M=1/N=100/P=2 + VOS1/Flash 6WS/分频；**待实机验证**）；
/// - `hse 0 → 64 MHz`（纯 HSI，不用 PLL）。
///
/// 其余组合返回 `None`（`spec_supported == false`；运行期走 `UnsupportedSpec` 回退 HSI）。
pub const fn plan_for(spec: &ClockSpec) -> Option<ClockPlan> {
    if spec.hse_hz == HSE_HZ && spec.sysclk_hz == SYSCLK_PLL_HZ {
        Some(ClockPlan {
            hse_hz: HSE_HZ,
            sysclk_hz: SYSCLK_PLL_HZ,
            m: PLL_M,
            n: PLL_N,
            p: PLL_P,
            high_speed: false,
        })
    } else if spec.hse_hz == HSE_HZ && spec.sysclk_hz == SYSCLK_PLL400_HZ {
        Some(ClockPlan {
            hse_hz: HSE_HZ,
            sysclk_hz: SYSCLK_PLL400_HZ,
            m: HSE_PLL400_M,
            n: HSE_PLL400_N,
            p: HSE_PLL400_P,
            high_speed: true,
        })
    } else if spec.hse_hz == 0 && spec.sysclk_hz == HSI_HZ {
        Some(ClockPlan {
            hse_hz: 0,
            sysclk_hz: HSI_HZ,
            m: 0,
            n: 0,
            p: 0,
            high_speed: false,
        })
    } else {
        None
    }
}

/// 该时钟声明是否被本平台支持。
pub const fn spec_supported(spec: &ClockSpec) -> bool {
    plan_for(spec).is_some()
}

// ---------------------------------------------------------------------------
// 寄存器（RM0433 §7；RCC 基址 0x5802_4400）
// ---------------------------------------------------------------------------

const RCC_BASE: u32 = 0x5802_4400;
const RCC_CR: u32 = RCC_BASE + 0x000;
const RCC_CFGR: u32 = RCC_BASE + 0x010;
const RCC_D1CFGR: u32 = RCC_BASE + 0x018;
const RCC_D2CFGR: u32 = RCC_BASE + 0x01C;
const RCC_D3CFGR: u32 = RCC_BASE + 0x020;
const RCC_PLLCKSELR: u32 = RCC_BASE + 0x028;
const RCC_PLLCFGR: u32 = RCC_BASE + 0x02C;
const RCC_PLL1DIVR: u32 = RCC_BASE + 0x030;

// 适配H7的时钟
const RCC_D2CCIP2R: u32 = RCC_BASE + 0x054;
const RCC_D3CCIPR: u32 = RCC_BASE + 0x058;

const I2C123SEL_SHIFT: u32 = 12;
const I2C4SEL_SHIFT: u32 = 20; // D3CCIPR.I2C4SEL[21:20]
const I2C_SEL_MASK: u32 = 0b11;

const I2C_KERNEL_HSI_HZ: u32 = HSI_HZ;


/// PWR（D3 域控制寄存器：VOS 所在；`PWR_BASE + 0x18`，见 libopencm3 `stm32/h7/pwr.h`）。
const PWR_BASE: u32 = 0x5802_4800;
const PWR_D3CR: u32 = PWR_BASE + 0x018;
/// `PWR_D3CR.VOS`（bits 15:14）与 `VOSRDY`（bit 13）。
///
/// 编码（H743）：`0b00`=SCALE0、`0b01`=SCALE3、`0b10`=SCALE2、`0b11`=SCALE1。
/// 400 MHz 需要 SCALE1（`0b11`）或 SCALE0（`0b00`；H743 上 SCALE0 = SCALE1 + SYSCFG.ODEN）。
const D3CR_VOS_SHIFT: u32 = 14;
const D3CR_VOS_MASK: u32 = 0b11 << D3CR_VOS_SHIFT;
const D3CR_VOSRDY: u32 = 1 << 13;
/// `PWR_CSR1`（0x5802_4804）：`ACTVOS`（bits 15:14）与 `ACTVOSRDY`（bit 13）。
const PWR_CSR1: u32 = PWR_BASE + 0x004;
/// VOS 编码：SCALE0（最高档，480 MHz）/ SCALE1（400 MHz）。
// pub const VOS_SCALE_0: u32 = 0b00; : TODO GPT给出建议 VOS0 不是通过 VOS 字段直接选择，而是在 VOS1 基础上通过 SYSCFG_PWRCR.ODEN 激活
pub const VOS_SCALE_1: u32 = 0b11;

/// FLASH（AXI 接口 `FLASH_ACR`：LATENCY bits 3:0、WRHIGHFREQ bits 5:4）。
const FLASH_ACR: u32 = 0x5200_2000;
const ACR_LATENCY_MASK: u32 = 0xF;
const ACR_WRHIGHFREQ_SHIFT: u32 = 4;
/// `FLASH_ACR.PRFTEN`（bit8）：Flash 预取（64 位取指流水）。复位默认关。
const ACR_PRFTEN: u32 = 1 << 8;

/// RT-02（取指配置）：打开 `FLASH_ACR.PRFTEN`（预取），**不改**等待周期与电压档。
///
/// 返回回读结果（`true` = 预取已生效）。
///
/// 为什么这是安全的：预取只是让 Flash 接口提前把下一条 64 位取指读进来，不改变任何可见状态；
/// 等待周期（`LATENCY`）的调整涉及 VOS/时钟树，属于 RT-02.7 的工作，**不在这里动**。
/// 64 MHz、`LATENCY=7`（复位默认）下，取指是节拍路径的主要瓶颈之一：内核代码在 Flash 上，
/// 每条指令都要吃等待周期；预取 + I-Cache（见 `cache::enable_icache_only`）之后才不受此限。
pub fn enable_flash_prefetch() -> bool {
    let acr = rd(FLASH_ACR);
    if acr & ACR_PRFTEN == 0 {
        wr(FLASH_ACR, acr | ACR_PRFTEN);
    }
    rd(FLASH_ACR) & ACR_PRFTEN != 0
}

/// 读回 `FLASH_ACR`（诊断/验收用）。
pub fn flash_acr() -> u32 {
    rd(FLASH_ACR)
}

// ---------------------------------------------------------------------------
// RT-02.4：64 MHz 下的 Flash 取指参数（`FLASH_ACR` 的 LATENCY / WRHIGHFREQ / PRFTEN）
// ---------------------------------------------------------------------------
//
// # 为什么这是"实时性优化"而不是"换个时钟"
//
// 复位默认 `FLASH_ACR = 0x0000_0037`：`LATENCY = 7` 个等待周期、`WRHIGHFREQ = 3`
// （对应 AXI > 185 MHz 的一档）、预取关闭。这组值是**为了 400 MHz 预留的**，而本板实际运行在
// `HCLK = 64 MHz`、`VOS = SCALE3` —— 于是**每一条从 Flash 取来的指令都在等 7 个周期**，
// 内核里所有代码（SysTick、PendSV、临界区、`ldrex/strex` 前后的指令流）统统按 8 倍慢速取指。
//
// 这解释了 RT-02 之前的两个"反直觉"结论：
// - 打开 **I-Cache 没有收益**：Cache 行本身仍要按 7 个等待周期从 Flash 取（一次故障填行要
//   等 8×行字数），热路径没有被"提前"喂饱；
// - 打开 **D-Cache 只有 −12%**：指令取指这条主干成本没有变化。
//
// # 取值依据（RM0433 §4.3.8「Flash latency requirements」）
//
// - `VOS = SCALE3`（复位默认，`PWR_D3CR.VOS = 0b01`）时：`HCLK ≤ 45 MHz → LATENCY = 1`、
//   `45 < HCLK ≤ 70 MHz → LATENCY = 2`；本板 `HCLK = 64 MHz` → **2**（取 2 已是表上要求的最小
//   合法值，不需要更高）；
// - `WRHIGHFREQ`：`AXI ≤ 90 MHz → 1`（复位默认 3 是 >185 MHz 那一档，只影响写/擦，不影响读，
//   但也没有理由留着）；
// - `PRFTEN = 1`：打开 128 位取指流水，与上面的等待周期配合才有效。
//
// # 安全性
//
// 等待周期只允许"不低于表上要求"，这里取下限值（2）而不是更激进的值；写后**回读校验**。
// 拿不到期望值时返回 `false` 且不改其它寄存器（调用方只记录诊断，不因此停机）。
// 实机验证：全部自测（含 119 项 `m1-selftest` + soak）在改后照旧通过，且节拍/关中断指标下降
// 见 `docs/architecture/rt-02-optimization.md`。

/// `HCLK = 64 MHz`、`VOS = SCALE3` 下的 Flash 等待周期（RM0433：45 < HCLK ≤ 70 → 2）。
pub const FLASH_LATENCY_64MHZ: u32 = 2;
/// `AXI = 64 MHz` 下的 `WRHIGHFREQ`（`AXI ≤ 90 MHz` 档）。
pub const FLASH_WRHIGHFREQ_64MHZ: u32 = 1;

/// 按 64 MHz 的实际频率重设 `FLASH_ACR`（LATENCY / WRHIGHFREQ / PRFTEN），返回是否已生效。
///
/// 必须在时钟树稳定在 64 MHz 之后、且不高于该频率时调用（本仓库只在 `h743-flash-tune`
/// feature 打开、且时钟方案为 64 MHz 非高频路径时调用）。
pub fn tune_flash_for_64mhz() -> bool {
    let acr = rd(FLASH_ACR);
    let want = (acr & !(ACR_LATENCY_MASK | (0x3 << ACR_WRHIGHFREQ_SHIFT)))
        | (FLASH_LATENCY_64MHZ & ACR_LATENCY_MASK)
        | ((FLASH_WRHIGHFREQ_64MHZ & 0x3) << ACR_WRHIGHFREQ_SHIFT)
        | ACR_PRFTEN;
    if want != acr {
        wr(FLASH_ACR, want);
    }
    // SAFETY: 屏障指令无内存副作用：保证新的等待周期对后续取指立刻生效。
    unsafe { core::arch::asm!("dsb", "isb", options(nostack, preserves_flags)) };
    let got = rd(FLASH_ACR);
    crate::kprintln!(
        "  [diag] h7_flash_64mhz acr_before={:#010x} want={:#010x} acr_after={:#010x}",
        acr,
        want,
        got
    );
    (got & ACR_LATENCY_MASK) == FLASH_LATENCY_64MHZ
        && ((got >> ACR_WRHIGHFREQ_SHIFT) & 0x3) == FLASH_WRHIGHFREQ_64MHZ
        && got & ACR_PRFTEN != 0
}

const CR_HSION: u32 = 1 << 0;
const CR_HSIRDY: u32 = 1 << 2;
const CR_HSEON: u32 = 1 << 16;
const CR_HSERDY: u32 = 1 << 17;
const CR_PLL1ON: u32 = 1 << 24;
const CR_PLL1RDY: u32 = 1 << 25;

/// `RCC_CFGR.SW` 写入值：HSI。
const SW_HSI: u32 = 0;
/// `RCC_CFGR.SW` 写入值：PLL1（H7 的 SW/SWS 都是 3 位：bits 2:0 / 5:3）。
const SW_PLL1: u32 = 3;

/// `PLLCKSELR.PLLSRC` 取值（bits 1:0）：HSI / HSE。
const PLLSRC_HSI: u32 = 0;
const PLLSRC_HSE: u32 = 2;
/// `PLLCFGR.PLL1RGE`（bits 3:2）：8–16 MHz 基准（8 MHz / DIVM1=1）。
const PLLRGE_8_16MHZ: u32 = 3;
/// `PLLCFGR.DIVP1EN`（bit 16）。
const PLLCFGR_DIVP1EN: u32 = 1 << 16;

/// 默认等待上限（空循环次数；64 MHz 下 8 MHz 晶振起振典型 < 2 ms）。
pub const DEFAULT_TIMEOUT_ITERS: u32 = 400_000;

/// 时钟源（运行期读数）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClockSource {
    /// 复位默认 HSI 64 MHz（未 `init`，或板级声明就是纯 HSI）。
    Hsi,
    /// HSE → PLL1（64 MHz 或 400 MHz，正常路径）。
    HsePll,
    /// HSE/PLL/高频路径失败 → 回退 HSI 64 MHz。
    HsiFallback,
}

/// 时钟树初始化失败原因（每一种都意味着已回退 HSI 64 MHz）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClockError {
    /// `HSERDY` 超时（晶振未起振/未焊/频率不符）。
    HseTimeout,
    /// `PLL1RDY` 超时。
    PllTimeout,
    /// `SWS` 超时未切到 PLL1。
    SwitchTimeout,
    /// 板级 `ClockSpec` 不合法或本平台不支持（已回退 HSI）。
    UnsupportedSpec,
    /// 高频路径的前置条件不满足（VOS 回读不符 / FLASH_ACR 回读不符）。
    HighSpeedSetupFailed,
}

/// 运行期时钟树读数（CPU / AHB / APB）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ClockInfo {
    pub source: ClockSource,
    pub sysclk_hz: u32,
    pub cpu_hz: u32,
    pub hclk_hz: u32,
    pub pclk1_hz: u32,
    pub pclk2_hz: u32,
    pub pclk4_hz: u32,
}

/// 诊断用寄存器快照（自测断言用）。
#[derive(Clone, Copy)]
pub struct Registers {
    pub cr: u32,
    pub cfgr: u32,
    pub pllckselr: u32,
    pub pllcfgr: u32,
    pub pll1divr: u32,
    pub d1cfgr: u32,
    pub d2cfgr: u32,
    pub d3cfgr: u32,
    pub flash_acr: u32,
    pub pwr_d3cr: u32,
}

static SYSCLK_HZ: AtomicU32 = AtomicU32::new(HSI_HZ);
static SOURCE: AtomicU8 = AtomicU8::new(0);
static LAST_ERROR: AtomicU8 = AtomicU8::new(0);

#[inline]
fn rd(addr: u32) -> u32 {
    // SAFETY: RCC/PWR/FLASH 寄存器为固定内存映射地址，读写只影响时钟/电压配置。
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

/// `RCC_CFGR.SWS`（bits 5:3）是否等于 `want`。
fn sws_is(want: u32, timeout: u32) -> bool {
    let mut n = timeout;
    loop {
        if (rd(RCC_CFGR) >> 3) & 0x7 == want {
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

/// 最近一次初始化失败的错误码（0 = 无；1..5 对应 [`ClockError`]）。
#[inline]
pub fn last_error_code() -> u8 {
    LAST_ERROR.load(Ordering::Acquire)
}

/// 诊断：直接读硬件寄存器。
pub fn registers() -> Registers {
    Registers {
        cr: rd(RCC_CR),
        cfgr: rd(RCC_CFGR),
        pllckselr: rd(RCC_PLLCKSELR),
        pllcfgr: rd(RCC_PLLCFGR),
        pll1divr: rd(RCC_PLL1DIVR),
        d1cfgr: rd(RCC_D1CFGR),
        d2cfgr: rd(RCC_D2CFGR),
        d3cfgr: rd(RCC_D3CFGR),
        flash_acr: rd(FLASH_ACR),
        pwr_d3cr: rd(PWR_D3CR),
    }
}

/// H7 的分频编码：`0` = /1，`8..=15` = 2/4/8/16/64/128/256/512。
fn domain_presc(code: u32) -> u32 {
    match code & 0xF {
        0 => 1,
        8 => 2,
        9 => 4,
        10 => 8,
        11 => 16,
        12 => 64,
        13 => 128,
        14 => 256,
        _ => 512,
    }
}

/// APB 分频编码：`0` = /1，`4..=7` = 2/4/8/16。
fn apb_presc(code: u32) -> u32 {
    match code & 0x7 {
        0 => 1,
        4 => 2,
        5 => 4,
        6 => 8,
        _ => 16,
    }
}

/// 读回寄存器计算各总线频率（运行时读数，不是查常量表）。
pub fn info() -> ClockInfo {
    let d1 = rd(RCC_D1CFGR);
    let d2 = rd(RCC_D2CFGR);
    let d3 = rd(RCC_D3CFGR);

    let sys = sysclk_hz();
    let cpu = sys / domain_presc((d1 >> 8) & 0xF);
    let hclk = cpu / domain_presc(d1 & 0xF);

    ClockInfo {
        source: source(),
        sysclk_hz: sys,
        cpu_hz: cpu,
        hclk_hz: hclk,
        pclk1_hz: hclk / apb_presc((d2 >> 4) & 0x7),
        pclk2_hz: hclk / apb_presc((d2 >> 8) & 0x7),
        pclk4_hz: hclk / apb_presc((d3 >> 4) & 0x7),
    }
}

/// APB1/APB2 定时器计数时钟（RM0433 §8.5：APB 预分频 ≠ 1 时定时器时钟 = 2×PCLK）。
///
/// 运行时读 `D2CFGR` 的 APB1/APB2 预分频位与 `info()` 的 PCLK 值换算，不查常量表。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TimerClocks {
    /// APB1 定时器计数时钟（TIM2..TIM7、TIM12..TIM14）。
    pub apb1_timer_hz: u32,
    /// APB2 定时器计数时钟（TIM1/TIM8/TIM15..17）。
    pub apb2_timer_hz: u32,
}

/// 读回 APB1/APB2 定时器计数时钟。
pub fn timer_clocks() -> TimerClocks {
    let d2 = rd(RCC_D2CFGR);
    let info = info();
    let p1 = apb_presc((d2 >> 4) & 0x7);
    let p2 = apb_presc((d2 >> 8) & 0x7);
    TimerClocks {
        apb1_timer_hz: if p1 == 1 {
            info.pclk1_hz
        } else {
            info.pclk1_hz * 2
        },
        apb2_timer_hz: if p2 == 1 {
            info.pclk2_hz
        } else {
            info.pclk2_hz * 2
        },
    }
}

/// I2C 外设实例。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum I2cClockInstance {    I2c1,
    I2c2,
    I2c3,
    I2c4,
}

impl I2cClockInstance {
    /// 序号 1..=4（`I2C123SEL` 对 1/2/3 共用；4 走 `I2C4SEL`）。
    pub fn index(self) -> u8 {
        match self {
            I2cClockInstance::I2c1 => 1,
            I2cClockInstance::I2c2 => 2,
            I2cClockInstance::I2c3 => 3,
            I2cClockInstance::I2c4 => 4,
        }
    }
}

/// 获取 I2C 内核时钟频率。
///
/// PLL3_R 和 CSI 暂未纳入本模块的时钟配置，无法确认频率时返回 None。
pub fn i2c_kernel_hz(inst: I2cClockInstance) -> Option<u32> {
    let (reg, shift, pclk) = match inst {
        I2cClockInstance::I2c1
        | I2cClockInstance::I2c2
        | I2cClockInstance::I2c3 => {
            (RCC_D2CCIP2R, I2C123SEL_SHIFT, info().pclk1_hz)
        }
        I2cClockInstance::I2c4 => {
            (RCC_D3CCIPR, I2C4SEL_SHIFT, info().pclk4_hz)
        }
    };

    let selection = (rd(reg) >> shift) & I2C_SEL_MASK;

    match selection {
        0b00 => Some(pclk),
        0b01 => None, // PLL3_R：尚未配置
        0b10 => Some(I2C_KERNEL_HSI_HZ),
        0b11 => None, // CSI：尚未配置
        _ => None,
    }
}

/// 把当前运行的时钟切回 HSI（回退 / 重配 PLL 的前置步骤）：`SW=HSI` → 等 `SWS` →
/// 关 PLL1 → 关 HSE → 分频恢复 /1 → 记账 `HsiFallback`。
///
/// **不动** `FLASH_ACR` 的等待周期（保留更保守的设置是安全的）与 `PWR` 电压档。
pub fn enter_hsi_fallback() {
    if (rd(RCC_CFGR) >> 3) & 0x7 != SW_HSI {
        let cfgr = rd(RCC_CFGR);
        wr(RCC_CFGR, (cfgr & !0x7) | SW_HSI);
        let _ = sws_is(SW_HSI, DEFAULT_TIMEOUT_ITERS);
    }
    let cr = rd(RCC_CR);
    if cr & CR_PLL1ON != 0 {
        wr(RCC_CR, cr & !CR_PLL1ON);
        let _ = wait_clear(RCC_CR, CR_PLL1RDY, DEFAULT_TIMEOUT_ITERS);
    }
    let cr = rd(RCC_CR);
    if cr & CR_HSEON != 0 {
        wr(RCC_CR, cr & !CR_HSEON);
        let _ = wait_clear(RCC_CR, CR_HSERDY, DEFAULT_TIMEOUT_ITERS);
    }
    // 分频器恢复 /1（CPU/AHB/APB 都 = HSI 64 MHz；与复位默认一致）。
    wr(RCC_D1CFGR, 0);
    wr(RCC_D2CFGR, 0);
    wr(RCC_D3CFGR, 0);
    SYSCLK_HZ.store(HSI_HZ, Ordering::Release);
    SOURCE.store(source_code(ClockSource::HsiFallback), Ordering::Release);
}

/// 高频路径的前置条件：PWR 电压档（SCALE1）+ Flash 等待周期。全部**写后回读**；
/// 任一不符返回 `false`（调用方据此回退，不带着半个配置继续升频）。
fn setup_high_speed() -> bool {
    // 1) 电压档：400 MHz 需要 SCALE1（`0b10`）。写后等 `VOSRDY` 并回读校验；
    //    不成功立即返回 false（调用方回退，绝不带着半个配置升频）。
    let d3cr0 = rd(PWR_D3CR);
    let vos0 = (d3cr0 & D3CR_VOS_MASK) >> D3CR_VOS_SHIFT;
    
    if vos0 != VOS_SCALE_1 {
        wr(
            PWR_D3CR,
            (d3cr0 & !D3CR_VOS_MASK) | (VOS_SCALE_1 << D3CR_VOS_SHIFT),
        );
    }

    if !wait_set(PWR_D3CR, D3CR_VOSRDY, DEFAULT_TIMEOUT_ITERS) {
        return false;
    }

    let d3cr1 = rd(PWR_D3CR);

    if (d3cr1 & D3CR_VOS_MASK) >> D3CR_VOS_SHIFT != VOS_SCALE_1 {
        return false;
    }

    let d3cr1 = rd(PWR_D3CR);
    crate::kprintln!(
        "  [diag] h7_vos d3cr_before={:#010x}(vos={}) d3cr_after={:#010x}(vos={}) vosrdy={}",
        d3cr0,
        vos0,
        d3cr1,
        (d3cr1 & D3CR_VOS_MASK) >> D3CR_VOS_SHIFT,
        d3cr1 & D3CR_VOSRDY != 0
    );
    if vos0 != VOS_SCALE_1 && (d3cr1 & D3CR_VOS_MASK) >> D3CR_VOS_SHIFT != VOS_SCALE_1 {
        return false;
    }

    // 2) Flash 等待周期 + WRHIGHFREQ（**先加等待周期再升频**；回读校验）。
    let acr = rd(FLASH_ACR);
    let want = (acr & !(ACR_LATENCY_MASK | (0x3 << ACR_WRHIGHFREQ_SHIFT)))
        | (FLASH_LATENCY_400MHZ & ACR_LATENCY_MASK)
        | ((FLASH_WRHIGHFREQ_400MHZ & 0x3) << ACR_WRHIGHFREQ_SHIFT);
    if want != acr {
        wr(FLASH_ACR, want);
    }
    let got = rd(FLASH_ACR);
    crate::kprintln!(
        "  [diag] h7_flash_setup acr_before={:#010x} want={:#010x} acr_after={:#010x}",
        acr,
        want,
        got
    );
    (got & ACR_LATENCY_MASK) == (FLASH_LATENCY_400MHZ & ACR_LATENCY_MASK)
        && ((got >> ACR_WRHIGHFREQ_SHIFT) & 0x3) == FLASH_WRHIGHFREQ_400MHZ
}

/// 写总线分频器（`D1CPRE/HPRE/APB1..4`）。`high_speed` 时按 400 MHz 分频表，否则全 /1。
fn setup_prescalers(high_speed: bool) {
    if high_speed {
        // D1CFGR: D1CPRE=/1(0)<<8、D1PPRE=/2(4)<<4、D1HPRE=/2(8)。
        wr(RCC_D1CFGR, (0 << 8) | (0b100 << 4) | 0b1000);
        // D2CFGR: D2PPRE2=/2(4)<<8、D2PPRE1=/2(4)<<4。
        wr(RCC_D2CFGR, (0b100 << 8) | (0b100 << 4));
        // D3CFGR: D3PPRE=/2(4)<<4。
        wr(RCC_D3CFGR, 0b100 << 4);
    } else {
        wr(RCC_D1CFGR, 0);
        wr(RCC_D2CFGR, 0);
        wr(RCC_D3CFGR, 0);
    }
}

/// 用默认超时初始化时钟树（按板级 [`ClockSpec`]）。
pub fn init(spec: &ClockSpec) -> Result<ClockInfo, ClockError> {
    init_with_timeout(spec, DEFAULT_TIMEOUT_ITERS)
}

/// 带超时的时钟树初始化；任何一步失败都回退 HSI 64 MHz 并返回对应错误。
pub fn init_with_timeout(spec: &ClockSpec, timeout: u32) -> Result<ClockInfo, ClockError> {
    // 0) 先按板级声明推导方案；非法/不支持 → 直接回退并报错（不在寄存器上乱试）。
    let plan = match spec.validate() {
        Ok(()) => plan_for(spec),
        Err(_) => None,
    };
    let Some(plan) = plan else {
        enter_hsi_fallback();
        LAST_ERROR.store(4, Ordering::Release);
        return Err(ClockError::UnsupportedSpec);
    };

    // 1) 若在 PLL1 上：先切回 HSI，再关 PLL1（改 PLL 寄存器的硬性前提）。
    if (rd(RCC_CFGR) >> 3) & 0x7 != SW_HSI {
        let cfgr = rd(RCC_CFGR);
        wr(RCC_CFGR, (cfgr & !0x7) | SW_HSI);
        let _ = sws_is(SW_HSI, DEFAULT_TIMEOUT_ITERS);
    }
    let cr = rd(RCC_CR);
    if cr & CR_PLL1ON != 0 {
        wr(RCC_CR, cr & !CR_PLL1ON);
        let _ = wait_clear(RCC_CR, CR_PLL1RDY, DEFAULT_TIMEOUT_ITERS);
    }
    // 确保 HSI 开且就绪（复位默认已开）。
    let cr = rd(RCC_CR);
    if cr & CR_HSION == 0 {
        wr(RCC_CR, cr | CR_HSION);
        let _ = wait_set(RCC_CR, CR_HSIRDY, DEFAULT_TIMEOUT_ITERS);
    }

    // 1.5) 纯 HSI 方案（板级声明 hse_hz = 0）：不碰 HSE/PLL。
    if plan.hse_hz == 0 {
        setup_prescalers(false);
        SYSCLK_HZ.store(HSI_HZ, Ordering::Release);
        SOURCE.store(source_code(ClockSource::Hsi), Ordering::Release);
        LAST_ERROR.store(0, Ordering::Release);
        return Ok(info());
    }

    // 1.75) 高频方案的**前置条件**：VOS + Flash 等待周期（在升频之前；回读校验）。
    if plan.high_speed && !setup_high_speed() {
        crate::kprintln!(
            "  [diag] h7_high_speed_failed acr={:#010x} d3cr={:#010x}",
            rd(FLASH_ACR),
            rd(PWR_D3CR)
        );
        enter_hsi_fallback();
        LAST_ERROR.store(5, Ordering::Release);
        return Err(ClockError::HighSpeedSetupFailed);
    }

    // 2) 开 HSE 等 HSERDY（**有界**等待）。
    let cr = rd(RCC_CR);
    if cr & CR_HSEON == 0 {
        wr(RCC_CR, cr | CR_HSEON);
    }
    if !wait_set(RCC_CR, CR_HSERDY, timeout) {
        enter_hsi_fallback();
        LAST_ERROR.store(1, Ordering::Release);
        return Err(ClockError::HseTimeout);
    }

    // 3) PLL 输入选择 + DIVM1（PLLSRC = HSE；DIVM1 在 bits 9:4）。
    let pllckselr = ((plan.m & 0x3F) << 4) | PLLSRC_HSE;
    wr(RCC_PLLCKSELR, pllckselr);

    // 4) PLLCFGR：PLL1RGE = 8–16 MHz（参考 8 MHz）、wide VCO、DIVP1EN=1、FRACN 关闭。
    wr(RCC_PLLCFGR, (PLLRGE_8_16MHZ << 2) | PLLCFGR_DIVP1EN);

    // 5) PLL1DIVR：DIVN1 = N-1（bits 8:0）、DIVP1 = P-1（bits 15:9）；
    //    DIVQ1/DIVR1 未使能（写 1 → 除数 2，保持寄存器值合法）。
    let pll1divr = ((plan.n - 1) & 0x1FF)
        | (((plan.p - 1) & 0x7F) << 9)
        | (1 << 16)
        | (1 << 24);
    wr(RCC_PLL1DIVR, pll1divr);

    // 6) 开 PLL1 等 PLL1RDY（有界）。
    let cr = rd(RCC_CR);
    wr(RCC_CR, cr | CR_PLL1ON);
    if !wait_set(RCC_CR, CR_PLL1RDY, timeout) {
        enter_hsi_fallback();
        LAST_ERROR.store(2, Ordering::Release);
        return Err(ClockError::PllTimeout);
    }

    // 7) 总线分频器（在切换 **之前** 写好；64 MHz 方案 = 全 /1）。
    setup_prescalers(plan.high_speed);

    // 8) CFGR：SW = PLL1（bits 2:0），等 SWS = PLL1（bits 5:3）。
    let cfgr = rd(RCC_CFGR);
    wr(RCC_CFGR, (cfgr & !0x7) | SW_PLL1);
    if !sws_is(SW_PLL1, timeout) {
        enter_hsi_fallback();
        LAST_ERROR.store(3, Ordering::Release);
        return Err(ClockError::SwitchTimeout);
    }

    SYSCLK_HZ.store(plan.sysclk_hz, Ordering::Release);
    SOURCE.store(source_code(ClockSource::HsePll), Ordering::Release);
    LAST_ERROR.store(0, Ordering::Release);
    Ok(info())
}

/// 自检注入点：退回 HSI 并关闭 HSE，然后以 **0 超时**跑给定声明 —— 必须识别为
/// `HseTimeout` 并停留在 `HsiFallback`（验证回退路径本身）。调用方随后应再 `init` 恢复。
pub fn selftest_fallback_probe(spec: &ClockSpec) -> bool {
    enter_hsi_fallback();
    let r = init_with_timeout(spec, 0);
    r == Err(ClockError::HseTimeout)
        && source() == ClockSource::HsiFallback
        && sysclk_hz() == HSI_HZ
        && last_error_code() == 1
}
