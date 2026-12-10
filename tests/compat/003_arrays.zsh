a=(alpha beta gamma)
echo $a
echo "$a"
echo "${a[@]}"
echo "${a[*]}"
echo $#a
echo $a[1] $a[2] $a[-1]
echo ${a[2,3]}
a+=(delta)
echo $a
a[2]=B
echo $a
typeset -A m
m[x]=1
m[y]=2
echo ${m[x]}
echo ${(k)m}
echo ${(v)m}
unset 'm[x]'
echo ${(k)m}
x=hello
echo $x[2] $x[2,4]
