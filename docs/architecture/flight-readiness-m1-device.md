# M1-6 设计说明：设备与驱动生命周期

> 状态：**部分实现（2026-12-28 01:26）**。统一健康状态机已实现并在 H743 实机断言；
> 真实设备的掉线/重初始化需要人工拔插，**未做**（`NOT VERIFIED`）。

## 1. 已有什么（复用）

| 能力 | 位置 |
| --- | --- |
| 外设/引脚/流所有权 | `hal::PeripheralClaim` / `PinClaim` / `StreamClaim`（`hal::dma::StreamClaim`） |
| 共享总线并发 | `hal::SharedI2c` / `SharedSpiBus`（带锁与超时统计） |
| I2C 总线恢复 | `hal::stm32f4::i2c::recover()`（F4 实机通过）；H743 未做 |
| 驱动级错误状态 | DPS310 驱动 `recover()`/`Error`（F405 板实机通过） |
| 统一错误类型 | `hal::HalError`：`Busy/Timeout/NoAck/Bus/Config/Unsupported/Overrun`（同时满足 SPI/I2C/digital/embedded_io trait 的错误映射） |
| SPI DMA 资源释放 | `Spi::transfer_dma` 成功/失败统一收尾；实机 `streams_off=true`、恢复后可用 |

## 2. 本轮新增：`src/hal/device.rs`

- `DeviceState { Online, Degraded, Offline }`（`name()` 返回状态名）。
- `DeviceStats { name, state, ok_count, error_count, timeout_count, consecutive_errors, recover_attempts, recover_ok }`。
- `DeviceMonitor::new(name, offline_threshold)`（`const fn`，可静态放置）：
  - `note_ok()`：成功 → 连续错误清 0、状态 Online；
  - `note_error(HalError)`：错误 → 连续错误 +1，达到阈值 → Offline，否则 → Degraded；
    其中 `Timeout` 单独计入 `timeout_count`；
  - `should_recover()`：Degraded / Offline 时 `true`（驱动据此执行重初始化）；
  - `note_recovered(ok)`：重初始化结果，成功回 Online 并清连续错误，失败保持 Offline；
  - `stats()`：统计快照。
- 无堆、无锁（原子量）、`!Copy`；不直接操作硬件——**重初始化动作由驱动执行**。

### 状态机

```text
Online ──(连续错误 < 阈值)──▶ Degraded ──(连续错误达到阈值)──▶ Offline
  ▲                              │                               │
  └── note_recovered(true)/note_ok ┴──── note_recovered(true) ────┘
```

## 3. 实机结果（H743，2026-12-28 01:25，106/106）

证据：`docs/evidence/h743-m1-device-106-of-106-20261228-0125.log`

```text
[m1-dev] state_machine: online=true deg1=true deg2=true offline=true still_offline=true
         back_online=true degraded_again=true cleared=true
         stats(ok=3 err=4 timeout=2 consec=0 recover=1/2)
[通过] m1.device_health_state_machine
```

覆盖：Online→Degraded（未达阈值）→Offline（第 3 次连续错误）→重初始化失败仍 Offline→
重初始化成功回 Online→再错回 Degraded→`note_ok` 清连续错误；`timeout_count` 单独计数。

## 4. 未完成 / NOT VERIFIED

- **真实设备掉线/重初始化**：需要人工拔插/断电（H743 上只有 SPI3 NAND 通路；DPS310 在
  F405 板上且未接线）→ `NOT VERIFIED`。
- H743 **I2C `recover()`** 未实现（F4 有）。
- 统一 `DeviceMonitor` 与现有驱动（DPS310、W25N01GV、I2C 器件）的**全面接入**未做：
  只在 API 层提供了状态机与自测；驱动里仍各用自己的错误处理。
- 总线级「多设备共享时的掉线隔离」未做。
- DMA 流/引脚等资源在设备离线后的回收策略未定义（当前由 `StreamClaim` 的 RAII 持有）。
