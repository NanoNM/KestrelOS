# 执行状态与交接（KestrelOS 收尾任务，2026-12-26）

> **注意（2026-12-26 1.0 收尾后）**：本文件记录的是 Task 3/Task 4 阶段的过程状态，**已不再是权威入口**。
> 1.0 的口径、进度与验证结论以 [`STATUS.md`](../STATUS.md) 为唯一权威；架构结论见 `docs/architecture/`。
> 当前工作在分支 `release/1.0-completion`（P0–P6 已完成并推送）。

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

## 2. 本轮验证

- 15 组 `cargo +stable check` 组合 + 独立应用 `rc=0` → `docs/evidence/compile-logs/`（`SUMMARY.txt`）。
- QEMU ARM 自测（debug，`--features selftest,storage-all`）：**退出码 0，全部通过**；
  存储断言 `storage.ram_nor_semantics` / `storage.nand_ecc` / `storage.nand_ftl` / `storage.params` 通过
  → `docs/evidence/qemu-arm-selftest-storage-20261226.log`。
- **未跑**：实机烧录（`probe-rs list` 为空，板子未接入）。
- **未通过**：LittleFS/VFS 行为断言被 KI-039 阻塞（`littlefs-rust-core` 的 `lfs_format` panic），
  断言放在可选 feature `storage-selftest-nor` 后默认不跑；`docs/known-issues.md` KI-039 有取证。

## 2.1 第二轮进展（2026-12-26）

- KI-039 定位并修掉三处**本仓库适配**缺陷：`block_cycles` 默认 `-1`（500 会让移植版
  `lfs_alignup` 在 debug 构建 u32 溢出）、`lfs_file_open` → `lfs_file_opencfg` + 静态文件缓存
  （无堆时 `lfs_file_open` 返回 NOMEM）、`prepare()` 额外刷新 `Lfs` 内的 `rcache/pcache/
  lookahead` 缓冲指针（结构 move 后悬垂 → BusFault）。
- **第四处缺陷（根因）**：`OpenedFile` 把 `LfsFile` 按值返回（move），而核心库已把
  `LfsFile*` 挂进 `lfs->mlist` → 后续写/关走野指针（BusFault）。改为 `with_file()` 闭包：
  打开→操作→关闭在同一栈帧。**KI-039 关闭（🟩 FIXED）**。
- 现在 QEMU ARM 自测（`selftest,storage-all`，debug）**6 项存储断言全部通过**：
  `storage.ram_nor_semantics`、`storage.littlefs_roundtrip`、`storage.vfs_roundtrip`、
  `storage.nand_ecc`、`storage.nand_ftl`、`storage.params`
  （`docs/evidence/qemu-arm-selftest-storage-20261226.log`）。
- `storage-selftest-nor` 开关已删除（不再需要）。
- **FAT32 行为验证已落地**（第四轮）：`storage::ram::SparseSectorDevice`（稀疏扇区设备）+ 测试侧
  `build_fat32_volume()`（MBR/BPB/FSInfo/备份引导/FAT 头/根目录簇，67088 扇区 / 66000 簇 FAT32）
  → QEMU 自测 `storage.fat32_roundtrip` 通过（create/read/size/read_dir/remove/stat），
  现在 7 项存储断言全部通过。
- **SPI NOR 驱动行为验证已落地**（第四轮续）：用 `NorChip`（模拟 JEDEC 芯片，`SpiDevice` 实现）
  跑 `storage.spi_nor`：RDID 0xEF/0x40/0x15、扇区擦除回 0xFF、16 字节对齐写回读、**跨页编程
  （250 起 32 字节）被驱动切成两段**、未对齐 `NorFlash::write` 被拒、越界读被拒 → 通过。
  现在 **8 项存储断言全部通过**。
- 仍 `NOT VERIFIED`：TF 卡 SPI 卡协议（`SdCardDevice`，无卡/无 SD 模型）、实体芯片/卡的所有时序与
  写保护行为、所有实机项。

## 3. 未完成项（按优先级）

1. **H7 的 ADC / RTC / PWM**（F4 同样缺；PWM 需 TIM 的 CCMR/CCER/CCR 通道层）。
2. H7 串口/SPI 的**中断与 DMA**路径（SDK 侧 `dma::Stream::start_periph` 已就绪但没接）、
   H7 定时器的 NVIC/ISR（`fires()` 目前是轮询语义）；H7 的 IWDG/DMA 未接入自测
   （`src/iwdg_test.rs` 仍 F4 专用；DMA 受 DTCM 不可达限制，没有可放缓冲的 AXI SRAM 段）。
3. SPI NOR 驱动的寄存器级验证：无芯片也无 SPI 外设模型，只能等硬件或做逻辑分析。
4. H7 400 MHz VOS0 未验证；H7 SPI6 内核时钟选择器未建模（`Spi6` 初始化主动返回
   `KernelClock`）；`RCC_RSR.RMVF` 位号按 CMSIS 头写、未读回确认。
5. 引脚 AF 表（USART/UART/SPI，RM0433 表）本次未离线逐行核对原始 PDF；板级串口/SPI/EXTI
   接线未知，`XHH743` Board 仍只描述 I2C1。
6. `docs/architecture/f4-h7-support-matrix.md` §2 的"实机已验证"列需在板子接上后复测。
7. `STATUS.md` 未更新（本轮没有新的自测数字；`status.sh --check` 依赖 `results.jsonl`，未改）。

已完成（2026-12-26 四批，均**未实机验证**）：H7 的 USART/UART、SPI、TIM2..TIM5、
EXTI（线 0..15）、IWDG1、`IrqLine`/`ExtiInput`、DMA（仅内存到内存 + DMAMUX1）、
`hal::clock::Clock`，见 `docs/architecture/stm32h743-{peripherals,exti-iwdg,dma}-20261226.md`。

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
