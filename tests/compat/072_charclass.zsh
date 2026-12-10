setopt extendedglob
[[ abc == [[:alpha:]]## ]] && echo alpha
[[ 123 == [[:digit:]]## ]] && echo digit
[[ "a b" == *[[:space:]]* ]] && echo space
[[ "a1" == [[:alnum:]][[:digit:]] ]] && echo alnum
[[ "A" == [[:upper:]] ]] && echo upper
[[ "a" == [[:lower:]] ]] && echo lower
[[ "dead" == [[:xdigit:]]## ]] && echo xdigit
[[ "!" == [[:punct:]] ]] && echo punct
[[ "x" == [[:alpha:]] && "1" == [[:digit:]] ]] && echo and
[[ "5" == [![:alpha:]] ]] && echo negated
