# STM32F407 实机端口记录（第二个真实芯片平台）

> 原则同 H743 记录：只写**实际构建并跑过**的东西，以及从实机 SWD 读回来的寄存器值。
> 未验证的一律列进 §6，不得在别处写成"已支持"。

## 1. 硬件与工具链事实（全部实机 SWD 读回）

| 项 | 实测事实 | 怎么得到的 |
| --- | --- | --- |
| 调试探针 | SEGGER J-Link（USB `1366:0101`，序列号 `000000123456`），与 H743 共用 | `probe-rs list` |
| 芯片 | STM32F407（`DBGMCU_IDCODE @0xE0042000 = 0x10076413` → DEV_ID `0x413`，即 STM32F405/407/415/417 家族；REV_ID `0x1007`） | `probe-rs read` |
| 内核 | **Cortex-M4F**（`CPUID @0xE000ED00 = 0x410FC241` → Cortex-M4 r0p1）；编译目标 `thumbv7em-none-eabi`（不用浮点指令） | `probe-rs read` |
| Flash 容量 | **512 KiB**（`FLASH_SIZE @0x1FFF7A22 = 0x0200`）→ STM32F407xE 档；probe-rs 用 **`STM32F407VE`** 作芯片名 | `probe-rs read` |
| 复位后时钟 | SYSCLK = **HSI 16 MHz**（本端口不切 PLL、不配 Flash 等待周期） | 参考手册；SysTick 实测 `LOAD=0x3E7F`（15999）与 1 kHz 节拍一致（§5） |
| 存储布局 | Flash `0x0800_0000` 512 KiB；SRAM `0x2000_0000` 128 KiB（SRAM1 112K + SRAM2 16K 连续）；**CCM 数据 RAM `0x1000_0000` 64 KiB**（仅 CPU 可访问） | 参考手册 + 链接结果 |
| 板载 LED | **本平台不假设**。这块 F407 板上 LED 接哪根脚由用户代码声明（`user/led.rs` 的 `LED_PIN` / `LED_ACTIVE_LOW`），换了板子要改这两行；原 H743 板的 `PC13` 只是那份用户声明，不是平台事实 | 设计约定 |
| 串口 | 未使用；控制台走后端 **SEGGER RTT** | 实机日志 |

> 说明：探测时芯片上还跑着上一份固件（`RCC_CFGR=0x0000940A` 显示它用了 PLL），
> 那是别人的配置；烧录本端口固件后从复位态开始，SYSCLK 为 HSI 16 MHz。

## 2. 平台层内容（`src/platform/stm32f407.rs`）

| 常量/函数 | 值 / 行为 | 来源 |
| --- | --- | --- |
| `CORE_CLOCK_HZ` | `16_000_000` | HSI 复位默认 |
| `TARGET_TICK_HZ` | `1_000` | 设计选择 |
| `reload_value()` | `15999`（编译期校验 24 位范围） | `16 MHz / 1 kHz - 1` |
| `FLASH_MPU_BASE` / `FLASH_MPU_BYTES` | `0x0800_0000` / 512 KiB | Flash 实测容量，区域大小 2 的幂且基址对齐 |
| `CONSOLE` | `ConsoleBackend::Rtt`（协议实现在独立模块 `src/rtt.rs`，不在平台文件里） | 抽象选择 |
| `resolve(pin)` | `GPIOx 基址 = 0x4002_0000 + index*0x400`（A=0x40020000 … I=0x40022000）；偏移 MODER +0x00、OTYPER +0x04、PUPDR +0x0C、IDR +0x10、ODR +0x14、BSRR +0x18；端口时钟 `RCC_AHB1ENR @0x4002_3830`，位 `1 << index`（GPIOAEN=bit0 … GPIOIEN=bit8）；端口 A..I 共 9 个，越界返回 `None` | 参考手册 |
| `init()` | port 钩子 → tick 频率 → `armv7m::mpu::init()`（F407 为 8 区域，`MPU_TYPE` 运行时读）→ 中断优先级 → SysTick；**不碰任何 GPIO** | 同 H743 顺序 |
| `ARCH_DESCRIPTION` | `"ARM Cortex-M4F / STM32F407 (J-Link SWD, HSI 16 MHz)"` | — |
| `host_nanoseconds()` | `None` → M2 显式跳过数值对比 | 无半主机 |

GPIO 驱动（`src/platform/gpio.rs`：`init_output / init_input / write / toggle / read / read_output`）与
抽象类型（`platform::Pin/Port/PinMap`）与 H743 共用，用户代码写法不变；**F407 上可用端口是 `Port::A`…`Port::I`**。

控制台：`platform::CONSOLE = Rtt` → `src/console.rs` 在编译期分发到 `crate::rtt::write`；`exit()` 在实机平台直接停机。

## 3. 链接布局与内存（`link/stm32f407/memory.x`）

| 区 | 地址 / 长度 | 用途 |
| --- | --- | --- |
| FLASH | `0x0800_0000` / 512K | 向量表 + 代码 + 只读数据 |
| RAM | `0x2000_0000` / 128K | `.data`、`.bss`、所有任务栈（PSP）、RTT 控制块 |
| CCM | `0x1000_0000` / 64K | **启动栈（MSP）** 从 `0x1001_0000` 向下长；`.ccmram` 段放 RTT 上行缓冲 |

两处让 SRAM 装得下的关键处理（实测数据）：

1. **启动栈放 CCM**：`_stack_start = ORIGIN(CCM)+LENGTH(CCM)`（向量表首字，初始 MSP），
   `_stack_end = ORIGIN(CCM)`（只用于 `link.x` 的 `_stack_start >= _stack_end` 断言）。
   CCM 仅 CPU 可访问，放栈正合适；演示固件实机日志可见 `切换前 MSP : 0x1000fe90`、`MSP : 0x1000fe80`，
   即中断/异常栈确实在 CCM。
2. **RTT 上行缓冲放 CCM**：`src/rtt.rs` 的 `UP_BUFFER`（8 KiB）在 `platform-stm32f407` 下加
   `#[unsafe(link_section = ".ccmram")]`，由 memory.x 的 `SECTIONS { .ccmram (NOLOAD) : { *(.ccmram .ccmram.*) } > CCM }`
   定位到 `0x1000_0000`（`llvm-nm` 实测 `10000000 B …rtt9UP_BUFFER`）。该段不初始化（环形缓冲初值无关紧要）。
   - 为什么必须挪：不挪时 **debug 自测固件**链接报错 `section '.bss' will not fit in region 'RAM': overflowed by 5176 bytes`；
     挪后实测 release 自测 `.bss = 119,864 B` + `.data = 160 B`，128 KiB SRAM 余约 11 KiB。
   - CCM 不能被 DMA 访问；但 **CPU 与调试器都可读写**（实测 `probe-rs write/read 0x10000000` 成功，RTT 日志从该地址读出正常）。
   - 其它平台（H743）不受影响：`UP_BUFFER` 仍是普通 `.bss`。

构建命令（必须 `--no-default-features`）：

```bash
cargo +stable build --release --no-default-features --features platform-stm32f407,app       # 应用固件
cargo +stable build --release --no-default-features --features platform-stm32f407,selftest  # 自测固件（release）
cargo +stable build           --no-default-features --features platform-stm32f407,selftest  # 自测固件（debug）
```

`build.rs` 按 feature 选 `link/stm32f407/memory.x` 并复制到 `OUT_DIR`（与 H743 同一机制，根目录无 `memory.x`）。

**一条命令**：`./hw.sh [--app|--selftest|--realtime|--timeout N]`（默认 F407 release；内部依次 编译 → reset → download（失败自动复位重试一次）→ 可选 `--verify` → reset → attach 抓 RTT → 按模式判定；`--log FILE` 另存日志，`--chip h743` 换芯片）。

手工步骤（**芯片名 `STM32F407VE`**）：

```bash
ELF=target/thumbv7em-none-eabi/release/KestrelOS
probe-rs download --chip STM32F407VE --protocol swd $ELF
probe-rs reset    --chip STM32F407VE
probe-rs attach   --chip STM32F407VE --protocol swd $ELF > log &
```

实测中遇到的两个工具现象（不是固件错误，但会影响操作）：

- **运行中 `probe-rs read` 结果不可靠**：固件运行时读外设/Flash 多次返回常量垃圾（例如 GPIO 区间一律
  `080035b1`、Flash 时对时错）；而 `probe-rs download` 之后（内核处于 halt）再读就完全正确
  （`08000000: 10010000 08000401 08004ce7 080060e7`、`RCC_AHB1ENR=0x00100000` 复位值）。
  需要核对寄存器时请先用固件日志，或在 halt 状态下读；不要拿运行中的 read 结果当证据。
- 一次 `probe-rs download` 报 `Target device did not respond to request`；`probe-rs reset` 后重试即成功。

## 4. LED / GPIO 分工（与 H743 相同，无平台特判）

- 平台：`resolve()` 只做"引脚标号 → 寄存器地址"映射；`platform::gpio` 做寄存器级操作；`init()` 不碰 GPIO。
- 用户：`user/led.rs` 顶部声明 `LED_PIN = Pin::new(Port::C, 13)`、`LED_ACTIVE_LOW = true`（这是**H743 板的用户声明**）。
  **换了 F407 板**：请按新板原理图改这两行（例如 LED 在 PD12 就写 `Pin::new(Port::D, 12)`）。
  平台与内核不需要改。
- QEMU 平台 `resolve()` 恒 `None`，`platform::gpio::*` 自动空操作。

## 5. 已验证 / 未通过（实机 STM32F407，2026-12-19 首测；2026-12-20 复测更新）

### 5.1 已实测通过

| 固件 | 证据 |
| --- | --- |
| **release 自测（2026-12-20 复测：当前 37 条）** `platform-stm32f407,selftest` | **37/37 全部通过**（RTT 日志 `docs/evidence/f407-release-selftest-2026-12-20.log`；含 `api.fpu_context_saved_on_switch` diag `fpu_frame_saves=14 ctrl_readback=0x6`、`api.tickless_idle` diag `suspends=1 credited=20 max_bulk=20`、`m7.per_task_stack_guard` diag `region0_enabled=true rbar=0x20005fe0 rasr=0x10000009 cleared_for_orch=true`；命令 `./hw.sh --selftest --speed 1000 --timeout 25`，约 1 s 内跑完并打印 `自测结果 : 37/37 通过 / 自测结论：全部通过`）。**2026-12-19 首次实机记录（当时断言集）**：**25/25 全部通过**（RTT 日志；当时 25 条断言。2026-12-19 晚新增 `api.set_self_priority_preempts` / `api.delay_periodic_no_drift` 两条 → QEMU ARM 27/27、RISC-V 25/25；**F407 实机复测因探针 `Target device did not respond` 暂未做**）。摘录：`架构：ARM Cortex-M4F / STM32F407 (J-Link SWD, HSI 16 MHz)`、M2 `1000 Hz`、`延时精度 : 实测 5 tick（期望 5）`、`轮转观测 : A=3648 B=4333，窗口内切换 9 次`、`[diag] unpriv exit_code=Some(58391) report=Some(20909) …` → `[通过] m7.unprivileged_task_syscalls`、`[diag] unpriv_bad terminated=true faults=1 last_addr=0x20000000 lock3_released=true` → `[通过] m7.fault_terminates_unprivileged_task`、`[diag] task_create created=true param_seen=0x5a too_big_rejected=true tasks=19` → `[通过] api.task_create_with_param`、`自测结果 : 25/25 通过 / 自测结论：全部通过` |
| **release 自测（2026-12-20 02:06，修 KI-033 后复测）** | **37/37 全部通过**（日志 `docs/evidence/f407-release-selftest-after-tex-fix-2026-12-20.log`；`m7.per_task_stack_guard` diag `stack_lower=0x20006008 region0_enabled=true rbar=0x20005fe0 rasr=0x10080009 cleared_for_orch=true` → `mpu::set_region` 新增的 `TEX` 位在 Cortex-M4 上同样生效且护栏照常拦截；FPU `fpu_frame_saves=14`、tickless `credited=20` 不变）。同次 debug 自测仍停在 `自测套件`（`docs/evidence/f407-debug-selftest-after-tex-fix-2026-12-20.log`，KI-031 不变）。 |
| **release 自测（2026-12-20 晚，K13 后：38 条）** | **38/38 全部通过**（`docs/evidence/f407-release-selftest-k13-2026-12-20.log`）；新断言 `[diag] tick_load measured=true samples=144 last=1347 max=4426 budget=16000 overruns=0 ok=true` → `[通过] kernel.tick_load_measured` |
| **debug 自测（2026-12-20 晚，K13：`[profile.dev] opt-level=1`）** | **38/38 全部通过**（`docs/evidence/f407-debug-selftest-k13-2026-12-20.log`）——KI-031 的"debug 实机停滞"在 F407 上消除；diag `tick_load measured=true samples=169 last=1589 max=4358 budget=16000 overruns=0 ok=true`（修前同板 debug 停滞时 SWD 读回 `MAX=0x7DB9`=32185 周期 > `BUDGET=0x3E80`=16000，`OVERRUNS=0x2E5D`/`SAMPLES=0x2F44`=11869/12100 ≈98% 超周期）。budget=16000 即 HSI 16 MHz / 1 kHz。 |
| **演示固件** `platform-stm32f407`（release） | M1、M2（1000 Hz）、M3（`切换前 MSP : 0x1000fe90`、`线程使用 PSP : true`、双栈分离 true）、M5 任务表、M6 IPC；周期报告 `task0：tick = 4005, 毫秒 = 4005, pendsv = 8018, 切换 = 8014, psp = 0x20003060, 栈用量 = 222/1024 字, 哨兵 完好`、`task1：tick = 4006, … 栈用量 = 176/1024 字, 哨兵 完好`；无 panic |
| **应用固件** `platform-stm32f407,app`（release 与 debug） | RTT 日志：`Kestrel 应用固件`、`示例任务创建结果: producer=true consumer=true heartbeat=true`、`[consumer@1] msg seq=1000 sent_at_tick=1 (name ptr=0x8006408)`（release）/`[consumer@55] …`（debug）、`[heartbeat] id=1 tick=2 hz=1000 tasks=4 state=RUNNING`；debug 也正常 |
| 节拍频率（间接） | 应用/演示日志中 `tick` 与 `毫秒` 相等且每 ~200/500 tick 一条；演示 release `tick=1005/2005/3005/4005` 对应 ~1 s 间隔；SysTick 读回 `LOAD=0x3E7F=15999`、`CTRL=0x00010007` |

### 5.2 未通过：debug 自测固件在实机上停滞（KI-031，🟥 OPEN）

- `platform-stm32f407,selftest` **debug** 构建：RTT 只打印到 `自测套件` 一行（含 M1/M2 头部），随后**再无输出**；
  20 s 内无进展，重新 attach 也无新字节 → 固件停住（不是 attach 丢包）。
- 同一份 debug 代码在 QEMU ARM 是 37/37（当前）／25/25（当时）；同一块 F407 上 **release 自测 37/37（2026-12-20）／25/25（2026-12-19）、debug/release 应用固件与演示固件都正常**。
- 与 H743 debug 自测"失败若干条后停滞"归为同一类问题（只在实机 + debug 自测出现），已并入 **KI-031**。
- 当前怀疑（未证实）：debug 构建下自测任务（尤其打印最多的 orch）栈用量超过 4 KiB 静态栈，踩坏相邻静态量；
  或实机节拍/异常路径在 debug 下的时序问题。需要进一步取证（栈高水位、halt 后读 PC/PSP）。

## 6. 尚未验证 / 未做（不得写成"已支持"）

- HSE + PLL 168 MHz、Flash 等待周期/预取、OVER-DRIVE：**未做**（当前 HSI 16 MHz）。
- UART 控制台、实机负向测试（`--neg`）、`run.sh` 一键实机入口：**未做**。
- 实机 debug 自测：**未达到**（KI-031）。2026-12-20 复测仍停在 `自测套件`（20 s 无新字节），并完成 SWD 取证：
  RTT `wr_off` 钉在 `0x15c`；`TICK_COUNT` 仍涨但只有 ≈572 拍/s（标称 1000）；`ICSR` 采样恒为 `VECTACTIVE=0x0F`（在 SysTick 里）、`PENDSVSET` 从未置位；
  `CURRENT=0`、`READY=0x0003fffe`（17 个任务就绪）不变；tickless 计数全 0；8 次 halt 的 PC/LR 全在 `sched::on_tick` / `timer::on_tick` / `highest_ready_priority` / `effective_priority` / `TaskSlot::get` 等 tick 路径。
  判断：**debug 构建每拍内核开销 ≈1.75 ms > 1 ms 节拍周期 → CPU 常驻 SysTick、线程饿死**（与早期 debug tick 循环 1.137 ms 的实测一致）。完整读数、对照与修复方向见 **`docs/ki-031-reproduction.md`**；原始日志 `docs/evidence/f407-debug-selftest-2026-12-20.log`。
- 实时性实测（2026-12-19 已做第一批：节拍抖动/漂移、IPC 唤醒、切换往返，见 `docs/realtime-measurements-f407.md`）；实机**外部中断延迟**、最长关中断、WCET 仍未测。
- F407 板上 LED 的实际引脚与极性：平台不假设，由用户在 `user/led.rs` 声明；本轮未验证 GPIO 输出波形（仅固件自检通过）。
- CCM 上放启动栈与 RTT 缓冲是 F407 特有做法；若将来开 DMA 或需要调试器在运行中可靠读 RAM，需重新评估。

## 7. 2026-12-20 晚：故障诊断处理器（KI-034）与实机取证事故

- 新增 `arch/armv7m/fault.rs`（UsageFault/BusFault/HardFault 诊断 + 停机）、`SHCSR` 三项全开、负向 `--neg usage-fault` 之后：F407 实机 release 与 debug 自测仍 **38/38**（`./hw.sh --selftest` / `--debug --selftest`）。
- `hw.sh` 新增 `--neg <case>` 实机负向入口（编译→烧录→抓 RTT→要求 `^FAIL-FAST:` 且无 `NEG_NOT_DETECTED`），尚未在 F407 上跑通一次。
- **事故记录**：手工把 `neg-usage-fault` 固件烧到 F407 后，用 `probe-rs attach` 抓 RTT 时被 `pkill`；之后目标对 `probe-rs read/reset/download`（含 `--connect-under-reset`、100/1000 kHz）一律 `Target device responded with a WAIT response`，探针本身仍在（`probe-rs list` 正常；`info --connect-under-reset -v` 仍能看到 DPv1）。判断为"DAP 粘滞错误 + 目标停在故障后的 `wfi`"叠加，**需要手动按板子复位键或拔插 J-Link USB 恢复**。
- 缓解（已进代码，待实机确认）：`console::halt()` 在 `DHCSR.C_DEBUGEN=1`（有调试器）时用 `cpsid i; nop` 忙等而非 `wfi`，让 FAIL-FAST 之后 SWD 仍可读/可重烧。
- 恢复后的复测步骤：`./hw.sh --neg usage-fault --speed 1000 --log f407-neg-usage-fault.log`（期望 `FAIL-FAST: UsageFault…` + `CFSR=0x00010000` + `OK: 实机负向测试已触发 FAIL-FAST 并停机`），随后 `./hw.sh --selftest` 确认 38/38。

## 8. 2026-12-20 深夜：板子再次进入 SWD `WAIT`（用户现场复现 + 恢复手册）

- 现象（`./hw.sh --app` / `probe-rs reset`）：`first download` 重试后仍 `Target device responded with a WAIT response`；`probe-rs reset` 报 `Failed to read component information at 0xe00ff000` + `DAP FAULT … sticky_err: true sticky_orun: true orun_detect: true`；`Unable to load specification for chip / connected chip could not automatically be determined`（这句只是没自动识别芯片名，不是根因）。
- 诊断（本机实测，2026-12-20 03:38）：
  - `probe-rs list` 正常列出 `J-Link -- 1366:0101:000000123456`；macOS `system_profiler SPUSBDataType` 也仍枚举到 J-Link（USB 未掉线）；
  - `probe-rs info --protocol swd --speed 1000 --connect-under-reset -v` 能读到 **`Debug Port: DPv1, Designer: ARM Ltd`**（DP 活着、IDCODE 可读）；
  - 但任何 AP 事务（`read` / `reset` / `erase` / `download`，100 kHz 或 1 MHz、带不带 `--connect-under-reset`）都是 `WAIT response`。
  - → 结论：**Debug Port 在，Access Port 被粘滞错误/目标睡眠挡住**。触发条件：目标在 `FAIL-FAST → console::halt()` 进入 `cpsid i; wfi`，同时 SWD 会话被强行终止（`pkill probe-rs attach`）→ J-Link 驱动侧留下 sticky overrun。`--connect-under-reset` 依赖 nRST 线真正连到目标（本板只接了 SWDIO/SWCLK/GND/VCC 时无效）。
- **恢复步骤（按顺序试，前两步需要动手）**：
  1. **按键/断电**：按板载 RESET 键；或拔掉板子 USB 供电再插回（清掉目标的 WFI 睡眠与 SWD-DP 状态）。
  2. **拔插 J-Link USB**（macOS 侧重新枚举 J-Link，清掉其 sticky overrun 状态）。
  3. `probe-rs list` 确认探针在 → `./hw.sh --selftest --speed 1000` 直接烧录（内部会先 `reset`）；若仍报 WAIT，加 `./hw.sh --selftest --speed 1000 --under-reset`（本轮给 `hw.sh` 新加的选项，会加 `--connect-under-reset`）。
  4. 仍然不行：把 J-Link 插到另一个 USB 口 / 换一条数据线；用 SEGGER JLinkExe 的 `connect → unlock → r → h`（本机未装 SEGGER 套件）。
- **预防（已进代码）**：`console::halt()` 在有调试器（`DHCSR.C_DEBUGEN=1`）时忙等而不是 `wfi`（第十八轮）；`hw.sh --neg` 会按协议收完日志再结束 attach，**不要手工 `pkill`**。应用/自测类固件结束时没有调试器就仍走 `wfi`（产品语义不变）。
- `hw.sh` 本轮新增 `--under-reset` 选项（`PROBE_ARGS+=(--connect-under-reset)`），烧录失败时的提示也补上了上面的恢复顺序。

## 9. 2026-12-20 04:07–04:11：复位后实机全量复测（全部通过）

| 命令 | 结果 | 关键 diag / 日志 |
| --- | --- | --- |
| `./hw.sh --selftest --speed 1000 --timeout 25` | ✅ **40/40** | `docs/evidence/f407-release-selftest-40-2026-12-20.log`（40 条 `[通过]`、`自测结论：全部通过`） |
| `./hw.sh --debug --selftest --speed 1000 --timeout 25` | ✅ **40/40** | `docs/evidence/f407-debug-selftest-40-2026-12-20.log`：`tick_load measured=true samples=150 last=2165 max=5128 budget=16000 overruns=0 ok=true`；`task_terminate … reuse_ran=true killed_ready=true never_ran=true idle_idx=1 idle_protected=true ok=true`；`unpriv_app created=true flagged=true ran=true magic=0x5a5aa5a5 second=0x12345678 state=READY faults=1 faddr=0x20000000 terminated=true retired=true ok=true`；`fpu_frame_saves=14 ctrl_readback=0x6`；护栏 `stack_lower=0x2001eca0 region0_enabled=true rasr=0x10080009 cleared_for_orch=true` |
| `./hw.sh --neg usage-fault --speed 1000 --timeout 10` | ✅ 负向通过 | `docs/evidence/f407-neg-usage-fault-2026-12-20.log`：`FAIL-FAST: UsageFault…`、`CFSR=0x00010000`、`HFSR=0x00000000`、`MMFAR/BFAR 不可用（VALID=0）`、`OK: 实机负向测试已触发 FAIL-FAST 并停机`；停机后 `probe-rs read ICSR` → `0x0400F806`（VECTACTIVE=6，处理器忙等自旋），**SWD 仍可读** |
| `./hw.sh --app --speed 1000 --timeout 6` | ✅ 烧录并运行 | `docs/evidence/f407-app-2026-12-20.log`：启动横幅 + `Kestrel 应用固件（FreeRTOS 风格 task_create API）`；之后无打印，因为当前 `user/mod.rs` 只启 `my_led`（用户任务不打印；无 `!! 任务创建失败` 说明 `start()` 返回 true） |

- 备注：`UAPP_STACK`（`UserStack1024`，8 KiB）在 F407 放 CCM（`.ccmram` 现 16 KiB：RTT 8 KiB + UAPP_STACK 8 KiB），否则 release 自测固件 `.bss` 溢出 5392 B。CCM 不被 M4 的 MPU 检查 → 该条用例在 F407 上只验证数据区（SRAM，区域 5）受控；完整栈隔离由 QEMU/H743 证明。
- §8 的 WAIT 事故在本轮由用户手动复位解除；此后 `--neg` 走 `hw.sh` 正规收尾，停机忙等使 SWD 保持可读，未再复发。
