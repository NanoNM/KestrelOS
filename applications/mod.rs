//! # Applications（`applications/`）—— 应用入口与官方示例
//!
//! 架构重构 M1 起，应用代码从 `user/` 迁到这里（原 `user/my_led.rs` → `applications/examples/my_led.rs`）。
//! 写应用时**只改这个目录**（或按 `docs/architecture/application-development.md` 将来独立成 crate）：
//!
//! - [`main()`]（本文件末尾）：接收 Runtime 准备好的**唯一**板级资源 `Board`，`board.split()` 拆成
//!   move-only 资源并交给示例应用分配，然后创建任务并 `start_scheduler()`；对应 FreeRTOS 的
//!   `main()` + `vTaskStartScheduler()`；
//! - `examples/my_led.rs`：默认示例（LED1/LED2 闪烁 + 按键切换），**引脚从 Board 拆分得到**，
//!   每个任务只拿到自己那一个设备句柄（经 [`DeviceSlot`] 一次性交接）；不再自行获取 Board；
//! - `examples/example.rs`：队列生产者/消费者/心跳示例（默认未挂载，按需 `mod` 引入）。
//! - `examples/baro_logger.rs`（**仅 F405 板**，M3-4-D）：DPS310 气压计周期采样示例——从 Board 的
//!   器件表取地址、消费 I2C1 资源、`SharedI2c` + `SharedSlot` 建共享总线、显式 `init()`、周期
//!   `sample()` 并处理错误；`./scripts/hw.sh --chip f405 --app` 的 RTT 日志就是它的输出。
//!
//! 编译/运行：`./run.sh --app`（QEMU ARM，mock board）、`./run.sh --arch riscv --app`（QEMU RISC-V，
//! mock board）、`./scripts/hw.sh --chip f405 --app`（F405 实机，`boards/kestrel_f405`）。
//!
//! 注意：本目录与 `boards/`、`drivers/` 一样是 `kestrel` 库的一部分（由 `src/lib.rs` 的
//! `#[path = "../applications/mod.rs"]` 挂入，仅在 `app` feature 打开时编译），所以用 `crate::...`
//! 引用内核/HAL/Board API；目前仍不是独立 crate（见 `docs/architecture/application-development.md`）。

#[path = "examples/my_led.rs"]
mod my_led;
#[cfg(feature = "board-kestrel-f405")]
#[path = "examples/baro_logger.rs"]
mod baro_logger;
// #[path = "examples/example.rs"]
// mod example;

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU8, Ordering};

use crate::board::Board;
use crate::tasks::*;

// ---------------------------------------------------------------------------
// DeviceSlot<T>：应用层的一次性设备句柄交接槽（M1.2）
// ---------------------------------------------------------------------------

const SLOT_EMPTY: u8 = 0;
const SLOT_WRITING: u8 = 1;
const SLOT_FILLED: u8 = 2;
const SLOT_TAKEN: u8 = 3;
const SLOT_LEASED: u8 = 4;

/// 一个静态的**一次性设备句柄交接槽**：`Application` 把某个任务所需的唯一句柄 `put` 进来，该任务在
/// 入口处 `take` 一次，把句柄 move 到自己的栈上独占使用。
///
/// # 为什么不是"全局共享硬件资源"
///
/// - 一个槽只存**一个**句柄；没有 `&T` 共享访问接口（`lease` 仅供需要 `'static` 共享引用的总线
///   对象使用，进入 `LEASED` 后 `take` 永久失败）；
/// - `put`/`take` 各只成功一次（`AtomicU8` 状态机），任务拿到的句柄按值 move 走；
/// - 应用不声明 `static BOARD`/`static ALL_RESOURCES` 之类的聚合全局；槽是模块私有 `static`，
///   只被 `put` 方（`start()`）与其对应的那个任务入口引用。
///
/// # 边界
///
/// - `T` 必须是该任务专用的设备句柄类型（由应用代码写死，不经 `*mut u8` 类型擦除传递，因此没有
///   "类型不匹配"的 UB 入口）；任务入口忽略 `task_create` 的 `param`。
/// - 句柄一旦 `take` 到任务栈上，任务被 `task_terminate` 终止时栈上值不会 `Drop`（无 unwind）：
///   占用（引脚/外设/DMA/IRQ）直到复位才释放 —— 任务不得在持有设备句柄时自行终止；应用应在
///   设计上让持有设备句柄的任务常驻。
/// - 单核假设：状态机用 `AtomicU8` 即可（SMP 需跨核内存序约定，M1.2 不实现）。
pub struct DeviceSlot<T> {
    inner: UnsafeCell<Option<T>>,
    state: AtomicU8,
}

// SAFETY: `inner` 只在状态机允许的唯一一个窗口中访问：
// - `put`：`EMPTY -> WRITING` 的胜出者独占写入，写完后 `Release` 发布 `FILLED`；
// - `take`：`FILLED -> TAKEN` 的胜出者独占移出（`Acquire` 读取到写入的值）；
// - `lease`：`FILLED -> LEASED` 的胜出者发布共享引用，此后 `take`/`put` 永远失败。
// 三个转移互斥，因此同一时刻至多一个访问者拥有 `&mut`/所有权。
unsafe impl<T> Sync for DeviceSlot<T> {}

impl<T> DeviceSlot<T> {
    /// 新建空槽（`const`，用于模块私有 `static`）。
    pub const fn new() -> Self {
        Self {
            inner: UnsafeCell::new(None),
            state: AtomicU8::new(SLOT_EMPTY),
        }
    }
    /// 放入句柄：只能成功一次；返回 `true` 表示已交接。
    pub fn put(&'static self, value: T) -> bool {
        if self
            .state
            .compare_exchange(
                SLOT_EMPTY,
                SLOT_WRITING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return false;
        }
        // SAFETY: 状态机保证只有本次 put 在 WRITING 窗口内写入，且此后才发布 FILLED。
        unsafe {
            *self.inner.get() = Some(value);
        }
        self.state.store(SLOT_FILLED, Ordering::Release);
        true
    }
    /// 取出句柄（仅一次）：成功返回 `Some(T)` 并把所有权交给调用任务；第二次及以后返回 `None`。
    pub fn take(&'static self) -> Option<T> {
        if self
            .state
            .compare_exchange(SLOT_FILLED, SLOT_TAKEN, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return None;
        }
        // SAFETY: 状态机保证只有本次 take 能移出；写入方已 Release 发布 FILLED。
        unsafe { (*self.inner.get()).take() }
    }
    /// 借用为 `'static` 共享引用（用于需要 `'static` 存放的共享总线对象，如 `SharedSpiBus`）。
    /// 进入 `LEASED` 后 `take`/`put` 永久失败；只能成功一次。
    pub fn lease(&'static self) -> Option<&'static T> {
        if self
            .state
            .compare_exchange(
                SLOT_FILLED,
                SLOT_LEASED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return None;
        }
        // SAFETY: 状态机保证对象不会被移出或覆盖；共享引用只读。
        unsafe { (*self.inner.get()).as_ref() }
    }
    /// 槽是否已放入句柄（诊断/自测用）。
    pub fn is_filled(&self) -> bool {
        self.state.load(Ordering::Acquire) == SLOT_FILLED
    }
}

// `app` 与 `selftest` 是互斥的运行模式（同一固件只能选一个）。
#[cfg(feature = "selftest")]
compile_error!("app 与 selftest 是互斥的运行模式（同一固件只能选一个）");

/// 应用入口（对应 FreeRTOS 的 `main()` + `vTaskStartScheduler()`）。
///
/// `board` 由 [`crate::runtime::boot`] 在平台初始化之后提供（板级资源描述；初始化顺序见
/// `docs/architecture/application-development.md`：内核/运行时静态 → Platform 芯片初始化 →
/// Board 资源 → Driver/设备初始化（在各任务内）→ Application）。
pub fn main(board: Board) -> ! {
    crate::kprintln!("================================================");
    crate::kprintln!("Kestrel 应用固件（FreeRTOS 风格 task_create API）");
    crate::kprintln!("应用目录：applications/   板级：{}", board.name());
    crate::kprintln!("================================================");

    // Runtime 注入的唯一 Board：Application 负责拆分并分配设备资源（M1.2）。
    //
    // M3-4-D：先读 Board 的**器件连接事实**表（只读、'static），再消费 Board 资源。
    // 表里 `driver == "dps310"` 的条目给出 7 位地址（0x76）；没有任何条目就跳过气压计任务。
    #[cfg(feature = "board-kestrel-f405")]
    let baro_addr: Option<u8> = {
        let mut found = None;
        for spec in board.devices() {
            if spec.driver == "dps310" {
                if let crate::board::DeviceLink::I2c { addr7, .. } = spec.link {
                    found = Some(addr7);
                    break;
                }
            }
        }
        found
    };

    let resources = board.split();
    #[cfg(feature = "board-kestrel-f405")]
    let crate::board::BoardResources {
        led1,
        led2,
        button,
        i2c1,
        ..
    } = resources;
    #[cfg(not(feature = "board-kestrel-f405"))]
    let crate::board::BoardResources {
        led1, led2, button, ..
    } = resources;

    let ok = my_led::start(led1, led2, button);

    if !ok {
        crate::kprintln!("!! 任务创建失败（栈池耗尽或参数非法）");
        crate::console::halt()
    }
    // M3-4-D：F405 板上再起一个气压计任务（I2C1 资源 + Board 器件表里的地址）。
    #[cfg(feature = "board-kestrel-f405")]
    match baro_addr {
        Some(addr7) => {
            if !baro_logger::start(i2c1, addr7) {
                crate::kprintln!("!! 气压计任务创建失败");
                crate::console::halt()
            }
        }
        None => crate::kprintln!("[app] Board 器件表里没有 dps310 条目，跳过气压计任务"),
    }
    start_scheduler()
}
