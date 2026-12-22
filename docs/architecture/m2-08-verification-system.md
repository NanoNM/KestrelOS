# M2-08：外设验证体系、外设实现清单与交付物映射

> 日期：2026-12-22。对应 M2-08（验证体系）+ M2 交付物落点。配套：[m2-hal-platform-design.md](m2-hal-platform-design.md)、
> [m2-07-platform-organization.md](m2-07-platform-organization.md)。断言数量与通过计数只写在 `STATUS.md`；
> 原始日志在 `docs/evidence/`，机器记录在 `docs/evidence/results.jsonl`。

## 1. 验证记录模板（每条实机/仿真结论必须能填全）

| 字段 | 含义 | 本轮示例（F407 release 自测） |
| --- | --- | --- |
| 芯片 / 板 | 实测芯片型号与开发板 | STM32F407（与 F405 共享 `stm32f4` family；`--chip f407`） |
| 外设 / 型号 | 被测外设；外部器件必须写型号 | 片内 USART1/SPI1/I2C1/TIM2/EXTI8/DMA2；**无外部器件** |
| 接线 / 引脚 | SCK/MISO/MOSI、TX/RX、SCL/SDA 等实际连接 | USART1 仅 `CR3.HDSEL` 内部半双工自环；SPI1 PA5/PA6/PA7 悬空；EXTI PD8 未接信号；I2C 仅上拉 |
| 程序版本 | 被测源码 commit（`git rev-parse --short HEAD`） | `d6e98bb` |
| 构建 | release/debug、feature 组合 | release：`platform-stm32f407,hal,board-kestrel-f405,selftest` |
| 原始日志 | `docs/evidence/<platform>-<build>-<mode>-<...>-<date>.log` | `docs/evidence/f407-release-selftest-m2-h743fix-2026-12-22.log` |
| 命令 | 可复现的一条命令 | `./scripts/hw.sh --chip f407 --selftest --speed 1000 --timeout 120 --log <日志>` |
| 结论分级 | 见 §2（四级 + NOT VERIFIED） | "实机内部自收/握手级"：不代表外部器件通过 |
| 机器记录 | `results.jsonl` 一行（`platform/build/mode/result/commit/date/log/note`，可带关联字段） | 见 §3 |

**证据命名约定**：`<platform>-<build>-<mode>[-<能力或特征>][-<commit 特征>]-<date>.log`；失败或瞬态日志保留原名并加 `-transient-<现象>` 后缀，不删除、不覆盖（重跑写新文件）。本轮保留：
- `f405-release-selftest-57-m2-2026-12-22-transient-attach-exception.log`：一次瞬态 attach 失败原始日志（48 KB RTT 输出到 IWDG 阶段为止）；
- `f405-release-selftest-57-m2-2026-12-22.log`：同命令重跑成功日志（57/57）；
- `f407-release-selftest-m2-h743fix-2026-12-22.log`：最终代码提交 `d6e98bb` 上 F407 实机 release 自测日志；
- `f407-app-m2-h743fix-2026-12-22.log`：同一提交上 F407 `--app` 日志。

- `f405-release-selftest-57-m2-freeze-c66016d-2026-12-22.log`：冻结后复跑成功日志（源码 `d6e98bb`，HEAD `c66016d` 仅文档；`--chip f405 --speed 200`，57/57，去占位诊断 `ds_effective=false`）；其配对失败日志 `f405-release-selftest-57-m2-freeze-c66016d-2026-12-22-transient-attach-exception.log`（同阶段 attach 瞬态，KI-037 第二次复现）。

未产出的计划项（如实）：`d6e98bb` 上的 F405 自测/`--app` 日志——F405 板被换下后两次尝试均停在 `probe-rs download` 超时，没有 RTT 日志文件，也没有向 `results.jsonl` 写入任何记录；M2 期间**没有**取得 F405 `--app` 的成功记录（`--app` 实机取证在最终提交上由 F407 完成）。

## 2. 结论分级（不得越级表述）

| 级别 | 含义 | 本轮例子 |
| --- | --- | --- |
| L0 编译通过 | `cargo check/build` 通过；无运行证据 | F407/H743 的 M2 功能编译；H743 `install_in_isr` 修复 |
| L1 仿真通过 | QEMU ARM/RISC-V 运行断言通过；不代表真实芯片外设 | QEMU ARM 41/41（内核与纯度回归）；RISC-V 32/32 |
| L2 实机内部自收/握手级 | 真实芯片上寄存器读回、内部自收（HDSEL）、软件触发（SWIER）、NACK 路径、配置/握手完成、管理路径 | IRQ 注册表 + EXTI(SWIER)、TIM 单次/周期、UART HDSEL 中断环、SPI 配置与帧握手、I2C NACK/recover、DMA 流管理、reclaim/close、共享总线互斥 |
| L3 真实外设功能通过 | 真实外部器件/信号，数据逐字节验证、时序被测 | **本轮无 L3 结论**（无外部器件、无外接信号、无逻辑分析仪） |
| NOT VERIFIED | 已实现但无足够证据；必须显式标注，不因相邻测试通过而升级 | SPI 数据面、SPI/I2C/EXTI 数据/真实路径、USART/SPI 外设方向 DMA 数据面、I2C repeated START 成功后的数据相位 |

规则：
1. 一个 tally 项通过只证明它**断言了的东西**；日志中 `[diag]` 行若标注 `diagnostic only, not asserted` / `NOT VERIFIED`，不得被引用为能力通过。
2. 禁止恒定占位字段（如 `ds_ok=true`、`dma_ok=true`）。诊断字段必须来自实测：本轮把 `CR2.DS` 改为实测读回 `ds_effective=false`（并从通过判据移除），外设 DMA 结果只打印真实 `Result`、从 `ok` 判据移除。
3. 每项能力的状态词只能用：`已实现（实机断言通过）` / `已实现，仅管理或配置验证` / `已实现，NOT VERIFIED` / `未实现`。
4. 瞬态基础设施失败不得静默删除：保留原始日志 + `results.jsonl` 的 `FAIL(transient infrastructure failure; superseded)` 记录（带 `supersedes_transient_log` / `retry_of` 关联），并在 known-issues 登记（KI-037）。

## 3. `results.jsonl` 与本轮记录

字段：`platform`、`build`、`mode`、`result`、`commit`、`date`、`log`、`note`；关联字段（本轮新增，向后兼容）：`supersedes_transient_log` / `retry_of`。`scripts/status.sh --check` 会校验每条记录的 commit 与数值结果出现在 `STATUS.md`；`result` 含 `superseded` 或 `note` 标注历史的记录按"已被取代"处理，但**记录本身保留**。

本轮记录（按时间）：

| platform | mode | result | commit | 日志 | 说明 |
| --- | --- | --- | --- | --- | --- |
| f405 | selftest | `FAIL(transient infrastructure failure; superseded)` | `2a31b6c` | `…-transient-attach-exception.log` | `probe-rs attach` 在 `m7.iwdg_reset_and_cause` 的 IWDG 硬件复位瞬间丢失会话；无固件失败行；KI-037 |
| f405 | selftest | `57/57` | `2a31b6c` | `f405-release-selftest-57-m2-2026-12-22.log` | 同命令重跑；`supersedes_transient_log` 指向失败日志 |
| f407 | selftest | `55/55` | `d6e98bb` | `f407-release-selftest-m2-h743fix-2026-12-22.log` | F405 板被换下、用户插回 F407 后在最终代码提交上的实机复测（F407 断言数比 F405 少 2 项，见 STATUS） |
| f407 | app | `ran` | `d6e98bb` | `f407-app-m2-h743fix-2026-12-22.log` | 应用固件烧录并跑起（仅横幅输出；Kestrel 应用层无打印） |
| f405 | selftest | `FAIL(transient infrastructure failure; superseded)` | `d6e98bb` | `…-freeze-c66016d-2026-12-22-transient-attach-exception.log` | 冻结后复跑 run 1/2：IWDG 复位瞬间 attach 丢失会话；KI-037 第二次复现 |
| f405 | selftest | `57/57` | `d6e98bb` | `f405-release-selftest-57-m2-freeze-c66016d-2026-12-22.log` | 冻结后复跑 run 2/2：F405（DEV_ID 0x413 / 1 MiB → STM32F405RG 类）上对最终源码 `d6e98bb` 的 57/57；`supersedes_transient_log` 指向失败日志 |

（`results.jsonl` 的时间顺序上，F407 两条记录排在 F405 的重跑记录之后；F405 的瞬态失败记录排在其对应成功重跑记录之前。）

关于 `d6e98bb` 与 F405：最终代码提交 = `2a31b6c`（M2 全部实现）+ `d6e98bb`（H743 `install_in_isr` 一行；自测 m2 的 SPI/DMA 诊断字段改名并删除两个恒真占位）。F405 被换下前最后一次实机 57/57 是在 `2a31b6c` 上取得的；F405 上的 `d6e98bb` 未重跑（下载超时，日志无 RTT）。最终提交 `d6e98bb` 的实机证据来自 **F407**（同一 `platform::stm32f4` family 代码、同一 `mod m2` 自测、同一 M2 断言集合的子集）。

## 4. 实机可达矩阵（F405/F407 共享 family 代码）

| 能力/外设 | 内部可达方式 | 本轮结论 | 级别 |
| --- | --- | --- | --- |
| GPIO 输出/输入/开漏/速度/`deinit` | 寄存器读回 + 模块既有实机测试 | 已实现，既有 `m7.hal_stm32f4` 实机通过（`close()` 后 MODER=3）；开漏/速度仅配置读回 | L2 |
| EXTI | 软件触发 `EXTI->SWIER` | 配置读回、handler 执行、`in_isr`、屏蔽、Drop 清理：实机通过；**真实引脚边沿 NOT VERIFIED** | L2（仅软件触发） |
| TIM2..TIM5 | 内部时钟计数 + DWT 实测 | 单次 1000 µs→1001 µs、周期 500 µs×5 次、stop 不增、close 清理：实机通过 | L2 |
| USART1..3 轮询 | 既有实机测试 | 既有 `m7` 实机通过；M2 未改变轮询语义 | L2 |
| USART1 中断 RX/TX + 环形缓冲 | `CR3.HDSEL` 内部半双工自环 | 6/12/128+128 字节自收、溢出计数、尾字节核对：实机通过 | L2（芯片内部自收） |
| 外部 UART 设备互通 | 无外部设备 | **NOT VERIFIED** | — |
| SPI1 配置与帧握手 | 片内寄存器读回 + MISO 悬空全双工 | 模式/位序/分频/DFF 读回、握手无错误、非法配置拒绝：实机通过；**数据内容 NOT VERIFIED**；`BIDIMODE` 内部自环不回送；`CR2.DS` 读回 0 | L2（配置/握手） |
| SPI Flash / IMU / 气压 / 磁力计等真实从器件 | 无器件、无 Board 驱动 | **未实现（待外部硬件/Board）** | — |
| I2C 主机事务内核 | 无器件仅上拉 | `write_read`/合并事务/`write`/`read` 均 `Err(NoAck)`；`recover()` 寄存器恢复、BUSY=0；非法引脚拒绝；close 可重开：实机通过 | L2（NACK/恢复） |
| I2C 真实从器件数据相位 | 无从器件 | **NOT VERIFIED**（含 repeated START 成功后的读写、1/2/N 字节序列）；9 脉冲消死锁**未实现** | — |
| DMA MEM2MEM | 内部 SRAM→SRAM | `mem_copy_words` 实机数据正确（既有 `m7.dma_mem2mem` + M2 abort 后同流复用成功） | L2 |
| DMA 流管理（外设方向） | USART1/SPI1 映射、配置、abort、拒绝 | 首次使用才占流、DMAT/DMAR 清位、USART2 拒绝、循环 M2M `configure_ex`→enable→abort→EN=0/标志清：实机通过 | L2（仅管理） |
| USART1 DMA 数据面 | HDSEL 自环 | `exchange_dma`/`write_dma`/`read_dma` → `Err(Timeout)`（TX `TCIF` 不置，仅 `HTIF`、`NDTR=0`；RX 观测值跨次不稳定）：**NOT VERIFIED，暂缓** | — |
| SPI1 DMA 数据面 | 内部（无回送） | `transfer_dma` → `Err(Bus)`（TX `TEIF`）：**NOT VERIFIED，暂缓** | — |
| PWM / 输入捕获 / 输出比较 | — | **未实现** | — |
| 逻辑分析仪测 CS/SCK 时序 | 无仪器 | **NOT VERIFIED** | — |
| IWDG 复位与复位原因 | 停喂狗等硬件复位 | 既有 `m7.iwdg_reset_and_cause` 实机通过；本轮见一次 attach 瞬态（KI-037） | L2 |

## 5. 外设实现清单（每模块：支持 / 未实现 / NOT VERIFIED）

| 模块 | 已实现且实机断言通过（L2） | 已实现但仅编译/配置/管理级 | 未实现 | NOT VERIFIED |
| --- | --- | --- | --- | --- |
| `hal::pin` / `platform::gpio` | 占用位图、输出/输入、`deinit`、`close()` 释放；`PeripheralKind::Timer` | 开漏输出、输出速度（配置读回） | 模拟输入 ADC、外部中断引脚复用其它 AF 全表校验 | 开漏/速度的电气行为 |
| `arch::armv7m::irq` + `hal::irq` | 注册/注销/查表/分发、`in_isr`、`IrqLine` install/enable/disable/set_priority/Drop/close | — | 共享 IRQ 多路分发（一线多 handler）、中断优先级分组 API | 未注册中断走 `DefaultHandler` 的实机停机（既有行为，未复测） |
| `platform::stm32f4::exti` / `ExtiInput` | 配置读回、SWIER 触发、屏蔽、Drop | — | 事件模式（EMR）、唤醒 | **真实引脚边沿** |
| `platform::stm32f4::timer` / `HardwareTimer` | TIM2 单次/周期/更新中断/回调/close | TIM3/TIM4/TIM5 同代码未各跑；`resolution_hz` 读回 HSI 回退未实测 | PWM、输出比较、输入捕获、编码器、从模式、DMA 请求 | 长时抖动统计；除 TIM2 外实例实机行为 |
| `hal::serial::RingBuffer` | SPSC 入环/出环/溢出计数在 UART 自测中间接验证 | 纯逻辑边界（空/满/回绕）无独立 mock 断言 | MPMC | — |
| `platform::stm32f4::uart` / `Serial` | pinmux 校验、RX 中断入环、TX 中断出环、`queue_write`/`tx_flush`、`available`/`try_read`/溢出计数、HDSEL、`deinit`/`close` | `write_dma`/`read_dma`/`exchange_dma` 仅管理路径 | TX/RX 拆分、异步 Future、DMA 中断模式、LIN/IRDA/Smartcard、9 位/校验/停止位配置 | **DMA 数据面**；外部串口设备；ORE 主动触发测试；USART2/3 非 HDSEL 实机 |
| `platform::stm32f4::spi` / `Spi` | pinmux/位宽校验、CPOL/CPHA/BR/LSBFIRST/DFF 配置、8 位全双工握手、16 位 DFF 握手、`flush`、非法配置拒绝、`deinit`/`close`/Drop 清理、SPI2 DMA 拒绝 | `transfer_dma`/`set_dma` 仅清理与拒绝；`CR2.DS` 写入（无效） | 硬件 NSS、CRC、TI 模式、4..15 位帧、SPI 中断模式、DMA 16 位 | **SPI 数据面**（无回送、MISO 悬空）；**SPI1 DMA 数据面**（`Err(Bus)`）；CS/SCK 时序；SPI2/3 实机（未跑） |
| `platform::stm32f4::i2c` / `I2c` | pinmux 校验、`write_read`/`write`/`read` 的地址相位 NACK 路径、`recover()` 寄存器恢复、`close`/重开 | `read_bytes` 1/2/N 序列（代码已实现，未被真实器件驱动） | 9 脉冲总线消死锁、10 位地址、从机模式、SMBus、超时中断、DMA | **数据相位**（ACK 之后所有读写，含 repeated START 成功路径） |
| `platform::stm32f4::dma` / `DmaMem2Mem` | `configure_ex` 校验、`abort`、循环 M2M 开启+中止+清标志、同流复用 MEM2MEM、CCM 检查 | 外设方向映射与配置（USART1/SPI1）仅管理级 | 循环/双缓冲/FIFO/突发/FIFO 阈值中断、DMA 中断异步 API、DMA1 外设映射 | **USART1/SPI1 外设方向 DMA 数据面** |
| `hal::reclaim` + 内核退出钩子 | 任务终止回收 GPIO/DMA 流/IrqLine 三资源、表计数回落、可重占；`close()` 硬件 deinit | 表满（>32）、bootstrap/ISR 中注册被拒、共享总线 disarm 的路径无专门实机断言（由设计保证） | 非任务上下文所有权、跨核回收 | 持有共享总线/持锁时被终止的一致性（明确不保证） |
| `hal::clock` / `platform::stm32f4::clock` | `profile()`/`timer_clocks()` 读回、PSC 由运行期时钟换算 | HSI 回退后重算未实测 | 运行期重配时钟树、H7 时钟 | 非默认时钟配置 |
| `platform::stm32f4::rcc` / `pinmux` | 外设门控读回（`close()` 后时钟关）、合法/非法引脚组合 | `reset()` 未在自测中直接断言 | — | F407/H743 的具体引脚表差异（H743 无 pinmux） |
| `platform::stm32h743` | — | `init()` 已安装 `install_in_isr`；`cargo check`（含 `selftest` feature）通过 | STM32H7 family 子模块、H7 HAL 适配、`boards/kestrel_h743`、`--app` | H743 上全部 M2 新功能（本轮未实机） |

## 6. 循环 DMA 评估结论（记录在案，避免反复讨论）

- 现状：`dma::Config.circular` 能把 CR.CIRC 置位；FCR 用直接模式；`configure_ex` 接受循环模式下的 items 范围。**没有**调用者、没有循环/双缓冲 HAL API、没有完成回调/中断。
- 不做理由：① 循环流不会 TC，`wait_done` 永不返回，阻塞式 `copy_words`/`write_dma` 会永久挂起；② 与阻塞 API 的缓冲借用模型冲突（循环模式下缓冲必须生命周期 ≥ 流寿命，Rust 借用无法表达）；③ UART IDLE 检测 + NDTR 计数只对单次 RX DMA 有意义；④ 任务被终止时回收只能 `abort` 流，循环模式中途停下的硬件状态更难保证一致；⑤ 无真实外设数据面（见 §4）时讨论循环模式无实机验证基础。
- `Config.circular` 仅保留为寄存器级实验字段；文档与发行说明**不声称支持循环 DMA**。双缓冲（CR.DBM/CT）、FIFO 模式/突发、DMA 完成中断驱动的异步传输同样列为未实现。

## 7. 交付物 → 文件落点映射（M2 任务书 10 项）

| # | 交付物 | 落点 |
| --- | --- | --- |
| 1 | HAL 审计报告 | [m2-01-hal-api-audit.md](m2-01-hal-api-audit.md)（Phase A，基线 `08f2241`；文末"实施后回填"指针） |
| 2 | Platform 架构说明 | [m2-07-platform-organization.md](m2-07-platform-organization.md) + 本文 §1–§4 |
| 3 | 外设实现清单 | 本文 §5 |
| 4 | 外设验证记录 | 本文 §1–§4；`docs/evidence/*.log`；`docs/evidence/results.jsonl`；`docs/hardware-validation.md` 的 M2 段；`STATUS.md` §5 |
| 5 | 资源生命周期改进记录 | [m2-hal-platform-design.md](m2-hal-platform-design.md) §8（`deinit`/`close`/`Drop`、`reclaim`、边界、F405 实机观测） |
| 6 | 测试日志与结果 | `docs/evidence/` 日志 + `results.jsonl`；汇总见 `STATUS.md` §3–§6（计数只写那里） |
| 7 | 修改文件清单 | `CHANGELOG.md` Unreleased M2 条目；最终报告附 `git diff --stat 08f2241..HEAD` |
| 8 | Git Commit 清单 | 最终报告 + `CHANGELOG.md`；`git log --oneline 08f2241..HEAD` |
| 9 | 未完成能力及风险清单 | [m2-hal-platform-design.md](m2-hal-platform-design.md) §12；本文 §4/§5 的 NOT VERIFIED 列；`docs/known-issues.md` KI-037 |
| 10 | 更新状态文档 | `STATUS.md`（§1/§2/§3/§4/§5/§8/§9/§11/§12 + AUTOGEN）、`CHANGELOG.md`、`docs/development-roadmap.md` §8、`docs/architecture.md`、`docs/architecture/architecture-spec.md` §8、`docs/hardware-validation.md`、`docs/context-checkpoint.md`、`KestrelOS_handover.md` |
