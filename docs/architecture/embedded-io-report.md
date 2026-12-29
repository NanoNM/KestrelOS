# embedded-io 改造报告（1.0 P3）

> 任务书 §五「Serial 必须改造」。执行时间：Task 3（提交 `6038282`，2026-12-26）开始，
> 1.0 收尾阶段（分支 `release/1.0-completion`）复核并补本报告。
> 结论：**自建 Serial 的 I/O trait 已彻底移除，三个串口实现统一走 `embedded_io`**。

## 1. 改造前/后对比

| 项 | 改造前 | 改造后 |
| --- | --- | --- |
| 字节流接口 | 自建 `hal::serial::{Read, Write, Error, ErrorType}` | `embedded_io::{ErrorType, Read, Write, ReadReady, WriteReady}` |
| 错误类型 | 自建 `HalError`（无标准 trait 实现） | `HalError` 实现 `core::error::Error` + `embedded_io::Error`；Timeout→`TimedOut`、Bus→`InvalidData`、Config/Unsupported→`Unsupported` |
| F4 串口 | `Read/Write` 自研 trait | `impl embedded_io::{ErrorType,Write,Read,ReadReady,WriteReady} for Serial`（`src/hal/stm32f4/serial.rs:739..833`） |
| H7 串口 | （本轮新增） | `src/hal/stm32h743/serial.rs` 同样实现五个 trait（轮询） |
| Mock UART | 自研 trait | `src/hal/mock.rs` 的 `MockUart` 实现五个 trait |
| 依赖 | 无 | `Cargo.toml`：`hal = ["dep:embedded-hal", "dep:embedded-io"]`，`embedded-io = "0.7"`（optional） |
| 调用方 | `use crate::hal::serial::{Read as _, Write as _}` | `src/selftest.rs`（4 处）与 `src/selftest_storage.rs`（1 处）改为 `use embedded_io::{Read as _, Write as _};` |

自建 trait 的删除用 grep 可复核：全仓库 `trait (Read|Write|ErrorType)` 只剩 `src/hal/timer.rs` 的
`hal::timer::ErrorType`（硬件定时器门面，与串口无关）。

## 2. 保留的**非 I/O** 组件（不是重复 trait，用户 2026-12-26 决定保持现状）

`src/hal/serial.rs` 里保留：

| 组件 | 作用 | 为什么不用 `embedded-io` 替换 |
| --- | --- | --- |
| `RingBuffer<N>` | ISR→任务的 SPSC 环（ISR 生产、任务消费） | `embedded-io` 只有**同步字节流**接口，没有环形缓冲/ISR 语义；项目无 `alloc`，用无堆静态环 |
| `IoState<N,RX,TX>` + `service_irq` | 每实例中断状态机（RX/TX 环、错误计数、事件） | 同上；这是 F4 中断模式串口的共享状态机 |
| `SerialPort` trait | 芯片侧 ISR 原语（`irq_rx/irq_tx_ready/irq_write_tx/irq_set_enables`） | 标准 trait 没有"ISR 原语"这层；只有 F4 的 `UsartPort` 实现它 |
| `SerialFault` / `ErrorKind` / `RX_EVENT_BIT` | 错误分类与事件位 | 内核/IPC 侧语义，与 `embedded-io` 的错误类别不同层 |

`Serial` 同时提供：标准 `embedded_io` 轮询收发 + （F4）中断环模式 + （F4）DMA 接口。

## 3. 语义约定（重要，写进调用方须知）

1. **`embedded_io::Read::read` 是"有界自旋"**：等到 `RXNE` 或自旋上限后取最多 `buf.len()` 字节；
   超限返回 `Err(HalError::Timeout)`（不是 `Ok(0)`）。
2. **`Ok(0)` 只会在 `buf.is_empty()` 时返回**，不等于 EOF（串口没有 EOF 概念）。
3. 需要非阻塞时先查 `ReadReady::read_ready()`（只读 `ISR.RXNE`，不取数据）。
4. `Write::write` 逐字节等 `TXE`；写入 0 字节且 `buf` 非空 → `Err(HalError::Busy)`；`flush()` 等 `ISR.TC`。
5. F4 与 H7 的实现差异：F4 支持中断环（`enable_rx_interrupt` 等）；H7 只有轮询（无中断/无 DMA/无环）。
6. 任务/中断上下文限制沿用内核规则：`read`/`write` 是有界自旋，**不要在 ISR 里调用**。

## 4. 为什么**不**引入 `embedded-io-async`

- 任务书 §五 明确"不要求引入新的异步执行器"；KestrelOS 是同步 RTOS，没有 async 运行时。
- `embedded-io-async` 的 `Read/Write` 是 `async fn`（或 `impl Future`），要被调度器轮询就必须有
  executor（或手写 poll 状态机），这相当于新增一个执行模型。
- 已在 `docs/dependency-selection.md` 记为"未采用（接口层预留：`embedded-io` 同步 trait 是基础）"。
- 如果将来加 async 执行器，`embedded-io-async` 可作为第二层接口接在同一个 `Serial` 上（不需要
  改本轮的 `embedded_io` 实现）。

## 5. 验证（1.0 口径：编译验收为主）

| 组合 | 结果 | 日志 |
| --- | --- | --- |
| 05 F405 app（`hal`） | rc=0 | `docs/evidence/compile-logs/05-f405-app.log` |
| 06/07 F405/F407 selftest | rc=0 | 同上 |
| 08/09 H743 app/selftest | rc=0 | 同上 |
| 04/15 QEMU ARM（MockUart） | rc=0 | 同上 |
| 10/11 storage-all（含 `src/selftest_storage.rs` 的 `embedded_io` 用法） | rc=0 | 同上 |
| `examples/standalone-app`（公开 API 边界） | rc=0 | `14-standalone-app.log` |
| 串口真实收发/波特率/中断环/DMA | **NOT VERIFIED** | 无硬件 |

> 更早的实机证据（H743 release selftest 71/71 @`dba9255`、F405 89/89 @`eaef34a`）是在改造**之后**
> 跑的（改造提交 `6038282` 早于这些记录），但 1.0 阶段没有重新实机运行。

## 6. 遗留

1. H7 串口没有中断/DMA/环（`embedded_io` 层面可用，但实时性弱）；F4 有。
2. F4 串口的 DMA 数据面历史记录是 `Timeout`/`Err(Bus)`（`docs/known-issues.md`），**未验证**。
3. 没有 TX/RX 拆分句柄（`Serial: !Copy`，拆只在 `SharedSerial` 之类的上层做，当前没有）。
