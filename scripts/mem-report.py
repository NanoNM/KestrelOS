#!/usr/bin/env python3
"""M1-5 内存占用报告：读 ELF32 段表，按内存区域汇总「已用 / 容量 / 占比」。

用法（在仓库根目录）：
    python scripts/mem-report.py <elf> [--label 名称]

区域表按平台写在下面的 REGIONS 里；未落入任何已知区域的段会在输出里标 "其它"。
不依赖 llvm-size / arm-none-eabi-size（本机没有这些工具）。
只读 ELF 头与段表，不加载代码。
"""
import struct
import sys

# (区域名, 起始地址, 容量字节)
REGIONS = [
    ("FLASH(H743 1024K)", 0x08000000, 1024 * 1024),
    ("AXI_SRAM(H743 512K)", 0x24000000, 512 * 1024),
    ("SRAM@0x20000000(128K: H743=DTCM / F4=SRAM)", 0x20000000, 128 * 1024),
    ("CCM@0x10000000(F4 64K)", 0x10000000, 64 * 1024),
]


def elf_sections(path):
    with open(path, "rb") as f:
        data = f.read()
    if data[:4] != b"\x7fELF":
        raise SystemExit("not an ELF: %s" % path)
    is64 = data[4] == 2
    endian = "<" if data[5] == 1 else ">"
    if is64:
        e_shoff = struct.unpack_from(endian + "Q", data, 0x28)[0]
        e_shentsize, e_shnum, e_shstrndx = struct.unpack_from(endian + "HHH", data, 0x3A)
    else:
        e_shoff = struct.unpack_from(endian + "I", data, 0x20)[0]
        e_shentsize, e_shnum, e_shstrndx = struct.unpack_from(endian + "HHH", data, 0x2E)
    sections = []
    for i in range(e_shnum):
        off = e_shoff + i * e_shentsize
        if is64:
            (name, _type, _flags, addr, offset, size) = struct.unpack_from(
                endian + "IIQQQQ", data, off
            )[:6]
        else:
            (name, _type, _flags, addr, offset, size) = struct.unpack_from(
                endian + "IIIIII", data, off
            )[:6]
        sections.append((name, addr, size, offset))
    # 段名表
    shstr_off = sections[e_shstrndx][3]
    named = []
    for name_off, addr, size, offset in sections:
        end = data.index(b"\0", shstr_off + name_off)
        nm = data[shstr_off + name_off : end].decode("ascii", "replace")
        named.append((nm, addr, size, offset))
    return named


def main():
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    path = sys.argv[1]
    label = sys.argv[3] if len(sys.argv) > 3 and sys.argv[2] == "--label" else path
    secs = elf_sections(path)
    print("== M1-5 内存占用报告：%s ==" % label)
    print("%-22s %10s %10s %8s %8s" % ("段", "开始", "大小", "已用", "占比"))
    used = {}
    other = []
    for nm, addr, size, _off in secs:
        if size == 0:
            continue
        placed = False
        for rname, base, cap in REGIONS:
            if base <= addr < base + cap:
                used[rname] = used.get(rname, 0) + size
                placed = True
                break
        if not placed:
            other.append((nm, addr, size))
        print("%-22s %#010x %10d" % (nm, addr, size))
    print("\n-- 按区域汇总 --")
    for rname, base, cap in REGIONS:
        if rname in used:
            u = used[rname]
            print("%-22s base=%#010x cap=%7d used=%7d (%5.1f%%)" % (rname, base, cap, u, 100.0 * u / cap))
    if other:
        print("\n-- 未落入已知区域 --")
        for nm, addr, size in other:
            print("%-22s %#010x %10d" % (nm, addr, size))


if __name__ == "__main__":
    main()
