# P1.16: `((...))` arithmetic-command syntax errors are deferred to
# execution: only that command fails (status 2) and the script continues
# (zsh 5.9). By contrast, arithmetic *expansion* `$((...))` errors and
# `for ((...))` header errors stay fatal (they abort the rest of the input
# with status 1) — checked in the separate contained probes below.
print ONE
((1+))
print "st=$?"
((foo+))
print "st2=$?"
((1/0))
print "st3=$?"
((0))
print "st4=$?"
((1))
print "st5=$?"
print TWO
for ((i=0;i<3;i++)); do print "loop=$i"; done
x=$((2+3))
print "x=$x"
# Fatal contrasts, each contained so the script can continue:
(print $((1+)); print UNREACHED1)
print "after-expand-fatal st=$?"
(for ((i=0;i<1+;i++)); do print W; done; print UNREACHED2)
print "after-for-fatal st=$?"