# STM32F407 实时性实测记录（第一批真机数据）

> 这份文档只放**在真实芯片上、用硬件周期计数器量出来的数**，以及它们的测量条件与局限。
> 它对应 `docs/realtime.md` §3 列出的"必须在真实硬件上测量的指标"的第一批：节拍间隔/抖动、
> 节拍相对 CPU 时钟的偏差、IPC 唤醒+抢占延迟、同优先级切换开销。
> **没有测的**（中断延迟、最长关中断、WCET）明确列在 §5，不得当成已验证。

## 1. 测量条件（可复现）

| 项 | 值 |
| --- | --- |
| 板卡/芯片 | STM32F407（`DBGMCU_IDCODE=0x10076413` → DEV_ID `0x413`；`FLASH_SIZE=0x0200` → 512 KiB；probe-rs 芯片名 `STM32F407VE`） |
| 内核 | Cortex-M4F（`CPUID=0x410FC241`），带 FPU 但本端口不用浮点 |
| 时钟 | 复位默认 **HSI 16 MHz**（未切 PLL / 未配 Flash 等待周期），SysTick 1 kHz，`LOAD=15999`（每拍 16000 周期 = 1 ms） |
| 内核构建 | `cargo +stable build --release --no-default-features --features platform-stm32f407,realtime`（另有 debug 对照构建） |
| 工具链 | Rust stable 1.99.1；SEGGER J-Link + `probe-rs 0.32.0`；`probe-rs attach … --protocol swd` 抓 RTT |
| 测量设施 | DWT `CYCCNT`（`arch::armv7m::cpu::enable_cycle_counter/cycles`，由平台 `init()` 启动，经 `platform::cycles()` 暴露）；周期→时间用 `platform::CORE_CLOCK_HZ` |
| 探针代码 | `src/realtime.rs`（`realtime` feature；`./run.sh --realtime` 在 QEMU 上只验证可构建并优雅退出；数值须烧到实机用 RTT 抓） |
| 负载 | 只有探针自己的 3 个任务（orch / ipc_waiter / pong）+ idle；**无打印、无其它干扰任务**（测量循环里没有 kprintln） |
| 外部时基 | **无**逻辑分析仪/示波器/频率计；全部时间由芯片自己的 DWT 周期计数器给出（`CYCCNT` 与 CPU 同源） |

> 读法：`cy` = CPU 周期；`ns` = 按 16 MHz 换算的纳秒；`spread = max − min`。

## 2. 测了什么、怎么测（`src/realtime.rs`）

| 指标 | 方法 | 包含了什么 |
| --- | --- | --- |
| `tick_interval` | 最高优先级任务循环 `delay_ticks(1)` 200 次（先预热 8 拍丢弃瞬态），每次记 `CYCCNT` 差值 | SysTick 从挂起到重装 + ISR 记账 + PendSV 切换 + 任务恢复，**唤醒到唤醒**的周期数（标称 16000） |
| `drift` | 先 `delay_ticks(1)` 对齐节拍边界，再 `delay_ms(1000)`；同时读 `ticks()` 与 `CYCCNT`，比较"经过的周期数"与"节拍数 × 16000"，重复 3 次 | 节拍周期相对 CPU 时钟的累积偏差（ppm） |
| `ipc_wake` | 低优先级发送者循环 200 次：取 `CYCCNT` → 存时间戳 → `try_send` 唤醒一个**更高优先级、正阻塞在 `receive(Forever)`** 的接收者；接收者被唤醒后立刻取 `CYCCNT` 并算差值 | 发送路径（入队+临界区）+ 唤醒选择 + PendSV 抢占切换 + 接收者 `receive` 返回后的第一条语句 |
| `yield_round_trip` | 两个同优先级任务互相 `task_yield()` 往返 200 次（预热 4 次），取 `CYCCNT` 差值 | 两次上下文切换（含 PendSV 进出与调度器记账）；除以 2 是**单次切换的粗略估计**，不是严格单程测量 |

注意：`CYCCNT` 只数 CPU 周期数，不包含它自己读取指令的开销之外的任何补偿；所有数字均为**实测原值**，未做"修正"。

## 3. 实测结果（STM32F407 @ HSI 16 MHz，1 kHz 节拍）

### 3.1 release 构建（有意义的那一组）

原始 RTT 行（`probe-rs attach` 抓回，已去掉宿主时间戳）：

```text
[RT] 实时性实测探针开始：ARM Cortex-M4F / STM32F407 (J-Link SWD, HSI 16 MHz) | 核心时钟 16000000 Hz | 节拍 1000 Hz
[RT] tick_interval n=200 min=15974cy(998375ns) avg=15980cy(998750ns) max=15986cy(999125ns) spread=12cy(750ns)
[RT] tick_interval 标称每拍 16000 周期（1000000 ns），实测平均偏差 -20 周期
[RT] drift dt=1000tick dc=16000042cy 期望=16000000cy 偏差=2ppm 实测节拍周期=1000000ns(标称1000000ns)
[RT] drift dt=1000tick dc=16000024cy 期望=16000000cy 偏差=1ppm 实测节拍周期=1000000ns(标称1000000ns)
[RT] drift dt=1000tick dc=16000038cy 期望=16000000cy 偏差=2ppm 实测节拍周期=1000000ns(标称1000000ns)
[RT] ipc_wake n=200 min=1720cy(107500ns) avg=1770cy(110625ns) max=2235cy(139687ns) spread=515cy(32187ns)
[RT] yield_round_trip n=200 min=1397cy(87312ns) avg=1441cy(90062ns) max=1909cy(119312ns) spread=512cy(32000ns)
[RT] yield 单次切换估计（往返/2） avg=720cy(45000ns) max=954cy(59625ns)
[RT] 实时性实测探针结束（硬件没有退出码：日志到此为止，固件停机）
```

| 指标（release） | min | avg | max | spread(max−min) |
| --- | --- | --- | --- | --- |
| `tick_interval`（唤醒到唤醒） | 15974 cy / 998.375 µs | **15980 cy / 998.750 µs** | 15986 cy / 999.125 µs | **12 cy / 0.750 µs** |
| `ipc_wake`（发送→高优先级接收者恢复） | 1720 cy / 107.5 µs | **1770 cy / 110.6 µs** | 2235 cy / 139.7 µs | 515 cy / 32.2 µs |
| `yield_round_trip`（两次切换） | 1397 cy / 87.3 µs | **1441 cy / 90.1 µs** | 1909 cy / 119.3 µs | 512 cy / 32.0 µs |
| 单次切换估计（往返/2） | — | ≈720 cy / 45.0 µs | ≈954 cy / 59.6 µs | — |
| `drift`（3 × 1000 拍） | — | **+1 ~ +2 ppm**（16,000,042 / 16,000,024 / 16,000,038 周期 / 1000 拍） | — | — |

读数说明：

- `tick_interval` 的 avg 比标称 16000 少 20 周期：`c0` 是在上一次唤醒后读的，读 `CYCCNT` 到进入下一次
  `delay_ticks` 之间隔着上一轮统计/循环的少量指令（约 20 周期），所以它测的是"唤醒→处理→再睡→再唤醒"的
  循环长度，不是定时器误差；**真正的节拍精度看 `drift`**。
- `drift` 为 +1~+2 ppm：SysTick 每 1000 拍正好数到 16,000,000 周期附近，**没有累积漂移**。
  这是**相对 CPU 时钟**的结论：两者都来自 HSI，所以它证明的是"SysTick 分频与重装正确、无软件丢拍"；
  HSI 相对绝对时间（示波器/频率计）的误差**没有测**（该值属于芯片数据手册指标，不是本项目的测量结果）。
- `tick_interval` 的 spread = **12 周期 = 750 ns**：在本负载下，最高优先级任务的周期唤醒抖动为亚微秒级。
- `ipc_wake` avg 110.6 µs、max 139.7 µs：一次"非阻塞发送→阻塞接收者被唤醒并执行"的端到端延迟。
  这个数**包含**内核发送路径、唤醒位图选择、优先级重算、PendSV 进出、上下文切换、接收者返回路径，
  是"从发送者视角看到的唤醒开销"，不是单纯的 PendSV 时间。
- `yield_round_trip` avg 90.1 µs 是两次切换的往返；单次切换 ≈45 µs（release，16 MHz）。**在 16 MHz 的
  Cortex-M4F 上，这个开销相对于典型的 1 kHz 节拍（1000 µs）约占 4.5%**。

### 3.2 debug 构建（对照，不作为实时性结论）

```text
[RT] tick_interval n=200 min=5909cy(369312ns) avg=18197cy(1137312ns) max=27124cy(1695250ns) spread=21215cy(1325937ns)
[RT] drift dt=1000tick dc=15998003cy … 偏差=-124ppm
[RT] drift dt=1000tick dc=15997004cy … 偏差=-187ppm
[RT] drift dt=1000tick dc=15998449cy … 偏差=-96ppm
[RT] ipc_wake n=200 min=22427cy(1401687ns) avg=26600cy(1662500ns) max=29609cy(1850562ns) spread=7182cy(448875ns)
[RT] yield_round_trip n=200 min=17615cy(1100937ns) avg=18873cy(1179562ns) max=23825cy(1489062ns) spread=6210cy(388125ns)
[RT] yield 单次切换估计（往返/2） avg=9436cy(589750ns) max=11912cy(744500ns)
```

- debug（未优化）下：`tick_interval` avg **18197 周期 = 1.137 ms > 标称 1 ms**，spread 1.33 ms；`ipc_wake` avg
  **1.66 ms**（release 的 ~15 倍）；往返切换 1.18 ms（release 的 ~13 倍）。
- 解读：未优化代码本身太慢，最高优先级任务"被唤醒→处理→再次睡眠"都来不及在 1 拍内完成，实测节拍
  循环被拉长到 >1 ms。**debug 构建的数字不能拿来评价发布版本的实时性**；同时它也给 `docs/known-issues.md`
  KI-031（实机 debug 自测失败/停滞）提供了定量佐证：debug 下每拍可用的 CPU 时间被代码开销吞掉一大截，
  时序类断言在实机上很容易超窗。

### 3.3 可重复性

连续两次独立烧录/复位运行，release 的全部统计值**逐位相同**（tick_interval avg 15980、ipc_wake avg 1770、
yield_round_trip avg 1441 等）。说明在这块板、这个时钟源、这个负载下测量是确定性的（HSI 的绝对频率
随温度/电压的漂移不在本次测量范围内）。

## 4. 这些数能说明什么 / 不能说明什么

**能说明（有实测依据）**：

- 1 kHz 节拍在 F407 上每次唤醒的间隔抖动是 **12 周期（750 ns）** 级别（release、单任务周期负载）；
- SysTick 每拍正好 16000 周期（HSI 16 MHz 下），1000 拍累计偏差 +1~+2 ppm，**没有软件丢拍/漂移**；
- 一次"发送唤醒高优先级任务"的端到端延迟 avg ≈ **110.6 µs**、最坏观测 **139.7 µs**；同优先级让出往返
  avg ≈ **90.1 µs**（单次切换估计 ≈45 µs）——这是当前实现在 16 MHz Cortex-M4F 上的实测开销；
- 未优化 debug 构建不适合跑实时性/时序测试（节拍循环被拉长到 >1 ms，切换/IPC ~1.2–1.7 ms）。

**不能说明（未测，不得宣称）**：

- 没有外部引脚事件 → ISR 的中断延迟（需要逻辑分析仪/示波器或 GPIO 翻转 + 高频采样）；
- 最长关中断时间 / 最长临界区 / WCET（需要逐处插桩或硬件跟踪）；
- 在拥挤负载（多任务同时就绪、打印/慢设备、互斥锁链）下的最坏唤醒延迟——本次是空载单周期负载；
- 绝对时间精度（HSI 是 RC 振荡器，相对示波器的绝对偏差未测）；H743 的对应数据（本次只测了 F407）。

## 5. 复现步骤

```bash
cd /Users/wang/projs/KestrelOS

# 1) 构建实时性探针（release）
cargo +stable build --release --no-default-features --features platform-stm32f407,realtime

# 2) 烧录 + 复位（芯片名 F407 用 STM32F407VE）
ELF=target/thumbv7em-none-eabi/release/KestrelOS
probe-rs reset    --chip STM32F407VE --protocol swd
probe-rs download --chip STM32F407VE --protocol swd $ELF
probe-rs reset    --chip STM32F407VE

# 3) 抓 RTT 日志（探针约 5 秒跑完并停机）
probe-rs attach --chip STM32F407VE --protocol swd $ELF
```

QEMU 上的优雅降级（没有 DWT CYCCNT → 不伪造数据）：

```bash
./run.sh --realtime               # 打印"本平台没有 CPU 周期计数器…无法测量"后退出 0
./run.sh --arch riscv --realtime  # 同上（RISC-V 平台 cycles() 返回 None）
```

相关代码：`src/realtime.rs`（探针）、`src/arch/armv7m/mod.rs` 的 `cpu::enable_cycle_counter/cycles`、
`platform::cycles()` / `platform::CORE_CLOCK_HZ`（`src/platform/mod.rs` 门面；F407/H743 实现为 DWT，
QEMU 平台返回 `None`）。
