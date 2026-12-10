echo out > o1.txt
echo both >> o1.txt 2>&1
cat o1.txt
{ echo a; echo b; } > group.txt
cat group.txt
while read l; do echo "w:$l"; done < group.txt
echo piped | tee tee.txt > /dev/null
cat tee.txt
exec 3> fd3.txt
echo tofd3 >&3
exec 3>&-
cat fd3.txt
echo x > order.txt 2>&1
cat order.txt
echo y 2>&1 > order2.txt
cat order2.txt
cat < group.txt | wc -l | tr -d ' '
echo end
