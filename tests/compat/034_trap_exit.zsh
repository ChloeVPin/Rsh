trap 'echo "exit-trap:$?"' EXIT
false
echo after-false
true
