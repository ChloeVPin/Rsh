false
echo $?
echo $status
true
echo $?
set -- a b c
echo $# $ARGC
echo $argv
echo $argv[2]
echo "$@"
echo "$*"
sleep 0.02 &
wait
echo "waited:$?"
echo ${pipestatus}
false | true
echo ${pipestatus[@]}
echo $pipestatus[1]
true | false | true
echo ${pipestatus}
echo done
