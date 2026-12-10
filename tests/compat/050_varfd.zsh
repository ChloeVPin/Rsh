exec {fd}> out.txt
echo hi >&$fd
exec {fd}>&-
cat out.txt
exec {fd2}< out.txt
read line <&$fd2
exec {fd2}<&-
echo "got:$line"
