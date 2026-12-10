# Parameter modifiers, anchored replacement, array indices, arithmetic.
x=/a/b/c.txt
print -r -- $x:h $x:t $x:r $x:e
print -r -- $x:h:t $x:t:r
y=AbC
print -r -- $y:l $y:u
w="a b"
print -r -- ${w:q}
v=a-b-c
print -r -- ${v:s/b/X/} ${v:gs/b/X/} $v:s/a/Y/
z=abcabc
print -r -- ${z/#a/X} ${z/%c/X} ${z/#*b/X} ${z/%b*/X}
print -r -- ${z//#a/X} ${z//%c/X} ${z/#/X} ${z/%/X}
n="a b  c d"
print -r -- ${(w)#n}

a=(1 2 3)
a[-1]=9
print -r -- $a
b=(1 2 3)
b[-5]=0
print -r -- $b
c=(1 2 3)
print -r -- ${c[@]} ${c[2,-1]} ${c[-1]}

print -- $(( 017 )) $(( 08 )) $(( 0x1f ))
printf '%f|%.2f|%e|%E|%g|%g\n' 1.5 1.5 1.5 1.5 1.5 1234567

f() { print -- ${funcstack[1]} ${#funcstack} ${funcstack[@]}; }
f
