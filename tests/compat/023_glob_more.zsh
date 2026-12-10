mkdir -p a/b
touch a/b/c.txt a/d.txt e.txt f.md
echo a/*.txt
echo */b/*.txt
echo a/**/*.txt
x='*.txt'
echo $x
setopt nullglob
echo zzz*
setopt globdots
echo a/* 
setopt extendedglob
echo ^*.txt
echo a/[bd].txt
