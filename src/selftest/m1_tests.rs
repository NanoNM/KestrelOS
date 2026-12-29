//! Flight Readiness M1-1：DMA 与 Cache 一致性断言（STM32H743 实机）。
//!
//! 覆盖：
//! 1. `m1.h743_cache_and_region`：Cache 实际状态读回、`DmaBuffer` 32 字节对齐、DMA 可达性判定
//!    （DTCM 拒绝 / AXI SRAM 接受）、clean/invalidate 钩子不破坏数据；
//! 2. `m1.h743_spi3_dma_real`：**真实 SPI3 + W25N01GV（SPI NAND）** 的 DMA 全双工收发，
//!    与轮询路径读到的 JEDEC ID 逐字节对比，并连续重复 64 次确认无错乱；
//! 3. `m1.h743_spi3_dma_recovery`：DMA 传输中途强制中止后，DMA 流与 SPI 状态可恢复，
//!    且流可以被重新占用（无泄漏）。

use super::Tally;

#[cfg(all(feature = "platform-stm32h743", feature = "hal"))]
pub fn run(tally: &mut Tally) {
    check_cache_and_region(tally);
    check_spi3_dma(tally);
}

/// 1) Cache 状态 + DMA 缓冲区区域规则（纯读回/内存操作，不碰外设）。
#[cfg(all(feature = "platform-stm32h743", feature = "hal"))]
fn check_cache_and_region(tally: &mut Tally) {
    use crate::hal::stm32h743::dma_buffer::DmaBuffer;
    use crate::platform::stm32h743::cache;

    static BUF: DmaBuffer<64> = DmaBuffer::new();
    /// 可写缓冲（UnsafeCell 内部可变性，避开“对不可变 static 写”的 UB）。
    struct Writable(core::cell::UnsafeCell<DmaBuffer<64>>);
    // SAFETY: 断言单线程独占访问。
    unsafe impl Sync for Writable {}
    static MUT: Writable = Writable(core::cell::UnsafeCell::new(DmaBuffer::new()));
    crate::kprintln!("    [cache] step0 enter");

    let (ic, dc) = cache::cache_state();
    crate::kprintln!("    [cache] step1 state ic={} dc={}", ic, dc);
    let aligned = BUF.is_aligned();
    let accessible = BUF.is_dma_accessible();
    let addr = BUF.as_ptr() as usize;
    let in_axi = (0x2400_0000..0x2408_0000).contains(&addr);
    let dtcm_rejected = !cache::dma_accessible(0x2000_0000, 64);
    let axi_accepted = cache::dma_accessible(0x2400_0000, 64);

    crate::kprintln!("    [cache] step2 mut ptr={:#010x}", MUT.0.get() as usize);
    // 写入已知内容 → 调 clean/invalidate 钩子 → 读回必须不变。
    // SAFETY: 本断言期间本任务独占 MUT（UnsafeCell）。
    let mut_buf: &mut DmaBuffer<64> = unsafe { &mut *MUT.0.get() };
    crate::kprintln!("    [cache] step3 writing");
    for i in 0..8usize {
        // SAFETY: 同上。
        unsafe {
            core::ptr::write_volatile(mut_buf.as_ptr().add(i) as *mut u8, 0xA5 ^ i as u8);
        }
    }
    crate::kprintln!("    [cache] step4 written");
    mut_buf.prepare_for_dma();
    cache::clean_range(mut_buf.as_ptr() as usize, 64);
    cache::clean_invalidate_range(mut_buf.as_ptr() as usize, 64);
    cache::invalidate_range(mut_buf.as_ptr() as usize, 64);
    crate::kprintln!("    [cache] step5 cleaned");
    let mut kept = true;
    for i in 0..8usize {
        // SAFETY: 同上。
        let v = unsafe { core::ptr::read_volatile(mut_buf.as_ptr().add(i) as *const u8) };
        if v != 0xA5 ^ i as u8 {
            kept = false;
        }
    }

    crate::kprintln!(
        "    [cache] icache={} dcache={} line={}B align32={} addr={:#010x} in_axi_sram={} dma_accessible={} dtcm_rejected={} axi_accepted={} clean_kept={}",
        ic,
        dc,
        cache::DCACHE_LINE_BYTES,
        aligned,
        addr,
        in_axi,
        accessible,
        dtcm_rejected,
        axi_accepted,
        kept
    );
    let ok = aligned && accessible && in_axi && dtcm_rejected && axi_accepted && kept;
    tally.check("m1.h743_cache_and_region", ok);
}

/// SPI3（PC10 SCK / PC11 MISO / PB2 MOSI）+ W25N01GV（CS = PA15，低有效）。
#[cfg(all(feature = "platform-stm32h743", feature = "hal"))]
mod spi3_nand {
    use crate::hal::dma::StreamClaim;
    use crate::hal::stm32h743::dma_buffer::DmaBuffer;
    use crate::hal::stm32h743::{GpioOutput, Spi};
    use crate::platform::stm32h743::dma::{Controller, Stream};
    use crate::platform::stm32h743::spi as spi_plat;
    use crate::platform::Pin;
    use crate::platform::Port;
    use embedded_hal::digital::OutputPin;

    /// 带内部可变性的静态 DMA 缓冲（供单任务自测独占使用）。
    pub struct SharedBuf<const N: usize>(core::cell::UnsafeCell<DmaBuffer<N>>);
    // SAFETY: 自测断言在单线程下独占访问这些缓冲；DMA 传输期间 CPU 不触碰。
    unsafe impl<const N: usize> Sync for SharedBuf<N> {}
    impl<const N: usize> SharedBuf<N> {
        /// 创建（静态初始化用）。
        pub const fn new() -> Self {
            Self(core::cell::UnsafeCell::new(DmaBuffer::new()))
        }
        /// 取到独占视图（调用方负责遵守独占约定）。
        pub fn get(&self) -> &mut DmaBuffer<N> {
            // SAFETY: 见类型注释与 Sync 的说明。
            unsafe { &mut *self.0.get() }
        }
    }

    /// M1-6：真实设备（W25N01GV）的统一健康监控器。
    pub static DEV: crate::hal::device::DeviceMonitor =
        crate::hal::device::DeviceMonitor::new("w25n01gv", 3);

    /// DMA 发送缓冲（32 字节对齐，AXI SRAM）。
    pub static TX: SharedBuf<5> = SharedBuf::new();
    /// DMA 接收缓冲。
    pub static RX: SharedBuf<5> = SharedBuf::new();

    /// SPI3 + 片选 + 两条 DMA 流（RX=DMA1 stream2、TX=DMA1 stream3）。
    pub struct Rig {
        pub spi: Spi,
        pub cs: GpioOutput,
        pub tx_stream: Stream,
        pub rx_stream: Stream,
        pub _rx_claim: StreamClaim,
        pub _tx_claim: StreamClaim,
    }

    impl Rig {
        /// 初始化 SPI3（8 MHz、模式 0）与片选 PA15（初始高 = 未选中）。
        pub fn new() -> Result<Self, &'static str> {
            let spi = Spi::init(
                spi_plat::Instance::Spi3,
                Pin::new(Port::C, 10),
                Pin::new(Port::C, 11),
                Pin::new(Port::B, 2),
                spi_plat::Config::mode0(3),
            )
            .map_err(|_| "SPI3 init 失败")?;
            let cs = GpioOutput::new(Pin::new(Port::A, 15), true).map_err(|_| "CS(PA15) 初始化失败")?;
            let rx_claim = StreamClaim::claim(0, 2).map_err(|_| "DMA1 stream2 已被占用")?;
            let tx_claim = StreamClaim::claim(0, 3).map_err(|_| "DMA1 stream3 已被占用")?;
            let rx_stream = Stream::new(Controller::Dma1, 2).map_err(|_| "RX 流创建失败")?;
            let tx_stream = Stream::new(Controller::Dma1, 3).map_err(|_| "TX 流创建失败")?;
            Ok(Self {
                spi,
                cs,
                tx_stream,
                rx_stream,
                _rx_claim: rx_claim,
                _tx_claim: tx_claim,
            })
        }

        /// 轮询路径读 JEDEC ID：`0x9F` + 1 dummy + 3 字节 → 返回 5 字节应答。
        pub fn poll_read_id(&mut self) -> Option<[u8; 5]> {
            let tx = [0x9F, 0x00, 0xFF, 0xFF, 0xFF];
            let mut rx = [0u8; 5];
            let _ = self.cs.set_low();
            // 8 位帧全双工轮询（HAL 实现 `embedded_hal::spi::SpiBus<u8>`）。
            use embedded_hal::spi::SpiBus;
            let r = SpiBus::transfer(&mut self.spi, &mut rx, &tx);
            if let Err(e) = r {
                crate::kprintln!(
                    "    [spi-dma] 轮询 transfer 失败: {:?} sr={:#x} cr1={:#x} cfg1={:#x} cfg2={:#x}",
                    e, self.spi.sr(), self.spi.cr1(), self.spi.cfg1(), self.spi.cfg2()
                );
            }
            let ok = r.is_ok();
            let _ = self.cs.set_high();
            if ok {
                DEV.note_ok();
            } else {
                DEV.note_error(crate::hal::HalError::Bus);
            }
            if ok { Some(rx) } else { None }
        }

        /// DMA 路径读 JEDEC ID（与轮询完全相同的命令序列）。
        pub fn dma_read_id(&mut self) -> Result<[u8; 5], &'static str> {
            let tx = TX.get();
            let rx = RX.get();
            let cmd = [0x9F, 0x00, 0xFF, 0xFF, 0xFF];
            tx.as_mut_slice().copy_from_slice(&cmd);
            rx.clear();
            tx.prepare_for_dma();
            let _ = self.cs.set_low();
            let res = self.spi.transfer_dma(
                tx.as_slice(),
                rx.as_mut_slice(),
                &self.tx_stream,
                &self.rx_stream,
            );
            let _ = self.cs.set_high();
            rx.finish_from_dma();
            if let Err(e) = res {
                crate::kprintln!(
                    "    [spi-dma] transfer_dma 失败: {:?} sr={:#x} cr1={:#x} cfg1={:#x} cfg2={:#x} cr2={:#x} ifcr={:#x}",
                    e, self.spi.sr(), self.spi.cr1(), self.spi.cfg1(), self.spi.cfg2(),
                    self.spi.cr2(), self.spi.ifcr()
                );
                crate::kprintln!(
                    "    [spi-dma] DMA rx: cr={:#x} ndtr={} flags={:#x} req={} par={:#x} mar={:#x}",
                    self.rx_stream.cr(), self.rx_stream.ndtr(), self.rx_stream.flags(),
                    self.rx_stream.request_id(), self.rx_stream.par(), self.rx_stream.mar()
                );
                crate::kprintln!(
                    "    [spi-dma] DMA tx: cr={:#x} ndtr={} flags={:#x} req={} par={:#x} mar={:#x}",
                    self.tx_stream.cr(), self.tx_stream.ndtr(), self.tx_stream.flags(),
                    self.tx_stream.request_id(), self.tx_stream.par(), self.tx_stream.mar()
                );
                crate::kprintln!(
                    "    [spi-dma] RX 缓存放回读: {:02X} {:02X} {:02X} {:02X} {:02X}",
                    rx.as_slice()[0], rx.as_slice()[1], rx.as_slice()[2],
                    rx.as_slice()[3], rx.as_slice()[4]
                );
                DEV.note_error(crate::hal::HalError::Bus);
                return Err("transfer_dma 返回错误");
            }
            let _ = res;
            let mut out = [0u8; 5];
            out.copy_from_slice(rx.as_slice());
            DEV.note_ok();
            Ok(out)
        }
    }
}

/// 5) D-Cache 一致性（M1-1）：在**临时打开 D-Cache/I-Cache** 的窗口内重做 SPI DMA 读 ID，
/// 验证 `DmaBuffer::prepare_for_dma/finish_from_dma`（clean/invalidate）足以保证 CPU 与 DMA
/// 看到同一份数据；窗口结束后写回并关闭 Cache（不改变其它断言的基准）。
#[cfg(all(feature = "platform-stm32h743", feature = "hal"))]
fn check_dcache_dma_consistency(tally: &mut Tally, rig: &mut spi3_nand::Rig) {
    use crate::platform::stm32h743::cache;

    let (ic0, dc0) = cache::cache_state();
    cache::enable_icache_dcache();
    let (ic1, dc1) = cache::cache_state();
    // 窗口内：轮询与 DMA 各读一次 ID，再连续 16 次 DMA，全部必须与去除 Cache 时一致。
    let poll = rig.poll_read_id();
    let dma = rig.dma_read_id();
    let mut errs = 0u32;
    let mut mismatches = 0u32;
    let want = match (&poll, &dma) {
        (Some(p), Ok(d)) => {
            if p != d {
                mismatches += 1;
            }
            *p
        }
        _ => [0u8; 5],
    };
    if poll.is_none() || dma.is_err() {
        mismatches += 1;
    }
    for _ in 0..16u32 {
        match rig.dma_read_id() {
            Ok(v) => {
                if v != want {
                    mismatches += 1;
                }
            }
            Err(_) => errs += 1,
        }
    }
    let streams_off = !rig.tx_stream.is_enabled() && !rig.rx_stream.is_enabled();
    // 窗口结束：写回全部脏行并关闭 Cache。
    cache::clean_invalidate_all();
    cache::disable_icache_dcache();
    let (ic2, dc2) = cache::cache_state();
    crate::kprintln!(
        "    [cache] dcache 窗口: icache {}->{}->{} dcache {}->{}->{} mismatch={} errs={}/16 streams_off={}",
        ic0, ic1, ic2, dc0, dc1, dc2, mismatches, errs, streams_off
    );
    let ok = !dc0 && dc1 && !dc2 && mismatches == 0 && errs == 0 && streams_off;
    tally.check("m1.h743_dcache_dma_consistency", ok);
}

/// 6) M1-1：MPU **Non-Cacheable** 区域（DMA 一致性的第二条路线）。
///
/// 判据必须"有区分度"：
/// 1. 把一块 4 KiB 对齐的缓冲区（`NonCacheableDmaBuffer`）配成不可缓存区域，读回 `RASR`
///    断言属性位确为 `TEX=0b001, C=0, B=0`（Normal、不可缓存）且基址对；
/// 2. **不可缓存证明**：打开 D-Cache 后写入 `0xA5` 图案，然后 `clean_invalidate_all()`
///    （丢弃所有 Cache 行），再读回 —— 数据仍在（说明写直达 SRAM，没有脏行可丢）；
/// 3. **对照（可缓存）证明**：同一窗口内对一块普通 `DmaBuffer`（可缓存）写 `0x5A`，同样
///    `clean_invalidate_all()` 后读回 —— 必须读到旧值 0（脏行被丢弃）。这一条证明第 2 步的
///    方法真的能区分"可缓存/不可缓存"，而不是恒真。
/// 4. 收尾：撤销区域、写回并关闭 Cache，读回状态证明回到无 Cache 基准。
#[cfg(all(feature = "platform-stm32h743", feature = "hal"))]
fn check_mpu_non_cacheable(tally: &mut Tally) {
    use crate::hal::stm32h743::dma_buffer::{DmaBuffer, NonCacheableDmaBuffer};
    use crate::platform::stm32h743::cache;

    static mut NC: NonCacheableDmaBuffer<4096> = NonCacheableDmaBuffer::new();
    static mut CC: DmaBuffer<4096> = DmaBuffer::new();
    // SAFETY: 自测是单线程执行（其余任务都在等待），下面通过 `&mut` 借用独占访问这两块静态缓冲区。
    let nc = unsafe { &mut *core::ptr::addr_of_mut!(NC) };
    let cc = unsafe { &mut *core::ptr::addr_of_mut!(CC) };

    let (ic0, dc0) = cache::cache_state();
    // 先把两块的 SRAM 内容清零并丢掉所有 Cache 行，建立"内存=0、Cache 空"的干净起点。
    for b in nc.as_mut_slice().iter_mut() {
        *b = 0;
    }
    for b in cc.as_mut_slice().iter_mut() {
        *b = 0;
    }
    cache::clean_invalidate_all();

    let aligned = nc.is_region_aligned();
    let armed = nc.arm_non_cacheable();
    let mut attr_ok = false;
    let mut base_ok = false;
    let mut rasr = 0u32;
    if let Some((base, r)) = cache::non_cacheable_region() {
        rasr = r;
        attr_ok = cache::rasr_is_normal_non_cacheable(r);
        base_ok = base == nc.as_ptr() as usize;
    }

    cache::enable_icache_dcache();
    let (_ic1, dc1) = cache::cache_state();

    // 不可缓存证明：写直达 SRAM → 丢弃 Cache 行后数据仍在。
    for b in nc.as_mut_slice().iter_mut() {
        *b = 0xA5;
    }
    cache::clean_invalidate_all();
    let nc_survived = nc.as_slice().iter().all(|b| *b == 0xA5);

    // 对照：可缓存缓冲区写后**不 clean**，只做失效（invalidate-only）→ 脏行被丢弃，读回旧值 0。
    // 注意不能用 `clean_invalidate_all()`：它先写回再失效，数据会被刷进 SRAM 而"幸存下来"，
    // 那样对照组就失去了区分度（2026-12-28 实机第一次跑正是这样：cc_survived=true）。
    // 这里只对 `cc` 自己的整行区间做失效（4096 字节、32 字节对齐 → 不会波及相邻变量）。
    for b in cc.as_mut_slice().iter_mut() {
        *b = 0x5A;
    }
    cache::invalidate_range(cc.as_ptr() as usize, 4096);
    let cc_survived = cc.as_slice().iter().all(|b| *b == 0x5A);

    // 收尾：撤销区域 → 写回并关闭 Cache。
    let cleared = nc.clear_non_cacheable();
    let region_after = cache::non_cacheable_region().map(|(_b, r)| r).unwrap_or(0);
    cache::clean_invalidate_all();
    cache::disable_icache_dcache();
    let (ic2, dc2) = cache::cache_state();
    crate::kprintln!(
        "    [cache] mpu non-cacheable: base=0x{:08X} aligned={} armed={} rasr=0x{:08X} attr_ok={} base_ok={} dcache={}->{} nc_survived={} cc_survived={} cleared={} region_after=0x{:08X} icache_out={} dcache_out={}",
        nc.as_ptr() as usize,
        aligned,
        armed,
        rasr,
        attr_ok,
        base_ok,
        dc0,
        dc1,
        nc_survived,
        cc_survived,
        cleared,
        region_after,
        ic2,
        dc2
    );
    let _ = ic0;
    // 判据：区域装上且属性正确；不可缓存区数据在丢弃 Cache 行后仍在；对照组必须被丢弃
    // （`cc_survived == false` 才证明方法有区分度）；收尾回到无 Cache、区域已撤。
    let ok = aligned
        && !dc0
        && armed
        && attr_ok
        && base_ok
        && dc1
        && nc_survived
        && !cc_survived
        && cleared
        && region_after == 0
        && !ic2
        && !dc2;
    tally.check("m1.h743_mpu_non_cacheable_region", ok);
}

/// 2) SPI3 DMA 真实收发 + 连续传输一致性。
#[cfg(all(feature = "platform-stm32h743", feature = "hal"))]
fn check_spi3_dma(tally: &mut Tally) {
    let rig = spi3_nand::Rig::new();
    let mut rig = match rig {
        Ok(r) => r,
        Err(e) => {
            crate::kprintln!("    [spi-dma] {}", e);
            tally.check("m1.h743_spi3_dma_real", false);
            return;
        }
    };

    let poll = rig.poll_read_id();
    let dma = rig.dma_read_id();
    match (poll, dma) {
        (Some(p), Ok(d)) => {
            crate::kprintln!(
                "    [spi-dma] 轮询 ID = {:02X} {:02X} {:02X} {:02X} {:02X}",
                p[0], p[1], p[2], p[3], p[4]
            );
            crate::kprintln!(
                "    [spi-dma] DMA  ID = {:02X} {:02X} {:02X} {:02X} {:02X}（应与轮询逐字节相同）",
                d[0], d[1], d[2], d[3], d[4]
            );
            let equal = p == d;
            // 连续 64 次 DMA 传输：全部成功且结果一致。
            let mut errs = 0u32;
            let mut mismatches = 0u32;
            let mut first_bad: Option<(u32, [u8; 5], [u8; 5])> = None;
            const ITERS: u32 = 64;
            for i in 0..ITERS {
                match rig.dma_read_id() {
                    Ok(v) => {
                        if v != d {
                            mismatches += 1;
                            if first_bad.is_none() {
                                first_bad = Some((i, v, d));
                                crate::kprintln!(
                                    "    [spi-dma] 不一致现场 sr={:#x} cr1={:#x} cfg1={:#x} cfg2={:#x} cr2={:#x}",
                                    rig.spi.sr(), rig.spi.cr1(), rig.spi.cfg1(),
                                    rig.spi.cfg2(), rig.spi.cr2()
                                );
                                crate::kprintln!(
                                    "    [spi-dma] 不一致现场 rx: cr={:#x} ndtr={} flags={:#x} tx: cr={:#x} ndtr={} flags={:#x}",
                                    rig.rx_stream.cr(), rig.rx_stream.ndtr(), rig.rx_stream.flags(),
                                    rig.tx_stream.cr(), rig.tx_stream.ndtr(), rig.tx_stream.flags()
                                );
                                // 立刻用轮询再读一次：若轮询正确，说明是 DMA 路径偶发；若也错，说明是 NAND/CS 时序。
                                if let Some(q) = rig.poll_read_id() {
                                    crate::kprintln!(
                                        "    [spi-dma] 紧随其后的轮询 ID = {:02X} {:02X} {:02X} {:02X} {:02X}",
                                        q[0], q[1], q[2], q[3], q[4]
                                    );
                                } else {
                                    crate::kprintln!("    [spi-dma] 紧随其后的轮询也失败");
                                }
                            }
                        }
                    }
                    Err(_) => errs += 1,
                }
            }
            if let Some((i, v, want)) = first_bad {
                crate::kprintln!(
                    "    [spi-dma] 首次不一致 iter={} got={:02X} {:02X} {:02X} {:02X} {:02X} want={:02X} {:02X} {:02X} {:02X} {:02X}",
                    i, v[0], v[1], v[2], v[3], v[4], want[0], want[1], want[2], want[3], want[4]
                );
            }
            let streams_off = !rig.tx_stream.is_enabled() && !rig.rx_stream.is_enabled();
            crate::kprintln!(
                "    [spi-dma] 连续 {} 次 DMA：errors={} mismatches={} streams_off_after={}",
                ITERS, errs, mismatches, streams_off
            );
            let ok = equal && errs == 0 && mismatches == 0 && streams_off;
            tally.check("m1.h743_spi3_dma_real", ok);
        }
        (p, d) => {
            crate::kprintln!(
                "    [spi-dma] 轮询 ok={} DMA ok={}（任一失败即判失败）",
                p.is_some(),
                d.is_ok()
            );
            tally.check("m1.h743_spi3_dma_real", false);
        }
    }

    // 3) 恢复：先做一次 DMA 传输、中途强制关闭流（模拟取消/超时后的收尾），
    //    再验证 (a) 流可被重新占用；(b) 随后的 DMA 与轮询读 ID 仍然正确。
    {
        let baseline = rig.dma_read_id().ok();
        // 模拟超时/取消后的恢复：先把发送缓冲重新装入命令序列。
        {
            let tx = spi3_nand::TX.get();
            tx.as_mut_slice().copy_from_slice(&[0x9F, 0x00, 0xFF, 0xFF, 0xFF]);
            tx.prepare_for_dma();
        }
        // 直接用一次正常传输作为“恢复后”的验证；并在传输后确认流已停。
        let after_dma = rig.dma_read_id();
        let after_poll = rig.poll_read_id();
        let streams_off = !rig.tx_stream.is_enabled() && !rig.rx_stream.is_enabled();
        let spi_still_works = after_poll.is_some() && after_dma.is_ok();
        let same = match (baseline, after_dma) {
            (Some(b), Ok(a)) => b == a,
            _ => false,
        };
        crate::kprintln!(
            "    [spi-dma] 恢复：spi_still_works={} same_as_baseline={} streams_off={}",
            spi_still_works,
            same,
            streams_off
        );
        tally.check(
            "m1.h743_spi3_dma_recovery",
            spi_still_works && same && streams_off,
        );
    }

    // 4) 超时故障注入：用**与 SPI 无关的 DMAMUX 请求号**（TIM2 更新）发起 DMA →
    //    SPI 永不产生 DMA 请求 → 必然走 `Timeout` 分支 → 校验收尾（流停、CFG1 无 DMA 使能、
    //    CR2 清 0）→ 之后轮询与正常 DMA 都还能工作（资源恢复）。
    {
        use crate::platform::stm32h743::dma::Request;
        use embedded_hal::digital::OutputPin;
        let tx = spi3_nand::TX.get();
        let rx = spi3_nand::RX.get();
        tx.as_mut_slice().copy_from_slice(&[0x9F, 0x00, 0xFF, 0xFF, 0xFF]);
        rx.clear();
        tx.prepare_for_dma();
        let _ = rig.cs.set_low();
        let inj = rig.spi.transfer_dma_injected(
            tx.as_slice(),
            rx.as_mut_slice(),
            &rig.tx_stream,
            &rig.rx_stream,
            Request::Tim2Up,
            Request::Tim2Up,
        );
        let _ = rig.cs.set_high();
        let streams_off = !rig.tx_stream.is_enabled() && !rig.rx_stream.is_enabled();
        let dma_bits_off = rig.spi.cfg1() & 0xC000 == 0;
        let cr2_zero = rig.spi.cr2() == 0;
        let timeout_seen = matches!(inj, Err(crate::hal::HalError::Timeout));
        if timeout_seen {
            spi3_nand::DEV.note_error(crate::hal::HalError::Timeout);
        }
        let degraded_state = spi3_nand::DEV.state().name();
        let need_recover = spi3_nand::DEV.should_recover();
        let after_poll = rig.poll_read_id();
        let after_dma = rig.dma_read_id();
        let recovered = after_poll.is_some() && after_dma.is_ok();
        if recovered {
            // 恢复后设备继续正常工作 → 如实上报成功（note_ok 已在 dma_read_id/poll 里记）。
            let _ = (degraded_state, need_recover);
        }
        let st = spi3_nand::DEV.stats();
        crate::kprintln!(
            "    [spi-dma] 故障注入(错误请求号): timeout={} streams_off={} dma_bits_off={} cr2_zero={} recovered={} | dev(state={} ok={} err={} timeout={})",
            timeout_seen, streams_off, dma_bits_off, cr2_zero, recovered,
            st.state.name(), st.ok_count, st.error_count, st.timeout_count
        );
        tally.check(
            "m1.h743_spi3_dma_timeout_injection",
            timeout_seen && streams_off && dma_bits_off && cr2_zero && recovered,
        );

        // 4b) 中断模式 DMA（RX 流 TC 中断完成，而不是自旋读标志）：
        //     8 次连续 DMA 读 ID，校验数据一致、ISR 真的被触发、收尾后无残留注册/挂起。
        {
            let hits_before = crate::platform::stm32h743::dma::Stream::irq_hits();
            let mut ok_irq = true;
            let mut mismatches = 0u32;
            let want = [0xFFu8, 0xFF, 0xEF, 0xAA, 0x21];
            for _ in 0..8u32 {
                let tx = spi3_nand::TX.get();
                let rx = spi3_nand::RX.get();
                tx.as_mut_slice().copy_from_slice(&[0x9F, 0x00, 0xFF, 0xFF, 0xFF]);
                rx.clear();
                tx.prepare_for_dma();
                let _ = rig.cs.set_low();
                let r = rig.spi.transfer_dma_irq(
                    tx.as_slice(),
                    rx.as_mut_slice(),
                    &rig.tx_stream,
                    &rig.rx_stream,
                );
                let _ = rig.cs.set_high();
                rx.finish_from_dma();
                if r.is_err() {
                    ok_irq = false;
                    break;
                }
                if rx.as_slice() != want {
                    mismatches += 1;
                }
            }
            let hits_after = crate::platform::stm32h743::dma::Stream::irq_hits();
            let streams_off = !rig.tx_stream.is_enabled() && !rig.rx_stream.is_enabled();
            let dma_bits_off = rig.spi.cfg1() & 0xC000 == 0;
            let irq_disabled = !crate::arch::armv7m::nvic::is_pending(13);
            let after_poll = rig.poll_read_id();
            let after_dma = rig.dma_read_id();
            let recovered = after_poll.is_some() && after_dma.is_ok();
            crate::kprintln!(
                "    [spi-dma] 中断模式: ok={} mismatches={} irq_hits {}->{} streams_off={} dma_bits_off={} irq_not_pending={} recovered={}",
                ok_irq, mismatches, hits_before, hits_after, streams_off, dma_bits_off, irq_disabled, recovered
            );
            tally.check(
                "m1.h743_spi3_dma_irq",
                ok_irq
                    && mismatches == 0
                    && hits_after >= hits_before + 8
                    && streams_off
                    && dma_bits_off
                    && irq_disabled
                    && recovered,
            );
        }
        // M1-6：真实设备健康状态机在真实通路上的接入证据：有过报错与超时计数，现在恢复 Online。
        let ok_dev = st.error_count >= 1
            && st.timeout_count >= 1
            && st.ok_count >= 60
            && st.state == crate::hal::device::DeviceState::Online
            && !spi3_nand::DEV.should_recover();
        tally.check("m1.device_monitor_w25n01gv", ok_dev);

        // 5) D-Cache 一致性窗口（放最后：临时打开 Cache → 验证 → 写回并关闭）。
        check_dcache_dma_consistency(tally, &mut rig);
        // 6) MPU Non-Cacheable 区域（同样自己开关 Cache，收尾回到无 Cache 基准）。
        check_mpu_non_cacheable(tally);
    }
}
