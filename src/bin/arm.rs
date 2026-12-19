//! Cortex-M4 固件入口（QEMU `mps2-an386`）。
//!
//! 这个文件**只做一件事**：让 `cortex-m-rt` 的复位序列把 CPU 带到 Rust 里，
//! 然后把控制权交给与架构无关的 [`kestrel::runtime::boot`]。所有调度、IPC、
//! 自测/演示逻辑都在库里 —— 所以同一套逻辑可以直接在 RISC-V 入口上复用。

#![no_std]
#![no_main]

use cortex_m_rt::entry;

#[entry]
fn main() -> ! {
    // `negative` feature：负向测试固件（`./run.sh --neg <case>`），行为见 src/negative.rs。
    #[cfg(feature = "negative")]
    {
        kestrel::negative::start()
    }
    #[cfg(not(feature = "negative"))]
    {
        kestrel::runtime::boot()
    }
}
