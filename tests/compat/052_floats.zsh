echo $((1.5 + 2))
echo $((1.0 / 3))
echo $((0.1))
echo $((2 ** 0.5))
echo $((5.5 % 2))
echo $((1.5 & 1))
echo $((.5 + .25))
x=1.5
echo $((x * 2))
(( x += 0.25 ))
echo $x
typeset -F f=3.0
echo $f
typeset -F g=$((1.0/3))
echo $g
typeset -E e=1234.5
echo $e
typeset -F 4 p=1.23456
echo $p
