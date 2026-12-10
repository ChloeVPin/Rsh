echo 'single $x \n'
echo "double $x \n"
x=val
echo 'single $x'
echo "double $x"
echo $'ansi\ttab\nnewline'
echo "escaped \" quote"
echo 'escaped '\'' quote'
echo a\ b
echo \$x
echo "\$x"
echo `echo backtick`
echo $(echo dollar)
echo "nested $(echo $(echo deep))"
y="a b"
echo $y
echo "$y"
f() { echo "n=$#"; }
f $y
f "$y"
f ${y}
f "${y}"
empty=
f $empty
f "$empty"
f pre${empty}post
