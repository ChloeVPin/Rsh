#!/bin/bash
ROOT="$(cd "$(dirname "$0")" && pwd)"
RSH="${RSH:-$ROOT/target/release/rsh}"
# Payload files (self-contained; regenerates them next to this script).
cd "$(dirname "$0")"
mkdir -p p118_payload && cd p118_payload
printf 'for ((;1+;)); do :; done\nprint F-NEVER\n' > f_fatal.zsh
printf "trap 'print SRC-TRAP' EXIT\nfor ((;1+;)); do :; done\nprint SRC-NEVER\n" > f_trap.zsh
printf 'print SRC-OK\n' > f_ok.zsh
printf 'print OUT-MID\nsource inner.zsh\nprint OUT-AFTER\n' > outer.zsh
printf 'for ((;1+;)); do :; done\nprint IN-NEVER\n' > inner.zsh
printf 'if\n' > f_syn.zsh
printf 'setopt errexit\nfalse\nprint ER-NEVER\n' > f_errexit.zsh
printf 'false\nprint NEVER\n' > f_errexit2.zsh
printf 'readonly zz\nzz=1\nprint RO-NEVER\n' > f_ro.zsh
printf 'f() { for ((;1+;)); do :; done; print FN-IN; }\nf\nprint F2-NEVER\n' > f_func.zsh
printf "eval 'for ((;1+;)); do :; done'\nprint S-AFTER\n" > f_ev.zsh
printf 'setopt nounset\nprint $nope\nprint NEVER\n' > f_unbound.zsh
printf 'print BE\nexit 7\nprint AF\n' > f_exit.zsh
mkdir -p pathdir && printf 'print PATHFOUND\n' > pathdir/pf.zsh
# Full P1.18 cell comparison: zsh vs rsh, stdout+status, script and -c modes.
pass=0; fail=0
cell() {
  local desc="$1"; local arg="$2"
  local zo zo_st ro ro_st zc zc_st rc rc_st
  if [[ "$arg" == FILE:* ]]; then
    printf '%s\n' "${arg#FILE:}" > drv.zsh
    zo=$(zsh -f drv.zsh 2>/dev/null); zo_st=$?
    ro=$("$RSH" -f drv.zsh 2>/dev/null); ro_st=$?
    zc=""; zc_st=0; rc=""; rc_st=0
  else
    zo=$(zsh -f -c "$arg" 2>/dev/null); zo_st=$?
    ro=$("$RSH" -f -c "$arg" 2>/dev/null); ro_st=$?
    printf '%s\n' "$arg" > drv.zsh
    zc=$(zsh -f drv.zsh 2>/dev/null); zc_st=$?
    rc=$("$RSH" -f drv.zsh 2>/dev/null); rc_st=$?
  fi
  if [[ "$zo" == "$ro" && "$zo_st" == "$ro_st" && ( -z "$zc" || ( "$zc" == "$rc" && "$zc_st" == "$rc_st" ) ) ]]; then
    pass=$((pass+1)); printf 'PASS %s\n' "$desc"
  else
    fail=$((fail+1)); printf 'FAIL %s\n  zsh-c  st=%s %q\n  rsh-c  st=%s %q\n  zsh-s  st=%s %q\n  rsh-s  st=%s %q\n' \
      "$desc" "$zo_st" "$zo" "$ro_st" "$ro" "$zc_st" "$zc" "$rc_st" "$rc"
  fi
}
cell 'source-last'        "'source f_fatal.zsh'"
cell 'source-then-more'   "'print BEFORE; source f_fatal.zsh; print AFTER; print st=\$?'"
cell 'source-trap-in'     "\"trap 'print MAIN-TRAP' EXIT; source f_trap.zsh; print AFTER\""
cell 'trap-out-src-fatal' "FILE:trap 'print MAIN-TRAP' EXIT
source f_fatal.zsh
print AFTER"
cell 'nested-source'      "'print BEFORE; source outer.zsh; print AFTER; print st=\$?'"
cell 'func-wrap-source'   "'g() { source f_fatal.zsh; print FN-AFTER; }; g; print TOP; print st=\$?'"
cell 'func-wrap-eval'     "\"g() { eval 'for ((;1+;)); do :; done'; print FN-AFTER; }; g; print TOP; print st=\\\$?\""
cell 'eval-top'           "\"eval 'for ((;1+;)); do :; done'
print TOP; print st=\\\$?\""
cell 'eval-multi'         "\"g() { eval 'print A; for ((;1+;)); do :; done; print B'; print FN-AFTER; }; g; print TOP; print st=\\\$?\""
cell 'dot-vs-source'      "'print BEFORE; . f_fatal.zsh; print AFTER; print st=\$?'"
cell 'src-func-fatal'     "'source f_func.zsh; print AFTER; print st=\$?'"
cell 'source-ok-status'   "'source f_ok.zsh; print st=\$?'"
cell 'src-then-exit0'     "FILE:source f_ok.zsh
source f_fatal.zsh
print NEVER"
cell 'eval-trap-c'        "\"trap 'print T' EXIT; eval 'for ((;1+;)); do :; done'; print AFTER\""
cell 'source-parse-err'   "'source f_syn.zsh; print AFTER; st=\$?; print ST=\$st'"
cell 'source-parse-last'  "'source f_syn.zsh'"
cell 'subshell-source'    "'( source f_fatal.zsh; print OUT ); print AFTER'"
cell 'func-in-eval'       "\"ff() { for ((;1+;)); do :; done; print FF-IN }; eval 'ff; print EV-B'; print TOP\""
cell 'eval-in-source'     "'source f_ev.zsh; print AFTER'"
cell 'script-parse-err'   "FILE:if"
cell 'st-source-last'     "'source f_fatal.zsh; print X' "
cell 'st-eval'            "\"eval 'for ((;1+;)); do :; done'; st=\\\$?; print ST=\\\$st\""
cell 'and-chain'          "'true && source f_fatal.zsh && print X; print Y'"
cell 'or-chain'           "'source f_fatal.zsh || print OR'"
cell 'exit-in-source'     "'source f_exit.zsh; print AFTER'"
cell 'errexit-in-source'  "'source f_errexit.zsh; print AFTER; st=\$?; print ST=\$st'"
cell 'errexit-out-source' "'setopt errexit; source f_errexit2.zsh; print AFTER'"
cell 'readonly-in-source' "'source f_ro.zsh; print AFTER; st=\$?; print ST=\$st'"
cell 'getopts-ro-source'  "'source f_go.zsh; print AFTER; st=\$?; print ST=\$st'"
cell 'nounset-in-source'  "'source f_unbound.zsh; print AFTER'"
cell 'triple-nested'      "FILE:source a.zsh
print TOP"
echo "PASS=$pass FAIL=$fail"
