[[ abc == a* ]] && echo m1
[[ abc != x* ]] && echo m2
[[ -n abc ]] && echo m3
[[ -z "" ]] && echo m4
[[ 3 -gt 2 ]] && echo m5
[[ 3 -eq 3 && 2 -lt 3 ]] && echo m6
[[ 1 -eq 2 || 2 -eq 2 ]] && echo m7
[[ ! -e /nonexistent-xyz ]] && echo m8
[[ -f /etc/passwd ]] && echo m9
[[ foo = f* ]] && echo m10
[[ "a b" == "a b" ]] && echo m11
[[ abc =~ b.* ]] 2>/dev/null
[ abc = abc ] && echo t1
[ 5 -gt 3 ] && echo t2
[ -d /tmp ] && echo t3
[ ! -f /nonexistent ] && echo t4
[ -n "x" -a -z "" ] && echo t5
test -e /etc/passwd && echo t6
x=foo
[[ $x == f* ]] && echo m12
case $x in
  f*) echo c1 ;;
esac
