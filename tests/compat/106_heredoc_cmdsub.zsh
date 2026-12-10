# Here-documents inside command substitution: `)` in the body must not close
# the substitution, and heredoc text keeps its quoting markers internal.
x=$(cat <<INNER
hello ) world
INNER
)
print -r -- "heredoc:[$x]"
y=$(cat <<'Q'
unmatched ) here
Q
)
print -r -- "quoted:[$y]"
m=$(cat <<ONE
first ) one
ONE
cat <<TWO
second ) two
TWO
)
print -r -- "multi:[$m]"
print -r -- "arith:$(( 1 << 4 )) $(( 32 >> 2 ))"
p='a)b*c'
print -r -- "chars:[$p]"
cat <<EOF
markers: a)b*c [d] #e ~f
EOF
