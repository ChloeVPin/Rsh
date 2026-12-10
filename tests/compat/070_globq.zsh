setopt extendedglob
mkdir -p d
touch a.txt b.md Foo.TXT
echo *(#q.)
echo *(#q/)
echo "[$(echo *(#qN))]"
echo *.TXT(#i)
echo (#i)*.txt
echo ^*.txt
