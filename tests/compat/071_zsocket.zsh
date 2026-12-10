zmodload zsh/net/socket
sock=$PWD/sock1
zsocket -l $sock
lfd=$REPLY
[[ -n $lfd ]] && echo listening
zsocket $sock
cfd=$REPLY
zsocket -a $lfd
afd=$REPLY
print -u $afd "ping"
read -u $cfd got
echo "got:$got"
exec {cfd}>&-
exec {afd}>&-
exec {lfd}>&-
rm -f $sock
echo done
