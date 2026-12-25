# HAL 等待语义说明表（ARCH-PORT-001 S1 · P-13）

> 2026-12-25 ｜ 基线：`2507f8f` + S1 改动 ｜ 类型：**纯文档，不改变任何行为/签名**
> 目的：把"一次外设操作会等多久、在哪个上下文能用、超时返回什么"讲清楚，避免跨 MCU/跨驱动
> 语义漂移。所有结论来自当前源码（文件:行）。

## 1. 三类等待（只有三类，不要自行发明第四类）

| 类别 | 语义 | 单位 | 上下文 | 典型实现 |
| --- | --- | --- | --- | --- |
| **A. 有界自旋**（spin） | 轮询寄存器标志，达到上限次数后返回错误 | **次数**（不是时间） | 任务 / ISR 均可（ISR 里只能短、且要能接受失败） | `hal::block::wait_until(.., WaitMode::spin(n))`；各平台驱动内部 `wait_set/wait_clear/spin_limit` |
| **B. 可阻塞 + 超时**（block） | 让出 CPU 等条件，超时按内核 tick 计 | **tick**（1 tick = `1/tick_hz` 秒） | **仅任务上下文**；ISR 调用会被拒绝/`Busy` | `SharedI2c::transaction_timeout`、`BusLock::acquire_timeout`、`kernel` 同步原语 |
| **C. 驱动轮询**（poll） | 驱动自己"等一会儿再看一次"，循环次数有限 | 微秒间隔 × 次数上限 | 任务上下文（驱动通常跑在任务里） | DPS310 `PollPolicy{interval_us, max_attempts}` + `DelayNs` |

**规则**：任何新代码只能选这三类之一，并在文档/注释里写明是哪一类、上限多少。

## 2. 逐接口对照表

### 2.1 `hal::block`（统一入口）

| 接口 | 类别 | 上限 | ISR | 失败返回 | 位置 |
| --- | --- | --- | --- | --- | --- |
| `wait_until(pred, WaitMode::spin(n))` | A | `n` 次 | 允许 | `Err(HalError::Busy)`/`Timeout`（由 `pred` 语义决定，见实现） | `src/hal/block.rs:77` |
| `wait_until(pred, WaitMode::block(timeout))` | B | `timeout` tick | **拒绝**（ISR 中返回 `Busy`） | `Err(HalError::Timeout)` | `src/hal/block.rs:77` |
| `wait_until_timed(pred, spin_limit, timeout)` | A→B | 先自旋再阻塞 | 拒绝（阻塞段） | `Err(HalError::Timeout)` | `src/hal/block.rs:117` |
| `SPIN_LIMIT_DEFAULT` | — | `2_000_000` 次 | — | — | `src/hal/block.rs:36` |

### 2.2 GPIO / Delay

| 接口 | 类别 | 说明 |
| --- | --- | --- |
| `GpioOutput::set_high/set_low/toggle`、`GpioInput::is_high/is_low` | 无等待（同步单次寄存器访问） | 不阻塞、不重试 |
| `DwtDelay::delay_us/delay_ms` | 忙等（DWT 周期计数） | 在中断里也能用，但会占用 CPU（不是睡眠） |

### 2.3 SPI

| 接口 | 类别 | 上限/超时 | ISR | 说明 |
| --- | --- | --- | --- | --- |
| `SpiBus::write/read/transfer_in_place/flush` | A | 平台内部自旋上限（`src/platform/stm32f4/spi.rs` 的等待循环） | 允许（但慢） | 阻塞式轮询 |
| `Spi::transfer_dma(tx, rx)` | A（等待 DMA 完成） | 平台内部自旋；超时 → `Err(HalError::Timeout)` 且中止两流 | 不建议 | `src/hal/stm32f4.rs:629`；仅 SPI1、8 位、`tx.len()==rx.len()`，否则 `Unsupported`/`Config` |
| `CsSpiDevice::transaction(..)` / `SharedSpiDevice::transaction(..)` | A + **B（取总线锁）** | 取锁有界（`transaction_timeout` 可给 tick 超时）；总线操作本身是 A | **拒绝**（取锁是阻塞原语） | `src/hal/spi.rs:49/269`、`src/hal/lock.rs:98` |

### 2.4 I2C

| 接口 | 类别 | 上限/超时 | ISR | 说明 |
| --- | --- | --- | --- | --- |
| `I2c::transaction`、`I2c::write_read`（平台层） | A | 平台内部自旋 | 允许（慢） | `src/platform/stm32f4/i2c.rs` |
| `SharedI2c::device(addr).transaction(..)` | A + **B（取锁，无超时）** | 取锁无超时可给（`acquire()`） | **拒绝** | `src/hal/i2c.rs:132/161` |
| `I2cDevice::transaction_timeout(ops, Timeout)` | A + **B（有超时取锁）** | `Timeout::Ticks(n)` | **拒绝** | `src/hal/i2c.rs:161` |
| `SharedI2c::recover()/recover_timeout(..)` | A + B | SWRST + 重写配置；超时版本按 tick | 拒绝 | `src/hal/i2c.rs:110/118` |

### 2.5 UART（`Serial`）

| 接口 | 类别 | 上限 | ISR | 说明 |
| --- | --- | --- | --- | --- |
| `serial::Write::write`、`flush` | A | `spin_limit`（默认 `SPIN_LIMIT_DEFAULT`；`with_spin_limit(n)` 可改） | 允许（不推荐） | `src/hal/stm32f4.rs:1739/1747` |
| `read_block(..)` / `tx_flush_block(..)` | **B** | `Timeout` tick | **拒绝** | `src/hal/stm32f4.rs:1335/1389` |
| `try_read()` | 非阻塞（立即返回 `Option`） | — | 允许 | `src/hal/stm32f4.rs:1239` |
| `queue_write()/tx_flush()`（中断环） | A（非阻塞入队 + 有界 flush） | `spin_limit` | 允许 | `src/hal/stm32f4.rs:1268/1312` |
| `write_dma/read_dma/exchange_dma` | A（等待 DMA 完成） | 平台自旋；**数据面 NOT VERIFIED**（`STATUS.md`） | 不建议 | `src/hal/stm32f4.rs:1437/1517/1591` |

### 2.6 Timer / DMA / IRQ

| 接口 | 类别 | 说明 |
| --- | --- | --- |
| `HardwareTimer` 的 `start_oneshot/start_periodic/stop/counter` | 无等待（寄存器操作） | 回调在中断上下文，**不得**调用 B 类接口 |
| `DmaMem2Mem::copy_words`、`abort_checked`、`StreamClaim::claim` | A | 自旋等待完成；`in_ccm` 地址会被拒绝（F4 的 CCM 不能做 DMA） |
| `IrqLine::claim/enable/set_priority`、`ExtiInput::*` | 无等待（寄存器操作） | 可在任务/初始化上下文使用；handler 里只能做短事 |
| `hal::reclaim::install/sweep` | 无等待；**仅任务上下文登记** | 未安装 `in_isr` 的平台会失去 ISR 判别（H743 历史缺陷） |

### 2.7 Driver 层（以 DPS310 为例）

| 接口 | 类别 | 说明 |
| --- | --- | --- |
| `Dps310::read_raw/poll_raw/sample/poll_sample` | C（`PollPolicy`：`interval_us` × `max_attempts`） | 用 `DelayNs` 间隔重试；超限 → `Error::Timeout`/`NotReady`；**不依赖内核 `Timeout`** |
| `Dps310::init/recover/reset` | 寄存器操作 + C 类轮询 | 内部有 `RESET_WAIT_US`、`MEAS_MODE_SWITCH_DELAY_US` 的 `DelayNs` 等待 |

## 3. ISR 限制（硬规则）

1. **禁止**在 ISR 调用 B 类接口（`transaction_timeout`、`*_block`、`BusLock::acquire`）；`hal::block`
   与 `SharedI2c`/`BusLock` 会在 ISR 里返回 `Busy`/拒绝（依赖平台安装 `kernel::port::install_in_isr`）。
2. ISR 里允许 A 类（有界自旋）与无等待寄存器操作，但**必须**能接受失败并尽快返回。
3. ISR 里**不要**打印（`kprintln!` 会拉长中断时间，见 `src/console.rs` 文档）。
4. 驱动的 C 类轮询假定运行在任务上下文（`DelayNs` 忙等；不睡眠）。

## 4. 超时值的选择建议

| 场景 | 建议 | 依据 |
| --- | --- | --- |
| 寄存器握手（TXE/RXNE/BSY/标志） | 保持平台默认自旋上限，不额外调大 | `SPIN_LIMIT_DEFAULT` 是历史实测可用的值 |
| 共享总线取锁 | 用 `Timeout::Ticks(若干 tick)`（通常 ≤ 数十 ms） | 避免一个任务长期占用总线让整条链路饿死 |
| 器件就绪（DPS310） | `Config::default()` 的轮询（5 000 µs × 64 次） | 数据手册的测量时间上界（≤ 990 ms）由配置校验保证 |
| ISR | 只做短自旋或直接放弃 | 实时性 |

## 5. 边界（如实）

- 本表只描述**语义**，不承诺实测延迟数值；A 类的"次数"与时间的对应关系取决于编译器与时钟，
  需要实时性证据时用 `--realtime` 探针（仅实机）。
- H743/QEMU 平台目前没有 HAL 适配器（`port-001-audit-report.md` P-04），上表 B/C 类条目在那些平台
  只有 mock 实现；**实机等待行为待验证**。
- 若将来把 A 类改成"按时间上限"，属于行为变更，需单独立项（不在 S1）。
