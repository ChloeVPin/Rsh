# Fatal errors in while/until/if conditions (roadmap P1.12 follow-up).
# A fatal-class error (expansion failure, failed ID/readonly assignment) in
# a while condition leaves the loop with the status of the last body run
# (0 if the body never ran) — zsh's execwhile quirk — while until/if keep
# status 1; the rest of the list is skipped in every case. Script mode
# forces the final status non-zero and still runs the EXIT trap; -c mode
# keeps the raw status and skips the trap (see matrix.sh). Fatal cases are
# contained in subshells/command substitutions so the script can end
# normally; the final uncontained case shows the forced exit status and the
# EXIT trap running after a fatal error.
trap "print T-EXIT" EXIT
print "start"
# while: fatal condition -> status 0 (oldval), BODY and AFTER skipped
r=$(while print *.zzzNoMatchX; do print "W-BODY"; done; print "W-AFTER")
print "while-st=$? r=[$r]"
# until: fatal condition -> status 1
r=$(until print *.zzzNoMatchX; do print "U-BODY"; done; print "U-AFTER")
print "until-st=$? r=[$r]"
# if: fatal condition -> status 1, then/else and AFTER skipped
r=$(if print *.zzzNoMatchX; then print "I-THEN"; else print "I-ELSE"; fi; print "I-AFTER")
print "if-st=$? r=[$r]"
# plain top-level fatal -> status 1, rest skipped
r=$(print *.zzzNoMatchX; print "TOP-AFTER")
print "top-st=$? r=[$r]"
# fatal inside a function propagates to the caller's list
f() { while print *.zzzNoMatchX; do print "F-BODY"; done; }
(f; print "F-AFTER")
print "func-done"
# failed ID assignment and readonly violation behave the same way
r=$(while UID=7; do print "UID-BODY"; done)
print "uid-st=$?"
(readonly zz; while zz=1; do print "RO-BODY"; done; print "RO-AFTER")
print "ro-done"
# oldval: the body ran with status 7 before the fatal condition
(i=0
g() { i=$((i+1)); if [ $i -ge 2 ]; then print *.zzzNoMatchX; return 0; fi; }
while g; do print "OV-BODY"; false || (exit 7); done
print "OV-AFTER")
print "oldval-st=$?"
# normal loops are unaffected
while false; do print "N-BODY"; done
print "normal-done"
# final uncontained fatal: exit status forced to 1, EXIT trap still runs
while print *.zzzNoMatchX; do print "FINAL-BODY"; done
