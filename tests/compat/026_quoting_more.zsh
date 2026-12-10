echo $'tab\there'
echo $'newline\nhere'
echo $'hex\x41\x42'
echo $'octal\101\102'
echo $'unicode\u00e9'
echo $'quote\'inside'
echo "a"b'c'
echo "x"'y'"z"
x=
echo "[$x]"
echo "[${x:-d}]"
echo "[${x-d}]"
echo "[${x:+a}]"
unset u
echo "[${u-d}]"
echo "[${u:-d}]"
echo ${#}
set -- a b c
echo ${#}
echo ${#@}
echo ${#*}
echo ${#argv}
IFS=:
x="a:b:c"
echo "$x"
setopt shwordsplit
f() { echo "n=$#"; }
f $x
f "$x"
