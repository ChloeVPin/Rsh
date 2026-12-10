echo one | tr o O
echo abc | sed 's/b/B/'
printf 'x\ny\n' | while read line; do echo "line:$line"; done
echo hi > out.txt
cat out.txt
echo more >> out.txt
cat out.txt
cat < out.txt
{ echo out; echo err >&2; } 2>&1 | cat
{ echo a; echo b; } | wc -l | tr -d ' '
echo pipe | { read v; echo "got:$v"; }
(echo sub) | cat
x=$(echo cmdsub)
echo "[$x]"
x=$(printf 'a\nb\n')
echo "[$x]"
false | true
echo "pipestatus:${pipestatus[@]}"
setopt pipefail
false | true
echo "pipefail:$?"
