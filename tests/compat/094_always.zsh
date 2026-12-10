{ false } always { true }; print -- "a:$?"
{ false } always { false }; print -- "b:$?"
{ true } always { false }; print -- "c:$?"
{ false } always { print -- "d-always:$?" }; print -- "d:$?"
{ true } always { print -- "e-always:$?" }; print -- "e:$?"
f() { { return 2 } always { print -- "f-always:$?" } }; f; print -- "f:$?"
g() { { print g-try } always { return 5 } }; g; print -- "g:$?"
h() { { return 2 } always { return 5 } }; h; print -- "h:$?"
( { exit 3 } always { print -- "exit-always" } ); print -- "exit:$?"
for i in 1 2 3; do { [[ $i == 2 ]] && break; print -- "loop:$i" } always { print -- "loop-always:$i" }; done; print -- "after-loop"
for i in 1 2 3; do { [[ $i == 2 ]] && continue; print -- "cont:$i" } always { print -- "cont-always:$i" }; done
{ print -- try; false } always { print -- always } && print -- and || print -- or
for i in 1 2; do { print -- "t:$i" } always { print -- "a:$i"; break }; done; print -- after
for i in 1 2; do { print -- "t2:$i" } always { continue }; print -- "body:$i"; done; print -- after2
{ true } always { { false } always { print -- nested } }; print -- "nested:$?"
( { true } always { exit 4 } ); print -- "exit-always:$?"
{ print -- try2; false } always { print -- always2; true }; print -- "status:$?"
