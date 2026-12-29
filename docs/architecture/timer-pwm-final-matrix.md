# Timer/PWM 最终能力矩阵（TIMER-PWM-FINAL-001）

> 截至 2026-12-27 16:05。状态词：`VERIFIED`（有真机/QEMU 运行证据）/ `COMPILE PASS` /
> `NOT VERIFIED` / `NOT IMPLEMENTED` / `FAILED`（真机失败、待修）。
> 逐条日志见 `docs/evidence/`；历史流水见 [timer-pwm-matrix.md](timer-pwm-matrix.md)。

## 1. H743（XH-H743 + ST-Link）：最近一次真机 selftest = **94/94**

日志：`docs/evidence/h743-selftest-timer-pwm-94-of-94-20261227-1558.log`

| 能力 | H743 状态 | 证据/说明 |
| --- | --- | --- |
| 时基 PSC/ARR、更新标志、tick 换算 | VERIFIED(寄存器) | 多次 selftest 通过 |
| 向上计数 | VERIFIED(寄存器) | 同上 |
| 向下计数（`CR1.DIR`） | VERIFIED(寄存器) | `[dir] … cms_refuse=true`（中心对齐时拒绝写 DIR） |
| 中心对齐（`CMS=01`、ARR 减半） | VERIFIED(寄存器) | `edge_arr=63999 → center_arr=31999`、反算 1000 Hz |
| 更新事件本身（SR.UIF 置位/清零） | VERIFIED(真机) | `[uev] saw_uif=true clear_works=true`，`cnt 0→28 sr=0x1F`（修复 `SyncMaster` 残留后） |
| 更新中断真实路径（NVIC→handler） | VERIFIED(真机) | `[irq] hw_hits=8 sw_hits=12 isr_count=12 quiet_after_stop=true`（硬件定时器中断真的进来了） |
| 中断向量派发链路本身 | VERIFIED(QEMU 68/68) | `[irq-path] irq=31 … hits=1` → 链路通，问题在定时器侧或中断屏蔽 |
| 时钟变化后重算（`resync_clock`） | VERIFIED(寄存器) | `[rollback] … resync=true arr2=63999 f2=1000` |
| 实例独占 / 通道独占 / 实例租约 | VERIFIED(寄存器) | 多个断言通过 |
| PWM 频率（1 Hz…200 kHz 扫描） | VERIFIED(寄存器) | 六点误差 0‰（88/88 那轮） |
| PWM 占空比边界 / 极性往返 / 使能停用 | VERIFIED(寄存器) | `duty_bounds`、`polarity_roundtrip` |
| 多通道共享周期（TIM2 CH1/CH2/CH4） | VERIFIED(寄存器) | `ARR=63999` 共享；CCR 10/30/50% |
| 改频冲突 Busy / 事务式重配置 | VERIFIED(寄存器) | 多通道演示日志 |
| 非法重配置不改硬件（回滚） | VERIFIED(寄存器) | `[rollback] bad=(true,true) arr1==arr0` |
| 安全停止（CCxE→CEN→UG→MOE） | VERIFIED(寄存器) | 多通道/互补演示 |
| embedded-hal 1.0 `SetDutyCycle` | VERIFIED | 应用与断言均调用 |
| IC / PWM-Input / OC / Encoder / OnePulse / Sync 句柄 | VERIFIED(寄存器) | `p3_config_primitives`、`p3b_handles` |
| 以上各功能的**外部信号行为** | NOT VERIFIED | 无信号源/跳线 |
| 互补输出（CCxNE） | VERIFIED(寄存器) | TIM1 demo：`CCxNE=true` |
| 死区编码 + DTG 读回 | VERIFIED(寄存器) | `DTG=128`；不可编码 129 → `Config` |
| 死区**实际时间** | NOT VERIFIED | 需示波器 |
| Break 配置位（BKE/BKP/BKF） | VERIFIED(寄存器) | `BDTR` 0x3CB0 → 0xC80 |
| Break **关断行为**（PA6 拉低） | NOT VERIFIED | 需接线 |
| MOE 门控（默认关、显式开） | VERIFIED(寄存器) | `MOE=false → true` |
| Timer DMA 请求位 + DCR | VERIFIED(寄存器) | `dier_on=0x0300`、`dcr=0x500` |
| Timer DMA **真实传输**（`TimerDmaBinding`） | VERIFIED(真机) | `[dma-real] cfg=true transfer=true ndtr=0 ccr1=400`（TIM2_UP 触发，把 `[100,200,300,400]` 写进 CCR1） |
| `DMAR` 读回 | NOT VERIFIED | 实测写后立即读回为 0，已披露 |
| Board Timer 资源 | VERIFIED | PA0..PA3=TIM2_CH1..4、PA8=CH1、PA7=CH1N、PA0=TIM5_CH1/AF2、PA1=TIM5_CH2/AF2、PA6=TIM1_BKIN/AF1 |
| 示例 app-pwm / -multi / -adv | VERIFIED(寄存器读回) | 三份演示日志 |
| 示例 app-timer-ic / -encoder / -onepulse | VERIFIED(真机·配置路径) | 三份演示日志（无外部信号，只验证配置与轮询路径；外部脉冲计数仍 NOT VERIFIED） |
| 波形测量（周期/脉宽/极性/中心对齐/安全停止电平） | NOT VERIFIED | 无示波器；负责人仅目测确认有输出与档位 |

## 2. STM32F405/F407

- **真机（STM32F407 · J-Link）Selftest 已跑到 21 条 Timer/PWM 断言全部通过**（记录器级）：
  `docs/evidence/f407-release-selftest-20261227-191017.log` —— `通过=107 / 失败=0`，其中
  `timer.*` **21 条全部 `[通过]`**，含 `[irq] hw_hits=8 sw_hits=9 isr_count=9 quiet_after_stop=true`、
  `[dir] cms_refuse=true`、`[rollback] arr0=41999 … resync=true f2=1000`。
  该轮日志在 `m34d.dps310_hw`（**驱动级硬件自测**）处未打印结论行——
  F407 板上无 DPS310（`identify failed: i2c bus error: no-ack`），已按负责人指示把该断言
  移到可选 feature `driver-hw-selftest`（用户自测，默认不编译）。闸门后 QEMU 复跑 **68/68**。
- 以下 F4 条目仍以 **波形/外部信号为 `NOT VERIFIED`**：输出引脚上的实际波形、IC/编码器
  外部脉冲、死区实际时间、Break 关断行为、DMA 真实传输（F4 侧 `TimerDmaBinding` 仅 H7 实现）。
- F4 Timer 引脚 AF 表**已完成**（本轮）：依据 ST **DS8626 Rev 12 Table 9「Alternate function
  mapping」**（PDF 第 64–66 页）逐列核对，登记在 `src/platform/stm32f4/pinmux.rs`
  （`Tim`/`TimChannel`/`af_for_tim`/`af_for_tim_instance`/`af_for_tim_complementary`/
  `af_for_tim_break`）。LQFP64 引脚集合以 ST open pin data `STM32F405RGTx.xml`（64 引脚）核对。
- F4 板级 Timer 资源**已登记**（`boards/kestrel_f405`，全部经 Board 资源接口，不触碰寄存器）：

  | 资源 | 实例/通道 | 引脚 | AF | 备注 |
  | --- | --- | --- | --- | --- |
  | `pwm_pc6` | TIM3_CH1 | PC6 | 2 | 与 `pwm_pc7/pc8/pc9` 共享周期（同一 TIM3） |
  | `pwm_pc7` | TIM3_CH2 | PC7 | 2 | |
  | `pwm_pc8` | TIM3_CH3 | PC8 | 2 | |
  | `pwm_pc9` | TIM3_CH4 | PC9 | 2 | |
  | `pwm_adv_tim1` | TIM1_CH1 / CH1N | PA8 / PA7 | 1 / 1 | **PA7 同时是板上 SPI1_MOSI**：同固件同时消费 `spi1` 与 `pwm_adv_tim1` 会被 `PinClaim` 拒绝（Busy），属预期 |
  | `timer_ic` | TIM5_CH1 | PA0 | 2 | 与 `timer_encoder` 的 A 相共用 PA0 |
  | `timer_encoder` | TIM5_CH1 / CH2 | PA0 / PA1 | 2 / 2 | |
  | `timer_onepulse` | TIM1_CH1 | PA8 | 1 | 与 `pwm_adv_tim1` 主输出共用 PA8（同 H743 板做法） |

- F4 示例：`applications/examples/pwm_f4_app.rs`（`app` + `app-pwm` + `board-kestrel-f405`），
  经 `pwm_pc6..pwm_pc9` 演示共享周期、Busy 冲突（§5.3/§5.4）、占空比 0/25/50/75/100%、
  频率 50/400/1k/20k Hz、中心对齐与读回。
- 编译证据（本轮，全部 rc=0）：
  `platform-stm32f405,hal,board-kestrel-f405`、`platform-stm32f405,hal,board-kestrel-f405,app,app-pwm`、
  `platform-stm32f407,hal,board-kestrel-f405,app,app-pwm`、`platform-stm32f407,hal,board-kestrel-f405,app`、
  `platform-stm32f405,hal,board-kestrel-f405,selftest`。
- **F4 实机行为（PWM 输出、IC、Encoder、OnePulse、互补/死区/Break、DMA）= `NOT VERIFIED`**。

## 3. 回归基线

| 项目 | 结果 | 证据 |
| --- | --- | --- |
| H743 真机 selftest | **94/94 全通过** | `h743-selftest-timer-pwm-94-of-94-20261227-1558.log` |
| QEMU `selftest`（mps2-an386） | **68/68**（本轮复跑仍 68/68） | `qemu-arm-selftest-irq-path-20261227-1520.log`、`qemu-arm-selftest-timer-pwm-20261227-1533.log` |
| Feature 编译矩阵（8 组） | 全 rc=0 | `timer-pwm-feature-matrix-20261226-212729.log` |
| F4 Board Timer 资源 + `app-pwm`（F405/F407） | 全 rc=0（含 touch pinmux 强制重编 15.3s/15.0s） | `timer-pwm-f4-feature-matrix-20261227-1530.log` |

## 4. 已知缺陷（未关闭）

1. ~~定时器更新中断在 H743 上不触发~~ **已修复（2026-12-27 15:58，94/94）**：根因是
   `SyncMaster` 没有 `Drop`，把 `SMCR` 从模式（SMS=Reset）与 `CR2.MMS` 留在硬件里 → 同一实例后来
   被 `init()` 拿去计时时 `CEN=1` 但 `CNT` 恒 0、`UIF` 永不置位。修复：两个平台的
   `SyncMaster::drop` 先 `safe_stop()` 再清 `SMCR`/`CR2.MMS`；两平台 `timer::init()` 也把
   `SMCR`、`CR2` 清 0（干净实例入口）。修复后 `hw_hits=8`、`saw_uif=true`。
2. `DMAR` 写后立即读回为 0（H7 写缓存行为），真实 burst 行为未验证。
3. 无中断驱动的 CC/BRK/TRG_COM handler（只接了更新事件一条，且当前 FAILED）。
4. 波形类与外部信号类全部 `NOT VERIFIED`（缺仪器/接线）。
5. **ST-Link 被 `stlinkserver`（PID 48372）占用**：`probe-rs reset/download/attach` 报
   `Failed to open probe` / `USB error` / `bulk write timed out`，本轮新增的 2 条断言与诊断日志
   无法上板；需负责人关闭 ST-Link 服务（或重插探针）后再取证。
6. F4 板上 PA7（SPI1_MOSI ↔ TIM1_CH1N）、PA0（IC ↔ Encoder A）、PA8（PWM ↔ OnePulse）为资源共用，
   已在 board 文档标注；同一固件同时消费两者会被 `PinClaim` 拒绝。
