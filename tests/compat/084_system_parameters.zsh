print -- "before:${+errnos}:${+sysparams}"
zmodload -F zsh/system p:errnos b:syserror
zmodload -Flm zsh/system 'p:*'
print -- "selective:${+errnos}:${+sysparams}"
print -- "first-ten:${errnos[1,10]}"
print -- "length:${#errnos[1]}:zero=${errnos[0]}"
[[ ${errnos[-1]} = E* && -z ${errnos[-1000]} ]] && print 'negative-indices'
[[ -z ${errnos[1,-1000]} ]] && print 'empty-range'
syserror -e sampled "${errnos[-1]}"
[[ -n $sampled ]] && print 'last-errno-known'
syserror -e sampled EWOULDBLOCK
print -- "alias:$?"
( errnos[1]=changed )
print -- "readonly-index:$?"
( unset errnos )
print -- "readonly-array:$?"

zmodload -F zsh/system p:sysparams
print -- "types:${(t)errnos}:${(t)sysparams}"
typeset -p errnos sysparams
keys=("${(@k)sysparams}")
print -- "keys:${(j:,:)keys}"
print -- "missing:${+sysparams[missing]}:${sysparams[missing]:-none}"
(( sysparams[pid] == $$ && sysparams[ppid] > 0 )) && print 'parent-pids'
(
  (( sysparams[pid] != $$ && sysparams[ppid] == $$ )) && print 'subshell-pids'
)
print -- "$( (( sysparams[pid] != $$ && sysparams[ppid] == $$ )) && print command-substitution-pids )"
print -- "procsubst-before:${sysparams[procsubstpid]}"
read -r child_pid < <(print -r -- "$sysparams[pid]")
(( child_pid > 0 && child_pid == sysparams[procsubstpid] )) && print 'process-input-pid'
old_pid=$sysparams[procsubstpid]
: >(true)
(( sysparams[procsubstpid] > 0 && sysparams[procsubstpid] != old_pid )) && print 'process-output-pid'

( sysparams[pid]=1 )
print -- "readonly-key:$?"
( (( sysparams[pid] = 1 )) )
print -- "readonly-math:$?"
( unset sysparams )
print -- "readonly-map:$?"
( typeset +r sysparams )
print -- "readonly-attribute:$?"

old_pid=$sysparams[procsubstpid]
zmodload -F zsh/system -p:sysparams
print -- "disabled:${+errnos}:${+sysparams}"
read -r ready < <(print -r -- ready)
zmodload -F zsh/system p:sysparams
[[ $ready = ready ]] && (( sysparams[procsubstpid] > 0 && sysparams[procsubstpid] != old_pid )) && print 'tracked-while-disabled'
zmodload -u zsh/system
print -- "unloaded:${+errnos}:${+sysparams}"
errnos=(user)
zmodload zsh/system
print -- "collision:$?:${errnos[1]}:${+sysparams}"
zmodload -u zsh/system
print -- "user-binding:$errnos:${+sysparams}"
