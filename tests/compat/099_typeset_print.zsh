x=plain; typeset -p x
typeset s=scalar; typeset -p s
typeset -i n=5; typeset -p n
typeset -i n2; typeset -p n2
typeset -a a=(one two "three four"); typeset -p a
typeset -a ae=(); typeset -p ae
typeset -A h=(k1 v1 "k 2" "v 2"); typeset -p h
typeset -A he=(); typeset -p he
typeset -F 2 f=1.2345; typeset -p f
typeset -E 3 e=1234.5; typeset -p e
typeset -F f2=2.5; typeset -p f2
typeset -l lo=AbC; typeset -p lo
typeset -u up=abc; typeset -p up
typeset -r ro=value; typeset -p ro
typeset -x ex=value; typeset -p ex
typeset -U uq=dup; typeset -p uq
typeset -ix combo=42; typeset -p combo
typeset -rx rex=both; typeset -p rex
typeset -ax ax=(1 2); typeset -p ax
typeset -aU au=(b a b); typeset -p au
typeset -lU lu=ABC; typeset -p lu
v="a'b"; typeset -p v
v2='a"b'; typeset -p v2
v3=$'a\nb'; typeset -p v3
v4='a$b`c'; typeset -p v4
v5='back\slash'; typeset -p v5
typeset -i neg=-7; typeset -p neg
typeset -i big=1234567890123; typeset -p big
typeset -aU au=(b a b); typeset -p au
typeset -lU lu=ABC; typeset -p lu
v="a'b"; typeset -p v
v2='a"b'; typeset -p v2
v3=$'a\nb'; typeset -p v3
v4='a$b`c'; typeset -p v4
v5='back\slash'; typeset -p v5
v6=''; typeset -p v6
v7='tab	here'; typeset -p v7
typeset -i neg=-7; typeset -p neg
typeset -i big=1234567890123; typeset -p big
typeset -ri ri=5; typeset -p ri
typeset -rU rU=x; typeset -p rU
typeset -xA xa=(k v); typeset -p xa
typeset -Ax xh=(k v); typeset -p xh
typeset -F 3 fe=1.5; typeset -p fe
typeset -E 2 ee=1.5; typeset -p ee
typeset foo; typeset -p foo
typeset -a abare; typeset -p abare
typeset -A hbare; typeset -p hbare
typeset -i ibare; typeset -p ibare
typeset -l lbare; typeset -p lbare
arr=(x y); typeset -p arr
typeset -p HOME | head -1
