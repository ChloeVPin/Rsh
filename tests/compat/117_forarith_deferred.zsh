# for ((init;cond;step)) header errors are deferred to execution (roadmap
# P1.16). Parse errors in any header part are reported only when that part is
# reached, and BOTH parse and eval errors are fatal in non-interactive shells:
# they abort the rest of the list/script (status 1). Each fatal case is
# contained in a subshell so this script can end normally and still show
# MAIN-EXIT. Normal loops, break/continue and loop status are unchanged.
trap "print MAIN-EXIT" EXIT
print "start"

# Step parse error: first iteration runs, error at step time, rest aborted.
( for ((i=0;i<2;i++1)); do print "S-W"; done; print "S-NEVER" ); print "S-AFTER st=$?"

# Cond parse error: reported before any body run.
( for ((i=0;i<1+;)); do print "C-W"; done; print "C-NEVER" ); print "C-AFTER st=$?"

# Init parse error: reported before the first cond evaluation.
( for ((i=1+;i<2;i++)); do print "I-W"; done; print "I-NEVER" ); print "I-AFTER st=$?"

# Eval (division by zero) errors are fatal too, at each part's own point.
( for ((i=0;i<1/0;i++)); do print "D-C-W"; done; print "D-C-NEVER" ); print "D-C-AFTER st=$?"
( for ((i=1/0;i<2;i++)); do print "D-I-W"; done ); print "D-I-AFTER st=$?"
( x=1/0; for ((i=0;i<2;i=x)); do print "D-S-W"; done ); print "D-S-AFTER st=$?"

# A fatal in a nested loop aborts the outer body and everything after.
( for ((i=0;i<3;i++)); do print "N-A"; for ((;1+;)); do :; done; print "N-B"; done ); print "N-AFTER st=$?"

# Fatal inside a function aborts the caller's list.
f() { for ((i=1+;1;)); do :; done; print "F-IN"; }
( f; print "F-AFTER" ); print "F-OUTER st=$?"

# Normal behavior unchanged: iteration count, break, continue, status.
( for ((i=0;i<3;i++)); do print "L-N"; done ); print "L-AFTER st=$?"
( for ((i=0;i<3;i++)); do print "L-B"; break; done; print "L-X" ); print "L-BRK st=$?"
( for ((i=0;i<2;i++)); do false; done; print "L-ST=$?" )
# Step is not evaluated after break; cond of an empty-header part is skipped.
( for ((i=0;i<5;i++1)); do break; done; print "L-SKIP" )
( for ((;0;1+)); do print "L-E"; done; print "L-EOK" )

# Fatal in an && list: the && chain is aborted, status 1.
( true && for ((i=1+;1;)); do :; done && print "AO-AND" ); print "AO-AFTER st=$?"

# The final fatal at top level aborts the rest of the script; the EXIT trap
# still runs because this is script-file input (skipped only for -c).
for ((i=1+;1;)); do :; done
print "TOP-NEVER"
