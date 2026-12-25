#!/usr/bin/env bash
# KestrelOS 实机脚本：编译 → 烧录（probe-rs download）→ 校验 → 复位 → 抓 RTT 日志 → 判定结果。
#
# 适用：STM32F407（默认）与 STM32H743，SEGGER J-Link + probe-rs（0.32.0 实测）。
# 与 ./run.sh 的关系：run.sh 管 QEMU（ARM/RISC-V），hw.sh 管真实芯片。
# 位置：本文件是实机逻辑（scripts/hw.sh）；仓库根目录的 hw.sh 是兼容垫片（等价调用）。
# 结果数字不写死：当前基线只看 STATUS.md。
#
# 用法：
#   ./scripts/hw.sh                        # 默认：F407 + release 演示固件，烧录复位后抓 3 s RTT 日志
#   ./scripts/hw.sh --app                  # 构建并烧录用户应用固件（user/ 目录），抓 3 s RTT 日志
#   ./scripts/hw.sh --selftest             # 构建并烧录 release 自测固件，等结论行并判定通过/失败（脚本不写死数字；当前结果只看 STATUS.md）
#   ./scripts/hw.sh --realtime             # 构建并烧录实时性探针（realtime feature），等探针跑完并打印 [RT] 行
#   ./scripts/hw.sh --neg usage-fault      # 构建并烧录负向测试固件（需恰好一个用例名），期望 FAIL-FAST 后停机
#   ./scripts/hw.sh --iwdg-neg             # 构建并烧录 IWDG 负向测试固件（破坏性：停喂→真实 IWDG 复位→复位后校验）；判定 PASS/FAIL/INCONCLUSIVE
#   ./scripts/hw.sh --chip h743 --app      # 换 STM32H743（--chip f405|f407|h743）
#   ./scripts/hw.sh --debug --app          # 用 debug 构建（默认 release；debug 自测在实机上会停住，见 KI-031）
#   ./scripts/hw.sh --timeout 5 --app      # 抓 RTT 的秒数（selftest/realtime 默认等到结论/完成，最多 15 s）
#   ./scripts/hw.sh --log f407-app.log     # 同时把 RTT 日志另存到文件
#   ./scripts/hw.sh --uart-loopback        # 声明 USART1 的 PA9-PA10 已外部短接 → 加 feature uart-loopback-wired（自收断言）
#   ./scripts/hw.sh --spi-loopback         # 声明 SPI1 的 PA7-PA6 已外部短接 → 加 feature spi-loopback-wired（自收断言）
#   ./scripts/hw.sh --verify               # 烧录后再跑一次 probe-rs verify
#   ./scripts/hw.sh --build-only           # 只编译，不烧录
#   ./scripts/hw.sh --no-build             # 跳过编译，直接烧录已有固件
#   ./scripts/hw.sh --speed 1000           # 指定 SWD 速度（kHz，默认 probe-rs 自动）
#   ./scripts/hw.sh --under-reset          # 探测/烧录时加 --connect-under-reset（目标睡眠或 DAP 粘滞错误后恢复用）
#   ./scripts/hw.sh --help
#
# 说明：
# - 芯片名：F405 用 STM32F405RG（DEV_ID 0x413、1024 KiB Flash）；F407 用 STM32F407VE（512 KiB）；H743 用 STM32H743ZI。
# - 默认 chip 仍是 f407；当前接入的板子是 F405 时请显式给 --chip f405。
# - F407 运行中 `probe-rs read` 常返回垃圾值（halt 后才准），所以本脚本不读寄存器，只用 RTT 日志判定。
# - 实机没有退出码：selftest 的通过/失败由日志里的「自测结论」行判定，脚本据此返回成功/失败码。
# - 每次判定后自动调用 scripts/status.sh --record 追加一条机器记录到 docs/evidence/results.jsonl（设 KESTREL_NO_RECORD=1 可关闭）。
# - 抓日志时 probe-rs attach 会占住探针；脚本结束会结束 attach 进程。
# - KI-037（取证侧规避）：selftest 模式下一次 attach 没拿到结论行（芯片自复位瞬间丢会话
#   `Firmware exited unexpectedly: Exception`，或 RTT 会话停摆/输出被丢弃）时立即重连，
#   最多 3 次尝试。每次尝试的输出按
#   `===== probe-rs attach 尝试 N/M（selftest）=====` 分段保存在同一日志里；判定口径不变
#   （仍只认「自测结论：全部通过」且无失败行；固件真挂死时重连同样拿不到结论）。

set -u
cd "$(dirname "$0")/.."

CHIP=${KESTREL_CHIP:-f407}
MODE=demo
NEG_CASE=""
PROFILE=release
DO_BUILD=1
VERIFY=0
TIMEOUT=""
TIMEOUT_SET=0
LOG_FILE=""
SPEED=""
UNDER_RESET=0
SPI_LOOPBACK=0
UART_LOOPBACK=0

usage() { awk 'NR>=2 { if ($0 !~ /^#/) exit; print }' "$0"; }

while [[ $# -gt 0 ]]; do
    case "$1" in
        --chip)
            case "${2:-}" in
                f405|stm32f405) CHIP=f405 ;;
                f407|stm32f407) CHIP=f407 ;;
                h743|stm32h743) CHIP=h743 ;;
                *) echo "--chip 只支持 f405、f407 或 h743" >&2; exit 2 ;;
            esac
            shift ;;
        --app)      MODE=app ;;
        --selftest) MODE=selftest ;;
        --realtime) MODE=realtime ;;
        --neg)
            case "${2:-}" in
                recursive|unlock-not-owner|mpu-guard|unpriv|stack-overflow|usage-fault) NEG_CASE="$2"; MODE=neg ;;
                *) echo "--neg 只支持 recursive、unlock-not-owner、mpu-guard、unpriv、stack-overflow 或 usage-fault" >&2; exit 2 ;;
            esac
            shift ;;
        --demo)     MODE=demo ;;
        --iwdg-neg) MODE=iwdg-neg ;;
        --release)  PROFILE=release ;;
        --debug)    PROFILE=debug ;;
        --no-build) DO_BUILD=0 ;;
        --build-only) DO_BUILD=1; MODE_BUILD_ONLY=1 ;;
        --verify)   VERIFY=1 ;;
        --spi-loopback) SPI_LOOPBACK=1 ;;
        --uart-loopback) UART_LOOPBACK=1 ;;
        --timeout)  TIMEOUT="${2:?--timeout 需要一个秒数}"; TIMEOUT_SET=1; shift ;;
        --log)      LOG_FILE="${2:?--log 需要一个文件路径}"; shift ;;
        --speed)    SPEED="${2:?--speed 需要 kHz}"; shift ;;
        --under-reset) UNDER_RESET=1 ;;
        -h|--help)  usage; exit 0 ;;
        *) echo "未知参数: $1（用 --help 看用法）" >&2; exit 2 ;;
    esac
    shift
done
MODE_BUILD_ONLY="${MODE_BUILD_ONLY:-0}"

# ---- 芯片 → probe-rs 芯片名 / Cargo feature ----
# M1.1：H743 目前没有经过验证的 Board（boards/kestrel_h743 未创建）→ 明确拒绝 --app，而不是让 cargo 报缺模块。
if [[ "$CHIP" == "h743" && "$MODE" == "app" ]]; then
    echo "!! STM32H743 暂无已验证的 Board（board-kestrel-h743 未创建）；不支持 --app。--selftest / --neg / --realtime 仍可用。" >&2
    exit 2
fi
if [[ "$CHIP" == "f405" ]]; then
    PROBE_CHIP="STM32F405RG"
    PLATFORM_FEATURE="platform-stm32f405"
elif [[ "$CHIP" == "f407" ]]; then
    PROBE_CHIP="STM32F407VE"
    PLATFORM_FEATURE="platform-stm32f407"
else
    PROBE_CHIP="STM32H743ZI"
    PLATFORM_FEATURE="platform-stm32h743"
fi

FEATURES="$PLATFORM_FEATURE,hal"
# 板级层（架构重构 M1）：F4 家族用真实板 kestrel-f405；H743 暂无经过验证的 Board（不虚构）。
if [[ "$CHIP" == "f405" || "$CHIP" == "f407" ]]; then FEATURES="$FEATURES,board-kestrel-f405"; fi
if [[ "$SPI_LOOPBACK" -eq 1 ]]; then FEATURES="$FEATURES,spi-loopback-wired"; fi
if [[ "$UART_LOOPBACK" -eq 1 ]]; then FEATURES="$FEATURES,uart-loopback-wired"; fi
case "$MODE" in
    app)      FEATURES="$FEATURES,app" ;;
    selftest) FEATURES="$FEATURES,selftest" ;;
    realtime) FEATURES="$FEATURES,realtime" ;;
    neg)      FEATURES="$FEATURES,negative,neg-$NEG_CASE" ;;
    iwdg-neg) FEATURES="$FEATURES,iwdg-negative" ;;
    demo)     : ;;
esac

TARGET=thumbv7em-none-eabihf
ELF="target/$TARGET/$PROFILE/KestrelOS"
PROBE_ARGS=(--chip "$PROBE_CHIP" --protocol swd)
if [[ -n "$SPEED" ]]; then PROBE_ARGS+=(--speed "$SPEED"); fi
if [[ "$UNDER_RESET" -eq 1 ]]; then PROBE_ARGS+=(--connect-under-reset); fi

if ! command -v probe-rs >/dev/null 2>&1; then
    echo "找不到 probe-rs（需要 J-Link + probe-rs，见 docs/stm32f407-port-log.md §1）" >&2
    exit 127
fi

# ---- 1) 编译 ----
if [[ "$DO_BUILD" -eq 1 ]]; then
    echo "== 构建（chip=$CHIP, mode=$MODE, profile=$PROFILE, features=${FEATURES}）=="
    BUILD_ARGS=(--no-default-features --features "$FEATURES")
    if [[ "$PROFILE" == "release" ]]; then BUILD_ARGS+=(--release); fi
    cargo +stable build "${BUILD_ARGS[@]}" || { echo "!! 构建失败，未烧录" >&2; exit 1; }
    echo
fi

if [[ "$DO_BUILD" -eq 0 || "$MODE_BUILD_ONLY" -eq 1 ]]; then
    if [[ ! -f "$ELF" ]]; then
        echo "找不到固件: ${ELF}（先去掉 --no-build 构建一次）" >&2; exit 1
    fi
fi
if [[ "$MODE_BUILD_ONLY" -eq 1 ]]; then
    echo "OK: 仅构建（${ELF}）"
    exit 0
fi
if [[ ! -f "$ELF" ]]; then echo "找不到固件: $ELF" >&2; exit 1; fi

# ---- 2) 烧录（先复位再下载；F407 偶发 "Target device did not respond"，自动复位后重试一次）----
echo "== 烧录（$PROBE_CHIP, $MODE, ${PROFILE}）=="
DL_LOG="$(mktemp -t kestrel-hw-dl.XXXXXX)"
probe-rs reset "${PROBE_ARGS[@]}" >/dev/null 2>&1 || true
sleep 0.2
if ! probe-rs download "${PROBE_ARGS[@]}" "$ELF" >"$DL_LOG" 2>&1; then
    echo "  首次下载失败，复位后重试一次…"
    probe-rs reset "${PROBE_ARGS[@]}" >/dev/null 2>&1 || true
    sleep 0.5
    if ! probe-rs download "${PROBE_ARGS[@]}" "$ELF" >"$DL_LOG" 2>&1; then
        tail -n 4 "$DL_LOG" >&2
        echo "!! 烧录失败（探针/目标状态？先 probe-rs reset 再试；USB 报 0xe00002c5 说明有别的 probe-rs 进程占着探针）" >&2
        echo "   若报 'WAIT response' / 'DAP FAULT … sticky_err: true'（目标停在故障停机后的 WFI，或 attach 被强杀留下粘滞错误）：" >&2
        echo "   1) 按板子 RESET 键或断电重插；2) 仍不行就拔插 J-Link USB；3) 再试可加 --under-reset。" >&2
        rm -f "$DL_LOG"
        exit 1
    fi
fi
tail -n 1 "$DL_LOG"
rm -f "$DL_LOG"

if [[ "$VERIFY" -eq 1 ]]; then
    echo "== 校验 =="
    probe-rs verify "${PROBE_ARGS[@]}" "$ELF" || { echo "!! 校验失败" >&2; exit 1; }
fi

# ---- 3) 复位并运行 ----
echo "== 复位并运行 =="
probe-rs reset "${PROBE_ARGS[@]}" >/dev/null 2>&1 || true
sleep 0.15

# ---- 4) 抓 RTT 日志 ----
if [[ -n "$LOG_FILE" ]]; then
    LOG="$LOG_FILE"
    : > "$LOG"
    TMP_LOG=""
else
    LOG="$(mktemp -t kestrel-hw.XXXXXX)"
    TMP_LOG="$LOG"
fi

CLEANED=0
ATTACH_PID=""
cleanup() {
    if [[ -n "$ATTACH_PID" ]] && kill -0 "$ATTACH_PID" 2>/dev/null; then
        kill -TERM "$ATTACH_PID" 2>/dev/null || true
        wait "$ATTACH_PID" 2>/dev/null || true
    fi
    if [[ "$CLEANED" -eq 0 && -n "$TMP_LOG" ]]; then rm -f "$TMP_LOG"; CLEANED=1; fi
}
trap cleanup EXIT

# KI-037（取证侧规避，2026-12-23 用户授权）：F405/F407 的 selftest 会主动停喂狗让 IWDG
# 复位芯片（第一次启动），若 probe-rs attach 赶在这次复位之前连上，复位瞬间会丢会话
# （`Firmware exited unexpectedly: Exception`，无结论行）。此时固件已重新启动并在跑同一套件，
# 立刻重连即可拿到结论行。因此 selftest 模式在**只出现该会话丢失签名**时重连（最多 3 次尝试），
# 真实断言失败/超时不会触发重连；判定口径不变（仍只认「自测结论：全部通过」且无失败行）。
# 每次尝试的原始输出按「===== probe-rs attach 尝试 N/M =====」分段并入同一日志，不丢信息。
ATTACH_ATTEMPTS_MAX=3

# attach_once <日志文件> <等待关键字正则> <超时秒>：跑一次 attach 并等关键字（或超时/进程退出）。
# 返回 0=关键字已出现，1=未出现。
attach_once() {
    local f="$1" pat="$2" limit="$3"
    local deadline=$(( $(date +%s) + limit ))
    probe-rs attach "${PROBE_ARGS[@]}" "$ELF" >"$f" 2>&1 &
    ATTACH_PID=$!
    while kill -0 "$ATTACH_PID" 2>/dev/null; do
        if grep -aqE "$pat" "$f" 2>/dev/null; then break; fi
        if [[ "$(date +%s)" -ge "$deadline" ]]; then break; fi
        sleep 0.2
    done
    kill -TERM "$ATTACH_PID" 2>/dev/null || true
    wait "$ATTACH_PID" 2>/dev/null || true
    ATTACH_PID=""
    grep -aqE "$pat" "$f" 2>/dev/null
}

# attach_session_lost <日志文件>：本次 attach 是否以「目标自复位导致会话丢失」结束（KI-037 签名）
attach_session_lost() {
    grep -aq 'Firmware exited unexpectedly\|Error: Exception' "$1" 2>/dev/null
}

if [[ "$MODE" == "selftest" || "$MODE" == "iwdg-neg" ]]; then
    # selftest：等「自测结论/Verdict」；iwdg-neg：等 `IWDG_NEG_RESULT: PASS|FAIL`（Phase 2 每 ≈1 s 重复打印）。
    if [[ "$MODE" == "iwdg-neg" ]]; then
        WAIT_PATTERN="IWDG_NEG_RESULT:"
        WAIT_SECONDS="${TIMEOUT:-20}"
    else
        WAIT_PATTERN="自测结论|Verdict:"
        WAIT_SECONDS="${TIMEOUT:-15}"
    fi
    ATTEMPT=1
    while :; do
        ATTEMPT_LOG="$(mktemp -t kestrel-hw-attach.XXXXXX)"
        GOT_CONCLUSION=0
        attach_once "$ATTEMPT_LOG" "$WAIT_PATTERN" "$WAIT_SECONDS" && GOT_CONCLUSION=1
        if [[ "$GOT_CONCLUSION" -eq 1 ]]; then :; elif grep -aq "IWDG_NEG_RESULT:\|自测结论\|Verdict:" "$ATTEMPT_LOG" 2>/dev/null; then GOT_CONCLUSION=1; fi
        {
            printf '===== probe-rs attach 尝试 %d/%d（%s）=====\n' "$ATTEMPT" "$ATTACH_ATTEMPTS_MAX" "$MODE"
            cat "$ATTEMPT_LOG"
            printf '\n'
        } >> "$LOG"
        if [[ "$GOT_CONCLUSION" -eq 1 ]]; then rm -f "$ATTEMPT_LOG"; break; fi
        if [[ "$ATTEMPT" -lt "$ATTACH_ATTEMPTS_MAX" ]]; then
            if attach_session_lost "$ATTEMPT_LOG"; then
                echo "  提示：第 ${ATTEMPT} 次 attach 在芯片自复位瞬间丢失会话（KI-037 签名）→ 立即重连（固件已重启并在跑同一套件）" >&2
            else
                echo "  提示：第 ${ATTEMPT} 次 attach 没拿到结论行（无 KI-037 签名：可能是 RTT 会话停摆）→ 重连一次；固件真挂死时重连同样拿不到结论，判定不会被放宽" >&2
            fi
            rm -f "$ATTEMPT_LOG"
            ATTEMPT=$(( ATTEMPT + 1 ))
            sleep 0.1
            continue
        fi
        echo "  提示：已用完 ${ATTACH_ATTEMPTS_MAX} 次 attach 尝试仍未拿到结论行" >&2
        rm -f "$ATTEMPT_LOG"
        break
    done
else
    probe-rs attach "${PROBE_ARGS[@]}" "$ELF" >"$LOG" 2>&1 &
    ATTACH_PID=$!

    if [[ "$MODE" == "neg" ]]; then
        LIMIT="${TIMEOUT:-6}"
        DEADLINE=$(( $(date +%s) + LIMIT ))
        while kill -0 "$ATTACH_PID" 2>/dev/null; do
            if grep -aqE '(^|[0-9:.]+: )FAIL-FAST:' "$LOG" 2>/dev/null; then break; fi
            if [[ "$(date +%s)" -ge "$DEADLINE" ]]; then break; fi
            sleep 0.2
        done
    elif [[ "$MODE" == "realtime" ]]; then
        LIMIT="${TIMEOUT:-15}"
        DEADLINE=$(( $(date +%s) + LIMIT ))
        while kill -0 "$ATTACH_PID" 2>/dev/null; do
            if grep -aq "实时性实测探针结束\|本平台没有 CPU 周期计数器" "$LOG" 2>/dev/null; then break; fi
            if [[ "$(date +%s)" -ge "$DEADLINE" ]]; then break; fi
            sleep 0.2
        done
    else
        SLEEP="${TIMEOUT:-3}"
        sleep "$SLEEP"
    fi

    # 结束 attach（去掉 probe-rs 的进程结束提示由下面统一打印处理）
    kill -TERM "$ATTACH_PID" 2>/dev/null || true
    wait "$ATTACH_PID" 2>/dev/null || true
    ATTACH_PID=""
fi

echo "== RTT 日志（${LOG}）=="
tr -d '\r' < "$LOG" | grep -av "Received SIGTERM, exiting\|Exited by user request\|Received SIGINT, exiting" || true
echo

# ---- 5) 判定（实机没有退出码，只能看日志）----
STATUS=0
if [[ "$MODE" == "selftest" ]]; then
    if grep -aq "全部通过\|all checks passed" "$LOG" && ! grep -aq "存在失败项\|\[失败\]\|\[FAIL\]" "$LOG"; then
        echo "OK: 实机自测通过（计数见 STATUS.md；debug 构建自 2026-12-20 K13/opt-level=1 起也可在实机跑完，见 known-issues KI-031）"
    else
        echo "!! 实机自测未通过或没有结论行（看上面日志；exit 1）" >&2
        STATUS=1
    fi
elif [[ "$MODE" == "neg" ]]; then
    if grep -aq "NEG_NOT_DETECTED" "$LOG"; then
        echo "!! 负向测试失败：违约未被检测到（出现 NEG_NOT_DETECTED）" >&2
        STATUS=1
    elif ! grep -aqE '(^|[0-9:.]+: )FAIL-FAST:' "$LOG"; then
        echo "!! 负向测试失败：日志里没有 FAIL-FAST（违约未触发或停机前没打印）" >&2
        STATUS=1
    else
        echo "OK: 实机负向测试已触发 FAIL-FAST 并停机（用例 ${NEG_CASE}）"
    fi
elif [[ "$MODE" == "iwdg-neg" ]]; then
    # 判定口径（任务书 §8）：只认固件 Phase 2 打印的 `IWDG_NEG_RESULT`。
    # 调试器断连 / 没有结论行 **不等于** 复位成功 —— 那种情况是 INCONCLUSIVE（exit 2）。
    if grep -aq "IWDG_NEG_RESULT: PASS" "$LOG"; then
        echo "OK: IWDG 负向测试通过（真实 IWDG 硬件复位 + 复位原因/标记校验，见日志 Phase 2）"
    elif grep -aq "IWDG_NEG_RESULT: FAIL" "$LOG"; then
        echo "!! IWDG 负向测试失败：$(grep -a "IWDG_NEG_RESULT: FAIL" "$LOG" | tr -d '\r' | tail -1)" >&2
        STATUS=1
    else
        if grep -aq "IWDG_NEG_PHASE1_ARMED" "$LOG"; then
            echo "!! IWDG 负向测试未能判定（INCONCLUSIVE）：Phase 1 已武装但没有 Phase 2 结论行（设备未重启/未重连？）——断连不算复位成功" >&2
        else
            echo "!! IWDG 负向测试未能判定（INCONCLUSIVE）：日志里既没有 Phase 1 也没有 Phase 2 结论行（取证未建立）" >&2
        fi
        STATUS=2
    fi
elif [[ "$MODE" == "realtime" ]]; then
    if grep -aq "实时性实测探针结束" "$LOG"; then
        echo "OK: 实时性探针已跑完（数字见上面 [RT] 行；结果解读见 docs/realtime-measurements-f407.md）"
    else
        echo "!! 实时性探针没有跑完（超时或异常），exit 1" >&2
        STATUS=1
    fi
else
    echo "OK: 已烧录并复位（日志见上）"
fi

# ---- 6) 状态自动记录（SSOT 第二步）：追加一条机器记录到 docs/evidence/results.jsonl ----
if [[ "${KESTREL_NO_RECORD:-0}" != "1" && -x "$(dirname "$0")/status.sh" ]]; then
    REC_RESULT="runner"
    case "$MODE" in
        selftest) REC_RESULT="$(grep -a "自测结果" "$LOG" 2>/dev/null | tr -d '\r' | sed -n 's/.*: *\([0-9]*\/[0-9]*\).*/\1/p' | tail -1)"; [[ "$STATUS" -ne 0 || -z "$REC_RESULT" ]] && REC_RESULT="FAIL" ;;
        neg)      [[ "$STATUS" -eq 0 ]] && REC_RESULT="FAIL-FAST ok (${NEG_CASE})" || REC_RESULT="FAIL" ;;
        realtime) [[ "$STATUS" -eq 0 ]] && REC_RESULT="completed" || REC_RESULT="FAIL" ;;
        iwdg-neg)
            if grep -aq "IWDG_NEG_RESULT: PASS" "$LOG"; then REC_RESULT="PASS"
            elif grep -aq "IWDG_NEG_RESULT: FAIL" "$LOG"; then REC_RESULT="$(grep -a "IWDG_NEG_RESULT: FAIL" "$LOG" | tr -d '\r' | sed -n 's/.*IWDG_NEG_RESULT: //p' | tail -1)"
            else REC_RESULT="INCONCLUSIVE"; fi ;;
        app)      REC_RESULT="ran" ;;
    esac
    # ARCH-PORT-001 S1（P-21）：没有 `--log` 时**自动保存默认日志**到 `docs/evidence/`，
    # 不再记录 "(临时日志，未保存)" —— 每条结果都必须能追溯到一个真实日志文件。
    REC_LOG="${LOG_FILE:-}"
    if [[ -z "$REC_LOG" ]]; then
        EVIDENCE_DIR="$(dirname "$0")/../docs/evidence"
        mkdir -p "$EVIDENCE_DIR" 2>/dev/null || true
        REC_LOG="docs/evidence/${CHIP}-${PROFILE}-${MODE}-$(date +%Y%m%d-%H%M%S).log"
        cp "$LOG" "$(dirname "$0")/../$REC_LOG" 2>/dev/null || REC_LOG="(临时日志保存失败)"
        echo "== 日志自动保存：$REC_LOG =="
        if [[ "$REC_LOG" != "(临时日志保存失败)" ]]; then
            CLEANED=1   # 已保存，EXIT trap 不再删除临时日志
        fi
    fi
    "$(dirname "$0")/status.sh" --record platform="$CHIP" build="$PROFILE" mode="$MODE" result="$REC_RESULT" log="$REC_LOG" note="hw.sh" >/dev/null 2>&1 || true
fi
exit "$STATUS"
