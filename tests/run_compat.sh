#!/usr/bin/env bash
# Differential compatibility harness: every tests/compat/*.zsh case is run
# under zsh and rsh in identical fresh temp dirs; stdout and exit status must
# match exactly.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RSH="${RSH:-$ROOT/target/release/rsh}"
ZSH="${ZSH:-/bin/zsh}"
FILTER="${1:-}"

pass=0
fail=0
failed_names=()

for f in "$ROOT"/tests/compat/*.zsh; do
    name="$(basename "$f")"
    if [ -n "$FILTER" ] && [[ "$name" != *"$FILTER"* ]]; then
        continue
    fi
    t1="$(mktemp -d)"
    t2="$(mktemp -d)"
    setup="${f%.zsh}.setup.sh"
    if [ -f "$setup" ]; then
        (cd "$t1" && bash "$setup")
        (cd "$t2" && bash "$setup")
    fi
    envfile="${f%.zsh}.env"
    if [ -f "$envfile" ]; then
        out1="$( . "$envfile"; cd "$t1" && "$ZSH" -f "$f" 2>/dev/null )"
        st1=$?
        out2="$( . "$envfile"; cd "$t2" && "$RSH" "$f" 2>/dev/null )"
        st2=$?
    else
        out1="$(cd "$t1" && "$ZSH" -f "$f" 2>/dev/null)"
        st1=$?
        out2="$(cd "$t2" && "$RSH" "$f" 2>/dev/null)"
        st2=$?
    fi
    rm -rf "$t1" "$t2"
    if [ "$out1" = "$out2" ] && [ "$st1" = "$st2" ]; then
        pass=$((pass + 1))
    else
        fail=$((fail + 1))
        failed_names+=("$name")
        echo "FAIL: $name (zsh status $st1, rsh status $st2)"
        diff <(printf '%s\n' "$out1") <(printf '%s\n' "$out2") | head -20 | sed 's/^/    /'
    fi
done

echo
echo "compat: $pass passed, $fail failed"
if [ "$fail" -gt 0 ]; then
    printf 'failed: %s\n' "${failed_names[*]}"
    exit 1
fi
