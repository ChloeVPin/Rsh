# Error cases for the is-set test (roadmap P1.14). zsh lexes line by line,
# so a bad substitution or a glob abort aborts the script at that line with
# status 1; rsh parses the whole file upfront, so each case is isolated in an
# eval'd subshell (runtime lexing) and compared by status. Braced `${+...}`
# accepts only identifier/digit names — `${+*}`, `${+?}`, `${+}`, `${+1x}`
# &co are "bad substitution" — and a trailing `:modifier` chain must be
# fully known ("unrecognized modifier"). Unquoted `$+?`/`$+*` keep `$+`
# literal and glob-abort ("no matches found") in the empty temp dir; `$+@`
# does not glob (`@` is no glob char); nonomatch makes them literal.
( eval 'print ${+*}' ) 2>/dev/null;       print "star st=$?"
( eval 'print ${+?}' ) 2>/dev/null;       print "quest st=$?"
( eval 'print ${+@}' ) 2>/dev/null;       print "at st=$?"
( eval 'print ${+#}' ) 2>/dev/null;       print "hash st=$?"
( eval 'print ${+$}' ) 2>/dev/null;       print "dollar st=$?"
( eval 'print ${+-}' ) 2>/dev/null;       print "dash st=$?"
( eval 'print ${+!}' ) 2>/dev/null;       print "bang st=$?"
( eval 'print ${+}' ) 2>/dev/null;        print "empty st=$?"
( eval 'print ${+1x}' ) 2>/dev/null;      print "digit-junk st=$?"
( eval 'print ${+PATH]}' ) 2>/dev/null;   print "rbrack st=$?"
( eval 'print ${+PATH:z}' ) 2>/dev/null;  print "unknown-mod st=$?"
( eval 'print ${+PATH:}' ) 2>/dev/null;   print "trailing-colon st=$?"
( eval 'print ${+PATH:h:z}' ) 2>/dev/null; print "mod-then-bad st=$?"
( eval 'print $+?' ) 2>/dev/null;         print "unbraced-q st=$?"
( eval 'print $+*' ) 2>/dev/null;         print "unbraced-star st=$?"
( eval 'print $+@' ) 2>/dev/null;         print "unbraced-at st=$?"
( eval 'setopt nonomatch; print $+?' ) 2>/dev/null; print "nonomatch-q st=$?"
( eval 'setopt nonomatch; print $+*' ) 2>/dev/null; print "nonomatch-star st=$?"
print "end"