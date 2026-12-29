#!/usr/bin/env bash
# RT-02 测量脚本：构建 H743 + m1-selftest + rt-profile，烧录并抽取分段剖析。
# 用法：./scripts/rt02-measure.sh <标签> [超时秒数] [额外 feature（逗号分隔）]
#   例：./scripts/rt02-measure.sh p0-4b 120
#       ./scripts/rt02-measure.sh fastfetch 120 h743-fast-fetch
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1
TAG="${1:?需要标签，例如 p0-1}"
TIMEOUT="${2:-120}"
EXTRA="${3:-}"
LOG="/tmp/rt02-${TAG}.log"
# 说明：`h743-clk64` 用于在板级 `CLOCK` 被改成 400 MHz 时仍按 64 MHz 基线测量；64 MHz 的
# Flash 取指参数（`FLASH_ACR` LATENCY/WRHIGHFREQ/PRFTEN）现在由平台 init 自动按实际频率设置，
# 不再需要额外 feature（A/B 用过的 `h743-flash-tune` 已并入平台代码）。
FEATURES="platform-stm32h743,hal,board-xh-h743,selftest,m1-selftest,rt-profile,h743-clk64"
if [ -n "$EXTRA" ]; then FEATURES="$FEATURES,$EXTRA"; fi

export http_proxy='' https_proxy=''
cargo build --release --no-default-features --features "$FEATURES" \
  2>&1 | grep -E '^(error|warning: unused)' | head -20
if [ ! -f target/thumbv7em-none-eabihf/release/KestrelOS ]; then
  echo "构建失败：没有 ELF" >&2
  exit 1
fi
echo "=== features: $FEATURES ==="
KESTREL_NO_RECORD=1 ./scripts/hw.sh --chip h743 --selftest --no-build \
  --timeout "$TIMEOUT" --log "$LOG" 2>&1 | tail -3
echo "=== 分段剖析（cycles @64MHz，1us=64cycles） ==="
grep -E 'rt02-prof\] (env|env2|window|stack|tick_|sched_|ctx_|critical_|timer_scan|idle_|op_)' "$LOG"
grep -E 'm1-rt\]' "$LOG"
grep -E 'tick_load' "$LOG"
grep -E '自测结果|\[失败\]' "$LOG"
