//! 装配 crate 的链接脚本准备（与仓库根 `build.rs` 同一套做法）：
//!
//! - cortex-m-rt 的 `link.x` 会 `INCLUDE memory.x`：从仓库根的 `link/qemu_mps2_an386/`
//!   复制到 `OUT_DIR`（不放在本 crate 根目录，避免覆盖率/覆盖搜索路径问题）；
//! - 生成空的 `device.x`（仓库不使用 svd2rust 器件 crate，中断向量由内核的 `__INTERRUPTS`
//!   提供）；
//! - 把 `OUT_DIR`（memory.x / device.x）与仓库根（`link-riscv32.x`）加入链接搜索路径。
use std::env;
use std::path::Path;

fn main() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set");
    let repo_root = Path::new(&manifest_dir)
        .join("..")
        .join("..")
        .join("..");
    let repo_root = repo_root
        .canonicalize()
        .unwrap_or_else(|e| panic!("canonicalize repo root: {e}"));
    let out_dir = env::var("OUT_DIR").expect("OUT_DIR not set");

    let mem_src = repo_root.join("link/qemu_mps2_an386/memory.x");
    let mem_dst = Path::new(&out_dir).join("memory.x");
    std::fs::copy(&mem_src, &mem_dst)
        .unwrap_or_else(|e| panic!("copy {} -> {}: {e}", mem_src.display(), mem_dst.display()));

    let device_x = Path::new(&out_dir).join("device.x");
    std::fs::write(
        &device_x,
        "/* KestrelOS osal-conformance: 空的 device.x；中断向量由内核 __INTERRUPTS 提供。 */\n",
    )
    .unwrap_or_else(|e| panic!("write {}: {e}", device_x.display()));

    println!("cargo:rustc-link-search={out_dir}");
    println!("cargo:rustc-link-search={}", repo_root.display());
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", mem_src.display());
}
