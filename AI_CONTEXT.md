# KESTRELOS AI CONTEXT HANDOFF (dense, v1, 2026-12-22 20:50 +08)

READ THIS FIRST when resuming on a new machine. It is written for an AI agent, not humans.
Authoritative live facts always re-check with `git log -1`, `STATUS.md`, `docs/evidence/results.jsonl`.
Reply language: Chinese. Full detail lives in repo docs (see §8); this file is the compressed working memory.

## 1. USER & WORKING RULES (hard constraints)
- Project owner: wang. Repo: /Users/wang/projs/KestrelOS (git remote https://github.com/NanoNM/KestrelOS.git; PAT embedded in origin URL — NEVER print origin URL/credentials).
- NO subagents (user forbids subagent/connector/workflow delegation). Do everything yourself.
- Branch: refactor/architecture-m1 only. Do NOT touch main, do NOT force push, do NOT merge/PR, do NOT rewrite Kernel/Arch, no SMP, no Cargo Workspace split, no dynamic allocation, never claim unverified capability. backup/ untouched.
- Evidence integrity (user demanded): never hide failures. Keep raw failed logs; `results.jsonl` keeps `FAIL(transient infrastructure failure; superseded)` paired with passing retry (field `supersedes_transient_log`). No constant placeholder pass fields (e.g. old `ds_ok=true` removed). Status words: 已实现(实机断言通过) / 已实现仅管理或配置级 / NOT VERIFIED / 未实现. Counts only in STATUS.md; other docs avoid hardcoded N/N.
- Scope discipline: user approves explicit route; do not expand scope unasked. When blocked by hardware uncertainty, say so directly instead of 钻牛角尖.
- Regression rule (user, 2026-12-24): NO QEMU RISC-V regression (`./run.sh --arch riscv --selftest`) unless the change touches the kernel: `src/kernel/`, `src/arch/`, `src/tasks.rs`, `src/runtime.rs`, or RISC-V port code. QEMU ARM + real hardware per change scope as usual.
- Any code change → rerun matching tests, update evidence/STATUS, commit, ordinary fast-forward push. Every bash: `export PATH="/usr/local/bin:$HOME/.cargo/bin:$PATH"`.
- Reports: Chinese, direct, tables; cite files as markdown links (absolute paths for present tool).
- DSH skills loaded earlier: dsh-doc (only for questions about DSH itself). No other skills needed for KestrelOS.

## 2. GIT STATE (verified at write time)
- HEAD = e8d403bf0efc2049e9284fe1c39a3ecafe9c7c89 (`e8d403b`), branch refactor/architecture-m1, working tree clean, pushed (remote branch == local HEAD).
- origin/main = adeda0a69aefd92d6afb2a488f84776b758b7c49 (UNCHANGED). local main = 938445ff772940eef5894f7bad29df4526221337 (unchanged).
- M1.2 baseline before this work: 08f2241. Commits since (oldest→newest):
  1. 2a31b6c feat(hal): M2 all implementation (see §4)
  2. d6e98bb fix(hal): H743 init() now calls kernel::port::install_in_isr(armv7m::irq::in_isr); selftest m2 diagnostics dropped constant `ds_ok`/`dma_ok`; prints measured `ds_effective=false`; DMA data-plane labelled NOT VERIFIED not asserted.
  3. f22bd1c chore(evidence): F405 57/57 log (+transient log), F407 55/55 + app logs, results.jsonl
  4. c66016d docs(m2): finalize m2 design/M2-07/M2-08; STATUS/CHANGELOG/roadmap/architecture/architecture-spec/hardware-validation/checkpoint/handover/KI-037
  5. 49c0922 chore(evidence): F405 freeze rerun 57/57 @ source d6e98bb (HEAD c66016d), 2nd transient log retained
  6. e8d403b docs(m2): record freeze rerun + KI-037 2nd occurrence; AUTOGEN refreshed.
- `git diff --stat 08f2241..HEAD` ≈ 53+ files, ~6650 insertions (incl. docs/evidence). Working convention: git -c http.version=HTTP/1.1 push origin refactor/architecture-m1.
- `./scripts/status.sh --check` was 4x OK at HEAD; `git status --porcelain` empty.

## 3. PROJECT SNAPSHOT
KestrelOS: experimental no_std Rust static-memory RTOS for single-core MCUs, target STM32F407/H743 flight-controller base. Phases: M1 layering (Board→Driver→HAL→Platform, Kernel/Arch independent) → M1.1 hardening → M1.2 resource ownership (8f1ec40) → **M2 HAL & Platform enhancement (M2-01..M2-09) implemented, verified, FROZEN as baseline at e8d403b**. Next phase NOT yet chosen by owner.
Features: fixed-priority preemptive scheduler, tickless idle (ARM), FPU ctx, MPU per-task stack guard, unprivileged tasks (partial KI-001), static pools, IPC/sem/mutex(priority inheritance), software timers, notifications, fault handlers FAIL-FAST, RTT console.
Platforms: stm32f4 family (F405/F407 share code; features platform-stm32f405|stm32f407), stm32h743 (single file, M7, HSI 64MHz, RTT, 1000Hz; NO Board, `--app` refused), qemu_mps2_an386 (ARM Cortex-M4 emu, has HAL mock), qemu_virt_riscv32 (no HAL).
Crates/features: arch-armv7m, arch-riscv32, platform-*, hal, board-kestrel-f405, board-qemu-mock, app, selftest, negative. cortex-m-rt has "device" feature (own __INTERRUPTS); build.rs emits empty device.x in OUT_DIR.
Targets: thumbv7em-none-eabihf (ARM), riscv32imac (QEMU). `./run.sh` builds/runs QEMU; `./scripts/hw.sh` builds/flashes/captures RTT on real board.

## 4. M2 IMPLEMENTATION MAP (commit 2a31b6c + d6e98bb)
NEW files:
- src/arch/armv7m/irq.rs: `__INTERRUPTS: [fn();240]` all → kestrel_irq_dispatch reading ICSR.VECTACTIVE−16; registry `HANDLERS:[AtomicUsize;240]`; API register/unregister/registered/is_registered/registered_count/take_handler/in_isr, RegisterError; unregistered → cortex-m-rt DefaultHandler.
- src/platform/stm32f4/rcc.rs (Peripheral::{Gpio(u8),Spi1..3,I2c1..3,Usart1..3,Dma1,Dma2,Tim2..5,SysCfg}; enable/disable/is_enabled/reset).
- src/platform/stm32f4/pinmux.rs (usart_pins/spi_pins/i2c_pins tables LQFP64; init validates before registers).
- src/platform/stm32f4/exti.rs (Exti::{init,line,irq,set_edge,enable,disable,is_enabled,clear_pending,is_pending,software_trigger,...}; irq_for_line; Edge; Drop masks+clears).
- src/platform/stm32f4/timer.rs (TIM2..5; Timer::{init,configure(ticks)→ARR=ticks−1,start,stop,is_running,enable_update_irq,disable_update_irq,update_pending,clear_update,counter,...}; PSC=timer_clk/1MHz−1 must divide; clear_update_flag for ISR; deinit/force_deinit).
- src/platform/stm32f4/clock.rs + timer_clocks()→TimerClocks{apb1_timer_hz,apb2_timer_hz} (84/168MHz at PLL config; runtime read).
- src/hal/timer.rs: trait Timer{resolution_hz,start_oneshot,start_periodic,stop,is_running,fires,counter}+validate_ticks. src/hal/clock.rs: Clock{profile()→ClockProfile{sysclk_hz,hclk_hz,pclk1_hz,pclk2_hz,apb1_timer_hz,apb2_timer_hz}}.
- src/hal/reclaim.rs: fixed table MAX_TRACKED=32 slots {owner:u32 task idx,generation:u32,key:u32,release:fn(u32)}; `Tracked::register(key:u32,release:fn(u32))->Option<Tracked>` succeeds ONLY if sched::is_started() && !in_isr() (owner=current task idx); `Tracked::{owner,disarm}`; NO adopt_current. `TrackedResource{token}`; `sweep(owner)`; `install()` installs kernel task_exit hook (called in runtime.rs when hal); tracked_count/tracked_for. Drop releases slot.
- src/hal/serial.rs += RingBuffer<N> (UnsafeCell buf + AtomicU32 head/tail/overflow; SPSC ISR producer / task consumer; push full→false,overflow++; pop,len,is_empty,is_full,clear,overflow_count,capacity).
- src/hal/spi.rs SharedSpiBus::new(bus) (bounded impl) disarms token; same SharedI2c::new in src/hal/i2c.rs which also has should_merge_write_read(ops,i).
MODIFIED:
- src/kernel/port.rs: install_in_isr/in_isr (default false), install_task_exit/task_exit/task_exit_installed; src/kernel/sched.rs: exit_current() & terminate() call port::task_exit(index) INSIDE same port::critical after mark_retired.
- src/platform/stm32f4.rs: pub mod exti/pinmux/rcc/timer; init() installs in_isr hook. qemu_mps2_an386.rs same. **stm32h743.rs init() same (fixed d6e98bb)**.
- src/platform/gpio.rs: OutputSpeed,set_speed,init_output_open_drain,deinit(pin)→analog high-Z MODER=11.
- src/platform/stm32f4/spi.rs: Config+=bit_order(MSB/LSB),data_bits(8|16); builders; init RMW validates; CR1.LSBFIRST/DFF; transfer_word/transfer_in_place/SpiBus<u8,u16>; recover_error; set_dma; deinit/force_deinit; diagnostics cr1_of/cr2_of/sr_of/probe_ds/probe_ds_spe_off/probe_cr2_spe_off. NOTE CR2.DS ineffective on F4 (reads 0).
- src/platform/stm32f4/i2c.rs rewritten transactional: start_addr/write_bytes/read_bytes/stop_and_release/wait_idle; pub write/read/write_read(addr7,wr,rd)=true repeated START/recover()=SWRST+rewrite CR2/CCR/TRISE/CR1 (NO 9 pulses)/deinit/force_deinit/diagnostics.
- src/platform/stm32f4/uart.rs: pinmux check; RxEvent, irq_rx_event/irq_tx_ready/irq_write_tx/irq_set_enables/clear_error_flags; Uart::{dr_addr,sr,cr3,set_half_duplex,set_dma,idle_pending,clear_idle,deinit,force_dma_off,force_deinit}; DELETED enable_rx_irq/disable_rx_irq.
- src/platform/stm32f4/dma.rs: Width{HalfWord,Word,Byte},Priority,Config{dir,pinc,minc,width,circular,priority,items,par,m0ar,channel,tc_ie}; Stream::configure_ex validates (EN=0,ch0..7,items,alignment,M2M DMA2 only); Stream::abort(spin_limit); old configure kept.
- src/hal/mod.rs += clock,reclaim,timer; HalError::Overrun; Timeout→SpiErrorKind::Other; Overrun mappings.
- src/hal/pin.rs: PeripheralKind::Timer; PERIPHERAL_CLAIMED bitmap; raw_release pub(crate). hal/dma.rs StreamClaim::raw_release pub(crate). hal/irq.rs Claim::raw_release pub(crate). hal/lock.rs acquire/try_acquire in ISR → fail_fast("bus-lock-in-isr"). hal/mock.rs MockSpiBus/MockI2c impl TrackedResource→None.
- src/hal/stm32f4.rs (~2210 lines): keys pack([u8;4])→u32; releasers release_pin/spi/i2c/serial/spi_dma/serial_dma/stream/irq/exti/mem_dma/timer; dma_range_ok (CCM reject). GpioOutput/GpioInput: TrackedResource, close(); GpioOutput::new_open_drain. Spi: TrackedResource, data_bits(),transfer_word/transfer_in_place, transfer_dma(tx,rx) [SPI1 only, 8-bit, equal len; DMA2 s3 TX ch3 / s2 RX ch3; streams claimed+tracked lazily on first use; blocking wait; last_dma_flags()], close(). I2c: raw(),write_read(),recover(),close(), transaction merges adjacent Write+Read via should_merge_write_read→bus.write_read. Serial: per-instance static RX_RINGS/TX_RINGS [RingBuffer<128>;3], RX_ERRORS/TX_ACTIVE/RX_IRQ_ON, usartN_irq handlers; API raw,enable_rx_interrupt(claims irq internal, prio 0x80, installs handler, NVIC enable),disable_interrupts,try_read,available,rx_overruns,rx_errors,queue_write→usual names: `queue_write`,tx_pending,tx_flush,dma_tx_remaining,dma_rx_remaining,dma_claimed,last_dma,write_dma/read_dma/exchange_dma (USART1: DMA2 s7 TX ch4 / s5 RX ch4, lazy claim+track),close(),Drop turns off irq sources+clears rings; serial::Read/Write adapt. DmaMem2Mem: abort(),close(),TrackedResource, copy_words→mem_copy_words. IrqLine: claim(irq) tracked, claim_internal, install_handler/uninstall_handler/has_handler, enable()->Result REQUIRES handler && priority>=PERIPHERAL_PRIO_MIN(0x80), disable() clears pending, set_priority(prio)->Result rejects <0x80, priority(), is_enabled,set_pending,clear_pending,is_pending, close(), Drop disables NVIC+clears pending+uninstalls+releases. ExtiInput::new(GpioInput,Edge) claims irq at 0x80; line/irq/enable_interrupt(handler)/disable_interrupt/is_pending/clear_pending/software_trigger/is_armed/is_high/is_low/diagnostics; free fn exti_clear_pending(line). HardwareTimer::claim(inst)(PeripheralClaim::Timer + IrqLine::claim_internal; does NOT force IRQ), instance,resolution_hz,prescaler,registers,period_ticks,set_callback,enable_interrupt(installs trampoline; ISR clears UIF, FIRES++ and optional callback),disable_interrupt,close; impl hal::timer::Timer; Drop stops timer+UIE. Stm32f4Clock impl Clock.
- src/selftest.rs: m7.hal_stm32f4 nvic section updated to new IrqLine semantics; `mod m2` cfg(all(hal,arch-armv7m, any stm32f405,stm32f407)) with 8 tallies (see §5).
- run.sh --check: src/platform/ must not contain hal::|embedded_hal|crate::board|board::; src/hal/stm32f4.rs must not contain board::.

## 5. VERIFIED EVIDENCE (counts are authoritative in STATUS.md)
| platform/build | result | source commit (tested code) | log |
| F405 release selftest (before swap, 18:30) | 57/57 PASS | 2a31b6c | docs/evidence/f405-release-selftest-57-m2-2026-12-22.log |
| F405 same run 1/2 (18:23) | FAIL(transient infra; superseded) KI-037 | 2a31b6c | docs/evidence/f405-release-selftest-57-m2-2026-12-22-transient-attach-exception.log |
| F407 release selftest (18:46) | 55/55 PASS | d6e98bb | docs/evidence/f407-release-selftest-m2-h743fix-2026-12-22.log |
| F407 release --app (18:49) | ran | d6e98bb | docs/evidence/f407-app-m2-h743fix-2026-12-22.log |
| F405 freeze rerun (20:37 run1/2) | FAIL(transient infra; superseded) KI-037 2nd | d6e98bb (HEAD c66016d docs-only) | docs/evidence/f405-release-selftest-57-m2-freeze-c66016d-2026-12-22-transient-attach-exception.log |
| F405 freeze rerun (20:38 run2/2, --chip f405 --speed 200 --timeout 120) | 57/57 PASS | d6e98bb (HEAD c66016d) | docs/evidence/f405-release-selftest-57-m2-freeze-c66016d-2026-12-22.log |
| QEMU ARM debug `KESTREL_NO_RECORD=1 ./run.sh --check --selftest` | purity 3 checks OK + 41/41 PASS (d6e98bb) | d6e98bb | /tmp only (not in results.jsonl) |
| QEMU RISC-V `KESTREL_NO_RECORD=1 ./run.sh --arch riscv --selftest` | 32/32 PASS (d6e98bb) | d6e98bb | /tmp only |
| H743 cargo check features platform-stm32h743,hal and platform-stm32h743,selftest | pass (compile only) | d6e98bb | — |
| F407 cargo check platform-stm32f407,hal,board-kestrel-f405,selftest | pass | d6e98bb | — |
M2 tallies (all PASS on F405 and F407): m2.irq_registry_and_exti; m2.timer_oneshot_periodic; m2.uart_irq_ring; m2.spi_config_and_frames; m2.i2c_repeated_start_recover; m2.dma_stream_management; m2.resource_lifecycle; m2.shared_bus_concurrency.
F405 total 57, F407 total 55 (F407 lacks 2 older F405-specific assertions; same mod m2 set).
Observed diagnostics (F405 & F407 identical → F4 family facts):
- TIM2: resolution_hz=1_000_000 PSC=83; oneshot 1000µs measured 1001µs fires=1; periodic 500µs measured 2500µs/5 fires; stop stops; close clears RCC/NVIC/handler.
- UART HDSEL internal half-duplex loopback: RX interrupt ring 6 bytes ok; queue_write 12 + tx_flush→ring 12 matches; 128 then 128: queue_write(128)=Ok(128), second Ok(72), overflow_seen overruns=71>0, available=128, tail [0,1,2,3], rx_errors no PE/FE/NE. This is CHIP-INTERNAL self-reception only.
- EXTI: PD8/EXTI8/IRQ23 config readback; SWIER triggers handler 2 times, in_isr true; masked SWIER no PR; Drop cleans/reclaimable. Real pin edges NOT VERIFIED.
- SPI (m2.spi_config_and_frames): mode3+/16+LSB config bits read back; BIDIMODE/BIDIOE single-wire does NOT echo internally → transfer Err(Timeout) (recorded fact, loopback_no_echo=true); full-duplex 8-bit transfer_in_place Ok no OVR/MODF/FRE/CRCERR; flush ok; CR2.DS write reads back 0 → cr2_16=0x0000 ds_effective=false; 16-bit (DFF=1) two-halfword handshake Ok no hw err (data not checked, MISO floating); transfer_word rejected in 8-bit, byte write rejected in 16-bit; 12-bit and bad pins Err(Config); SPI2 transfer_dma Err(Unsupported). SPI DATA PLANE NOT VERIFIED. SPI1 transfer_dma → Err(Bus), last_dma_flags=[8,0,ndtr_tx,ndtr_rx] TX TEIF; cleaned; data plane NOT VERIFIED.
- I2C (no slave, pullups present): write_read/write/read/transaction-merged all Err(NoAck) at address phase; recover() restores CR2/CCR/TRISE/CR1, SR2.BUSY=0; bad pins rejected; close CR1=0 reopen ok. DATA PHASE NOT VERIFIED (incl. repeated-START success, read_bytes 1/2/N); no 9-clock recovery.
- DMA: stream management PASS: not claimed before first use, claimed after, CR3 DMAT/DMAR cleared, USART2 write_dma Err(Unsupported), DMA2 stream1 circular M2M configure_ex→enable→abort→EN=0 flags clear→same stream mem_copy_words 4 words real data ok. Data plane diag ONLY (not asserted): exchange=Err(Timeout) diag=[16,48,0,0,tx_addr,rx_addr] observed_data_ok=false rx sometimes expected [33..40], rerun garbage [0,72,164,...]; write Err(Timeout), read Err(Timeout); TX stream TCIF never sets (only HTIF, NDTR=0). ⇒ PERIPHERAL-DIRECTION DMA DATA PLANE NOT VERIFIED, DEFERRED. Never advertise "DMA works".
- Lifecycle: child task m2_holder holds GpioOutput(PB1)+DmaMem2Mem(DMA2 s4)+IrqLine(38), tracked_for=3; task_terminate → pin/dma/irq is_claimed false, pin::claimed_count()==0, tracked_count back to before, PB1 MODER=3 analog, reclaimable. Spi1 close(): SPE=0, pins free, MODER=3, RCC off, reopen ok; Drop-only: SPE still 1 but pins released.
- Concurrency: static BusCell publishes SharedSpiBus<Spi> (SPI1 full duplex mode0(4)); two equal-prio child tasks released via semaphore CONC_START, each 8 transactions TransferInPlace+DelayNs(300_000) crossing time slices; good=16 contention=3..7 lock_free=true; child task_delete_self; parent waits state DORMANT. Validates mutual exclusion/completion only, not SPI data.

## 6. NOT VERIFIED / LIMITS / NOT IMPLEMENTED
- NOT VERIFIED (wait external hardware; M2 deferred, do NOT chase): SPI data plane; SPI1 DMA data plane (Err(Bus) TEIF); USART1 DMA data plane (TX TCIF never sets → Timeout, RX nondeterministic); I2C data phase; EXTI real pin edges; CS/SCK timing (no logic analyzer); H743 M2 capabilities (no board run).
- Not implemented: async/Future; UART TX/RX split; SPI interrupt mode; circular/double-buffer/FIFO/burst/DMA-interrupt async transfer (Config.circular is raw field only; no HAL claim); 9-pulse I2C bus recovery; PWM/input capture/output compare; H7 family modules/H7 HAL/boards/kestrel_h743/--app; SMP; UART only 8N1; pinmux tables LQFP64 common pins only; Spi 4..15-bit/NSS/CRC/TI unsupported; Priority partition 0x80 is POLICY (arch/HAL enforced, hardware not).
- Reclaim boundary: only exclusive HAL handles created in TASK context after scheduler start, table 32; bootstrap handles not tracked; SharedSpiBus/SharedI2c disarm at construction; platform-direct handles unprotected; best-effort release, no guarantee for shared bus/mid-transaction; terminated task does NOT run Drop; task holding BusLock/shared bus must not be terminated; release = deinit/abort + raw_release of claims + unregister irq.
- Outstanding quality debt (classified, intentionally not cleared this round): ~22-25 compiler warnings (unused imports etc.); only new files rustfmt'd, old big files not whole-file formatted; mock tests count unchanged in M2; minor typo in src/platform/stm32f407.rs header "STM32F4407" and stm32f405.rs comment mention left untouched to keep evidence binding.
- KI-037 (🟨 mitigated, not firmware bug): probe-rs attach occasionally reports `Firmware exited unexpectedly: Exception` at existing m7.iwdg_reset_and_cause when firmware lets IWDG reset the chip; RTT ends at "停止喂狗，等待 IWDG 复位"; no [失败]/panic. Observed twice (2a31b6c and d6e98bb), both fixed by immediate rerun. Logs retained. Do not delete failure records.
- SWD flakiness (real hardware, not firmware): on 2026-12-22 19:21/19:34/20:22/20:35 target intermittently stopped answering SWD (`No target responded to the debug port`, `Target device did not respond to request`, DAP FAULT); recovered after user physical intervention; `--speed 200` (kHz) used for the passing 20:38 run. `probe-rs download` failure creates no results record and no RTT log. KI-037 is different (attach after flash).
- M2 review record (two independent reviewers, both "有条件通过") M1–M11 all closed: exit hook inside port::critical; reclaim no adopt + generation + bootstrap not tracked + shared buses disarm + wording best-effort; raw_release pub(crate); priority policy wording + enable requires handler&prio>=0x80 + install doesn't change prio; DefaultHandler fallback + ALL ARM platforms install in_isr (H743 missed initially, fixed d6e98bb — user insisted must fix code, not just document); should_merge_write_read pure fn; SPI assumptions empirically rejected; HDSEL self-reception labelled; RingBuffer/DMA memory ordering docs; HardwareTimer naming/ARR=ticks−1/runtime resolution/PSU divisibility.

## 7. HARDWARE & TOOL FACTS
- Probe: J-Link `1366:0101:000000123456`; probe-rs 0.32.0 (`probe-rs` on PATH); J-Link talks RTT (no UART console on board). `probe-rs list`, `probe-rs info --protocol swd --verbose` (note: `info` IGNORES --chip; chip auto-detect may fail even when target healthy). `probe-rs read --protocol swd --chip <spec> b32 <addr> <words>` works with spec.
- Board currently attached (last checked 20:22–20:38, 2026-12-22): Cortex-M4 DPv1, DBGMCU_IDCODE@0xE0042000=0x10076413 → DEV_ID 0x413 REV 0x1007; Flash size@0x1FFF7A22=0x0400=1024KiB ⇒ like STM32F405RG class (hw.sh --chip f405 uses probe chip STM32F405RG). Earlier user said "插回407"; hw.sh --chip f407 uses STM32F407VE(512K) spec and also worked at 18:46; device registers at 20:22 clearly read 1MiB. Treat actual chip as F405RG-class unless user says otherwise; ask if unsure. RCC_CSR read 0x0E000000 (POR). Flash contains valid Kestrel image.
- hw.sh flags: `--chip f405|f407|h743` (default env KESTREL_CHIP or f407), `--selftest|--app|--neg <case>|--realtime`, `--speed <kHz>` SWD speed, `--timeout <s>` (selftest needs ≥120), `--log <path>`, `--under-reset`, `--release/--debug` etc (see script header). It builds via cargo, flashes with probe-rs download, verifies, resets, runs `probe-rs attach` capturing RTT into log; verdict by log lines "全部通过". On invocation end it auto-calls `scripts/status.sh --record` → appends results.jsonl using `git rev-parse --short HEAD` and rewrites STATUS AUTOGEN. Set `KESTREL_NO_RECORD=1` for non-official runs. Env `KESTREL_NO_RECORD` is read by run.sh too.
- If recording from a docs-only HEAD, post-process record: set commit to tested source commit d6e98bb and note HEAD docs-only; status.sh --check requires every numeric result & commit appear in STATUS.md.
- QEMU: `KESTREL_NO_RECORD=1 ./run.sh --check --selftest` (ARM debug, purity checks included) and `KESTREL_NO_RECORD=1 ./run.sh --arch riscv --selftest`. CAUTION: bare `./run.sh --check` (without --selftest) hung a qemu-system-arm process earlier; use the documented forms; if stuck `pkill -f "qemu-system-arm -M mps2-an386"`.
- Board timeline: originally F405 (current from 12-20), 18:46 evidence was taken after user said switched/plugged back F407, 20:22+ chip reads F405RG-like again. M2 never obtained a successful F405 `--app` run; F405 --app ran record exists only for old 8f1ec40 (M1.2). `--app` on final commit proven on F407 (18:49). F407/H743 boards were disconnected most of the time.

## 8. DOC MAP (repo)
- STATUS.md = single source of truth (§1 versions/commits, §2 stage, §3 QEMU ARM, §4 RISC-V, §5 F407 + §5.1 F405 tables, §6 H743, §8 completed modules incl. 9 M2 rows, §9 in-progress/M2 freeze boundary, §11 next goals, §12 round 51 full narrative; top AUTOGEN block refreshed by scripts/status.sh --write).
- docs/architecture/m2-01-hal-api-audit.md (Phase A audit baseline 08f2241 + §5 post-implementation backfill of facts differing from audit).
- docs/architecture/m2-hal-platform-design.md (DESIGN FINAL: §0 review M1–M11 closure table; §1 goals results; §2 files; §3 IRQ model; §4 timer/clock; §5 UART ; §6 SPI/I2C; §7 DMA + circular DMA assessment; §8 lifecycle/reclaim/concurrency; §9 actual API table; §10 verification; §11 order; §12 risks).
- docs/architecture/m2-07-platform-organization.md (family/chip/emulator duties; STM32H743 route; RISC-V no-armv7m::irq model; new-platform checklist from H743 miss).
- docs/architecture/m2-08-verification-system.md (record template; grading L0 compile/L1 QEMU/L2 real-chip internal self-reception-handshake-management/L3 real external peripheral — no L3 this round; evidence naming; results.jsonl fields + transient retention rule; reachability matrix; peripheral implementation list 4 columns; circular DMA assessment; deliverables 1–10 → files).
- docs/known-issues.md (KI-037 new; KI-031/034/036 fixed earlier; KI-035 archived QEMU flake).
- docs/hardware-validation.md §3.7 M2 evidence; docs/architecture/architecture-spec.md §8.1 M2 rules; docs/architecture.md top M2 note; docs/development-roadmap.md §8 row; CHANGELOG.md Unreleased M2 block; docs/context-checkpoint.md 第五十一轮 entry; KestrelOS_handover.md M2 section.
- Earlier phases: docs/architecture/m1-2-resource-audit.md, m1-2-ownership-design.md, architecture/current-architecture.md, architecture-spec.md, module-boundaries.md, resource-ownership.md, multicore-constraints.md.

## 9. OPEN ITEMS / NEXT OPTIONS (owner decides; nothing in progress at handoff)
1. Wait for external hardware then L3 verification: SPI flash/IMU/barometer/magnetometer, I2C slave, external UART, real EXTI signal, logic analyzer; wiring tests (e.g. PA7–PA6 SPI loopback, PA9–PA10 UART loopback were earlier NOT VERIFIED due to wiring doubts). Possible root-cause investigation for USART1 DMA TX TCIF not setting and SPI1 DMA TEIF Err(Bus) once hardware exists.
2. H743 real-machine retest of M2 capabilities especially install_in_isr (only compile evidence now); H743 board currently not attached; needs `cargo build` via hw.sh --chip h743 --selftest; no --app.
3. Split platform::stm32h7 family + hal::stm32h7 + boards/kestrel_h743 (big new design).
4. Driver layer / flight-controller features (PWM/DShot/RC/IMU) were paused by user.
5. Cleanup debt: warnings, rustfmt baseline, optional mock assertions for RingBuffer/reclaim.
6. User asked (answered) how to migrate DSH context: session store `~/.dsh/sessions/<encoded-cwd>/<session-id>/session.v4.jsonl.zstd` (this session was session-1cfea4b1-f999-4063-b666-786c00448cf9 under `--Users-wang-Documents-deepseek-harness-default-workspace--`, ~16MB), profile `~/.dsh/profiles/desktop` (provider jzai, model claude-opus-5, apiKeyEnv JZAI_API_KEY), credentials `~/.dsh/.credentials.yaml` (secret). DSH desktop version dsh-desktop-next 2.0.29-next; docs not shipped in asar. Recommended migration = clone repo (this file + STATUS + docs) as portable context; optionally copy session dir as snapshot with DSH closed.

## 10. WHAT HAPPENED IN THIS SESSION AFTER THE COMPACTED CHECKPOINT (chronological, for continuity)
- Resumed after context compaction at rc=1 evidence run: investigated; failure was m7.iwdg_reset_and_cause attach transient; retried same command → 57/57; deleted false FAIL line (later restored properly as transient record).
- Reported honestly to user: IWDG attach flake not code; real issues = peripheral DMA data plane broken/unknown, SPI internal loopback impossible on F405, I2C/EXTI unverified, H743 missing install_in_isr, reclaim limits, warnings.
- User approved route with priority: H743 install_in_isr MUST be fixed in code (not doc-only); keep failure records marked transient infrastructure failure linked to passing retry; fix misleading ds_ok placeholder; DMA peripheral data plane explicitly NOT VERIFIED; freeze M2 baseline; don't expand scope. User also said (typo) "接入437开发板" then clarified no 437, plugged back 407; later probe showed F405RG-like chip.
- Implemented H743 hook + removed ds_ok/dma_ok placeholders, strengthened NOT VERIFIED wording in DMA diag → committed d6e98bb after cargo check H743/F407.
- Evidence attempts: F405 at d6e98bb failed download (chip swapped), later discovered target is F405RG-class; F407 selftest 55/55 + app ran at d6e98bb succeeded; QEMU ARM 41/41 and RISC-V 32/32 rerun passed; F405 57/57 at 2a31b6c retained with transient record inserted before passing record (supersedes_transient_log).
- Wrote m2-hal-platform-design.md final, new m2-07, new m2-08, KI-037, audit §5 backfill, updated STATUS (many sections), CHANGELOG, roadmap, architecture.md, architecture-spec §8.1, hardware-validation §3.7, context-checkpoint round 51, handover, status --write; committed evidence f22bd1c, docs c66016d; pushed.
- User asked to read J-Link device: info at 19:21 first no target; retry succeeded: DPv1 ARM, DEV_ID 0x413, Flash 1MiB, RCC_CSR 0x0E000000, flash valid image.
- User asked rerun selftest: 19:34/20:22/20:35 attempts failed at probe-rs download due to SWD no-response (retried reset, --under-reset without success). User executed probe-rs info --chip STM32F405RG: WARN ignoring --chip; cannot attach when target unresponsive.
- 20:37 target responded; selftest at --chip f405 --speed 200 flashed; run1/2 hit KI-037 same IWDG-stage attach transients (all M2 eight had passed); preserved raw log; run2/2 57/57 passed 20:38. Normalized results.jsonl records to commit d6e98bb, kept FAIL(transient…) + 57/57 pair; updated STATUS §1/§5.1/§12, KI-037 second occurrence, m2-08; committed 49c0922 evidence, e8d403b docs; pushed; check 4x OK.
- User asked how to migrate context; answered with verified ~/.dsh layout and repo-based approach. Now user asked for compressed AI-readable context file (this file).

## 11. COMMANDS CHEATSHEET
```
export PATH="/usr/local/bin:$HOME/.cargo/bin:$PATH"
cd /Users/wang/projs/KestrelOS
git status --porcelain; git log --oneline -5; git ls-remote origin refs/heads/refactor/architecture-m1 refs/heads/main
./scripts/hw.sh --chip f405 --selftest --speed 200 --timeout 120 --log docs/evidence/<name>.log   # after confirm target: probe-rs read --protocol swd --chip STM32F405RG b32 0xE0042000 1 → e0042000: 10076413
./scripts/hw.sh --chip f405 --app --speed 200 --log docs/evidence/<name>.log
KESTREL_NO_RECORD=1 ./run.sh --check --selftest      # QEMU ARM: purity + 41 assertions
KESTREL_NO_RECORD=1 ./run.sh --arch riscv --selftest # QEMU RISC-V: 32
cargo +stable check --no-default-features --features platform-stm32h743,hal
./scripts/status.sh --write ; ./scripts/status.sh --check
git add … && git commit -q -m "…" ; git -c http.version=HTTP/1.1 push origin refactor/architecture-m1
```
Fingerprints of last frozen evidence: F405 57/57 log contains `cr2_16=0x0000 … ds_effective=false`, `m2_spi_dma_fact res=Err(Bus) flags=[8, 0, 3, 4] (data-plane NOT VERIFIED)`, `m2_dma_dataplane (peripheral TX/RX data-plane NOT VERIFIED, diagnostic only, not asserted) … observed_data_ok=false`, `iwdg boot=after_reset cause=IndependentWatchdog … ok=true`.
END OF HANDOFF.
