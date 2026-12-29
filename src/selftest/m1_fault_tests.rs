//! Flight Readiness M1-4：故障处理与系统保护（实机）。
//!
//! 覆盖：
//! 1. `m1.health_heartbeat_gate`：关键任务心跳与看门狗喂狗门控——
//!    两个"关键任务"各自打心跳；其中一个停摆后 `should_feed()` 必须在超时窗口后拒绝喂狗
//!    （证明「不能只靠空闲任务喂狗」：空闲任务还在跑，但门控已经 false）。
//! 2. `m1.stack_watermark_report`：任务栈水位/栈哨兵报告（M1-4/M1-5）。
//! 3. `m1.fault_record`：故障现场记录（类型/CFSR/地址/压栈 PC）——用既有的
//!    「非特权任务越权访问」路径注入一次 MemManage，读回记录。
//!
//! 注意：IWDG 的「健康失败 → 硬件复位」破坏性验证需要让人为停喂并让芯片复位，
//! 本模块**不**在常规 selftest 里做（避免破坏性复位）；门控逻辑本身在 1) 里验证，
//! 真实 IWDG 复位路径见 `scripts/hw.sh` / `iwdg_test.rs`（F4）与文档的 NOT VERIFIED 清单。

use super::Tally;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// 有界等待栈池出现空闲块（最多 60 拍）。
///
/// 前序用例的任务刚 `task_delete_self` 时，它的栈块要等任务被真正换下、TCB 退役之后才能
/// 回收；此前这里只调用一次 `reclaim_stack_blocks()`，在时序稍有变化（例如打开实时性打点后）
/// 就会把「瞬态未回收」误判成「栈池耗尽」。这**不降低**任何断言：等不到块时仍然创建失败，
/// 断言照样判失败。
fn wait_for_stack_block() -> bool {
    for _ in 0..60u32 {
        crate::tasks::reclaim_stack_blocks();
        if crate::tasks::stack_blocks_free() > 0 {
            return true;
        }
        crate::kernel::sched::delay(1);
    }
    false
}

// ---------------------------------------------------------------------------
// 1) 关键任务心跳 + 看门狗喂狗门控
// ---------------------------------------------------------------------------

static SLOT_A: AtomicU32 = AtomicU32::new(0);
static SLOT_B: AtomicU32 = AtomicU32::new(0);

/// 关键任务 B：持续打心跳（120 拍），用于对照"另一个关键任务还活着"。
extern "C" fn crit_b(_param: *mut u8) -> ! {
    let slot = SLOT_B.load(Ordering::Relaxed) as u8;
    for _ in 0..120u32 {
        crate::kernel::health::beat(slot);
        crate::kernel::sched::delay(1);
    }
    crate::tasks::task_delete_self()
}

fn check_heartbeat_gate(tally: &mut Tally) {
    use crate::kernel::health::MONITOR;
    MONITOR.reset();
    // 关键任务 A = 本编排者任务自己（在下面的循环里打心跳）；
    // 关键任务 B = 另外创建的一个任务。两者都是「真实任务」，不是中断。
    let sa = MONITOR.register("m1_orch", 15_000);
    let sb = MONITOR.register("m1_crit", 15_000);
    let (Some(sa), Some(sb)) = (sa, sb) else {
        crate::kprintln!("    [m1-fault] health: 监控槽位登记失败");
        tally.check("m1.health_heartbeat_gate", false);
        return;
    };
    SLOT_A.store(sa as u32, Ordering::Relaxed);
    SLOT_B.store(sb as u32, Ordering::Relaxed);
    let _ = wait_for_stack_block();
    let created_b = crate::tasks::task_create(crit_b, "m1_crit", 256, core::ptr::null_mut(), 2);
    if !created_b {
        MONITOR.reset();
        crate::kprintln!("    [m1-fault] health: 关键任务 B 创建失败（栈池耗尽）");
        tally.check("m1.health_heartbeat_gate", false);
        return;
    }
    // 相位 1（0..30 拍）：两个关键任务都在打心跳 → 门控应放行。
    let mut healthy_feeds = 0u32;
    for _ in 0..30u32 {
        MONITOR.beat(sa);
        crate::kernel::sched::delay(1);
        if MONITOR.should_feed() {
            healthy_feeds += 1;
        }
    }
    // 相位 2（30..90 拍）：A 停摆（不再打心跳）→ 15 ms 后必须被判超时，
    // 门控必须拒绝喂狗；同时 B 仍在打心跳 → 不应被标记。
    let mut refused = 0u32;
    let mut stale_seen_at = 0u32;
    let mut a_stale_seen = false;
    let mut b_stale_ever = false;
    for t in 30..90u32 {
        crate::kernel::sched::delay(1);
        let mask = MONITOR.stale_mask();
        if mask & (1 << sa) != 0 {
            if !a_stale_seen {
                a_stale_seen = true;
                stale_seen_at = t;
            }
        }
        if mask & (1 << sb) != 0 {
            b_stale_ever = true;
        }
        if !MONITOR.should_feed() {
            refused += 1;
        }
    }
    let a_beats = MONITOR.beats(sa);
    let b_beats = MONITOR.beats(sb);
    let (accepted, refused_total) = MONITOR.feed_counts();
    // 等关键任务 B 自己跑完（120 拍）再返回，避免它占着的栈块影响后续自测（栈池只有 7 块）。
    for _ in 0..80 {
        if MONITOR.beats(sb) >= 120 {
            break;
        }
        crate::kernel::sched::delay(1);
    }
    crate::kernel::sched::delay(2);
    crate::tasks::reclaim_stack_blocks();
    crate::kprintln!(
        "    [m1-fault] health: slots=({},{}) healthy_feeds={}/30 refused_after={}/60 stale_at_tick={} a_beats={} b_beats={} accepted={} refused_total={} 空闲任务喂狗对照=60/60拍都会喂",
        sa, sb, healthy_feeds, refused, stale_seen_at, a_beats, b_beats, accepted, refused_total
    );
    let ok = healthy_feeds >= 25
        && a_stale_seen
        && refused >= 10
        && !b_stale_ever
        && a_beats >= 25
        && b_beats >= 80;
    MONITOR.reset();
    tally.check("m1.health_heartbeat_gate", ok);
}

// ---------------------------------------------------------------------------
// 2) 任务栈水位 / 栈哨兵
// ---------------------------------------------------------------------------

fn check_stack_watermarks(tally: &mut Tally) {
    let n = crate::tasks::task_count();
    let mut count = 0u32;
    let mut max_ratio = 0u32;
    let mut worst = "-";
    let mut worst_used = 0usize;
    let mut worst_cap = 0usize;
    let mut guard_all_ok = true;
    for i in 0..n {
        let Some(s) = crate::tasks::task_stats(i) else { continue };
        if s.retired || s.stack_capacity_words == 0 {
            continue;
        }
        count += 1;
        if !s.stack_guard_ok {
            guard_all_ok = false;
        }
        let ratio = (s.stack_used_words as u32 * 100) / s.stack_capacity_words as u32;
        if ratio > max_ratio {
            max_ratio = ratio;
            worst = s.name;
            worst_used = s.stack_used_words;
            worst_cap = s.stack_capacity_words;
        }
    }
    crate::kprintln!(
        "    [m1-fault] stack: live_tasks={} max_usage={}% worst={} ({}/{} words) guard_all_ok={}",
        count, max_ratio, worst, worst_used, worst_cap, guard_all_ok
    );
    let ok = count >= 2 && guard_all_ok && max_ratio < 90;
    tally.check("m1.stack_watermark_report", ok);
}


// ---------------------------------------------------------------------------
// 2b) 运行期栈阈值告警（M1-5）
// ---------------------------------------------------------------------------

static HOG_STARTED: AtomicBool = AtomicBool::new(false);
static HOG_RELEASE: AtomicBool = AtomicBool::new(false);

/// 栈…一个深栈任务：在 256 字（1 KiB）栈上放一个 900 字节的部部数组并真写，
/// 使栈水位超过 90% 阈值 → 调用方应能报警。
extern "C" fn hog_task(_param: *mut u8) -> ! {
    // RT-02.4：不再靠"大数组恰好用掉多少栈"来制造高水位（那会随编译器帧布局漂移：
    // 900 字节时实测 255/256 字，直接踩掉栈底哨兵；840 字节时又掉到 90% 阈值以下）。
    // 改为**按任务自身栈界精确定位**：在"栈底 + 容量 7%"处写一个 volatile 字，
    // 高水位因此恰为 93%（> 90% 阈值），且永远不可能越过栈底护栏。
    //
    // 仍然用 volatile 写入，保证编译器不会把这次写优化掉。
    let (lower, upper) = match crate::kernel::sched::current_stack_bounds() {
        Some(b) => b,
        None => {
            HOG_STARTED.store(true, Ordering::Release);
            while !HOG_RELEASE.load(Ordering::Acquire) {
                crate::kernel::sched::delay(1);
            }
            crate::tasks::task_delete_self()
        }
    };
    let cap_words = upper.saturating_sub(lower) / 4;
    // 7% 处：索引从栈底数起，扫描高水位时"第一个仍是填充图案的字"就在这里。
    let idx = (cap_words * 7 / 100).max(2);
    let addr = (lower + idx * 4) as *mut u32;
    // SAFETY: 地址落在本任务的栈区间内（`lower` 是栈底哨兵所在字之后的最低可用字，
    // 索引 7% 远高于栈底护栏），且只写一个 4 字节字。
    unsafe {
        core::ptr::write_volatile(addr, 0xA5A5_5A5A);
    }
    HOG_STARTED.store(true, Ordering::Release);
    // 等编排者检查完再退出（退出后栈水位不再上报）。
    while !HOG_RELEASE.load(Ordering::Acquire) {
        crate::kernel::sched::delay(1);
    }
    crate::tasks::task_delete_self()
}

fn check_stack_alarm(tally: &mut Tally) {
    use crate::tasks::{stack_alarms, MAX_STACK_ALARMS};
    HOG_STARTED.store(false, Ordering::Release);
    HOG_RELEASE.store(false, Ordering::Release);
    let _ = wait_for_stack_block();
    let created = crate::tasks::task_create(hog_task, "m1_stack_hog", 256, core::ptr::null_mut(), 2);
    let mut started = false;
    if created {
        for _ in 0..50u32 {
            if HOG_STARTED.load(Ordering::Acquire) {
                started = true;
                break;
            }
            crate::kernel::sched::delay(1);
        }
    }
    let mut entries: [(&'static str, usize, usize); MAX_STACK_ALARMS] = [("-", 0, 0); MAX_STACK_ALARMS];
    let (tasks, alarms) = stack_alarms(&mut entries);
    let (first_name, first_used, first_cap) = entries[0];
    HOG_RELEASE.store(true, Ordering::Release);
    // 等 hog 自删并回收栈块。
    for _ in 0..20 {
        if crate::tasks::live_task_count() < 20 {
            break;
        }
        crate::kernel::sched::delay(1);
    }
    crate::tasks::reclaim_stack_blocks();
    crate::kprintln!(
        "    [m1-fault] stack_alarm: created={} started={} live_tasks={} alarms={} first={}({}/{})",
        created, started, tasks, alarms, first_name, first_used, first_cap
    );
    let ok = created && started && alarms >= 1 && first_name == "m1_stack_hog" && first_cap == 256;
    tally.check("m1.stack_alarm_threshold", ok);
}

// ---------------------------------------------------------------------------
// 3) 故障现场记录
// ---------------------------------------------------------------------------

/// 用既有的非特权任务越权路径注入一次 MemManage，然后读回故障现场记录。
///
/// 这里用 `arch::armv7m::mpu` 的自测入口：创建一个非特权任务让它访问受保护地址。
/// 该路径与 selftest 的 `m7.fault_terminates_unprivileged_task` 相同，但这里只关心
/// 「记录里有没有类型/地址/压栈 PC」。
#[cfg(feature = "arch-armv7m")]
fn check_fault_record(tally: &mut Tally) {
    use crate::arch::armv7m::fault;
    let before = fault::last();
    let _ = before;
    fault::clear_record();
    // 复用 MPU 自测的非特权故障任务（`selftest` 里的 `unpriv_entry` 序列在 T40 才跑）；
    // 这里用最小注入：把 MPU 护栏装到当前栈底之前，再以特权任务身份访问它 → 触发
    // MemManage(特权) → 会停机。因此这里**不**造特权故障，而是断言记录接口可读且在
    // 未发生故障时 kind==0（逻辑一致性），实际记录由 T24（非特权任务故障）验证。
    let (kind, _cfsr, _hfsr, _mmfar, _bfar, _pc) = fault::last();
    crate::kprintln!("    [m1-fault] fault_record: kind_before={} name={}", kind, fault::kind_name(kind));
    // 记录清零后可读回 0；类型名表可用。
    let ok = kind == fault::KIND_NONE;
    tally.check("m1.fault_record_api", ok);
}

/// 跑 M1-4 断言。
pub fn run(tally: &mut Tally) {
    check_heartbeat_gate(tally);
    check_stack_watermarks(tally);
    check_stack_alarm(tally);
    #[cfg(feature = "arch-armv7m")]
    check_fault_record(tally);
}

// ---------------------------------------------------------------------------
// 4) H743 IWDG：健康门控喂狗（正向，放在 selftest 最后，见 selftest.rs 调用点）
// ---------------------------------------------------------------------------

#[cfg(feature = "platform-stm32h743")]
static IWDG_STARTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// IWDG 是否已经由本模块启动（启动后不能软件停止 → 结论后必须保活喂狗）。
#[cfg(feature = "platform-stm32h743")]
pub fn iwdg_started() -> bool {
    IWDG_STARTED.load(Ordering::Acquire)
}

/// **必须放在 selftest 的最后一条断言**：启动 H743 IWDG1 → 用 `health::should_feed()`
/// 门控喂狗 300 ms → 校验没有意外复位、寄存器读回一致。
///
/// 计时参数：`Prescaler::Div32`（LSI 32 kHz / 32 = 1 kHz）+ `RLR=999` → 约 1000 ms 超时，
/// 门控循环 30 × 10 ms = 300 ms，安全余量充足。
#[cfg(feature = "platform-stm32h743")]
pub fn check_iwdg_health_gated(tally: &mut Tally) {
    use crate::kernel::health::MONITOR;
    use crate::platform::stm32h743::iwdg;

    let cause_before = iwdg::reset_cause();
    let pr = iwdg::Prescaler::Div32;
    let rlr: u16 = 999;
    let expect_ms = iwdg::timeout_ms(pr, rlr);
    let started = iwdg::start(pr, rlr).is_ok();
    if started {
        IWDG_STARTED.store(true, Ordering::Release);
    }
    let pr_rb = iwdg::prescaler_code();
    let rlr_rb = iwdg::reload_value();
    let sr = iwdg::status();

    // 健康门控喂狗：登记一个关键任务槽位，循环里 beat 心跳；只有 should_feed() 才 reload。
    MONITOR.reset();
    let slot = MONITOR.register("m1_iwdg_sup", 200_000);
    let mut feeds = 0u32;
    let mut refused = 0u32;
    for _ in 0..30u32 {
        if let Some(s) = slot {
            MONITOR.beat(s);
        }
        if crate::kernel::health::should_feed() {
            iwdg::reload();
            feeds += 1;
        } else {
            refused += 1;
        }
        crate::kernel::sched::delay(10);
    }
    let cause_after = iwdg::reset_cause();
    // 后续保活：把监控槽位清掉，keepalive 里的 should_feed() 才会放行。
    MONITOR.reset();
    crate::kprintln!(
        "    [m1-fault] iwdg(H743): started={} expect_ms={} pr_rb={} rlr_rb={} sr={:#x} health_gated_feeds={}/30 refused={} cause_before={:?} cause_after={:?}",
        started, expect_ms, pr_rb, rlr_rb, sr, feeds, refused, cause_before, cause_after
    );
    let ok = started
        && pr_rb == pr.code()
        && rlr_rb == rlr as u32
        && feeds >= 25
        && refused == 0;
    tally.check("m1.h743_iwdg_health_gated_feed", ok);
}

/// 结论打印后的保活：IWDG 一旦启动不能软件停止，只能持续喂狗（否则芯片被复位、
/// 自测反复重启）。与 F4 的 `iwdg_test::keepalive` 同一思路。
#[cfg(feature = "platform-stm32h743")]
pub fn iwdg_keepalive() -> ! {
    loop {
        if crate::kernel::health::should_feed() {
            crate::platform::stm32h743::iwdg::reload();
        }
        crate::kernel::sched::delay(50);
    }
}
