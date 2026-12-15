#!/usr/bin/env bash
# matrix.sh — zsh 5.9 vs rsh: fatal-class errors in while/until/if conditions
# (roadmap P1.12 follow-up: the "status quirk").
#
# Condition classes:
#   a  nomatch glob         print *.zzzNoMatchX   (expansion failure, fatal)
#   b  failed ID assignment UID=7                 (uid 1001, non-root: EPERM)
#   c  readonly violation   readonly zz; zz=1     (fatal)
#   d  math parse error     ((1+))                (NOT fatal in zsh: status 2,
#                          list continues. rsh at HEAD parses ((...)) eagerly,
#                          so the whole input fails to parse; the orchestrator's
#                          P1.16 (deferred math parse) covers this class.
#                          Cells are reported but expected to mismatch until
#                          P1.16 lands; d/until loops forever in zsh, so it is
#                          compared by status only.)
#
# Constructs: while / until / if / plain top-level / while-inside-function
# Modes:      script file / -c / stdin pipe / interactive (pty)
# Trap variant: `trap 'print T' EXIT; ` prefixed (records whether T runs).
#
# Per cell: stdout and exit status must match exactly; stderr is recorded and
# wording differences are reported as INFO (not MISMATCH).
#
# Usage: ./matrix.sh [rsh-binary]     (default: target/release/rsh)

set -u
ROOT="$(cd "$(dirname "$0")" && pwd)"
RSH="${1:-${RSH:-$ROOT/target/release/rsh}}"
ZSH="${ZSH:-/bin/zsh}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

declare -a CASE_IDS CASE_CMDS
add_case() { CASE_IDS+=("$1"); CASE_CMDS+=("$2"); }

for class in a b c d; do
  case $class in
    a) PRE=""; COND='print *.zzzNoMatchX';;
    b) PRE=""; COND='UID=7';;
    c) PRE="readonly zz; "; COND='zz=1';;
    d) PRE=""; COND='((1+))';;
  esac
  for trapv in notrap trap; do
    TP=""
    if [ "$trapv" = trap ]; then TP="trap 'print T' EXIT; "; fi
    add_case "$class/while/$trapv"  "${TP}${PRE}while ${COND}; do print BODY; done; print AFTER"
    add_case "$class/until/$trapv"  "${TP}${PRE}until ${COND}; do print BODY; done; print AFTER"
    add_case "$class/if/$trapv"     "${TP}${PRE}if ${COND}; then print BODY; fi; print AFTER"
    add_case "$class/top/$trapv"    "${TP}${PRE}${COND}; print AFTER"
    add_case "$class/func/$trapv"   "${TP}f() { ${PRE}while ${COND}; do print BODY; done; }; f; print AFTER"
  done
done

pass=0; fail=0; declare -a FAILED=()

report() { # id mode verdict zrc rrc zout rout zerr rerr
  local id="$1" mode="$2" verdict="$3" zrc="$4" rrc="$5"
  local zout="$6" rout="$7" zerr="$8" rerr="$9"
  local rest trap_ran
  rest=no;  printf '%s' "$zout" | grep -q '^AFTER$' && rest=yes
  trap_ran=no; printf '%s' "$zout" | grep -q '^T$' && trap_ran=yes
  if [ "$verdict" = MATCH ]; then
    pass=$((pass + 1))
    printf 'MATCH     %-16s %-7s rc=%s rest=%s trap=%s\n' "$id" "$mode" "$zrc" "$rest" "$trap_ran"
  else
    fail=$((fail + 1))
    FAILED+=("$id/$mode")
    printf 'MISMATCH  %-16s %-7s\n' "$id" "$mode"
    printf '    zsh rc=%s out=[%s] err=[%s]\n' "$zrc" "$(printf '%s' "$zout" | tr '\n' '|')" "$(printf '%s' "$zerr" | tr '\n' '|')"
    printf '    rsh rc=%s out=[%s] err=[%s]\n' "$rrc" "$(printf '%s' "$rout" | tr '\n' '|')" "$(printf '%s' "$rerr" | tr '\n' '|')"
  fi
  if [ "$verdict" = MATCH ] && [ "$zerr" != "$rerr" ]; then
    printf '    INFO stderr differs: zsh=[%s] rsh=[%s]\n' "$(printf '%s' "$zerr" | tr '\n' '|')" "$(printf '%s' "$rerr" | tr '\n' '|')"
  fi
}

for i in "${!CASE_IDS[@]}"; do
  id="${CASE_IDS[$i]}"; cmd="${CASE_CMDS[$i]}"
  class="${id%%/*}"
  printf '%s\n' "$cmd" > "$TMP/body.zsh"

  # --- script file mode ---
  timeout 10 "$ZSH" -f "$TMP/body.zsh" >"$TMP/zo" 2>"$TMP/ze"; zrc=$?
  timeout 10 "$RSH" -f "$TMP/body.zsh" >"$TMP/ro" 2>"$TMP/re"; rrc=$?
  zout="$(cat "$TMP/zo")"; rout="$(cat "$TMP/ro")"
  zerr="$(cat "$TMP/ze")"; rerr="$(cat "$TMP/re")"
  if [ "$id" = "d/until/notrap" ] || [ "$id" = "d/until/trap" ]; then
    # infinite loop in zsh (and in rsh once math errors are deferred):
    # compare status only.
    if [ "$zrc" = "$rrc" ]; then report "$id" script MATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"
    else report "$id" script MISMATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"; fi
  elif [ "$zout" = "$rout" ] && [ "$zrc" = "$rrc" ]; then
    report "$id" script MATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"
  else
    report "$id" script MISMATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"
  fi

  # --- -c mode ---
  timeout 10 "$ZSH" -f -c "$cmd" >"$TMP/zo" 2>"$TMP/ze"; zrc=$?
  timeout 10 "$RSH" -f -c "$cmd" >"$TMP/ro" 2>"$TMP/re"; rrc=$?
  zout="$(cat "$TMP/zo")"; rout="$(cat "$TMP/ro")"
  zerr="$(cat "$TMP/ze")"; rerr="$(cat "$TMP/re")"
  if [ "$id" = "d/until/notrap" ] || [ "$id" = "d/until/trap" ]; then
    if [ "$zrc" = "$rrc" ]; then report "$id" "-c" MATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"
    else report "$id" "-c" MISMATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"; fi
  elif [ "$zout" = "$rout" ] && [ "$zrc" = "$rrc" ]; then
    report "$id" "-c" MATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"
  else
    report "$id" "-c" MISMATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"
  fi

  # --- stdin (pipe) mode ---
  timeout 10 "$ZSH" -f < "$TMP/body.zsh" >"$TMP/zo" 2>"$TMP/ze"; zrc=$?
  timeout 10 "$RSH" -f < "$TMP/body.zsh" >"$TMP/ro" 2>"$TMP/re"; rrc=$?
  zout="$(cat "$TMP/zo")"; rout="$(cat "$TMP/ro")"
  zerr="$(cat "$TMP/ze")"; rerr="$(cat "$TMP/re")"
  if [ "$id" = "d/until/notrap" ] || [ "$id" = "d/until/trap" ]; then
    if [ "$zrc" = "$rrc" ]; then report "$id" stdin MATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"
    else report "$id" stdin MISMATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"; fi
  elif [ "$zout" = "$rout" ] && [ "$zrc" = "$rrc" ]; then
    report "$id" stdin MATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"
  else
    report "$id" stdin MISMATCH "$zrc" "$rrc" "$zout" "$rout" "$zerr" "$rerr"
  fi
done

# --- interactive (pty) mode: batched, one process pair for all cases ---
{
  printf '['
  for i in "${!CASE_IDS[@]}"; do
    [ "$i" -gt 0 ] && printf ','
    printf '{"id": "%s", "cmds": ["%s"]}' "${CASE_IDS[$i]}" "${CASE_CMDS[$i]}"
  done
  printf ']\n'
} > "$TMP/pty_cases.json"

python3 "$ROOT/matrix_pty.py" "$ZSH" "$TMP/pty_cases.json" > "$TMP/z_pty.txt" 2>"$TMP/z_pty.err"
python3 "$ROOT/matrix_pty.py" "$RSH" "$TMP/pty_cases.json" > "$TMP/r_pty.txt" 2>"$TMP/r_pty.err"

python3 - "$TMP/z_pty.txt" "$TMP/r_pty.txt" <<'PYEOF' > "$TMP/pty_summary.tsv"
import json, sys

def load(path):
    res = {}
    with open(path) as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            o = json.loads(line)
            res[o["id"]] = o
    return res

z = load(sys.argv[1])
r = load(sys.argv[2])
for cid in z:
    if cid not in r:
        continue
    zo, ro = z[cid], r[cid]
    zl = "|".join(zo["lines"])
    rl = "|".join(ro["lines"])
    zrc, rrc = zo["rc"], ro["rc"]
    # d/until loops forever: status-only comparison (both should be killed).
    # Other cells: extracted result lines + status must match.
    if cid.startswith("d/until"):
        ok = zrc == rrc
    else:
        ok = zl == rl and zrc == rrc
    print("MATCH" if ok else "MISMATCH", cid, zrc, rrc, zl, rl, sep="\t")
PYEOF

while IFS=$'\t' read -r verdict cid zrc rrc zlines rlines; do
  rest=no;  printf '%s\n' "$zlines" | grep -qx AFTER && rest=yes
  trap_ran=no; printf '%s\n' "$zlines" | grep -qx T && trap_ran=yes
  if [ "$verdict" = MATCH ]; then
    pass=$((pass + 1))
    printf 'MATCH     %-16s %-7s rc=%s rest=%s trap=%s\n' "$cid" pty "$zrc" "$rest" "$trap_ran"
  else
    fail=$((fail + 1))
    FAILED+=("$cid/pty")
    printf 'MISMATCH  %-16s %-7s\n' "$cid" pty
    printf '    zsh rc=%s lines=[%s]\n' "$zrc" "$zlines"
    printf '    rsh rc=%s lines=[%s]\n' "$rrc" "$rlines"
  fi
done < "$TMP/pty_summary.tsv"

echo
echo "matrix: $pass matched, $fail mismatched"
if [ "$fail" -gt 0 ]; then
  printf 'failed: %s\n' "${FAILED[*]}"
fi
