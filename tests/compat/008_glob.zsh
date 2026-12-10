mkdir -p d1 d2
touch a.txt b.txt c.md d1/x.txt d1/y.md d2/z.txt .hidden
echo *.txt
echo *.*
echo ?.txt
echo [ab].txt
echo [!a].txt
echo d*/*.txt
echo **/*.txt
echo no-match-* 2>/dev/null || echo "no match status:$?"
setopt nullglob
echo before-null
echo nomatch-*
echo after-null
setopt globdots
echo *.hidden
echo dot:*
