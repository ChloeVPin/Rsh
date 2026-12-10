f() { :; }
echo ${+functions[f]}
echo ${+functions[nope]}
alias al='echo aliased'
echo ${aliases[al]}
echo ${options[errexit]}
setopt errexit
echo ${options[errexit]}
unsetopt errexit
echo ${+commands[ls]}
echo ${+parameters[PATH]}
x=(1 2)
echo ${+x}
echo ${+unset_xyz}
echo ${(k)functions} | wc -w
cd /tmp
pushd / >/dev/null
echo $dirstack
popd >/dev/null
