echo hello > a.txt > b.txt
cat a.txt b.txt
echo x >> c.txt >> d.txt
cat c.txt d.txt
echo A > in1.txt
echo B > in2.txt
cat < in1.txt < in2.txt
setopt nomultios
echo single > s1.txt > s2.txt
echo "s1:[$(cat s1.txt)]"
echo "s2:[$(cat s2.txt)]"
