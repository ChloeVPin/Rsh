print -v out "hello"
echo "out=$out"
{ read -t 0.05 v; echo "timeout=$? v=[$v]"; } < /dev/null
printf 'x\n' | { read -t 1 v; echo "got=[$v]"; }
