zmodload zsh/parameter
system_builtins=(syserror sysread syswrite sysopen sysseek zsystem)

show_system_builtins() {
  for name in "${system_builtins[@]}"; do
    command -v "$name" >/dev/null
    print -- "$name:$?:${builtins[$name]:-absent}"
  done
}

show_system_builtins
(( systell(0) ))
print -- "arithmetic-before:$?"
zmodload -e zsh/system
print -- "module-before:$?"

zmodload -F zsh/system b:sysopen b:syswrite f:systell
zmodload -Flm zsh/system 'b:*' 'f:*'
show_system_builtins
zmodload -Fe zsh/system +b:syswrite -b:sysread +f:systell
print -- "feature-query:$?"
builtin sysread </dev/null
print -- "disabled-builtin:$?"

builtin sysopen -w -o creat,trunc -u fd system-output
syswrite -o "$fd" hello
print -- "position:$(( systell(fd) ))"
cat system-output
print -- ':file-end'

zmodload -F zsh/system -b:syswrite -f:systell +b:sysseek
command -v syswrite >/dev/null
print -- "disabled-write:$?"
(( systell(fd) ))
print -- "disabled-arithmetic:$?"
sysseek -u "$fd" 2
print -- "enabled-seek:$?"

zmodload -u zsh/system
zmodload -e zsh/system
print -- "module-after:$?"
show_system_builtins
(( systell(fd) ))
print -- "arithmetic-after:$?"

zmodload zsh/system
show_system_builtins
print -- "position-after-reload:$(( systell(fd) ))"
exec {fd}>&-

mkdir system-bin
printf '#!/bin/sh\nprintf "external syswrite\\n"\n' > system-bin/syswrite
chmod +x system-bin/syswrite
PATH="$PWD/system-bin:$PATH"
zmodload -u zsh/system
syswrite
zmodload -F zsh/system b:syswrite
syswrite 'built-in syswrite'
print
