# M7 保护域第一切片：MPU 实测、栈护栏与负向测试 —— 实施与实测记录

> 日期：2026-12-18（第三轮）。配套文件：`docs/known-issues.md`（缺陷登记册，权威状态）、
> `docs/logs/m7-sync-log.md`（上一轮同步原语）、`src/arch/armv7m/mpu.rs`、`src/negative.rs`、`run.sh --neg`。

## 1. 结论先行（一句话）

**QEMU `mps2-an386` 的 Cortex-M4 真实实现了 MPU（8 个区域）**；本轮已打开 MPU + MemManage，
实现了"栈底 32 字节无访问护栏"并在**两个构建配置**下负向实测"越界写 → MemManage 被内核捕获 → 打印
`FAIL-FAST` + `MMFAR` + `CFSR` → 停机"。**任务仍是特权级、区域没有按任务切换 —— 完整保护域未完成**
（登记册 KI-001 仍 OPEN，KI-024 为新增的"只能停机不能恢复"边界）。

同时落地了 `fail_fast`（始终生效的调用方违约检查）与通用负向测试骨架 `./run.sh --neg <case>`，
修复了登记册 KI-003，并用变异测试证明护栏不是空转。

## 2. MPU / PMP 存在性探测（原始证据）

### 2.1 ARM Cortex-M4（QEMU 11.1.0，mps2-an386）

探针：临时在 ARM 固件入口读系统寄存器（**已撤回**，非长期代码）：

```text
PROBE MPU_TYPE=0x00000800 regions=8 CTRL=0x00000000 RNR=0
PROBE RAM=0x20000000 CPUID=0x410fc240
```

解读：

- `MPU_TYPE = 0x0000_0800`：`DREGION = bits[15:8] = 8`，`SEPARATE = bit0 = 0`（统一 MPU，指令/数据同一套区域）；
- `CPUID = 0x410F_C240`：Cortex-M4 r0p0（实现部分）——QEMU 模拟的是带 MPU 的 M4；
- `CTRL = 0`：复位后 MPU 关闭（预期）。

**因此"QEMU mps2-an386 不实现 MPU"的传闻在这个版本/这个 machine 上不成立**，可以写真实 MPU 代码。

### 2.2 RISC-V RV32（QEMU virt）

探针：临时在 RISC-V 固件入口读写 PMP 寄存器（**已撤回**）：

```text
PROBE PMP cfg0=0x0 addr0=0x0 wrote=0x20000000 readback=0x20000000
```

解读：`pmpaddr0` 可写且可原样读回 → PMP 寄存器存在且可配置（QEMU virt 的 PMP 条目数需再读 `pmpcfg*` 逐项确认）。
当时**强制语义未验证**。**2026-12-18 第三轮续已补做并落地**（见 §8）：M 模式下只有锁定条目（`L=1`）
约束 M 模式访问；`arch::riscv32::pmp::arm_no_access_guard` + `--arch riscv --neg mpu-guard` 已负向实测
（`mcause=7`、`mtval=出错地址`、`FAIL-FAST: …PMP…`），变异（去掉 `L` 位）则写入成功、`run.sh` 退出码 1。

## 3. ARM 最小切片的设计

### 3.1 做了什么

| 项 | 位置 | 说明 |
| --- | --- | --- |
| MPU 寄存器层 | `src/arch/armv7m/mpu.rs` | `region_count()`、`control()`、`set_region()`、`clear_region()`、`arm_no_access_guard()`、`disarm_guard()` |
| 默认打开 | `src/platform/qemu_mps2_an386.rs` 的 `init()`（`armv7m::mpu::init()`） | 写 `SHCSR.MEMFAULTENA`，再写 `MPU_CTRL = ENABLE \| PRIVDEFENA` |
| 故障捕获 | `src/arch/armv7m/mpu.rs` 的 `#[exception] fn MemoryManagement()` | 打印 `FAIL-FAST:` + 原因 + `MMFAR` + `CFSR`，`console::halt()` |
| 护栏用例 | `src/negative.rs`（feature `neg-mpu-guard`） | 4 KiB 对齐的 RAM 栈，护栏放在 `[栈底-32, 栈底)`，向 `栈底-28` 写入模拟越界 |

### 3.2 为什么 `PRIVDEFENA = 1`

MPU 默认映射对**特权**访问有效：未被任何区域覆盖的地址走芯片默认映射（Flash 正常取指、SRAM 正常读写、
外设寄存器可访问）。这样：

- 打开 MPU 对内核/平台/驱动的既有特权访问**行为中性**（实测 20/20 自测 debug + release 均不变）；
- 只需要为"想保护的那段地址"配置区域，不必在 8 个区域里给 Flash/SRAM/外设各分配一块背景区；
- 区域匹配**优先于**默认映射：已使能区域内的权限由该区域决定，**与特权级无关**，所以 AP=0b000 的护栏
  对线程模式和处理模式都生效（本轮在两个构建下都验证到了）。

### 3.3 区域 0 的 AP 编码与参数

- `AP = 0b000`（无访问）、`XN = 1`（不可执行）、`SIZE = 32 B → 字段 4`、`ENABLE = 1`；
- 区域号固定 `GUARD_REGION = 0`（编号越小优先级越高，护栏不会被将来新增的背景区遮蔽）；
- `set_region` 做完整参数校验：区域号 < `DREGION`、大小是 ≥32 的 2 的幂、基址按大小对齐；非法返回 `false`。

### 3.4 MemManage handler 为什么停机

当前没有"终止任务并把 CPU 交还调度器"的机制（那要求释放任务的信号量/IPC 等待位与互斥锁所有权）。
带着已损坏的栈继续运行是最危险的选择，所以本切片与内核 `fail_fast` 语义一致：**可诊断地停机**。
升级为故障隔离的改动点集中在 handler 尾部一处，见 KI-024 与本文 §6。

## 4. 负向测试骨架 `./run.sh --neg <case>`

### 4.1 为什么需要

`fail_fast`/MemManage 都是**终态**：触发后固件停机，本次启动不会再有输出，也不可能在 `src/selftest.rs`
里"断言通过并正常退出"。所以每个负向用例**一次启动**，由编译期 feature 单选：

| `--neg <case>` | feature | 触发方式 | 期望日志 |
| --- | --- | --- | --- |
| `recursive` | `neg-recursive` | 同一任务对非递归 `Mutex` 连续两次 `try_lock` | `FAIL-FAST: …互斥锁非递归…` |
| `unlock-not-owner` | `neg-unlock-not-owner` | 未持有锁的任务调用 `unlock` | `FAIL-FAST: …只有互斥锁的持有者…` |
| `mpu-guard`（ARM / RISC-V） | `neg-mpu-guard` | ARM：向 MPU 护栏区 `[栈底-32,栈底)` 写入；RISC-V：向被锁定 PMP 条目覆盖的 32 B 槽写入 | ARM：`FAIL-FAST: …MemManage…` + `MMFAR` + `CFSR`；RISC-V：`FAIL-FAST: …PMP…` + `mtval` + `mcause` |

判定（`run.sh` 的 `MODE=neg` 分支，三条同时成立才通过）：

1. 日志含 ASCII 标记 `FAIL-FAST`（语言无关；`src/lib.rs::fail_fast` 与 MemManage handler 都打印它）；
2. 日志含当前用例名（`recursive-lock` / `unlock-not-owner` / `mpu-guard`，确认跑的是指定用例）；
3. 日志**不含** ASCII 标记 `NEG_NOT_DETECTED`（若违约被静默接受，`src/negative.rs::detected_failure()`
   打印此标记并以退出码 7 结束 → `run.sh` 判失败、退出码 1）。

feature 单选由 `src/negative.rs` 的 `compile_error!` 强制：选 0 个或 ≥2 个都编译失败，避免空壳通过。
`neg-mpu-guard` 在两个端口都有实现（ARM 用 MPU，RISC-V 用 PMP，见 §8）。

### 4.2 实测矩阵（全部退出码 0，日志关键行摘录）

| 命令 | 结果 |
| --- | --- |
| `./run.sh --check --neg recursive` | `FAIL-FAST: 互斥锁非递归：同一任务不能重复加锁` → OK |
| `./run.sh --release --neg recursive` | 同上（release）→ OK |
| `./run.sh --neg unlock-not-owner` | `FAIL-FAST: 只有互斥锁的持有者才能解锁` → OK |
| `./run.sh --release --neg unlock-not-owner` | 同上（release）→ OK |
| `./run.sh --arch riscv --neg recursive` | `FAIL-FAST: 互斥锁非递归：同一任务不能重复加锁` → OK |
| `./run.sh --arch riscv --release --neg recursive` | 同上（RV32 release）→ OK |
| `./run.sh --arch riscv --neg unlock-not-owner` | `FAIL-FAST: 只有互斥锁的持有者才能解锁` → OK |
| `./run.sh --lang en --neg recursive` | `FAIL-FAST: mutex is not recursive: the owning task must not lock it twice` → OK |
| `./run.sh --neg mpu-guard`（debug） | `MPU 区域数=8 护栏已安装=true`；`FAIL-FAST: MemManage…`；`出错地址 MMFAR: 0x20000fe4`；`CFSR: 0x00000082` → OK |
| `./run.sh --release --neg mpu-guard` | `…MMFAR: 0x1fffffe4`；→ OK（release 把该静态栈放在 RAM 起始 0x20000000，护栏紧邻其下） |
| `./run.sh --arch riscv --neg mpu-guard`（debug） | `MPU 区域数=16 护栏已安装=true`；`FAIL-FAST: PMP 护栏拦截了越权访问…`；`出错地址 mtval: 0x80006bc4`；`mcause: 0x00000007` → OK |
| `./run.sh --arch riscv --release --neg mpu-guard` | 同上（`mtval: 0x80002c04`、`mcause=7`）→ OK |
| `./run.sh --lang en --arch riscv --neg mpu-guard` | `FAIL-FAST: PMP guard caught a forbidden access…` → OK |

`MPU 区域数=8` 来自运行时读 `MPU_TYPE`，不是硬编码。
`MMFAR = 护栏基址 + 4` 与故意写入的地址逐位一致；`CFSR = 0x0000_0082 = DACCVIOL(bit1) | MMARVALID(bit7)`。

### 4.3 变异测试（证明护栏不是空转）

- **KI-003**：把 `src/kernel/sync.rs::try_lock` 的递归分支临时改回 `debug_assert!(false,…); return true;`，
  `./run.sh --release --neg recursive` → 输出 `NEG_NOT_DETECTED !!! 未触发快速失败…`，**退出码 1**。
  改回 `fail_fast` 后 → `FAIL-FAST: …` → OK。（临时改动已撤回。）
- **KI-003 修复前对照**：同一探针在修复前的 release 固件上输出 `TEMP-PROBE recursion first=true second=true`
  并继续跑到 `20/20 通过` —— 证明这是一个真实存在、只出现在 release 的互斥破坏路径。
- **mpu-guard（ARM）**：若 `MPU_TYPE.DREGION == 0` 或区域安装失败，`armed=false`，固件打印 `!! MPU 未使能…`
  并走到 `detected_failure()`（`NEG_NOT_DETECTED`），`run.sh` 判失败。硬件若不拦截写入，同样会打印
  `!! 越界写竟然成功返回` 并落入 `NEG_NOT_DETECTED`。
- **mpu-guard（RISC-V）**：把 `pmp.rs` 的配置字节临时改为 `L=0`（`0x18`）→ `armed=true`（配置写入成功）
  但写入**成功返回**，固件打印 `!! 越界写竟然成功返回：MPU 没有拦截（回归）` 与 `NEG_NOT_DETECTED`，
  `run.sh` **退出码 1**。这同时实证了 RISC-V 规则：**M 模式绕过未锁定 PMP 条目，只有 `L=1` 才强制**。
  改动已撤回（恢复 `0x98`）。

## 5. 回归（改动后必须仍然成立）

| 配置 | 结果 |
| --- | --- |
| ARM `./run.sh --check --selftest`（MPU 已开启） | 纯度 OK；`22/22 通过`（第三轮续加链式继承用例后）；退出码 0 |
| ARM `./run.sh --release --selftest`（MPU 已开启） | `22/22 通过`；退出码 0 |
| RISC-V `./run.sh --arch riscv --selftest` | `22/22 通过`；退出码 0 |
| ARM 构建 warning | 0（`negative` 固件 1 处已消） |

含义：默认打开 MPU（PRIVDEFENA）与 MemManage **没有改变**既有调度/IPC/同步原语的行为。

## 6. 未完成的部分与下一步（M7 保护域继续）

按代价从低到高：

1. **按任务自动安装栈护栏**：在任务创建/切换时为每个任务在 `[栈底-32, 栈底)` 安装护栏。区域预算 8 个：
   若同时给多个任务装护栏，可采用"区域 0..3 轮流覆盖 4 个任务"（不完整）或"只为标记为受保护的任务安装"。
   更正确的做法是每个任务用**一个** 4 KiB 区域（栈 RW 非特权/特权）+ 一个背景区，这要求先把
   `TASK_STACK_WORDS = 1024` 的栈按 4 KiB 对齐（`#[repr(align(4096))]`），并重新核算区域数量。
2. **降权到非特权线程**（`CONTROL.nPRIV = 1`）：任务发出 `SVC` 才能进内核；需要设计 SVC 门与 ABI
   （参数校验、返回路径、与 PendSV 的优先级关系）。这是完整任务隔离的核心，工作量最大。
3. **MemManage → 终止违规任务**（KI-024）：任务退出路径须清理其信号量/IPC 等待位与互斥锁所有权，
   否则等待者永久阻塞；与 KI-002/KI-006 一起设计。
4. **RISC-V PMP**：先在 M 模式下写一个"锁定条目 + 无权限 → 访问触发 access fault"的探针，确认强制语义后
   再谈与 ARM 等价的护栏；否则如实保持"RISC-V 无硬件护栏"。
5. **真实芯片**：STM32F405 的 MPU 同样是 8 区域（与 QEMU 一致），但 `PRIVDEFENA` 下外设/Flash 布局不同，
   移植时需核对内存映射。见 `docs/porting-guide.md` §4。

## 7. 复现命令

```bash
cd /Users/wang/projs/KestrelOS
./run.sh --check --selftest            # 22/22（MPU 开启）
./run.sh --release --selftest          # 22/22
./run.sh --arch riscv --selftest       # 22/22
./run.sh --check --neg recursive       # 负向：递归加锁
./run.sh --release --neg recursive
./run.sh --neg unlock-not-owner
./run.sh --release --neg unlock-not-owner
./run.sh --neg mpu-guard               # M7：MPU 栈护栏（仅 ARM）
./run.sh --release --neg mpu-guard
./run.sh --lang en --neg recursive     # 英文固件
```

## 8. 第三轮续：RISC-V PMP 护栏（`src/arch/riscv32/pmp.rs`）

### 8.1 设计

| 项 | 内容 |
| --- | --- |
| 条目 | `GUARD_ENTRY = 3`（`pmpcfg0` 的最高字节；只读改写该字节，不动条目 0–2） |
| 地址 | `pmpaddr3 = (base >> 2) | ((1 << (n-2)) - 1)`，NAPOT，`n = log2(bytes)`，最小 32 B |
| 配置字节 | `0x98 = L(0x80) | A=NAPOT(0b11<<3) | R=W=X=0` |
| 约束 | `base` 按 `bytes` 对齐、`bytes ≥ 32` 且为 2 的幂；条目**锁定后直到复位不可撤除**（无 `disarm`） |
| 探测 | `pmp::entry_count()` 向 `pmpaddr15` 写全 1 读回再清零 → QEMU virt 返回 **16** |
| 捕获 | `rust_trap_handler::classify`：`mcause ∈ {1,5,7}` **且** `pmp::is_armed()` → `TrapCause::AccessFault` → 打印 `FAIL-FAST:` + 本地化原因 + `mtval` + `mcause` 后停机；护栏未装时仍是普通 `fatal_trap`（不把真实内存错误误报为护栏） |

### 8.2 与 ARM MPU 的关键差异（务必写进后续设计）

- **特权级**：ARM 的 MPU 区域对特权访问同样生效（配合 `PRIVDEFENA` 做背景）；RISC-V 端口全程 M 模式，
  **未锁定的 PMP 条目对 M 模式完全无效**，必须 `L=1`，而锁定不可逆 → RISC-V 护栏是"一次性到复位"的。
- **粒度/位置**：ARM 护栏覆盖 `GUARDED_STACK` 栈底下方 32 B（真实"栈越界"位置）；RISC-V 护栏覆盖一个独立的
  32 B 静态槽 `GUARD_SLOT`（等价于"越界落在护栏页"），因为当前没有非 M 模式任务栈需要保护。
- **错误信息**：ARM 用 `MMFAR`/`CFSR.MMARVALID`；RISC-V 用 `mtval`/`mcause`（7 = store/AMO access fault）。

### 8.3 实测（2026-12-18 第三轮续）

```text
$ ./run.sh --arch riscv --neg mpu-guard
  MPU 区域数=16 护栏已安装=true
FAIL-FAST: PMP 护栏拦截了越权访问（条目已锁定且 R=W=X=0），内核已捕获并停机
  出错地址 mtval: 0x80006bc4
  mcause        : 0x00000007
== 负向测试（mpu-guard）结束：已触发 FAIL-FAST 并停机 ==
OK: 负向测试通过

$ ./run.sh --arch riscv --release --neg mpu-guard
  ... mtval: 0x80002c04, mcause: 0x00000007 ... OK

$ ./run.sh --lang en --arch riscv --neg mpu-guard
FAIL-FAST: PMP guard caught a forbidden access (locked entry with R=W=X=0) ... OK
```

**变异**：`cfg_byte` 改为 `0x18`（`L=0`）→ `护栏已安装=true` 但输出 `!! 越界写竟然成功返回：MPU 没有拦截（回归）`
与 `NEG_NOT_DETECTED`，`run.sh` 退出码 **1**（已恢复 `0x98`）。

**回归**：同轮 ARM `--check --selftest`、`--release --selftest`、`--lang en --selftest`、
RISC-V `--selftest`、`--release --selftest` 全部 **22/22**、退出码 0；`--neg recursive`/`unlock-not-owner`
ARM/RISC-V 全部通过；ARM/RISC-V warning 0。

### 8.4 仍未做（保持 KI-001 OPEN）

- 任务仍在 M 模式（RISC-V）/特权线程模式（ARM）：**没有非特权执行级**，所以 PMP/MPU 目前只用于"护栏捕获"，
  不是任务间隔离。
- RISC-V 没有 U 模式任务、没有 `ecall` 系统调用门（现在的 `ecall` 只用于切换请求）、没有 `MPRV` 访问切换；
  PMP 护栏也没有按任务安装，也没有"撤销"（锁定不可逆，需要复位或重新规划条目）。
- 捕获后只能停机（KI-024）；没有"终止违规任务、调度器继续"。

## 9. 第三轮续 3：非特权线程模式实证（`./run.sh --neg unpriv`，仅 ARM）

### 9.1 为什么做这个探针

KI-001 的未完成部分是"任务仍运行在特权级"。要把任务降权，先得确认两件硬件事实：
(A) `CONTROL.nPRIV=1` 是否真的让线程模式失去特权；(B) 在 `PRIVDEFENA=1` 的 MPU 配置下，
非特权模式是否只能访问被显式授权的区域。负向用例 `neg-unpriv` 用最小代码把这两点做实，
为下一步"非特权任务 + SVC 门"排除硬件不确定性。

### 9.2 配置（8 个区域里的 3 个）

| 区域 | 范围 | AP | XN | 目的 |
| --- | --- | --- | --- | --- |
| 1 | Flash `0x0000_0000` + 4 MiB | `0b110`（特权/非特权只读） | 0（可执行） | 降权后仍可取指执行本固件 |
| 2 | `UNPRIV_STACK`（4 KiB 对齐静态栈） | `0b011`（两侧可读写） | 1（不可执行） | 线程模式 `SPSEL=0` 用 MSP；异常压帧需要栈可写，否则会变成 `MSTKERR` |
| 其余 RAM | 未被任何区域覆盖 | — | — | `PRIVDEFENA` 只对特权生效 → 非特权访问被拒 |

降权与越权读放在一个 `#[unsafe(naked)]` 裸汇编函数 `run_unprivileged(stack_top, target)` 里：
`msr msp, r0` → `mrs/orr/msr control`（置 bit0 `nPRIV`）→ `isb` → `ldr r3, [r1]`（target 即被读地址）→ 自旋。
**为什么必须裸汇编**：普通 Rust 函数里改 MSP 后编译器仍按"SP 没变"访问局部变量/溢出槽，
实测降权后先撞上的是新栈上界外的溢出写（`MMFAR=新栈顶+0xb4`），证据不干净；裸汇编没有局部变量，
`MMFAR` 精确等于 `target`。

### 9.3 实测（ARM debug）

```text
$ ./run.sh --neg unpriv
  MPU 区域数=8 护栏已安装=true
FAIL-FAST: MemManage：MPU 护栏拦截了越权访问（栈越界写/读/执行），内核已捕获并停机
  出错地址 MMFAR: 0x20000000
  CFSR          : 0x00000082
== 负向测试（unpriv）结束：已触发 FAIL-FAST 并停机 ==
OK: 负向测试通过
```

- `PRIV_DATA` 符号地址 = `0x20000000`（`llvm-nm`），**MMFAR 与之逐位一致**；
- `CFSR = 0x82 = DACCVIOL | MMARVALID`（没有 `MSTKERR`，说明异常压帧用区域 2 的栈成功）；
- 非特权代码取指成功（否则是 IACCVIOL 且 MMFAR 无效）→ 区域 1 的 `AP=0b110` 授权按预期工作，
  被拒的只是**未授权 RAM 的数据访问**。

**变异**：把裸汇编里的 `orr r2, r2, #1` 改为 `nop`（不降权）→ 读取成功、进入静默自旋，
`run.sh` 在超时后判失败（修复 KI-026 后：`!! 负向测试失败：日志里没有行首 FAIL-FAST:`，退出码 **1**）。
改动已撤回。

### 9.4 尚未做（KI-001 仍 OPEN）

- 没有把"任务"降权：目前只有负向固件在启动线程里做了探针；调度器还没有 `unprivileged` 任务属性、
  PendSV 返回路径不切换 `CONTROL.nPRIV`、初始任务帧也没有非特权入口。
- 没有系统调用门：非特权任务一旦需要打印、让出、退出、拿锁，就必须经 `SVC` 进内核；当前 `SVCall`
  只服务首次任务启动，没有参数校验/返回值/`SYS_EXIT` 语义。
- 没有按任务的 MPU 区域切换（每个非特权任务至少需要"栈区域 + 可选数据区域"，8 个区域放不下 16 个任务：
  需要按任务的数据段/栈段合并、或只让少量受保护任务使用并轮换区域）。
- 异常捕获后仍只能停机（KI-024）。

### 9.5 建议的实现顺序

1. `Task` 增加"非特权"属性（默认 `false` 不影响现有 22 条自测）；
2. `pendsv_switch` / 首次启动按该属性设置或清除 `CONTROL.nPRIV`（Handler 模式写 CONTROL，异常返回后生效）；
3. `SVCall` 门：从异常帧取 `r0-r3`/`r12`，校验服务号后分派最小 syscall 集（`yield`、`exit`、`write`、`lock/unlock`）；
   非法服务号 → 终止任务；
4. 非特权任务的 MPU 规划（栈区域 + 只读代码；内核对象仅特权可访问）；
5. 负向测试：非特权任务调 `svc` 传非法指针 / 直接写内核对象 → 内核拒绝或 MemManage → 终止该任务、调度器继续。

## 10. 第三轮续 4：ARM 非特权任务 + SVC 系统调用门（最小闭环）

> 这是 KI-001 的实质推进：**一个由调度器调度的真实任务，以非特权线程模式运行，只能经 `svc` 与内核交互**。
> 仍然不是通用任务隔离（见 §10.5 与登记册 KI-001）。

### 10.1 新增/修改的部件

| 部件 | 位置 | 说明 |
| --- | --- | --- |
| 任务属性 | `src/kernel/task.rs` | `Task.unprivileged: AtomicBool`（默认 `false`，既有任务全是特权级）；`unprivileged()` / `set_unprivileged()` |
| 调度器查询 | `src/kernel/sched.rs` | `set_unprivileged(index, bool)`、`current_unprivileged()`、`is_unprivileged(index)`、`exit_current()`（置 `Dormant` + `clear_wait` + 请求切换）；`MAX_TASKS` 16 → **17** |
| 系统调用 ABI | `src/kernel/syscall.rs`（新） | 服务号：`SYS_YIELD=0`、`SYS_EXIT=1`、`SYS_REPORT=2`；未知号返回 `-1`（`SYS_EINVAL`）。`dispatch(nr,a0,a1)->isize`；结果槽 `report_value()`/`exit_code()`/`reset_results()` |
| ARM 用户态包装 | `src/arch/armv7m/syscall.rs`（新） | `unsafe fn syscall(nr,a0)->isize`：`svc 0`，`r12`=服务号、`r0`=参数、返回值读 `r0`；`yield_now()/report()/exit()` |
| `SVCall` 分派 | `src/arch/armv7m/task.rs` | 分支 A：`BOOT_SVC_PENDING.swap(false)` 为真时是"首次进入任务"跳板（复位 PSP，原逻辑）；分支 B：读 `psp::read()` 指向的 8 字硬件帧，`[4]=r12` 服务号、`[0]=r0` 参数、把返回值写回 `[0]`，调 `kernel::syscall::dispatch` |
| 特权级切换 | `src/arch/armv7m/switch.rs` | `pendsv_switch` 在 `on_context_saved` 之后调用 `apply_thread_privilege()`：Handler 模式读 `CONTROL`，按 `sched::current_unprivileged()` 置/清 bit0，变化时写回并 `isb`（只改 bit0，保持 `SPSEL=1`） |
| 首任务入口 | `src/arch/armv7m/task.rs` | `start_first_task` 置 `BOOT_SVC_PENDING=true`，并把 `CONTROL = 2 | nPRIV` 作为第二个参数传给 `enter_first_task`（原来汇编里写死 `#2`） |
| 自测任务 | `src/selftest.rs` | `unpriv`：槽位 16、优先级 2、`UNPRIV_STACK` 按 **8 KiB 对齐**；`start()` 在调度前装 MPU 区域 1/2 并 `reset_results()`；入口调 `report(0x51A7)` → `yield_now()` → `report(0x51A8)` → `exit(0xE417)` |

### 10.2 为什么 `unpriv` 栈要 8 KiB 对齐、区域 2 要 8 KiB

第一次只给 `TaskStack` 的 4 KiB `buf` 配了 4 KiB 区域，任务一启动就 `MemManage MMFAR=0x2000c000`：
`TaskStack` 除 `buf` 外还有 `regs: EntryRegs`（入口 R4–R11 捕获缓冲），任务入口包装会**从任务自身（非特权）
写它**，而它恰在 `buf` 末尾之外。区域大小必须是 2 的幂 → 取 8 KiB 并让栈对象 `#[repr(align(8192))]`。
这是真实调试记录，不是推测。

### 10.3 自测断言 `m7.unprivileged_task_syscalls`（ARM 专属，共 23 条）

- 任务在入口用 `mrs r0, control` **自证**：`bit0 (nPRIV) == 1` 才走成功路径；否则退出码 `0xE4FF`。
- 成功路径退出码 `0xE417`（若某步 syscall 返回值非 0 则 `0xE401/2/3`）。
- 编排者在 T23 轮询 `syscall::exit_code()`（最多 12 tick）并断言：退出码 `0xE417`、最后 `SYS_REPORT` 值
  `0x51A8`、任务状态 `Dormant`、`sched::is_unprivileged(IDX_UNPRIV) == true`。
- 实测（ARM debug）：`[diag] unpriv exit_code=Some(58391) report=Some(20904)`（0xE417 / 0x51A8）→
  `[通过] m7.unprivileged_task_syscalls`，`23/23 通过`。release 与英文构建同样 **23/23**。
- **变异**：把 `apply_thread_privilege` 里的条件改成恒假（永不置 nPRIV）→ 任务读到 `nPRIV=0` → 退出码
  `58623 = 0xE4FF` → `[失败] m7.unprivileged_task_syscalls`，`22/23 通过`，`run.sh` 退出码 **1**。已恢复。
- RISC-V 端口没有 U 模式任务/`ecall` 服务分派 → 该任务与断言用 `#[cfg(feature = "arch-armv7m")]` 门控，
  RISC-V 自测仍是 **22/22**（同一份源码，少一条 ARM 专属断言）。

### 10.4 内核纯度

`./run.sh --check` 的机械检查抓到 `kernel/syscall.rs` 与 `kernel/sched.rs` 的 `///` 文档里出现了架构字眼
（"PendSV"），已改为"请求重新调度/挂起的切换"；复查 `OK: kernel 无架构/平台依赖`。

### 10.5 仍然 OPEN（KI-001）与下一步

- **区域是固定的两份，不是按任务动态分配**：区域 1（Flash `AP=0b110`、可执行）与区域 2（`unpriv` 的 8 KiB
  栈 `AP=0b011`）。8 个区域容不下多个非特权任务各自的栈 + 数据区；当前其它 RAM 对非特权被默认映射拒绝
  （这点由硬件强制），但还没有"每个任务独立数据区、内核对象对其他任务不可见"的通用图纸。
- **syscall 集极小且没有指针参数**：没有 `write(buf,len)`/`lock`/`unlock`/`queue_*`；加入指针类服务前必须
  用 `Task::stack_contains`/数据区范围校验，并做"非法指针 → 返回错误而非内核故障"的负向测试。
- **`SYS_EXIT` 不清理资源**：只置 `Dormant` + 切换；调用者必须不持有互斥锁/不处于等待；`Dormant` 任务
  的栈/TCB 永久占位（`MAX_TASKS` 上限）。
- **违规访问仍整机停机**（KI-024）；**RISC-V 无 U 模式**。
- 下一步：把 `write`/`lock`/`unlock` 做成带指针校验的 syscall；按任务建立"栈区域 + 可选数据区域"的
  区域分配器（或限制受保护任务数量并轮换）；MemManage/access fault 改为终止当前任务并让调度器继续；
  RISC-V U 模式 + `ecall` 服务分派 + PMP TOR 条目覆盖内核/用户区。

## 11. 第三轮续 6：第一个带指针参数的 syscall —— `SYS_WRITE` 与内核侧校验

### 11.1 接口与校验规则

- ABI：`SYS_WRITE = 3`，`a0 = ptr`、`a1 = len`（`r0`/`r1`）。ARM 包装 `arch::armv7m::syscall::syscall(nr,a0,a1)`
  增加第二个参数（`inout("r1") a1`）；`SVCall` 从异常帧取 `[4]=r12` 服务号、`[0]=r0`、`[1]=r1`。
- 内核 `kernel::syscall::sys_write` 的**拒绝优先**顺序：
  1. `len > WRITE_CAPTURE_CAP(16)` → `-1`（不截断）；
  2. `ptr.checked_add(len)` 回绕 → `-1`；
  3. `ptr < task.stack_lower() || ptr+len > task.stack_upper()` → `-1`（只允许调用者**自己的栈**）；
  4. 通过后才 `copy_nonoverlapping` 到 16 字节内核静态捕获缓冲（`UnsafeCell`），返回 `len`。
- 非法指针不会导致内核故障、也不会终止任务；`captured_write(&mut [u8;16])` 仅供内核侧测试读取。

### 11.2 自测覆盖（`m7.unprivileged_task_syscalls`，ARM 23 条之一）

`unpriv` 任务新增三步，结果并入退出码：

| 步骤 | 调用 | 期望 | 失败码 |
| --- | --- | --- | --- |
| 正向 | `SYS_WRITE(栈上 b"KESTREL-USER", 12)` | 返回 12；内核捕获 12 字节逐字节等于原串 | `0xE404` |
| 负向 1 | `SYS_WRITE(0x2000_0000, 4)`（内核 RAM） | 返回 -1，内核不读该地址 | `0xE405` |
| 负向 2 | `SYS_WRITE(msg.ptr, 0xFFFF_FFF0)`（越界/近回绕） | 返回 -1 | `0xE406` |

成功路径仍为退出码 `0xE417`。实测 ARM debug：
`[diag] unpriv exit_code=Some(58391) report=Some(20904) capture_len=Some(12)` → `[通过] m7.unprivileged_task_syscalls`，`23/23`。
release 23/23、英文 23/23 passed；RISC-V 22/22（该用例 ARM 专属）；`--neg unpriv`/`--neg mpu-guard` 通过；warning 0。

**变异**：把第 3 条范围校验改为 `if false && …` → 内核真的从 `0x2000_0000` 拷走 4 字节：
`[diag] unpriv exit_code=Some(58373=0xE405) … capture_len=Some(4)`、`[失败] m7.unprivileged_task_syscalls`、
`22/23`、`run.sh` 退出码 **1**（已恢复）。说明负向用例确实在守护"内核不替用户读栈外内存"。

### 11.3 仍然 OPEN

- 只允许**栈**缓冲区；还没有按任务的独立数据区（非特权任务无法拥有栈以外的可写内存）。
- 只有 `write` 一个指针类服务；`lock/unlock/queue_*`、`read` 等未接入，内核对象的用户态 API 是下一步。
- 捕获缓冲 16 字节仅用于验证语义，不是通用控制台输出通道。

## 12. 第三轮续 7：用户态内核对象服务 `SYS_LOCK / SYS_UNLOCK`，以及设计缺陷 KI-028

### 12.1 接口

| 服务 | 号 | 参数 | 返回 | 说明 |
| --- | --- | --- | --- | --- |
| `SYS_LOCK` | 4 | `id` | 0 成功；`-1` 非法 id | 获取内核拥有的用户态互斥锁 `USER_MUTEXES[id]`（4 把，带优先级继承与定向移交）；可**阻塞** |
| `SYS_UNLOCK` | 5 | `id` | 0 成功；`-1` 非法 id 或非持有者 | 只有当前持有者能释放；**不能**直接调 `Mutex::unlock()`（非持有者解锁在内核是 `fail_fast`，而用户输入不可信，必须可拒绝） |

内核侧另有 `kernel_try_lock(id)` / `kernel_unlock(id)`（仅内核/自测可用的特权接口）与 `user_mutex_owner(id)` 诊断。

### 12.2 KI-028：为什么 `sys_lock` 不能直接调用 `Mutex::lock()`

第一版实现就是 `m.lock()`，结果自测固件打印完"自测套件"后**整机挂死**（`run.sh` 30 s 超时，退出码 124）。
根因：`lock()` 在 `port::critical` 返回后循环重试，它假设"阻塞后调用者马上被切走"（线程模式下挂起的 PendSV
会立即抢占线程）。但 `sys_lock` 运行在 `SVCall` **Handler 模式**里，挂起的 PendSV 不能抢占 SVCall 处理器 →
`lock()` 再次看到锁被占用、再次 `block_current`、再次循环，处理器永不返回，PendSV 永不执行。

修复：新增 `Mutex::lock_once_or_block()`——同一临界区里"空闲则置 owner；被占用则置等待位 + `set_wait_owner`
+ `block_current(Mutex)`"，**只阻塞一次就返回**。`sys_lock`：`try_lock()` 失败才调用它，随后把 0 写回
异常帧 `r0` 并返回；异常返回时 PendSV 尾链切换。解锁方定向移交并唤醒后，任务从原异常帧恢复，`svc` 之后
读到的 `r0` 就是 0 —— 对用户就是一次普通阻塞调用。任务上下文的 `Mutex::lock()` 保持不变。

### 12.3 自测（并入 `m7.unprivileged_task_syscalls`）

- 任务步骤：`SYS_LOCK(0)` → `SYS_UNLOCK(0)` → `SYS_LOCK(9)`（非法，须 -1）→ `SYS_UNLOCK(9)`（须 -1）→
  `SYS_UNLOCK(0)`（未持有，须 -1）→ **`SYS_LOCK(2)`（2 号锁被编排者先持有，此处阻塞）** → `SYS_REPORT(0x51A9)`
  → `SYS_UNLOCK(2)` → `SYS_EXIT(0xE417)`；新增失败码 `0xE407..0xE40E`。
- 编排者：`orch_entry` 开头 `kernel_try_lock(2)` 持锁；T23 先轮询到 `unpriv` 为 `Blocked+Mutex`、且尚未退出、
  `user_mutex_owner(2)==Some(orch)`，再 `kernel_unlock(2)` 放行，轮询退出码并核对最后上报 `0x51A9`、捕获缓冲、
  2 号锁最终空闲。
- 实测 ARM debug：
  `[diag] unpriv exit_code=Some(58391) report=Some(20905) capture_len=Some(12) blocked_obs=true owner_orch=true held=true released=true`
  → `[通过] m7.unprivileged_task_syscalls`，`23/23 通过`。release 23/23、英文 23/23 passed；
  RISC-V 22/22（`held_for_block` 等 ARM 专属代码门控，RISC-V warning 0）；`--neg unpriv`、`--neg mpu-guard` 通过。
- **变异**：把"被占用时的 `lock_once_or_block()`"改成直接 `return SYS_EINVAL`（不阻塞）→
  `exit_code=Some(58380=0xE40C)`、`blocked_obs=false`、`[失败] m7.unprivileged_task_syscalls`、`22/23`、退出码 1（已恢复）。
  早先另一变异（忽略非法 `id`）→ `0xE409=58377`、`22/23`、退出码 1。

### 12.4 仍 OPEN（KI-001）

- 只有 4 把固定 id 的互斥锁；没有信号量/队列/超时锁等待的用户态服务；无"任务退出自动释放其持有的内核对象"。
- 仍无按任务的独立数据区与动态 MPU 区域；`SYS_EXIT` 不清锁（当前 `unpriv` 退出前自行解锁）。
- 违规访问仍整机停机（KI-024）；RISC-V 无 U 模式。

## 13. 第三轮续 8：违规的**非特权任务**被终止，调度器继续（KI-024 第一切片，仅 ARM）

### 13.1 机制（`src/arch/armv7m/mpu.rs` 的 `MemoryManagement`）

处理器先判断故障来源：

```text
if sched::current_unprivileged() {
    TASK_FAULT_COUNT += 1; LAST_TASK_FAULT_ADDR = MMARVALID ? MMFAR : 0;
    sched::exit_current();   // 当前任务置 Dormant、clear_wait、请求重调度
    return;                  // 异常返回 → 挂起的重调度被尾链执行 → 切到下一个就绪任务
} else {
    // 原语义：打印 FAIL-FAST + 原因 + MMFAR + CFSR，然后 console::halt()
}
```

- 故障发生在**线程模式**（非特权任务用 PSP）。`MemoryManagement` 返回时，挂起的 PendSV 被**尾链**执行：
  它保存的正是这份异常帧所在的上下文；`on_context_saved` 见当前任务已是 `Dormant`，不把它放回就绪位图，
  于是选中下一个就绪任务恢复。**故障任务再也不会被调度，其它任务继续运行。**
  （与 `SYS_LOCK` 阻塞路径同一条"在异常处理器里让出 + 异常返回尾链切换"的机制，见 §12.2。）
- **特权/内核代码**的 MemManage 仍走原停机路径（内核已损坏，继续跑只会扩大破坏）。`--neg mpu-guard` 与
  `--neg unpriv` 都是从这个分支验证的，仍通过。
- 诊断：`mpu::task_fault_count()`、`mpu::last_task_fault_addr()`。

### 13.2 自测（ARM 专属，新增第 24 条断言）

- 新任务 `unpriv_bad`：槽位 17、优先级 2、`UNPRIV_BAD_STACK`（8 KiB 对齐）→ 由新的 MPU **区域 3**（8 KiB，`AP=0b011`）
  覆盖；`sched::set_unprivileged(IDX_UNPRIV_BAD, true)`。入口故意 `read_volatile(0x2000_0000)`。
- `m7.fault_terminates_unprivileged_task`：轮询到任务 `Dormant` 且 `task_fault_count() >= 1`；断言
  `terminated && faults == 1 && last_addr == 0x2000_0000 && is_unprivileged`。
  它之后的 T23 及最终退出仍然全部通过 —— 系统在"违规任务被杀"后继续运行就是恢复的证据。
- 实测 ARM debug：
  `[diag] unpriv_bad terminated=true faults=1 last_addr=0x20000000` → `[通过] m7.fault_terminates_unprivileged_task`；
  `[diag] unpriv exit_code=Some(58391) … blocked_obs=true …` → `[通过] m7.unprivileged_task_syscalls`；`24/24 通过`。
  release `24/24`、英文 `24/24 passed`；RISC-V debug/release `22/22`（两个 ARM 专属用例门控）；warning 0。
- **变异**：把分支条件改成 `if false && …`（回到整机停机）→ 日志出现
  `FAIL-FAST: MemManage… MMFAR: 0x20000000` 后无退出，`run.sh` 30 s 超时、退出码 **124**（已恢复）。
- 改动：`MAX_TASKS` 17 → 18；MPU 区域使用情况：1 = Flash `RO/X`、2 = `unpriv` 栈、3 = `unpriv_bad` 栈（共 8 个中的 3 个）。

### 13.3 仍 OPEN（KI-024 剩余）

- 被终止任务持有的内核对象不释放：若它持有 `SYS_LOCK` 的互斥锁，该锁保持锁定、等待者永久阻塞（`unpriv_bad`
  不持锁，未触发）；需要"任务退出/被杀时释放其持有的互斥锁并清理等待位"。
- 只接管了 MemManage；BusFault/UsageFault/HardFault 仍是默认停机路径。
- RISC-V 的 PMP access fault 仍只打印停机（没有 U 模式任务可终止）。

## 14. 第三轮续 9：退出/被终止任务的内核对象清理（KI-024 / KI-001 剩余项）

- **问题**：任务若持有 `SYS_LOCK` 拿到的用户态互斥锁后退出或被 MemManage 终止，锁会永久保持锁定，等待者永久阻塞。
- **实现**：`kernel::syscall::release_user_mutexes_for_current() -> u32` —— 遍历 `USER_MUTEXES`，
  `owner() == Some(sched::current_index())` 的锁由内核代调 `unlock()`（有等待者则定向移交并唤醒，
  `recompute_effective_priorities` 撤回提升），返回释放个数并累计到 `total_released_count()`。
  调用点：`SYS_EXIT` 分支与 `MemoryManagement` 的"终止违规非特权任务"分支 —— 两处 `CURRENT` 都仍指向
  要离开的任务，`unlock()` 的持有者校验因此成立。
- **自测**：`unpriv_bad` 在越权之前先 `SYS_LOCK(3)`；T24 断言加强为 `total_released_count() == 1` 且
  `user_mutex_owner(3).is_none()`。实测：
  `[diag] unpriv_bad terminated=true faults=1 last_addr=0x20000000 lock3_released=true` → `24/24 通过`
  （ARM debug/release/英文）；RISC-V 22/22；`--neg unpriv`、`--neg mpu-guard` 通过；warning 0。
- **变异**：把两处释放调用都注释掉 → `lock3_released=false`、`[失败] m7.fault_terminates_unprivileged_task`、
  `23/24 通过`、`run.sh` 退出码 1（已恢复）。
- **仍 OPEN**：只有 `USER_MUTEXES` 被清理；"释放时有等待者 → 定向移交唤醒"尚无专门等待者场景验证（只验了 owner 归 None）；
  特权/内核故障仍整机停机；只接管 MemManage；RISC-V access fault 仍只停机。

## 15. 第三轮续 10：内核代任务释放锁时的"定向移交 + 唤醒"（等待者场景）

| 步骤 | 谁 | 动作 / 期望 |
| --- | --- | --- |
| 0 | 编排者（特权） | `kernel_try_lock(2)` + `kernel_try_lock(4)`（4 号是"放行闸门"） |
| 1 | `unpriv_bad`（非特权） | `SYS_LOCK(3)`、`SYS_LOCK(1)` 成功；`SYS_LOCK(4)` **阻塞**在闸门 |
| 2 | `unpriv`（非特权） | `SYS_LOCK(2)` 阻塞 → T23 放行后上报 `0x51A9`、解锁 2 → `SYS_LOCK(1)` **阻塞**（1 号由 `unpriv_bad` 持有） |
| 3 | 编排者 | 轮询确认 `unpriv` 阻塞在 1 号锁、`owner(1)==unpriv_bad`、已上报 `0x51A9`；然后解锁 **4 号** |
| 4 | `unpriv_bad` | 继续 → 越权读 `0x2000_0000` → MemManage → 内核终止并 `release_user_mutexes_for_current()` 释放 **3、1、4** 三把锁 |
| 5 | 内核 | 1 号有等待者 → `Mutex::unlock` **定向移交**（owner 写成 `unpriv`）+ `sched::wake` |
| 6 | `unpriv` | `SYS_LOCK(1)` 返回 0 → 上报 `0x51AA` → `SYS_UNLOCK(1)` → `SYS_EXIT(0xE417)` |

- 断言：`waiter_on_lock1`、`gate_released`、`lock1_handed_off`、`report == 0x51AA`、
  `total_released_count() == 3`、3/4 号 owner 归 None、1 号最终空闲。
- 实测：`[diag] unpriv exit_code=Some(58391) report=Some(20906) capture_len=Some(12) blocked_obs=true owner_orch=true held=true released=true waiter1=true gate4=true lock1_free=true`，`24/24`。
- **变异**：`Mutex::unlock` 的移交里去掉 `sched::wake(index)` → `unpriv` 永远等不到 1 号锁，`20/24`（含
  `m7.fault_terminates_unprivileged_task` 失败），退出码 1（已恢复）。
- 说明：用例靠"内核预先持闸门 → 观测到等待者 → 再放行"三步建立确定性，不依赖调度巧合；
  `USER_MUTEX_COUNT` 由 4 扩到 8 只是为了让 0..4 号锁彼此独立。

## 16. 第三轮续 11：用户态信号量（`SYS_SEM_TAKE` / `SYS_SEM_GIVE`）

### 16.1 接口与语义

| 服务 | 号 | 参数 | 返回 | 说明 |
| --- | --- | --- | --- | --- |
| `SYS_SEM_TAKE` | 6 | `id` | `0` 已取到；`SYS_RETRY(-2)` 已阻塞过、请重试；`-1` 非法 id | 计数 0 时**只阻塞一次**就返回 |
| `SYS_SEM_GIVE` | 7 | `id` | `0` 成功；`-1` 非法 id | 计数 +1（饱和到 `u32::MAX`）+ 唤醒最高有效优先级等待者 |

- 对象：内核静态拥有 `USER_SEMS: [Semaphore; 4]`（初值 0）。用户只传 `id`，不传地址。
- **为什么 `SYS_SEM_TAKE` 要返回"重试"而不是像 `Mutex` 那样直接阻塞到成功**：信号量的标准语义是
  "被唤醒 ≠ 拿到计数"（计数可能被更高优先级任务抢先取走），所以内核在 Handler 模式里只做
  "登记等待 + 阻塞一次"（`Semaphore::take_once_or_block`，与 KI-028 同源的原因：Handler 模式不能用
  "阻塞后循环重试"），把重试放在**用户态包装** `sys::sem_take` 的循环里 —— 每次重试都是一次新的 `svc`，
  语义清晰且不占用内核栈。

### 16.2 自测（并入 ARM 专属 `m7.unprivileged_task_syscalls`）

1. `sem_give(0)` → `sem_take(0)`：自给自取，验证基本往返；
2. `sem_take(9)`、`sem_give(9)`：非法 id 必须 `-1`（不触碰内核对象、不故障）；
3. `sem_take(1)`（计数 0）：**阻塞**；T23 轮询到 `Blocked+Notification` 后 `kernel_sem_give(1)` →
   任务被唤醒、包装重试 `SYS_SEM_TAKE` 成功 → 上报 `0x51AC` → 退出 `0xE417`；
4. 断言：`waiter_on_sem && sem_given && user_sem_count(1)==0 && user_sem_count(0)==0`。

实测 ARM debug：
`[diag] unpriv exit_code=Some(58391) report=Some(20908) capture_len=Some(12) blocked_obs=true owner_orch=true held=true released=true waiter1=true gate4=true lock1_free=true waiter_sem=true sem_given=true sem_drained=true`
→ `[通过] m7.unprivileged_task_syscalls`、`24/24 通过`。

**变异**：把 `SYS_SEM_TAKE` 换成"只 `try_take`、失败返回 `-1`"（不阻塞）→
`[失败] m7.unprivileged_task_syscalls`、`23/24 通过`、`run.sh` 退出码 1（已恢复）。
另一个变异（`give` 不递增计数）→ 自测直接超时（既有 `sync.*` 用例先崩），说明改动会被第一时间发现。

### 16.3 仍 OPEN（KI-001）

- 没有 IPC 队列（`Queue`）的用户态服务；没有超时锁/超时信号量等待（当前只有"永久等待"）。
- 仍无按任务的独立数据区与动态 MPU 区域（非特权任务只能访问自己的栈 + 只读 Flash）。
- RISC-V 无 U 模式任务，上述服务都只在 ARM 端口生效。

## 17. 第三轮续 12：用户态 IPC 队列（`SYS_Q_SEND` / `SYS_Q_RECV`）

| 服务 | 号 | 参数 | 返回 | 说明 |
| --- | --- | --- | --- | --- |
| `SYS_Q_SEND` | 8 | `id`, `value`（≤ `0x7FFF_FFFF`） | `0` 已入队；`SYS_RETRY(-2)` 满、已阻塞过请重试；`-1` 非法 id/值域越界/已关闭 | `Queue::send_once_or_block` |
| `SYS_Q_RECV` | 9 | `id` | `>=0` 消息值；`SYS_RETRY(-2)` 空、已阻塞过请重试；`-1` 非法 id | `Queue::receive_once_or_block` |

- 对象：内核静态拥有 `USER_QUEUES: [Queue<4,1>; 2]`（容量 4、单字消息）。用户只传 `id`/值，不传内核地址。
- 阻塞语义与信号量一致：Handler 模式里"检查 + 登记等待位 + `block_current(Send/Receive)`"在**同一个临界区**完成，
  只阻塞一次就返回 `SYS_RETRY`；ARM 包装 `sys::q_send/q_recv` 循环重发系统调用（唤醒 ≠ 拿到：空位/消息可能被
  更高优先级任务先取走）。避免重蹈 KI-028（Handler 模式里用带重试循环的 `Queue::send/receive` 会挂死）。
- 非负返回值即消息值，因此消息值限制在 31 位内；错误/重试码为负数。
- 自测：`q_send(0,0x1234)`/`q_recv(0)` 往返；`q_send(9,1)`、`q_recv(9)` 必须 -1；`q_recv(1)` 在空队列阻塞
  （T23 观测 `Blocked+Receive`）→ `kernel_q_try_send(1,0xBEEF)` → 唤醒收到 `0xBEEF` → 上报 `0x51AD` → 退出 `0xE417`；
  断言 `waiter_on_q && q_sent && user_q_len(0)==0 && user_q_len(1)==0`。实测
  `[diag] unpriv exit_code=Some(58391) report=Some(20909) … waiter_q=true q_sent=true q_drained=true` → `24/24`。
- **变异**：`SYS_Q_RECV` 改成只 `try_receive`（空返回 -1、不阻塞）→ `[失败] m7.unprivileged_task_syscalls`、`23/24`、
  `run.sh` 退出码 1（已恢复）。
- 仍未做：超时锁/超时信号量/超时收发、队列关闭的用户态服务、按任务独立数据区与动态 MPU 区域、RISC-V U 模式。
