x=/usr/local/bin/rsh
echo ${x:h}
echo ${x:t}
echo ${x:r}
echo ${x:e}
a=(one two three four)
echo ${a[2,-1]}
echo ${a[2,3]}
echo ${a[-2,-1]}
echo ${a/two/TWO}
echo ${a//o/0}
s="a b c"
echo ${s// /-}
echo ${(C)s}
echo ${(V)s}
