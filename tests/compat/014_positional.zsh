set -- a b c
echo $# $1 $2 $3
echo "$@"
echo "$*"
shift
echo $# $1
shift 2
echo $#
for p; do echo "pos:$p"; done
set -- x y
for p; do echo "p:$p"; done
f() { echo "in f: $# [$1]"; }
f 1 2 3
echo "after: $#"
