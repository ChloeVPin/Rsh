zmodload zsh/parameter
zmodload -aF zsh/system p:errnos p:sysparams
zmodload -e zsh/system
print -- "loaded-before:$?"
zmodload -aFLP registered zsh/system
print -- "registered:${(j:,:)registered}:${modules[zsh/system]}"
command -v errnos >/dev/null
print -- "command-lookup:$?"
typeset -p errnos
zmodload -e zsh/system
print -- "loaded-after-inspection:$?"
unset 'sysparams[pid]'
print -- "indexed-unset:$?"
zmodload -e zsh/system
print -- "loaded-after-indexed-unset:$?"

local_errno() {
  local errnos=shadow
  print -- "local:$errnos"
  zmodload -e zsh/system
  print -- "loaded-after-local:$?"
}
local_errno
( print -- "child:${errnos[2]}" )
zmodload -e zsh/system
print -- "loaded-after-child:$?"
print -- "parent:${errnos[2]}"
zmodload -e zsh/system
print -- "loaded-after-read:$?"
zmodload -Fl zsh/system b:sysread p:errnos p:sysparams

[[ -v 'sysparams[pid]' ]]
print -- "key-exists:$?"
zmodload -Fe zsh/system +p:sysparams
print -- "key-check-loaded:$?"
(( sysparams[pid] == $$ )) && print 'key-value'

zmodload -u zsh/system
unset errnos
print -- "unset-placeholder:${+errnos}"
zmodload -e zsh/system
print -- "loaded-after-unset:$?"
zmodload -aFe zsh/system +p:errnos
print -- "registration-after-unset:$?"
zmodload -aF zsh/system p:errnos
print -- "metadata:${parameters[errnos]}"
zmodload -Fe zsh/system +p:errnos -p:sysparams
print -- "metadata-selective:$?"

zmodload -u zsh/system
zmodload -aF zsh/system -p:errnos
print -- "removed:${+errnos}"
test -v sysparams
print -- "test-loaded:$?"
zmodload -Fe zsh/system +p:sysparams -p:errnos
print -- "only-map:$?"

zmodload -A clock=zsh/datetime
zmodload -aF clock p:EPOCHSECONDS
( EPOCHSECONDS=0 )
print -- "protected-first-write:$?"
zmodload -e clock
print -- "loaded-after-child-write:$?"
(( EPOCHSECONDS > 0 )) && print 'arithmetic-read'
zmodload -Fe clock +p:EPOCHSECONDS -b:strftime
print -- "only-clock-parameter:$?"
