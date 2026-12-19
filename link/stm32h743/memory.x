/* STM32H743IIT6 (Cortex-M7) 的链接布局（实机）。
 *
 * FLASH：0x0800_0000，1024 KB（probe-rs 读 FLASH_SIZE 寄存器 0x1FF1E880 = 0x400）。
 * RAM  ：AXI SRAM 0x2400_0000，512 KB。
 *   为什么不是 DTCM（0x2000_0000, 128 KB）：自测固件有 18 个静态任务栈 + 6 块应用栈池
 *   （每块 4 KiB）≈ 100 KiB，加上其它静态量会逼近 DTCM 上限；AXI SRAM 512 KiB 余量充足，
 *   且 CPU 可直接访问（无需外设时钟使能）。DTCM 留给将来放关键数据/栈。
 */
MEMORY
{
    FLASH : ORIGIN = 0x08000000, LENGTH = 1024K
    RAM   : ORIGIN = 0x24000000, LENGTH = 512K
}

_stack_start = ORIGIN(RAM) + LENGTH(RAM);
