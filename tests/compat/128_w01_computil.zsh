# P3 Wave 0 / W0.1: zsh/computil must be a registered (provided) module.
# The eight comp* builtins are native in rsh; before the fix `zmodload
# zsh/computil` failed with "module not found" even though the builtins
# existed. (Ubuntu zsh preloads zsh/computil, so the load is a no-op rc=0
# there; rsh must reach the same observable state.)
zmodload zsh/computil
print "load-rc=$?"
print -r -- "state=${modules[zsh/computil]}"
zmodload -e zsh/computil
print "exists-rc=$?"
zmodload zsh/computil
print "reload-rc=$?"
whence -v compdescribe comparguments compvalues compquote comptags comptry compfiles compgroups
