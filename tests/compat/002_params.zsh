x=hello
echo $x
echo ${x}
echo "${x} world"
echo ${#x}
echo ${x#he}
echo ${x##*l}
echo ${x%lo}
echo ${x%%l*}
echo ${x/l/L}
echo ${x//l/L}
echo ${x:1:3}
echo ${x: -2}
echo ${x:-default}
echo ${x:+alt}
unset y
echo "[${y:-default}]"
echo "[${y:=assigned}]"
echo $y
echo ${(U)x}
echo ${(L)x}
echo ${(q)x}
echo ${(qq)x}
a=(one two three)
echo ${(j:,:)a}
echo ${(s:o:)a[1]}
echo ${#a}
echo ${a[2]}
echo ${a[2,3]}
echo ${(k)a}
