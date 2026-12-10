setopt extendedglob
[[ abc == (#s)a* ]] && echo start-ok
[[ abc == *c(#e) ]] && echo end-ok
[[ abc == a(#s)* ]] || echo no-start-mid
[[ abc == *b(#e) ]] || echo no-end-mid
[[ abc == (#s)abc(#e) ]] && echo both-ok
[[ abc == (#s)* ]] && echo star-start
[[ "" == (#s)(#e) ]] && echo empty-both
[[ abc == (#b)(#s)(a*)(#e) ]] && echo "cap=$match[1]"
[[ abc == (#b)(a*)(#e) ]] && echo "cap2=$match[1]"
