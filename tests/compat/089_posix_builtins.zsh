mkdir commands alternate sub
printf '%s\n' '#!/bin/sh' 'printf "external:%s\n" "$1"' > commands/syswrite
chmod +x commands/syswrite
printf '%s\n' '#!/bin/sh' 'printf "alternate:%s\n" "$1"' > alternate/syswrite
chmod +x alternate/syswrite
PATH="$PWD/commands:$PATH"

zmodload -aF zsh/system b:syswrite
print -- "default:${options[posixbuiltins]}"
command -v syswrite
zmodload -e zsh/system
print -- "loaded-after-query:$?"
syswrite() { print -- "function:$1"; }
syswrite plain
command syswrite default
zmodload -e zsh/system
print -- "loaded-after-external:$?"

setopt POSIX_BUILTINS
print -- "enabled:${options[posixbuiltins]}"
command syswrite builtin
print ':end'
zmodload -Fe zsh/system +b:syswrite
print -- "builtin-loaded:$?"
syswrite shadowed
(
  command cd sub
  print -- "changed-directory:${PWD:t}"
)
(
  PATH=/nonexistent-command-path
  command -p sh -c 'printf "%s\n" default-path'
  found=$(command -pv sh)
  print -- "default-lookup:${found:t}"
)

unsetopt posixbuiltins
command -- syswrite restored
PATH="$PWD/alternate" command syswrite temporary-path
command syswrite original-path
(
  PATH=/nonexistent-command-path
  command syswrite unavailable
  print -- "missing-external:$?"
)

run_in_sh_mode() {
  emulate -L sh
  [[ -o posixbuiltins ]] && print 'emulated-option-enabled'
  command syswrite emulated
  print ':end'
}
run_in_sh_mode
print -- "restored-option:${options[posixbuiltins]}"
command syswrite outside
