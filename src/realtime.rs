//! 实时性实测探针（`realtime` feature）—— 用**硬件周期计数器**量开销。
//!
//! # 这是什么
//!
//! 不是自测（不自证功能对错），而是**测量**：在真实芯片上把调度器几条关键路径的
//! 耗时用 CPU 周期数记下来，打印统计（min/avg/max/spread），作为 `docs/realtime.md`
//! §3 那些"必须在真实硬件上测量"的指标的第一批实测数据。
//!
//! 全部测量只依赖两个公开原语：`platform::cycles()`（ARM 实机 = DWT `CYCCNT`；
//! QEMU 返回 `None` → 探针打印"本平台无周期计数器"后退出）与既有的任务/IPC API。
//! 内核、调度器、节拍处理**没有任何测量钩子或额外分支**——测到的就是平时运行的代码。
//!
//! # 四项指标
//!
//! 1. `tick_interval`：最高优先级任务反复 `delay_ticks(1)`，两次"恢复执行"之间的
//!    周期数。标称值 = `CORE_CLOCK_HZ / TARGET_TICK_HZ`（F407 = 16000 周期 = 1 ms）。
//!    它 = 节拍周期 + 唤醒路径抖动（SysTick 挂起 → ISR → 调度记账 → PendSV → 恢复）。
//! 2. `drift`：`delay_ms(1000)` 前后同时读 `ticks()` 与周期计数器，比较"经过的周期数"
//!    与"经过的节拍数 × 标称周期"，得到节拍相对核心时钟的偏差（ppm）。
//! 3. `ipc_wake`：低优先级发送者 `try_send` 唤醒一个**更高优先级、正阻塞接收**的任务；
//!    从发送者取时间戳到接收者被唤醒后的第一条语句之间的周期数 = IPC 唤醒 + 抢占切换延迟。
//! 4. `yield_round_trip`：两个同优先级任务互相 `task_yield()`，一次往返的周期数；
//!    除以 2 即一次上下文切换（含 PendSV 进出与调度器记账）的粗略开销。
//!
//! # 不能证明什么
//!
//! - 没有外部事件引脚/逻辑分析仪：**不测**"引脚边沿 → ISR 第一条指令"的中断延迟；
//! - 不测最长关中断时间 / WCET（需要逐点插桩，见 `docs/realtime.md` §3）。
//!
//! 运行：
//! ```bash
//! cargo +stable build --release --no-default-features --features platform-stm32f407,realtime
//! # 烧录后 probe-rs attach 抓 RTT 日志（见 docs/stm32f407-port-log.md §3）
//! ```

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::kernel::ipc::{Queue, Timeout};
use crate::kernel::sync::Semaphore;
use crate::platform;
use crate::tasks::*;

// 运行模式互斥：探针不能和 app / selftest 同时编译。
#[cfg(any(feature = "app", feature = "selftest"))]
compile_error!("realtime 探针与 app / selftest 是互斥的运行模式");

/// 节拍间隔样本数（200 拍 ≈ 0.2 s）。
const N_TICK: usize = 200;
/// IPC 唤醒延迟样本数。
const N_IPC: usize = 200;
/// 同优先级让出往返样本数。
const N_YIELD: usize = 200;
/// 漂移测量次数（每次 1000 tick）。
const N_DRIFT: usize = 3;

const PRIO_ORCH: u8 = 10;
/// IPC 接收者：比编排任务更高，`try_send` 唤醒它后立即抢占。
const PRIO_WAITER: u8 = 12;
/// 让出伙伴：与编排任务同优先级，靠时间片/`task_yield` 轮转。
const PRIO_PONG: u8 = 10;

static IPC_Q: Queue<1, 1> = Queue::new();
/// 发送者取时间戳后写入；接收者被唤醒后读出并算差值。
static SEND_CYC: AtomicU32 = AtomicU32::new(0);
/// 接收者算出的"发送 → 接收者恢复执行"周期数。
static LAST_WAKE: AtomicU32 = AtomicU32::new(0);

static PONG_GO: Semaphore = Semaphore::new(0);
static PONG_STOP: AtomicBool = AtomicBool::new(false);

/// 一组样本的 min/avg/max 统计（流式，不占数组）。
struct Stats {
    n: u32,
    min: u32,
    max: u32,
    sum: u64,
}

impl Stats {
    const fn new() -> Self {
        Stats {
            n: 0,
            min: u32::MAX,
            max: 0,
            sum: 0,
        }
    }

    fn add(&mut self, v: u32) {
        if v < self.min {
            self.min = v;
        }
        if v > self.max {
            self.max = v;
        }
        self.sum += v as u64;
        self.n += 1;
    }

    fn avg(&self) -> u32 {
        if self.n == 0 {
            0
        } else {
            (self.sum / self.n as u64) as u32
        }
    }

    /// 最大 - 最小（抖动/离散范围）。
    fn spread(&self) -> u32 {
        self.max.saturating_sub(self.min)
    }
}

#[inline]
fn cyc() -> u32 {
    platform::cycles().unwrap_or(0)
}

/// 周期数 → 纳秒（按平台声明的核心时钟）。
fn ns(cycles: u32) -> u64 {
    let hz = platform::core_clock_hz().max(1) as u64;
    cycles as u64 * 1_000_000_000u64 / hz
}

/// 打印一行统计：`[RT] name n= min= avg= max= spread=`（周期 + 纳秒两套单位）。
fn report(name: &str, s: &Stats) {
    crate::kprintln!(
        "[RT] {} n={} min={}cy({}ns) avg={}cy({}ns) max={}cy({}ns) spread={}cy({}ns)",
        name,
        s.n,
        s.min,
        ns(s.min),
        s.avg(),
        ns(s.avg()),
        s.max,
        ns(s.max),
        s.spread(),
        ns(s.spread()),
    );
}

// ---------------------------------------------------------------------------
// 辅助任务
// ---------------------------------------------------------------------------

/// 阻塞接收者（高优先级）：被发送者唤醒后立刻打时间戳，再回去阻塞。
extern "C" fn ipc_waiter(_param: *mut u8) -> ! {
    let mut msg = [0u32; 1];
    loop {
        if IPC_Q.receive(&mut msg, Timeout::Forever).is_ok() {
            let woken = cyc();
            let sent = SEND_CYC.load(Ordering::Acquire);
            LAST_WAKE.store(woken.wrapping_sub(sent), Ordering::Release);
            // 回到 receive 阻塞：发送者随即恢复执行并读取 LAST_WAKE。
        }
    }
}

/// 同优先级轮转伙伴：收到 GO 后不停 `task_yield()`，直到 STOP 置位再回去等 GO。
extern "C" fn pong(_param: *mut u8) -> ! {
    loop {
        let _ = PONG_GO.take(Timeout::Forever);
        while !PONG_STOP.load(Ordering::Relaxed) {
            task_yield();
        }
    }
}

// ---------------------------------------------------------------------------
// 编排任务：顺序执行四项测量并打印结果
// ---------------------------------------------------------------------------

extern "C" fn orch(_param: *mut u8) -> ! {
    crate::kprintln!("[RT] 实时性实测探针开始：{} | 核心时钟 {} Hz | 节拍 {} Hz", platform::ARCH_DESCRIPTION, platform::core_clock_hz(), tick_hz());
    // 预热：丢掉前几拍，让调度器/缓存/首次唤醒的瞬态不影响统计。
    for _ in 0..8 {
        delay_ticks(1);
    }

    // ---- 1) 节拍间隔（唤醒到唤醒）----
    let mut tick = Stats::new();
    for _ in 0..N_TICK {
        let c0 = cyc();
        delay_ticks(1);
        let c1 = cyc();
        tick.add(c1.wrapping_sub(c0));
    }
    report("tick_interval", &tick);
    let nominal = platform::core_clock_hz() / tick_hz().max(1);
    crate::kprintln!(
        "[RT] tick_interval 标称每拍 {} 周期（{} ns），实测平均偏差 {} 周期",
        nominal,
        ns(nominal),
        tick.avg() as i64 - nominal as i64
    );

    // ---- 2) 节拍漂移（周期数 vs 节拍数）----
    for _ in 0..N_DRIFT {
        // 先睡 1 拍对齐到节拍边界之后，避免把"打印耗时所在的拍内相位"算进偏差。
        delay_ticks(1);
        let t0 = ticks();
        let c0 = cyc();
        delay_ms(1000);
        let t1 = ticks();
        let c1 = cyc();
        let dt = t1.wrapping_sub(t0);
        let dc = c1.wrapping_sub(c0);
        let expected = (dt as u64) * (nominal as u64);
        let ppm = if expected == 0 {
            0i64
        } else {
            ((dc as i64 - expected as i64) * 1_000_000i64) / expected as i64
        };
        crate::kprintln!(
            "[RT] drift dt={}tick dc={}cy 期望={}cy 偏差={}ppm 实测节拍周期={}ns(标称{}ns)",
            dt,
            dc,
            expected,
            ppm,
            ns(dc / dt.max(1)),
            ns(nominal)
        );
    }

    // ---- 3) IPC 唤醒 + 抢占延迟 ----
    for _ in 0..4 {
        let _ = IPC_Q.try_send(&[0]); // 预热
    }
    let mut wake = Stats::new();
    for _ in 0..N_IPC {
        let c0 = cyc();
        SEND_CYC.store(c0, Ordering::Release);
        let _ = IPC_Q.try_send(&[1]);
        // 接收者优先级更高：try_send 返回前它已被唤醒、打时间戳并重新阻塞。
        wake.add(LAST_WAKE.load(Ordering::Acquire));
    }
    report("ipc_wake", &wake);

    // ---- 4) 同优先级 task_yield 往返（= 两次上下文切换）----
    PONG_STOP.store(false, Ordering::Relaxed);
    let _ = PONG_GO.give();
    task_yield(); // 让 pong 进入 yield 循环
    for _ in 0..4 {
        task_yield(); // 预热往返
    }
    let mut rt = Stats::new();
    for _ in 0..N_YIELD {
        let c0 = cyc();
        task_yield();
        let c1 = cyc();
        rt.add(c1.wrapping_sub(c0));
    }
    PONG_STOP.store(true, Ordering::Relaxed);
    task_yield(); // 让 pong 看到 STOP 并重新阻塞
    report("yield_round_trip", &rt);
    crate::kprintln!(
        "[RT] yield 单次切换估计（往返/2） avg={}cy({}ns) max={}cy({}ns)",
        rt.avg() / 2,
        ns(rt.avg() / 2),
        rt.max / 2,
        ns(rt.max / 2)
    );

    crate::kprintln!("[RT] 实时性实测探针结束（硬件没有退出码：日志到此为止，固件停机）");
    crate::console::exit(0)
}

/// 探针入口：创建辅助任务与编排任务，然后启动调度器。
pub fn start() -> ! {
    if platform::cycles().is_none() {
        crate::kprintln!("[RT] 本平台没有 CPU 周期计数器（QEMU 无 DWT CYCCNT），无法测量——不伪造结果");
        crate::console::exit(0)
    }
    let ok_waiter = task_create(ipc_waiter, "rt_ipc_waiter", 512, core::ptr::null_mut(), PRIO_WAITER);
    let ok_pong = task_create(pong, "rt_pong", 512, core::ptr::null_mut(), PRIO_PONG);
    let ok_orch = task_create(orch, "rt_orch", 1024, core::ptr::null_mut(), PRIO_ORCH);
    if !(ok_waiter && ok_pong && ok_orch) {
        crate::kprintln!("[RT] !! 任务创建失败");
        crate::console::exit(2)
    }
    start_scheduler()
}
