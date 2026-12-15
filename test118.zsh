# P1.14: unbraced `$+name` is-set expansion (zsh 5.9). Alongside the braced
# `${+name}`, zsh expands `$+name` (no braces) to "1" when the parameter is
# set and "0" when it is not. This happens only when `+` is immediately
# followed by an identifier character ([A-Za-z0-9_]); otherwise `$+` stays
# literal (`$+?`, `$+*`, `$+@`, `$+$`, `$+-`, `$+#`, a trailing `$+`).
# All-digit names are positional parameters parsed with zstrtol, so `$+00`
# is positional 0 (i.e. `$0`, always set) and `$+1x` is positional 1
# followed by the literal "x". Single quotes and `\$` suppress the test;
# double quotes, unquoted heredocs, assignment RHS and the arithmetic
# contexts `((...))` / `$((...))` expand it. Functions live in a separate
# table, so `$+funcname` is 0. An empty-but-declared array is still "set".
# Every line is deterministic so zsh and rsh stdout must match exactly.

a=(1 2 3)
aa=()
myfunc() { :; }
unset NOTSETTEMP us

# --- probe 1: basic names and special single chars ---
print "01a [$+PATH]"
print "01b [$+NOTSETXYZ]"
print "01c [$+UID]"
print "01d [$+0]"
print "01e [$+1]"
print "01f [$+00]"
print "01g [$+11]"
print "01h [$+?]"
print "01i [$+*]"
print "01j [$+@]"
print "01k [$+$]"
print "01l [$+-]"
print "01m [$+#]"
print "01n [$+1x]"
# $+$PPID leaves `$+` literal then expands $PPID; the pid differs per shell,
# so compare against the expected concatenation instead of printing it.
if [[ $+$PPID == '$+'$PPID ]]; then print "01o [ppid-ok]"; else print "01o [ppid-bad]"; fi

# --- probe 2: quoting ---
print "02a [$+PATH]"
print '02b [$+PATH]'
print -r -- "02c [$+PATH]"
print "02d [\$+PATH]"

# --- probe 3: word combinations ---
print "03a [x$+PATHy]"
print "03b [$+PATH$+NOTSETXYZ]"
print "03c [$+PATH $+NOTSETXYZ]"

# --- probe 4/13: arrays, subscripts, empty arrays, unset positionals ---
print "04a [$+a]"
print "04b [$+a[1]]"
print "04c [$+a[9]]"
print "04d [$+#a]"
print "04e [$+aa]"
print "04f [${+aa[@]}]"
print "04g [$+us]"
print "04h [$+us[1]]"

# --- probe 5: unset then set later in the same script ---
print "05a [$+NOTSETTEMP]"
NOTSETTEMP=hello
print "05b [$+NOTSETTEMP]"

# --- probe 6: braced regression ---
print "06a [${+PATH}]"
print "06b [${+NOTSETXYZ}]"
print "06c [${+a[@]}]"
print "06d [${+a[*]}]"
print "06e [${+a[1]}]"
print "06f [${+a[9]}]"

# --- probe 7: `$+` alone / end of word / `$+~` ---
print "07a [$+]"
print "07b [x$+]"
print "07c [$+~]"
print "07d [$+/]"

# --- probe 8: arithmetic contexts ---
if (( $+PATH )); then print "08a [true]"; else print "08a [false]"; fi
if (( $+NOTSETXYZ )); then print "08b [true]"; else print "08b [false]"; fi
print "08c [$(( $+PATH ))] [$(( $+NOTSETXYZ ))]"
print "08d [$(( $+1 ))] [$(( $+0 ))]"

# --- probe 9: heredocs (unquoted expands, quoted is literal) ---
print "09a start"
cat <<EOF
09b [$+PATH] [$+NOTSETXYZ] [${+PATH}]
EOF
cat <<'EOF'
09c [$+PATH] [$+NOTSETXYZ]
EOF

# --- probe 11: for-loop / globbing of the result ---
for v in $+PATH; do print "11a [$v]"; done
for v in $+NOTSETXYZ; do print "11b [$v]"; done

# --- probe 12: functions and options ---
print "12a [$+myfunc]"
print "12b [${+myfunc}]"
print "12c [$+options]"
print "12d [$+SECONDS]"

# --- assignment RHS and escape suppression ---
zv=$+PATH
print "13a [$zv]"
for v in \$+PATH; do print "13b [$v]"; done