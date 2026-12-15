# ID side effects through typeset/declare/readonly/local/export (roadmap
# P1.13). The with-value forms must run the same setuid()/setgid() path as a
# bare assignment. UID-family failures are fatal (rest of the list skipped):
# the top-level/global form exits 1, a failed function-local exits 0 (zsh
# quirk) and aborts the body at the local. The EXIT trap runs when the
# aborted script exits under script/stdin input but is skipped under -c
# (P1.15); this harness runs script files, so the trap runs at the end.
# NOTE: the failure cases rely on setuid()/setgid() rejecting the target
# ids — running the suite as root neuters them (root can set any id), so
# the fatal cells degrade to no-ops there (like test 111).
# USERNAME failures only print and keep the old value. Read-only is checked
# before the ID side effect, even for a self-assignment. Each fatal case is
# contained in a subshell so the script can continue; the last lines show
# the uncontained top-level abort and the skipped EXIT trap. The restore-at-
# scope-exit path (only reachable as root: local UID=<val> then a failed
# setuid() back) is covered by manual sudo probes, not here.
print "start"
trap "print MAIN-EXIT" EXIT
# Bare assignment contrast (P1.1 baseline).
(UID=7; print "BARE-CONT")
print "bare-st=$?"
(typeset UID=7; print "TS-CONT")
print "ts-st=$?"
(declare EUID=7; print "DEC-CONT")
print "dec-st=$?"
(readonly GID=7; print "RO-CONT")
print "ro-st=$?"
(typeset EGID=7; print "EG-CONT")
print "eg-st=$?"
(export UID=7; print "EXP-CONT")
print "exp-st=$?"
# Function-local forms: status 0 quirk, body aborted at the failed local.
f() { local UID=7; print "FN-CONT"; }
(f; print "AFTER-F")
print "f-st=$?"
g() { typeset -g UID=7; print "G-CONT"; }
(g; print "AFTER-G")
print "g-st=$?"
h() { local USERNAME=ubuntu; print "UN-FN"; }
(h; print "AFTER-H")
print "h-st=$?"
# USERNAME: report but not fatal; the old value stays.
(typeset USERNAME=ubuntu; print "UN-TS")
print "un-st=$? u=$USERNAME"
(export USERNAME=ubuntu; print "UN-EXP")
print "unexp-st=$? u=$USERNAME"
# Self-assignment and attribute forms are unaffected.
(typeset UID=$UID; print "TS-SELF=$UID")
(f2() { local UID=$UID; print "FN-SELF=$UID"; }; f2; print "AFTER-F2")
(typeset -x UID=$UID; print "TS-X-SELF=$UID")
# Read-only checked before the ID side effect.
(readonly UID; typeset UID=7; print "RO-TS-CONT")
print "rots-st=$?"
(readonly UID; local UID=7; print "RO-LOC-CONT")
print "roloc-st=$?"
(readonly UID; export UID=7; print "RO-EXP-CONT")
print "roexp-st=$?"
(readonly UID; UID=$UID; print "RO-SELF-CONT")
print "ros-st=$?"
(readonly foo; typeset foo=1; print "RO-PLAIN-CONT")
print "rop-st=$?"
(readonly foo; export foo=1; print "RO-EXP-PLAIN")
print "roep-st=$?"
(typeset -r UID=$UID; UID=5; print "R-FLAG-CONT")
print "rflag-st=$?"
# Plain variables keep working through the same paths.
(typeset baz=1; print "baz=$baz")
(f3() { local qux=2; print "qux=$qux"; }; f3; print "qux-out=$qux")
# Uncontained top-level failure: aborts the list; the EXIT trap still
# runs (script mode, P1.15).
print "about-to-die"
typeset UID=7
print "NEVER-1"