//! 平台 / 芯片 / 板级适配层（每次构建单选一个）。
//!
//! # 这一层的职责
//!
//! 把"某个具体平台的事实"喂给架构层和内核：时钟频率与重装值、中断优先级、
//! 调试控制台后端、平台显示名，以及（开发期）宿主参考时钟。
//!
//! # 平台参数不能写进内核或架构层
//!
//! 同一个 Cortex-M4 内核在不同板子上跑在不同频率（QEMU 25 MHz、STM32F405 常见
//! 168 MHz、H743 400+ MHz）。把频率写进 `arch` 或 `kernel`，错误表现是"节拍慢/
//! 快了 N 倍"这种不崩溃、只安静算错时间的问题。所以规则是：
//!
//! > 架构层只接受"频率"和"重装值"作为参数；平台层提供带来源的数值并负责
//! > 把端口的钩子注册进 `kernel::port`。
//!
//! # 当前支持的平台
//!
//! | feature | 平台 | CPU | 验证状态 |
//! | --- | --- | --- | --- |
//! | `platform-qemu-mps2-an386`（默认） | QEMU MPS2 AN386 | Cortex-M4 | 已验证 |
//! | `platform-qemu-virt-riscv32` | QEMU `virt` | RISC-V RV32 | 见 `docs/` 里程碑记录 |
//! | `platform-stm32h743` | 真实 STM32H743IIT6 核心板（J-Link/HSI 64 MHz） | Cortex-M7 | 见 `docs/stm32h743-port-log.md`（如实记录已验证范围） |
//! | `platform-stm32f407` | 真实 STM32F407（J-Link/HSI 16 MHz） | Cortex-M4F | 见 `docs/stm32f407-port-log.md`（如实记录已验证范围） |
//! | `platform-stm32f405` | 真实 STM32F405（J-Link/HSI 16 MHz，当前接入板） | Cortex-M4F | 与 F407 共享 `stm32f4` 实现；证据见 `docs/hardware-validation.md` §3.5 |
//!
//! 前两者是**仿真平台**；`platform-stm32h743` 与 `platform-stm32f407` 是真实芯片平台
//! （STM32F405 / 雅特力等仍未实现）。

#[cfg(any(
    all(feature = "platform-qemu-mps2-an386", feature = "platform-qemu-virt-riscv32"),
    all(feature = "platform-qemu-mps2-an386", feature = "platform-stm32h743"),
    all(feature = "platform-qemu-virt-riscv32", feature = "platform-stm32h743"),
    all(feature = "platform-stm32h743", feature = "platform-stm32f407"),
    all(feature = "platform-stm32f407", feature = "platform-stm32f405"),
    all(feature = "platform-qemu-mps2-an386", feature = "platform-stm32f4"),
    all(feature = "platform-qemu-virt-riscv32", feature = "platform-stm32f4"),
    all(feature = "platform-stm32h743", feature = "platform-stm32f4"),
))]
compile_error!("platform feature 互斥：每次构建只能选择一个平台");

#[cfg(all(
    feature = "platform-stm32f4",
    not(any(feature = "platform-stm32f405", feature = "platform-stm32f407"))
))]
compile_error!("`platform-stm32f4` 是 STM32F4 家族 feature，不能单独构建固件；请选 `platform-stm32f405` 或 `platform-stm32f407`");

#[cfg(feature = "platform-qemu-mps2-an386")]
pub mod qemu_mps2_an386;
#[cfg(feature = "platform-qemu-mps2-an386")]
pub use qemu_mps2_an386 as current;

#[cfg(feature = "platform-stm32h743")]
pub mod stm32h743;
#[cfg(feature = "platform-stm32h743")]
pub use stm32h743 as current;

#[cfg(feature = "platform-stm32f4")]
pub mod stm32f4;

#[cfg(feature = "platform-stm32f407")]
pub mod stm32f407;
#[cfg(feature = "platform-stm32f407")]
pub use stm32f407 as current;

#[cfg(feature = "platform-stm32f405")]
pub mod stm32f405;
#[cfg(feature = "platform-stm32f405")]
pub use stm32f405 as current;

#[cfg(feature = "platform-qemu-virt-riscv32")]
pub mod qemu_virt_riscv32;
#[cfg(feature = "platform-qemu-virt-riscv32")]
pub use qemu_virt_riscv32 as current;

// ---------------------------------------------------------------------------
// 引脚标号 → 硬件地址的解析（平台只做映射；用什么引脚由用户代码声明）
// ---------------------------------------------------------------------------

/// GPIO 端口标号（`A`..=`K`，覆盖 STM32H743 的 GPIOA…GPIOK）。
///
/// 这只是**抽象标号**：用户代码写 `Port::C` 表示"C 口"，具体地址由平台解析。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Port {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
}

impl Port {
    /// 端口序号（A=0、B=1、…、K=10）。平台据此计算寄存器地址与时钟位。
    pub const fn index(self) -> usize {
        match self {
            Port::A => 0,
            Port::B => 1,
            Port::C => 2,
            Port::D => 3,
            Port::E => 4,
            Port::F => 5,
            Port::G => 6,
            Port::H => 7,
            Port::I => 8,
            Port::J => 9,
            Port::K => 10,
        }
    }

    /// 端口字母（打印用，例如 `'C'`）。
    pub const fn letter(self) -> char {
        match self {
            Port::A => 'A',
            Port::B => 'B',
            Port::C => 'C',
            Port::D => 'D',
            Port::E => 'E',
            Port::F => 'F',
            Port::G => 'G',
            Port::H => 'H',
            Port::I => 'I',
            Port::J => 'J',
            Port::K => 'K',
        }
    }
}

/// 抽象引脚标号：端口 + 引脚号，例如 `Pin::new(Port::C, 13)` 就是 PC13。
///
/// **引脚用来做什么由用户代码声明**（例：`user/led.rs` 里 `const LED_PIN: Pin =
/// Pin::new(Port::C, 13);`）。平台不认识"LED"这个概念，它只负责把一个抽象标号
/// 翻译成具体寄存器地址与位号（见 [`resolve`]）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    /// 所在 GPIO 端口。
    pub port: Port,
    /// 引脚号 0..=15。
    pub number: u8,
}

impl Pin {
    /// 构造一个引脚标号（`new(Port::C, 13)` = PC13）。
    pub const fn new(port: Port, number: u8) -> Pin {
        Pin { port, number }
    }
}

/// [`resolve`] 的产物：把一个抽象引脚标号翻译成的具体硬件地址。
///
/// 全部字段都是**硬件事实**，不含任何策略（要不要开漏、初值高低、点灯还是采样
/// 都由用户代码决定）。
#[derive(Clone, Copy)]
pub struct PinMap {
    /// 该 GPIO 端口的外设时钟使能寄存器地址（`0` 表示平台不要求门控）。
    pub rcc_en: u32,
    /// 时钟使能寄存器中该端口的位掩码。
    pub rcc_en_mask: u32,
    /// GPIO 模式寄存器（MODER）地址：引脚 `pin` 占 `2*pin ..= 2*pin+1` 两位。
    pub moder: u32,
    /// GPIO 输出类型寄存器（OTYPER）地址：引脚 `pin` 占 1 位（0=推挽，1=开漏）。
    pub otyper: u32,
    /// GPIO 上拉/下拉寄存器（PUPDR）地址：引脚 `pin` 占 `2*pin ..= 2*pin+1` 两位
    /// （00=无上下拉，01=上拉，10=下拉）。
    pub pupdr: u32,
    /// GPIO 输入数据寄存器（IDR）地址：引脚 `pin` 占 1 位（读引脚当前电平）。
    pub idr: u32,
    /// GPIO 输出数据寄存器（ODR）地址：引脚 `pin` 占 1 位（读回输出锁存值）。
    pub odr: u32,
    /// GPIO 置位/复位寄存器（BSRR）地址：写 `1<<pin` 置高、写 `1<<(pin+16)` 置低。
    pub bsrr: u32,
    /// 引脚号（0..=15），决定上面各寄存器里要动哪一位。
    pub pin: u8,
}

/// GPIO 引脚驱动（平台层）：`init_output / init_input / write / toggle / read / read_output`。
/// 全部建立在 [`resolve`] 上，用户代码只声明引脚、调用这些函数即可。
pub mod gpio;

/// M3-1：外设配置结构（UART/I2C/Timer 的纯描述 + SPI/DMA 的类型别名）。
///
/// 定义在 platform 层是因为分层方向是 hal → platform（platform 不得引用上层）。
/// HAL 层再导出为统一配置入口；Board 提供默认值，Application 可覆盖。
pub mod config;

/// 把抽象引脚标号解析成硬件地址；平台不认识这个引脚时返回 `None`。
///
/// - STM32H743：GPIOA…GPIOK 全部可解析（地址见 `stm32h743::resolve`）；
/// - STM32F407：GPIOA…GPIOI 全部可解析（地址见 `stm32f407::resolve`）；
/// - QEMU 平台：没有 GPIO 外设 → **永远 `None`**。用户代码据此自动跳过，
///   同一份应用代码在仿真器与实机上都能编译运行。
#[inline]
pub fn resolve(pin: Pin) -> Option<PinMap> {
    current::resolve(pin)
}

// ---------------------------------------------------------------------------
// 控制台后端的抽象类型（平台只声明"用哪种"，实现不在平台层）
// ---------------------------------------------------------------------------

/// 控制台输出后端的抽象类型。平台层只保存这个**选择**，具体协议实现分别在
/// 独立模块里：半主机走 `src/console.rs`（ARM `BKPT` 指令）、RTT 走 [`crate::rtt`]、
/// UART 走架构端口的轮询写。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConsoleBackend {
    /// ARM 半主机 `SYS_WRITE0`（QEMU mps2-an386）。
    Semihosting,
    /// SEGGER RTT 上行环形缓冲（STM32H743：RAM 控制块，probe-rs/J-Link 经 SWD 读）。
    Rtt,
    /// 16550 兼容 UART 轮询写（QEMU virt / RISC-V）。
    Uart,
}

/// 当前平台选用的控制台后端（纯抽象信息；`console.rs` 据此分发）。
pub const CONSOLE: ConsoleBackend = current::CONSOLE;

// ---------------------------------------------------------------------------
// CPU 周期计数器（实时性实测用；平台只暴露硬件能力）
// ---------------------------------------------------------------------------

/// 当前平台 CPU 核心时钟频率（Hz）：把 [`cycles`] 的差值换算成时间的硬件事实。
pub const CORE_CLOCK_HZ: u32 = current::CORE_CLOCK_HZ;

/// 当前**实际**核心时钟（Hz）：有运行时时钟管理的平台（STM32F4）返回实测/配置后的 SYSCLK；
/// 其它平台等于编译期常量 [`CORE_CLOCK_HZ`]。
pub fn core_clock_hz() -> u32 {
    current::core_clock_hz()
}

/// 读 CPU 周期计数器（ARM 实机 = DWT `CYCCNT`；QEMU 平台 = `None`）。
///
/// 用于测量节拍周期、唤醒延迟、切换开销等；不参与调度，也不被内核使用。
/// 读数 32 位自然回绕，求差请用 `wrapping_sub`。
#[inline]
pub fn cycles() -> Option<u32> {
    current::cycles()
}

/// 当前平台的显示名（给启动横幅用）。
pub const ARCH_DESCRIPTION: &str = current::ARCH_DESCRIPTION;

/// 宿主参考时钟（纳秒）。仅用于开发期计时自检：
/// ARM 半主机有 `SYS_ELAPSED`；RISC-V 没有对应机制，返回 `None`，自检据此跳过
/// "与宿主时钟对比"这一步（**不会**把没测到的东西报告成通过）。
pub fn host_nanoseconds() -> Option<u64> {
    current::host_nanoseconds()
}
