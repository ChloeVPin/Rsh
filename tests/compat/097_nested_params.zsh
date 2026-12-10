# Nested parameter expansions: ${(flags)${inner}} and related forms.
a=(1 2 3)
x=abc
v=a,b,c
s="a b  c"
print -r -- ${(j:,:)${(@)a}}
print -r -- ${(S)${(s: :)s}}
print -r -- ${(U)${x}}
print -r -- ${(L)${(U)x}}
print -r -- ${(U)${x:-word}}
print -r -- ${#${x}}
print -r -- ${${x}}
print -r -- ${${x}:h}
print -r -- ${${x}#a}
print -r -- ${${x}%c}
print -r -- ${${x}:-w}
print -r -- ${${x}//a/b}
print -r -- ${(j:,:)${(s:,:)v}}
print -r -- ${#${x}:h}
print -r -- ${#${x}#a}
