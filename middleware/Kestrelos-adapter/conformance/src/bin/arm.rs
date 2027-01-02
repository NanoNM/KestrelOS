//! Cortex-M4 固件入口（QEMU `mps2-an386`）：把 CPU 带到 Rust 后交给装配 crate 的
//! [`osal_conformance::run`]。
#![no_std]
#![no_main]

use cortex_m_rt::entry;

#[entry]
fn main() -> ! {
    osal_conformance::run()
}
