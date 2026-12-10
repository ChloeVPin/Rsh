echo "$(echo a; echo b)"
echo $(echo a; echo b)
x=$(false)
echo "st:$?"
x=$(exit 3)
echo "st3:$?"
echo $(printf 'a\n\n\n')
echo "q:[$(printf 'a\n\n\n')]"
echo $(echo -n)
f() { echo fun; }
echo $(f)
echo "outer $(echo "inner $(echo deep)")"
echo $(for i in 1 2 3; do echo -n $i; done)
read v < <(echo ps) 2>/dev/null || echo "procsub-unsupported"
