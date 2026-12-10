[[ foobar =~ (foo)(bar) ]]
echo "st=$?"
echo "MATCH=$MATCH"
echo "match:${match[1]},${match[2]}"
echo "begin:${mbegin[1]},${mbegin[2]}"
echo "end:${mend[1]},${mend[2]}"
x=abc
[[ $x =~ a.c ]]
echo "dot=$?"
[[ $x =~ ^b ]] || echo "nomatch"
if [[ $x =~ b ]]; then echo yes; else echo no; fi
pat='b+'
[[ abbc =~ $pat ]]
echo "var=$?"
