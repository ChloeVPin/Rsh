alias hi='echo hello'
hi
alias ll='echo a b'
ll
unalias hi
hi 2>/dev/null || echo "alias gone"
f() { echo "func"; }
alias f='echo alias-f'
f
eval 'x=1; echo "eval x=$x"'
echo 'echo sourced $x' > src.zsh
source src.zsh
. src.zsh
command echo cmd
builtin echo builtin
type echo | head -1
whence -v echo | head -1
