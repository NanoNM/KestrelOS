# M3-3 F405 实机取证的开发迭代日志（保留，非正式通过证据）

本目录是 M3-3（HAL 成熟化）在 F405 实机上调试新断言时留下的**中间运行日志**，按时间顺序编号。
它们不是正式通过证据（正式证据是 `../f405-release-selftest-64-m3-3-2026-12-23.log`），
保留原因：其中两次真实暴露了**固件/驱动缺陷**与**取证基础设施缺陷**，删掉会丢掉定位过程。

| 迭代 | 结果 | 失败点 / 现象 | 随后做的事 |
| --- | --- | --- | --- |
| 1 | 62/64 | `m3.uart_block_read`（`empty_dt=0`：环里被前序测试残留字节干扰）、`m3.dma_lifecycle_errors`（SPI1 已被 M2 并发测试的静态 `SharedSpiBus` 占用 → `Spi::init` 失败；`DmaMem2Mem::copy_words` 返回错误但 `data_eq=true`） | 给 `rx` 加静默排空；SPI 改用 SPI2；给 DMA 拷贝加诊断 |
| 2 | 61/64 + `m2.uart_irq_ring` 失败 | `m3.uart_block_read` 读到错字节（`errs=2` 帧错、有残留字节）；把 M3-3 放到 M2 之前导致 M2 UART 计数被污染 | 加 `RX_EVENTS` 在 enable/disable 时清零；调整执行顺序 |
| 3 | 62/64 | 同上：`m3.uart_block_read` 数据错、`m3.dma` copy 超时 | 继续定位 |
| 4 | 中止（~8 KiB 截断） | 日志停在 `m2.irq_registry_and_exti` 附近，无结论行 | 误认为顺序问题；回退顺序 |
| 5 | 中止（~8 KiB 截断） | 日志停在 `m2_spi_probe2` 附近 | 定位到 RTT 上行环 8 KiB 被填满后 `write()` 丢弃后续消息（`src/rtt.rs`），改为 16 KiB |
| 6 | 62/64 | 恢复完整日志后：`m3.dma_lifecycle_errors` `copy=Err(Timeout)` 但 `data_eq=true` → **定位到 `dma.rs::flag_mask()`**：`HISR/HIFCR` 的 stream6/7 标志组在 bit16/22（bit12..15 保留），旧代码按 `slot*6` 算，读不到 TCIF | 修 `flag_mask()`（先按 index<4 分低/高寄存器再分组） |
| 7 | 中止（~8 KiB 截断） | 再一次被 RTT 环截断（当时 16 KiB 尚未生效的旧构建） | — |
| 8 | 62/64 | 16 KiB 生效后完整：`m3.uart_block_read` 数据仍错（半双工空闲线浮空引入帧错）、`m3.dma_lifecycle_errors` 的 SPI2 分支返回 `Unsupported` 而非 `Config` | `m3.uart_block_read` 的超时用例改到非半双工下做；DMA 错误路径改用 USART DMA（`Unsupported`/`Busy`）断言 |
| 9 | 62/64 | `m3.uart_block_read`（`gotn=4` 但数据错，帧错）与 `m3.dma`（SPI2 分支）残留 | 同迭代 8 的两处修改 |
| 正式 | **64/64** | — | `../f405-release-selftest-64-m3-3-2026-12-23.log`（日志头 `尝试 1/3`，一次通过） |

## 小结（两条被这次迭代抓到的真实缺陷）

1. **`src/platform/stm32f4/dma.rs::flag_mask()`（固件驱动缺陷，已修）**：STM32F4 的
   `LISR/LIFCR` 里 stream0..3 在 bit0/6/12/18；`HISR/HIFCR` 里 stream4/5 在 bit0/6，但
   **stream6/7 在 bit16/22**（bit12..15 保留）。旧实现统一按 `(index%4)*6` 算，导致：
   - stream 6/7 的 TCIF/错误标志读错位（DMA2 stream6 MEM2MEM 数据搬完却 `wait_done` 超时；
     USART1 TX 用的 stream7 曾被判 "TCIF 不置位"）；
   - 修好后 M2 的 `m2_dma_dataplane` 诊断从 `exchange/write/read = Err(Timeout)` 变为
     `write=Ok(()) read=Ok(1) exchange=Err(Bus)`（USART1 DMA 写数据面不再超时）。
2. **`src/rtt.rs` 上行缓冲 8 KiB → 16 KiB（取证基础设施缺陷，已修）**：M3-3 新增断言后一次
   启动的输出超过 8 KiB，调试器刷新稍慢时环被填满，`write()` 丢弃后续整条消息，实机日志在
   ~8 KiB 处截断且没有结论行（看上去像"固件挂死"）。F4 上该缓冲在 CCM（仅 CPU/调试器可访问），
   加大不占 SRAM。

另外，`scripts/hw.sh` 的 selftest attach 重试从"只认 KI-037 会话丢失签名"放宽为"没拿到结论行
就重连一次（最多 3 次尝试）"，因为这次遇到的是 RTT 会话停摆（无 `Exception` 行、attach 进程
还活着）。判定口径不变：仍只认固件自己打印的「自测结论：全部通过」且日志里没有失败行；
固件真挂死时重连同样拿不到结论。
