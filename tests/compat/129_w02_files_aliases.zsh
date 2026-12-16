# P3 Wave 0 / W0.2: zsh/files registers the zf_* builtins (zf_chgrp
# zf_chmod zf_chown zf_ln zf_mkdir zf_mv zf_rm zf_rmdir zf_sync) alongside
# the unprefixed ones. They are load-gated in rsh: absent before
# `zmodload zsh/files`, plain builtins after (zsh: zsh/files is not
# preloaded, so both shells agree on both states). The zf_* names share
# the base handlers, so only round-trip statuses are compared (error
# message prefixes differ: zsh says "zf_mkdir: ...", rsh keeps the base
# name in its messages).
whence -w zf_ln >/dev/null 2>&1
print "pre-load-rc=$?"
zmodload zsh/files
# (whence -w's "name: type" output format is a pre-existing divergence;
# only its exit statuses and $builtins are compared here.)
found=0
for w in zf_chgrp zf_chmod zf_chown zf_ln zf_mkdir zf_mv zf_rm zf_rmdir zf_sync; do
    whence -w $w >/dev/null 2>&1 && found=$((found + 1))
done
print "found=$found"
print -r -- "builtins-table=${builtins[zf_ln]}"
: > zf_src
zf_ln zf_src zf_dst
print "ln=$?"
print -r -- "linked=$([[ -e zf_dst ]] && echo yes)"
zf_ln -s zf_src zf_slink
print "lns=$?"
zf_mv zf_dst zf_moved
print "mv=$?"
print -r -- "moved=$([[ -e zf_moved ]] && echo yes)"
zf_rm zf_moved zf_slink zf_src
print "rm=$?"
zf_mkdir zf_dir
print "mkdir=$?"
zf_rmdir zf_dir
print "rmdir=$?"
: > zf_c
zf_chmod 600 zf_c
print "chmod=$?"
zf_chown $UID zf_c
print "chown=$?"
zf_chgrp $GID zf_c
print "chgrp=$?"
zf_sync
print "sync=$?"
zf_rm zf_c
print "cleanup=$?"
# failure paths through the aliases
zf_mkdir zf_dir2
zf_mkdir zf_dir2
print "dup-mkdir=$?"
zf_rmdir zf_dir2
zf_rm zf_nosuchfile_zz
print "rm-missing=$?"
zf_ln
print "ln-noargs=$?"