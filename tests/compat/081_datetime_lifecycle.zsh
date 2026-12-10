print -- "before:${+EPOCHSECONDS}:${+EPOCHREALTIME}:${+epochtime}"
command -v strftime >/dev/null
print -- "builtin-before:$?"
zmodload -e zsh/datetime
print -- "module-before:$?"

zmodload -F zsh/datetime p:epochtime
print -- "selective:${+EPOCHSECONDS}:${+EPOCHREALTIME}:${+epochtime}"
command -v strftime >/dev/null
print -- "builtin-disabled:$?"
zmodload -Fe zsh/datetime +b:strftime
print -- "feature-disabled:$?"
zmodload -Fe zsh/datetime -b:strftime p:epochtime
print -- "feature-query:$?"
zmodload -Fl zsh/datetime
zmodload -FlL zsh/datetime
zmodload -F -l -P features zsh/datetime +p:epochtime -b:strftime +p:EPOCHSECONDS
print -- "selected:${(j:,:)features}"
zmodload -F -l -P features zsh/datetime p:epochtime b:strftime
print -- "queried:${(j:,:)features}"
zmodload -F zsh/datetime p:EPOCHSECONDS not-a-feature
print -- "invalid:$?:${+EPOCHSECONDS}"

zmodload zsh/datetime
print -- "module-loaded:$?"
command -v strftime
zmodload -e zsh/datetime
print -- "module-query:$?"
zmodload zsh/parameter
print -- "module-table:${modules[zsh/datetime]}"
print -- "${(t)EPOCHSECONDS}" "${(t)EPOCHREALTIME}" "${(t)epochtime}"
typeset -p EPOCHSECONDS EPOCHREALTIME epochtime
print -- "parameter-table:${parameters[epochtime]}"
set | grep -Eq '^(EPOCHSECONDS|EPOCHREALTIME|epochtime)='
print -- "listed-in-set:$?"
export EPOCHSECONDS
print -- "exported:${(t)EPOCHSECONDS}"
export -p | grep EPOCHSECONDS
/usr/bin/env | grep -Eq '^EPOCHSECONDS=[0-9]+$'
print -- "export-in-child:$?"

(EPOCHSECONDS=1)
print -- "assignment:$?"
( (( epochtime[2] = 1 )) )
print -- "arithmetic:$?"
( unset EPOCHREALTIME )
print -- "unset:$?"
( read EPOCHSECONDS <<<'1' )
print -- "read:$?"
( export EPOCHSECONDS=1 )
print -- "export:$?"
( typeset -i EPOCHREALTIME )
print -- "typeset:$?"

local_clock() {
  local EPOCHSECONDS=42
  typeset epochtime=ordinary
  print -- "shadow:$EPOCHSECONDS:$epochtime"
  (( EPOCHSECONDS++ ))
  print -- "local-write:$EPOCHSECONDS"
}
local_clock
print -- "global:${(t)EPOCHSECONDS}:${#epochtime}"

( zmodload -F zsh/datetime -p:epochtime; print -- "subshell:${+epochtime}" )
print -- "parent:${+epochtime}"
zmodload -u zsh/datetime
print -- "unloaded:${+EPOCHSECONDS}:${+EPOCHREALTIME}:${+epochtime}:${modules[zsh/datetime]}"
command -v strftime >/dev/null
print -- "builtin-after:$?"
/usr/bin/env | grep -q '^EPOCHSECONDS='
print -- "export-after-unload:$?"
zmodload -ui zsh/datetime
print -- "ignore-missing:$?"
zmodload -u zsh/datetime
print -- "unload-missing:$?"

EPOCHSECONDS=custom
zmodload zsh/datetime
print -- "collision:$?:$EPOCHSECONDS:${+EPOCHREALTIME}"
zmodload -Fl zsh/datetime
zmodload -u zsh/datetime
print -- "preserved:$EPOCHSECONDS"
