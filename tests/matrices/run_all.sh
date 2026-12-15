#!/usr/bin/env bash
# Run every differential matrix in this directory: /bin/zsh -f (spec) vs rsh.
#
# Usage:  tests/matrices/run_all.sh [path-to-rsh]
#
# Each matrix script is self-contained (see its docstring) and exits non-zero
# on any DIFF/ZWARN (cell where rsh diverges from zsh in an undocumented way,
# or zsh itself drifts from the captured ground truth).  KNOWN cells are
# documented divergences with rsh's expected output embedded, so they are not
# failures; when a fix lands they flip to "now-FIXED" automatically.
#
# The class-A fuzzer regressions live next door and are run separately:
#   python3 tests/fuzz_regressions.py [path-to-rsh]
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RSH="${1:-}"

MATRICES=(
    whilecond_fatal_matrix.py
    typeset_id_matrix.py
    script_mode_matrix.py
    forarith_deferral_matrix.py
)

declare -a RESULTS=()
FAILED=0

for m in "${MATRICES[@]}"; do
    echo "=================================================================="
    echo "== $m"
    echo "=================================================================="
    if [ -n "$RSH" ]; then
        out="$(python3 "$HERE/$m" "$RSH" 2>&1)"
    else
        out="$(python3 "$HERE/$m" 2>&1)"
    fi
    rc=$?
    # Show the full per-case log only for failing matrices; for passing ones
    # show the summary line(s) plus anything flagged KNOWN/DIFF.
    if [ $rc -ne 0 ]; then
        printf '%s\n' "$out"
    else
        # Passing matrix: show just the summary plus any cells still flagged
        # (KNOWN = documented divergence pending a fix; DIFF/ZWARN cannot
        # occur here without flipping rc).
        printf '%s\n' "$out" | grep -E '^summary:' || true
        printf '%s\n' "$out" | grep -E '^\[(KNOWN|DIFF|ZWARN)' || true
    fi
    RESULTS+=("$m: rc=$rc")
    [ $rc -ne 0 ] && FAILED=1
    echo
done

echo "=================================================================="
echo "== run_all summary"
echo "=================================================================="
for r in "${RESULTS[@]}"; do
    echo "  $r"
done
if [ $FAILED -ne 0 ]; then
    echo "RESULT: FAIL (at least one matrix reported DIFF/ZWARN)"
    exit 1
fi
echo "RESULT: OK (all matrices clean)"
