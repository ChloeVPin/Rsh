zmodload zsh/datetime
zmodload zsh/parameter
echo ${commands[ls]}
[[ -n ${commands[cat]} ]] && echo cat-found
echo ${EPOCHSECONDS:+set}
strftime '%Y-%m-%d' 86400
strftime '%H:%M:%S' 0
