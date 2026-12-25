use std::env;

fn main() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR")
        .expect("CARGO_MANIFEST_DIR not set");

    let family_only = env::var("CARGO_FEATURE_PLATFORM_STM32F4").is_ok()
        && env::var("CARGO_FEATURE_PLATFORM_STM32F405").is_err()
        && env::var("CARGO_FEATURE_PLATFORM_STM32F407").is_err();
    if family_only {
        panic!(
            "`platform-stm32f4` 是 STM32F4 家族 feature，不能单独构建固件；请选 `platform-stm32f405` 或 `platform-stm32f407`"
        );
    }

    // 链接脚本（cortex-m-rt 的 link.x 会 `INCLUDE memory.x`）。
    //
    // 每个平台一份 memory.x，放在 `link/<platform>/memory.x`：
    //   - `link/qemu_mps2_an386/memory.x`：QEMU，Flash 0x0000_0000 / RAM 4 MiB；
    //   - `link/stm32h743/memory.x`：实机，Flash 0x0800_0000 1024 KiB / AXI SRAM 0x2400_0000 512 KiB；
    //   - `link/stm32f407/memory.x`：实机，Flash 0x0800_0000 512 KiB / SRAM 0x2000_0000 128 KiB / CCM 64 KiB（启动栈）；
    //   - `link/stm32f405/memory.x`：实机，Flash 0x0800_0000 1024 KiB / SRAM 128 KiB / CCM 64 KiB（其余同 F407）。
    //
    // 关键：**不能**把 memory.x 留在工程根目录 —— 实测 rust-lld 解析 `INCLUDE memory.x`
    // 时先看当前目录，根目录的 QEMU 版本会盖过 `-L` 里指定的实机版本（症状：H743 镜像
    // 被链接到 0x0000_0000、栈顶 0x2040_0000）。所以这里把选中的那份复制到 OUT_DIR，
    // 并把 OUT_DIR 作为唯一提供 `memory.x` 的搜索路径。
    let (platform, mem_file) = if env::var("CARGO_FEATURE_PLATFORM_STM32H743").is_ok() {
        ("stm32h743", "link/stm32h743/memory.x")
    } else if env::var("CARGO_FEATURE_PLATFORM_STM32F407").is_ok() {
        ("stm32f407", "link/stm32f407/memory.x")
    } else if env::var("CARGO_FEATURE_PLATFORM_STM32F405").is_ok() {
        ("stm32f405", "link/stm32f405/memory.x")
    } else if env::var("CARGO_FEATURE_PLATFORM_QEMU_VIRT_RISCV32").is_ok() {
        // RISC-V 用自有链接脚本 link-riscv32.x（-T 指定），不会 INCLUDE memory.x；
        // 这里仍指向 QEMU 的 memory.x 只为保持路径逻辑统一（不会被用到）。
        ("qemu_mps2_an386", "link/qemu_mps2_an386/memory.x")
    } else {
        ("qemu_mps2_an386", "link/qemu_mps2_an386/memory.x")
    };
    let _ = platform;
    let out_dir = env::var("OUT_DIR").expect("OUT_DIR not set");
    let src = std::path::Path::new(&manifest_dir).join(mem_file);
    let dst = std::path::Path::new(&out_dir).join("memory.x");
    std::fs::copy(&src, &dst)
        .unwrap_or_else(|e| panic!("copy {} -> {}: {e}", src.display(), dst.display()));
    // M2-05：`cortex-m-rt` 的 `device` feature 让 link.x 追加 `INCLUDE device.x`（原本由
    // svd2rust 生成的器件 crate 提供）。KestrelOS 不用器件 crate；中断向量区由
    // `src/arch/armv7m/irq.rs` 的 `__INTERRUPTS` 直接提供，因此这里生成一个空的 device.x
    // 满足链接脚本的 INCLUDE（无任何器件符号定义）。
    let device_x = std::path::Path::new(&out_dir).join("device.x");
    std::fs::write(
        &device_x,
        "/* KestrelOS: 由 build.rs 生成；本仓库不使用 svd2rust 器件 crate，\n   \n   外部中断向量由 src/arch/armv7m/irq.rs 的 __INTERRUPTS 提供。 */\n",
    )
    .unwrap_or_else(|e| panic!("write {}: {e}", device_x.display()));
    println!("cargo:rustc-link-search={out_dir}");
    println!("cargo:rustc-link-search={manifest_dir}");
    println!("cargo:rerun-if-changed={mem_file}");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=link-riscv32.x");
}
