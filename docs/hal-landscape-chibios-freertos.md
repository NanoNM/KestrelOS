# HAL 参考调研：ChibiOS/HAL 与 FreeRTOS 生态 vs KestrelOS 现状（差距清单）

> 类型：调研 / 差距分析（**只读调研，不含代码改动**）。日期：2026-12-22。基线：`adeda0a`。
> 结论仅代表"参考实现怎么做、我们差在哪、可选项与代价"，**任何改动的取舍由项目负责人确认**（见 §7 决策点）。

## 1. 目的与资料来源

为 KestrelOS 的 HAL/驱动分层（`user/ → src/drivers/ → src/hal/ → src/platform/`）找参照，对比两个成熟生态的"外设抽象如何接入 RTOS"。本次实际抓取（2026-12-22）：

| 来源 | 抓到的内容 |
| --- | --- |
| [ChibiOS/ChibiOS `os/hal/include/hal.h`](https://raw.githubusercontent.com/ChibiOS/ChibiOS/master/os/hal/include/hal.h)（master，`CH_HAL_VERSION "9.1.0"`，Apache-2.0） | `halInit()`、`HAL_USE_*` 编译期开关、`HAL_RET_*` 错误码、包含 `halconf.h`/`board.h`/`osal.h`/`hal_lld.h` 及全部驱动头 |
| [ChibiOS/HAL 产品页](https://www.chibios.org/dokuwiki/doku.php?id=chibios:products:hal:start) | "abstraction layer between the application and the underlying micro-controller hardware"；"Interface layer toward the optional RTOS called OSAL"；开箱支持 RT 与 NIL；分层驱动架构 |
| [ChibiOS `hal_pal.h`](https://raw.githubusercontent.com/ChibiOS/ChibiOS/master/os/hal/include/hal_pal.h) | PAL（端口/焊盘/线）API、`PAL_MODE_*`、`palSetLineCallback`/`palWaitLineTimeout`、`PAL_USE_WAIT`/`PAL_USE_CALLBACKS`、`_pal_isr_code` 宏 |
| [ChibiOS `hal_spi.h`](https://raw.githubusercontent.com/ChibiOS/ChibiOS/master/os/hal/include/hal_spi.h) | `HAL_USE_SPI` 开关、SPI LLD v1/v2 选择（`HAL_LLD_SELECT_SPI_V2`）、`SPI_SUPPORTS_SLAVE_MODE` |
| [ChibiOS `hal_serial.h`](https://raw.githubusercontent.com/ChibiOS/ChibiOS/master/os/hal/include/hal_serial.h) | `SerialDriver`（带 VMT/输入输出队列）、状态机 `SD_UNINIT/SD_STOP/SD_READY`、阻塞/超时/异步 API、`sdIncomingDataI`/`sdRequestDataI`、错误标志 |
| [FreeRTOS/FreeRTOS-Kernel 顶层目录](https://api.github.com/repos/FreeRTOS/FreeRTOS-Kernel/contents/) 与 [README](https://raw.githubusercontent.com/FreeRTOS/FreeRTOS-Kernel/main/README.md) | 只有内核源码（`tasks.c`/`queue.c`/`list.c`/`timers.c`/`stream_buffer.c`/`event_groups.c`/`croutine.c`）+ `include/` + `portable/` + 示例；README："contains FreeRTOS kernel source/header files and kernel ports only" |
| [FreeRTOS/FreeRTOS `FreeRTOS/` 目录](https://api.github.com/repos/FreeRTOS/FreeRTOS/contents/FreeRTOS) | `Source`（指向内核仓库）、`Demo`、`Test`、`License`；无 HAL 目录 |
| `FreeRTOS/FreeRTOS-Plus-IO`（GitHub API）与 freertos.org 的 FreeRTOS-Plus-IO 页面 | **均 404**。官方 FreeRTOS-Plus-IO 的现状本次未能核实（标 `NOT VERIFIED`，见 §2.4） |

**未抓取、仅属背景常识**（写在这里但不作为引用证据）：STM32Cube HAL 与 FreeRTOS 的典型集成方式（`HAL_GetTick()` 接到 RTOS 节拍、`HAL_xxx_CpltCallback` 弱回调在中断里运行、ISR 里调用 `...FromISR()` API 唤醒任务、ISR 优先级不得高于 `configMAX_SYSCALL_INTERRUPT_PRIORITY`）；ChibiOS 的 `mcuconf.h` 外设/DMA 选择与 `board.h` 的板级引脚命名惯例。如要作为决策依据，应另行抓取官方文档核实。

## 2. 参照一：ChibiOS/HAL（随 RTOS 发行的一等公民 HAL）

### 2.1 分层与组成（已核实）

- `hal.h` 先包含 `ccportab.h`、`osal.h`、`board.h`、`halconf.h`，末尾包含 `hal_lld.h` 和几十个驱动头（`hal_pal.h`、`hal_spi.h`、`hal_serial.h`、`hal_i2c.h`、`hal_gpt.h`、`hal_pwm.h`、`hal_wdg.h`、`hal_adc.h`、`hal_usb.h` …），另有"抽象接口"组（`hal_streams.h`、`hal_channels.h`、`hal_files.h`、`hal_mmcsd.h` 等）与"共享组件"（`hal_queues.h`、`hal_buffered_serial.h` 等）。
- 分层是 **HAL（通用 API/对象/队列/状态机） + LLD（每 MCU 家族的低层实现，`hal_*_lld.h`）**；SPI 甚至有两代 LLD（v1/v2）并存，由 `HAL_LLD_SELECT_SPI_V2` 选择。
- 初始化统一入口 `halInit()`；板级资源在 `board.h`，功能裁剪在 `halconf.h`（`HAL_USE_PAL/SPI/SERIAL/I2C/...` 默认 `FALSE`，用宏打开）。
- HAL 面向"可选 RTOS"：通过 **OSAL**（`osal.h`）适配 RT/NIL 或其它 OS；HAL 自身文档写明"out of the box support for RT and NIL RTOSes"。

### 2.2 驱动对象模型（以 `SerialDriver` 为例，已核实）

- **静态驱动对象 + 配置结构**：`SerialDriver` 含 VMT 指针、`_serial_driver_data`（输入/输出队列等）；配置用 `SerialConfig`。生命周期显式：`sdInit`/`sdObjectInit` → `sdStart(sdp, &config)` → `sdStop`，状态机 `UNINIT → STOP → READY`。
- **面向通道的虚方法表（VMT）**：`SerialDriverVMT` 继承 `BaseAsynchronousChannelVMT`，所以 `SerialDriver` 可被当作通用异步通道（`chnRead`/`chnWrite`）使用——即"具体外设驱动实现统一通道接口"，类似 Rust 里对 trait object/generic 的用法，但用宏与结构体首成员实现。
- **缓冲与流控**：默认 `SERIAL_BUFFERS_SIZE 16`；API 同时提供阻塞（`sdWrite`/`sdRead`）、带超时（`sdWriteTimeout(..., t)`，`TIME_IMMEDIATE`/`TIME_INFINITE`）、非阻塞（`sdAsynchronousWrite`/`sdAsynchronousRead`）、以及 `sdPutWouldBlock`/`sdGetWouldBlock` 查询；失败返回 `MSG_OK/MSG_TIMEOUT/MSG_RESET` 等消息码。
- **ISR 侧钩子**：每个字节进中断时调用 `sdIncomingDataI(sdp, b)` 入输入队列（I-class = 可在锁内/ISR 调用），发送由 `sdRequestDataI` 驱动。PAL 的 `_pal_isr_code(e)` 宏在中断里先调用注册的回调，再用 `osalSysLockFromISR()` + `osalThreadDequeueAllI(...)` 唤醒等待线程。

### 2.3 中断 / 并发 / 错误模型（已核实部分）

- API 成对出现：普通版（内部 `osalSysLock()` 加锁）与 **I-class**（后缀 `I`，要求调用方已持锁或在 ISR 中）——把"能不能在中断里调"编码进函数名。
- **等待 + 回调双模式**：如 PAL 事件既可 `palWaitLineTimeout` 阻塞等线程队列，也可 `palSetLineCallback`；由 `PAL_USE_WAIT`/`PAL_USE_CALLBACKS` 宏裁剪。
- 错误/返回码：`HAL_RET_SUCCESS`(=`MSG_OK`)、`HAL_RET_CONFIG_ERROR`、`HAL_RET_NO_RESOURCE`、`HAL_RET_HW_BUSY`、`HAL_RET_HW_FAILURE`、`HAL_RET_UNKNOWN_CTL`、`HAL_RET_IS_INVALID`；串口把 PE/FE/ORE/NE/BREAK 映射成 `CHN_*_ERROR`。

### 2.4 小结

ChibiOS 的 HAL 是**与内核同仓发行、和内核通过 OSAL 解耦的完整驱动框架**：驱动对象、状态机、队列、回调/线程唤醒、超时、错误码、编译期裁剪、板级配置全都有。代价是 C 宏 + 全局静态对象 + 大量条件编译，与内核/OSAL 耦合紧密。

## 3. 参照二：FreeRTOS 生态（内核**不带** HAL）

### 3.1 已核实事实

- FreeRTOS-Kernel 仓库顶层只有内核源码、`include/`、`portable/`（编译器/架构移植层）、示例；README 明确 "kernel source/header files and kernel ports only"。**没有 HAL、没有外设驱动目录、没有设备模型**。
- `FreeRTOS/FreeRTOS` 仓库的 `FreeRTOS/` 下是 `Source`（内核子模块）、`Demo`、`Test`、`License`——厂商外设 HAL（如 STM32Cube HAL）只出现在各自的演示工程/厂商 SDK 里，不属于 FreeRTOS 本体。
- 曾经的 FreeRTOS-Plus-IO（POSIX 风格 `read/write/ioctl` 外设驱动框架）：GitHub 上 `FreeRTOS/FreeRTOS-Plus-IO` 仓库与 freertos.org 对应页面本次抓取均为 404，**其现状未核实**。

### 3.2 因此 FreeRTOS 的"外设抽象"实际模式（部分为背景常识，标注）

- 外设驱动由**芯片厂商 HAL/SDK** 提供（STM32Cube HAL、NXP MCUXpresso SDK、ESP-IDF 驱动等），FreeRTOS 只占"任务/队列/信号量/中断衔接"那一层。
- RTOS 与驱动的**唯一契约是中断边界**：移植层接管 SysTick/PendSV/SVC；外设 ISR 里若调用 RTOS API 必须用 `...FromISR()` 版本，且优先级不高于 `configMAX_SYSCALL_INTERRUPT_PRIORITY`；驱动完成回调（常见为弱符号 `HAL_xxx_CpltCallback`）里只做最小动作，再唤醒任务。
- 好处：内核极小、与硬件彻底解耦（同内核可在任何带移植层的 MCU 上跑），内核自身可用 CMock 做单元测试（README 顶部有 CMock Unit Tests 徽章）。
- 坏处：**没有跨厂商的统一外设抽象**；应用要同时面对内核 API、厂商 HAL API 和中间件，可移植性取决于厂商 HAL 的一致性；超时/错误/并发语义由各厂商 HAL 自定。

## 4. 对比总表

| 维度 | ChibiOS/HAL | FreeRTOS 生态 | KestrelOS 现状（`adeda0a`） |
| --- | --- | --- | --- |
| HAL 归属 | 与内核同仓、官方维护、版本 9.1.0 | 内核无 HAL；由厂商 SDK/中间件提供 | 自研 `src/hal/`（选型 A：`embedded-hal` 1.0 trait + 自研 trait）；无 `src/drivers/` |
| 分层 | 应用 → HAL API → LLD → 寄存器；HAL 经 OSAL 依赖可选 RTOS | 应用 → 厂商 HAL → 寄存器；RTOS 只管调度/同步 | `user/` → `src/hal/`（trait 门面 + `stm32f4` 绑定 + `mock`）→ `src/platform/stm32f4/*`（手写寄存器）；`src/kernel`/`src/arch` 不依赖 HAL（`run.sh --check` 强制） |
| 抽象手段 | C 宏 + 结构体 + 函数指针 VMT + 全局静态驱动对象 | 厂商 C 库函数 + 弱回调 | Rust trait（`embedded-hal` 1.0 + 自研 `serial`/`dma`/`irq`）、所有权/借用、`HalError` 统一错误、`Copy` 句柄 `GpioPin`/`Spi`/`Serial` 等 |
| 编译期裁剪 | `halconf.h` 的 `HAL_USE_*`（默认 FALSE）；LLD 选择宏 | 厂商 HAL 的模块宏 | Cargo feature：`hal`（默认开、`hw.sh` 实机构建带）、`platform-stm32f4xx`、`selftest`/`app`/`realtime`/`negative` 等；`cfg` 决定 `hal::stm32f4` 是否编译 |
| 初始化/生命周期 | `halInit()` 统一；驱动 `init/start/stop` + 状态机（UNINIT/STOP/READY） | 厂商 `HAL_Init()`/`MX_xxx_Init()` 由 CubeMX 生成 | 无统一 init 入口：各驱动 `init()` 构造句柄（如 `Spi::init`、`Serial::init`、`spi_device(bus, cs_pin)`）；无 stop/deinit、无状态机 |
| 引脚/板级描述 | `board.h` 定义板级线/引脚；PAL 端口/焊盘 API | CubeMX 生成的引脚配置写在工程里 | 引脚是 `Pin::new(Port, n)`（`Copy` 的抽象标号），声明在 `user/my_led.rs` 与 `src/selftest.rs`；无板级描述文件、无资源独占 type-state |
| 并发/共享 | 驱动对象内部加锁（普通 API）与 I-class API 成对；同一驱动可多线程安全访问 | 靠 RTOS 互斥量 + 厂商 HAL 句柄锁（`__HAL_LOCK` 等） | 靠 Rust 所有权：`CsSpiDevice` 独占总线句柄 + 片选；同一外设的 `Serial`/`Spi` 句柄是 `Copy` 寄存器句柄，**不提供跨任务互斥**；无共享总线仲裁 |
| 中断驱动 I/O | 完整：ISR 入队/出队 + 回调 + 线程唤醒 + 超时 | 厂商 HAL 中断 API + 回调，再经 `FromISR` 唤醒任务 | **只有轮询**：`Spi::transfer_byte(wait TXE/RXNE)`、`Serial::read/write` 自旋上限、`I2c` 标志轮询；`nvic::enable` 是裸 API；**无中断驱动收发**；`hal::DwtDelay` 忙等 |
| 超时语义 | 统一 `sysinterval_t` / `TIME_IMMEDIATE` / `TIME_INFINITE`，返回 `MSG_TIMEOUT` | 由厂商 HAL 各自定义（`HAL_GetTick` 超时等） | 各驱动内部固定自旋上限（`2_000_000`/`5_000_000` 等），`Serial::with_spin_limit` 可调；`HalError::Timeout` 统一上报。**无调用方传入超时参数** |
| 错误模型 | `HAL_RET_*` 7 种 + `MSG_*` | 厂商 `HAL_StatusTypeDef`（OK/ERROR/BUSY/TIMEOUT） | `HalError::{Busy,Timeout,NoAck,Bus,Config,Unsupported}`，并按 embedded-hal 各 trait 的 `kind()` 映射（如 `NoAck → NoAcknowledge(Address)`、`Timeout → spi::Overrun`） |
| DMA | 在 LLD 内部对应用透明（SPI/I2C 等可配 DMA 流），缓冲由驱动/应用约定 | 由厂商 HAL 的 `_DMA` 变体与回调提供 | 仅 `hal::dma::MemCopy`（F4 `DmaMem2Mem` → DMA2 MEM2MEM 内存到内存，`m7.dma_mem2mem`/`hal_stm32f4 dma=true` 已验证）；**外设方向 DMA（USART/SPI + DMA）未接入 → `NOT VERIFIED`** |
| 测试/mock | 以硬件/仿真为主，无官方 mock 门面 | 内核自身 CMock 单测；驱动无统一 mock | `hal::mock::*`（平台无关：`MockPin` 带历史、`MockSpiBus` 回环+故障注入、`MockI2c` 假从机 0x50、`MockUart`、`MockDelay`、`MockDma`、`MockIrq`）；断言 `hal.mock_traits` 在 QEMU ARM 与 F405 实机均跑；实机断言 `m7.hal_stm32f4` 只走 `hal::stm32f4`（不拿 mock 冒充硬件） |
| 可移植性 | 同 API 覆盖多 MCU 家族（STM32/GD32/NXP/…由 LLD 支持） | 同内核 + 各厂商 HAL | HAL trait 跨平台；实现目前仅 STM32F4（F405 实机验证，F407 未测）与 mock；H743/RISC-V 无 HAL 实现（`NOT VERIFIED`/不适用） |
| 异步 | 无（阻塞 + 回调/事件） | 无（同步内核） | 无（`embedded-hal` 同步 trait；`embedded-hal-async` 未引入） |
| 许可 | ChibiOS/HAL Apache-2.0 | MIT（内核）；厂商 HAL 各异 | AGPL-3.0-only（项目）；依赖 `embedded-hal`（MIT/Apache-2.0） |

## 5. KestrelOS 差距清单（G）

> 状态列：✅ 已对齐 / 🟨 部分 / 🟥 缺项。优先级为建议（P0 最急），**未授权前不实施**。

| 编号 | 差距 | 参照 | 影响 | 建议优先级 |
| --- | --- | --- | --- | --- |
| G1 | **`src/drivers/` 层为空**：`user/my_led.rs` 直接用 `hal::{OutputPin…}`，没有"芯片无关器件驱动"层 | ChibiOS 的通道/驱动对象、FreeRTOS 的厂商外设驱动 | 分层规范 `Application → Drivers → HAL` 形式存在但 Drivers 缺位；器件初始化序列（IMU/Flash 等）尚无落点 | P1 |
| G2 | **无中断驱动 I/O**：UART/SPI/I2C 全是轮询；`nvic::enable` 只有裸 API，没有"驱动注册 ISR → 收/发缓冲 → 唤醒任务"的链路 | ChibiOS `sdIncomingDataI`/`sdRequestDataI` + 队列 + `osalThreadDequeueAllI`；FreeRTOS ISR→`FromISR`→任务通知 | 高速/低延迟外设不可用，CPU 空转；`m7.uart_loopback`、I2C `write/read` 等也缺可验证路径 | P0 |
| G3 | **无调用方超时 / 无异步非阻塞 API**：只有内部自旋上限；没有 `write_async`、`would_block` 查询 | ChibiOS `sdWriteTimeout`/`sdAsynchronousWrite`/`sdPutWouldBlock` + `TIME_IMMEDIATE/TIME_INFINITE` | 应用无法限定等待时间或做非阻塞收发；与 RTOS 任务协作能力弱 | P1 |
| G4 | **无并发/共享保护**：HAL 句柄是 `Copy` 的薄封装，跨任务同时用同一 USART/SPI 无编译期或运行期保护；`CsSpiDevice` 只靠独占所有权 | ChibiOS 普通 API 内部加锁 + I-class 区分 | 多任务共享外设容易数据竞争（Rust `Copy` 句柄让"同一外设多个可变句柄"成为可能） | P1 |
| G5 | **无统一初始化/生命周期**：无 `hal::init()`、无 `start/stop` 状态机；时钟/GPIO AF/外设时钟由各 `init()` 自行开启（H4–H9 驱动内已含 `rcc` 使能） | ChibiOS `halInit()` + `sdStart/sdStop` + `SD_UNINIT/STOP/READY` | 初始化顺序分散在用户代码；缺少停止/复位路径与"未初始化即使用"防护 | P2 |
| G6 | **无板级描述（Board/PAL 层）**：引脚写死在 `user/` 与自测里；没有 `board.h` 等价物 | ChibiOS `board.h` + PAL（`palSetLineMode`/`palReadLine`/`PAL_MODE_*`） | 换板要改用户代码；LED/按键等板级事实无法集中管理 | P2 |
| G7 | **错误模型偏粗**：`HalError` 6 个变体、且映射到 embedded-hal 的 `kind()` 有损（`Timeout → spi::Overrun`） | ChibiOS `HAL_RET_CONFIG_ERROR/NO_RESOURCE/HW_BUSY/HW_FAILURE/...` | 调用方难以区分"忙/无资源/超时/硬件故障" | P2 |
| G8 | **DMA 仅内存到内存**：外设方向（USART TX/RX、SPI TX/RX）未接入，缓存一致性/缓冲位置约束只在文档 | ChibiOS LLD 内建 DMA；FreeRTOS 由厂商 HAL `_DMA` 变体 | SPI/UART 高速吞吐无法用 DMA；与中断驱动 I/O 一起是外设可用性的短板 | P2 |
| G9 | **可移植面窄**：HAL 实现只有 STM32F4（F405 实机；F407 仅编译）；H743/RISC-V 无实现 | ChibiOS 多家族 LLD；FreeRTOS 内核多移植 | 换 MCU 需重写 `hal::` 平台绑定（trait 面可复用） | P3 |
| G10 | **无形式化资源所有权**：`Pin` 是 `Copy` 标号，同一引脚可被重复 `init_*`；无 type-state 的引脚复用检查 | ChibiOS 不解决（C 语言）；Rust 生态常以 HAL type-state 解决 | 非法复用只能运行时发现（或靠约定）；不影响当前功能 | P3 |
| G11 | **HAL 实机覆盖面**：F405 debug 自测 / `--neg` / release QEMU（HAL 接入后未重跑）/ F407、H743 的 HAL 均未复测 | — | 证据矩阵有空洞（已如实标 `NOT VERIFIED`） | P2 |
| G12 | **已有且做得好的**：trait 抽象与 mock/实机分离、`HalError` 统一、纯度检查（kernel/arch 不依赖 HAL、门面与 mock 不含寄存器）、`SpiDevice` 片选组合层、`CsStats` 诊断计数 | — | 保持，不需要学 ChibiOS 的宏/VMT/全局对象 | ✅ |

## 6. 建议（只列选项与代价，等待授权）

**可借鉴（与当前 Rust/嵌入式方向一致）**

1. **中断驱动 I/O 的"最小 ISR"契约**（对齐 ChibiOS `sdIncomingDataI`/`_pal_isr_code` 与 FreeRTOS `FromISR` 原则）：ISR 只做"搬一个字节/清标志/入环形缓冲或置原子计数"，唤醒任务的工作交给内核已有机制（信号量/通知/队列）；HAL 不直接调用内核调度函数，保持"内核不依赖 HAL、HAL 也不反向依赖内核"的单向依赖。→ 对应 G2。
2. **超时语义显式化**：在自研 `serial`/`dma`/`irq` 或平台绑定层增加调用方可传的超时参数（`Option<u32>` 微秒/周期数），错误仍归 `HalError::Timeout`。→ G3。
3. **驱动对象所有权收敛**：把 `Copy` 句柄改成不可复制（move-only）或带 `&mut` 借用，使"同一外设不能同时被两个任务持有"在编译期成立；跨任务共享要求用内核 `Mutex` 包装。属**破坏性 API 改动**，需先评估。→ G4。
4. **`src/drivers/` 最小切片**：先落一个只依赖 `hal::{SpiDevice, OutputPin, DelayNs}` 的器件驱动骨架 + mock 测试，明确"drivers 只依赖 hal trait、不碰寄存器/平台名"。→ G1。
5. **`src/board/` 或 `board.rs` 板级常量**（LED/按键/片选/外设实例的板级命名），用户代码引用板级名而非裸 `Pin::new`。→ G6。

**不建议照搬**

- ChibiOS 的宏 + 全局静态驱动对象 + 函数指针 VMT + 大量 `#if HAL_USE_*`：与 Rust 类型系统、所有权和 Cargo feature 重复且更弱。
- 把 OSAL/互斥锁直接嵌进 HAL：KestrelOS 内核是自研的，HAL 应与内核保持零依赖（现有纯度检查正是这条）；跨任务互斥应由应用/`src/drivers` 用内核 `Mutex` 组合。
- FreeRTOS 式"外设全靠厂商 HAL"：会失去跨平台统一抽象，与选型 A 冲突。可以借鉴的是其内核与硬件解耦的纪律与单测文化。

**FreeRTOS-Plus-IO**：本次无法核实其现状（页面 404），不纳入建议；若需要，可另行检索归档资料后再评估。

## 7. 待项目负责人决策的点

| # | 问题 | 选项 |
| --- | --- | --- |
| Q1 | 下一项授权范围 | A：中断驱动 USART（TXE 可无接线实机验证，RXNE 需 PA9–PA10 短接）／B：`src/drivers/` 最小切片／C：超时/非阻塞 API ／D：只保留本报告不改代码 |
| Q2 | `src/hal/` 是否允许 HAL 感知内核（用于 ISR→任务唤醒） | 维持"零依赖"（ISR 只置标志，任务轮询/由驱动层回调唤醒）／允许 `hal` 可选依赖 `tasks` 的通知 API |
| Q3 | `Copy` 句柄是否改为独占所有权 | 保持兼容（文档约定）／破坏性收紧（需迁移 `user/` 与自测） |
| Q4 | 是否新增 `src/board/` 板级层 | 是（板级引脚/实例集中声明）／否（留在 `user/`） |
| Q5 | 错误模型是否细化 | 保持 `HalError` 6 变体／增加 `NoResource`、`Hardware` 等并同步 embedded-hal 映射 |
| Q6 | 提交方式 | 继续在 `main` 上提交并推送（需明示授权）／只本地提交／建分支/PR |

## 8. 本轮改动范围

- 只新增本文件并把指针写入 `STATUS.md`、`docs/development-roadmap.md`、`docs/context-checkpoint.md`、`KestrelOS_handover.md`、`CHANGELOG.md`；**没有改任何代码、测试、脚本或缺口清单之外的设计**。

## 9. 参考链接

- ChibiOS/HAL 产品页：<https://www.chibios.org/dokuwiki/doku.php?id=chibios:products:hal:start>
- ChibiOS `os/hal/include/hal.h`：<https://raw.githubusercontent.com/ChibiOS/ChibiOS/master/os/hal/include/hal.h>
- ChibiOS `os/hal/include/hal_pal.h`：<https://raw.githubusercontent.com/ChibiOS/ChibiOS/master/os/hal/include/hal_pal.h>
- ChibiOS `os/hal/include/hal_spi.h`：<https://raw.githubusercontent.com/ChibiOS/ChibiOS/master/os/hal/include/hal_spi.h>
- ChibiOS `os/hal/include/hal_serial.h`：<https://raw.githubusercontent.com/ChibiOS/ChibiOS/master/os/hal/include/hal_serial.h>
- FreeRTOS-Kernel 仓库：<https://github.com/FreeRTOS/FreeRTOS-Kernel>（README 与顶层目录）
- FreeRTOS 仓库 `FreeRTOS/` 目录：<https://github.com/FreeRTOS/FreeRTOS/tree/main/FreeRTOS>
