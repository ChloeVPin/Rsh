# Unbraced `$+name` is-set expansion (roadmap P1.14). zsh expands `$+name`
# (no braces) to 1/0 — "is parameter name set?" — when `+` is followed by an
# identifier or a digit-run name; otherwise `$+` stays literal. Set-ness
# means "exists in the parameter table": set-but-empty and typeset-declared
# null count, and so does an empty array. Digit names are decimal positional
# indices (leading zeros allowed; 0 is always set). The test works unquoted,
# in double quotes, in heredocs with unquoted delimiters, in `$((...))` and
# `((...))`, inside subscripts and via eval; single quotes keep it literal.
# Braced `${+name}` accepts only identifier/digit names (anything else is a
# bad substitution) and applies trailing :modifier chains to the 1/0 result.
# Every line is deterministic; stdout+status must match zsh exactly.

v=x
print $+v                    # 1
print $+zzz_unset_114        # 0
print "$+v"                  # 1
print '$+v'                  # $+v
print "$+zzz_unset_114"      # 0
unset v
print $+v                    # 0
v=
print $+v                    # 1  (set but empty)
typeset t2
print $+t2                   # 1  (declared)
a=(1 2)
print $+a $+a[1] $+a[5] $+a[@] $+a[*]   # 1 1 0 1 1
a=()
print $+a $+a[1]             # 1 0
print ${+a} ${+a[@]} ${+a[1]}          # 1 1 0
print ${+PATH} ${+zzz_unset_114}       # 1 0
print $+UID $+0              # 1 1
print $+PATH:$+zzz_unset_114           # 1:0
q=7
print x$+q y$+qz             # x1 y0
print $+q$+q                 # 11
print $+q:h $+q:t $+q:u $+q:s/1/ONE/   # . 1 1 ONE
print ${+q:h} ${+q:s/1/ONE/}           # . ONE
print $(( $+q + $+zzz_unset_114 ))     # 1
if (( $+q )); then print arith-yes; fi # arith-yes
if [[ $+zzz_unset_114 -eq 0 ]]; then print cond-yes; fi  # cond-yes
a=(x y)
print $a[$+q] ${a[$+q]}      # x x
cat <<EOF
$+q $+zzz_unset_114
EOF                          # 1 0
cat <<'EOF'
$+q $+zzz_unset_114
EOF                          # $+q $+zzz_unset_114
eval 'print $+q'             # 1
print "[$(print $+q)]"       # [1]
for i in $+q; do echo "[$i]"; done    # [1]
if $+q; then print T; else print F; fi  # F (runs command "1" -> not found)
set -- a b
print $+1 $+2 $+3            # 1 1 0
set -- a b c d e f g h i j k l
print $+12 $+11 $+1          # 1 1 1  (greedy digits)
print $+options $+jobtexts   # 1 1
print $+OPTARG               # 1  (always defined in zsh)