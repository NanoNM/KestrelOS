#!/usr/bin/env bash
# KestrelOS 芯片映射：只维护一份 chip -> feature/board/probe-rs 映射。

chip_map_table() {
    cat <<'EOF'
f405|stm32f405|STM32F405RG|platform-stm32f405|board-kestrel-f405|thumbv7em-none-eabihf|f405
f407|stm32f407|STM32F407VE|platform-stm32f407|board-kestrel-f405|thumbv7em-none-eabihf|f407
h743|stm32h743|STM32H743ZI|platform-stm32h743||thumbv7em-none-eabihf|h743
qemu-arm|qemu-mps2-an386||platform-qemu-mps2-an386|board-qemu-mock||qemu-arm
qemu-riscv|qemu-virt-riscv32||platform-qemu-virt-riscv32|board-qemu-mock||qemu-riscv
f4|stm32f4||platform-stm32f4|||f4
EOF
}

chip_map() {
    local chip="${1:-}"
    local row name alias probe feature board target log_name rest
    while IFS='|' read -r name alias probe feature board target log_name rest; do
        if [[ "$chip" == "$name" || "$chip" == "$alias" ]]; then
            CHIP_LOG_NAME="$log_name"
            PROBE_CHIP="$probe"
            PLATFORM_FEATURE="$feature"
            BOARD_FEATURE="$board"
            TARGET="$target"
            return 0
        fi
    done < <(chip_map_table)
    echo "--chip 只支持 f405、f407 或 h743" >&2
    return 2
}

chip_map_verify() {
    local cargo="Cargo.toml"
    [[ -f "$cargo" ]] || { echo "!! 找不到 $cargo" >&2; return 1; }

    local rc=0
    local feature board row
    local cargo_features
    cargo_features="$(sed -n 's/^[-a-zA-Z0-9_]* *=.*//p' "$cargo")"
    cargo_features="$(awk -F= '/^[[:space:]]*[a-zA-Z0-9_-]+[[:space:]]*=/{gsub(/[[:space:]]/, "", $1); print $1}' "$cargo")"

    while IFS='|' read -r _ _ _ feature board _ _ _; do
        [[ -n "$feature" ]] || continue
        if ! printf '%s\n' "$cargo_features" | grep -Fxq "$feature"; then
            echo "!! 映射表中的 feature 缺少 Cargo.toml 声明：$feature"
            rc=1
        fi
        if [[ -n "$board" ]] && ! printf '%s\n' "$cargo_features" | grep -Fxq "$board"; then
            echo "!! 映射表中的 Board feature 缺少 Cargo.toml 声明：$board"
            rc=1
        fi
    done < <(chip_map_table)

    while IFS= read -r feature; do
        [[ -n "$feature" ]] || continue
        case "$feature" in
            platform-*|board-*)
                if ! chip_map_table | cut -d'|' -f4-5 | grep -Eq "(^|\\|)$feature(\\||$)"; then
                    echo "!! Cargo.toml feature 未登记到映射表：$feature"
                    rc=1
                fi
                ;;
        esac
    done < <(printf '%s\n' "$cargo_features")

    if [[ "$rc" -eq 0 ]]; then
        echo "OK: 芯片映射与 Cargo.toml 一致"
    fi
    return "$rc"
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    case "${1:-}" in
        --verify) chip_map_verify ;;
        --table) chip_map_table ;;
        *) echo "用法：chip-map.sh --verify|--table" >&2; exit 2 ;;
    esac
fi
