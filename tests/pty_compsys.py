#!/usr/bin/env python3
"""Compsys foundation test for rsh, driven through a real pty.

Run: python3 tests/pty_compsys.py [path-to-rsh]
"""
import os
import pty
import select
import sys
import tempfile
import time

RSH = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else "./target/release/rsh")


def main():
    workdir = tempfile.mkdtemp(prefix="rsh-compsys-")
    os.makedirs(os.path.join(workdir, "fp"))
    with open(os.path.join(workdir, "fp", "_mycmd"), "w") as f:
        f.write("#compdef mycmd\ncompadd -- alpha beta\n")
    with open(os.path.join(workdir, "fp", "_prefixed"), "w") as f:
        f.write("#compdef prefixed\ncompadd -P 'pre' -S 'post' -- x y\n")
    for name in ("foo1.txt", "foo2.txt"):
        open(os.path.join(workdir, name), "w").close()
    helper = os.path.join(workdir, "myprog")
    with open(helper, "w") as f:
        f.write("#!/bin/sh\n")
        f.write('if [ "$1" = "--help" ]; then\n')
        f.write("cat <<'EOF'\n")
        f.write("usage: myprog [options]\n")
        f.write("  -v, --verbose       be verbose\n")
        f.write("  -f, --file=FILE     read FILE\n")
        f.write("  -d, --directory=DIR change to DIR\n")
        f.write("  --count=NUM         count things\n")
        f.write("EOF\n")
        f.write("exit 0\n")
        f.write("fi\n")
        f.write('echo "ran:$@"\n')
    os.chmod(helper, 0o755)
    os.chdir(workdir)

    pid, fd = pty.fork()
    if pid == 0:
        os.execv(RSH, ["rsh", "-f", "-i"])

    buf = b""

    def drain(seconds):
        nonlocal buf
        end = time.time() + seconds
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.05)
            if not r:
                continue
            try:
                data = os.read(fd, 4096)
            except OSError:
                return
            if not data:
                return
            buf += data

    def send(s, delay=0.1):
        os.write(fd, s.encode() if isinstance(s, str) else s)
        time.sleep(delay)

    def run_line(line, settle=0.45):
        send(line + "\n")
        drain(settle)

    def reset():
        nonlocal buf
        buf = b""

    drain(0.5)

    # Define the commands and register the completion functions.
    run_line("mycmd() { echo ran:$@; }")
    run_line("prefixed() { echo pf:$@; }")
    run_line("fpath=(fp)")
    run_line("compinit")
    run_line("echo $_comps[mycmd]")
    assert b"_mycmd" in buf, f"compinit registry failed: {buf[-400:]!r}"

    # Tab completion through the custom function, then menu cycle.
    reset()
    send("mycmd ")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"ran:alpha" in buf, f"custom completion failed: {buf[-600:]!r}"

    # compadd -P/-S.
    reset()
    send("prefixed ")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"pf:prexpost" in buf, f"compadd -P/-S failed: {buf[-600:]!r}"

    # Native _files helper.
    run_line("compdef _files prefixed")
    reset()
    send("prefixed foo")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"pf:foo1.txt" in buf, f"native _files failed: {buf[-600:]!r}"

    # _arguments framework: option argument completion via an action.
    run_line("myprog() { echo ran:$@; }")
    run_line("_myprog() { _arguments '-v[verbose]' '--file[file]:file:_files' '*:arg:(alpha beta)'; }")
    run_line("compdef _myprog myprog")
    reset()
    send("myprog --file ")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"ran:--file foo1.txt" in buf, f"_arguments option action failed: {buf[-800:]!r}"

    # _arguments positional words.
    reset()
    send("myprog ")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"ran:alpha" in buf, f"_arguments positional failed: {buf[-800:]!r}"

    # _describe adds array elements.
    run_line("mydesc() { echo desc:$@; }")
    run_line("myarr=(one two)")
    run_line("_mydesc() { _describe 'vals' myarr; }")
    run_line("compdef _mydesc mydesc")
    reset()
    send("mydesc ")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"desc:one" in buf, f"_describe failed: {buf[-800:]!r}"

    # _describe with descriptions: they appear in the listing, the word is
    # inserted.
    run_line("myarr2=(one:first two:second)")
    run_line("_mydesc2() { _describe 'vals' myarr2; }")
    run_line("mydesc2() { echo d2:$@; }")
    run_line("compdef _mydesc2 mydesc2")
    reset()
    send("mydesc2 ")
    send("\t")
    drain(0.4)
    assert b"first" in buf and b"second" in buf, f"descriptions not listed: {buf[-800:]!r}"
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"d2:one" in buf, f"described menu insert failed: {buf[-800:]!r}"

    # _arguments exclusion lists: -x must not be offered once -a is used.
    run_line("myex() { echo ex:$@; }")
    run_line("_myex() { _arguments '(-x)-a[a]' '(-x)-x[x]'; }")
    run_line("compdef _myex myex")
    reset()
    send("myex -a ")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"ex:-a\r\n" in buf and b"-x" not in buf.split(b"ex:-a")[1], (
        f"exclusion list failed: {buf[-800:]!r}"
    )

    # --opt=value completes the value with the option prefix preserved.
    reset()
    send("myprog --file=foo")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"ran:--file=foo1.txt" in buf, f"attached option value failed: {buf[-800:]!r}"

    # matcher-list: case-insensitive completion.
    run_line("zstyle ':completion:*' matcher-list 'm:{a-zA-Z}={A-Za-z}'")
    reset()
    send("mycmd AL")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"ran:alpha" in buf, f"case-insensitive matcher failed: {buf[-700:]!r}"

    # matcher-list: substring matching.
    run_line("zstyle ':completion:*' matcher-list 'r:|[._-]=* r:|=*'")
    reset()
    send("mycmd eta")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"ran:beta" in buf, f"substring matcher failed: {buf[-700:]!r}"

    # _files with a -g pattern filters by glob.
    run_line("myglob() { echo gl:$@; }")
    run_line('_myglob() { _arguments \'*:file:_files -g "*.txt"\'; }')
    run_line("compdef _myglob myglob")
    reset()
    send("myglob f")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"gl:foo1.txt" in buf, f"_files -g failed: {buf[-800:]!r}"

    # _values -s: complete the last segment, excluding used values.
    run_line("myvals() { echo vals:$@; }")
    run_line("_myvals() { _values -s , 'color' 'red[red]' 'green[green]' 'blue[blue]'; }")
    run_line("compdef _myvals myvals")
    reset()
    send("myvals red,g")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"vals:red,green" in buf, f"_values -s failed: {buf[-800:]!r}"

    # compstate[insert]=menu inserts the first match immediately.
    run_line("mymenu() { echo menu:$@; }")
    run_line("_mymenu() { compstate[insert]=menu; compadd -- aaa aab aac; }")
    run_line("compdef _mymenu mymenu")
    reset()
    send("mymenu ")
    send("\t")
    send("\r")
    drain(0.5)
    assert b"menu:aaa" in buf, f"compstate insert=menu failed: {buf[-800:]!r}"

    # -S allows attached short-option arguments (-ofoo).
    run_line("myatt() { echo att:$@; }")
    run_line("_myatt() { _arguments '-o+[output]:file:_files'; }")
    run_line("compdef _myatt myatt")
    reset()
    send("myatt -ofoo")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"att:-ofoo1.txt" in buf, f"attached short option failed: {buf[-800:]!r}"

    # -A pattern: words matching it are not counted as arguments, so options
    # are still completed after them.
    run_line("mya() { echo a:$@; }")
    run_line("_mya() { _arguments -A 'foo' '-z[zzz]' '1:first:(one)' '*:rest:(many)'; }")
    run_line("compdef _mya mya")
    reset()
    send("mya foo -")
    send("\t")
    send("\r")
    drain(0.5)
    assert b"a:foo -z" in buf, f"_arguments -A failed: {buf[-800:]!r}"

    # -M match specification applies to option-name completion.
    run_line("myM() { echo m:$@; }")
    run_line("_myM() { _arguments -M 'm:{a-zA-Z}={A-Za-z} r:|[_-]=*' '-x[xx]'; }")
    run_line("compdef _myM myM")
    reset()
    send("myM -X")
    send("\t")
    send("\r")
    drain(0.5)
    assert b"m:-x" in buf, f"_arguments -M failed: {buf[-800:]!r}"

    # Completion groups (-J) are shown with their group headers.
    run_line("mygrp() { echo grp:$@; }")
    run_line("_mygrp() { compadd -J fruits -- apple apricot; compadd -J veggies -- carrot; }")
    run_line("compdef _mygrp mygrp")
    reset()
    send("mygrp ")
    send("\t")
    drain(0.4)
    assert b"fruits" in buf and b"veggies" in buf, f"groups not listed: {buf[-800:]!r}"
    send("\t")
    send("\r")
    drain(0.5)
    assert b"grp:apple" in buf, f"group menu insert failed: {buf[-800:]!r}"

    # _describe with parallel name/insert arrays.
    run_line("dnames=(alpha beta)")
    run_line("dvals=(first second)")
    run_line("myd3() { echo d3:$@; }")
    run_line("_myd3() { _describe 'pair' dnames dvals; }")
    run_line("compdef _myd3 myd3")
    reset()
    send("myd3 ")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"d3:first" in buf, f"_describe two-array failed: {buf[-800:]!r}"

    # Legacy compctl: glob pattern, then directory-only completion.
    run_line("mylegacy() { echo leg:$@; }")
    run_line("compctl -g '*.txt' mylegacy")
    reset()
    send("mylegacy ")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"leg:foo1.txt" in buf, f"compctl -g failed: {buf[-800:]!r}"

    run_line("compctl -d mylegacy")
    reset()
    send("mylegacy ")
    send("\t")
    send("\r")
    drain(0.5)
    assert b"leg:fp/" in buf, f"compctl -d failed: {buf[-800:]!r}"

    # compcall from a user-defined completion widget (zsh/complete).
    run_line("mycomp() { compcall }")
    run_line("zle -N mycomp")
    run_line("bindkey '^T' mycomp")
    reset()
    send("mycmd ")
    send("\x14")
    send("\x14", 0.2)
    send("\r")
    drain(0.5)
    assert b"ran:alpha" in buf, f"compcall failed: {buf[-800:]!r}"

    # -s option stacking: -a completes to -ab, then continues to -abc.
    run_line("mystack() { echo st:$@; }")
    run_line("_mystack() { _arguments -s '-a[a]' '-b[b]' '-c[c]'; }")
    run_line("compdef _mystack mystack")
    reset()
    send("mystack -a")
    send("\t")
    send("\t", 0.2)
    send("\x1b[C")  # right arrow clears the menu
    send("\t")
    send("\r")
    drain(0.5)
    assert b"st:-abc" in buf, f"option stacking failed: {buf[-900:]!r}"

    # _arguments -- : derive specs from myprog --help.
    run_line("PATH=$PWD:$PATH")
    run_line("_myhelp() { _arguments --; }")
    run_line("compdef _myhelp myprog")
    reset()
    send("myprog --f")
    send("\t")          # -> --file
    send("\t")          # argument completes files
    send("\t", 0.2)      # pick foo1.txt
    send("\r")
    drain(0.6)
    assert b"ran:--file foo1.txt" in buf, f"help-spec file arg failed: {buf[-900:]!r}"

    reset()
    send("myprog --directory ")
    send("\t")
    send("\r")
    drain(0.6)
    assert b"ran:--directory fp/" in buf, f"help-spec dir arg failed: {buf[-900:]!r}"

    # matcher-list is tried in order: the case-insensitive matcher matches
    # "ab" and prevents the substring matcher from also matching "BA".
    run_line("matchercmd() { echo mc:$@; }")
    run_line("_matchercmd() { compadd -- BA ab; }")
    run_line("compdef _matchercmd matchercmd")
    run_line("zstyle ':completion:*' matcher-list 'm:{a-zA-Z}={A-Za-z}' 'r:|=*'")
    reset()
    send("matchercmd a")
    send("\t")
    send("\r")
    drain(0.5)
    assert b"mc:ab" in buf, f"ordered matcher-list failed: {buf[-800:]!r}"

    # compadd -X explanation is printed above the listing.
    run_line("myexp() { echo exp:$@; }")
    run_line("_myexp() { compadd -X 'pick one:' -- alpha beta; }")
    run_line("compdef _myexp myexp")
    reset()
    send("myexp ")
    send("\t")
    drain(0.4)
    assert b"pick one:" in buf, f"compadd -X failed: {buf[-800:]!r}"
    send("\t")
    send("\r")
    drain(0.5)
    assert b"exp:alpha" in buf, f"compadd -X menu failed: {buf[-800:]!r}"

    # compstate[list]= suppresses the listing.
    run_line("mynolist() { echo nl:$@; }")
    run_line("_mynolist() { compstate[list]=; compadd -- one two; }")
    run_line("compdef _mynolist mynolist")
    reset()
    send("mynolist ")
    send("\t")
    drain(0.4)
    assert b"one  two" not in buf, f"compstate[list] suppression failed: {buf[-800:]!r}"
    send("\t")
    send("\r")
    drain(0.5)
    assert b"nl:one" in buf, f"suppressed menu insert failed: {buf[-800:]!r}"

    # -J groups sort within the group, -V groups keep insertion order.
    run_line("myorder() { echo ord:$@; }")
    run_line("_myorder() { compadd -J g1 -- bbb aaa; compadd -V g2 -- zzz yyy; }")
    run_line("compdef _myorder myorder")
    reset()
    send("myorder ")
    send("\t")
    drain(0.5)
    assert b"aaa  bbb" in buf, f"-J sort failed: {buf[-800:]!r}"
    assert b"zzz  yyy" in buf, f"-V order failed: {buf[-800:]!r}"
    send("\x03")
    drain(0.3)

    # +option specs.
    run_line("myplus() { echo pl:$@; }")
    run_line("_myplus() { _arguments '+x[plus option]' '-y[dash option]'; }")
    run_line("compdef _myplus myplus")
    reset()
    send("myplus +")
    send("\t")
    send("\r")
    drain(0.5)
    assert b"pl:+x" in buf, f"+option spec failed: {buf[-800:]!r}"

    # Attached-only argument mode (-o-).
    run_line("myatt2() { echo at:$@; }")
    run_line("_myatt2() { _arguments '-o-[attached]:val:(one two)'; }")
    run_line("compdef _myatt2 myatt2")
    reset()
    send("myatt2 -oo")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"at:-oone" in buf, f"attached-only arg failed: {buf[-800:]!r}"

    # Repeatable option spec (*--item).
    run_line("myrep() { echo rp:$@; }")
    run_line("_myrep() { _arguments '*--item[item]'; }")
    run_line("compdef _myrep myrep")
    reset()
    send("myrep --item -")
    send("\t")
    send("\r")
    drain(0.5)
    assert b"rp:--item --item" in buf, f"repeatable spec failed: {buf[-800:]!r}"

    # opt_args is visible to the completion function after _arguments.
    run_line("myoa() { echo oa:$@; }")
    run_line("_myoa() { _arguments '-f[file]:file:_files' '-v[verbose]'; print -u2 \"OA:${opt_args[-f]}:${opt_args[-v]}\" }")
    run_line("compdef _myoa myoa")
    reset()
    send("myoa -f x -v ")
    send("\t")
    drain(0.6)
    assert b"OA:x:1" in buf, f"opt_args failed: {buf[-900:]!r}"

    # line array: normal arguments after option processing.
    run_line("myline() { echo ln:$@; }")
    run_line("_myline() { _arguments '-v[verbose]' '*:arg:(a b)'; print -u2 \"LINE:${line[@]}\" }")
    run_line("compdef _myline myline")
    reset()
    send("myline -v xx yy ")
    send("\t")
    drain(0.6)
    assert b"LINE:xx yy" in buf, f"line array failed: {buf[-900:]!r}"
    send("\x03")
    drain(0.3)

    # *:: rewrites words/CURRENT to normal arguments for the action.
    run_line("myrest() { echo rt:$@; }")
    run_line("_myrest() { _arguments '*::arg:->norm'; print -u2 \"W:${words[@]} C:$CURRENT\" }")
    run_line("compdef _myrest myrest")
    reset()
    send("myrest -v xx yy ")
    send("\t")
    drain(0.6)
    assert b"W:myrest xx yy  C:4" in buf, f"rest-spec words rewrite failed: {buf[-900:]!r}"
    send("\x03")
    drain(0.3)

    # _multi_parts completes hierarchical array values.
    run_line("mymulti() { echo mp:$@; }")
    run_line("_mymulti() { local parts=(aa/bb aa/cc dd/ee); _multi_parts / parts; }")
    run_line("compdef _mymulti mymulti")
    reset()
    send("mymulti aa/")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.6)
    assert b"mp:aa/bb" in buf, f"_multi_parts failed: {buf[-900:]!r}"

    # Native _options helper completes option names (with `no` forms).
    run_line("optcmd() { echo opt:$@; }")
    run_line("_optcmd() { _options; }")
    run_line("compdef _optcmd optcmd")
    reset()
    send("optcmd ")
    send("\t")
    send("\t", 0.2)
    drain(0.4)
    assert b"braceexpand" in buf, f"_options listing failed: {buf[-900:]!r}"
    send("\x03")
    drain(0.3)
    reset()
    send("optcmd noal")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"opt:noaliases" in buf, f"_options no-prefix failed: {buf[-900:]!r}"

    # Native _tilde helper completes user names, keeping the tilde.
    run_line("zstyle -d ':completion:*' matcher-list")
    run_line("tildecmd() { echo tl:$@; }")
    run_line("_tildecmd() { _tilde; }")
    run_line("compdef _tildecmd tildecmd")
    user = os.path.basename(os.path.expanduser("~"))
    reset()
    send("tildecmd ~" + user[:2])
    send("\t")
    send("\r")
    drain(0.5)
    expected = ("tl:" + os.path.expanduser("~") + "/").encode()
    assert expected in buf, f"_tilde failed: {buf[-900:]!r}"

    send("exit\n")
    try:
        os.close(fd)
    except OSError:
        pass
    os.waitpid(pid, 0)
    print("compsys OK")


if __name__ == "__main__":
    main()
