zmodload zsh/parameter
zmodload -A math=zsh/mathfunc
zmodload -aF math f:sqrt f:sin f:rand48
print -- "registered:${modules[zsh/mathfunc]}:${modules[math]}"
zmodload -aFLP pending math
print -- "features:${(j:,:)pending}"
(( 0 && sqrt(9) ))
print -- "short-circuit:$?"
zmodload -e math
print -- "loaded-after-short-circuit:$?"
command -v sqrt >/dev/null
print -- "command-lookup:$?"

( print -- "child:$(( sqrt(9) ))" )
zmodload -e math
print -- "loaded-after-child:$?"
print -- "parent:$(( sqrt(16) ))"
zmodload -Fl math f:sqrt f:sin f:rand48
seed=123456789abc
print -- "seeded:$(( rand48(seed) )):$seed"

zmodload -F math -f:sqrt
(( sqrt(9) ))
print -- "disabled:$?"
zmodload -aFe math +f:sqrt
print -- "registration-retained:$?"
zmodload -u math
print -- "reloaded:$(( sqrt(25) ))"
zmodload -aF math -f:sqrt
print -- "still-enabled:$(( sqrt(36) ))"
zmodload -u math
(( sqrt(9) ))
print -- "removed:$?"

zmodload -aF zsh/system b:syswrite f:systell
zmodload -aFl zsh/system
exec {fd}</dev/null
print -- "position:$(( systell(fd) ))"
exec {fd}<&-
print -- "builtin-still-pending:${builtins[syswrite]}"
zmodload -Fl zsh/system f:systell b:syswrite p:sysparams

zmodload -aF math f:absent_math_function
(( absent_math_function(1) ))
print -- "failed-call:$?"
zmodload -aFe math f:absent_math_function
print -- "failed-registration:$?"
zmodload -e math
print -- "loaded-after-failure:$?"
