# ID special parameters UID/EUID/GID/EGID/USERNAME/PPID (roadmap P1.1).
# Both shells run on the same machine, so absolute values are comparable;
# PPID differs per process, so only presence and read-only-ness are checked.
# A failed bare/prefix ID assignment aborts the command list in both shells,
# so failure cases are wrapped in subshells.
[[ $UID == <-> ]] && [[ $EUID == <-> ]] && [[ $GID == <-> ]] && [[ $EGID == <-> ]] && print "ids=numeric"
print "uid-eq-euid=$([[ $UID == $EUID ]] && echo yes || echo no)"
print "gid-eq-egid=$([[ $GID == $EGID ]] && echo yes || echo no)"
print "uname-set=${+USERNAME}"
print "ppid-set=${+PPID}"
if (PPID=1) 2>/dev/null; then print "ppid-writable"; else print "ppid-readonly"; fi
if UID=$UID 2>/dev/null; then print "self-uid-ok"; else print "self-uid-fail"; fi
if EUID=$EUID 2>/dev/null; then print "self-euid-ok"; fi
if GID=$GID 2>/dev/null; then print "self-gid-ok"; fi
if EGID=$EGID 2>/dev/null; then print "self-egid-ok"; fi
if USERNAME=$USERNAME 2>/dev/null; then print "self-uname-ok"; fi
if USERNAME=__rsh_no_such_user__ 2>/dev/null; then print "unknown-uname-st=$?"; else print "unknown-uname-fail"; fi
n=$UID
if UID=$n 2>/dev/null; then print "var-uid=$UID"; fi
if (UID=1) 2>/dev/null; then print "sub-ok"; else print "sub-fail=$?"; fi
if (UID=1 print SUBPREFIX) 2>/dev/null; then print "subprefix-ok"; else print "subprefix-fail=$?"; fi
if UID=1 /bin/true 2>/dev/null; then print "ext-ok"; else print "ext-fail=$?"; fi
if UID=$UID print PREFIXED; then print "prefix-ok"; fi
print "after-uid=$UID"
if (USERNAME=__rsh_no_such_user__ print UNAME-PREFIX) 2>/dev/null; then print "uname-prefix-ok"; fi
