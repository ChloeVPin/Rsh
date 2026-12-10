zmodload zsh/param/private
f() { private x=1; g; echo "f:$x"; }
g() { echo "g:[${x-unset}]"; }
f
echo "after:[${x-unset}]"
h() { private y=10; i; echo "h:$y"; }
i() { local y=20; echo "i:$y"; }
h
