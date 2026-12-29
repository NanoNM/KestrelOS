//! STM32H743IIT6 平台适配 —— 第一个**真实芯片**平台（走 J-Link / probe-rs 烧录与 SWD 读回）。
//!
//! # 硬件事实（来自实机 SWD 读取，不是假设）
//!
//! - 芯片：STM32H743IIT6（`DBGMCU_IDCODE @0x5C001000 = 0x20036450` → DEV_ID `0x450`）；
//! - Cortex-M7（ARMv7E-M，带双精度 FPU 与 16 区域 MPU —— 本端口编译目标是不带 FPU 的
//!   `thumbv7em-none-eabi`，代码里不使用浮点）；
//! - 时钟（2026-12-25 适配；用户确认板载晶振 = **8 MHz HSE**）：SYSCLK 从复位默认的
//!   HSI 64 MHz 切到 **HSE 8 MHz → PLL1 → 64 MHz**（M=1/N=32/P=4，wide VCO 256 MHz）；
//!   失败时有界回退 HSI 64 MHz（同频率 → 节拍不变）。见 [`clock`]。**仍未做**：更高频率
//!   （400/480 MHz 需要改 PWR 电压档 VOS + Flash 等待周期 + AXI/APB 分频）、Cache、HAL
//!   适配器、Board（`--app` 仍拒绝）；细节见 `docs/stm32h743-port-log.md`。
//! - 板载 LED：接在 **PC13**、低电平点亮（用户声明，2026-12-19 实机验证）；
//!   平台只提供"PC13 → GPIOC 寄存器地址"的映射（[`resolve`]），点亮动作在 `user/led.rs`；
//! - 调试/日志：板上没有板载 USB 串口，控制台后端选用 **SEGGER RTT**（J-Link/probe-rs
//!   通过 SWD 读 RAM 中的 RTT 环形缓冲）。协议实现在独立的 `crate::rtt` 模块里；
//!   平台只保存这个**抽象选择** [`CONSOLE`]。
//!
//! # 与 QEMU 平台的区别
//!
//! | 项 | QEMU mps2-an386 | STM32H743 实机 |
//! | --- | --- | --- |
//! | Flash 地址 | `0x0000_0000` | `0x0800_0000`（见 `link/stm32h743/memory.x`） |
//! | RAM | `0x2000_0000` 4 MiB | `0x2000_0000` **DTCM 128 KiB**（不接 DMA） |
//! | 控制台 | ARM 半主机 | RTT（无半主机） |
//! | 宿主参考时钟 | `SYS_ELAPSED` 半主机 | **无** → M2 计时自检显式跳过 |
//! | 节拍 | 200 Hz（QEMU 1 kHz 会合并） | **1000 Hz**（真机无合并问题，但本端口尚未做精度实测） |
//! | MPU | 8 区域 | 16 区域（`MPU_TYPE` 由代码运行时读取） |

use cortex_m::peripheral::Peripherals;

use crate::arch::armv7m;
use crate::kernel::time;
use crate::text;

/// H743 时钟树（HSE 8 MHz → PLL1 → 64 MHz，含 HSI 回退）。
pub mod clock;

/// H743 外设时钟门控（RCC `*ENR` / `*RSTR`）。
pub mod rcc;

/// H743 GPIO 引脚配置（AF / 开漏 / 上拉 / 速度）。
pub mod gpio;

/// H743 引脚复用（AF）表（I2C + USART/UART）。
pub mod pinmux;

/// H743 I2C（I2C v2 外设）—— 阶段一：初始化 + 时序 + 回读校验。
pub mod i2c;

/// H743 USART/UART（USART v2 外设）—— 轮询 8N1/可配帧（**未实机验证**）。
pub mod uart;

/// H743 SPI（SPI v2 外设）—— 主机轮询全双工（**未实机验证**）。
pub mod spi;

/// H743 定时器（TIM2..TIM5）—— 1 µs 时基（**未实机验证**）。
pub mod timer;

/// H743 EXTI（外部中断线 0..15）—— 边沿/屏蔽/挂起/软件触发（**未实机验证**）。
pub mod exti;
/// RTC（BCD 日历，LSI/LSE 时钟；**未实机验证**）。
pub mod rtc;

/// H743 独立看门狗（IWDG1）与复位原因（**未实机验证**）。
pub mod iwdg;

/// H743 DMA（DMA1/DMA2 stream + DMAMUX1 请求路由，内存到内存子集，**未实机验证**）。
pub mod dma;

/// H743 ADC1（H7 新 ADC，单次/连续转换，**未实机验证**）。
pub mod adc;

/// Cortex-M7 Cache 控制与 DMA 一致性维护（M1-1：clean/invalidate、对齐、DMA 可达性）。
pub mod cache;

/// 复位后的 SYSCLK 频率：HSI = 64 MHz（STM32H743 内部 RC 振荡器，固定频率）。
/// 切到 HSE→PLL1 后目标频率仍为 64 MHz（见 [`clock`]），因此该常量继续可用。
pub const CORE_CLOCK_HZ: u32 = 64_000_000;

/// 当前实际核心时钟（Hz）：时钟树初始化后返回**实测/配置后的** SYSCLK（HSI 64 MHz 或
/// HSE→PLL1 64 MHz；回退时也是 64 MHz）。
#[inline]
pub fn core_clock_hz() -> u32 {
    clock::sysclk_hz()
}

/// 代码所在 Flash 的基址（自测给非特权任务开"只读可执行"MPU 区域用）。
pub const FLASH_MPU_BASE: usize = 0x0800_0000;
/// 覆盖代码区的 MPU 区域大小（4 MiB，按 2 的幂对齐；实际 Flash 1024 KiB）。
pub const FLASH_MPU_BYTES: usize = 4 * 1024 * 1024;

/// 系统节拍频率：1 kHz（真实芯片没有 QEMU 的 1 kHz 合并问题；切换/中断延迟未实测）。
pub const TARGET_TICK_HZ: u32 = 1_000;

/// 控制台后端：本平台选 SEGGER RTT（纯抽象选择；实现见 `crate::rtt`）。
pub const CONSOLE: crate::platform::ConsoleBackend = crate::platform::ConsoleBackend::Rtt;

/// CPU 周期计数器（DWT `CYCCNT`）：供实时性实测（把代码段/唤醒延迟换算成周期与时间）。
/// 由 [`init`] 启动；读回值 32 位自然回绕，用 `wrapping_sub` 求差。
pub fn cycles() -> Option<u32> {
    Some(crate::arch::armv7m::cpu::cycles())
}

/// SysTick 重装值（`CORE_CLOCK_HZ / TARGET_TICK_HZ - 1`），编译期校验范围。
pub const fn reload_value() -> u32 {
    assert!(CORE_CLOCK_HZ >= TARGET_TICK_HZ, "{}", text::ASSERT_CLOCK_TOO_LOW);
    let reload = CORE_CLOCK_HZ / TARGET_TICK_HZ - 1;
    assert!(reload <= 0x00FF_FFFF, "{}", text::ASSERT_RELOAD_TOO_BIG);
    assert!(reload >= 1, "{}", text::ASSERT_RELOAD_MIN);
    reload
}

// ---------------------------------------------------------------------------
// 引脚标号 → GPIO 寄存器地址（只有映射表，没有任何"点灯"策略）
// ---------------------------------------------------------------------------

/// GPIOA 基址；同一 AHB4 总线上各端口相隔 0x400。
const GPIO_BASE: u32 = 0x5802_0000;
/// 相邻 GPIO 端口的地址间隔。
const GPIO_STRIDE: u32 = 0x400;
/// RCC_AHB4ENR（`RCC_BASE = 0x5802_4400`，偏移 0xE0）。
const RCC_AHB4ENR: u32 = 0x5802_44E0;
/// STM32H743 上 GPIOA…GPIOK 共 11 个端口（`AHB4ENR` 的 bit0..bit10 依次是 GPIOxEN）。
const PORT_COUNT: usize = 11;

/// 把抽象引脚标号翻译成 STM32H743 的 GPIO 寄存器地址。
///
/// 硬件事实（参考手册 memory map / RCC 寄存器）：
/// - `GPIOx` 基址 = `0x5802_0000 + index*0x400`（A=0x58020000、B=0x58020400、C=0x58020800…）；
/// - 偏移：MODER +0x00、OTYPER +0x04、PUPDR +0x0C、IDR +0x10、ODR +0x14、BSRR +0x18；
/// - 端口时钟位：`RCC_AHB4ENR` 的 bit(index)（GPIOAEN=bit0 … GPIOKEN=bit10）。
///
/// **本函数不做任何策略判断**：用哪根脚、配成什么模式、初始电平高低，全部由
/// 用户代码（例：`user/led.rs` 里声明的 `PC13`）决定。
pub fn resolve(pin: crate::platform::Pin) -> Option<crate::platform::PinMap> {
    let index = pin.port.index();
    if index >= PORT_COUNT || pin.number > 15 {
        return None;
    }
    let base = GPIO_BASE + index as u32 * GPIO_STRIDE;
    Some(crate::platform::PinMap {
        rcc_en: RCC_AHB4ENR,
        rcc_en_mask: 1 << index,
        moder: base,
        otyper: base + 0x04,
        pupdr: base + 0x0C,
        idr: base + 0x10,
        odr: base + 0x14,
        bsrr: base + 0x18,
        pin: pin.number,
    })
}

// ---------------------------------------------------------------------------
// 平台初始化
// ---------------------------------------------------------------------------

/// 平台默认时钟声明（无 Board 的构建）。
///
/// ARCH-PORT-001 S1 + H743 适配（2026-12-25）：板载晶振 = **8 MHz HSE**（用户确认）→
/// 默认就用 `HSE 8 MHz → PLL1 → 64 MHz`；若晶振不起振则**有界回退** HSI 64 MHz（同频率）。
/// 也接受 `hse_hz = 0`（纯 HSI 64 MHz）。
pub const DEFAULT_CLOCK: crate::platform::config::ClockSpec = crate::platform::config::ClockSpec {
    hse_hz: clock::HSE_HZ,
    sysclk_hz: clock::SYSCLK_PLL_HZ,
    tick_hz: TARGET_TICK_HZ,
};

/// 该时钟声明是否被本平台支持（Board 可用它做编译期断言）。
pub const fn spec_supported(spec: &crate::platform::config::ClockSpec) -> bool {
    clock::spec_supported(spec)
}

/// 平台初始化（旧入口，等价于 `init_with(&DEFAULT_CLOCK)`）。
pub fn init() {
    init_with(&DEFAULT_CLOCK)
}

/// 平台初始化：安装内核钩子 → 设节拍频率 → 打开 MPU/FPU → 配中断优先级 → 启动 SysTick。
///
/// ARCH-PORT-001 S1：接受板级 [`ClockSpec`]，但本平台只支持固定的 HSI 64 MHz（无 PLL）；
/// 不支持的组合会 `fail_fast`（不静默用错时钟）。
pub fn init_with(spec: &crate::platform::config::ClockSpec) {
    let mut cp: Peripherals = Peripherals::take().expect(text::ASSERT_PERIPHERALS_TAKEN);

    crate::kernel::port::install(
        armv7m::cpu::request_switch,
        armv7m::cpu::irq_save,
        armv7m::cpu::irq_restore,
    );
    // M2-05：注册 ISR/task 上下文判别（读 ICSR.VECTACTIVE）。与 STM32F4/QEMU 平台一致：
    // 不装的话 H743 上 `kernel::port::in_isr()` 恒为 false，HAL BusLock 的 ISR 拒绝与
    // reclaim 的“仅任务上下文登记”守卫都会失效。
    crate::kernel::port::install_in_isr(armv7m::irq::in_isr);

    // 板级时钟声明必须被本平台支持（HSE 8 MHz→PLL1 64 MHz 或纯 HSI 64 MHz）且 tick 能整除
    // SYSCLK；否则明确报错停机（不静默用错时钟）。
    if spec.validate().is_err()
        || !spec_supported(spec)
        || spec.tick_hz == 0
        || CORE_CLOCK_HZ % spec.tick_hz != 0
    {
        crate::kprintln!(
            "!! 时钟配置不被 STM32H743 平台支持（hse_hz={} sysclk_hz={} tick_hz={}）：本平台支持 HSE 8 MHz→PLL 64 MHz 或纯 HSI 64 MHz",
            spec.hse_hz,
            spec.sysclk_hz,
            spec.tick_hz
        );
        crate::console::halt()
    }

    // 时钟树：HSE 8 MHz → PLL1 → 64 MHz（失败**有界回退** HSI 64 MHz，同频率 → 节拍不变）。
    // 这时候还没开中断；时钟源切换完成后再设节拍频率与 SysTick 重装。
    let _ = clock::init(spec);
    let sysclk_hz = clock::sysclk_hz();

    time::set_ticks_per_second(spec.tick_hz);

    // Cortex-M7 的 MPU 区域数由代码运行时从 MPU_TYPE 读取（M7 = 16）。打开后对特权
    // 访问行为中性（PRIVDEFENA），护栏需按需安装；本端口尚未做 MPU 实机负向测试。
    // K9：打开硬件 FPU（CPACR）+ 急切换浮点上下文策略（FPCCR 清 ASPEN/LSPEN）。
    armv7m::cpu::enable_fpu();
    armv7m::mpu::init();

    armv7m::init_interrupt_priorities(&mut cp.SCB);

    // RT-02 独立项 A：取指配置（I-Cache + Flash 预取）。默认关闭，由 feature `h743-fast-fetch`
    // 打开——这样"结构优化收益"与"取指配置收益"可以分开测量、分开记账。
    // 只开 I-Cache：D-Cache 涉及 CPU↔DMA 一致性，不在这里开（见 cache.rs 的说明）。
    #[cfg(feature = "h743-fast-fetch")]
    {
        let _prefetch = clock::enable_flash_prefetch();
        cache::enable_icache_only();
    }

    // RT-02.4 独立项 A'：64 MHz 下把 `FLASH_ACR` 的等待周期从复位默认 7 降到 RM0433 要求的
    // 最小合法值 2（+ WRHIGHFREQ=1 + PRFTEN=1）。只对"实际运行在 ≤100 MHz 的非高频方案"生效：
    // 400 MHz 路径自己的 ACR 在 `clock::init` 里已按 6/2 写好，不能被覆盖；若 400 MHz 尝试失败
    // 回退到 64 MHz，则 `sysclk_hz` 是 64 MHz，这里照样按 64 MHz 重设（按**实际频率**判断，
    // 而不是按"打算跑多少"）。
    //
    // 这不是"顺手改个时钟"：复位默认值（7 等待周期、WRHIGHFREQ=3）是给 400 MHz 预留的，
    // 在 64 MHz 下等于每条 Flash 取指多等 5 个周期 —— 是所有内核代码路径的公共成本。
    // 详见 `clock::tune_flash_for_64mhz` 的注释与 `docs/architecture/rt-02-optimization.md`。
    if sysclk_hz <= 100_000_000 {
        let _ = clock::tune_flash_for_64mhz();
    }

    // 启动 DWT 周期计数器（纯测量设施：不参与调度，关掉也不影响运行）。
    armv7m::cpu::enable_cycle_counter();
    // M1-2：把 DWT 周期计数器接流给高精度时钟（微秒时间基）。
    crate::kernel::hires::init(sysclk_hz, armv7m::cpu::cycles);

    armv7m::init_tick_timer(&mut cp.SYST, (sysclk_hz / spec.tick_hz).saturating_sub(1));
}

/// 平台/架构显示名（启动横幅用）。
pub const ARCH_DESCRIPTION: &str =
    "ARM Cortex-M7 / STM32H743IIT6 core board (SWD, HSE 8 MHz -> PLL 64 MHz)";

/// 真实硬件没有宿主参考时钟（也没有半主机 `SYS_ELAPSED`）→ M2 计时数值对比显式跳过。
pub fn host_nanoseconds() -> Option<u64> {
    None
}
