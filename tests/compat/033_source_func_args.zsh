cat > lib.zsh <<'EOF'
echo "src0:${0##*/}"
echo "src@:$@"
echo "srcn:$#"
EOF
source lib.zsh a b
echo "after-source:$#"
f() {
  echo "f0:$0"
  echo "f@:$@"
}
f x y
echo "top0:${0##*/}"
