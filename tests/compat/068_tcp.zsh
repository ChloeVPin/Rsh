zmodload zsh/net/tcp
port=$(( 40000 + RANDOM % 20000 ))
ztcp -l $port
lfd=$REPLY
[[ -n $lfd ]] && echo listening
ztcp -L | awk '{print $2}'
ztcp 127.0.0.1 $port
cfd=$REPLY
ztcp -a $lfd
afd=$REPLY
print -u $afd "hello"
read -u $cfd line
echo "got:$line"
ztcp -c $cfd
ztcp -c $afd
ztcp -c $lfd
echo done
