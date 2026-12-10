#!/usr/bin/env python3
"""Interactive line-editor test for rsh, driven through a real pty.

Run: python3 tests/pty_editor.py [path-to-rsh]
"""
import os
import pty
import select
import sys
import tempfile
import time

RSH = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else "./target/release/rsh")


def main():
    workdir = tempfile.mkdtemp(prefix="rsh-editor-")
    for name in ("foo1.txt", "foo2.txt"):
        open(os.path.join(workdir, name), "w").close()
    os.makedirs(os.path.join(workdir, "subdir"), exist_ok=True)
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

    def last_output():
        # Everything after the final prompt redraw is the executed command's
        # output plus the next prompt.
        return buf

    drain(0.5)

    # Two commands in history, then Ctrl-R search for the first and run it.
    run_line("echo first second")
    run_line("echo third fourth")
    reset()
    send("\x12")          # Ctrl-R
    send("first")
    send("\r")            # accept search
    send("\r")            # execute accepted line
    drain(0.6)
    assert buf.count(b"first second") >= 1, f"history search failed: {buf[-500:]!r}"

    # Kill word (Ctrl-W) then yank it back (Ctrl-Y).
    reset()
    send("echo hello world")
    send("\x17")          # Ctrl-W
    send("\x19")          # Ctrl-Y
    send("\r")
    drain(0.5)
    assert b"hello world" in buf, f"kill/yank failed: {buf[-500:]!r}"

    # Word motion: Ctrl-A then Alt-F moves past "echo".
    reset()
    send("echo one two")
    send("\x01")          # Ctrl-A
    send("\x1bf")         # Alt-F
    send(" X")
    send("\r")
    drain(0.5)
    assert b"echo X one two" in buf, f"word motion failed: {buf[-500:]!r}"

    # Undo removes the last typed character.
    reset()
    send("echo abc")
    send("\x1f")          # Ctrl-_
    send("\r")
    drain(0.5)
    assert b"echo ab" in buf, f"undo failed: {buf[-500:]!r}"

    # Menu completion: Tab twice inserts the first candidate.
    reset()
    send("echo foo")
    send("\t")
    send("\t", 0.2)
    send("\r")
    drain(0.5)
    assert b"foo1.txt" in buf, f"menu completion failed: {buf[-700:]!r}"

    # bindkey: remap Ctrl-T to accept-line.
    reset()
    send("bindkey '^T' accept-line\n")
    drain(0.4)
    reset()
    send("echo bound")
    send("\x14")  # Ctrl-T now accepts the line
    drain(0.6)
    assert b"bound\r\n" in buf, f"bindkey failed: {buf[-500:]!r}"

    # push-line (Ctrl-Q): stash the line, run another command, then it returns.
    reset()
    send("echo later")
    send("\x11")          # Ctrl-Q
    drain(0.3)
    send("echo now\r")
    drain(0.5)
    assert b"now" in buf, f"push-line first command failed: {buf[-500:]!r}"
    send("\r")            # execute the restored line
    drain(0.5)
    assert b"later" in buf, f"push-line restore failed: {buf[-500:]!r}"

    # insert-last-word (Alt-.).
    run_line("echo foo bar")
    reset()
    send("echo ")
    send("\x1b.")
    send("\r")
    drain(0.5)
    assert b"bar\r\n" in buf, f"insert-last-word failed: {buf[-500:]!r}"

    # copy-prev-word (Alt-_).
    reset()
    send("echo one two")
    send("\x1b_")
    send("\r")
    drain(0.5)
    assert b"one twotwo" in buf, f"copy-prev-word failed: {buf[-500:]!r}"

    # history-search-backward bound to Up.
    run_line("echo hs-unique zzz")
    run_line("bindkey '^[[A' history-search-backward")
    reset()
    send("echo hs")
    send("\x1b[A")
    send("\r")
    drain(0.5)
    assert b"hs-unique zzz" in buf, f"history search failed: {buf[-500:]!r}"

    # sched: a due command runs before the next prompt.
    reset()
    send("sched +0:00 echo sched-ran\r")
    drain(0.7)
    assert b"sched-ran" in buf, f"sched failed: {buf[-600:]!r}"

    # Vi mode: ESC, 0, w, x, i, H edits the argument like vi.
    run_line("bindkey -v")
    reset()
    send("echo hello")
    send("\x1b")
    send("0")
    send("w")
    send("x")
    send("i")
    send("H")
    send("\r")
    drain(0.5)
    assert b"Hello\r\n" in buf, f"vi edit failed: {buf[-700:]!r}"

    # dd clears the line, i returns to insert mode.
    reset()
    send("echo bad")
    send("\x1b")
    send("dd")
    send("i")
    send("echo good\r")
    drain(0.5)
    assert b"good\r\n" in buf, f"vi dd failed: {buf[-700:]!r}"

    # kill-whole-line widget.
    run_line("bindkey '^K' kill-whole-line")
    reset()
    send("echo bad")
    send("\x0b")
    send("echo good\r")
    drain(0.5)
    assert b"good\r\n" in buf, f"kill-whole-line failed: {buf[-600:]!r}"

    # accept-and-hold: run the line and keep it for the next prompt.
    run_line("bindkey '^Y' accept-and-hold")
    reset()
    send("echo held")
    send("\x19")  # accept-and-hold
    drain(0.5)
    send("\r")    # restored line
    drain(0.5)
    assert buf.count(b"held\r\n") >= 2, f"accept-and-hold failed: {buf[-600:]!r}"

    # menu-complete inserts the first candidate immediately.
    run_line("bindkey '^T' menu-complete")
    reset()
    send("echo foo")
    send("\x14")
    send("\r")
    drain(0.5)
    assert b"foo1.txt" in buf, f"menu-complete failed: {buf[-700:]!r}"

    # vared edits a variable in place.
    run_line("foo=bar")
    reset()
    send("vared foo\n")
    drain(0.4)
    send("baz\r")
    drain(0.5)
    send("echo $foo\r")
    drain(0.5)
    assert b"barbaz" in buf, f"vared failed: {buf[-600:]!r}"

    # Custom ZLE widget: defined in shell code, registered with zle -N,
    # bound with bindkey, and run by the editor with BUFFER/CURSOR.
    run_line('mywidget() { BUFFER="echo $BUFFER"; CURSOR=$#BUFFER }')
    run_line("zle -N mywidget")
    run_line("bindkey '^T' mywidget")
    reset()
    send("abc")
    send("\x14")
    send("\r")
    drain(0.5)
    assert b"abc\r\n" in buf, f"custom zle widget failed: {buf[-700:]!r}"

    # Multiline editing via vared: Home is line-aware within the buffer.
    run_line("foo=$'a\\nb'")
    reset()
    send("vared foo\r")
    drain(0.4)
    send("\x01")  # start of current (second) line
    send("X")
    send("\r")
    drain(0.5)
    send("echo ${#foo}\r")
    drain(0.5)
    assert b"4\r\n" in buf, f"multiline vared failed: {buf[-700:]!r}"

    # transpose-words widget.
    run_line("bindkey '^T' transpose-words")
    reset()
    send("echo one two")
    send("\x14")
    send("\r")
    drain(0.5)
    assert b"two one\r\n" in buf, f"transpose-words failed: {buf[-600:]!r}"

    # Bracketed paste: embedded newlines are inserted literally and only
    # executed on Enter.
    reset()
    send("\x1b[200~echo p1\necho p2\x1b[201~")
    send("\r")
    drain(0.6)
    assert b"p1\r\n" in buf and b"p2\r\n" in buf, f"bracketed paste failed: {buf[-700:]!r}"

    # vi find motion: fa jumps to the next 'a', x deletes it.
    run_line("bindkey -v")
    reset()
    send("echo abcabc")
    send("\x1b")
    send("0")
    send("fa")
    send("x")
    send("\r")
    drain(0.5)
    assert b"bcabc\r\n" in buf, f"vi find motion failed: {buf[-700:]!r}"

    # Emacs region: mark and kill-region.
    run_line("bindkey -e")
    run_line("bindkey '^T' kill-region")
    reset()
    send("echo hello")
    send("\x01")  # home
    send("\x00")  # set mark
    send("\x05")  # end
    send("\x14")  # kill-region
    send("echo done\r")
    drain(0.5)
    assert b"done\r\n" in buf, f"kill-region failed: {buf[-700:]!r}"

    # expand-word: expands $HOME in the buffer.
    run_line("bindkey '^T' expand-word")
    reset()
    send("echo $HOME")
    send("\x14")
    send("\r")
    drain(0.5)
    home = os.path.expanduser("~")
    assert (home + "\r\n").encode() in buf, f"expand-word failed: {buf[-700:]!r}"

    # Numeric argument: ESC 3 then Backspace deletes three characters.
    reset()
    send("echo hello")
    send("\x1b3")
    send("\x7f")
    send("\r")
    drain(0.5)
    assert b"he\r\n" in buf, f"numeric argument failed: {buf[-600:]!r}"

    # menu-select: cycle the completion menu with arrow keys.
    run_line("bindkey '^T' menu-select")
    reset()
    send("echo foo")
    send("\t")
    send("\x14")       # enter menu-select on first candidate
    send("\x1b[B")     # down to the second candidate
    send("\r")
    drain(0.5)
    assert b"foo2.txt\r\n" in buf, f"menu-select failed: {buf[-800:]!r}"

    # execute-named-cmd: run a widget by name, and repeat it.
    run_line("bindkey '^T' execute-named-cmd")
    reset()
    send("echo foo")
    send("\x14")
    send("expand-or-complete\r")
    send("\t")
    send("\r")
    drain(0.6)
    assert b"foo1.txt\r\n" in buf, f"execute-named-cmd failed: {buf[-900:]!r}"

    run_line("bindkey '^Y' execute-last-named-cmd")
    reset()
    send("echo foo")
    send("\x19")  # repeats expand-or-complete
    send("\t")
    send("\r")
    drain(0.6)
    assert b"foo1.txt\r\n" in buf, f"execute-last-named-cmd failed: {buf[-900:]!r}"

    # ZLS_COLORS colorizes directory matches in the listing.
    run_line("ZLS_COLORS='di=31'")
    reset()
    send("echo ")
    send("\t")
    drain(0.4)
    assert b"\x1b[31msubdir/" in buf, f"ZLS_COLORS failed: {buf[-800:]!r}"
    send("\x03")
    drain(0.3)

    # neg-argument reverses direction: 2 rights, negate, 1 right -> 1 right.
    reset()
    send("abcdef")
    send("\x01")
    send("\x1b2")
    send("\x1b[C")
    send("\x1b-")
    send("\x1b[C")
    send("X")
    send("\x01")
    send("echo ")
    send("\r")
    drain(0.5)
    assert b"aXbcdef\r\n" in buf, f"neg-argument failed: {buf[-700:]!r}"

    # universal-argument gives a count of 4.
    run_line("bindkey '^T' universal-argument")
    reset()
    send("abcdef")
    send("\x01")
    send("\x14")
    send("\x1b[C")
    send("X")
    send("\x01")
    send("echo ")
    send("\r")
    drain(0.5)
    assert b"abcdXef\r\n" in buf, f"universal-argument failed: {buf[-700:]!r}"

    # infer-next-history fills the next matching history entry.
    run_line("bindkey '^T' infer-next-history")
    run_line("echo infer-aa")
    run_line("echo infer-bb")
    reset()
    send("echo infer-")
    send("\x14")
    send("\r")
    drain(0.5)
    assert b"infer-aa" in buf, f"infer-next-history failed: {buf[-700:]!r}"

    # split-line inserts a newline; Enter then runs both lines.
    run_line("bindkey '^T' split-line")
    reset()
    send("echo part-a")
    send("\x14")
    send("echo part-b")
    send("\r")
    drain(0.6)
    assert b"part-a\r\n" in buf and b"part-b\r\n" in buf, f"split-line failed: {buf[-900:]!r}"

    # history-incremental-pattern-search-backward matches glob patterns.
    run_line("bindkey '^T' history-incremental-pattern-search-backward")
    run_line("echo pattern-xyz")
    reset()
    send("echo pattern-*")
    send("\x14")
    send("\r")  # accept
    send("\r")  # execute
    drain(0.6)
    assert b"pattern-xyz" in buf, f"pattern search failed: {buf[-900:]!r}"

    # copy-prev-shell-word duplicates the previous shell word.
    run_line("bindkey '^T' copy-prev-shell-word")
    reset()
    send("echo alpha-beta ")
    send("\x14")
    send("\r")
    drain(0.5)
    assert b"alpha-beta alpha-beta" in buf, f"copy-prev-shell-word failed: {buf[-700:]!r}"

    # vi replace mode (R) overwrites characters.
    run_line("bindkey -v")
    reset()
    send("echo hello")
    send("\x1b")
    send("0")
    send("w")
    send("R")
    send("Hi")
    send("\x1b")
    send("\r")
    drain(0.6)
    assert b"Hillo\r\n" in buf, f"vi replace mode failed: {buf[-900:]!r}"
    run_line("bindkey -e")

    # ZLE parameters are visible to custom widgets (NUMERIC).
    run_line('myw() { BUFFER="echo num=$NUMERIC"; CURSOR=$#BUFFER }')
    run_line("zle -N myw")
    run_line("bindkey '^T' myw")
    reset()
    send("\x1b3")
    send("\x14")
    send("\r")
    drain(0.5)
    assert b"num=3" in buf, f"ZLE NUMERIC failed: {buf[-800:]!r}"

    # vi % matches brackets.
    run_line("bindkey -v")
    reset()
    send('echo "(ab)"')
    send("\x1b")
    send("0")
    send("f(")
    send("%")
    send("i")
    send("X")
    send("\r")
    drain(0.6)
    assert b"(abX)\r\n" in buf, f"vi bracket match failed: {buf[-900:]!r}"
    run_line("bindkey -e")

    # accept-and-menu-complete keeps the current argument and inserts the
    # next match after it. Cycling then changes only the second argument.
    run_line("bindkey '^T' accept-and-menu-complete")
    run_line("bindkey '^G' menu-complete")
    reset()
    send("echo foo")
    send("\x07")
    send("\x14")
    send("\r")
    drain(0.6)
    assert b"\x1b[?2004lfoo1.txt foo2.txt\r\n" in buf, f"accept-and-menu-complete failed: {buf[-900:]!r}"
    reset()
    send("echo foo")
    send("\x07")
    send("\x14")
    send("\t")
    send("\r")
    drain(0.6)
    assert b"\x1b[?2004lfoo1.txt foo1.txt\r\n" in buf, f"menu cycling after accept failed: {buf[-900:]!r}"

    # describe-key-briefly reports the binding of the next key, using the
    # active keymap and including custom multi-key sequences.
    run_line("bindkey -e")
    run_line("bindkey -M emacs '^T' describe-key-briefly")
    run_line("bindkey -M emacs '^G' kill-whole-line")
    reset()
    send("\x14")
    send("\x07")
    drain(0.3)
    assert b'"^G" is kill-whole-line' in buf, f"describe-key custom failed: {buf[-700:]!r}"
    reset()
    send("\x14")
    send("\x1b[C")
    drain(0.3)
    assert b'"^[[C" is forward-char' in buf, f"describe-key notation failed: {buf[-700:]!r}"
    run_line("bindkey -M emacs 'ab' kill-whole-line")
    reset()
    send("\x14")
    send("ab")
    drain(0.4)
    assert b'"ab" is kill-whole-line' in buf, f"describe-key sequence failed: {buf[-700:]!r}"

    # String bindings are reported by describe-key-briefly and inserted as
    # if typed when the key is pressed.
    run_line("bindkey -s '^Y' 'echo string-bound'")
    reset()
    send("\x14")
    send("\x19")
    drain(0.3)
    assert b'"^Y" is "echo string-bound"' in buf, f"describe-key string failed: {buf[-700:]!r}"
    reset()
    send("\x19")
    send("\r")
    drain(0.5)
    assert b"string-bound\r\n" in buf, f"string binding failed: {buf[-700:]!r}"
    run_line("bindkey -r '^Y'")
    reset()
    run_line("bindkey -M emacs '^Y'")
    assert b'"^Y" undefined-key' in buf, f"bindkey -r failed: {buf[-700:]!r}"

    # The same widget respects vi command mode's keymap and its overrides.
    run_line("bindkey -M vicmd 'Z' describe-key-briefly")
    run_line("bindkey -M vicmd 'x' end-of-line")
    run_line("bindkey -v")
    reset()
    send("echo vi")
    send("\x1b")
    send("Z")
    send("x")
    drain(0.3)
    assert b'"x" is end-of-line' in buf, f"describe-key vicmd override failed: {buf[-700:]!r}"
    reset()
    send("Z")
    send("gg")
    drain(0.4)
    assert b'"gg" is beginning-of-buffer-or-history' in buf, f"describe-key vicmd sequence failed: {buf[-700:]!r}"
    send("dd")
    send("i")
    run_line("bindkey -e")

    # Local keymaps: viopp and visual bindings run in their modes, and
    # isearch/command bindings run while those modes read input.
    run_line("bindkey -v")
    run_line("lm() { BUFFER='echo local-map-ran'; CURSOR=$#BUFFER }")
    run_line("zle -N lm")
    run_line("bindkey -M viopp 'Q' lm")
    reset()
    send("echo abc")
    send("\x1b")
    send("dQ")
    send("\r")
    drain(0.5)
    assert b"local-map-ran" in buf, f"viopp keymap failed: {buf[-800:]!r}"
    run_line("bindkey -M visual 'W' lm")
    reset()
    send("echo abc")
    send("\x1b")
    send("vW")
    send("\r")
    drain(0.5)
    assert b"local-map-ran" in buf, f"visual keymap failed: {buf[-800:]!r}"
    run_line("bindkey -e")
    run_line("im() { ISEARCH_HIT=yes; }")
    run_line("zle -N im")
    run_line("bindkey -M isearch 'E' im")
    send("\x12")
    send("E")
    send("\x07")
    drain(0.3)
    reset()
    run_line('print -- "isearch=${ISEARCH_HIT:-no}"')
    assert b"isearch=yes" in buf, f"isearch keymap failed: {buf[-800:]!r}"
    run_line("cm() { COMMAND_HIT=yes; }")
    run_line("zle -N cm")
    run_line("bindkey -M command 'Q' cm")
    send("\x1bx")
    send("Q")
    send("\x07")
    drain(0.3)
    reset()
    run_line('print -- "command=${COMMAND_HIT:-no}"')
    assert b"command=yes" in buf, f"command keymap failed: {buf[-800:]!r}"

    # bindkey -L prints the full default table (with -R ranges), merged with
    # user overrides in place.
    run_line("bindkey -e")
    run_line("bindkey '^T' accept-line")
    reset()
    run_line("bindkey -M emacs -L | grep -F '\"^T\"'")
    assert b'bindkey -M emacs "^T" accept-line' in buf, f"bindkey -L merge failed: {buf[-800:]!r}"
    reset()
    run_line("bindkey -M .safe -L | head -1")
    assert b'bindkey -R -M .safe "^@"-"^I" .self-insert' in buf, f"bindkey -L range failed: {buf[-800:]!r}"
    run_line("bindkey -M viins '^B' accept-line")
    reset()
    run_line("bindkey -M viins -L | grep -A1 -F '\"^B\"'")
    assert b'bindkey -M viins "^B" accept-line' in buf and b'bindkey -M viins "^C" self-insert' in buf, f"bindkey -L split failed: {buf[-800:]!r}"

    # vi text objects in operator-pending mode (diw, daw, ciw, diW, daW).
    run_line("bindkey -v")
    run_line("to='one.two three'")
    send("vared to\r")
    drain(0.4)
    send("\x1b0f.diw")
    send("\r")
    drain(0.4)
    reset()
    run_line('print -r -- "[$to]"')
    assert b"[onetwo three]" in buf, f"vi iw failed: {buf[-700:]!r}"
    run_line("tw='one.two three'")
    send("vared tw\r")
    drain(0.4)
    send("\x1b0f.diW")
    send("\r")
    drain(0.4)
    reset()
    run_line('print -r -- "[$tw]"')
    assert b"[ three]" in buf, f"vi iW failed: {buf[-700:]!r}"
    run_line("tc='echo abc'")
    send("vared tc\r")
    drain(0.4)
    send("\x1b0fbciwX")
    send("\r")
    drain(0.4)
    reset()
    run_line('print -r -- "[$tc]"')
    assert b"[echo X]" in buf, f"vi ciw failed: {buf[-700:]!r}"
    run_line("ta='one  two'")
    send("vared ta\r")
    drain(0.4)
    send("\x1b0wdaw")
    send("\r")
    drain(0.4)
    reset()
    run_line('print -r -- "[$ta]"')
    assert b"[one]" in buf, f"vi aw failed: {buf[-700:]!r}"
    # shell-word objects: ia keeps outer quotes, aa removes the argument.
    run_line("ti='echo \"a b\" x'")
    send("vared ti\r")
    drain(0.4)
    send("\x1b0fbdia")
    send("\r")
    drain(0.4)
    reset()
    run_line('print -r -- "[$ti]"')
    assert b'[echo "" x]' in buf, f"vi ia failed: {buf[-700:]!r}"
    run_line("tj='echo \"a b\" x'")
    send("vared tj\r")
    drain(0.4)
    send("\x1b0fbdaa")
    send("\r")
    drain(0.4)
    reset()
    run_line('print -r -- "[$tj]"')
    assert b"[echo x]" in buf, f"vi aa failed: {buf[-700:]!r}"
    run_line("bindkey -e")

    # Custom keymaps created with bindkey -N are read by the editor, and
    # zle -K switches to them (following fallback links).
    run_line("bindkey -e")
    run_line("bindkey -N mymap")
    run_line("bindkey -N childmap mymap")
    run_line("km() { BUFFER='echo custom-map-ran'; CURSOR=$#BUFFER }")
    run_line("zle -N km")
    run_line("bindkey -M mymap 'Q' km")
    run_line("switchmap() { zle -K mymap; }")
    run_line("switchchild() { zle -K childmap; }")
    run_line("switchemacs() { zle -K emacs; }")
    run_line("zle -N switchmap")
    run_line("zle -N switchchild")
    run_line("zle -N switchemacs")
    run_line("bindkey '^T' switchmap")
    run_line("bindkey -M mymap 'W' swithemacs")
    reset()
    send("\x14")
    send("Q")
    send("\r")
    drain(0.5)
    assert b"custom-map-ran" in buf, f"custom keymap failed: {buf[-800:]!r}"
    run_line("bindkey '^T' switchchild")
    reset()
    send("\x14")
    send("Q")
    send("\r")
    drain(0.5)
    assert b"custom-map-ran" in buf, f"keymap fallback failed: {buf[-800:]!r}"
    run_line("bindkey '^T' switchmap")
    reset()
    send("\x14")
    send("W")
    send("\x14")
    send("Q")
    send("\r")
    drain(0.6)
    assert b"custom-map-ran" in buf, f"zle -K round trip failed: {buf[-800:]!r}"

    send("exit\n")
    try:
        os.close(fd)
    except OSError:
        pass
    os.waitpid(pid, 0)
    print("editor OK")


if __name__ == "__main__":
    main()
