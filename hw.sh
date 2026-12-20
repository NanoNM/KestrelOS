#!/usr/bin/env bash
# 兼容垫片：真正的实机脚本已移到 scripts/hw.sh（SSOT 文档整理，2026-12-20）。
# 用法与旧版完全一致，例如：./hw.sh --selftest --speed 1000
set -euo pipefail
exec "$(dirname "$0")/scripts/hw.sh" "$@"
