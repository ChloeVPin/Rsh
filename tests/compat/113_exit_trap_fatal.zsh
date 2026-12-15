# EXIT trap vs fatal errors (roadmap P1.12). zsh skips the EXIT trap when a
# fatal error aborts a non-interactive shell (expansion failures, failed ID/
# readonly assignments, math errors, getopts readonly name) but runs it on
# normal exits, explicit `exit`, ERR_EXIT aborts, and non-fatal command
# failures. Traps set inside subshells/command substitutions run in the
# child; pipeline-element forks run no trap. Each fatal case is contained
# in a subshell so the script can end normally and still show MAIN-EXIT.
trap "print MAIN-EXIT" EXIT
print "start"
false
print "after-nonfatal"
(trap "print CHILD-OK" EXIT; true)
(trap "print CHILD-EXIT" EXIT; exit 2)
x=$(trap "print CHILD-CAP" EXIT; true)
print "cap=[$x]"
(readonly zz; zz=1; print "RO-assign-inside")
print "after-ro"
(readonly oo; set -- -a; getopts "a" oo; print "RO-getopts-inside")
print "after-rogo"
(UID=7; print "ID-inside")
print "after-id"
(print $((1+)); print "MATH-inside")
print "after-math"
(print $((1/0)); print "DIV-inside")
print "after-div"
(print *.zzzNo; print "NOMATCH-inside")
print "after-nomatch"
f() { print *.zzzNo; }
(f; print "FUNC-inside")
print "after-func"
(if UID=7; then print "THEN"; else print "ELSE"; fi; print "IF-inside")
print "after-if"
true | (trap "print PIPE-SUB" EXIT; true)
{ trap "print PIPE-BRACE" EXIT; true; } | true
setopt errexit
false