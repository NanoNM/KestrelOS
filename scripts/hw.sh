
#!/usr/bin/env bash
# KestrelOS 实机脚本：编译 → 实时烧录 → 校验 → 复位 → 实时 RTT → 判定结果。
#
# 适用：STM32F407（默认）与 STM32H743，SEGGER J-Link + probe-rs（0.32.0）。
# 与 ./run.sh 的关系：run.sh 管 QEMU（ARM/RISC-V），hw.sh 管真实芯片。
# 位置：scripts/hw.sh；仓库根目录 hw.sh 为兼容垫片。
#
# 用法：
#   ./scripts/hw.sh
#   ./scripts/hw.sh --app
#   ./scripts/hw.sh --mini       # SKYWARD Mini：只启动内核调度器
#   ./scripts/hw.sh --selftest
#   ./scripts/hw.sh --realtime
#   ./scripts/hw.sh --neg usage-fault
#   ./scripts/hw.sh --iwdg-neg
#   ./scripts/hw.sh --chip h743 --app
#   ./scripts/hw.sh --chip h743 --app --app-imu1
#   ./scripts/hw.sh --debug --app
#   ./scripts/hw.sh --timeout 5 --app
#   ./scripts/hw.sh --log f407-app.log
#   ./scripts/hw.sh --uart-loopback
#   ./scripts/hw.sh --spi-loopback
#   ./scripts/hw.sh --driver-hw
#   ./scripts/hw.sh --verify
#   ./scripts/hw.sh --build-only
#   ./scripts/hw.sh --no-build
#   ./scripts/hw.sh --speed 1000
#   ./scripts/hw.sh --under-reset
#   ./scripts/hw.sh --help
#
# 说明：
# - 芯片映射由 scripts/chip-map.sh 管理。
# - 默认芯片 f407。
# - F407 运行中 probe-rs read 可能返回不可靠值，因此使用 RTT 日志判定。
# - selftest 通过/失败由日志中的结论行判定。
# - 每次判定后自动调用 scripts/status.sh --record。
# - 设置 KESTREL_NO_RECORD=1 可关闭自动记录。
# - RTT 和烧录输出均实时显示，并同时保存日志。
# - selftest 模式保留 KI-037 最多 3 次 attach 重连机制。
# - --app-imu1 仅用于 H743 app 模式，启用 ICM42688 IMU 示例。

set -u
cd "$(dirname "$0")/.."
source scripts/chip-map.sh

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
DRIVER_HW=0
APP_IMU1=0

usage() {
    awk 'NR>=2 { if ($0 !~ /^#/) exit; print }' "$0"
    echo
    echo "芯片映射："
    chip_map_table | while IFS='|' read -r name alias probe feature board _ _; do
        [[ -n "$name" && "$name" != "qemu-"* && "$name" != "f4" ]] &&
            printf '  %s|%s|%s|%s|%s\n' "$name" "$alias" "$probe" "$feature" "${board:--}"
    done
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --chip)
            chip_map "${2:-}" || exit 2
            CHIP="$CHIP_LOG_NAME"
            shift
            ;;
        --app) MODE=app ;;
        --mini) MODE=mini ;;
        --app-imu1) APP_IMU1=1 ;;
        --selftest) MODE=selftest ;;
        --realtime) MODE=realtime ;;
        --neg)
            case "${2:-}" in
                recursive|unlock-not-owner|mpu-guard|unpriv|stack-overflow|usage-fault)
                    NEG_CASE="$2"
                    MODE=neg
                    ;;
                *)
                    echo "--neg 只支持 recursive、unlock-not-owner、mpu-guard、unpriv、stack-overflow 或 usage-fault" >&2
                    exit 2
                    ;;
            esac
            shift
            ;;
        --demo) MODE=demo ;;
        --iwdg-neg) MODE=iwdg-neg ;;
        --release) PROFILE=release ;;
        --debug) PROFILE=debug ;;
        --no-build) DO_BUILD=0 ;;
        --build-only) DO_BUILD=1; MODE_BUILD_ONLY=1 ;;
        --verify) VERIFY=1 ;;
        --spi-loopback) SPI_LOOPBACK=1 ;;
        --uart-loopback) UART_LOOPBACK=1 ;;
        --driver-hw) DRIVER_HW=1 ;;
        --timeout)
            TIMEOUT="${2:?--timeout 需要一个秒数}"
            TIMEOUT_SET=1
            shift
            ;;
        --log)
            LOG_FILE="${2:?--log 需要一个文件路径}"
            shift
            ;;
        --speed)
            SPEED="${2:?--speed 需要 kHz}"
            shift
            ;;
        --under-reset) UNDER_RESET=1 ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "未知参数: $1（用 --help 看用法）" >&2
            exit 2
            ;;
    esac
    shift
done

MODE_BUILD_ONLY="${MODE_BUILD_ONLY:-0}"

# ---- 芯片 → probe-rs 芯片名 / Cargo feature ----
chip_map "$CHIP" || exit 2

if [[ "$APP_IMU1" -eq 1 ]]; then
    if [[ "$CHIP" != "h743" || "$MODE" != "app" ]]; then
        echo "!! --app-imu1 仅支持 H743 的 app 模式" >&2
        exit 2
    fi
fi

if [[ "$CHIP" == "f407" && "$MODE" == "iwdg-neg" ]]; then
    echo "!! --iwdg-neg 目前仅支持 F405（chip f405），F407 不提供 IWDG 正负向测试。" >&2
    exit 2
fi

FEATURES="$PLATFORM_FEATURE,hal"

# 板级层：F4 家族使用 kestrel-f405；H743 使用 xh-h743。
if [[ -n "$BOARD_FEATURE" ]]; then
    FEATURES="$FEATURES,$BOARD_FEATURE"
fi

if [[ "$SPI_LOOPBACK" -eq 1 ]]; then
    FEATURES="$FEATURES,spi-loopback-wired"
fi

if [[ "$UART_LOOPBACK" -eq 1 ]]; then
    FEATURES="$FEATURES,uart-loopback-wired"
fi

# 驱动级硬件自测（用户自测）：不开时 selftest 不编译 m34d.dps310_hw。
if [[ "$DRIVER_HW" -eq 1 ]]; then
    FEATURES="$FEATURES,driver-hw-selftest"
fi

case "$MODE" in
    app)      FEATURES="$FEATURES,app" ;;
    mini)     FEATURES="$FEATURES,skyward-mini" ;;
    selftest) FEATURES="$FEATURES,selftest" ;;
    realtime) FEATURES="$FEATURES,realtime" ;;
    neg)      FEATURES="$FEATURES,negative,neg-$NEG_CASE" ;;
    iwdg-neg) FEATURES="$FEATURES,iwdg-negative" ;;
    demo)     : ;;
esac

# H743 ICM42688 IMU 应用独立 Feature。
if [[ "$APP_IMU1" -eq 1 ]]; then
    FEATURES="$FEATURES,app-imu1"
fi

TARGET="$TARGET"
ELF="target/$TARGET/$PROFILE/KestrelOS"

PROBE_ARGS=(--chip "$PROBE_CHIP" --protocol swd)

if [[ -n "$SPEED" ]]; then
    PROBE_ARGS+=(--speed "$SPEED")
fi

if [[ "$UNDER_RESET" -eq 1 ]]; then
    PROBE_ARGS+=(--connect-under-reset)
fi

if ! command -v probe-rs >/dev/null 2>&1; then
    echo "找不到 probe-rs（需要 J-Link + probe-rs）" >&2
    exit 127
fi

# ---- 1) 编译 ----
if [[ "$DO_BUILD" -eq 1 ]]; then
    echo "== 构建（chip=$CHIP, mode=$MODE, profile=$PROFILE, features=${FEATURES}）=="

    BUILD_ARGS=(--no-default-features --features "$FEATURES")

    if [[ "$PROFILE" == "release" ]]; then
        BUILD_ARGS+=(--release)
    fi

    cargo +stable build "${BUILD_ARGS[@]}" || {
        echo "!! 构建失败，未烧录" >&2
        exit 1
    }

    echo
fi

if [[ "$DO_BUILD" -eq 0 || "$MODE_BUILD_ONLY" -eq 1 ]]; then
    if [[ ! -f "$ELF" ]]; then
        echo "找不到固件: ${ELF}（先去掉 --no-build 构建一次）" >&2
        exit 1
    fi
fi

if [[ "$MODE_BUILD_ONLY" -eq 1 ]]; then
    echo "OK: 仅构建（${ELF}）"
    exit 0
fi

if [[ ! -f "$ELF" ]]; then
    echo "找不到固件: $ELF" >&2
    exit 1
fi

# ---- 2) 烧录：实时显示 + 保存日志 + 失败重试 ----
echo "== 烧录（$PROBE_CHIP, $MODE, ${PROFILE}）=="

DL_LOG="$(mktemp -t kestrel-hw-dl.XXXXXX)"

probe-rs reset "${PROBE_ARGS[@]}" >/dev/null 2>&1 || true
sleep 0.2

echo "  [FLASH] 正在烧录固件..."

if ! (
    set -o pipefail
    probe-rs download "${PROBE_ARGS[@]}" "$ELF" 2>&1 | tee "$DL_LOG"
); then
    echo "  [FLASH] 首次下载失败，复位后重试一次..."

    probe-rs reset "${PROBE_ARGS[@]}" >/dev/null 2>&1 || true
    sleep 0.5

    echo "  [FLASH] 正在进行第二次烧录..."

    if ! (
        set -o pipefail
        probe-rs download "${PROBE_ARGS[@]}" "$ELF" 2>&1 | tee "$DL_LOG"
    ); then
        echo "!! 烧录失败，最后错误信息：" >&2
        tail -n 4 "$DL_LOG" >&2

        echo "!! 烧录失败（探针/目标状态？先 probe-rs reset 再试；USB 报 0xe00002c5 说明可能有其他 probe-rs 进程占用探针）" >&2
        echo "   若报 WAIT response / DAP FAULT / sticky_err：" >&2
        echo "   1) 按板子 RESET 键或断电重插；" >&2
        echo "   2) 仍不行就拔插 J-Link USB；" >&2
        echo "   3) 再试可加 --under-reset。" >&2

        rm -f "$DL_LOG"
        exit 1
    fi
fi

rm -f "$DL_LOG"

echo "OK: 固件烧录完成"

# ---- 3) 烧录校验 ----
if [[ "$VERIFY" -eq 1 ]]; then
    echo "== 校验 =="

    probe-rs verify "${PROBE_ARGS[@]}" "$ELF" || {
        echo "!! 校验失败" >&2
        exit 1
    }

    echo "OK: 固件校验通过"
fi

# ---- 4) 复位并运行 ----
echo "== 复位并运行 =="

probe-rs reset "${PROBE_ARGS[@]}" >/dev/null 2>&1 || true
sleep 0.15

# ---- 5) RTT 日志文件 ----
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

    if [[ "$CLEANED" -eq 0 && -n "$TMP_LOG" ]]; then
        rm -f "$TMP_LOG"
        CLEANED=1
    fi
}

trap cleanup EXIT

ATTACH_ATTEMPTS_MAX=3

attach_once() {
    local f="$1"
    local pat="$2"
    local limit="$3"
    local deadline
    local result=1

    deadline=$(( $(date +%s) + limit ))

    echo "  [RTT] 正在连接目标，实时接收固件输出..."

    probe-rs attach "${PROBE_ARGS[@]}" "$ELF" \
        > >(tee "$f") 2>&1 &
    ATTACH_PID=$!

    while kill -0 "$ATTACH_PID" 2>/dev/null; do
        if grep -aqE "$pat" "$f" 2>/dev/null; then
            result=0
            break
        fi

        if [[ "$(date +%s)" -ge "$deadline" ]]; then
            break
        fi

        sleep 0.2
    done

    kill -TERM "$ATTACH_PID" 2>/dev/null || true
    wait "$ATTACH_PID" 2>/dev/null || true
    ATTACH_PID=""

    sleep 0.1

    if grep -aqE "$pat" "$f" 2>/dev/null; then
        result=0
    fi

    return "$result"
}

attach_session_lost() {
    grep -aq 'Firmware exited unexpectedly\|Error: Exception' "$1" 2>/dev/null
}

# ---- 6) RTT 实时接收 ----
if [[ "$MODE" == "selftest" || "$MODE" == "iwdg-neg" ]]; then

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

        echo
        echo "================================================"
        echo "[RTT] 第 ${ATTEMPT}/${ATTACH_ATTEMPTS_MAX} 次连接（${MODE}）"
        echo "================================================"

        GOT_CONCLUSION=0

        attach_once "$ATTEMPT_LOG" "$WAIT_PATTERN" "$WAIT_SECONDS" &&
            GOT_CONCLUSION=1

        if [[ "$GOT_CONCLUSION" -eq 0 ]] &&
            grep -aq "IWDG_NEG_RESULT:\|自测结论\|Verdict:" "$ATTEMPT_LOG" 2>/dev/null; then
            GOT_CONCLUSION=1
        fi

        {
            printf '===== probe-rs attach 尝试 %d/%d（%s）=====\n' \
                "$ATTEMPT" "$ATTACH_ATTEMPTS_MAX" "$MODE"
            cat "$ATTEMPT_LOG"
            printf '\n'
        } >> "$LOG"

        if [[ "$GOT_CONCLUSION" -eq 1 ]]; then
            echo "[RTT] 已接收到测试结论。"
            rm -f "$ATTEMPT_LOG"
            break
        fi

        if [[ "$ATTEMPT" -lt "$ATTACH_ATTEMPTS_MAX" ]]; then
            if attach_session_lost "$ATTEMPT_LOG"; then
                echo "  [RTT] 检测到芯片自复位导致会话丢失（KI-037），准备重连。" >&2
            else
                echo "  [RTT] 本次没有取得结论行，准备重连；测试判定标准不变。" >&2
            fi

            rm -f "$ATTEMPT_LOG"

            ATTEMPT=$(( ATTEMPT + 1 ))
            sleep 0.1
            continue
        fi

        echo "  [RTT] 已用完 ${ATTACH_ATTEMPTS_MAX} 次 attach 尝试，仍未取得结论。" >&2

        rm -f "$ATTEMPT_LOG"
        break
    done

else
    echo "[RTT] 正在启动实时日志接收..."

    probe-rs attach "${PROBE_ARGS[@]}" "$ELF" \
        > >(tee "$LOG") 2>&1 &
    ATTACH_PID=$!

    if [[ "$MODE" == "neg" ]]; then
        LIMIT="${TIMEOUT:-6}"
        DEADLINE=$(( $(date +%s) + LIMIT ))

        while kill -0 "$ATTACH_PID" 2>/dev/null; do
            if grep -aqE '(^|[0-9:.]+: )FAIL-FAST:' "$LOG" 2>/dev/null; then
                break
            fi

            if [[ "$(date +%s)" -ge "$DEADLINE" ]]; then
                break
            fi

            sleep 0.2
        done

    elif [[ "$MODE" == "realtime" ]]; then
        LIMIT="${TIMEOUT:-15}"
        DEADLINE=$(( $(date +%s) + LIMIT ))

        while kill -0 "$ATTACH_PID" 2>/dev/null; do
            if grep -aq "实时性实测探针结束\|本平台没有 CPU 周期计数器" "$LOG" 2>/dev/null; then
                break
            fi

            if [[ "$(date +%s)" -ge "$DEADLINE" ]]; then
                break
            fi

            sleep 0.2
        done

    else
        SLEEP="${TIMEOUT:-3}"
        sleep "$SLEEP"
    fi

    kill -TERM "$ATTACH_PID" 2>/dev/null || true
    wait "$ATTACH_PID" 2>/dev/null || true
    ATTACH_PID=""

    sleep 0.1
fi

echo
echo "== RTT 实时接收结束 =="
echo "日志文件：${LOG}"
echo

# ---- 7) 判定 ----
STATUS=0

if [[ "$MODE" == "selftest" ]]; then

    if grep -aq "全部通过\|all checks passed" "$LOG" &&
        ! grep -aq "存在失败项\|\[失败\]\|\[FAIL\]" "$LOG"; then

        echo "OK: 实机自测通过（计数见 STATUS.md）"
    else
        echo "!! 实机自测未通过或没有结论行（exit 1）" >&2
        STATUS=1
    fi

elif [[ "$MODE" == "neg" ]]; then

    if grep -aq "NEG_NOT_DETECTED" "$LOG"; then
        echo "!! 负向测试失败：违约未被检测到" >&2
        STATUS=1

    elif ! grep -aqE '(^|[0-9:.]+: )FAIL-FAST:' "$LOG"; then
        echo "!! 负向测试失败：日志里没有 FAIL-FAST" >&2
        STATUS=1

    else
        echo "OK: 实机负向测试已触发 FAIL-FAST 并停机（用例 ${NEG_CASE}）"
    fi

elif [[ "$MODE" == "iwdg-neg" ]]; then

    if grep -aq "IWDG_NEG_RESULT: PASS" "$LOG"; then
        echo "OK: IWDG 负向测试通过（真实 IWDG 硬件复位 + 复位原因/标记校验）"

    elif grep -aq "IWDG_NEG_RESULT: FAIL" "$LOG"; then
        echo "!! IWDG 负向测试失败：$(grep -a "IWDG_NEG_RESULT: FAIL" "$LOG" | tr -d '\r' | tail -1)" >&2
        STATUS=1

    else
        if grep -aq "IWDG_NEG_PHASE1_ARMED" "$LOG"; then
            echo "!! IWDG 负向测试未能判定（INCONCLUSIVE）：Phase 1 已武装但没有 Phase 2 结论行" >&2
        else
            echo "!! IWDG 负向测试未能判定（INCONCLUSIVE）：日志里既没有 Phase 1 也没有 Phase 2 结论行" >&2
        fi

        STATUS=2
    fi

elif [[ "$MODE" == "realtime" ]]; then

    if grep -aq "实时性实测探针结束" "$LOG"; then
        echo "OK: 实时性探针已跑完（数字见实时输出的 [RT] 行）"
    else
        echo "!! 实时性探针没有跑完（超时或异常），exit 1" >&2
        STATUS=1
    fi

else
    echo "OK: 已烧录并复位（RTT 日志已实时显示）"
fi

# ---- 8) 状态自动记录 ----
if [[ "${KESTREL_NO_RECORD:-0}" != "1" &&
      -x "$(dirname "$0")/status.sh" ]]; then

    REC_RESULT="runner"

    case "$MODE" in
        selftest)
            REC_RESULT="$(
                grep -a "自测结果" "$LOG" 2>/dev/null |
                tr -d '\r' |
                sed -n 's/.*: *\([0-9]*\/[0-9]*\).*/\1/p' |
                tail -1
            )"

            [[ "$STATUS" -ne 0 || -z "$REC_RESULT" ]] &&
                REC_RESULT="FAIL"
            ;;

        neg)
            [[ "$STATUS" -eq 0 ]] &&
                REC_RESULT="FAIL-FAST ok (${NEG_CASE})" ||
                REC_RESULT="FAIL"
            ;;

        realtime)
            [[ "$STATUS" -eq 0 ]] &&
                REC_RESULT="completed" ||
                REC_RESULT="FAIL"
            ;;

        iwdg-neg)
            if grep -aq "IWDG_NEG_RESULT: PASS" "$LOG"; then
                REC_RESULT="PASS"
            elif grep -aq "IWDG_NEG_RESULT: FAIL" "$LOG"; then
                REC_RESULT="$(
                    grep -a "IWDG_NEG_RESULT: FAIL" "$LOG" |
                    tr -d '\r' |
                    sed -n 's/.*IWDG_NEG_RESULT: //p' |
                    tail -1
                )"
            else
                REC_RESULT="INCONCLUSIVE"
            fi
            ;;

        app)
            REC_RESULT="ran"
            ;;
    esac

    REC_LOG="${LOG_FILE:-}"

    if [[ -z "$REC_LOG" ]]; then
        EVIDENCE_DIR="$(dirname "$0")/../docs/evidence"
        mkdir -p "$EVIDENCE_DIR" 2>/dev/null || true

        REC_LOG="docs/evidence/${CHIP}-${PROFILE}-${MODE}-$(date +%Y%m%d-%H%M%S).log"

        if cp "$LOG" "$(dirname "$0")/../$REC_LOG" 2>/dev/null; then
            echo "== 日志自动保存：$REC_LOG =="
            CLEANED=1
        else
            REC_LOG="(临时日志保存失败)"
            echo "!! 日志自动保存失败" >&2
        fi
    fi

    "$(dirname "$0")/status.sh" \
        --record \
        platform="$CHIP" \
        build="$PROFILE" \
        mode="$MODE" \
        result="$REC_RESULT" \
        log="$REC_LOG" \
        note="hw.sh" >/dev/null 2>&1 || true
fi

exit "$STATUS"
