setopt extendedglob
x=foobar
[[ $x == (#b)(foo)(bar) ]] && echo matched
echo "m1=${match[1]} m2=${match[2]}"
echo "b1=${mbegin[1]} e1=${mend[1]}"
echo "b2=${mbegin[2]} e2=${mend[2]}"
y=aab
[[ $y == (#b)(a*)(b*) ]]
echo "${match[1]}|${match[2]}"
[[ $x == (#b)(zzz) ]] || echo nomatch
echo "after=${match[1]}"
[[ $x == (#m)foo* ]]
echo "MATCH=$MATCH"
[[ $x == (#m)(f*)(b*) ]]
echo "MATCH2=$MATCH m=${match[1]}"
