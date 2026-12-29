#!/usr/bin/env bash
# 读 H743 的时钟相关寄存器（RT-02.7 排查用）。
# 用法：./scripts/h743-regs.sh [地址1 地址2 ...]
set -uo pipefail
ADDRS=("$@")
if [ ${#ADDRS[@]} -eq 0 ]; then
  ADDRS=(0x58024818 0x58024804 0x58024800 0x52002000 0x58024400)
fi
for a in "${ADDRS[@]}"; do
  printf '%s = ' "$a"
  probe-rs read --chip STM32H743ZI --protocol swd b32 "$a" 1 2>&1 | tail -1
done
