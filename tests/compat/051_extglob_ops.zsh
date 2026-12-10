setopt extendedglob
[[ aab == (a|b)# ]] && echo alt-rep
[[ abab == (ab)# ]] && echo ab-rep
[[ Aa == (#i)a# ]] && echo ci-rep
[[ ABC == (#i)abc ]] && echo ci-lit
[[ file42 == file<1-100> ]] && echo range
[[ file42 == file<100-200> ]] || echo norange
[[ v7 == v<-> ]] && echo any-range
[[ abc == ^x* ]] && echo neg
[[ abc.txt == *.txt~*.md ]] && echo excl
[[ foo == f#oo ]] && echo zero-rep
[[ fooo == fo## ]] && echo one-plus
