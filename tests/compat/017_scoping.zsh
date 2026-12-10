x=global
f() {
  local x=f1
  g
  echo "f:$x"
}
g() {
  echo "g:$x"
  x=changed
}
f
echo "after:$x"
h() {
  local y=1
  i
  echo "h:$y"
}
i() {
  echo "i:$y"
  y=2
}
h
j() {
  local z=1
  k
}
k() {
  local z=2
  echo "k:$z"
}
j
echo "no z:${z-unset}"
