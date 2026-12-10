(( sqrt(4) ))
print -- "before:$?"
zmodload -F zsh/mathfunc f:sqrt
print -- "selected:$(( sqrt(4) ))"
(( sin(1) ))
print -- "unselected:$?"
zmodload -Fl zsh/mathfunc f:sqrt f:sin
zmodload -Fm zsh/mathfunc 'f:log*'
zmodload -Flm zsh/mathfunc 'f:log*'
zmodload -Fem zsh/mathfunc '+f:log*'
print -- "pattern-query:$?"
zmodload -Fm zsh/mathfunc '-f:log*'
zmodload -Fe zsh/mathfunc -f:log +f:sqrt
print -- "disabled:$?"

run_sqrt() { (( sqrt(4) )); }
run_sqrt
print -- "function-before-unload:$?"
zmodload -u zsh/mathfunc
run_sqrt
print -- "function-after-unload:$?"
zmodload zsh/mathfunc
run_sqrt
print -- "function-after-reload:$?"
print -- "log:$(( log2(8) ))"
