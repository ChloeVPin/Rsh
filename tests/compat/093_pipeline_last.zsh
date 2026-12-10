# The last pipeline element runs in the current shell for builtins,
# functions and compound commands; explicit subshells still fork.
print a b c | read x y
print -- "read:$x:$y"
f() { from_func=yes; }
print a | f
print -- "function:$from_func"
print a | { from_brace=yes; }
print -- "brace:$from_brace"
print a | while read line; do from_while=$line; done
print -- "while:$from_while"
print a | if read line; then from_if=$line; fi
print -- "if:$from_if"
print a | ( from_sub=$line )
print -- "subshell:${from_sub:-empty}"
print a | for item in one; do from_for=$item; done
print -- "for:$from_for"
printf 'x\ny\n' | while read line; do print -- "line:$line"; done
print a b | read -r first second
print -- "split:$first/$second"
print a | read -A collected
print -- "array:${(j:,:)collected}"
