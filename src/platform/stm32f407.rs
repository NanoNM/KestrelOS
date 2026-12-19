//! STM32F407 平台适配（真实芯片，走 J-Link / probe-rs 烧录与 SWD 读回）。
//!
//! # 硬件事实（来自实机 SWD 读取，不是假设）
//!
//! - 芯片：STM32F407（`DBGMCU_IDCODE @0xE0042000 = 0x10076413` → DEV_ID `0x413`，
//!   即 STM32F405/407/415/417 家族；`FLASH_SIZE @0x1FFF7A22 = 0x0200` → **512 KiB**，
//!   对应 STM32F407xE 档，probe-rs 芯片名用 `STM32F407VE`）；
//! - 内核：Cortex-M4F（`CPUID @0xE000ED00 = 0x410FC241` → Cortex-M4 r0p1，带 FPU 与
//!   8 区域 MPU —— 本端口编译目标是不带 FPU 的 `thumbv7em-none-eabi`，代码里不使用浮点）；
//! - 复位后时钟：内部 **HSI = 16 MHz** 作为 SYSCLK（本端口**不切 PLL**，先把最小可运行
//!   路径跑通；168 MHz PLL / 外部晶振 / Flash 等待周期留作后续，见
//!   `docs/stm32f407-port-log.md`）；
//! - 存储布局：Flash `0x0800_0000` 512 KiB；SRAM `0x2000_0000` 128 KiB（SRAM1 112K +
//!   SRAM2 16K 连续）；CCM 数据 RAM `0x1000_0000` 64 KiB（仅 CPU 可访问）用作**启动栈**
//!   —— 见 `link/stm32f407/memory.x` 的说明；
//! - 调试/日志：控制台后端选用 **SEGGER RTT**（J-Link/probe-rs 通过 SWD 读 RAM 中的
//!   RTT 环形缓冲）。协议实现在独立的 `crate::rtt` 模块里；平台只保存这个**抽象选择**
//!   [`CONSOLE`]。
//! - **本平台不认识"LED"**：板子上哪根脚接了什么由用户代码声明（`user/led.rs` 的
//!   `LED_PIN` / `LED_ACTIVE_LOW`）；平台只负责把 `Pin::new(Port::X, n)` 翻译成寄存器
//!   地址（[`resolve`]），寄存器操作由 `platform::gpio` 完成。
//!
//! # 与其它平台的区别
//!
//! | 项 | QEMU mps2-an386 | STM32H743 | STM32F407（本平台） |
//! | --- | --- | --- | --- |
//! | 内核 | Cortex-M4 | Cortex-M7 | **Cortex-M4F** |
//! | 复位 SYSCLK | 25 MHz（QEMU 模型） | HSI 64 MHz | **HSI 16 MHz** |
//! | Flash | `0x0000_0000` 4 MiB | `0x0800_0000` 1024 KiB | `0x0800_0000` **512 KiB** |
//! | RAM | `0x2000_0000` 4 MiB | AXI SRAM `0x2400_0000` 512 KiB | SRAM `0x2000_0000` 128 KiB + 启动栈在 **CCM 64 KiB** |
//! | GPIO | 无 | GPIOA…GPIOK（AHB4，11 个端口） | **GPIOA…GPIOI（AHB1，9 个端口）** |
//! | 控制台 | ARM 半主机 | RTT | RTT |
//! | 节拍 | 200 Hz（QEMU 1 kHz 会合并） | 1000 Hz | **1000 Hz**（reload = 15999） |
//! | 宿主参考时钟 | `SYS_ELAPSED` 半主机 | 无 → M2 跳过数值对比 | 无 → M2 跳过数值对比 |

use cortex_m::peripheral::Peripherals;

use crate::arch::armv7m;
use crate::kernel::time;
use crate::text;

/// 复位后的 SYSCLK 频率：HSI = 16 MHz（STM32F407 内部 RC 振荡器，复位默认时钟源）。
pub const CORE_CLOCK_HZ: u32 = 16_000_000;

/// 代码所在 Flash 的基址（自测给非特权任务开"只读可执行"MPU 区域用）。
pub const FLASH_MPU_BASE: usize = 0x0800_0000;
/// 覆盖代码区的 MPU 区域大小（512 KiB，按 2 的幂对齐，等于本芯片实际 Flash 容量）。
pub const FLASH_MPU_BYTES: usize = 512 * 1024;

/// 系统节拍频率：1 kHz（reload = 16_000_000 / 1000 - 1 = 15999，远小于 24 位上限）。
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

/// GPIOA 基址；同一 AHB1 总线上各端口相隔 0x400。
const GPIO_BASE: u32 = 0x4002_0000;
/// 相邻 GPIO 端口的地址间隔。
const GPIO_STRIDE: u32 = 0x400;
/// RCC_AHB1ENR（`RCC_BASE = 0x4002_3800`，偏移 0x30）。
const RCC_AHB1ENR: u32 = 0x4002_3830;
/// STM32F407 上 GPIOA…GPIOI 共 9 个端口（`AHB1ENR` 的 bit0..bit8 依次是 GPIOxEN）。
const PORT_COUNT: usize = 9;

/// 把抽象引脚标号翻译成 STM32F407 的 GPIO 寄存器地址。
///
/// 硬件事实（参考手册 memory map / RCC 寄存器）：
/// - `GPIOx` 基址 = `0x4002_0000 + index*0x400`（A=0x40020000、B=0x40020400、C=0x40020800…）；
/// - 偏移：MODER +0x00、OTYPER +0x04、PUPDR +0x0C、IDR +0x10、ODR +0x14、BSRR +0x18；
/// - 端口时钟位：`RCC_AHB1ENR` 的 bit(index)（GPIOAEN=bit0 … GPIOIEN=bit8）。
///
/// **本函数不做任何策略判断**：用哪根脚、配成什么模式、初始电平高低，全部由
/// 用户代码（例：`user/led.rs` 里声明的引脚）决定。端口号超出 A..I 或引脚号 >15 返回 `None`。
pub fn resolve(pin: crate::platform::Pin) -> Option<crate::platform::PinMap> {
    let index = pin.port.index();
    if index >= PORT_COUNT || pin.number > 15 {
        return None;
    }
    let base = GPIO_BASE + index as u32 * GPIO_STRIDE;
    Some(crate::platform::PinMap {
        rcc_en: RCC_AHB1ENR,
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

/// 平台初始化：安装内核钩子 → 设节拍频率 → 打开 MPU/MemManage → 配中断优先级 → 启动
/// SysTick。
///
/// # 顺序
///
/// 与其它平台相同：钩子先于任何中断；节拍频率先于 SysTick；中断优先级先于使能。
/// **这里不碰任何 GPIO**：平台只提供引脚标号 → 寄存器地址的映射（[`resolve`]），
/// 用哪根引脚、怎么用，都是用户代码（`user/`）的事。
pub fn init() {
    let mut cp: Peripherals = Peripherals::take().expect(text::ASSERT_PERIPHERALS_TAKEN);

    crate::kernel::port::install(
        armv7m::cpu::request_switch,
        armv7m::cpu::irq_save,
        armv7m::cpu::irq_restore,
    );

    time::set_ticks_per_second(TARGET_TICK_HZ);

    // Cortex-M4 的 MPU 区域数由代码运行时从 MPU_TYPE 读取（F407 = 8）。打开后对特权
    // 访问行为中性（PRIVDEFENA），护栏需按需安装；本端口尚未做 MPU 实机负向测试。
    // K9：打开硬件 FPU（CPACR）+ 急切换浮点上下文策略（FPCCR 清 ASPEN/LSPEN）。
    armv7m::cpu::enable_fpu();
    armv7m::mpu::init();

    armv7m::init_interrupt_priorities(&mut cp.SCB);

    // 启动 DWT 周期计数器（纯测量设施：不参与调度，关掉也不影响运行）。
    armv7m::cpu::enable_cycle_counter();

    armv7m::init_tick_timer(&mut cp.SYST, reload_value());
}

/// 平台/架构显示名（启动横幅用）。
pub const ARCH_DESCRIPTION: &str = "ARM Cortex-M4F / STM32F407 (J-Link SWD, HSI 16 MHz)";

/// 真实硬件没有宿主参考时钟（也没有半主机 `SYS_ELAPSED`）→ M2 计时数值对比显式跳过。
pub fn host_nanoseconds() -> Option<u64> {
    None
}
