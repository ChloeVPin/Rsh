# Glob qualifiers: size with units, device types, and marking.
print -r -- "L0:$(print -r -- *(L0))"
print -r -- "L1:$(print -r -- *(L1))"
print -r -- "Lk0:$(print -r -- *(Lk0))"
print -r -- "Lk1:$(print -r -- *(Lk1))"
print -r -- "Lk-2:$(print -r -- *(Lk-2))"
print -r -- "Lk+1:$(print -r -- *(Lk+1))"
print -r -- "Lm1:$(print -r -- *(Lm1))"
print -r -- "Lp2:$(print -r -- *(Lp2))"
print -r -- "tty-c:$(print -r -- /dev/tty(%c))"
print -r -- "null-c:$(print -r -- /dev/null(%c))"
print -r -- "disk-b:$(print -r -- /dev/disk0(%bN))"
print -r -- "tty-any:$(print -r -- /dev/tty(%))"
dev=$(python3 -c 'import os; print(os.stat(".").st_dev)')
print -r -- "dev:$(print -r -- *(d$dev))"
print -r -- "dev1:$(print -r -- *(d1N))"
print -r -- "M:$(print -r -- *(M))"
print -r -- "T:$(print -r -- *(T))"
print -r -- "MT:$(print -r -- *(MT))"
print -r -- "TM:$(print -r -- *(TM))"
print -r -- "filter:$(print -r -- *(e:'[[ $REPLY == s1* ]]':))"
print -r -- "rename:$(print -r -- *(e:'REPLY=X-$REPLY':))"
print -r -- "array:$(print -r -- *(e:'reply=(a b)':))"
nt() { [[ $REPLY == s1024 ]] }
print -r -- "func:$(print -r -- *(+nt))"
print -r -- "Y:$(print -r -- *(Y3O))"
print -r -- "Y0:$(print -r -- *(Y0N))"
touch plain suid sgid sticky h bar baz
chmod 4755 suid
chmod 2755 sgid
chmod 1755 sticky
print -r -- "s:$(print -r -- *(s))"
print -r -- "S:$(print -r -- *(S))"
print -r -- "t:$(print -r -- *(t))"
print -r -- "nots:$(print -r -- *(^s))"
( print -- *(h) ); print -- "h-status:$?"
( print -- *(k) ); print -- "k-status:$?"
( print -- *(1) ); print -- "digit-status:$?"
print -- *(bar|baz)
print -- *((h))
