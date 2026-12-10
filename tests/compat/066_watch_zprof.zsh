zmodload zsh/watch
log | wc -l
WATCH=all
log | wc -l
zmodload zsh/zprof
f() { :; }
g() { f; f; }
g
zprof > /dev/null
echo "zprof=$?"
zprof -c
zprof | wc -l
