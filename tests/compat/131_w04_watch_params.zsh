# P3 Wave 0 / W0.4: zsh/watch autoload parameters — the tied WATCH/watch
# pair plus LOGCHECK and WATCHFMT. Ubuntu's zsh registers zsh/watch as
# autoloadable at startup (mkbltnmlst.sh → autofeatures with FEAT_IGNORE):
# WATCH/watch exist as PM_AUTOLOAD stubs, LOGCHECK/WATCHFMT do not exist
# until the module first loads, and any reference to a stub side realizes
# the module (zsh getparamnode trigger). $modules is never compared (zsh
# shows an "autoloaded" entry, rsh has none until zmodload); ${ (t) } and
# values are compared, $parameters scan types are compared only for the
# "undefined" stub rendering (rsh's scan lacks the -special/-tied suffixes
# — pre-existing divergence); error-message prefixes are a P5.1 concern
# (the harness discards stderr, so error text is captured with 2>&1 and
# reduced to its prefix-free tail). Environment-inherited WATCH/watch
# (plain side, no stub, load status 2) is probe-verified but not covered:
# the harness cannot inject per-section environment.
#
# A: startup state — stubs scan as "undefined", aux params absent, then
#    one reference realizes everything (both sides + defaults).
print -r -- "${(kv)parameters}" | grep -oE "(WATCH|watch|LOGCHECK|WATCHFMT) [a-z-]+" | sort
print -r -- "A2 L=${+LOGCHECK} F=${+WATCHFMT} W=${+WATCH} w=${+watch}"
print -r -- "A3 W=[$WATCH] n=${#watch} L=[$LOGCHECK] F=[$WATCHFMT]"
print -r -- "A4 t=[${(t)WATCH}][${(t)watch}]"
# B: Tie semantics — WATCH is the colon-joined view of the shared array.
watch=(a b c)
print -r -- "B1 W=[$WATCH] n=${#watch}"
WATCH=x:y
print -r -- "B2 w=([${(j|,|)watch}]) n=${#watch}"
WATCH=
print -r -- "B3 n=${#watch} e1=([${watch[1]-X}])"
watch=()
print -r -- "B4 W=[$WATCH] n=${#watch}"
watch=(a b)
watch[2]=z
print -r -- "B5 W=[$WATCH]"
WATCH=p:q
WATCH+=:r
print -r -- "B6 W=[$WATCH] n=${#watch}"
watch=(s)
watch+=t
print -r -- "B7 W=[$WATCH] n=${#watch}"
watch="x y"
print -r -- "B8 n=${#watch} W=[$WATCH]"
# An array into scalar WATCH is a fatal error; a subshell isolates it.
(WATCH=(a b)) 2>/dev/null
print -r -- "B9 rc=$?"
# C: A local WATCH syncs the global pair and is restored on function exit.
WATCH=m:n
f() { local WATCH=l; print -r -- "C1 in W=[$WATCH] n=${#watch}"; }
f
print -r -- "C2 W=[$WATCH] n=${#watch}"
# D: The explicit load of a loaded module is a no-op: values survive and
# the status is 0.
zmodload zsh/watch
print -r -- "D rc=$? W=[$WATCH] n=${#watch}"
# E: unset semantics — a real side survives as an unset node whose partner
# value clears, and the next assignment resurrects it with its module
# attributes (the tie re-syncs; a never-resurrected side would stay plain).
WATCH=u:v
unset WATCH
print -r -- "E1 +W=${+WATCH} +w=${+watch} n=${#watch} W=[$WATCH]"
WATCH=only
print -r -- "E2 +W=${+WATCH} W=[$WATCH] n=${#watch} w=([${(j|,|)watch}])"
unset watch
print -r -- "E3 +w=${+watch} W=[$WATCH]"
WATCH=again
print -r -- "E4 +w=${+watch} w=([${(j|,|)watch}]) t=[${(t)WATCH}]"
# F: Unload removes the module-owned sides and restores the stubs; the aux
# parameters are not partab entries and keep their values. A reference to
# a restored stub realizes again (fresh empty values, no adoption).
WATCH=k:l
watch=(k l)
LOGCHECK=99
WATCHFMT=fmtX
zmodload -u zsh/watch
print -r -- "${(kv)parameters}" | grep -oE "(WATCH|watch|LOGCHECK|WATCHFMT) [a-z-]+" | sort
print -r -- "F1 +W=${+WATCH} W=[$WATCH] n=${#watch} L=[$LOGCHECK] F=[$WATCHFMT]"
WATCH=z
print -r -- "F3 W=[$WATCH] n=${#watch} L=[$LOGCHECK]"
# G: Collision (subshell) — a stub removed by unset becomes plain, and the
# load reports the addparamdef failure (status 2, two error lines) while
# still loading: the missing watch side is created empty (a fresh load
# resets the shared storage). A second load reports it again.
(
    zmodload -u zsh/watch
    unset WATCH
    WATCH=adopt
    msg=$(zmodload zsh/watch 2>&1)
    print -r -- "G1 rc=$? lines=$(print -r -- "$msg" | wc -l) tail=[${msg##*: }]"
    print -r -- "G2 W=[$WATCH] t=[${(t)WATCH}] n=${#watch}"
    msg=$(zmodload zsh/watch 2>&1)
    print -r -- "G3 rc=$? lines=$(print -r -- "$msg" | wc -l)"
)
# H: Recovery (subshell) — a real side removed by unset survives a load as
# an unset node (+X stays 0); the next assignment resurrects it.
(
    unset WATCH watch
    zmodload zsh/watch
    print -r -- "H1 rc=$? +W=${+WATCH} +w=${+watch}"
    WATCH=h
    print -r -- "H2 W=[$WATCH] n=${#watch} t=[${(t)WATCH}]"
)
# I: Adoption (subshells) — a side created by a load of a loaded module
# adopts the other side's live value through the shared storage; a side
# pending resurrection is instead kept unset (no creation, no adoption).
(
    unset watch
    WATCH=i1:i2
    zmodload zsh/watch
    print -r -- "I1 rc=$? n=${#watch} W=[$WATCH]"
    zmodload -u zsh/watch
    unset WATCH
    watch=(p q)
    zmodload zsh/watch
    print -r -- "I2 rc=$? W=[$WATCH] n=${#watch}"
)
# J: log: rc only — utmp has no user sessions here, and the WATCHFMT-based
# message format vs rsh's tab-separated listing is a recorded divergence.
watch=(all)
log
print -r -- "J1 rc=$?"
watch=()
log
print -r -- "J2 rc=$?"