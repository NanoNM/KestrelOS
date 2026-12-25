#!/usr/bin/env bash
# ARCH-PORT-001 离线验证脚本（无硬件；编译/静态检查 + QEMU ARM 自测）
set -u
cd "C:/Users/wfpri/Documents/projects/DSH-kestrelOS" || exit 1
export http_proxy= https_proxy= HTTP_PROXY= HTTPS_PROXY=
export PATH="/c/Users/wfpri/.cargo/bin:$PATH"

echo "== [0] 版本与工作区 =="
git rev-parse --abbrev-ref HEAD
git rev-parse HEAD
git log --oneline -3
git status --short

echo
echo "== [1] 功能组合编译检查（cargo +stable check，无硬件）=="
run_check() {
  local name="$1"; shift
  local features="$1"; shift
  echo "---- $name"
  echo "cargo +stable check --no-default-features --features $features"
  cargo +stable check --no-default-features --features "$features" >/tmp/port001_out.txt 2>&1
  local rc=$?
  echo "exit=$rc"
  if [ "$rc" -eq 0 ]; then
    grep -E "^    Finished" /tmp/port001_out.txt | tail -1
  else
    grep -E "^error" /tmp/port001_out.txt | head -5
  fi
}

run_check "F405 selftest" "platform-stm32f405,hal,board-kestrel-f405,selftest"
run_check "F407 selftest" "platform-stm32f407,hal,board-kestrel-f405,selftest"
run_check "F405 app" "platform-stm32f405,hal,board-kestrel-f405,app"
run_check "F405 iwdg-negative" "platform-stm32f405,hal,board-kestrel-f405,iwdg-negative"
run_check "H743 selftest (hal 打开)" "platform-stm32h743,hal,selftest"
run_check "H743 realtime" "platform-stm32h743,hal,realtime"
run_check "QEMU ARM selftest" "arch-armv7m,platform-qemu-mps2-an386,hal,board-qemu-mock,selftest"
run_check "QEMU RISC-V selftest（仅编译，不跑）" "arch-riscv32,platform-qemu-virt-riscv32,selftest"
run_check "QEMU RISC-V app（仅编译）" "arch-riscv32,platform-qemu-virt-riscv32,hal,board-qemu-mock,app"

echo
echo "== [2] 非法 feature 组合必须被 compile_error! 拒绝 =="
run_check "期望失败: platform-stm32f405 + board-qemu-mock" "platform-stm32f405,hal,board-qemu-mock,selftest"
run_check "期望失败: platform-stm32f405 + platform-stm32h743" "platform-stm32f405,platform-stm32h743,hal,selftest"
run_check "期望失败: app 无 Board" "platform-stm32f405,hal,app"
run_check "期望失败: 两个 Board 同时" "arch-armv7m,platform-qemu-mps2-an386,hal,board-kestrel-f405,board-qemu-mock,app"

echo
echo "== [3] 分层纯度检查 + QEMU ARM 自测（./run.sh --check --selftest；KESTREL_NO_RECORD=1）=="
KESTREL_NO_RECORD=1 ./run.sh --check --selftest 2>&1 | tee /tmp/port001_selftest.txt | grep -E "^(OK:|!!)|自测结果|自测结论|== " 
echo "selftest_rc=${PIPESTATUS[0]}"

echo
echo "== [4] 文档/证据一致性门禁 =="
./scripts/status.sh --check
