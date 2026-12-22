# M2-07：KestrelOS Platform 组织与移植路线（实施后说明）

> 日期：2026-12-22。对应 M2-07。与 [m2-hal-platform-design.md](m2-hal-platform-design.md) 配套；
> 校验计数只写在 `STATUS.md`。本文描述**代码里实际存在的边界**，不是愿望清单。

## 1. 分层与职责表

```text
应用 / 自测 (applications/, user/, src/selftest.rs)
    │  只用 HAL 门面（hal::spi::SpiBus、hal::i2c、hal::serial、hal::timer、hal::pin…）
    ▼
HAL 门面 (src/hal/{pin,spi,i2c,serial,dma,irq,lock,timer,clock,reclaim,mod}.rs)
    │  平台无关：trait、占用位图（pin/dma/irq）、BusLock、RingBuffer、错误类型；不含寄存器地址
    │  run.sh --check：不得出现 embedded_hal / crate::board / board:: / platform 寄存器访问
    ▼
HAL 适配器 (src/hal/stm32f4.rs)            ← 唯一知道"哪个平台外设句柄实现哪个 HAL trait"的地方
    │  GpioOutput/GpioInput/Spi/I2c/Serial/DmaMem2Mem/IrqLine/ExtiInput/HardwareTimer/Stm32f4Clock
    ▼
Platform (src/platform/)                    ← 只提供寄存器级驱动，不依赖 HAL/Board
    ├── stm32f4.rs + stm32f4/*              family：STM32F4 系列共享实现
    │     rcc  pinmux  exti  timer  clock  gpio(父模块)  spi  i2c  uart  dma  iwdg
    ├── stm32f405.rs / stm32f407.rs         chip：仅 `pub use crate::platform::stm32f4::*;`
    │                                       （保留 cfg 名与文档/日志路径；实际差异由 feature 选择）
    ├── stm32h743.rs                        独立 family 的起点（尚未拆子模块、无 Board）
    ├── qemu_mps2_an386.rs                  emulator：Cortex-M4（ARMv7-M）QEMU mps2-an386
    ├── qemu_virt_riscv32.rs                emulator：RISC-V virt（无 HAL）
    ├── gpio.rs                             跨 family 的通用引脚标号/模式原语（Pin/Port/Pull/AltDrive/OutputSpeed）
    └── mod.rs                              平台选择（cfg feature）
    ▼
Arch (src/arch/armv7m/…)                    ← 只依赖 cortex-m 与自身；不依赖 HAL/Board/Platform
    irq.rs（向量分发器、固定槽位 handler 表、in_isr）、nvic、cpu、mpu、mod
    （RISC-V：src/arch/riscv32/…，独立、无 irq 注册表、无 HAL）
    ▼
Kernel (src/kernel/)                        ← 零架构/平台/HAL 标识符；只通过 port.rs 的函数指针钩子与外界交换
```

### 1.1 职责边界（实施后核对）

| 层 | 负责 | 禁止/不负责 | 强制手段 |
| --- | --- | --- | --- |
| Kernel | 调度、同步、时间、内存池、任务退役 | 架构寄存器、外设、HAL 类型 | `run.sh --check` 内核纯度；`port.rs` 仅函数指针契约 |
| Arch | NVIC/MPU/向量表/中断分发与 `in_isr()`、上下文切换原语 | 外设寄存器、HAL 概念、具体中断号语义 | `run.sh --check`：arch 不出现 `hal::`/`board::` |
| Platform family (`stm32f4`) | 时钟树、RCC 外设门控、pinmux 合法表、EXTI/Timer/SPI/I2C/UART/DMA/IWDG 寄存器驱动、`deinit` | HAL trait、占用位图、回收登记、Board 引脚约定 | `run.sh --check`：`src/platform/` 不出现 `hal::`/`embedded_hal`/`crate::board`/`board::` |
| Platform chip (`stm32f405.rs`/`stm32f407.rs`) | 仅编译期 feature 选择；`FLASH_MPU_BYTES`（F405=1 MiB，F407=512 KiB）、`TARGET_TICK_HZ`、`init()`/`ARCH_DESCRIPTION` | 任何独立寄存器逻辑 | 目前就是 re-export；后续芯片差异（如 F407 无 1 MiB Flash）继续放 feature/常量层 |
| Platform emulator（QEMU 两模块） | 启动、串口/半主机控制台、节拍、MPU/中断初始化；同样安装 `install_in_isr(armv7m::irq::in_isr)` | 真实外设寄存器模型（除最小 UART/SysTick 等） | 各自 `init()` |
| HAL 门面 | trait、纯逻辑（`RingBuffer`、`should_merge_write_read`、`validate_ticks`）、占用位图、`BusLock` | 任何 MCU 寄存器地址 | `run.sh --check` |
| HAL 适配器 (`hal/stm32f4.rs`) | 把平台驱动适配成 HAL 句柄；占用/释放/回收登记/reclaim key；`close()`/`Drop` 语义 | 直接写寄存器（一律经 platform 驱动） | `run.sh --check`：`hal/stm32f4.rs` 不出现 `board::` |

## 2. STM32F4 family 共享内容（F405 与 F407 实际共用同一份代码）

- 寄存器基址/实例映射：`rcc::Peripheral`（Gpio(u8)、Spi1..3、I2c1..3、Usart1..3、Dma1、Dma2、Tim2..5、SysCfg）；
  `pinmux` 合法 `(instance, pin)` 表；`exti::irq_for_line`；`timer::Instance::{Tim2..Tim5}`（IRQ 28/29/30/50）。
- 外设驱动：`gpio`（输出/输入/复用/开漏/速度/`deinit`）、`spi`（CPOL/CPHA/BR/LSBFIRST/DFF/BIDIMODE 位、8/16 位、错误路径、`transfer_dma`/`set_dma`、`deinit`）、
  `i2c`（事务内核、repeated START `write_read`、`recover`、`deinit`）、`uart`（轮询 + 中断原语 + HDSEL + DMA 开关 + `deinit`）、
  `dma`（`Width`/`Priority`/`Config`/`configure_ex`/`abort`/`mem_copy_words`）、`iwdg`。
- 时钟：`clock::init()` HSE 8 MHz → PLL 168 MHz（失败回退 HSI 16 MHz）；`clock::timer_clocks()` 读 `RCC_CFGR` 换算 APB1/APB2 定时器时钟；`hal::clock::Clock::profile()` 运行期读回。
- 编译期差异仅两处 feature：`platform-stm32f405` vs `platform-stm32f407`（`FLASH_MPU_BYTES` 等），以及 Board/应用 feature 组合。
- **实机事实（F405 与 F407 实测一致）**：`CR2.DS` 在 F4 上写后读回 0（仅 `CR1.DFF` 生效）；`BIDIMODE/BIDIOE` 单线双向不回送；
  USART1 外设方向 DMA 的 TX 流 `TCIF` 不置位（仅 `HTIF`）→ 阻塞超时；SPI1 `transfer_dma` → `Err(Bus)`（TX `TEIF`）。
  这些是**实测记录**，不是推断；F407（`--chip f407`）在提交 `d6e98bb` 上复测也观测到同样现象。

## 3. STM32H743 路线（第二个真实 family：`platform::stm32h7` 尚未拆分）

现状（截至 `d6e98bb`）：

| 项 | 状态 |
| --- | --- |
| `src/platform/stm32h743.rs` | 存在：单文件、Cortex-M7、HSI 64 MHz、不切 PLL/Cache、DTCM 128 KiB、MPU 16 区域、RTT 控制台、1000 Hz 节拍；`init()` 安装 port 钩子与 **`install_in_isr(armv7m::irq::in_isr)`**（`d6e98bb` 补，之前遗漏 → `in_isr()` 恒 false，`BusLock` ISR 拒绝与 reclaim 任务上下文守卫失效） |
| `cargo check --no-default-features --features platform-stm32h743,hal` | 通过 |
| `cargo check --features platform-stm32h743,selftest` | 通过（`mod m2` 的 cfg 只含 stm32f405/407，H743 不编译 M2 断言） |
| H743 实机（本轮） | **未运行**；H743 上 M2 新能力（IRQ 注册表/EXTI/Timer/中断 UART/DMA/reclaim）无实机证据；基线 40/40 证据属于更早 commit（见 STATUS §6） |
| Board | `boards/kestrel_h743` 不存在 → `scripts/hw.sh --chip h743 --app` 明确拒绝；`--selftest/--neg/--realtime` 可用 |
| HAL 适配 | 无 `hal::stm32h7`；HAL 只有 `stm32f4` 适配器 |

后续路线（**本轮不做**，仅记录设计方向）：

1. 新建 `src/platform/stm32h7/` 子模块（`rcc` 用 RCC_AHB4ENR/APB1LENR 等、`pinmux` H7 引脚 AF 表、`exti` H7 的 EXTI 每线独立寄存器与 SYSCFG_EXTICR、`timer` H7 的 TIM 时钟源与 APB 定时器换算、`uart/spi/i2c/dma` H7 版本——H7 的 DMA 是 DMAMUX 请求线模型，与 F4 的固定 stream/channel 表不同）。
2. 新建 `boards/kestrel_h743`（引脚、LED、控制台、时钟树），`hal::stm32h7` 适配器（或把 `hal/stm32f4.rs` 中与 F4 无关的泛型部分抽为 `hal/stm32_common`——需另立设计评审，不提前承诺）。
3. 复用 `arch::armv7m::irq` 分发器与 `kernel::port` 钩子（`install_in_isr` 已装）；H7 的 NVIC 优先级位数/分组不同，`PERIPHERAL_PRIO_MIN` 需按 H7 重定。
4. H7 的 D-Cache 与 DMA 一致性（Cache 维护）是 M2 未覆盖的新问题域，必须在 Hal DMA 可用前解决。
5. 验收门槛沿用 M2-08 的结论分级：每项能力必须区分"编译通过 / QEMU 通过 / 实机内部自收 / 真实外设功能通过"。

## 4. RISC-V（`qemu_virt_riscv32`）与"无 `armv7m::irq`"时的注册模型

- RISC-V 平台不启用 `arch-armv7m`，不存在 `__INTERRUPTS`/分发器/`in_isr()`；`kernel::port::in_isr()` 未安装 → 恒 `false`。RISC-V 没有启用 HAL（`hal` feature 默认只与 ARM 平台组合；`run.sh --arch riscv` 不构建 HAL）。
- 因而不存在可移植的"通用外部中断注册表"；`hal::irq::IrqLine` 只在 ARM 适配器里实现。若未来 RISC-V 接入 HAL：需在 `arch::riscv32` 提供自己的中断控制器抽象（PLIC/CLINT）并实现同形 `register/unregister/in_isr`，或在 `hal` 层用平台关联类型——这是新设计，不在 M2。
- QEMU ARM（`qemu_mps2_an386`）安装 `install_in_isr`，故 `BusLock` ISR 守卫在仿真中同样生效；QEMU 上 M2 断言计数不增加（本轮未新增 mock 断言），只做共享内核回归与三项纯度检查。

## 5. 新平台接入检查单（从 H743 遗漏得到的教训）

1. `platform::<new>::init()` 必须调用 `kernel::port::install(...)`、`install_in_isr(...)`，若启用 HAL 还要确认 `runtime::boot()` 调到 `hal::reclaim::install()`（`runtime.rs` 中 `#[cfg(feature="hal")]` 已统一调用一次，平台无需重复）。
2. `install_in_isr` 的验证方式（不依赖实机）：在平台 `init()` 后读 `kernel::port::in_isr()` 的钩子是否安装（可在该平台的 selftest 里断言"已安装"）；最小可复现缺陷正是 H743 未安装时该值为 false。
3. `arch::armv7m::irq` 的 240 槽向量表要求链接脚本/`device.x` 就绪（`build.rs` 已为 F4/H743 生成）。
4. 新增 `hal::<family>` 适配器前先确认 Board 与控制台；没有 Board 的芯片不提供 `--app`。
