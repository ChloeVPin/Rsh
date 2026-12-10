x=1 y=2
echo $x $y
x+=3
echo $x
a=(1 2)
a+=(3)
echo $a
typeset -i n
n=2+3
echo $n
n+=10
echo $n
typeset -U u=(a b a)
echo $u
export E=val
env | grep '^E=' | head -1
readonly ro=1
ro=2 2>/dev/null || echo "readonly held"
echo $ro
typeset -l lower=ABC
echo $lower
typeset -u upper=abc
echo $upper
