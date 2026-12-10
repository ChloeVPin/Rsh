setopt extendedglob
touch a.txt b.md c.txt
echo ^*.txt
echo *.txt~a.txt
[[ foobar == foo*bar ]] && echo star
[[ abc == [a-c]bc ]] && echo class
[[ abc == a?c ]] && echo q
[[ abc == ^x* ]] && echo neg
x=abc
if [[ $x == a* ]]; then echo branch; fi
case $x in
  a*) echo case-a ;;
  *) echo case-other ;;
esac
