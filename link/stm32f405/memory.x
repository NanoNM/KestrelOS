/* STM32F405（Cortex-M4F）的链接布局（实机）—— 与 F407 相同，仅 Flash 容量为 1024 KiB（STM32F405xG 档）。
 *
 * FLASH：0x0800_0000，1024 KB（STM32F405xG 档；F405 与 F407 同属 DEV_ID 0x413 家族，SRAM/CCM 布局相同）。
 * RAM  ：SRAM1+SRAM2 连续 128 KB（0x2000_0000..0x2002_0000），放 .data / .bss / 任务栈。
 * CCM  ：CCM 数据 RAM 64 KB（0x1000_0000..0x1001_0000，仅 CPU 可访问），用作启动栈（MSP）。
 *
 * 为什么把启动栈放到 CCM：
 *   自测固件有 18 个静态任务栈 + 6 块应用栈池（每块 4 KiB）+ RTT 环形缓冲，
 *   .bss 已约 129 KB，几乎占满 128 KB SRAM。若再让 MSP 从 SRAM 顶端向下长，
 *   只剩不到 2 KB 余量，初始化阶段的格式化打印就可能压栈越界。
 *   F407 的 CCM 只能被 CPU 访问（DMA 不行），拿来放栈正合适：内核的 cortex-m-rt
 *   `link.x` 用 `_stack_start` 填向量表第一个字作为初始 MSP，这里把它指到 CCM 顶端，
 *   并把 `_stack_end` 设为 CCM 底端（仅用于 link.x 的 `_stack_start >= _stack_end` 断言）。
 *   注意：CCM 里**不放**任何静态变量；RTT 缓冲、任务栈仍在 SRAM（调试器/DMA 可访问）。
 */
MEMORY
{
    FLASH : ORIGIN = 0x08000000, LENGTH = 1024K
    RAM   : ORIGIN = 0x20000000, LENGTH = 128K
    CCM   : ORIGIN = 0x10000000, LENGTH = 64K
}

/* CCM 里的 `.ccmram` 段：目前只放 SEGGER RTT 的上行环形缓冲（16 KiB，M3-3 起）。
 * 该段是 NOLOAD：上电不初始化（环形缓冲的初值无关紧要，WrOff/RdOff 由控制块给出 0）。
 * 这样把 8 KiB 从 SRAM 挪到 CCM，自测固件的 .bss 才装得进 128 KiB SRAM。
 * 注意：CCM 不能被 DMA 访问；RTT 缓冲由 CPU 写、调试器经 SWD 读（已实测可读写）。 */
SECTIONS
{
    .ccmram (NOLOAD) :
    {
        *(.ccmram .ccmram.*)
    } > CCM
}

_stack_start = ORIGIN(CCM) + LENGTH(CCM);
_stack_end = ORIGIN(CCM);
