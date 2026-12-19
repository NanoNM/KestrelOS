/* Kestrel RTOS —— RISC-V RV32（QEMU virt）链接脚本。
 *
 * 用法：rust-lld 以 -Tlink-riscv32.x 读入（见 .cargo/config.toml 的
 * [target.riscv32imac-unknown-none-elf] 段）。不依赖任何第三方运行时：
 * 入口 _start 在 src/bin/riscv.rs 的 global_asm! 里，清 .bss、设栈指针
 * 也由它完成，所以这里不需要 .data 的加载地址/拷贝逻辑（镜像由 QEMU 直接
 * 装进 RAM，.data 初值就在其运行地址上）。
 *
 * 内存布局（只有一个区，读写执行都在 RAM 里）：
 *
 *   0x8000_0000  ┌──────────────────────────────┐
 *                │ .text（含 _start、陷阱入口）  │  可执行
 *                ├──────────────────────────────┤
 *                │ .rodata                      │  只读（其实在 RAM 中，未做保护）
 *                ├──────────────────────────────┤
 *                │ .data / .sdata / .got        │  已初始化数据
 *                ├──────────────────────────────┤
 *                │ .bss / .sbss / COMMON        │  零初始化：静态任务栈、内核状态
 *                │   __sbss ──────────── __ebss │  ← _start 清这一段
 *                ├──────────────────────────────┤
 *                │ 引导栈 16 KiB                │  _stack_bottom … _stack_top（__ebss 之上）
 *                │   _stack_top  ← 初始 sp      │
 *                ├──────────────────────────────┤
 *                │ （空闲 RAM 至 0x8100_0000）   │
 *                └──────────────────────────────┘
 *
 * 注意 .bss 的 NOLOAD：它不占镜像体积，由 _start 用 __sbss/__ebss 清零。
 * 引导栈放在 __ebss 之后，所以清 .bss 的循环不会去清栈（栈本来也不需要清）。
 */

OUTPUT_ARCH(riscv)
ENTRY(_start)

MEMORY
{
    /* QEMU virt 的 DRAM 从 0x8000_0000 开始（默认 128 MiB）；我们只用 16 MiB。 */
    RAM (rwx) : ORIGIN = 0x80000000, LENGTH = 16M
}

SECTIONS
{
    /* ---- 代码 ----
     * 启动代码 .text._start 必须排在镜像最前面：QEMU `-bios none -kernel`
     * 把 ELF 的加载段装进 RAM 后，从 0x8000_0000（= 本段起点）开始执行。
     * KEEP 防止 --gc-sections 把它丢掉（虽然 ENTRY 已经能保住 _start）。
     */
    .text : ALIGN(4)
    {
        KEEP(*(.text._start))
        *(.text .text.*)
        *(.text.unlikely .text.unlikely.*)
        . = ALIGN(4);
    } > RAM

    /* ---- 只读数据 ----
     * Rust 的只读静态量可能在 .rodata 或 .srodata（小数据）。.eh_frame 等
     * 非分配段由链接器按默认规则处理，不占 RAM。.riscv.attributes 也是非分配段。
     */
    .rodata : ALIGN(4)
    {
        *(.rodata .rodata.*)
        *(.srodata .srodata.*)
        *(.rodata.cst*)
        . = ALIGN(4);
    } > RAM

    /* ---- 已初始化数据 ----
     * 含 .sdata（小数据）与 .got（静态重定位模型下通常为空）。因为镜像由
     * QEMU 载入 RAM 的最终地址，.data 不需要从 ROM 拷贝。
     */
    .data : ALIGN(4)
    {
        *(.data .data.*)
        *(.sdata .sdata.*)
        *(.data.rel.ro .data.rel.ro.*)
        *(.got .got.*)
        . = ALIGN(4);
    } > RAM

    /* ---- 零初始化数据 ----
     * 静态任务栈（TaskStack 内部的 [u32; N]）、内核的任务表/队列等都在这里。
     * 对齐取 16：TaskStack 要求 16 字节对齐（RISC-V psABI 的栈对齐），
     * 让 .bss 起点对齐到 16 之后，链接器对每个 #[repr(align(16))] 的静态量
     * 仍会按各自的 align 再对齐（输入段的 sh_addralign 生效），这里只是让起点
     * 也整齐。COMMON 也要收（Rust 通常不用 common，但 C 风格符号可能有）。
     */
    .bss (NOLOAD) : ALIGN(16)
    {
        __sbss = .;
        *(.sbss .sbss.*)
        *(.bss .bss.*)
        *(.bss.unlikely)
        *(COMMON)
        . = ALIGN(16);
        __ebss = .;
    } > RAM

    /* ---- 引导栈（M 模式启动栈）----
     * 从 _start 设置 sp = _stack_top 起，到第一个任务被 mret 进入之前，所有
     * 代码（含引导期间的定时器陷阱处理）都运行在这叠栈上。16 KiB 远大于启动
     * 路径的最坏深度（格式化打印 256 字节缓冲 + 一张 144 字节陷阱帧 + 调度器）。
     * 它不在 .bss 范围内，因此不会被清零循环碰到。
     */
    .boot_stack (NOLOAD) : ALIGN(16)
    {
        _stack_bottom = .;
        . += 16K;
        . = ALIGN(16);
        _stack_top = .;
    } > RAM

    /* 链接期核对：镜像（含引导栈）必须装得进所声明的 RAM 区。 */
    ASSERT(_stack_top <= ORIGIN(RAM) + LENGTH(RAM), "KestrelOS: RAM 溢出（.bss + 引导栈超过 16 MiB）")
    ASSERT(__ebss <= _stack_bottom, "KestrelOS: .bss 与引导栈重叠")

    /DISCARD/ : { *(.eh_frame) *(.eh_frame_hdr) *(.note.GNU-stack) }
}
