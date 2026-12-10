zmodload zsh/system
sysopen -w -o creat,trunc -u fd out.txt
print -u $fd "hello"
sysseek -u $fd 0
sysread -i $fd -s 5 data
echo "data=$data"
echo "pos=$(( systell(fd) ))"
syserror -e msg ENOENT
echo "msg=$msg"
syserror -e msg2 2
echo "msg2=$msg2"
zsystem supports flock && echo flock-ok
: > lockfile
zsystem flock -t 1 -f lkfd lockfile
[[ -n $lkfd ]] && echo locked
zsystem flock -u $lkfd
echo done
