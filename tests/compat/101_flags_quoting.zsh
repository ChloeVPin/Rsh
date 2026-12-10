# Parameter flags: numeric sort, quote levels, unquote, character code,
# extended-glob negation with qualifiers, nested command substitution.
a=(10 2 1)
print -r -- ${(n)a}
print -r -- ${(on)a}
x="a b"
print -r -- ${(q)x} ${(qq)x} ${(qqq)x} ${(q-)x}
print -r -- ${(Q)${(q)x}}
y=65
print -r -- ${(#)y}
y="10+2"
print -r -- ${(#)y}
touch one two
setopt extendedglob
print -r -- ^one(N)
print -- ${$(print -- nested):-default}
print -- ${$(print -n):-fallback}
