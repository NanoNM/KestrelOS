# M3-3 HAL 成熟化（等待语义 / UART 帧配置 / 阻塞读 / DMA 生命周期与错误）

> 日期：2026-12-23 ｜ 状态：已实施并在 F405 实机验证 ｜ 基线：`refactor/architecture-m1`
> 依据：`docs/architecture/m3-hal-audit.md`（M3-0 审计）中「阻塞语义不统一」「UART 仅 8N1」
> 「DMA 生命周期偏管理级」「Timer PWM/捕获缺失」四项。

## 1. 改动

### 1.1 统一等待语义（`src/hal/block.rs`，新模块）

M3-0 审计指出：HAL 里的等待都是"自旋到某个上限"（`spin_limit`），但文档写着"阻塞读/阻塞写"。
M3-3 把语义拆开、写进类型里：

| 模式 | 是否让出 CPU | 可用在 ISR | 含义 |
| --- | --- | --- | --- |
| `WaitMode::Spin { limit }` | **否** | 是 | 有界自旋：最多 `limit` 次轮询，超时 `Err(Timeout)`；**不是阻塞** |
| `WaitMode::Block { timeout }` | **是** | **否**（返回 `Err(Config)`） | 任务阻塞：按系统节拍让出 CPU，超时按 tick 计 |

- `wait_until(pred, mode)` / `wait_until_timed(pred, mode)`（返回用时节拍）；`SPIN_LIMIT_DEFAULT = 2_000_000`。
- `Block` 在 ISR 里**拒绝**而不是静默退化成自旋；`Block` 是"按节拍轮询谓词的阻塞等待"，不是事件驱动唤醒
  （事件驱动见 1.3 的 `Serial::read_block`）。
- `hal::serial::{Read, Write}` 的文档改正为**有界自旋**（旧注释误称"阻塞读/阻塞写"，M3-0 审计 H 项）；
  `Serial::spin_limit` 默认值改用 `SPIN_LIMIT_DEFAULT`。

### 1.2 UART 完整帧配置（M3-1 `UartConfig` 扩展）

- `platform::config::UartConfig` 新增 `word_bits: WordBits{8,9}`、`parity: Parity{None,Even,Odd}`、
  `stop_bits: StopBits{1,2}`，构造器 `with_word_bits/with_parity/with_stop_bits` 与 `is_8n1()`；
  `UartConfig::new(baud)` 仍是 8N1（旧调用方不变）。
- `platform::stm32f4::uart::init_cfg(inst, tx, rx, cfg)` 写 `CR1.M/PCE/PS` 与 `CR2.STOP`
  （`OVER8` 固定 0，BRR 算法不变）；`init(baud)` 委托之；`Uart::cr2()` 读回；新增 `UartError::Config`。
- `hal::stm32f4::Serial::init_with` 走 `init_cfg`；新增 `Serial::frame() -> (CR1, CR2)` 读回。
- 边界（如实）：9 位字长 + 校验时，最高位由硬件替换为校验位（RM0090 §30.6.4），即"8 数据 + 校验"；
  `OVER8` 不暴露；硬件流控（RTS/CTS）未做。

### 1.3 任务级阻塞 I/O（事件驱动）

- 每实例一个 `RX_EVENTS: Event`：USART ISR 在把字节推进 RX 环后 `set_from_isr(bit0)`；
  `Serial::enable_rx_interrupt`/`disable_interrupts` 会清该位（避免上次会话遗留的通知造成空唤）。
- `Serial::read_block(buf, Timeout) -> Result<usize, HalError>`：环空时任务**真正阻塞**
  （内核 `Event::wait`，超时按节拍），ISR 唤醒后重试；未启用 RX 中断时返回 `Err(Config)`
  （没有唤醒途径就不假装阻塞）。返回"当前已可取的字节（≥1）"，与 `Read::read` 语义一致。
- `Serial::tx_flush_block(Timeout)`：`WaitMode::Block` 的节拍轮询式阻塞。**如实说明**：USART 发送完成
  （TC）目前没有接中断源，所以这是"节拍轮询的阻塞"，不是事件驱动；旧的自旋版 `tx_flush` 保留。

### 1.4 DMA 生命周期与错误处理

- `platform::stm32f4::dma::Stream::abort_checked(spin_limit) -> Result<(), DmaError>`：清 `EN`、
  有界等 `EN` 读回 0、清标志；上限内 `EN` 未清零返回 `Err(Timeout)`（旧 `abort()` 静默忽略，
  仍保留并委托之）。
- `hal::stm32f4::DmaMem2Mem::abort_checked()` 与 `diagnostics() -> (CR, NDTR)`；
  `Spi::cr2()`/`Spi::dma_claimed()` 诊断。
- **修 `dma.rs::flag_mask()`（真 bug，见 §3.1）**：`HISR/HIFCR` 的 stream6/7 标志组在 bit16/22，
  不是 `slot*6`。
- 错误路径统一到 `HalError`：`Config`（参数/CCM）、`Timeout`、`Bus`（TE/FE/DME 标志）。

### 1.5 取证基础设施（`src/rtt.rs`、`scripts/hw.sh`）

- `src/rtt.rs`：上行缓冲 8192 → **16384** 字节（见 §3.2；F4 上在 CCM，不占 SRAM）。
- `scripts/hw.sh`：selftest 模式下"一次 attach 没拿到结论行"就重连，最多 3 次尝试
  （原来只对 KI-037 的 `Exception` 签名重连）；每次尝试的输出按 `===== probe-rs attach 尝试 N/M =====`
  分段写进同一日志。**判定口径不变**：仍只认固件自己打印的「自测结论：全部通过」且日志无失败行。

### 1.6 自测新增断言（4 条，不改既有判据）

| 断言 | 范围 | 判据要点 |
| --- | --- | --- |
| `hal.wait_semantics` | `hal` feature（QEMU ARM mock + F4 实机；RISC-V 自测不启用 `hal`，不在其中） | Spin 超时/成功；Block 立即返回耗时可忽略；Block 谓词第 4 次检查才真时**确实睡掉 ≥2 拍**；Block 超时用时 3..=6 拍；`is_blocking()` 区分两种模式 |
| `m3.uart_frames` | F4 实机 | 9E2（`CR1.M/PCE/PS`、`CR2.STOP=10`）→ 8O1（`PS=1`）→ 恢复 8N1，BRR 不变，且不占 DMA 流 |
| `m3.uart_block_read` | F4 实机 | 未开 RX 中断 → `Err(Config)`；开中断后无数据 `read_block(Ticks(3))` → `Err(Timeout)` 且耗 ≥2 拍；半双工自收 write 4 字节 → `read_block` 取回同样 4 字节；`tx_flush_block` 成功 |
| `m3.dma_lifecycle_errors` | F4 实机 | USART DMA：非 USART1 `write_dma` → `Err(Unsupported)` 且不占流；RX 中断模式下 `read_dma` → `Err(Busy)` 且 CR3 的 DMAT/DMAR 为 0、不占流；`DmaMem2Mem`：claim→重复占用被拒→`abort_checked` 成功且 EN=0/NDTR=0→长度不匹配/空缓冲 `Err(Config)`→正常拷贝数据相等且结束后 EN=0/NDTR=0→`close()` 后可重占；DMA1 请求 MEM2MEM 被拒 |

## 2. 验证

| 环境 | 结果 | 说明 |
| --- | --- | --- |
| QEMU ARM（`./run.sh --check --selftest`） | **45/45**（含三项纯度检查） | 原 44 + `hal.wait_semantics`（M3-2 新增的断言保留） |
| QEMU RISC-V（`./run.sh --arch riscv --selftest`） | **35/35** | 计数不变：RISC-V 自测不启用 `hal`，`hal.wait_semantics` 不在其中 |
| F405 实机 release（`scripts/hw.sh --chip f405 --selftest`） | **64/64** | 原 60 + 4 条；日志 `docs/evidence/f405-release-selftest-64-m3-3-2026-12-23.log`（`尝试 1/3`，一次通过） |

调试过程的 9 次中间运行日志在 `docs/evidence/m3-3-dev/`（含失败现象与修复对照，非正式证据）。

## 3. 过程中发现并修掉的缺陷

### 3.1 `dma.rs::flag_mask()` 标志组偏移错（固件驱动缺陷）

STM32F4 的标志寄存器布局（RM0090 §10.5）：`LISR/LIFCR` 的 stream0..3 在 bit0/6/12/18；
`HISR/HIFCR` 的 stream4/5 在 bit0/6，**stream6/7 在 bit16/22**（bit12..15 保留）。
旧实现一律按 `(index%4)*6` 计算，导致：

- stream 6/7 读不到/清不到自己的标志 → MEM2MEM 拷贝（数据已搬完）却 `wait_done` 超时；
  USART1 TX 用的 stream 7 被 M2 判为 "TCIF 不置位"（`docs/architecture/m3-0` 记录为 NOT VERIFIED 的现象）；
- 修好后 M2 的 `m2_dma_dataplane` 诊断从 `exchange/write/read` 全 `Err(Timeout)` 变为
  `write=Ok(()) read=Ok(1) exchange=Err(Bus)`（该断言本身仍是"诊断不判定"，不改变其 NOT VERIFIED 口径）。

### 3.2 RTT 上行缓冲 8 KiB 被填满导致日志截断（取证基础设施缺陷）

M3-3 新增断言后，一次启动的 RTT 输出超过 8 KiB；调试器刷新稍慢时环被填满，`write()` 丢弃后续
整条消息（实机日志在 ~8 KiB 处截断、没有结论行，表面上看像固件挂死）。F4 上该缓冲在 CCM
（仅 CPU 与调试器可访问，CCM 还有 36 KiB 余量）→ 改为 16 KiB。**这是取证基础设施问题，不是 HAL
行为改变**。

### 3.3 `scripts/hw.sh` 的 selftest attach 重试放宽

原来只在 KI-037 的 `Exception` 签名时重连；这次遇到的是 RTT 会话停摆（无 `Exception`、attach
进程还活着、日志停在 ~8 KiB）。改为"没有结论行就重连一次（最多 3 次尝试）"；每次尝试分段保存。

## 4. Timer PWM / Input Capture 评估（结论：**暂不实现**，阻塞于硬件事实）

现状：`hal::timer::Timer` trait 只描述时基（`start_oneshot/start_periodic/stop/is_running/fires/counter`），
`platform::stm32f4::timer` 只有 TIM2..5 时基（ARR/PSC/DIER/SR）。**没有通道/CCR API**。

在 STM32F4 上要实现需要的硬件事实（RM0090 §20）：

| 能力 | 需要的寄存器/机制 | 现状 |
| --- | --- | --- |
| PWM 输出 | 通道模式 `CCMRx.OCxM = PWM1/PWM2`、`CCER.CCxE/CCxP`、`CCRx` 占空、`ARR` 周期、`PSC`；引脚要配成对应 `TIMx_CHy` 的 AF | 缺通道 API；`pinmux.rs` **没有** TIM 的 AF 表项；`boards/kestrel_f405/pins.rs` 未声明任何 PWM 引脚（LED/按键/UART/SPI/I2C 都已占用） |
| 输入捕获 | `CCMRx.CCxS = TI1/TI2`、`CCER.CCxE/CCxP`、`CCRx` 捕获值、溢出用 UIF 计数扩展 | 同上；需要一个**外部边沿源**（F4 的 TIM 没有 OC→TI 的内部回环重映射） |
| 验证 | 配置寄存器读回 = L2（可以不用外设）；波形/边沿宽度 = L3（需要示波器或把 PWM 脚跳到捕获脚） | 无可用空闲引脚/跳线信息 |

**阻塞点（硬件事实，需确认后才能继续）**：

1. 这块 F405 板上，**有没有**某个 `TIMx_CHy` 引脚可用作 PWM 输出（不与 LED/按键/串口/SPI/I2C 冲突）？
   引脚号是多少？
2. 是否允许用跳线把该 PWM 脚接到另一个 TIM 捕获脚（做 L3 自收），或有示波器可测波形？

若得到答案，实施计划（不含在本阶段）：

- `platform::stm32f4::pinmux` 增 `af_for_timer(channel) -> u8`（唯一 AF 事实来源）；
- `platform::stm32f4::timer` 增通道级 API（`Channel::{Ch1..Ch4}`、`pwm_config`、`set_duty`、`capture_config`、`captured`）；
- `hal::timer` 增 `PwmChannel`（`enable/set_duty/disable`、`resolution_hz`）与 `InputCapture`（`wait_edge(Timeout)`、
  `last_capture`）；错误统一到 `HalError`；
- 自测：`m3.timer_pwm_config`（L2 读回：OCxM/CCER/CCR/ARR）与（若有跳线）`m3.timer_pwm_capture_loopback`（L3）；
  无跳线时 L3 明确记 NOT VERIFIED，不得写成通过。

## 5. 未做 / 后续（M3 之外）

- `Spi`/`I2c`/`HardwareTimer` 的等待仍是自旋（没有中断完成源）；`hal::block` 已提供 `Block` 模式，
  但迁移它们需要先有各自的中断/事件源（与 M2 的 "SPI 无中断模式" 结论相关）。
- USART TX 完成仍是节拍轮询式阻塞（TC 未接中断）。
- DMA 中断驱动的完成/回调未实现；USART1 DMA 数据面仍是诊断字段（`NOT VERIFIED`，本轮仅证明
  写通路不再超时）。
- 异步/Future、`embedded-io` 风格非阻塞 trait、H743 的对应改动未做。
- 硬件流控（RTS/CTS）、OVER8、7 位字长（STM32F4 无）不支持（如实记录）。
