f() {
  cat <<EOF
in function $1
EOF
}
f arg1
cat <<A; cat <<B
first
A
second
B
cat <<EOF | tr a-z A-Z
lower
EOF
cat <<'NOEXP'
$notexpanded `nope`
NOEXP
x=5
cat <<EOF
value: $x and $(echo cmd) and $((x+1))
EOF
cat <<-TAB
	indented
	TAB
cat <<EOF
line with trailing spaces   
EOF
