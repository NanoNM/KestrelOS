#!/usr/bin/env bash
# Kestrel RTOS 构建 + QEMU 启动脚本（单入口：ARM Cortex-M4 与 RISC-V RV32 两个端口）
#
# 用法：
#   ./run.sh                   # 默认：构建并运行 ARM 常驻演示，Ctrl+C 退出
#   ./run.sh --app             # 运行用户应用固件（用户代码在 user/ 目录，FreeRTOS 风格 task_create API）
#   ./run.sh --selftest        # 构建自测固件、运行并等待固件自行退出；退出码 0 = 全部通过
#   ./run.sh --realtime        # 实时性实测探针（QEMU：仅验证可构建并优雅退出；数值须实机测量）
#   ./run.sh --arch riscv      # 换 RISC-V（QEMU virt）端口；可与 --selftest/--release/--lang 组合
#   ./run.sh --no-build        # 跳过构建，直接运行已有固件
#   ./run.sh --timeout 5       # 演示模式下运行 5 秒后自动退出（脚本/CI 用）
#   ./run.sh --check           # 构建前做 kernel 架构解耦纯度检查
#   ./run.sh --lang en         # 指定语言 zh|en（覆盖 Cargo.toml 默认）
#   ./run.sh --release         # 构建 release 并运行 release 固件
#   ./run.sh --neg recursive   # 负向测试：违约必须 fail_fast 停机
#                              #   用例：recursive | unlock-not-owner | mpu-guard（M7 硬件护栏：ARM MPU / RISC-V PMP）
#                              #         | unpriv（仅 ARM：CONTROL.nPRIV=1 非特权线程访问 RAM 被 MPU 拒绝）
#                              #         | stack-overflow（K3：任务破坏栈底哨兵后切换 → 运行时栈溢出检测必须 fail_fast）
#
# 自测的判定以 QEMU 进程退出码为准（ARM 用半主机 SYS_EXIT，RISC-V 用 syscon test-finisher）；
# 日志同时打印，失败时可用 `grep '\[失败\]\|\[FAIL\]'` 定位。默认自测看门狗 30 秒，可被 --timeout 覆盖。
#
# 注意：必须使用 `cargo +stable`，避免误用 1.97.1 工具链。

set -euo pipefail

cd "$(dirname "$0")"

PROFILE=debug
DO_BUILD=1
DO_CHECK=0
LANG_OPT=""
LANG_FEATURE=""
TIMEOUT=""
TIMEOUT_SET=0
MODE=demo
ARCH=arm
NEG_CASE=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --no-build) DO_BUILD=0 ;;
        --check)    DO_CHECK=1 ;;
        --release)  PROFILE=release ;;
        --selftest) MODE=selftest ;;
        --app)      MODE=app ;;
        --realtime) MODE=realtime ;;
        --neg)
            case "${2:?--neg 需要 recursive、unlock-not-owner、mpu-guard、unpriv 或 stack-overflow}" in
                recursive|unlock-not-owner|mpu-guard|unpriv|stack-overflow|usage-fault) NEG_CASE="$2"; MODE=neg ;;
                *) echo "--neg 只支持 recursive、unlock-not-owner、mpu-guard、unpriv、stack-overflow 或 usage-fault" >&2; exit 2 ;;
            esac
            shift ;;
        --arch)
            case "${2:?--arch 需要 arm 或 riscv}" in
                arm)   ARCH=arm ;;
                riscv) ARCH=riscv ;;
                *) echo "--arch 只支持 arm 或 riscv" >&2; exit 2 ;;
            esac
            shift ;;
        --lang)
            case "${2:?--lang 需要 zh 或 en}" in
                zh) LANG_OPT=zh; LANG_FEATURE=lang-zh ;;
                en) LANG_OPT=en; LANG_FEATURE=lang-en ;;
                *) echo "--lang 只支持 zh 或 en" >&2; exit 2 ;;
            esac
            shift ;;
        --timeout)  TIMEOUT="${2:?--timeout 需要一个秒数}"; TIMEOUT_SET=1; shift ;;
        -h|--help)  awk 'NR>=2 { if ($0 !~ /^#/) exit; print }' "$0"; exit 0 ;;
        *) echo "未知参数: $1" >&2; exit 2 ;;
    esac
    shift
done

if [[ "$ARCH" == "arm" ]]; then
    TARGET=thumbv7em-none-eabihf
    BIN_NAME=KestrelOS
    QEMU_BIN=qemu-system-arm
else
    TARGET=riscv32imac-unknown-none-elf
    BIN_NAME=KestrelOS-riscv
    QEMU_BIN=qemu-system-riscv32
fi

# unpriv 是 Cortex-M 专属（RISC-V 端口全程 M 模式，无 U 模式任务；见 KI-001）。
if [[ "$MODE" == "neg" && "$NEG_CASE" == "usage-fault" && "$ARCH" != "arm" ]]; then
    echo "--neg usage-fault 只支持 ARM 端口（KI-034：UsageFault 诊断处理器只在 ARMv7-M）" >&2
    exit 2
fi
if [[ "$MODE" == "neg" && "$NEG_CASE" == "unpriv" && "$ARCH" != "arm" ]]; then
    echo "--neg unpriv 只支持 ARM 端口（RISC-V U 模式尚未实现，见 docs/known-issues.md KI-001）" >&2
    exit 2
fi

# ---- feature 组装 ----
# ARM：保留默认 feature（arch-armv7m + platform-qemu-mps2-an386），只追加可选 feature。
# RISC-V：必须 --no-default-features，再显式选平台（隐含 arch-riscv32）。
FEATURE_LIST=()
if [[ "$ARCH" == "arm" ]]; then
    if [[ -n "$LANG_OPT" && "$LANG_OPT" == "en" ]]; then FEATURE_LIST+=("lang-en"); fi
    if [[ "$MODE" == "selftest" ]]; then FEATURE_LIST+=("selftest"); fi
    if [[ "$MODE" == "app" ]]; then FEATURE_LIST+=("app"); fi
    if [[ "$MODE" == "realtime" ]]; then FEATURE_LIST+=("realtime"); fi
    if [[ "$MODE" == "neg" ]]; then FEATURE_LIST+=("negative" "neg-$NEG_CASE"); fi
else
    FEATURE_LIST+=("platform-qemu-virt-riscv32")
    if [[ -n "$LANG_OPT" ]]; then FEATURE_LIST+=("$LANG_FEATURE"); fi
    if [[ "$MODE" == "selftest" ]]; then FEATURE_LIST+=("selftest"); fi
    # 应用固件用 mock Board（hal + board-qemu-mock；QEMU 没有真实 GPIO）；自测/负向/探针不需要 Board。
    if [[ "$MODE" == "app" ]]; then FEATURE_LIST+=("app" "hal" "board-qemu-mock"); fi
    if [[ "$MODE" == "realtime" ]]; then FEATURE_LIST+=("realtime"); fi
    if [[ "$MODE" == "neg" ]]; then FEATURE_LIST+=("negative" "neg-$NEG_CASE"); fi
fi
FEATURES_CSV="$(IFS=,; echo "${FEATURE_LIST[*]:-}")"

# SSOT 第二步：把本次结果追加到 docs/evidence/results.jsonl（机器记录）；设 KESTREL_NO_RECORD=1 关闭。
status_record() {
    # $1=mode $2=result [$3=log]
    [[ "${KESTREL_NO_RECORD:-0}" == "1" ]] && return 0
    local sh; sh="$(dirname "$0")/scripts/status.sh"
    [[ -x "$sh" ]] || return 0
    "$sh" --record platform="qemu-$ARCH" build="$PROFILE" mode="$1" result="$2" log="${3:--}" note="run.sh" >/dev/null 2>&1 || true
}


ELF="target/$TARGET/$PROFILE/$BIN_NAME"

if [[ "$DO_CHECK" -eq 1 ]]; then
    echo "== kernel 架构解耦检查（应无输出）=="
    # 滤掉 `//!` 行文档（它们陈述约束本身）。真正命中说明 kernel 代码引用了具体架构。
    if grep -rnE "cortex_m|SYST|SCB|PendSV|NVIC|PSP|mepc|mcause|mstatus|mtvec|mtime|CSR|riscv" src/kernel/ | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
        echo "!! kernel 中出现架构相关符号" >&2
        exit 1
    fi
    if grep -rnE "qemu|stm32|mps2|artery" src/kernel/ | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
        echo "!! kernel 中出现平台/芯片相关符号" >&2
        exit 1
    fi
    echo "OK: kernel 无架构/平台依赖"
    echo "== HAL 分层纯度检查（应无输出）=="
    # 内核与架构层不得依赖 HAL（HAL 是给驱动/应用用的门面，内核只认 platform/arch 自己的门面）。
    if grep -rnE "hal::|embedded_hal" src/kernel/ src/arch/ | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
        echo "!! kernel/arch 中出现 HAL 依赖" >&2
        exit 1
    fi
    # HAL 门面与 mock 必须与寄存器/架构无关（只有 stm32f4 平台实现才允许碰寄存器）。
    # M1.2：检查覆盖 src/hal/ 下全部平台无关文件（新增 lock/pin/i2c 等自动纳入；平台适配器已拆到 src/hal/stm32f4/ 目录，不在本循环里）。
    for f in src/hal/*.rs; do
        if grep -nE "0x400|0xE000|cortex_m|volatile|core::arch" "$f" | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
            echo "!! HAL 门面/mock 中出现寄存器或架构相关符号（$f）" >&2
            exit 1
        fi
        # 平台无关 HAL 不得反向依赖 Board（M1.2 分层约束）。
        if grep -nE "board::|crate::board" "$f" | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
            echo "!! HAL 门面/mock 中出现 Board 依赖（$f）" >&2
            exit 1
        fi
    done
    # M2-05：platform 层不得依赖 HAL/Board（HAL 适配器可以依赖 platform，反之不行）。
    if grep -rnE "hal::|embedded_hal|crate::board|board::" src/platform/ | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
        echo "!! platform 中出现 HAL/Board 依赖" >&2
        exit 1
    fi
    # M2：HAL 的 STM32F4 适配器不得依赖 Board（HAL 只认 Platform/Arch，Board 依赖 HAL）。
    if grep -rnE "board::|crate::board" src/hal/stm32f4/ | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
        echo "!! HAL 适配器中出现 Board 依赖" >&2
        exit 1
    fi
    echo "OK: arch/kernel 不依赖 HAL；HAL 门面与 mock 无寄存器/架构依赖；platform 不依赖 HAL/Board"
    echo "== Board/Driver 分层纯度检查（应无输出）=="
    # Driver 层不得出现平台/寄存器/芯片符号（只能依赖 hal trait）。
    if grep -rnE "platform::|stm32|qemu|0x400|0xE000|volatile|cortex_m" drivers/ | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
        echo "!! drivers 中出现平台/寄存器/芯片相关符号" >&2
        exit 1
    fi
    # M3-4-C：Driver 不得依赖 Board（分层方向 Board → Driver → HAL；驱动只认 hal trait）。
    if grep -rnE "crate::board|board::" drivers/ | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
        echo "!! drivers 中出现 Board 依赖" >&2
        exit 1
    fi
    # Board 层不得直接操作寄存器（允许引用 platform 的引脚/实例类型，不允许 volatile 地址）。
    if grep -rnE "0x400|0xE000|read_volatile|write_volatile|core::arch" boards/ | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
        echo "!! boards 中出现寄存器访问" >&2
        exit 1
    fi
    # M3-4-C：Board 不得依赖 Driver（器件连接事实用字符串名表达，不出现驱动类型/模块路径）。
    if grep -rnE "crate::drivers|drivers::" boards/ | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
        echo "!! boards 中出现 Driver 依赖" >&2
        exit 1
    fi
    # Application 层不得直接操作平台寄存器驱动或写引脚（应经 Board/HAL）。
    if grep -rnE "platform::stm32|read_volatile|write_volatile|Pin::new" applications/ | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
        echo "!! applications 中出现平台/寄存器/裸引脚声明" >&2
        exit 1
    fi
    # M1.2：Application 不得自行获取整块 Board，也不得绕过 Board/HAL 适配器直接构造硬件句柄
    # （资源只能由 runtime 注入的 Board 经 split() 得到）。
    if grep -rnE "Board::claim|Board::take|hal::stm32f4|hal::mock|board::pins|BOARD_PERIPHERALS" applications/ | grep -vE ':[[:space:]]*//!|:[[:space:]]*///'; then
        echo "!! applications 中出现自行获取 Board / 直连 HAL 适配器 / 板级原始引脚" >&2
        exit 1
    fi
    echo "OK: drivers 只依赖 HAL；boards 无寄存器访问；applications 不碰平台寄存器/裸引脚且不自行获取 Board"
    echo "== Driver 独立性：跨 ISA 编译检查（M3-4-C）=="
    # 在**非 STM32** 目标（RISC-V + QEMU virt）上打开 `hal`，让 drivers/ 真正参与编译：驱动若引用
    # `platform::stm32f4::*` / `hal::stm32f4::*` 等 STM32 专属 API 会编译失败。grep 抓不到"ISA 无关的
    # platform 类型"（如 `platform::Pin`），跨目标编译抓不到 `platform::` 抽象语义 —— 两者互补，
    # 方法验证（负例注入）见 docs/evidence/m3-4-b-driver-independence-method-2026-12-23.log。
    if command -v cargo >/dev/null 2>&1; then
        if cargo +stable check --quiet --target riscv32imac-unknown-none-elf --no-default-features \
                --features arch-riscv32,platform-qemu-virt-riscv32,hal >/tmp/kestrel-driver-indep.log 2>&1; then
            echo "OK: drivers 在 RISC-V + hal 目标上编译通过（不依赖 STM32/ARM 专属 API）"
        else
            tail -20 /tmp/kestrel-driver-indep.log >&2
            echo "!! drivers 在非 STM32 目标上编译失败（Driver 独立性检查）" >&2
            exit 1
        fi
    else
        echo "跳过跨 ISA 编译检查：找不到 cargo"
    fi
    echo
fi

if [[ "$DO_BUILD" -eq 1 ]]; then
    echo "== 构建（arch=$ARCH, profile=$PROFILE, mode=$MODE, lang=${LANG_OPT:-默认}, features=${FEATURES_CSV:-default}）=="
    BUILD_ARGS=()
    if [[ "$PROFILE" == "release" ]]; then BUILD_ARGS+=(--release); fi
    if [[ "$ARCH" == "riscv" ]]; then BUILD_ARGS+=(--target "$TARGET" --no-default-features); fi
    if [[ -n "$FEATURES_CSV" ]]; then BUILD_ARGS+=(--features "$FEATURES_CSV"); fi
    # bash 3.2 + set -u 下空数组展开会报 unbound variable（`./run.sh --check` 无额外 feature 时命中）；用条件展开规避。
    if [[ "${#BUILD_ARGS[@]}" -gt 0 ]]; then cargo +stable build "${BUILD_ARGS[@]}"; else cargo +stable build; fi
    echo
fi

if [[ ! -f "$ELF" ]]; then
    echo "找不到固件: ${ELF}（先去掉 --no-build 构建一次）" >&2
    exit 1
fi

echo "== 启动 QEMU: ${QEMU_BIN}（arch=${ARCH}）=="
if [[ "$ARCH" == "arm" ]]; then
    QEMU_ARGS=(
        -M mps2-an386
        -cpu cortex-m4
        -nographic
        -monitor none
        -semihosting-config enable=on,target=native
        -kernel "$ELF"
    )
else
    QEMU_ARGS=(
        -M virt
        -bios none
        -nographic
        -monitor none
        -kernel "$ELF"
    )
fi

if [[ "$MODE" == "neg" ]]; then
    # ---- 负向测试：期望固件打印 FAIL-FAST 后停机（所以 QEMU 不会自行退出）----
    # 判定（三条同时成立）：
    #   1. 日志里出现 ASCII 标记 "FAIL-FAST"（语言无关，见 src/lib.rs::fail_fast）；
    #   2. 日志里出现当前用例名（确认跑的是 `--neg` 指定的那个用例）；
    #   3. 日志里**没有** "NEG_NOT_DETECTED"（说明契约检查确实生效，不是静默放过）。
    # 任何一条不成立 → 失败（退出码 1）。
    NEG_LIMIT="${TIMEOUT:-4}"
    NEG_LOG="$(mktemp -t kestrel-neg.XXXXXX)"
    CLEANED=0
    cleanup() { if [[ "$CLEANED" -eq 0 ]]; then rm -f "$NEG_LOG"; CLEANED=1; fi; }
    trap cleanup EXIT

    "$QEMU_BIN" "${QEMU_ARGS[@]}" >"$NEG_LOG" 2>&1 &
    QEMU_PID=$!
    ELAPSED_TENTHS=0
    LIMIT_TENTHS=$((NEG_LIMIT * 10))
    while kill -0 "$QEMU_PID" 2>/dev/null; do
        if [[ "$ELAPSED_TENTHS" -ge "$LIMIT_TENTHS" ]]; then
            kill -INT "$QEMU_PID" 2>/dev/null || true
            break
        fi
        sleep 0.1
        ELAPSED_TENTHS=$((ELAPSED_TENTHS + 1))
    done
    set +e
    wait "$QEMU_PID" 2>/dev/null
    STATUS=$?
    set -e
    cat "$NEG_LOG"
    echo
    if grep -aq "NEG_NOT_DETECTED" "$NEG_LOG"; then
        echo "!! 负向测试失败：违约被静默接受，没有触发快速失败（回归，见 docs/known-issues.md KI-003 / KI-006）" >&2
        exit 1
    fi
    # 注意：必须匹配**行首**的 `FAIL-FAST:`（快速失败实际打印的标记）。
    # KI-026：早期用 `grep -q "FAIL-FAST"` 匹配整份日志，连"预期：…"提示行里的字面量都算数，
    # 于是固件静默自旋（没触发故障也没打印 NEG_NOT_DETECTED）会被误判为通过。
    if ! grep -aqE '^FAIL-FAST:' "$NEG_LOG"; then
        echo "!! 负向测试失败：日志里没有行首 FAIL-FAST:（固件未触发预期路径或提前退出，QEMU 退出码 ${STATUS}）" >&2
        status_record "neg:$NEG_CASE" "FAIL"
        exit 1
    fi
    case "$NEG_CASE" in
        recursive)         NEG_TOKEN="recursive-lock" ;;
        unlock-not-owner)  NEG_TOKEN="unlock-not-owner" ;;
        mpu-guard)         NEG_TOKEN="mpu-guard" ;;
        unpriv)            NEG_TOKEN="unpriv-probe" ;;
        stack-overflow)    NEG_TOKEN="stack-overflow" ;;
        usage-fault)       NEG_TOKEN="usage-fault" ;;
        *)                 NEG_TOKEN="$NEG_CASE" ;;
    esac
    if ! grep -aq "$NEG_TOKEN" "$NEG_LOG"; then
        echo "!! 负向测试失败：日志里没有用例标记 $NEG_TOKEN" >&2
        status_record "neg:$NEG_CASE" "FAIL"
        exit 1
    fi
    echo "== 负向测试（${NEG_CASE}）结束：已触发 FAIL-FAST 并停机 =="
    echo "OK: 负向测试通过"
    status_record "neg:$NEG_CASE" "FAIL-FAST ok"
    exit 0
fi

if [[ "$MODE" == "selftest" || "$MODE" == "realtime" ]]; then
    # ---- 自测 / 实时性探针：等待固件自行退出，退出码即结论 ----
    # （realtime 探针在 QEMU 上会打印“本平台没有 CPU 周期计数器”后退出 0；真实芯片的测量
    #   结果要烧录到实机后用 probe-rs attach 抓 RTT，见 docs/realtime.md。）
    LIMIT="${TIMEOUT:-30}"
    LOG="$(mktemp -t kestrel-selftest.XXXXXX)"
    CLEANED=0
    cleanup() { if [[ "$CLEANED" -eq 0 ]]; then rm -f "$LOG"; CLEANED=1; fi; }
    trap cleanup EXIT

    "$QEMU_BIN" "${QEMU_ARGS[@]}" >"$LOG" 2>&1 &
    QEMU_PID=$!
    # 看门狗：macOS 没有默认的 timeout(1)，用轮询 + kill -INT。
    ELAPSED_TENTHS=0
    LIMIT_TENTHS=$((LIMIT * 10))
    TIMED_OUT=0
    while kill -0 "$QEMU_PID" 2>/dev/null; do
        if [[ "$ELAPSED_TENTHS" -ge "$LIMIT_TENTHS" ]]; then
            kill -INT "$QEMU_PID" 2>/dev/null || true
            TIMED_OUT=1
            break
        fi
        sleep 0.1
        ELAPSED_TENTHS=$((ELAPSED_TENTHS + 1))
    done
    set +e
    wait "$QEMU_PID" 2>/dev/null
    STATUS=$?
    set -e
    cat "$LOG"
    echo
    if [[ "$TIMED_OUT" -eq 1 ]]; then
        echo "!! 自测超时（${LIMIT}s）：固件没有自行退出 —— 可能死锁/未启动完成/未调用 console::exit" >&2
        status_record "$MODE" "TIMEOUT"
        exit 124
    fi
    if [[ "$MODE" == "realtime" ]]; then
        echo "== 实时性探针结束：QEMU 退出码 $STATUS =="
        if [[ "$STATUS" -ne 0 ]]; then
            echo "!! 实时性探针失败（退出码 ${STATUS}）" >&2
            status_record "realtime" "FAIL"
            exit "$STATUS"
        fi
        echo "OK: realtime 探针结束（QEMU 无周期计数器，不做测量；实机测量见 docs/realtime.md）"
        status_record "realtime" "completed"
        exit 0
    fi
    echo "== 自测结束：QEMU 退出码 $STATUS =="
    SELFTEST_RESULT="$(grep -a "自测结果" "$LOG" 2>/dev/null | tr -d '\r' | sed -n 's/.*: *\([0-9]*\/[0-9]*\).*/\1/p' | tail -1)"
    if [[ "$STATUS" -ne 0 ]]; then
        echo "!! 自测存在失败项（退出码 ${STATUS}）" >&2
        status_record "selftest" "FAIL${SELFTEST_RESULT:+($SELFTEST_RESULT)}"
        exit "$STATUS"
    fi
    echo "OK: 自测通过"
    status_record "selftest" "${SELFTEST_RESULT:-passed}"
    exit 0
fi

if [[ "$TIMEOUT_SET" -eq 1 ]]; then
    # 演示模式：运行指定秒数后发 SIGINT，QEMU 正常退出，已打印的日志保留。
    "$QEMU_BIN" "${QEMU_ARGS[@]}" &
    QEMU_PID=$!
    trap 'kill -INT "$QEMU_PID" 2>/dev/null || true' INT TERM
    sleep "$TIMEOUT"
    kill -INT "$QEMU_PID" 2>/dev/null || true
    wait "$QEMU_PID" 2>/dev/null || true
    echo
    echo "== 运行 ${TIMEOUT}s 结束 =="
else
    exec "$QEMU_BIN" "${QEMU_ARGS[@]}"
fi
