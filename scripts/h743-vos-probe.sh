#!/usr/bin/env bash
# RT-02.7 排查：使能 SYSCFG 时钟后测试 SYSCFG_PWRCR.ODEN 与 VOS 编码。
set -uo pipefail
P="probe-rs"; CHIP="STM32H743ZI"
rd() { $P read --chip "$CHIP" --protocol swd b32 "$1" 1 2>&1 | tail -1 | awk '{print $2}'; }
wr() { $P write --chip "$CHIP" --protocol swd b32 "$1" "$2" >/dev/null 2>&1; }

$P reset --chip "$CHIP" --protocol swd >/dev/null 2>&1; sleep 0.3
echo "reset: d3cr=$(rd 0x58024818) apb4enr=$(rd 0x580244E4) pwrcr=$(rd 0x5800042C)"
# 使能 SYSCFG 时钟（RCC_APB4ENR bit0 = SYSCFGEN）
wr 0x580244E4 0x00000001; sleep 0.1
echo "SYSCFGEN=1: apb4enr=$(rd 0x580244E4) pwrcr=$(rd 0x5800042C)"

# 试 ODEN=1（bit0）+ VOS=0b10 / 0b11
wr 0x5800042C 0x00000001; sleep 0.1
echo "ODEN=1: pwrcr=$(rd 0x5800042C)"

for v in 0x00008000 0x0000C000; do
  wr 0x58024818 "$v"; sleep 0.3
  echo "after VOS=$v: d3cr=$(rd 0x58024818) csr1=$(rd 0x58024804)"
done

echo "== try without ODEN =="
wr 0x5800042C 0x00000000; sleep 0.1
for v in 0x00008000 0x0000C000; do
  wr 0x58024818 "$v"; sleep 0.3
  echo "after VOS=$v (ODEN=0): d3cr=$(rd 0x58024818) csr1=$(rd 0x58024804)"
done
$P reset --chip "$CHIP" --protocol swd >/dev/null 2>&1
