# Anonymous functions: () { list } args
() { print -- "argc=$# args=$* one=$1"; } a b c
() { print -- "zero=$#"; }
x=outer
() { x=inner; }
print -- "x=$x"
() { print -- "0=[$0] stack=${funcstack[1]}:${#funcstack}"; } first second
() print -- simple hi
f() { print -- "f-before:$#:$1"; () { print -- "anon:$#:$1"; } inner; print -- "f-after:$#:$1"; }
f outer
() { return 5; print -- no; }; print -- "return:$?"
() { print -- body } > anon_out.txt
cat anon_out.txt
rm anon_out.txt
() { typeset localv=1; print -- "inside=${localv:-none}"; }; print -- "outside=${localv:-unset}"
nf() { typeset nlocal=1; }; nf; print -- "named-local=${nlocal:-unset}"
touch g1 g2
() { print -- "glob:$1:$2" } *
() { print -- "cmd:$1" } $(print sub)
() { print -- a; } first | cat
() { print -- "pipe-builtin:$1"; } first | read ignored
print -- "done:$?"
