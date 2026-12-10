zmodload zsh/zutil
zformat -f o "hello %s, %d" s:Bob d:42
echo "$o"
zformat -f t "The answer is %3(c.yes.no)." c:3
echo "$t"
zformat -a arr " = " apple:red banana:yellow kiwi:
print -l -- $arr
zmodload zsh/mapfile
echo "abc" > mf.txt
echo ${mapfile[mf.txt]}
mapfile[new.txt]="xyz"
cat new.txt
unset "mapfile[new.txt]"
[ -e new.txt ] && echo still || echo deleted
zmodload zsh/zselect
zselect -t 0 -w 1
echo "st=$? reply=$reply"
