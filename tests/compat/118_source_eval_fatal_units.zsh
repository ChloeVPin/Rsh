# Per-input-unit fatal-error scoping (roadmap P1.18). zsh scopes fatal
# errors PER INPUT UNIT: `source` and `eval` absorb a fatal that occurs
# inside them (the rest of the sourced file / eval string is skipped, the
# builtin returns 126 / 1 respectively, and the caller CONTINUES — the
# session does not die). This works in every mode and nests: a fatal in a
# file sourced from a file sourced from the prompt unwinds only to the
# innermost source. A parse error in a sourced file also fails just that
# unit with 126. `exit` inside a sourced file is NOT absorbed (it exits
# the shell), and errexit's Exit is NOT absorbed either (not fatal-class:
# the rest of the caller is skipped, status passes through). Fatal-class
# errors of every kind (for-arith, expansion, read-only ID/variable,
# getopts readonly) are absorbed the same way. The EXIT trap is unaffected
# because absorption clears the fatal state. Setup writes payload files.
trap "print MAIN-EXIT" EXIT
print "start"

# A fatal inside `source` is absorbed: rest of the file skipped, caller runs.
source f_fatal.zsh
st=$?
print "S1-AFTER st=$st"

# Unit-killing fatal / parse error makes `source` return 126.
source f_ok.zsh
st=$?
print "S2-OK st=$st"
source f_syn.zsh
st=$?
print "S3-PARSE st=$st"

# A fatal nested two files deep unwinds only to the inner source.
source outer.zsh
st=$?
print "S4-NEST st=$st"

# The sourced file's own EXIT trap still runs at exit (overrides MAIN).
source f_trap.zsh
st=$?
print "S5-TRAP st=$st"

# `eval` absorbs fatals too and returns 1; the eval string is cut short.
eval 'print "E1-A"; for ((;1+;)); do :; done; print "E1-NEVER"'
st=$?
print "E1-B st=$st"

# Absorption inside a function: the function and its caller continue.
g() { source f_fatal.zsh; print "G-IN"; }
g
print "G-AFTER"

# A fatal in a function CALLED from a sourced file kills the rest of that
# file only; the source call itself still returns to the caller.
source f_func.zsh
st=$?
print "F-AFTER st=$st"

# errexit's Exit is not fatal-class: NOT absorbed, caller skipped, status
# passes through (run inside a subshell so the test can continue).
(
  source f_errexit.zsh
  print "ER-NEVER"
)
st=$?
print "ER-AFTER st=$st"

# exit inside a sourced file exits (here: the subshell) for real.
(
  source x_exit.zsh
  print "X-NEVER"
)
st=$?
print "X-AFTER st=$st"

# Read-only assignment fatal is absorbed like the rest.
source f_ro.zsh
st=$?
print "RO-AFTER st=$st"

# Unreadable input fails the unit with 127; a directory is silently skipped
# with status 0 (both zsh-verified).
source nope_missing.zsh
st=$?
print "NF-AFTER st=$st"
source .
st=$?
print "DIR st=$st"
