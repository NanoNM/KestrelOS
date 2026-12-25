#!/usr/bin/env bash
# KestrelOS 状态自动化（SSOT 第二步）：校验 / 生成 STATUS.md，汇总测试结果，扫描陈旧数字与失效链接。
#
# 用法：
#   ./scripts/status.sh                 # = --check（默认）
#   ./scripts/status.sh --check         # 校验（CI 门禁）：AUTOGEN 是否最新 + 是否有陈旧测试数字/失效链接/未登记结果
#   ./scripts/status.sh --write         # 重新生成 STATUS.md 的 AUTOGEN 区块（分支/Commit/版本/时间/最近结果）
#   ./scripts/status.sh --record k=v…   # 追加一条测试结果到 docs/evidence/results.jsonl（hw.sh / run.sh 自动调用）
#   ./scripts/status.sh --aggregate     # 打印各平台最近结果（按 results.jsonl）并可 --write 一并写入 AUTOGEN
#   ./scripts/status.sh --candidates    # 列出"陈旧测试数字"候选（不做判定，供人工确认后清理）
#   ./scripts/status.sh --strict        # 与 --check 相同，但陈旧数字/失效链接也判失败（exit 1）
#
# 约定（见 docs/testing.md、STATUS.md 顶部特别规定）：
#   - 测试数字只在 STATUS.md（唯一权威）与历史记录（known-issues §3、端口日志、evidence/、checkpoint、handover）中出现；
#   - 其它"当前"文档（README、development-roadmap、testing、architecture、hw.sh 注释）不得写死断言数量；
#   - 每条结果绑定：日期 / commit / 构建 / 平台 / 模式 / 结论 / 日志路径（results.jsonl 为机器记录）。

set -uo pipefail
cd "$(dirname "$0")/.."

STATUS_FILE="STATUS.md"
RESULTS="docs/evidence/results.jsonl"
BEGIN="<!-- STATUS:AUTOGEN:BEGIN -->"
END="<!-- STATUS:AUTOGEN:END -->"

# 允许出现测试数字的"历史/证据"文件（其余当前文档不得写死数字）
HISTORICAL_RE='^(docs/(known-issues\.md|context-checkpoint\.md|kernel-completion-plan\.md|.*-port-log\.md|ki-031-reproduction\.md|evidence/|logs/|realtime.*\.md|hardware-validation\.md|flight-controller-roadmap\.md)|KestrelOS_handover\.md|STATUS\.md|CHANGELOG\.md)$'
# "写死断言数量"的形态：N/N 且同行含"自测/断言/通过/passed"（避免误报 PLL 分频比、APB1 /4 之类）
NUM_RE='[0-9]{1,3}/[0-9]{1,3}.*(自测|断言|通过|passed)|(自测|断言|通过|passed).*[0-9]{1,3}/[0-9]{1,3}'
# 当前文档（不得写死数量）
CURRENT_DOCS=(README.md docs/development-roadmap.md docs/testing.md docs/architecture.md hw.sh run.sh scripts/hw.sh)

now() { date '+%Y-%m-%d %H:%M (Asia/Shanghai)'; }
git_branch() { git rev-parse --abbrev-ref HEAD 2>/dev/null || echo unknown; }
git_short() { git rev-parse --short HEAD 2>/dev/null || echo unknown; }
git_full() { git rev-parse HEAD 2>/dev/null || echo unknown; }
cargo_version() { awk -F'"' '/^version *=/{print $2; exit}' Cargo.toml; }

aggregate() { # 从 results.jsonl 取每个 (platform,build,mode) 的最后一条
    [[ -f "$RESULTS" ]] || { echo "（无记录文件 ${RESULTS}）"; return 0; }
    python3 - "$RESULTS" <<'PY'
import json,sys
rows=[]
for line in open(sys.argv[1],encoding='utf-8'):
    line=line.strip()
    if not line: continue
    try: rows.append(json.loads(line))
    except Exception: pass
order={}
for r in rows:
    k=(r.get('platform','?'), r.get('build','?'), r.get('mode','?'))
    order[k]=r
for k,r in order.items():
    print(f"- {k[0]} / {k[1]} / {k[2]}：{r.get('result','?')}（commit {r.get('commit','?')}，{r.get('date','?')}，日志 `{r.get('log','—')}`）")
PY
}

autogen_block() {
    local commit_short commit_full branch ver ts
    commit_short=$(git_short); commit_full=$(git_full); branch=$(git_branch); ver=$(cargo_version); ts=$(now)
    echo "$BEGIN"
    echo "- 状态生成时间：$ts"
    echo "- 分支：\`$branch\`"
    echo "- Commit（区块生成时的 HEAD 快照）：\`$commit_short\`（\`$commit_full\`）；之后的 docs-only 提交不改变被测源码 commit（见 §1）"
    echo "- 版本：\`$ver\`（无 git tag；正式发布时在 \`CHANGELOG.md\` 建条目并打 tag）"
    echo "- 权威入口：\`STATUS.md\`（本文件）"
    echo "- 最近测试结果（来自 \`$RESULTS\`，机器记录，仅供参照；§3–§6 为人工整理的行）："
    aggregate | sed 's/^/    /'
    echo "$END"
}

write_autogen() {
    [[ -f "$STATUS_FILE" ]] || { echo "!! 找不到 $STATUS_FILE" >&2; exit 1; }
    local tmp; tmp=$(mktemp -t kestrel-status.XXXXXX)
    autogen_block > "$tmp.block"
    python3 - "$STATUS_FILE" "$tmp.block" <<'PY'
import sys
path, block = sys.argv[1], sys.argv[2]
s = open(path, encoding='utf-8').read()
b = open(block, encoding='utf-8').read().rstrip('\n')
B, E = '<!-- STATUS:AUTOGEN:BEGIN -->', '<!-- STATUS:AUTOGEN:END -->'
if B not in s or E not in s:
    sys.stderr.write('!! STATUS.md 缺少 AUTOGEN 标记\n'); sys.exit(1)
i = s.index(B); j = s.index(E) + len(E)
open(path, 'w', encoding='utf-8').write(s[:i] + b + s[j:])
print('OK: STATUS.md AUTOGEN 区块已更新')
PY
    rm -f "$tmp" "$tmp.block"
}

check_autogen_fresh() {
    # AUTOGEN 里的 commit 快照是否 == HEAD（docs-only 提交后会变旧 → 提示 --write）
    local head
    head=$(git_short)
    local in_block
    in_block=$(python3 - "$STATUS_FILE" <<'PY'
import sys
s=open(sys.argv[1],encoding='utf-8').read()
B,E='<!-- STATUS:AUTOGEN:BEGIN -->','<!-- STATUS:AUTOGEN:END -->'
if B not in s or E not in s: print('MISSING'); raise SystemExit
print(s[s.index(B):s.index(E)])
PY
)
    if [[ "$in_block" == "MISSING" ]]; then
        echo "!! STATUS.md 缺少 AUTOGEN 标记（应含 $BEGIN … ${END}）"; return 1
    fi
    local snap
    snap=$(printf '%s\n' "$in_block" | sed -n 's/.*Commit（区块生成时的 HEAD 快照）：`\([0-9a-f]\{7,\}\)`.*/\1/p' | head -1)
    if [[ -z "$snap" ]]; then
        echo "!! AUTOGEN 区块里找不到 commit 快照行"; return 1
    fi
    if [[ "$snap" != "$head" ]]; then
        if git merge-base --is-ancestor "$snap" HEAD 2>/dev/null \
           && [[ -z "$(git diff --name-only "$snap" HEAD -- src Cargo.toml Cargo.lock build.rs user link link-riscv32.x .cargo platform 2>/dev/null)" ]]; then
            echo "OK: AUTOGEN 快照（${snap}）之后的提交只涉及文档/脚本，被测源码未变（HEAD ${head}）"
        else
            echo "!! AUTOGEN 快照（${snap}）落后于源码变更（HEAD ${head}）→ 请跑 ./scripts/status.sh --write"
            return 1
        fi
    else
        echo "OK: AUTOGEN 快照与 HEAD 一致（${head}）"
    fi
}

list_numeric_candidates() {
    local f
    for f in "${CURRENT_DOCS[@]}"; do
        [[ -f "$f" ]] || continue
        # 跳过显式标注"不写死/历史/当时/NOT VERIFIED"的行
        grep -anE "$NUM_RE" "$f" 2>/dev/null \
            | grep -av '不写死\|历史\|当时\|时点\|旧基线\|NOT VERIFIED\|见 STATUS\|STATUS.md\|计数见\|COUNT' \
            | grep -avE '^[0-9]+:\| 20[0-9]{2}-' \
            | sed "s|^|$f:|"
    done
}

check_numeric() {
    local out; out=$(list_numeric_candidates)
    if [[ -n "$out" ]]; then
        echo "!! 以下「当前文档」写死了测试数量（应改为指向 STATUS.md 或标注为历史）："
        printf '%s\n' "$out" | sed 's/^/   /'
        return 1
    fi
    echo "OK: 当前文档未写死测试数量"
}

check_links() {
    local bad=0 f target
    for f in STATUS.md README.md docs/testing.md docs/development-roadmap.md docs/hardware-validation.md docs/hardware-validation.md; do
        [[ -f "$f" ]] || continue
        local dir; dir=$(dirname "$f")
        # 提取 markdown 相对链接（排除 http/https/#锚点/绝对路径）
        while read -r target; do
            [[ -z "$target" ]] && continue
            case "$target" in http*|\#*|/*) continue ;; esac
            local resolved="$dir/${target%%#*}"
            if [[ ! -e "$resolved" ]]; then
                echo "!! $f 里的链接失效：${target}（解析为 ${resolved}）"
                bad=1
            fi
        done < <(grep -oE '\]\([^)]+\)' "$f" | sed 's/^](//; s/)$//' | sort -u)
    done
    # STATUS 里引用的 evidence 路径
    while read -r ev; do
        [[ -z "$ev" ]] && continue
        case "$ev" in
            *"*"*) compgen -G "$ev" >/dev/null || { echo "!! STATUS.md 引用的证据通配不存在：$ev"; bad=1; } ;;
            *)     [[ -e "$ev" ]] || { echo "!! STATUS.md 引用的证据文件不存在：$ev"; bad=1; } ;;
        esac
    done < <(grep -oE 'docs/evidence/[A-Za-z0-9._*-]+' STATUS.md | sort -u)
    if [[ "$bad" -eq 1 ]]; then return 1; fi
    echo "OK: 链接与证据路径均存在"
}

check_results_represented() {
    [[ -f "$RESULTS" ]] || { echo "OK: 无 results.jsonl（跳过结果一致性检查）"; return 0; }
    local rc=0
    python3 - "$RESULTS" "$STATUS_FILE" <<'PY'
import json,sys
results,status=sys.argv[1],sys.argv[2]
s=open(status,encoding='utf-8').read()
missing=[]
for line in open(results,encoding='utf-8'):
    line=line.strip()
    if not line: continue
    try: r=json.loads(line)
    except Exception: continue
    commit=r.get('commit',''); res=str(r.get('result',''))
    if not commit: continue
    if 'superseded' in res or '历史' in str(r.get('note','')): continue
    numeric = all(ch.isdigit() or ch=='/' for ch in res) and '/' in res
    # ARCH-PORT-001 S1（P-21）：无日志记录（临时日志未保存）不得作为证据。
    logv = str(r.get('log',''))
    if logv == '(临时日志，未保存)':
        missing.append(f"{r.get('platform','?')} {r.get('build','?')} {r.get('mode','?')} → {res}（commit {commit}）：无日志（临时日志未保存）")
        continue
    if commit not in s or (numeric and res not in s):
        missing.append(f"{r.get('platform','?')} {r.get('build','?')} {r.get('mode','?')} → {res}（commit {commit}）")
if missing:
    print('!! 以下已记录的测试结果没有出现在 STATUS.md 或缺少日志（需人工补行 / 补日志 / 删除无日志记录）：')
    for m in missing: print('   '+m)
    raise SystemExit(1)
print('OK: results.jsonl 中每条结果都能在 STATUS.md 找到（commit+结果），且没有无日志记录')
PY
}

check_chip_map() {
    if [[ -x "scripts/chip-map.sh" ]]; then
        if bash scripts/chip-map.sh --verify; then
            return 0
        fi
    else
        echo "!! 找不到或不可执行 scripts/chip-map.sh"
        return 1
    fi
    return 1
}

record() {
    # --record platform=f407 build=release mode=selftest result=40/40 log=docs/evidence/x.log [note=...]
    local platform="" build="" mode="" result="" log="" note="" commit="" date="" kv
    for kv in "$@"; do
        case "$kv" in
            platform=*) platform=${kv#*=} ;;
            build=*)    build=${kv#*=} ;;
            mode=*)     mode=${kv#*=} ;;
            result=*)   result=${kv#*=} ;;
            log=*)      log=${kv#*=} ;;
            note=*)     note=${kv#*=} ;;
            commit=*)   commit=${kv#*=} ;;
            date=*)     date=${kv#*=} ;;
            *) ;;
        esac
    done
    [[ -z "$commit" ]] && commit=$(git_short)
    [[ -z "$date" ]] && date=$(date '+%Y-%m-%d')
    mkdir -p docs/evidence
    printf '{"platform":"%s","build":"%s","mode":"%s","result":"%s","commit":"%s","date":"%s","log":"%s","note":"%s"}\n' \
        "${platform:-unknown}" "${build:-unknown}" "${mode:-unknown}" "${result:-unknown}" "$commit" "$date" "$log" "$note" >> "$RESULTS"
    echo "OK: 已记录 → ${RESULTS}（$platform/$build/$mode = ${result}，commit ${commit}）"
    # 同步刷新 STATUS.md 的 AUTOGEN 区块（最近结果一览）
    write_autogen >/dev/null 2>&1 || true
}

MODE_ARG="${1:---check}"
case "$MODE_ARG" in
    --check)
        rc=0
        check_autogen_fresh || rc=1
        check_numeric || rc=1
        check_links || rc=1
        check_results_represented || rc=1
        check_chip_map || rc=1
        exit "$rc"
        ;;
    --strict)
        rc=0
        check_autogen_fresh || rc=1
        check_numeric || rc=1
        check_links || rc=1
        check_results_represented || rc=1
        check_chip_map || rc=1
        exit "$rc"
        ;;
    --write)
        write_autogen
        ;;
    --aggregate)
        aggregate
        ;;
    --candidates)
        list_numeric_candidates
        ;;
    --record)
        shift || true
        record "$@"
        ;;
    -h|--help)
        awk 'NR>=2 { if ($0 !~ /^#/) exit; print }' "$0"; exit 0
        ;;
    *)
        echo "未知参数：${MODE_ARG}（用 --help）" >&2; exit 2
        ;;
esac
