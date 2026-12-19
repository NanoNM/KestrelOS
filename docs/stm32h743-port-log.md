# STM32H743 实机端口记录（第一个真实芯片平台）

> 原则：只写**实际构建并跑过**的东西，以及从实机 SWD 读回来的寄存器值。
> 未验证的一律列进 §6，不得在别处写成"已支持"。

## 1. 硬件与工具链事实

| 项 | 实测事实 | 怎么得到的 |
| --- | --- | --- |
| 调试探针 | SEGGER J-Link（USB `1366:0101`，序列号 `000000123456`） | `probe-rs list` |
| 烧录/调试工具 | `probe-rs 0.32.0`（`/usr/local/bin/probe-rs`，无需 OpenOCD） | `probe-rs --version` |
| 芯片 | STM32H743（`DBGMCU_IDCODE @0x5C001000 = 0x20036450`，DEV_ID `0x450`） | `probe-rs read` |
| Flash 容量 | 1024 KiB（`FLASH_SIZE @0x1FF1E880 = 0x400`） | `probe-rs read` |
| 内核 | Cortex-M7（ARMv7E-M），编译目标 `thumbv7em-none-eabi`（不带 FPU 指令） | 代码/宏 |
| 复位后时钟 | SYSCLK = HSI 64 MHz；**未切 PLL、未开 Cache** | 参考手册；未用外设交叉验证（见 §6） |
| 板载 LED | **PC13，低电平点亮**（用户确认；SWD 回读 `GPIOC_ODR=0` 时灯亮） | 实机 |
| 串口 | 系统里没有任何 `/dev/cu.usbmodem*`；板子不提供板载 USB 串口 | `ls /dev/cu.*` |
| 控制台 | **SEGGER RTT**（RAM 中的控制块 `_SEGGER_RTT`，probe-rs 经 SWD 读上行缓冲） | 实机日志 |

> 关于板卡：用户自选的 H743 核心板（PC13 有 LED）。之前误拿的另一块板（HSE 25 MHz、
> LED 在 PB0/PB1）的原理图**已作废**，本目录任何地方都不引用它的晶振频率与引脚。

## 2. 链接布局与构建

| 区 | 地址/长度 | 备注 |
| --- | --- | --- |
| Flash | `0x0800_0000`，1024K | `.vector_table @0x08000000`，`.text @0x08000400` |
| RAM | `0x2400_0000`，512K（AXI SRAM） | `.data @0x24000000`，栈顶 `0x2408_0000` |

- 起初用 DTCM（`0x2000_0000` 128K），为容纳 18 个自测任务栈 + 6 块应用栈池（>100 KiB）改成 AXI SRAM。
- `build.rs` 按 feature 把对应的 `memory.x` 复制到 `OUT_DIR`，搜索路径只给 `OUT_DIR`。
  **踩坑**：rust-lld 解析 `INCLUDE memory.x` 会先看 cwd；根目录曾放着 QEMU 版 `memory.x`，
  结果 H743 镜像链到了 `0x0`/栈顶 `0x20400000`。现在根目录不再有 `memory.x`，
  QEMU 版在 `link/qemu_mps2_an386/memory.x`，H743 版在 `link/stm32h743/memory.x`。

构建命令（H743 必须带 `--no-default-features`）：

```bash
cargo +stable build --release --no-default-features --features platform-stm32h743,app      # 应用固件
cargo +stable build            --no-default-features --features platform-stm32h743,selftest # 自测固件（debug）
cargo +stable build --release  --no-default-features --features platform-stm32h743,selftest # 自测固件（release）
```

## 3. 控制台：平台只声明后端类型，RTT 协议在独立模块

平台层只保存**抽象信息**：`platform::CONSOLE: ConsoleBackend`。枚举定义在
`src/platform/mod.rs`，三个变体对应三种后端；各平台只填这一个常量：

| 平台 | `platform::CONSOLE` | 协议实现位置 |
| --- | --- | --- |
| QEMU mps2-an386 | `ConsoleBackend::Semihosting` | `src/console.rs`（`semihosting_write`，`BKPT #0xAB` + `SYS_WRITE0`） |
| QEMU virt / RISC-V | `ConsoleBackend::Uart` | `src/arch/riscv32/console.rs`（轮询 16550） |
| STM32H743 | `ConsoleBackend::Rtt` | **`src/rtt.rs`（独立模块）** |

`src/console.rs` 的 `backend_write()` 按 feature 在编译期分发（不产生运行时分支），
**不再**引用 `platform::stm32h743::rtt` —— 平台文件里现在没有任何 RTT 代码。

### 3.1 `src/rtt.rs`（独立协议实现）

- `#[unsafe(no_mangle)] pub static _SEGGER_RTT`（控制块符号名是调试器发现的依据）；
  1 个上行通道、8 KiB 环形缓冲、无下行通道。
- 写入用 `cortex_m::interrupt::free` 关中断保护"读 `RdOff` → 拷贝 → 发布 `WrOff`"，
  Release 屏障 + `dsb`；缓冲**满则丢弃**（从不阻塞、也不等调试器）。
- 之所以独立：RTT 不需要配置任何外设，只需要一块 RAM 和协议约定，属于可复用的
  传输实现，不是平台硬件事实。换另一块同样走 RTT 的芯片平台可直接复用。
- `host_nanoseconds()` 返回 `None`：M2 计时自检显式跳过数值对比（不谎报通过）。

实机操作：

```bash
ELF=target/thumbv7em-none-eabi/release/KestrelOS
probe-rs download --chip STM32H743ZI --protocol swd $ELF
probe-rs reset    --chip STM32H743ZI
probe-rs attach --chip STM32H743ZI --protocol swd $ELF > log &   # ELF 是位置参数，不是 --elf
probe-rs read   --chip STM32H743ZI --protocol swd b32 0x58020800 1
```

**注意**：`attach` 占用探针期间不能再 `read/download`（报 USB `0xe00002c5`）；先 `read` 再 `attach`，
或先结束 `attach`。

### 3.2 RTT 抽出后的实机复验（2026-12-19）

`nm` 显示控制块仍在 RAM：`24000040 D _SEGGER_RTT`；烧录 `platform-stm32h743,app` release
并复位后 attach，RTT 日志正常：

```
Kestrel 应用固件（FreeRTOS 风格 task_create API）
示例任务创建结果: producer=true consumer=true heartbeat=true；已注册 3 个任务
[consumer@0] msg seq=1000 sent_at_tick=0 (name ptr=0x8006494)
[heartbeat] id=1 tick=1 hz=1000 tasks=4 state=RUNNING
```

## 4. LED：用户声明，平台只做"引脚标号 → 地址"映射

分工（用户要求，2026-12-19 两次收敛后的最终形态）：

| 层 | 内容 |
| --- | --- |
| 用户 `user/led.rs` | **声明**：`const LED_PIN: Pin = Pin::new(Port::C, 13);`、`const LED_ACTIVE_LOW: bool = true;`；**动作只调用平台驱动**：`init() → gpio::init_output(LED_PIN)`、`on()/off() → gpio::write(LED_PIN, !LED_ACTIVE_LOW / LED_ACTIVE_LOW)`、`is_high() → gpio::read_output(LED_PIN)`。换板子/换引脚只改这两行 |
| 平台 `src/platform/mod.rs` | 抽象类型 `Port`（A..K）、`Pin { port, number }`、`PinMap`（解析结果：`rcc_en`、`rcc_en_mask`、`moder`、`otyper`、`pupdr`、`idr`、`odr`、`bsrr`、`pin`）、`pub fn resolve(pin) -> Option<PinMap>`；平台里**没有**"LED"这个概念 |
| 平台 `src/platform/gpio.rs` | **GPIO 驱动归平台管理**：`init_output / init_input / write / toggle / read / read_output`，全部基于 `resolve`，寄存器级别由平台完成；用户代码只声明引脚并调用 |
| 平台 `src/platform/stm32h743.rs` | `resolve()` 的 H743 实现：`GPIOx 基址 = 0x5802_0000 + index*0x400`（MODER +0x00、OTYPER +0x04、ODR +0x14、BSRR +0x18）；`RCC_AHB4ENR = 0x580244E0`，时钟位 bit(index)（A=bit0 … K=bit10）；端口 A..K 共 11 个、引脚号 0..15，越界返回 `None` |
| 平台 QEMU（ARM / RISC-V） | `resolve()` 永远返回 `None`（仿真平台没有 GPIO），用户代码自动跳过 |
| 内核 | 完全不涉及 GPIO |

`GPIOC` 寄存器：`RCC_AHB4ENR=RCC_BASE(0x58024400)+0xE0`，`GPIOC_BASE=0x58020800`；
`BSRR` 写 `1<<29`（BR13）复位 PC13（低=亮），写 `1<<13`（BS13）置位 PC13（高=灭）。

### 实机复验（2026-12-19，最终版重构后）

烧录 `platform-stm32h743,app` release 固件并复位后，SWD 回读：

```
580244e0: 00000004   # RCC_AHB4ENR：GPIOCEN=1（user/led.rs 打开）
58020800: f7ffffff   # GPIOC_MODER：MODER13[27:26]=01 → PC13 通用输出
58020804: 00000000   # GPIOC_OTYPER：推挽
58020814: 00000000   # GPIOC_ODR：PC13 输出低 → LED 亮
```

RTT 日志同时正常：`Kestrel 应用固件`、`示例任务创建结果: producer=true consumer=true heartbeat=true`、
`[heartbeat] id=1 tick=501 hz=1000 tasks=4`。即：引脚是用户代码声明的、GPIO 是用户代码
按平台 `resolve(PC13)` 给出的地址配置的，平台与内核都没有点灯逻辑。

## 5. 已验证 / 未通过（2026-12-20 复测更新）

### 5.1 已实测通过

| 固件 | 证据 |
| --- | --- |
| 最小 sanity（cortex-m-rt，`/tmp/h7probe`） | download/verify/reset、RAM 计数器 `H7_COUNTER @0x20000000` 增长 |
| 演示固件（`platform-stm32h743`，release） | RTT：M1、M2（1000 Hz，"无宿主参考时钟，跳过时序数值对比"）、M3、M5 任务、M6 IPC、task0/task1 周期报告 `tick=10002, 毫秒=10002`、栈哨兵完好、无 panic |
| 应用固件（`platform-stm32h743,app`，release） | RTT：producer/consumer/heartbeat、`tasks=4`、1 kHz；SWD 回读 GPIOC 见 §4 |
| 应用固件 LED 最终版（用户声明 `LED_PIN=PC13`，平台只 `resolve`） | 同上，RTT + 寄存器回读均复验 |
| RTT 抽出为独立 `src/rtt.rs` 后 | `nm` 见 `_SEGGER_RTT @0x24000040`；实机 attach 日志正常（见 §3.2），GPIO 回读仍为 `MODER=0xF7FFFFFF`、`ODR=0` |
| **release 自测（2026-12-20，当前 37 条）** `platform-stm32h743,selftest` | **37/37 全部通过**（命令 `./hw.sh --chip h743 --selftest --speed 1000`；日志 `docs/evidence/h743-release-selftest-2026-12-20.log`）。含 `[diag] unpriv exit_code=Some(58391) report=Some(20909) …`→`[通过] m7.unprivileged_task_syscalls`、`[diag] unpriv_bad terminated=true faults=1 last_addr=0x20000000 lock3_released=true`→`[通过] m7.fault_terminates_unprivileged_task`、`[diag] task_create … param_seen=0x5a too_big_rejected=true tasks=18`→`[通过] api.task_create_with_param`；FPU `fpu_frame_saves=14 ctrl_readback=0x6 a_switches=6 b_switches=6`、tickless `suspends=1 credited=20 max_bulk=20 delay20_elapsed=20 delay1_elapsed=1`、护栏 `task_guard … stack_lower=0x24008008 region0_enabled=true rbar=0x24007fe0 rasr=0x10080009 cleared_for_orch=true`。**前提：修复 KI-033**（`mpu::set_region` 的 RASR 加 `TEX=0b001` → Normal 不可缓存；见下） |
| release 演示固件复测（2026-12-20） | RTT：`task0：tick = 3002, 毫秒 = 3002, pendsv = 253, 切换 = 251 … 哨兵 完好`；SWD 采样 `TICK_COUNT 7805→13123 / 5.50 s ≈ 967 拍/s`、`ICSR=0`（线程模式） |

### 5.2 自测固件实机结果（2026-12-20 复测更新；KI-031 / KI-033）

**2026-12-20 release 复测（当前 37 条）**

- 修 KI-033 **之前**：日志打印到 `[通过] m7.unprivileged_task_syscalls` 为止（23 条 `[通过]`），随后 RTT 冻结、30 s 无新字节；比 2026-12-19 记录的"22/25 后继续"更糟。
  SWD 取证：`ICSR=0x00000803`（VECTACTIVE=3 HardFault）、`HFSR=0x40000000`（FORCED 升级）、`CFSR=0x01000082`（`DACCVIOL+MMARVALID`、`MMFAR=0x20000000`，另 `UFSR.UNALIGNED`）、`SHCSR=0x00010000`（只有 `MEMFAULTENA`，`USGFAULTENA`=0）、`MPU_CTRL=0x5`、`TICK_COUNT` 停在 `0x27`；
  `mpu::TASK_FAULT_COUNT=1`、`LAST_TASK_FAULT_ADDR=0x20000000`（MemManage 已终止 `unpriv_bad`）；halt 时 `PC=0x0801af70` = `HardFault_` 的 `b .` 自旋，压栈帧来自 `ORCH_STACK`、`PC=0x08019808` = `core::fmt::write` 的 `ldr.w r1,[r2,#0x1]`（`r2=0x0801bf14` → `0x0801bf15`，Flash `.rodata` 非对齐字读）；区域 1 `RASR=0x0600002b` → `TEX=0 C=0 B=0 S=0` = **Strongly-ordered**。根因见 **KI-033**（`docs/known-issues.md#ki-033`），日志 `docs/evidence/h743-release-selftest-prefix-2026-12-20.log`。
- 修 KI-033（`src/arch/armv7m/mpu.rs` `set_region` RASR 加 `TEX=0b001`，Normal 不可缓存）**之后**：**37/37 全部通过**，`[diag] unpriv_bad terminated=true faults=1 last_addr=0x20000000 lock3_released=true`。旧记录里失败的 3 条（非特权任务 SVC、违规任务终止、任务参数传递）现在全过。日志 `docs/evidence/h743-release-selftest-2026-12-20.log`。

**debug 构建（2026-12-20 复测，修前/修后都停滞）**

- `./hw.sh --chip h743 --debug --selftest --speed 1000 --timeout 25`：修前日志打印到 `[失败] sched.wake_preempts_lower_priority` 后停滞（期间 `[失败] sched.priority_order`、`延时精度 : 实测 52 tick（期望 5）`、`轮转观测 : A=0 B=0，窗口内切换 5 次`、`实测 78 tick（期望 3）`、`[失败] ipc.blocking_timeout_accuracy` 等）；修后同一条命令只到 `[失败] sched.priority_order`、`实测 571 tick（期望 5）` 即停。日志 `docs/evidence/h743-debug-selftest-2026-12-20.log`。
- 停滞时 SWD（修后 debug ELF）：`TICK_COUNT` 仍涨但 ≈**820–842 拍/s**（标称 1000；`SYST_RVR=0xF9FF=63999` → 64 MHz/64000=1 kHz 配置正确）、`ICSR=0x0400F80F`（`VECTACTIVE=0x0F` = 正在 SysTick，`PENDSTSET` 置位、`PENDSVSET` 从未置位）、`SHPR3=0xF0F00000`（SysTick=PendSV=0xF0）、`CURRENT=0`、`COUNT=18`、`READY=0x0003fffe` 恒定、tickless 计数全 0、RTT `wr_off` 不动。
- → 与 F407 debug 停滞**同一签名**：debug（未优化）构建每拍内核记账耗时超过 1 ms 节拍周期 → CPU 常驻 SysTick、线程模式饿死（KI-031，`docs/ki-031-reproduction.md`）。**不是** KI-033 的 HardFault。**关掉 MPU 后现象相同**（2026-12-19 实验）→ 与 MPU/内存属性无关。

**2026-12-19 首次记录（旧 25 条测试集，历史值）**：release 22/25，失败 3 条 `m7.unprivileged_task_syscalls`（`report=Some(20905)`、`exit_code=None`）、`m7.fault_terminates_unprivileged_task`（`terminated=false faults=0 lock3_released=false`）、`api.task_create_with_param`（`param_seen=0x0`）；debug 大量调度/计时断言失败后停滞。

## 6. 尚未验证 / 未做（不得写成"已支持"）

- 真实时钟频率校准：按 HSI=64 MHz 算 SysTick 重装值 63999，但未用逻辑分析仪/外设交叉验证；
  实机上 M2 也没有宿主参考时钟可对比。
- HSE + PLL（400 MHz+）、I/D Cache、Art Accelerator、电源域/电压标度：**未做**。板子晶振频率未知。
- UART 控制台：未做（当前只有 RTT）。实机负向测试（`--neg`）、`run.sh --chip stm32h743` 一键入口：未做。
- debug 实机自测：未达到（KI-031：debug 每拍内核开销超周期 → 线程饿死；release 已 37/37）。
- 实机负向测试（`--neg`）在 H743 上未跑。KI-034 已修（第十八轮：`arch/armv7m/fault.rs` + `SHCSR` 三项全开），H743 的 `HardFault`/`UsageFault` 诊断路径未在实机触发验证。
- **debug 自测待换板复测**：2026-12-20 晚 K13（`[profile.dev] opt-level=1` + `tickstat` 节拍负载计量 + 断言 `kernel.tick_load_measured`）已在 F407 上把 debug 自测从"停滞"变为 **38/38 通过**；H743 的 debug 构建已能编译（0 warning），但板子已换回 F407，**未在 H743 实机复测**。预期同因同解（H743 64 MHz 下 1 ms = 64000 周期预算）。
- 中断延迟/切换延迟的实机测量：未做。
