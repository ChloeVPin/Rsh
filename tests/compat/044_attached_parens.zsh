mkdir -p a/b
touch a/b/x.txt a/d.txt
echo a/(b|d).txt
echo a/(x|d).txt
setopt extendedglob
echo a/(b|d).txt
echo *(/)
echo *(N)
echo *(.)
