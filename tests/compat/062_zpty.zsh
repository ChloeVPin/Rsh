zmodload zsh/zpty
zpty p print -r -- abc
zpty -r p out
print -r -- "len=${#out}"
print -r -- "out=[$out]"
zpty -d p
zpty q cat
zpty -w q hello
zpty -r q line
print -r -- "line=[$line]"
zpty -d q
zpty -L
echo done
