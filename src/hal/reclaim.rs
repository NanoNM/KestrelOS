//! M2-09：**任务终止时的资源回收登记**（HAL 层）。
//!
//! # 为什么需要
//!
//! M1.2 的句柄（`GpioOutput`/`Spi`/`Serial`/…）把占用放在句柄自身：任务被
//! `tasks::task_terminate`/`task_delete_self` 终止时内核不会运行任务栈上句柄的 `Drop`，
//! 占用（引脚/外设实例/DMA stream/IRQ 线）会泄漏到复位。本模块给每个经 HAL 适配器构造的
//! 句柄登记一条固定槽位的"回收记录"（所有者任务下标 + 资源键 + 释放函数）；内核在任务
//! 退役后调用 [`crate::kernel::port::task_exit`] 钩子（本模块 [`install`] 安装），钩子按
//! 所有者扫描并调用释放函数：**deinit 硬件 + 清占用位**。`Drop` 与 [`Tracked::disarm`]
//! 负责在正常路径注销记录。
//!
//! # 安全不变量（为什么没有悬垂引用）
//!
//! - 记录里**只保存整数键与函数指针**，绝不保存指向任务栈上句柄的引用；释放函数按
//!   （键 → 资源）重建操作（[`crate::hal::stm32f4`] 中的 `release_*`），因此即使句柄所在
//!   栈已失效、栈内容被复用，回收也只访问全局占用登记表与外设寄存器。
//! - 槽位分配/释放/改主在 `kernel::port::critical` 临界区内完成（单核；原子字段只为满足
//!   `Sync`）；释放函数在临界区外调用（有界寄存器写 + 原子清位，不加锁）。
//! - 所有者 = **任务槽位下标 + 记录代号（generation）**。回收在 `sched::terminate`/
//!   `exit_current` 的同一临界区内、任务退役之后、槽位可能被 `task_create` 复用之**前**同步
//!   完成（中断屏蔽，不可能被抢占），因此按下标扫描不会命中新任务。每条记录另有单调递增的
//!   代号：即使槽位被复用且新记录恰好用了相同的资源键，旧句柄残留的 `Drop`/`disarm` 也会
//!   因代号不匹配而不动新记录。
//! - **所有权不隐式转移**：记录归"创建该句柄的任务"。在调度器启动前（bootstrap/`application::main`）
//!   创建的句柄不受跟踪（`register` 返回 `None`），因此 `baro_logger` 这类经 `DeviceSlot` 交给
//!   任务、但由 bootstrap 创建的句柄**不**会被某个任务的退出误回收；把句柄交给别的任务后
//!   原创建者退出时会被回收——规则：句柄只由使用它的任务创建，或由永不退出的 bootstrap
//!   持有/创建。经静态槽/共享对象长期共享的句柄必须 `disarm`（见下）。
//! - `disarm`：句柄被放入共享对象（`SharedSpiBus::new`/`SharedI2c::new` 经
//!   [`TrackedResource`] 自动撤销）后不再归单个任务独有，避免某一任务退出时把其它任务仍在用
//!   的总线 deinit 掉。因此共享总线/共享 I2C 的底层句柄不会被任务退出回收（如实标注）。
//! - 语义边界：这是"**尽力归还登记**"——把独占句柄的占用位清掉并 deinit 它自己的外设；
//!   不保证共享对象、被移交给其它任务的句柄、或进行到一半的 DMA/总线事务的一致性。
//! - 表容量 [`MAX_TRACKED`]（32）用尽、调度器启动前、ISR 中：`register` 返回 `None`，句柄
//!   仍可用但不受回收保护（[`tracked_count`] 可诊断；文档如实写明）。
//! - 内核对任务持有的 `BusLock`（内核 Mutex）另由既有 `release_mutexes_owned_by` 移交；
//!   共享总线事务进行到一半时任务被终止的中间状态**不保证**（CS 可能保持有效）——规则：
//!   持有共享总线事务的任务不得被终止。

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use crate::kernel::port;
use crate::kernel::sched;

/// 可同时登记的资源句柄数量上限。
pub const MAX_TRACKED: usize = 32;

/// 释放函数：参数是登记时的资源键（编码见各句柄的 `release_*`）。
pub type Releaser = fn(u32);

/// 空槽位所有者标记。
const EMPTY: u32 = u32::MAX;

struct Slot {
    owner: AtomicU32,
    /// 记录代号：每次填充递增；防止槽位复用后旧句柄的 `Drop` 清掉新记录。
    generation: AtomicU32,
    key: AtomicU32,
    release: AtomicUsize,
}

impl Slot {
    const fn new() -> Self {
        Self {
            owner: AtomicU32::new(EMPTY),
            generation: AtomicU32::new(0),
            key: AtomicU32::new(0),
            release: AtomicUsize::new(0),
        }
    }
}

static SLOTS: [Slot; MAX_TRACKED] = [const { Slot::new() }; MAX_TRACKED];
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// 一个已登记的回收记录（`!Copy`/`!Clone`）。句柄持有它；`Drop` 注销记录。
#[derive(Debug)]
pub struct Tracked {
    slot: u8,
    key: u32,
    generation: u32,
}

impl Tracked {
    /// 为当前任务登记一条回收记录（`key` + `release`）。
    ///
    /// 仅当**调度器已启动**且不在 ISR 中、并且有空槽位时成功；否则返回 `None`
    /// （句柄不受回收保护——调用方照常继续）。
    pub fn register(key: u32, release: Releaser) -> Option<Tracked> {
        if !sched::is_started() || port::in_isr() {
            return None;
        }
        let owner = sched::current_index() as u32;
        port::critical(|| {
            for (i, slot) in SLOTS.iter().enumerate() {
                if slot.owner.load(Ordering::Relaxed) == EMPTY {
                    let generation = slot.generation.load(Ordering::Relaxed).wrapping_add(1);
                    slot.generation.store(generation, Ordering::Relaxed);
                    slot.key.store(key, Ordering::Relaxed);
                    slot.release.store(release as usize, Ordering::Relaxed);
                    slot.owner.store(owner, Ordering::Release);
                    return Some(Tracked {
                        slot: i as u8,
                        key,
                        generation,
                    });
                }
            }
            None
        })
    }

    /// 当前所有者（任务槽位下标）；已注销/未登记 → `None`。
    pub fn owner(&self) -> Option<usize> {
        let slot = &SLOTS[self.slot as usize];
        let o = slot.owner.load(Ordering::Acquire);
        if o == EMPTY
            || slot.key.load(Ordering::Relaxed) != self.key
            || slot.generation.load(Ordering::Relaxed) != self.generation
        {
            None
        } else {
            Some(o as usize)
        }
    }

    /// 撤销记录：此后句柄不再受任务终止回收保护（`Drop` 仍会调用它）。幂等。
    pub fn disarm(&self) {
        port::critical(|| {
            let slot = &SLOTS[self.slot as usize];
            if slot.owner.load(Ordering::Acquire) != EMPTY
                && slot.key.load(Ordering::Relaxed) == self.key
                && slot.generation.load(Ordering::Relaxed) == self.generation
            {
                slot.owner.store(EMPTY, Ordering::Release);
                slot.release.store(0, Ordering::Relaxed);
            }
        });
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.disarm();
    }
}

/// 持有回收 token 的句柄；`SharedSpiBus::new`/`SharedI2c::new` 用它在对象变为共享时撤销跟踪。
pub trait TrackedResource {
    /// 本句柄的回收记录（`None` = 未登记/已撤销/不支持跟踪）。
    fn token(&self) -> Option<&Tracked>;
}

/// 任务 `owner` 退役后的回收：逐个摘出属于它的记录并调用释放函数。
///
/// 不变量：每轮在临界区内只摘一个槽位并置空，再在临界区外调用释放函数；释放函数幂等，
/// 重复记录不会造成双重释放（每槽只被摘一次）。
pub fn sweep(owner: usize) {
    let owner = owner as u32;
    for _ in 0..MAX_TRACKED {
        let next = port::critical(|| {
            for slot in SLOTS.iter() {
                if slot.owner.load(Ordering::Acquire) == owner {
                    let key = slot.key.load(Ordering::Relaxed);
                    let release = slot.release.load(Ordering::Relaxed);
                    slot.owner.store(EMPTY, Ordering::Release);
                    slot.release.store(0, Ordering::Relaxed);
                    return Some((key, release));
                }
            }
            None
        });
        let Some((key, release)) = next else { break };
        if release != 0 {
            // SAFETY: 非零值只可能来自 `Tracked::register` 存入的 `Releaser`（fn(u64)）。
            let f: Releaser = unsafe { core::mem::transmute::<usize, Releaser>(release) };
            f(key);
        }
    }
}

/// 内核任务退出钩子（由 [`install`] 安装）。
fn on_task_exit(index: usize) {
    sweep(index);
}

/// 安装内核任务退出钩子（幂等）。由 `runtime::boot()` 在 HAL 打开时调用。
pub fn install() -> bool {
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return false;
    }
    port::install_task_exit(on_task_exit);
    true
}

/// 当前有效的回收记录数（诊断/自测断言用）。
pub fn tracked_count() -> usize {
    port::critical(|| {
        SLOTS
            .iter()
            .filter(|s| s.owner.load(Ordering::Acquire) != EMPTY)
            .count()
    })
}

/// 某任务名下当前登记的记录数（诊断）。
pub fn tracked_for(owner: usize) -> usize {
    let owner = owner as u32;
    port::critical(|| {
        SLOTS
            .iter()
            .filter(|s| s.owner.load(Ordering::Acquire) == owner)
            .count()
    })
}
