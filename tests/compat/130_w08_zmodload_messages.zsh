# P3 Wave 0 / W0.8: zmodload -F on modules without a feature table.
# Before the fix rsh always said "feature selection is unavailable for
# {name}" regardless of load state. zsh's wording (module.c
# bin_zmodload_features): query flags (-l/-L/-e) never load and report
# "is not yet loaded" or "does not support features" (-e silences the
# message); the set path loads like a plain zmodload when no feature
# operands are given. zsh's full prefix ({script}:{builtin}:{line}:) vs
# rsh's ({builtin}:) is a P5.1 concern, so messages are compared via
# the part after the last ": ".
msg=$(zmodload -F -l zsh/files 2>&1)
print "q-rc=$?"
print -r -- "q-msg=${msg##*: }"
msg=$(zmodload -F -e zsh/files 2>&1)
print "e-rc=$?"
print -r -- "e-msg=[$msg]"
msg=$(zmodload -F -e zsh/nosuchmod 2>&1)
print "e2-rc=$?"
print -r -- "e2-msg=[$msg]"
# A loaded module without a feature table: zsh/main has no feature
# table in zsh 5.9 either, and both shells have it loaded already.
msg=$(zmodload -F -l zsh/main 2>&1)
print "m-rc=$?"
print -r -- "m-msg=${msg##*: }"
# Set path without feature operands loads the module.
zmodload -F zsh/files
print "s-rc=$?"
print -r -- "s-state=${modules[zsh/files]}"
zmodload -F zsh/files
print "s2-rc=$?"
# Set path with feature operands: rsh's provided modules carry no
# feature table, so it reports "does not support features" (zsh accepts
# b:mkdir for zsh/files — full -F support is deferred).
msg=$(zmodload -F zsh/main b:foo 2>&1)
print "o-rc=$?"
print -r -- "o-msg=${msg##*: }"
print -r -- "o-state=${modules[zsh/main]-UNSET}"
# Unknown module, set path: rc only (message tails differ — dlopen
# error vs "module not found" — pre-existing divergence).
zmodload -F zsh/nosuchmod 2>/dev/null
print "u-rc=$?"