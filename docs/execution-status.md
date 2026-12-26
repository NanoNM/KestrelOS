# 执行状态与交接（KestrelOS 收尾任务，2026-12-26）

> 用途：上下文不足/任务中断后恢复时先读本文件，再 `git status` / `git log -1`。
> 当前分支 `main`，本地领先 `origin/main` 若干提交（见 `git log --oneline origin/main..HEAD`），
> 用户未要求推送前不要 push。

## 1. 已完成（按提交顺序）

| 提交 | 内容 |
| --- | --- |
| `29d8fd2` | 存储骨架：Cargo feature、`StorageError`、`StaticCell`、`block.rs`（两套介质语义 + sdmmc 适配器）、`ram.rs`、`vfs.rs` |
| `faca0fe` | `nor.rs`（JEDEC SPI NOR）+ `littlefs.rs`（`littlefs-rust-core`，C 回调/静态缓冲/`FsEngine`） |
| `348df5c` | `sd.rs`（`embedded-sdmmc` SD + FAT32 引擎 + 错误映射 + `KestrelTime`） |
| `cded18f` | `nand.rs`（NAND 抽象 + SEC-DED ECC + 坏块 + 磨损均衡 + 双份快照 + FTL）+ `params.rs`（postcard/serde） |
| `6038282` | 串口改造：删自建 `serial::Read/Write` → `embedded_io` trait（F4 `Serial`、`MockUart`、`HalError`） |
| `766747f` | `critical-section` 适配（`src/critical.rs`，双 ISA） |
| 本轮最后提交 | 文档（dependency-selection / storage-design / kernel-feature-matrix / f4-h7-support-matrix / compile-matrix）+ `examples/standalone-app/` + 编译日志 + CHANGELOG |

## 2. 本轮验证（只有编译级）

- 13 组 `cargo +stable check` 组合 + 独立应用 `rc=0` → `docs/evidence/compile-logs/`（`SUMMARY.txt`）。
- 未跑：任何 QEMU 自测、任何实机烧录（`probe-rs list` 为空，板子未接入）。
- 存储子系统**没有行为断言**：`docs/architecture/storage-design.md` §6.1 列出要补的 QEMU 内存介质自测。

## 3. 未完成项（按优先级）

1. **存储行为自测**（纯内存、QEMU 可跑）：在 `src/selftest.rs` 新增一段（或独立模块）覆盖
   - LittleFS：`RamNor<64KiB>` 上 `format` → `mkdir` → `write_file` → `read_file` → `rename` → `remove` → 重挂后数据仍在；
   - VFS：挂载/卸载、`open`/`read`/`write`/`seek`/`stat`/`read_dir`、句柄代次、`Busy`（拿不到锁）；
   - NAND：ECC 单比特纠正/双比特检出、坏块跳过、掉电快照（擦除后重挂保留映射）、`erase_spread` 收敛；
   - FAT32：在 `RamSectorDevice` 上（需要先造 FAT32 镜像或用 `VolumeManager` 的格式化路径）。
2. **QEMU ARM 回归**（本轮改了 `src/hal/serial.rs`/`hal/mock.rs`/`hal/mod.rs`/`platform/stm32f4/uart.rs`，
   属于 HAL/平台层，按用户规则不必跑 RISC-V 回归，但 ARM selftest 应跑一次）：
   `KESTREL_NO_RECORD=1 bash -c './run.sh --check --selftest'`（注意：`run.sh --check` 不带 `--selftest` 会挂）。
3. **H7 外设补齐**（Task 2 最大缺口）：`platform/stm32h743/{uart,spi,dma,exti,timer,iwdg}.rs` +
   `hal/stm32h743/{serial,spi,dma,exti,timer,clock}.rs` + `boards/XHH743` 引脚表；优先级：USART → SPI → TIM → EXTI → DMA。
4. F4/H7 的 PWM、ADC、RTC 未实现；H7 400 MHz VOS0 未验证。
5. `docs/architecture/f4-h7-support-matrix.md` §2 的"实机已验证"列需在板子接上后复测（H7 UART/SPI 一旦实现）。
6. 清理：`hal/stm32h743/ownership.rs` 未用导入、`platform/stm32h743/clock.rs` 预留常量等告警（任务书允许保留）。
7. `STATUS.md` 未更新（本轮没有新的自测数字；`status.sh --check` 依赖 `results.jsonl`，未改）。

## 4. 关键事实（恢复时别忘）

- 构建命令必须 `--no-default-features`，否则默认 mock 板与真实板 feature 互斥。
- 本机偶发 rustc `0xC0000409`（并行构建）→ 用 `-j 1` 重跑即可。
- 交叉 C 编译器不存在（无 `arm-none-eabi-gcc`/`clang`）→ **不要**再选需要 C 编译的依赖。
- 无 `alloc`：选依赖时必须 `default-features = false` 且验证 `no_std` 编译。
- `littlefs-rust-core` 的 `LfsConfig` 存裸指针 → 每次进核心库前必须 `prepare()` 刷新；结构放 `StaticCell` 不要移动。
- `embedded-sdmmc` 的 `VolumeManager` 需要 `BlockDevice::Error: core::error::Error` → `StorageError` 已实现。
- 串口 `embedded_io::Read::read` 是**有界自旋**，`Ok(0)` = 无数据（不是 EOF）；调用方先查 `ReadReady`。
- 存储摘要常量：VFS `MAX_MOUNTS=4`、`MAX_OPEN_FILES=8`、`MAX_PATH=96`、`MAX_NAME=32`；
  LittleFS `BLOCK_SIZE=4096`、`CACHE=256`、`LOOKAHEAD=32`；NAND `PAGE=512+OOB 64`、32 页/块；
  `PARAM_MAX=512`、`SLOT_SIZE=4096`。

## 5. 下一步命令

```bash
# 编译验收复跑（全部）
bash -c 'for f in ...; do cargo +stable check --no-default-features --features "$f" -j 1; done'
# 独立应用
cargo +stable check --manifest-path examples/standalone-app/Cargo.toml --target thumbv7em-none-eabihf -j 1
# QEMU ARM 自测（待办）
KESTREL_NO_RECORD=1 bash -c './run.sh --check --selftest'
# 实机（板子接上后）
bash scripts/hw.sh --chip h743 --selftest
```
