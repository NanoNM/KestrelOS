//! RISC-V RV32IMAC 固件入口（QEMU `virt`，`-bios none -kernel`）。
//!
//! 启动代码与仓库根 `src/bin/riscv.rs` 的最小版本一致：设引导栈 → 清 `.bss` → 进 Rust →
//! 交给装配 crate 的 [`osal_conformance::run`]。`_stack_top`/`__sbss`/`__ebss` 由仓库根的
//! `link-riscv32.x` 提供。
#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".section .text._start, \"ax\"",
    ".globl _start",
    ".p2align 2",
    "_start:",
    // 引导栈（链接脚本在 .bss 之后留了 16 KiB）
    "lla sp, _stack_top",
    // 清零 [__sbss, __ebss)；地址比较必须用无符号版本
    "lla t0, __sbss",
    "lla t1, __ebss",
    "2:",
    "bgeu t0, t1, 3f",
    "sw zero, 0(t0)",
    "addi t0, t0, 4",
    "j 2b",
    "3:",
    "call rust_main",
    // 兜底：run 永不返回
    "4:",
    "wfi",
    "j 4b",
);

/// `_start` 的 `call rust_main` 目标。
#[unsafe(no_mangle)]
extern "C" fn rust_main() -> ! {
    osal_conformance::run()
}
