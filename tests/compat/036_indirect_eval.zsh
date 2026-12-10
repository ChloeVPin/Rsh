x=name
name=value
echo ${(P)x}
v='$name + 1'
echo ${(e)v}
n=5
expr='n + 1'
echo $(( expr ))
s="a:b:c"
echo ${(s.:.)s}
uppercase=abc
echo ${(U)uppercase}
