coproc cat
print -p one
read -p x
echo "got:$x"
print -p two
read -p y
echo "got:$y"
coproc cat
echo hi >&p
read -p z
echo "z:$z"
