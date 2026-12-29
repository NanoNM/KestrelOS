//! M1-4：关键任务心跳 / 超时监控 + 看门狗喂狗门控。
//!
//! # 为什么需要它（任务书 §M1-4 原话）
//!
//! 「**看门狗不能只靠空闲任务喂狗，必须验证关键任务健康**」。只由空闲任务喂狗时，
//! 一个关键任务卡死/死锁、但空闲任务照常运行 → 看门狗永远不响，系统带着一个停摆的
//! 关键任务继续跑（这是飞控最不能接受的状态）。
//!
//! 本模块把「谁算健康」变成可检查的契约：
//!
//! 1. 关键任务在各自周期里调用 [`beat`]（打一次心跳）；
//! 2. 看门狗喂狗路径**只能**在 [`should_feed`] 返回 `true` 时调喂狗（由板级/应用层
//!    的监控任务执行，见 `docs/architecture/flight-readiness-m1-fault.md`）；
//! 3. `should_feed` 要求：**所有已登记的关键任务**都在各自 `timeout_us` 内打过心跳，
//!    否则返回 `false`（喂狗被拒 → IWDG 在超时窗口后硬件复位）。
//!
//! 与「空闲任务喂狗」的差别是可验证的：[`all_registered`] 列出被监控的任务，
//! [`stale_mask`] 指出哪个超时了。
//!
//! # 设计约束
//!
//! - 静态内存：固定 [`MAX_MONITORS`]（= 8）个槽位，无堆分配；`const fn new()` 可静态放置。
//! - 无锁、常数时间：`beat` 只是两次原子写（`fetch_add` + `store`），可在任务/低优先级
//!   路径调用；监控端（`should_feed`）只在喂狗周期里做 O(槽位数) 读。
//! - 时间源：`kernel::hires::micros()`（无周期计数器平台退化为 tick 换算，仍然单调）。
//! - **心跳必须在任务自己的代码里打**：ISR 里打心跳等于没监控（中断活着不代表任务活着）。
//!   本模块不阻止在 ISR 调用 `beat`，但文档明确要求不要这么做。

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::kernel::hires;

/// 最多监控多少个关键任务。
pub const MAX_MONITORS: usize = 8;

/// 一个监控槽位（静态数组元素，无堆分配）。
struct Slot {
    used: AtomicBool,
    /// 任务名指针（`&'static str` 的地址；诊断用）。
    name_ptr: AtomicU32,
    /// 允许的最大心跳间隔（微秒）。
    timeout_us: AtomicU32,
    /// 上一次心跳的时刻（`micros()` 的低 32 位；u32 微秒 71 分钟回绕，用 `wrapping_sub` 比较）。
    last_beat_us: AtomicU32,
    /// 心跳次数（诊断：确认任务真的在跑，而不是只打过一次就停）。
    beats: AtomicU32,
}

impl Slot {
    const fn new() -> Self {
        Self {
            used: AtomicBool::new(false),
            name_ptr: AtomicU32::new(0),
            timeout_us: AtomicU32::new(0),
            last_beat_us: AtomicU32::new(0),
            beats: AtomicU32::new(0),
        }
    }
}

/// 关键任务健康监控器（全局一个实例 [`MONITOR`]）。
pub struct HealthMonitor {
    slots: [Slot; MAX_MONITORS],
    /// 因健康检查不通过而被拒绝的喂狗次数（诊断）。
    refused_feeds: AtomicU32,
    /// 被接受（真正应该喂狗）的次数。
    accepted_feeds: AtomicU32,
}

impl HealthMonitor {
    /// 常量构造。
    pub const fn new() -> Self {
        Self {
            slots: [Slot::new(), Slot::new(), Slot::new(), Slot::new(), Slot::new(), Slot::new(), Slot::new(), Slot::new()],
            refused_feeds: AtomicU32::new(0),
            accepted_feeds: AtomicU32::new(0),
        }
    }

    /// 登记一个关键任务：`name` 是任务名（诊断用），`timeout_us` 是允许的最大心跳间隔。
    ///
    /// 返回槽位号（`Some(slot)`）或槽位耗尽（`None`）。槽位不会自动回收（任务与看门狗
    /// 都是静态的长期对象）。
    pub fn register(&self, name: &'static str, timeout_us: u32) -> Option<u8> {
        if timeout_us == 0 {
            return None;
        }
        for (i, s) in self.slots.iter().enumerate() {
            if !s.used.load(Ordering::Acquire) {
                s.name_ptr.store(name.as_ptr() as usize as u32, Ordering::Relaxed);
                s.timeout_us.store(timeout_us, Ordering::Relaxed);
                s.last_beat_us.store(hires::micros() as u32, Ordering::Relaxed);
                s.beats.store(0, Ordering::Relaxed);
                s.used.store(true, Ordering::Release);
                return Some(i as u8);
            }
        }
        None
    }

    /// 某关键任务打一次心跳（在任务自己的代码里调用；**不要**在 ISR 里代替任务打）。
    pub fn beat(&self, slot: u8) {
        if let Some(s) = self.slots.get(slot as usize)
            && s.used.load(Ordering::Relaxed)
        {
            s.last_beat_us.store(hires::micros() as u32, Ordering::Relaxed);
            s.beats.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 某槽位最近一次心跳到现在经过的微秒数（未登记返回 `None`）。
    pub fn age_us(&self, slot: u8) -> Option<u32> {
        let s = self.slots.get(slot as usize)?;
        if !s.used.load(Ordering::Relaxed) {
            return None;
        }
        Some(hires::micros().wrapping_sub(s.last_beat_us.load(Ordering::Relaxed) as u64) as u32)
    }

    /// 某槽位的心跳次数。
    pub fn beats(&self, slot: u8) -> u32 {
        self.slots
            .get(slot as usize)
            .map(|s| s.beats.load(Ordering::Relaxed))
            .unwrap_or(0)
    }

    /// 超时掩码：置位的位 = 该槽位的关键任务已超时（`age > timeout`）。
    pub fn stale_mask(&self) -> u32 {
        let now = hires::micros() as u32;
        let mut mask = 0u32;
        for (i, s) in self.slots.iter().enumerate() {
            if s.used.load(Ordering::Relaxed) {
                let age = now.wrapping_sub(s.last_beat_us.load(Ordering::Relaxed));
                if age > s.timeout_us.load(Ordering::Relaxed) {
                    mask |= 1 << i;
                }
            }
        }
        mask
    }

    /// 已登记的关键任务数。
    pub fn registered(&self) -> u32 {
        self.slots.iter().filter(|s| s.used.load(Ordering::Relaxed)).count() as u32
    }

    /// **看门狗喂狗门控**：只有所有已登记的关键任务都在各自超时内打过心跳，
    /// 才返回 `true`（调用方这时才可以喂狗）。
    ///
    /// 同时累加内部计数（`accepted_feeds` / `refused_feeds`），便于诊断
    /// 「喂狗被拒了几次」。
    ///
    /// 没有任何登记时返回 `true`（= 未启用健康监控；上层应保证配了监控才用这个门控）。
    pub fn should_feed(&self) -> bool {
        let ok = self.stale_mask() == 0;
        if ok {
            self.accepted_feeds.fetch_add(1, Ordering::Relaxed);
        } else {
            self.refused_feeds.fetch_add(1, Ordering::Relaxed);
        }
        ok
    }

    /// 被放行 / 被拒绝的喂狗次数（`(accepted, refused)`）。
    pub fn feed_counts(&self) -> (u32, u32) {
        (
            self.accepted_feeds.load(Ordering::Relaxed),
            self.refused_feeds.load(Ordering::Relaxed),
        )
    }

    /// 复位所有槽位（自测用；产品路径不调用）。
    pub fn reset(&self) {
        for s in self.slots.iter() {
            s.used.store(false, Ordering::Release);
            s.beats.store(0, Ordering::Relaxed);
            s.last_beat_us.store(0, Ordering::Relaxed);
        }
        self.refused_feeds.store(0, Ordering::Relaxed);
        self.accepted_feeds.store(0, Ordering::Relaxed);
    }
}

/// 全局关键任务健康监控器。
pub static MONITOR: HealthMonitor = HealthMonitor::new();

/// 便捷：登记（见 [`HealthMonitor::register`]）。
pub fn register(name: &'static str, timeout_us: u32) -> Option<u8> {
    MONITOR.register(name, timeout_us)
}

/// 便捷：打心跳。
pub fn beat(slot: u8) {
    MONITOR.beat(slot)
}

/// 便捷：看门狗喂狗门控（见 [`HealthMonitor::should_feed`]）。
pub fn should_feed() -> bool {
    MONITOR.should_feed()
}
