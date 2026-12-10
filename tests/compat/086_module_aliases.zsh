zmodload zsh/parameter
zmodload -A io/tools=zsh/system stream=io/tools clock=zsh/datetime
print -- "register:$?"
zmodload -A stream
zmodload -AL
print -- "metadata:${modules[stream]}:${modules[io/tools]}:${modules[zsh/system]:-unloaded}"
zmodload -e stream
print -- "before:$?"

zmodload -A io/tools=stream
print -- "cycle:$?"
zmodload -A io/tools
zmodload -A self=self
print -- "self:$?"
zmodload -A missing
print -- "unknown-alias:$?"

zmodload -F stream b:syswrite
print -- "load-through-chain:$?"
zmodload -e io/tools stream zsh/system
print -- "all-resolve:$?"
print -- "loaded-metadata:${modules[stream]}:${modules[zsh/system]}"
zmodload -Fl stream b:sysread b:syswrite
zmodload -eA
syswrite through-alias
print

zmodload -R stream
zmodload -e stream
print -- "removed-alias:$?"
zmodload -e zsh/system
print -- "target-still-loaded:$?"
zmodload -R stream
print -- "remove-missing:$?"
zmodload -R zsh/system
print -- "remove-module:$?"
zmodload -u io/tools
zmodload -e zsh/system
print -- "unloaded-through-alias:$?"
zmodload -A io/tools

zmodload -aF io/tools b:syswrite
zmodload -e zsh/system
print -- "autoload-lazy:$?"
syswrite aliased-autoload
print
zmodload -u io/tools
zmodload -R io/tools
syswrite canonical-autoload
print
zmodload -aFe zsh/system b:syswrite
print -- "canonical-registration:$?"

zmodload clock
TZ=UTC0 strftime %Y 0
zmodload -A clock=zsh/system
print -- "redefined:${modules[clock]}:${modules[zsh/datetime]}"
zmodload -R clock
zmodload -u zsh/datetime
zmodload -A calendar=zsh/datetime
zmodload -aF calendar b:strftime
zmodload -R calendar
command -v strftime
strftime %Y 0
print -- "autoload-without-alias:$?"
zmodload -e zsh/datetime
print -- "unloaded-after-failure:$?"
zmodload -aFe zsh/datetime b:strftime
print -- "registration-after-failure:$?"
zmodload -A calendar=zsh/datetime
zmodload -aF calendar b:strftime
zmodload -A calendar=zsh/system
strftime %Y 0
print -- "autoload-after-retarget:$?"
command -v strftime >/dev/null
print -- "retargeted-placeholder:$?"
zmodload -R calendar
print -- "no-aliases:"
zmodload -A
