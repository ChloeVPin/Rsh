f() {
  echo "f:$1:$2"
  return 3
}
f a b
echo "status:$?"
fact() {
  if (( $1 <= 1 )); then
    echo 1
  else
    echo $(( $1 * $(fact $(( $1 - 1 ))) ))
  fi
}
echo "fact5:$(fact 5)"
g() {
  local v=inner
  echo $v
}
v=outer
g
echo $v
h() {
  echo "args:$#:[$1]:[$2]"
}
h one two
h
echo done
