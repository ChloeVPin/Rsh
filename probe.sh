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
# P1.18 probe matrix: each driver runs under (a) zsh script mode, (b) zsh -c,
# (c) rsh script mode, (d) rsh -c. Payload files live in this dir.
pass=0; fail=0
probe() {
  local desc="$1" driver="$2"
  printf '%s\n' "$driver" > drv.zsh
  local zo zo_st ro ro_st
  zo=$(zsh -f drv.zsh 2>z.err); zo_st=$?
  ro=$("$RSH" -f drv.zsh 2>r.err); ro_st=$?
  local zc zc_st rc rc_st
  zc=$(zsh -f -c "$driver" 2>z.err); zc_st=$?
  rc=$("$RSH" -f -c "$driver" 2>r.err); rc_st=$?
  local ok=1
  [[ "$zo" == "$ro" ]] || ok=0
  [[ "$zo_st" == "$ro_st" ]] || ok=0
  [[ "$zc" == "$rc" ]] || ok=0
  [[ "$zc_st" == "$rc_st" ]] || ok=0
  if (( ok )); then pass=$((pass+1)); printf 'PASS %-24s\n' "$desc"
  else
    fail=$((fail+1)); printf 'FAIL %-24s\n' "$desc"
    printf '  zsh-script st=%s out=%q\n' "$zo_st" "$zo"
    printf '  rsh-script st=%s out=%q\n' "$ro_st" "$ro"
    printf '  zsh -c     st=%s out=%q\n' "$zc_st" "$zc"
    printf '  rsh -c     st=%s out=%q\n' "$rc_st" "$rc"
  fi
}
probe 'source-last'        'source f_fatal.zsh'
probe 'source-then-more'   'print BEFORE; source f_fatal.zsh; print AFTER; print st=$?'
probe 'source-trap-in'     'trap "print MAIN-TRAP" EXIT; source f_trap.zsh; print AFTER'
probe 'trap-out-src-fatal' "trap 'print MAIN-TRAP' EXIT
source f_fatal.zsh
print AFTER"
probe 'nested-source'      'print BEFORE; source outer.zsh; print AFTER; print st=$?'
probe 'func-wrap-source'   'g() { source f_fatal.zsh; print FN-AFTER; }; g; print TOP; print st=$?'
probe 'func-wrap-eval'     "g() { eval 'for ((;1+;)); do :; done'; print FN-AFTER; }; g; print TOP; print st=\$?"
probe 'eval-top'           "eval 'for ((;1+;)); do :; done'
print TOP; print st=\$?"
probe 'eval-multi'         "g() { eval 'print A; for ((;1+;)); do :; done; print B'; print FN-AFTER; }; g; print TOP; print st=\$?"
probe 'dot-vs-source'      'print BEFORE; . f_fatal.zsh; print AFTER; print st=$?'
probe 'src-func-fatal'     'source f_func.zsh; print AFTER; print st=$?'
probe 'source-ok-status'   'source f_ok.zsh; print st=$?'
probe 'src-then-exit0'     'source f_ok.zsh
source f_fatal.zsh
print NEVER'
echo "PASS=$pass FAIL=$fail"
