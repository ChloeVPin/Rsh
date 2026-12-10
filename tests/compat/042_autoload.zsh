mkdir -p fp
cat > fp/myfn <<'EOF'
echo "loaded-fn:$#:$1"
EOF
cat > fp/defn <<'EOF'
defn() {
  echo "defined:$1"
}
EOF
fpath=(fp)
autoload myfn
myfn a b
autoload defn
defn x
autoload -Uz myfn
myfn z
