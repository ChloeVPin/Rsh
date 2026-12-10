x="a b"
f() {
  setopt localoptions
  setopt shwordsplit
  g() { echo "inner-n=$#"; }
  g $x
}
f
g() { echo "outer-n=$#"; }
g $x
h() {
  emulate -L zsh
  setopt nullglob
  echo "h-null:"
  echo no-such-*
}
h
echo "after:"
echo no-such-*
