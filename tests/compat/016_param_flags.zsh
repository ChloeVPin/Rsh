x=Hello
echo ${(U)x}
echo ${(L)x}
a=(b a c)
echo ${(o)a}
echo ${(O)a}
a=(x y x z)
echo ${(u)a}
echo ${(j:-:)a}
p=/a/b/c.txt
echo ${p:h}
echo ${p:t}
echo ${p:r}
echo ${p:e}
echo ${(s:/:)p}
s=abc
echo ${(s::)s}
n=42
echo ${(l:6::0:)n}
echo ${(r:6::.:)n}
echo ${(q)n}
