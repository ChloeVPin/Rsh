# foreach ... end loops and their status.
foreach x (a b); print -- $x; end; print -- "after:$?"
foreach x (a b)
  print -- "multi:$x"
end
foreach x in a b; do print -- "do:$x"; done
foreach x in c d; print -- "in-short:$x"; end
foreach x (1 2); false; end
print -- "false-status:$?"
foreach x (1 2); print -- $x; true; end
print -- "true-status:$?"
foreach x (); print never; end
print -- "empty:$?"
foreach x (a b); if [[ $x == a ]]; then print skip; continue; fi; print -- "cont:$x"; end
