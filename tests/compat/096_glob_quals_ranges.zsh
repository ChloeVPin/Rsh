# Glob qualifiers: negation and file modes; numeric range patterns.
touch f1 f2 f3 g1
mkdir sub
chmod 600 f1
chmod 644 f2 g1

print -r -- *(.^f2)
print -r -- *(.^/)
print -r -- *(^.)
print -r -- *(^/^.)
print -r -- *(^^/)
print -r -- *(f644)
print -r -- *(f=644)
print -r -- *(f+600)
print -r -- *(f?00)
print -r -- *(^f644)
print -r -- *(.f600)
print -r -- *(f:u=rw,g=r,o=r:)

touch a1 a2 a10 b1
print -r -- a<1-2>
print -r -- a<1->
print -r -- a<-2>
print -r -- a<2-2>
print -r -- a<01-02>
print -r -- a<->
