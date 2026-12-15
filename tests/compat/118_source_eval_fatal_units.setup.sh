# Payload files for the P1.18 per-input-unit fatal/trap scoping test.
printf 'for ((;1+;)); do :; done\nprint F-NEVER\n' > f_fatal.zsh
printf "trap 'print SRC-TRAP' EXIT\nfor ((;1+;)); do :; done\nprint SRC-NEVER\n" > f_trap.zsh
printf 'print SRC-OK\n' > f_ok.zsh
printf 'print OUT-MID\nsource inner.zsh\nprint OUT-AFTER\n' > outer.zsh
printf 'for ((;1+;)); do :; done\nprint IN-NEVER\n' > inner.zsh
printf 'if\n' > f_syn.zsh
printf 'setopt errexit\nfalse\nprint ER-NEVER\n' > f_errexit.zsh
printf 'readonly zz\nzz=1\nprint RO-NEVER\n' > f_ro.zsh
printf 'f() { for ((;1+;)); do :; done; print FN-IN; }\nf\nprint F2-NEVER\n' > f_func.zsh
printf 'print "X-IN"\nexit 7\nprint "X-NEVER"\n' > x_exit.zsh
