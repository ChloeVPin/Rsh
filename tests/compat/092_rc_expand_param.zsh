show() { printf '<%s>' "$@"; print }
a=(x y)
show pre${a}
show pre${^a}
show pre${a}post
show pre${^a}post
show ${^a}
show "${^a}"
show "${(@)^a}"
e=("a b" c)
show pre${^e}post
b=()
show X pre${^b}post Y
unset c
show X pre${^c}post Y
d=one
show pre${^d}post
setopt rcexpandparam
show pre${a}
show pre${a}post
show "${a}"
show pre$apost
show pre$^apost
show pre$a:post
show pre$^a:post
f=(1 2)
show ${^a}${^f}
