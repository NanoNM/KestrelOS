# 第三方 Rust 组件选型与许可证记录（Task 3）

> 记录时间：2026-12-26。选型原则（任务书 §三）：优先成熟、活跃、许可证兼容的组件；
> 必须验证 `no_std` 与目标架构兼容性；**不盲目增加依赖**；不重复造轮子，
> 但"加入依赖"≠"完成集成"——每一项都要有真实适配代码与调用点（见"集成位置"列）。
>
> 验证方式：`cargo check` 对 `thumbv7em-none-eabihf`（全部 ARM 目标）与
> `riscv32imac-unknown-none-elf`（不启用 `hal` 时）分别验证；见
> `docs/evidence/compile-logs/`。

## 1. 已采用（有真实适配）

| 组件 | 版本 | 许可证 | 维护方 | 集成位置 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `embedded-hal` | 1.0.0 | MIT OR Apache-2.0 | rust-embedded | `src/hal/**`（GPIO/SPI/I2C/Delay trait 实现） | 原有依赖，M2 起已全套适配 |
| `embedded-io` | 0.7.1 | MIT OR Apache-2.0 | rust-embedded | `src/hal/serial.rs` 文档 + `stm32f4/serial.rs`、`hal/mock.rs` 的 `Read/Write/ReadReady/WriteReady` 实现；`hal/mod.rs` 的 `HalError: embedded_io::Error` | **Task 3 串口改造**：自建 `serial::Read/Write` 已删除 |
| `embedded-storage` | 0.3.2 | MIT OR Apache-2.0 | rust-embedded-community | `src/storage/{block,ram,nor,params}.rs` 的 `ReadNorFlash`/`NorFlash`/`ErrorType` 实现 | 统一 NOR/原始闪存接口；不把扇区设备硬塞进同一 trait |
| `embedded-sdmmc` | 0.10.0 | MIT OR Apache-2.0 | rust-embedded-community | `src/storage/sd.rs`：`SdCard`（SD SPI 协议）、`VolumeManager`（FAT32/LFN）、`TimeSource`（`KestrelTime`）；块设备经 `storage::block::SdmmcBlockAdapter` | TF 卡 FAT32 引擎；`default-features = false` 关闭 `log` |
| `littlefs-rust-core` | 0.1.0 | BSD-3-Clause | light-player/littlefs-rust | `src/storage/littlefs.rs`：C 风格 API（`lfs_format/lfs_mount/lfs_file_*`）+ 静态缓冲 + extern "C" 回调桥接 | LittleFS v2 纯 Rust 移植；**官方 C 版 `littlefs2` 需要 arm-none-eabi-gcc，本仓库不引入 C 工具链** |
| `heapless` | 0.9.4 | MIT OR Apache-2.0 | rust-embedded | `src/storage/vfs.rs`（`String<MAX_PATH/MAX_NAME>`）、`littlefs.rs`/`sd.rs`（目录项名） | 无堆路径/名字容器 |
| `serde` + `postcard` | 1.x / 1.1 | MIT OR Apache-2.0 | serde-rs / jamesmunns | `src/storage/params.rs`：`Serialize`/`DeserializeOwned` + `postcard::to_slice/from_bytes` 双槽参数存储 | 无堆序列化；`default-features = false` |
| `critical-section` | 1.2.0 | MIT OR Apache-2.0 | rust-embedded | `src/critical.rs`：`set_impl!(KestrelCriticalSection)` 接 `arch::*::cpu::irq_save/irq_restore` | 让第三方 crate 的临界区落到本内核关中断原语；启用 `restore-state-u32` 以携带旧屏蔽状态 |
| `cortex-m` / `cortex-m-rt` | 0.7.7 / 0.7.5 | MIT OR Apache-2.0 | rust-embedded | 启动、`asm`、链接脚本（原有） | 原有依赖 |

## 2. 已评估未采用（附拒绝理由）

| 候选 | 许可证 | 结论 | 理由（实测） |
| --- | --- | --- | --- |
| `littlefs2` 0.5（官方 C 绑定） | BSD-3-Clause | ✗ | `littlefs2-sys` 构建脚本要求 `arm-none-eabi-gcc`；本机/CI 无交叉 C 编译器，`cargo check` 直接失败 |
| `littlefs2-rust` 0.1.1 | MIT | ✗ | 强制 `extern crate std`，thumbv7em 无法编译 |
| `littlecore-littlefs-core` 0.1 | BSD-3-Clause | ✗ | 编译通过，但**无 `format`**（不能创建新卷），且写接口是作用域品牌生命周期 `RwFile<'id>`，无法放进静态 VFS 表 |
| `littlefs-rust` 0.1（安全封装） | BSD-3-Clause | ✗ | 必需 `alloc`（`Box`/`Vec`/`String`），KestrelOS 无堆分配器 |
| `tpt-basestation-littlefs` 0.1 | MIT OR Apache-2.0 | ✗ | 依赖 `std`（工具库） |
| `fatfs` 0.3 | MIT | ✗ | 纯 Rust FAT 实现，但只依赖 `embedded-storage` 的"块设备"抽象（`ReadWriteBlockDevice`）；与已选的 `embedded-sdmmc`（自带 SD SPI + FAT32）功能重叠，**两个 FAT 只取其一**，保留与 SD 卡配套的 `embedded-sdmmc` |
| `bbqueue` 0.7 | MIT OR Apache-2.0 | 未采用 | 环形缓冲区已有 `hal::serial::RingBuffer`（SPSC，ISR 生产/任务消费，久经验证）。`bbqueue` 的 grant/commit 模型适合 DMA，但**当前没有 DMA 数据面已验证**（见 `docs/known-issues.md`），此刻替换只是换实现不改结论。接口**预留**：SPI/UART DMA 数据面确认可用后再迁 |
| `defmt` 1.2 | MIT OR Apache-2.0 | 未采用 | 需要 `defmt-rtt` 链接段与全局 logger；本仓库已有 RTT 控制台（`src/rtt.rs` + `console.rs`）。再引入一套日志框架会增加链接复杂度而**不新增能力**；日志文本是本地化的（`src/text/`）也不适合 `defmt` 的静态字符串模型 |
| `embedded-io-async` | MIT OR Apache-2.0 | 未采用 | 任务 3 明确"不得强制引入异步执行模型"；KestrelOS 没有 async 执行器。接口层预留（`embedded-io` 的同步 trait 是其基础） |
| `heapless` 0.7/0.8 | 同上 | 未采用 | 0.9 才支持 `const` 初始化 `String::new()` 路径；统一用 0.9 |
| `once_cell`/`static_cell` | MIT/Apache | 未采用 | 自写 `storage::StaticCell`（20 行，无依赖）；避免为一行逻辑增加 crate |
| `atomic-polyfill` | MIT/Apache | 未采用 | 目标 MCU（Cortex-M4/M7、RV32）都有原生原子；不需要软件原子回退 |

## 3. 许可证兼容性

- 本仓库：**AGPL-3.0-only**。
- 采用组件的许可证均为 MIT / Apache-2.0 / BSD-3-Clause，与 AGPL-3.0 兼容（宽松许可可并入 AGPL 作品，
  保留版权与许可证声明即可）。
- BSD-3-Clause 的 `littlefs-rust-core` 来自 LittleFS 的 C 实现移植（上游 littlefs 为 BSD-3-Clause；
  该 crate 随包提供 `NOTICE` 归属声明）。
- `littlefs2`/`littlefs2-sys` 虽然同为 BSD-3，但因工具链原因未采用。

## 4. 依赖树与体积（如实）

- 默认（QEMU ARM）构建：`cortex-m`、`cortex-m-rt`、`embedded-hal`、`embedded-io`（纯 trait crate）；
- `storage` 系列开启时增加：`embedded-storage`、`heapless`、`littlefs-rust-core`（零依赖）、
  `embedded-sdmmc`（带 `arbitrary-int`/`bitbybit`/`bitflags`/`byteorder`/`heapless`/`hex-literal`/
  `thiserror`）、`postcard`+`serde`；
- `cs-impl` 增加：`critical-section`。
- 上述全部为 `optional`，不打开 feature 时**不参与编译、不进入二进制**（`cargo tree` 可核对）。
- 未做"二进制体积/内存占用实测"（`NOT VERIFIED`）：需要 `arm-none-eabi-size`/`llvm-size`，
  本机工具链没有它们；可用 `rustc` 的 `--print` 或 `cargo bloat` 后续补。

## 5. 复现验证命令

```bash
# 纯依赖兼容性（双目标、无 C 工具链）
cargo +stable check --no-default-features --features platform-stm32h743,hal,storage-all
cargo +stable check --no-default-features --features platform-stm32f405,hal,storage-all
cargo +stable check --no-default-features --features platform-stm32h743,hal,cs-impl
```

结果：全部 `rc=0`（日志见 `docs/evidence/compile-logs/10-f405-storage-all.log`、
`11-h743-storage-all.log`、`12-f405-cs-impl.log`、`13-h743-cs-impl.log`）。

## 6. 1.0 P3 复核（任务书 §五 组件表）

> 复核时间：2026-12-26（分支 `release/1.0-completion`）。结论按任务书要求的四项检查：
> 维护状态、许可证、`no_std`/目标兼容性、依赖树与体积，以及"是否值得替换现有自研实现"。

| 组件 | 维护状态 | 许可证 | `no_std`/目标 | 依赖树/体积 | 是否采用 | 结论 |
| --- | --- | --- | --- | --- | --- | --- |
| `embedded-hal` 1.0 | rust-embedded 维护，1.0 稳定接口 | MIT OR Apache-2.0 | `no_std`；thumbv7em / riscv32 均可用 | 无传递依赖，体积可忽略（纯 trait） | **已采用** | GPIO/SPI/I2C/Delay/PWM 标准 trait；`impl embedded_hal::pwm::Error for HalError` |
| `embedded-io` 0.7 | rust-embedded 维护 | MIT OR Apache-2.0 | `no_std`；已验证编译 | 无传递依赖 | **已采用** | 串口 `Read/Write/ReadReady/WriteReady`；自建串口 I/O trait 已删除（`docs/architecture/embedded-io-report.md`） |
| `embedded-io-async` | rust-embedded 维护 | MIT OR Apache-2.0 | `no_std`（需 async executor） | 会引入 future 轮询模型 | **未采用** | 任务书明确不要求新异步执行器；本项目无 async runtime。见 `embedded-io-report.md` §4 |
| `embedded-storage` 0.3 | rust-embedded-community 维护 | MIT OR Apache-2.0 | `no_std` | 无传递依赖 | **已采用** | `ReadNorFlash`/`NorFlash`；扇区设备用自研 `SectorDevice`（`embedded-storage` 无块设备 trait） |
| `critical-section` 1.2 | rust-embedded 维护 | MIT OR Apache-2.0 | `no_std`；`restore-state-u32` | 无传递依赖 | **已采用（`cs-impl`）** | 第三方 crate 的临界区落到内核关中断原语 |
| `heapless` 0.9 | rust-embedded 维护 | MIT OR Apache-2.0 | `no_std` | 少量传递依赖（`hash32` 等） | **已采用（`storage`）** | VFS 路径/名字容器 |
| `bbqueue` | jamesmunns 维护 | MIT OR Apache-2.0 | `no_std` | 无堆、体积小 | **未采用** | 已有 `hal::serial::RingBuffer`（ISR 生产/任务消费，经验证）；无已验证的 DMA 数据面可替换。预留接口（`dependency-selection.md` §2 原条目） |
| `defmt` | knurling 维护 | MIT OR Apache-2.0 | `no_std` | 需链接段 + 全局 logger | **未采用** | 已有 RTT 控制台（`src/rtt.rs`）+ 本地化文本（`src/text/`）；引入会增加链接复杂度而不增加能力 |
| `postcard` 1.1 | jamesmunns 维护 | MIT OR Apache-2.0 | `no_std`（`default-features=false`） | 依赖 `serde`（derive 需 `serde_derive`） | **已采用（`storage-params`）** | 无堆参数序列化 |
| `bitflags` 2.x | rust-lang 维护 | MIT OR Apache-2.0 | `no_std` | 无堆、体积小 | **未采用** | 内核/HAL 当前用 `pub const` 位掩码常量（如 `CR1_SPE`），改成 `bitflags!` 只换写法不增加能力；若将来要"可打印/可迭代的位集合"再引入 |
| `static_cell` 2.x | rust-embedded 维护 | MIT OR Apache-2.0 | `no_std` | 无堆 | **未采用（自写 `storage::StaticCell`，约 20 行）** | 不为一处 20 行逻辑引入 crate；语义等价（一次性 `init` + 只读 `get`） |

补充说明：

- **Kernel 核心机制**（调度、IPC、时间、上下文切换）**不**会被任何第三方组件替换（任务书 §五.6）。
- 未引入 `alloc`：所有采用的 crate 都在 `--no-default-features` 下无 `alloc` 编译通过（15 组组合 rc=0）。
- 版本以 `Cargo.lock` 为准；许可证以各 crate `LICENSE` 文件为准（与 §3 兼容性结论一致：MIT / Apache-2.0 /
  BSD-3-Clause 与 AGPL-3.0-only 并存，保留版权与许可声明）。
