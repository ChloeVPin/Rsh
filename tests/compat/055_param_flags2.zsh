a=(one two three)
print -l -- ${a:#t*}
print -l -- ${(M)a:#t*}
s="a b  c"
f() { echo "n=$#"; }
f ${=s}
a=(one two)
f "${^a}"
f "${(@)a}"
x="foo:bar baz"
f ${(z)x}
nl=$'l1\nl2'
print -l -- ${(f)nl}
a=(one two three)
echo "[${(F)a}]"
arr=(10 2 33 4)
echo ${(on)arr}
echo ${(On)arr}
x="one bar baz"
echo "[${(S)x#bar}]"
typeset -A m
m[b]=2
m[a]=1
echo ${(a)m}
