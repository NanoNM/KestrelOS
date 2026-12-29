# MCU 时钟配置教程：以 STM32H743 / KestrelOS 为例

> 面向对象：要在 KestrelOS 上**改目标频率**、**给新板/新芯片配时钟**、或**排查时钟树问题**的开发者。
>
> 读完本文你应当能够：
> 1. 说清 `HSE/HSI → PLL1 → SYSCLK → CPU/AHB/APB` 这条链上每个分频器与派生量；
> 2. 在板级声明一个目标频率（例如 64 MHz → 400 MHz），并把它落到 `clock.rs` 的寄存器序列；
> 3. 配好 VOS、`FLASH_ACR`、总线分频，并**回读校验 + 失败回退**；
> 4. 知道改时钟会连带影响哪些东西（SysTick 重装值、DWT 频率、定时器时钟、I2C 内核时钟、自测判据）；
> 5. 用自测 + 诊断行验证，并能看懂常见报错。
>
> 本文所有"已实机验证"的数值都来自 **H743 实机日志**（2026-12-29，`refactor/skyward-minimal-os`，
> 板级 `CLOCK = 400 MHz`）；未上机的内容一律标 `NOT VERIFIED`。

---

## 0. 先看结论：一页速查

| 项 | 64 MHz 方案（历史默认） | 400 MHz 方案（当前板级 `CLOCK`） |
| --- | --- | --- |
| 参考源 | HSE 8 MHz | HSE 8 MHz |
| PLL1 | M=1 / N=32 / P=4（VCO 256 MHz） | M=1 / N=100 / P=2（VCO 800 MHz） |
| SYSCLK | 64 MHz | 400 MHz |
| `D1CPRE`（CPU） | /1 → 64 MHz | /1 → **400 MHz** |
| `HPRE`（AHB/HCLK） | /1 → 64 MHz | /2 → **200 MHz** |
| `D1PPRE/D2PPRE1/D2PPRE2/D3PPRE`（APB1–4） | /1 → 64 MHz | /2 → **100 MHz** |
| 定时器内核时钟（APB×2，分频≠1） | 64 MHz | **200 MHz**（APB1/2 的 TIM2–TIM5、TIM1/8） |
| VOS（`PWR_D3CR.VOS`） | 复位默认 `0b01` | 写 `0b11` 后 `VOSRDY=1`（见 §6.5 命名说明） |
| `FLASH_ACR` | `LATENCY=2`、`WRHIGHFREQ=1`（自动按实际频率调；回读 `0x12`，`PRFTEN` 位写后读回 0） | `LATENCY=6`、`WRHIGHFREQ=2`（回读 `0x26`） |
| DWT `CYCCNT` 频率 | 64 MHz（1 cycle = 15.625 ns） | **400 MHz**（1 cycle = 2.5 ns） |
| 1 kHz SysTick 重装值 | 63999 | **399999** |
| 实机自测 | 94/94（默认）、122/122（`m1-selftest`） | **94/94、122/122**（2026-12-29） |

实测对照（同一套断言，仅频率不同，取"非 rt-profile 的 `m1-selftest` 构建"）：

| 指标 | 64 MHz（2026-12-28 发布口径） | 400 MHz（2026-12-29） |
| --- | --- | --- |
| SysTick ISR 最长（静默窗口） | 2831 cycles / **44 µs** | 5093 cycles / **12.7 µs** |
| 最长关中断（静默窗口） | 850 cycles / **13.3 µs** | 1502 cycles / **3.8 µs** |
| 1 kHz 抖动 max | 221 cycles / **3 µs** | 312 cycles / **0.78 µs** |
| 纯 ISR→任务唤醒 | 3588 cycles / **56 µs** | 6608 cycles / **16.5 µs** |
| 请求 API 往返（min/avg/max） | 130 / 133 / 167 µs | 39 / 39.6 / 50 µs |
| `tick_load` last / max | 2807 / 3343 cycles | 5089 / 6253 cycles（预算 400000） |

> 周期数**变大**（Flash 等待周期从 2 变 6、总线分频）、微秒数**大幅变小**（主频 ×6.25）——
> 这正是"按 cycles 记账 + 按 `cycles_per_second` 换算"必须写对的原因（§5）。

---

## 1. 时钟树全景

```text
        HSE 8 MHz (晶振)                    HSI 64 MHz (内部 RC)
             │                                   │
             ▼                                   │
      PLLCKSELR.PLLSRC=HSE(2), DIVM1=1           │
             │                                   │
             ▼                                   │
   VCO = 8 MHz / M * N                           │
   (M=1,N=100 → 800 MHz ≤ wide VCO 836 MHz)      │
             │                                   │
             ▼  DIVP1 = P (2)                    │
        PLL1 → 400 MHz ──┐                       │
                         ▼                       ▼
                   CFGR.SW = PLL1 / HSI ──► SYSCLK
                                                │
              ┌──────────────┬──────────────────┼───────────────────┐
              ▼              ▼                  ▼                   ▼
        D1CPRE (/1)     HPRE (/2)       D1PPRE/D2PPRE1/D2PPRE2/D3PPRE (/2)
          CPU 400         AHB/HCLK 200      APB1/APB2/APB3/APB4 = 100
                            │                     │
                            │                     ├─ 定时器: APBx×2 = 200 MHz（分频≠1 时）
                            │                     ├─ I2C 内核时钟: 由 D2CCIP2R/D3CCIPR 选择（本仓库用 HSI 64 MHz）
                            │                     └─ ...
                            ▼
                      SysTick（内核时钟源，reload = SYSCLK/tick - 1）
                      DWT CYCCNT（= CPU 时钟，无分频）
```

前置条件（高频必须，顺序不能颠倒）：

1. **VOS 电压档**（`PWR_D3CR.VOS`）先抬上去并等 `VOSRDY`；
2. **`FLASH_ACR` 等待周期 + `WRHIGHFREQ`** 先加够（先加等待再升频！）；
3. 再开 HSE → 配 PLL → 写总线分频 → 切 `SW` 到 PLL1。

任何一步回读不符/超时 → 立刻回退 HSI 64 MHz（`enter_hsi_fallback`），**绝不带着半个配置升频**。

---

## 2. 仓库里"时钟"分布在哪些文件（各自职责）

| 文件 | 职责 | 你改频率时会碰它吗 |
| --- | --- | --- |
| `boards/XHH743/config.rs` | **板级时钟事实源**：`CLOCK: ClockSpec { hse_hz, sysclk_hz, tick_hz }` + 编译期 `assert!(spec_supported(&CLOCK))` | ✅ 改目标频率改这里 |
| `src/runtime.rs::boot_clock()` | 启动用哪份声明：有 Board → `board::CLOCK`；无 Board → 平台 `DEFAULT_CLOCK`；**`h743-clk64` feature 强制 64 MHz 覆盖** | 一般不改（看清优先级） |
| `src/platform/stm32h743/clock.rs` | 方案表 `plan_for()`、PLL/分频/VOS/Flash 常量、`init_with_timeout()` 寄存器序列、回退、诊断、`info()/registers()/sysclk_hz()` | ✅ 新增频率方案改这里 |
| `src/platform/stm32h743.rs::init_with()` | 平台初始化：`clock::init(spec)` → 64 MHz 时自动 `tune_flash_for_64mhz()` → 开 DWT → `hires::init(sysclk_hz)` → `init_tick_timer(sysclk_hz/tick-1)` | 派生量在这对齐 |
| `src/arch/armv7m/mod.rs` | `init_tick_timer()`、`tick_reprogram()/tick_rearm()`、`retune_tick_period()`、DWT `enable_cycle_counter()/cycles()` | 时钟切换后重装 SysTick 用 |
| `src/selftest.rs::check_h7_clock()` | 实机断言 `m7h.clock_hse_pll`：按**启动声明**校验寄存器回读 + DWT 标定 + 回退探针 | ✅ 校验逻辑在这 |
| `src/hal/stm32h743/pwm.rs`、`src/platform/stm32h743/timer.rs` | 定时器/PWM 从 `clock::timer_clocks()` 推导定时器时钟；`max_period()` 决定自动预分频上限 | 改频率后要复测 |
| `scripts/h743-regs.sh`、`scripts/h743-vos-probe.sh` | 直接读/写 H743 时钟相关寄存器（排查用） | 排障时用 |

优先级关系（容易踩坑）：

```text
h743-clk64 feature  >  board::CLOCK  >  平台 DEFAULT_CLOCK
```

`boards/XHH743/config.rs` 的 `CLOCK` 现在是 **400 MHz**；`h743-clk64` 只在"要跑 64 MHz 基线"时用
（不改板级文件）。**默认 `hw.sh --chip h743 --selftest` 走的是 400 MHz**。

---

## 3. 动手：把板级时钟从 64 MHz 改成 400 MHz（完整步骤）

> 这个例子就是本仓库实际发生过的改动（`85eb8d8` 起板级 `CLOCK` 变 400 MHz，2026-12-29 实机跑通）。

### Step 1：选目标频率，先做可行性检查

- HSE 8 MHz、wide VCO 上限 836 MHz → 400 MHz 可走 `M=1, N=100, P=2`（VCO 800 MHz）。
- CPU 最高 400 MHz（VOS0）→ `D1CPRE = /1`；AXI/AHB 最高 200 MHz → `HPRE = /2`；
  APB1–4 最高 100 MHz → `D1PPRE = D2PPRE1 = D2PPRE2 = D3PPRE = /2`。
- 定时器时钟 = APB×2（分频≠1）→ 200 MHz；I2C 内核时钟走 HSI 64 MHz（由 `D2CCIP2R`/`D3CCIPR` 选）。

### Step 2：改板级声明

```rust
// boards/XHH743/config.rs
pub const CLOCK: ClockSpec = ClockSpec {
    hse_hz: 8_000_000,
    sysclk_hz: 400_000_000,   // ← 目标
    tick_hz: 1_000,
};
```

文件里有两条编译期断言兜底：`CLOCK.validate()`（整除/范围）与 `spec_supported(&CLOCK)`
（平台是否支持该组合）。**声明了平台没实现的频率会直接编译失败**，不会跑起来才炸。

### Step 3：在 `clock.rs` 里登记方案

```rust
// 400 MHz 方案常量（已存在）
pub const HSE_PLL400_M: u32 = 1;   // 8 MHz 基准
pub const HSE_PLL400_N: u32 = 100; // VCO 800 MHz
pub const HSE_PLL400_P: u32 = 2;   // SYSCLK 400 MHz
pub const D1CPRE_DIV_400: u32 = 1;
pub const HPRE_DIV_400: u32 = 2;
pub const PCLK1_PLL400_HZ: u32 = SYSCLK_PLL400_HZ / HPRE_DIV_400 / 2; // 100 MHz
pub const PCLK2_PLL400_HZ: u32 = SYSCLK_PLL400_HZ / HPRE_DIV_400 / 2; // 100 MHz
pub const FLASH_LATENCY_400MHZ: u32 = 6;
pub const FLASH_WRHIGHFREQ_400MHZ: u32 = 2;
pub const VOS_SCALE_FOR_400MHZ: u32 = VOS_SCALE_1; // 实际写入值 = 0b11，见 §6.5
```

`plan_for(spec)` 返回 `ClockPlan { m, n, p, high_speed, … }`；`high_speed: true` 表示"要走 VOS + Flash +
总线分频"的路径。

### Step 4：初始化寄存器序列（`init_with_timeout`）

```text
1.  在 PLL1 上？→ 先切回 HSI（CFGR.SW=HSI，等 SWS=HSI），再关 PLL1（CR.PLL1ON=0，等 PLL1RDY=0）
2.  确保 HSI 开且就绪
3.  plan.high_speed → setup_high_speed()          ← VOS + FLASH_ACR（先于升频）
4.  开 HSE（CR.HSEON=1），**有界**等 HSERDY
5.  PLLCKSELR = (DIVM1 << 4) | PLLSRC_HSE
6.  PLLCFGR   = PLLRGE_8_16MHZ << 2 | DIVP1EN
7.  PLL1DIVR  = (N-1) | ((P-1) << 9) | (1<<16) | (1<<24)
8.  CR.PLL1ON=1，有界等 PLL1RDY
9.  setup_prescalers(high_speed)                  ← 写 D1CFGR/D2CFGR/D3CFGR（切 SW 之前）
10. CFGR.SW = PLL1，有界等 SWS = PLL1
11. SYSCLK_HZ.store(plan.sysclk_hz); SOURCE.store(HsePll)
```

失败错误码：`1=HseTimeout`、`2=PllTimeout`、`3=SwitchTimeout`、`4=UnsupportedSpec`、
`5=HighSpeedSetupFailed`。任一失败 → `enter_hsi_fallback()`（切 HSI 64 MHz、分频全 /1、关 HSE/PLL）。

### Step 5：高频前置条件（`setup_high_speed`）

```text
VOS:  读 PWR_D3CR → 不等目标值就写（保留其它位）→ 等 VOSRDY → 回读校验
      写/读地址：PWR_D3CR = PWR_BASE(0x5802_4800) + 0x18；VOS 在 bits 15:14，VOSRDY 在 bit 13
Flash: 读 FLASH_ACR → 设 LATENCY(3:0) 与 WRHIGHFREQ(5:4) → 回读校验
      FLASH_ACR = 0x5200_2000
```

`setup_high_speed()` 里有一行 `[diag] h7_vos ...` 和 `[diag] h7_flash_setup ...`，启动日志里能直接看到
写前/写后/VOSRDY 的结果——**排障先看这两行**。

### Step 6：对齐派生量（最容易漏的一步）

改完 SYSCLK，下面这些**不会自动跟着变**，必须显式对齐：

| 派生量 | 由谁设置 | 说明 |
| --- | --- | --- |
| SysTick 重装值 | `init_tick_timer(&mut SYST, sysclk/tick - 1)` | 在 `platform::init_with()` 里按**实际** `sysclk_hz` 算；**运行中换时钟**必须重装（`retune_tick_period`） |
| DWT / `hires` 换算 | `hires::init(sysclk_hz, cycles)`、`cycles_per_second()` | DWT = CPU 时钟；换算 µs 用 `cycles / (cps / 1_000_000)` |
| 定时器时钟 | `clock::timer_clocks()`（读 D2CFGR 的 APB 分频反推 ×2） | 200 MHz 下 16 位定时器要自动选 PSC（§6.4） |
| Flash 取指 | 64 MHz 时 `tune_flash_for_64mhz()` 自动按实际频率调；400 MHz 由 `setup_high_speed()` 配 | `if sysclk_hz <= 100_000_000 { tune_flash_for_64mhz() }` |
| 自测判据阈值 | RT-02 断言里按 `cycles_per_second` 换算（50 µs → `cps/1e6*50` cycles） | 不要把周期数写死成 64 MHz 的值 |

### Step 7：构建 + 跑自测验证

```bash
# 构建（默认 = 板级 CLOCK，即 400 MHz）
cargo build --release --no-default-features \
  --features platform-stm32h743,hal,board-xh-h743,selftest

# 烧录 + 自测 + RTT
KESTREL_NO_RECORD=1 ./scripts/hw.sh --chip h743 --selftest --no-build \
  --timeout 150 --log /tmp/clk.log

# 看时钟诊断 + 结果
grep -aE 'h7_vos|h7_flash|h7_clock|m7h.clock_hse_pll|自测结果' /tmp/clk.log
```

期望（400 MHz，`docs/evidence/h743-clk400-selftest-94of94-20261229-2328.log`）：

```text
[diag] h7_vos d3cr_before=0x00006000(vos=1) d3cr_after=0x0000e000(vos=3) vosrdy=true
[diag] h7_flash_setup acr_before=0x00000037 want=0x00000026 acr_after=0x00000026
[diag] h7_clock src=HsePll sysclk=400000000 cpu=400000000 h=200000000 p1=100000000 p2=100000000
        high_speed=true hserdy=true pllrdy=true sws_pll=true pllsrc_hse=true
        divm1=1 divn1=99 divp1=1 rge=3 divp1en=true vos=3 acr=0x00000026
        d1cfgr=0x00000048 d2cfgr=0x00000440 fallback=true restored=true
        avg=400058 nominal=400000 dev_permille=0 ok=true
[通过] m7h.clock_hse_pll
自测结果     : 94/94 通过
```

`avg/nominal` 是 DWT 实测的"每拍周期数 / 标称"（`nominal = sysclk_hz / tick_hz`），容差 ±3%（±30‰）。
`400058 / 400000` → 1‰，正常。

---

## 4. 为什么高频下"周期数变大、微秒数变小"

| 项 | 64 MHz | 400 MHz | 原因 |
| --- | --- | --- | --- |
| CPU 主频 | 64 MHz | 400 MHz | 6.25× |
| Flash 等待周期 | 2（`tune_flash_for_64mhz` 自动调） | 6（高频方案） | 取指更慢 → 同样代码的 **cycle 数**变多 |
| 总线 | 全 /1 | CPU /1、AHB /2、APB /2 | 外设/内存访问的周期数变多 |
| 1 µs 对应 cycles | 64 | 400 | 所以 µs 数 = cycles / 400 |
| 实测 SysTick | 2831 cycles = 44 µs | 5093 cycles = 12.7 µs | cycles 多 1.8×，µs 少 3.5× |

**结论**：改频后要分别看 cycles 与 µs；自测里按 "µs × cps/1e6" 算阈值，自动适配。

---

## 5. 自测是怎么"校验时钟树"的（`check_h7_clock`）

`src/selftest.rs::check_h7_clock()` 做四件事：

1. **寄存器回读**：`hse_rdy / pll_rdy / sws_pll / pllsrc_hse / divm1 / divn1 / divp1 / rge / divp1en`；
2. **方案比对**：`spec = runtime::boot_clock()` → `plan_for(&spec)`，核对 `divm1==m`、`divn1==n-1`、
   `divp1==p-1`、`sysclk==spec.sysclk_hz`；高频方案再核 `vos`、`acr`、`cpu/hclk/pclk1/pclk2`；低速方案核
   `cpu==hclk==pclk1==pclk2==sysclk`；
3. **DWT 标定**：32 拍窗口量 `cycles/拍`，与 `sysclk_hz/tick_hz` 比，容差 ±3%；
4. **回退探针**：`enter_hsi_fallback()` → 用**标准 64 MHz 声明 + 0 超时**跑 `init_with_timeout` →
   必须 `HseTimeout` 且停在 `HsiFallback`；随后 `clock::init(&spec)` 恢复，并
   `retune_tick_period(sysclk/tick - 1)` 重装 SysTick。

**关键**：期望值来自 `runtime::boot_clock()`（板级 `CLOCK` / `DEFAULT_CLOCK` / `h743-clk64` 覆盖），
**不是**写死平台默认的 64 MHz。否则把板级改成 400 MHz 时，测试会拿 64 MHz 的期望值去比实测的 400 MHz
→ 误报失败；而且旧实现还会在"恢复"时把时钟切回 64 MHz，SysTick 却仍是 400 MHz 的重装值 →
节拍变成 6.25 ms 一拍（`dev_permille=5182` 就是这么来的）。这是 2026-12-29 修掉的两个测试自身缺陷（§7）。

---

## 6. 常见坑（踩过的都在这里）

### 6.1 改 PLL 之前必须先切回 HSI

RM0433 要求：PLL1 使能时不能改 `PLLCKSELR/PLLCFGR/PLL1DIVR`。`init_with_timeout` 一进来就做：
`SW=HSI → 等 SWS → PLL1ON=0 → 等 PLL1RDY=0`，**然后**才写 PLL 参数。手写寄存器（排查脚本）也要照这个顺序。

### 6.2 换时钟必须重装 SysTick

时钟树切换**不会**改 `SYST_RVR`。运行中改频率后不重装，节拍周期就错：
400 MHz 的 `400000-1` 在 64 MHz 下 = 6.25 ms 一拍（反之 64 kHz 的 `64000-1` 在 400 MHz 下 = 0.16 ms）。
本仓库的恢复路径用 `arch::armv7m::cpu::retune_tick_period(reload)`（写 `RVR/CVR` 并同步 `TICK_PERIOD_CYCLES`）。
**启动时**由 `platform::init_with()` 的 `init_tick_timer` 一次配好。

### 6.3 Flash 取指等待周期：复位默认 0x37 是给 400 MHz 的

复位后 `FLASH_ACR = 0x37`（`LATENCY=7`、`WRHIGHFREQ=3`、预取关）。64 MHz 下这等于**每条取指多等 5 个周期**，
是 RT-02 之前所有内核路径的公共成本（RT-02.4 实测：调成 `LATENCY=2` 后 `tick_total` −24%）。
所以平台初始化里按**实际** `sysclk_hz` 决定：

```rust
if sysclk_hz <= 100_000_000 {
    let _ = clock::tune_flash_for_64mhz();   // LATENCY=2 / WRHIGHFREQ=1 / PRFTEN=1
}
// > 100 MHz：由 clock::init 的 setup_high_speed() 按 400 MHz 方案配 6 / 2
```

**顺序**：先加等待周期（`FLASH_ACR`）再升频；64 MHz 的 `tune_flash_for_64mhz` 在 `clock::init` 之后调用
（此时频率已降到 64 MHz，可以安全下调等待周期）。

### 6.4 定时器时钟 = APB×2，且 TIM3/TIM4 是 16 位 → 必须自动选 PSC

`clock::timer_clocks()`：APB 分频 ≠1 时定时器时钟 = PCLK×2。400 MHz 方案下：
APB1/2 = 100 MHz → 定时器 = **200 MHz**（APB 分频 /1 时 = PCLK）。

**坑**：200 MHz 下 1 kHz 的 PWM 需要 `ARR+1 = 200000`，但 TIM3/TIM4 的 ARR 只有 16 位 →
`199999 & 0xFFFF = 3391`，实际输出变成 58.9 kHz。`configure_pwm()` 的预分频搜索是
"若 `ticks-1 > max_period()` 就 `psc++`"，所以**前提是 `max_period()` 报对位宽**：

```rust
// src/platform/stm32h743/timer.rs（2026-12-29 修复）
pub fn max_period(self) -> u32 {
    match self {
        Instance::Tim2 | Instance::Tim5 => u32::MAX,  // 32 位
        Instance::Tim3 | Instance::Tim4 => 0xFFFF,    // 16 位 ← 之前误报 u32::MAX
        Instance::Tim1 | Instance::Tim8 => 0xFFFF,    // 16 位
    }
}
```

修后 200 MHz / 1 kHz 自动选 `PSC=3`、`ARR=49999`（`[rollback] psc0=3 arr0=49999 f2=1000`）。
F4 实现原本就是对的（`src/platform/stm32f4/timer.rs::max_period`），H743 是漏改。

### 6.5 VOS 编码与命名：`0b11` 是什么？

本仓库 `clock.rs` 里写的是 `pub const VOS_SCALE_1: u32 = 0b11;`（`VOS_SCALE_FOR_400MHZ` 引用它）。
实测（2026-12-29）：写 `VOS = 0b11` 后 `PWR_D3CR` 由 `0x6000`（VOS=1）变为 `0xE000`（VOS=3），
`VOSRDY=1`，400 MHz 方案 PLL 锁定、`selftest`/`m1-selftest` 全通过。

**命名坑**：不同来源对 `VOS[1:0]` 的编码并不一致——本仓库 `clock.rs` 注释里同时写过
"`0b11`=SCALE1（libopencm3）"与"按 ST HAL `0b11`=SCALE0"两种说法，且常量名 `VOS_SCALE_1`
与"`0b11`=SCALE0"的字面也对不上。README 级的**实践口径**是：

1. 以**实机回读 + 行为**为准：本板写 `0b11` 后 `VOSRDY=1` 且 400 MHz 稳定运行，这一档在
   STM32H743IIT6 上可用；
2. 换芯片/换板要改 VOS 时，**先查 RM0433 对应 revision 的 `PWR_D3CR.VOS` 表 + ST HAL 的宏定义**，
   不要只看本仓库常量名；
3. 若将来重命名该常量（`VOS_SCALE_1` → 与手册一致的 `VOS0/SCALE0`），要同步 `clock.rs` 注释与
   `check_h7_clock` 的 `vos_ok` 判据。

时序上还有一条硬要求：**先抬 VOS、等 `VOSRDY=1`，再改 Flash 等待、再开 HSE/PLL**。`setup_high_speed()`
若等不到 `VOSRDY` 直接返回 `false` → `init_with_timeout` 回退 HSI 并报错误码 5，不会带着半个配置升频。

### 6.6 DWT = CPU 时钟，不是固定 1 MHz

`DWT_CYCCNT` 每 CPU 周期 +1（无分频）。所以：
- 换算 µs：`cycles * 1_000_000 / cycles_per_second()`（`hires::cycles_per_second()` 来自 `sysclk_hz`）；
- 400 MHz 下 `average = 400058` 表示每拍 400000 cycles = 1 ms；
- 看 `tick_load budget`：`budget = cps / tick_hz`（400 MHz → 400000；64 MHz → 64000），它随频率自动变。

### 6.7 回退路径会"悄悄"换频率

`enter_hsi_fallback()` 把 SYSCLK 切到 HSI 64 MHz、分频全 /1、关 HSE/PLL；**SysTick 重装值不变**。
所以任何回退/探测之后必须 `clock::init(&spec)` + 重装 SysTick，否则时间基准是错的。
自测里的 `selftest_fallback_probe`（0 超时）就是专门验这条回退路径，随后必须恢复。

### 6.8 别把"期望值"写死成 64 MHz

新加断言时用 `runtime::boot_clock()` / `sysclk_hz()` / `cycles_per_second()` 推导，不要硬编码 64000、
64000000 或 N=32/P=4。本次修的两个 bug（`check_h7_clock` 期望写死 64 MHz、`max_period` 写死 TIM3 32 位）
都是"只在某个频率下成立"的隐性假设。

---

## 7. 案例：2026-12-29 修掉的两个 bug（都发生在 400 MHz 下）

| # | 症状（日志） | 根因 | 修复 |
| --- | --- | --- | --- |
| 1 | `[失败] m7h.clock_hse_pll`；`high_speed=false`；`sysclk=400000000`；`avg=395680 nominal=64000 dev_permille=5182` | `check_h7_clock` 用 `DEFAULT_CLOCK`(64 MHz) 当期望；`restored=init(&DEFAULT_CLOCK)` 把时钟降回 64 MHz 且没重装 SysTick | 改为按 `runtime::boot_clock()`（板级声明）校验；恢复也用该声明并 `retune_tick_period` |
| 2 | `[失败] timer.pwm_multi_channel_and_conflict`、`timer.pwm_center_alignment`、`timer.pwm_reconfig_rollback`；`[center] edge_arr=3391 f=58962` | 400 MHz → 定时器时钟 200 MHz；`max_period()` 对 TIM3/TIM4 误报 `u32::MAX` → ARR=199999 被硬件截断为 3391 | `max_period()` 按真实位宽：TIM3/TIM4/TIM1/TIM8 = `0xFFFF`；自动选出 `PSC=3` |

修完：400 MHz 下 `selftest 94/94`、`m1-selftest 122/122`（2026-12-29 实机）。
验证日志：`docs/evidence/h743-clk400-selftest-94of94-20261229-2328.log`、`docs/evidence/h743-clk400-m1selftest-122of122-20261229-2329.log`。

---

## 8. 排查手册

### 8.1 启动日志怎么读

| 诊断行 | 看什么 | 异常含义 |
| --- | --- | --- |
| `[diag] h7_vos d3cr_before=... d3cr_after=... vosrdy=` | VOS 是否写成功、VOSRDY 是否置位 | `vosrdy=false` / `vos` 不是目标 → 电压档没抬上去（VOS 编码、`SYSCFG.ODEN`、`PWR_CR3` 供电模式） |
| `[diag] h7_flash_setup acr_before=... want=... acr_after=` | Flash 等待周期是否写进 | `acr_after != want` → FLASH 写被拒/被别的代码改回 |
| `[diag] h7_high_speed_failed acr=... d3cr=...` | 前置条件失败后回退 | 伴随错误码 5 |
| `[diag] h7_clock ...` | 全量寄存器回读 + 方案比对 + DWT 标定 | 逐字段对 §3 Step 7 的期望值 |
| `[diag] h7_flash_64mhz ...` | 64 MHz 下等待周期自动调 | 实测 `acr_before=0x37 want=0x112 acr_after=0x12`：`LATENCY=2`、`WRHIGHFREQ=1` 生效；`PRFTEN`（bit8）写后回读为 0（该位在 H7 AXI ACR 上未生效），成功判据只看 LATENCY/WRHIGHFREQ |
| `[diag] tick_load ... budget=` | `budget = cps / tick_hz` | budget 不对 → `sysclk_hz`/`hires` 没对齐 |

### 8.2 直接用 probe-rs 看寄存器

```bash
# 默认看 D3CR / CSR1 / PWR_CR3 / FLASH_ACR / RCC_CR
./scripts/h743-regs.sh

# 指定地址（b32 读）——例如 RCC_D1CFGR=0x58024418、RCC_D2CFGR=0x5802441C、PLL1DIVR=0x58024430
./scripts/h743-regs.sh 0x58024418 0x5802441C 0x58024430

# VOS 编码 / ODEN 探测（会写寄存器：先 reset，再试 ODEN/VOS；只在排查时用）
./scripts/h743-vos-probe.sh
```

对应地址（RM0433，RCC 基址 `0x5802_4400`）：`CR +0x00`、`CFGR +0x10`、`D1CFGR +0x18`、`D2CFGR +0x1C`、
`D3CFGR +0x20`、`PLLCKSELR +0x28`、`PLLCFGR +0x2C`、`PLL1DIVR +0x30`；`PWR_D3CR = 0x5802_4818`；
`FLASH_ACR = 0x5200_2000`。

### 8.3 症状 → 可能原因

| 症状 | 先查 |
| --- | --- |
| 自测里时钟断言失败，但 `sysclk_hz` 对 | 期望值来源（是不是 64 MHz 写死）、`high_speed` 是否与方案一致、DWT 标定（`avg/nominal`） |
| `dwt` 读数/换算 µs 差 6 倍 | `hires::cycles_per_second()` / `sysclk_hz` 与实际频率不一致（时钟换了但 cps 没更新） |
| 节拍变慢（~6.25 ms 一拍） | 时钟降回 64 MHz 但 SysTick 仍是 400 MHz 重装值；或反之 |
| PWM 频率对不上/偏高几十倍 | 16 位定时器 ARR 被截断：`max_period()` 位宽、PSC 选择 |
| 高频起不来、`VOSRDY` 恒 0 | VOS 编码/ODEN/供电模式；`PWR_CR3`、`SYSCFG_PWRCR` |
| 高频能起但一进中断就 HardFault | Flash 等待周期不足（先升频后加等待）、VOS 没稳 |
| I2C 波特率不对 | I2C 内核时钟（`D2CCIP2R.I2C123SEL`/`D3CCIPR.I2C4SEL`，本仓库用 HSI 64 MHz）与 `TIMINGR` 是否按新内核时钟重算 |

---

## 9. 移植到新 MCU / 新板时的检查清单

- [ ] 板级 `CLOCK`：`hse_hz`（晶振实际值！）+ `sysclk_hz` + `tick_hz`；确认 `validate()` 与 `spec_supported`。
- [ ] 目标频率的可行性：VCO 范围、PLL 输出上限、CPU/AHB/APB 上限、Flash 等待周期表、VOS 档位。
- [ ] `plan_for()` 加方案；`ClockPlan { m, n, p, high_speed }` 填对；必要时 `PLLCFGR`（RGE/分频位域）按该芯片改。
- [ ] `init_with_timeout()` 的寄存器序列：先切 HSI→关 PLL→（高频）VOS+Flash→HSE→PLL→分频→SW→状态记录。
- [ ] 每步**有界等待 + 回读校验**；失败 → 回退 HSI 并设错误码。
- [ ] 派生量：`init_tick_timer` 重装值、`hires::init(sysclk_hz)`、`timer_clocks()`、I2C 内核时钟、
      `tune_flash_for_64mhz` 的触发条件（`sysclk_hz <= 100 MHz`）。
- [ ] 自测：`check_h7_clock` 按 `boot_clock()` 校验；判据按 `cycles_per_second()` 换算；
      `max_period()`/定时器位宽与芯片一致（16 位 vs 32 位）。
- [ ] 验证：`selftest` → `m1-selftest` →（如有）`m1-soak` → 记录 `[diag] h7_clock` 与 `avg/nominal`。
- [ ] 如实标注：新频率的实机证据（日志路径）；没上机就写 `NOT VERIFIED`。

---

## 10. 参考

- 寄存器与时钟树：ST **RM0433**（STM32H742/743/753 Reference Manual）§7 RCC、§4.3.8 Flash latency、
  `PWR_D3CR`（VOS/VOSRDY）。
- 代码：`src/platform/stm32h743/clock.rs`（方案 + 序列 + 回退）、`src/platform/stm32h743.rs`（init_with）、
  `src/arch/armv7m/mod.rs`（SysTick/DWT）、`boards/XHH743/config.rs`（板级声明）。
- 自测：`src/selftest.rs::check_h7_clock`；实时性：`docs/architecture/rt-02-optimization.md`。
- 实际日志：`docs/evidence/h743-release-selftest-*.log`（历史 64 MHz）、
  `docs/evidence/h743-clk400-selftest-94of94-20261229-2328.log`、
  `docs/evidence/h743-clk400-m1selftest-122of122-20261229-2329.log`（2026-12-29，400 MHz）。
- 排查脚本：`scripts/h743-regs.sh`、`scripts/h743-vos-probe.sh`。
