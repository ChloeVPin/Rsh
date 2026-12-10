print -- "1:[${:-hello}]"
print -- "2:[${:+hello}]"
name=x; x=val
print -- "3:[${(P)${:-name}}]"
print -- "4:[${#:-hello}]"
print -- "5:[${:-a b}]"
print -- "6:[${:-}]"
print -- "7:[${:-${name}}]"
print -- "8:[${:-$name}]"
print -- "9:[${(U):-abc}]"
print -- "10:[${:+}]"
print -- "11:[${:-\}}]"
print -- "12:[${(j:,:):-a b c}]"
print -- "13:[${:-$(print cmd)}]"
print -- "14:[${(L):-ABC}]"
( print -- ${:=foo} )
print -- "assign:$?"
( print -- ${:?custom} )
print -- "err:$?"
