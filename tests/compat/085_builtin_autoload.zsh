zmodload zsh/parameter
zmodload -aF zsh/system b:syswrite b:sysread
print -- "register:$?"
zmodload -e zsh/system
print -- "loaded-before:$?"
zmodload -aFe zsh/system +b:syswrite -b:sysseek
print -- "registered:$?"
zmodload -aFlP pending zsh/system
print -- "features:${(j:,:)pending}"
zmodload -aFL zsh/system
print -- "lookup-before:${builtins[syswrite]}:${modules[zsh/system]}"
command -v syswrite
zmodload -e zsh/system
print -- "loaded-after-lookup:$?"

( syswrite child; print )
zmodload -e zsh/system
print -- "loaded-after-child:$?"
syswrite parent
print
zmodload -e zsh/system
print -- "loaded-after-call:$?"
print -- "features-after-call:${builtins[syswrite]}:${builtins[sysread]}:${modules[zsh/system]}"
zmodload -Fl zsh/system b:sysread b:syswrite p:sysparams

printf 'sample\n' > input
builtin sysread -s 6 result < input
print -- "explicit-builtin:$result"
zmodload -F zsh/system -b:syswrite
command -v syswrite >/dev/null
print -- "disabled-lookup:$?"
zmodload -aFe zsh/system b:syswrite
print -- "registration-retained:$?"

zmodload -u zsh/system
print -- "unloaded:${builtins[syswrite]}:${builtins[sysread]}:${modules[zsh/system]}"
zmodload -aF zsh/system -b:sysread
command -v sysread >/dev/null
print -- "deregistered-lookup:$?"
syswrite reloaded
print

zmodload -u zsh/system
syswrite() { print 'function wins'; }
syswrite
zmodload -e zsh/system
print -- "loaded-after-function:$?"
builtin syswrite native
print
syswrite
unfunction syswrite
zmodload -u zsh/system
syswrite ignored > missing-dir/output
print -- "failed-redirection:$?"
zmodload -e zsh/system
print -- "loaded-after-redirection:$?"

zmodload -aF zsh/datetime b:strftime
zmodload -e zsh/datetime
print -- "clock-before:$?"
TZ=UTC0 builtin strftime %Y 0
print -- "clock-after:${+EPOCHSECONDS}:${builtins[strftime]}:${modules[zsh/datetime]}"

zmodload -u zsh/datetime
zmodload -aF zsh/datetime b:unavailable_test_builtin
command -v unavailable_test_builtin
( unavailable_test_builtin )
print -- "unavailable-call:$?"
zmodload -e zsh/datetime
print -- "loaded-after-unavailable-child:$?"
