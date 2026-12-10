zmodload zsh/mathfunc
echo $(( sin(0) ))
echo $(( sqrt(16) ))
echo $(( int(3.9) ))
echo $(( abs(-3) ))
zmodload zsh/zutil
set -- -a -b val -c x y
zparseopts -A opts a b: c
print -l -- ${(kv)opts}
echo "rest:$@"
set -- -a -b val -c x y
zparseopts -D -E -A o2 a b: c
print -l -- ${(kv)o2}
echo "rest2:$@"
zmodload zsh/stat
stat +size /etc/hosts
stat +mode /etc/hosts
stat -H h /etc/hosts
echo "hsize=$h[size]"
zmodload zsh/system
printf hello | { sysread -s 2 b; echo "[$b]"; }
