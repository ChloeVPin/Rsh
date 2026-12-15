#!/usr/bin/env python3
"""Interactive-mode fatal error semantics (roadmap P1.17), driven through a pty.

Ground truth is /bin/zsh 5.9: in interactive mode a fatal-class error (glob
nomatch, failed ID/readonly assignment, math-expansion error, for-arith
header error) aborts the rest of the current LINE, but the REPL continues,
the EXIT trap still runs at session end, and the exit status is not
overridden (explicit `exit N` wins; natural EOF exits with the last status).
Subshell/cmdsub children are unaffected by the parent's prior fatal state.

Beyond the core line-abort model the suite covers (probed against zsh 5.9):
  (a) multi-line constructs with PS2 continuation -- a fatal aborts the whole
      construct, not just the physical line (zsh keeps prompting with
      context PS2s: "if> ", "then> ", "while> ", "for> ", "quote> ",
      "cursh> " for { } groups);
  (b) fatals inside EXIT traps and inside functions invoked from traps
      (they abort the trap; they never change the exit status);
  (c) nested subshells -- containment and status propagation per layer;
  (d) return/source semantics -- `return 9` after a fatal is unreachable,
      naked `return` propagates the last status (in functions and sourced
      files), a fatal in a sourced file exits 126, `exit N` in a sourced
      file exits the session;
  (e) while/until cells -- until with a fatal condition leaves status 1
      (the status-0 quirk is while-specific), fatal in the body aborts the
      loop with status 1, nested loops abort the outer body too, and
      `while ((1+))` is non-fatal (status 2 condition, normal loop exit 0);
  (f) job control -- a fatal after a backgrounded job leaves the REPL and
      `wait` statuses intact.

Every case is run against BOTH shells through a real pty (`shell -f`; with a
tty stdin/stdout both shells come up interactive -- asserted by case m0).
Output is normalized (ANSI/prompt/echo/job-notification noise stripped,
error messages canonicalized), the zsh side is asserted against the spec,
and the rsh side is compared against zsh.

Cases rsh is known to get wrong live in the KNOWN section with a fix tag
(roadmap item or a descriptive gap name): while SKIP_RSH_KNOWN is True they
get zsh-only spec assertions and the rsh comparison result is reported as
informational KNOWN-DIFF. Flip SKIP_RSH_KNOWN to False once the fixes land
for a strict zsh-vs-rsh comparison of every case.

Run: python3 tests/pty_fatal.py [path-to-rsh] [path-to-zsh]
"""
import atexit
import os
import pty
import re
import select
import shutil
import signal
import sys
import tempfile
import time

RSH = os.path.abspath(sys.argv[1] if len(sys.argv) > 1
                      else "/home/chloe-vm/Rsh/target/release/rsh")
ZSH = "/bin/zsh"

# Module-level gate: True  -> KNOWN-section cases are zsh-only assertions,
#                               rsh diffs are reported but do not fail.
#               False -> every case is strictly compared zsh vs rsh.
SKIP_RSH_KNOWN = True

# ---------------------------------------------------------------- timing ---
INIT_DRAIN = 0.6      # let the shell start and print its first prompt
PER_LINE = 0.5        # settle time after each input line
TAIL_DRAIN = 0.6      # drain after sending EOF
EXIT_GRACE = 2.0      # bounded wait for the shell to exit after EOF

# Source-file fixtures for the return/source cases (d).
_tmpd = tempfile.mkdtemp(prefix="rsh-ptyfatal-")
atexit.register(shutil.rmtree, _tmpd, ignore_errors=True)


def _wfile(name, content):
    path = os.path.join(_tmpd, name)
    with open(path, "w") as f:
        f.write(content)
    return path


SRC_FATAL = _wfile("fatal_zz.sh", "print *.zzzNo\nprint SOURCED\n")
SRC_RETURN = _wfile("return_zz.sh", "false\nreturn\n")
SRC_EXIT = _wfile("exit_zz.sh", "print BEFOREX\nexit 3\nprint NEVERX\n")
SRC_MISSING = "/nonexistent_zz_file_ptyfatal"


# ----------------------------------------------------------------- cases ---
class Case(tuple):
    """(name, section, fix, lines, must, mustnt, rc) with named access."""
    _fields = ("name", "section", "fix", "lines", "must", "mustnt", "rc")

    def __new__(cls, name, section, fix, lines, must, mustnt, rc):
        return super().__new__(cls, (name, section, fix, lines, must,
                                     mustnt, rc))

    def __getattr__(self, item):
        try:
            return self[self._fields.index(item)]
        except ValueError:
            raise AttributeError(item)


MAIN = "main"
KNOWN = "known"

CASES = [
    # -- interactivity precondition (task: verify `zsh -f` on a tty is
    #    interactive; do NOT pass -i) ------------------------------------
    Case("m0-interactive", MAIN, "-",
         ["print INTERACTIVE=$options[interactive]"],
         ["INTERACTIVE=on"], [], 0),

    # -- main: behaviors rsh is expected to already match -----------------
    Case("m1-nomatch-eof-status", MAIN, "-",          # EOF exits w/ last status
         ["print *.zzzNo"],
         ["no matches found"], [], 1),
    Case("m2-repl-continues", MAIN, "-",              # REPL survives a fatal
         ["print *.zzzNo", "print ALIVE-$?", "exit 3"],
         ["ALIVE-1"], [], 3),
    Case("m3-exit5-wins", MAIN, "-",                  # explicit exit N wins
         ["print *.zzzNo", "exit 5"],
         ["no matches found"], [], 5),
    Case("m4-exit0-wins", MAIN, "-",
         ["print *.zzzNo", "exit 0"],
         ["no matches found"], [], 0),
    Case("m5-exit-trap-runs", MAIN, "-",              # EXIT trap at session end
         ["trap 'print T' EXIT", "print *.zzzNo"],
         ["T"], [], 1),
    Case("m6-subshell-trap-runs", MAIN, "-",          # child's own trap runs
         ["print *.zzzNo", "(trap 'print S' EXIT; true)"],
         ["S"], [], 0),
    Case("m7-cmdsub-trap-runs", MAIN, "-",
         ["x=$(trap 'print CS' EXIT; true); print \"x=[$x]\""],
         ["x=[CS]"], [], 0),
    Case("m8-cmdsub-contained", MAIN, "-",            # cmdsub: status visible
         ["x=$(print *.zzzNo); print \"st=$? x=[$x]\""],
         ["st=1 x=[]"], [], 0),
    Case("m9-pipe-last-status", MAIN, "-",            # pipe status = last seg
         ["print *.zzzNo | cat; print AF-$?"],
         ["AF-0"], [], 0),
    Case("m10-unknown-nonfatal", MAIN, "-",           # non-fatal contrasts
         ["nosuchcmd_zz; print UNC-$?"],
         ["UNC-127", "command not found"], [], 0),
    Case("m11-false-nonfatal", MAIN, "-",
         ["false; print FS-$?"],
         ["FS-1"], [], 0),

    # -- known: same-line abort (zsh skips the rest of the line) -----------
    Case("k1-sameline-glob", MAIN, "-",
         ["print *.zzzNo; print AF"],
         ["no matches found"], ["AF"], 1),
    Case("k2-sameline-math", MAIN, "-",
         ["print $((1+)); print AF"],
         ["bad math expression"], ["AF"], 1),
    Case("k3-sameline-readonly", MAIN, "-",
         ["readonly zz; zz=1; print AF"],
         ["read-only variable"], ["AF"], 1),
    Case("k4-sameline-uid-typeset", MAIN, "-",
         ["typeset UID=7; print AF"],
         ["failed to change user ID"], ["AF"], 1),
    # export UID=7 goes through the plain-assignment path; the fatal
    # line-abort lands with the P1.13 gating (this commit).
    Case("k5-sameline-uid-export", MAIN, "-",
         ["export UID=7; print AF"],
         ["failed to change user ID"], ["AF"], 1),
    Case("k6-eof-after-uid", MAIN, "-",
         ["typeset UID=7"],
         ["failed to change user ID"], [], 1),
    Case("k7-uid-then-exit5", MAIN, "-",         # ID failure must not
         ["typeset UID=7", "exit 5"],                 # override exit 5
         ["failed to change user ID"], [], 5),
    Case("k8-uid-status", MAIN, "-",
         ["typeset UID=7", "print ST-$?"],
         ["ST-1", "failed to change user ID"], [], 0),
    Case("k9-local-uid-in-fn", MAIN, "-",
         # zsh quirk: the fatal aborts the function AND the caller's list,
         # but the function's exit status is 0 (unlike top-level typeset).
         ["f() { local UID=7; print IN; }", "f; print AF-$?"],
         ["failed to change user ID"], ["IN", "AF-"], 0),
    Case("k10-fn-propagation", MAIN, "-",
         # Exit propagates through the function to the caller's list.
         ["f() { print *.zzzNo; print IN; }", "f; print AF-$?"],
         ["no matches found"], ["IN", "AF-"], 1),
    Case("k11-subshell-containment", MAIN, "-",
         ["(print *.zzzNo; print UN); print AF-$?"],
         ["AF-1"], ["UN"], 0),
    Case("k12-while-quirk", KNOWN, "while-quirk",
         # zsh: W and AF skipped, but the line's status is 0 (not 1).
         ["while print *.zzzNo; do print W; break; done; print AF-$?"],
         ["no matches found"], ["W", "AF-"], 0),
    Case("k13-forarith", MAIN, "-",
         ["for ((i=0;i<1+;i++)); do :; done; print FORDONE-$?",
          "print ALIVE"],
         ["bad math expression", "ALIVE"], ["FORDONE-"], 0),
    Case("k14-arithcmd-nonfatal", MAIN, "-",
         # ((1+)) is an arithmetic COMMAND: status 2, line continues.
         ["((1+)); print ARITH-$?"],
         ["ARITH-2", "bad math expression"], [], 0),

    # -- errexit / failed-exec session ending --------------------------------
    # The P1.17 REPL gate returns on Flow::Exit only when Shell::exiting is
    # set; the errexit abort (exec.rs run_list) and the failed-`exec` path
    # (builtins.rs builtin_exec) must set it, or the session silently
    # continues (regression fixed 2026-12-15, uncommitted at time of writing).
    # zsh side = spec, all verified interactively against /bin/zsh 5.9.
    Case("e1-errexit-ends-session", MAIN, "-",
         # Regression case: an errexit abort ends the interactive session
         # with the failing status; the rest of the line never runs.
         ["setopt errexit", "false", "print AF"],
         [], ["AF"], 1),
    Case("e2-errexit-or-list", MAIN, "-",
         # `||` suppresses errexit for the failing side: the OR branch
         # runs and the session continues.
         ["setopt errexit", "false || print OR", "print AF"],
         ["OR", "AF"], [], 0),
    Case("e3-exec-notfound", MAIN, "-",
         # A failed `exec` is a special-builtin failure: the session ends
         # even interactively (rc 127), the rest of the line is dropped.
         ["exec nosuchcmd_zz123", "print AF"],
         ["command not found"], ["AF"], 127),
    Case("e4-errexit-fn-scope", MAIN, "-",
         # `setopt` inside a function is NOT function-scoped: errexit stays
         # on after the function returns, so the top-level `false` aborts
         # the session (verified: $options[errexit] is `on` after `f`).
         ["f() { setopt errexit; }", "f", "print O=$options[errexit]",
          "false", "print AF-$?"],
         ["O=on"], ["AF-"], 1),
    Case("e5-errexit-exit-trap", MAIN, "-",
         # errexit abort: the EXIT trap runs with the failing status, and
         # the status is kept through the trap (rc 1, not the trap's 0).
         ["trap 'print T-$?' EXIT", "setopt errexit", "false"],
         ["T-1"], [], 1),

    # -- (a) multi-line constructs with PS2 continuation -------------------
    # A fatal aborts the WHOLE construct (verified: the rest of the then-
    # body, the loop body, and the group body are all skipped), and zsh
    # keeps prompting with context PS2s ("if> ", "then> ", "while> ",
    # "for> ", "quote> ", "cursh> " for { } groups) until it completes.
    Case("a1-brace-group-fatal", MAIN, "-",
         ["{ print *.zzzNo", "print IN", "}", "print AF-$?"],
         ["no matches found", "AF-1"], ["IN"], 0),
    Case("a2-quote-continuation", MAIN, "-",
         ["print 'unclosed", "continued'", "print AF-$?"],
         ["unclosed", "continued", "AF-0"], [], 0),
    Case("a3-if-sameline-fatal", MAIN, "-",
         # single-line if: the condition fatal aborts the whole line,
         # including the commands after `fi`; status 1 (not the while 0).
         ["if print *.zzzNo; then print T; fi; print AF-$?"],
         ["no matches found"], ["T", "AF-"], 1),
    Case("a4-if-cond-multiline", KNOWN, "PS2-continuation",
         # rsh has no keyword continuation: it parse-errors on the open
         # `if` and runs the continuation lines as standalone commands.
         ["if print *.zzzNo", "then print T; fi", "print AF-$?"],
         ["no matches found", "AF-1"], ["T"], 0),
    Case("a5-if-body-multiline", KNOWN, "PS2-continuation",
         ["if true", "then print *.zzzNo", "print BODYIN", "fi",
          "print AF-$?"],
         ["no matches found", "AF-1"], ["BODYIN"], 0),
    Case("a6-while-multiline", KNOWN, "PS2-continuation",
         ["while print *.zzzNo", "do print W", "break", "done",
          "print AF-$?"],
         ["no matches found", "AF-0"], ["W"], 0),
    Case("a7-for-multiline", KNOWN, "PS2-continuation",
         ["for ((i=0;i<1+;i++))", "do print LOOP", "done",
          "print AF-$?"],
         ["bad math expression", "AF-1"], ["LOOP"], 0),

    # -- (b) EXIT-trap interactions -----------------------------------------
    # A fatal inside a trap (or inside a function the trap invokes) aborts
    # the rest of the trap but never changes the exit status.
    Case("b1-trap-fn-fatal", MAIN, "-",
         ["f() { print *.zzzNo; print IN; }", "trap 'f' EXIT", "true"],
         ["no matches found"], ["IN"], 0),
    Case("b2-trap-body-fatal", MAIN, "-",
         ["trap 'print *.zzzNo; print TT' EXIT", "true"],
         ["no matches found"], ["TT"], 0),
    Case("b3-trap-false", MAIN, "-",
         # A failing (non-fatal) trap also leaves the status alone.
         ["trap 'false' EXIT", "true"],
         [], [], 0),

    # -- (c) nested subshells ------------------------------------------------
    # Containment and status propagate layer by layer.
    Case("c1-nested-containment", MAIN, "-",
         ["( (print *.zzzNo) ; print AFTER )", "print OUT-$?"],
         ["AFTER", "OUT-0"], [], 0),
    Case("c2-nested-deep", MAIN, "-",
         ["( (print *.zzzNo; print INNER); print MID )", "print OUT-$?"],
         ["MID", "OUT-0"], ["INNER"], 0),
    Case("c3-nested-status", MAIN, "-",
         ["( (print *.zzzNo) )", "print OUT-$?"],
         ["OUT-1"], [], 0),

    # -- (d) return / source semantics --------------------------------------
    Case("d1-fn-fatal-before-return", MAIN, "-",
         # `return 9` is never reached; the fatal's status 1 wins.
         ["f() { print *.zzzNo; return 9; print NO; }", "f; print AF-$?"],
         ["no matches found"], ["AF-", "NO"], 1),
    Case("d2-naked-return-after-false", MAIN, "-",
         # Naked `return` propagates the last command's status.
         ["f() { false; return; }", "f; print ST-$?"],
         ["ST-1"], [], 0),
    Case("d4-source-naked-return", MAIN, "-",
         # ... and so does naked `return` inside a sourced file.
         [f"source {SRC_RETURN}", "print AF-$?"],
         ["AF-1"], [], 0),
    Case("d5-source-exit", MAIN, "-",
         # `exit N` in a sourced file exits the session with N (the rest
         # of the file and the session are skipped).
         [f"source {SRC_EXIT}", "print AF-$?"],
         ["BEFOREX"], ["NEVERX", "AF-"], 3),
    Case("d3-source-fatal-126", KNOWN, "P1.18",
         # zsh: a fatal in a sourced file skips the rest of the file and
         # leaves status 126 (rsh: status 1). The zsh error carries a
         # "file:line:" prefix (canonicalized away).
         [f"source {SRC_FATAL}", "print AF-$?"],
         ["no matches found", "AF-126"], ["SOURCED"], 0),
    Case("d6-source-missing", KNOWN, "source-status",
         # zsh: missing source file -> status 127 (rsh: 1).
         [f"source {SRC_MISSING}", "print AF-$?"],
         ["no such file or directory", "AF-127"], [], 0),

    # -- (w) while/until cells beyond the k12 quirk --------------------------
    Case("w1-until-fatal-cond", MAIN, "-",
         # until with a fatal condition: status 1 -- the status-0 quirk
         # of k12 is while-specific.
         ["until print *.zzzNo; do print W; break; done",
          "print AF-$?"],
         ["no matches found", "AF-1"], ["W"], 0),
    Case("w2-while-body-fatal", MAIN, "-",
         # Fatal in the loop BODY: body aborted, loop aborted, status 1
         # (the next REPL line still runs).
         ["while true; do print *.zzzNo; print BODY; break; done",
          "print AF-$?"],
         ["no matches found", "AF-1"], ["BODY"], 0),
    Case("w3-while-nested-fatal", MAIN, "-",
         # A fatal in the inner while aborts the OUTER body too.
         ["while true; do while print *.zzzNo; do print IW; break; done; "
          "print OUTER; break; done", "print AF-$?"],
         ["no matches found", "AF-1"], ["IW", "OUTER"], 0),
    Case("w4-while-arithcmd-cond", MAIN, "-",
         # ((1+)) condition: non-fatal (status 2 = false), the loop ends
         # normally and a while that never iterates exits 0 (P1.16).
         ["while ((1+)); do print W; break; done", "print AF-$?"],
         ["bad math expression", "AF-0"], ["W"], 0),

    # -- (f) job control x fatal ---------------------------------------------
    Case("f1-bg-then-fatal", MAIN, "-",
         # A fatal after a backgrounded job leaves the REPL and the `wait`
         # status (the job's own exit status) intact.
         ["sleep 0.2 &", "print *.zzzNo", "print BG-ALIVE-$?", "wait",
          "print W-$?"],
         ["BG-ALIVE-1", "W-0"], [], 0),
]


# ------------------------------------------------------------ pty harness ---
def clean(data):
    """Strip ANSI escapes and carriage returns."""
    s = re.sub(r"\x1b\[[0-9;?]*[a-zA-Z]", "", data.decode(errors="replace"))
    s = re.sub(r"\x1b\][^\x07]*\x07", "", s)
    return s.replace("\r", "")


def meaningful(text, sent):
    """Drop prompt/echo noise: prompt lines contain '%', echoed input lines
    match a sent command verbatim, job-control notifications start with
    "[<num>]", and ZLE continuation-prompt fragments start with a context
    PS2 ("if> ", "quote> ", "cursh> ", rsh's bare "> ")."""
    res = []
    for line in text.splitlines():
        line = line.strip()
        if not line or "%" in line or line in sent:
            continue
        if re.match(r"^\[\d+\]", line):
            continue
        if re.match(r"^[A-Za-z_>\-. ]{0,24}>($| )", line):
            continue
        res.append(line)
    return res


def canon(line):
    """Canonicalize error lines so zsh/rsh wording differences (message
    order, trailing detail, prefix) do not mask behavioral identity."""
    if "no matches found" in line:
        return "ERR:nomatch"
    if "read-only variable" in line:
        return "ERR:readonly"
    if "failed to change user ID" in line:
        return "ERR:uid"
    if "bad math expression" in line:
        return "ERR:math"
    if "command not found" in line:
        return "ERR:notfound"
    if "parse error" in line:
        return "ERR:parse"
    if "no such file or directory" in line.lower():
        return "ERR:noent"
    return line


_alive = {}


def _cleanup_strays():
    for pid in list(_alive):
        try:
            os.killpg(pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError, OSError):
            pass
        try:
            os.waitpid(pid, 0)
        except ChildProcessError:
            pass
    _alive.clear()


atexit.register(_cleanup_strays)


def run_session(lines_, shell):
    """Drive one interactive shell session over a pty. Returns
    (meaningful_output_lines, exit_code_or_'KILLED')."""
    pid, fd = pty.fork()
    if pid == 0:
        os.execv(shell[0], shell)   # no -i: a tty stdin/stdout is interactive
        os._exit(127)
    _alive[pid] = True
    buf = b""

    def drain(seconds):
        nonlocal buf
        end = time.time() + seconds
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.05)
            if not r:
                continue
            try:
                data = os.read(fd, 65536)
            except OSError:
                return
            if not data:
                return
            buf += data

    drain(INIT_DRAIN)
    for line in lines_:
        os.write(fd, line.encode() + b"\n")
        drain(PER_LINE)
    os.write(fd, b"\x04")           # Ctrl-D / EOF
    drain(TAIL_DRAIN)
    w, status = os.waitpid(pid, os.WNOHANG)
    if w == 0:
        # Bounded grace, then kill the shell and its job-control group.
        deadline = time.time() + EXIT_GRACE
        while time.time() < deadline:
            drain(0.1)
            w, status = os.waitpid(pid, os.WNOHANG)
            if w != 0:
                break
    if w == 0:
        try:
            os.killpg(pid, signal.SIGKILL)
        except OSError:
            os.kill(pid, signal.SIGKILL)
        _, status = os.waitpid(pid, 0)
        rc = "KILLED"
    else:
        rc = os.waitstatus_to_exitcode(status)
    _alive.pop(pid, None)
    try:
        os.close(fd)
    except OSError:
        pass
    return meaningful(clean(buf), set(lines_)), rc


# ---------------------------------------------------------------- runner ----
def check_case(case):
    """Run one case against both shells. Returns (status, detail) where
    status is 'pass' | 'fail' | 'known-diff'."""
    z_out, z_rc = run_session(case.lines, [ZSH, "-f"])
    r_out, r_rc = run_session(case.lines, [RSH, "-f"])

    problems = []
    joined = "\n".join(z_out)
    for m in case.must:
        if m not in joined:
            problems.append(f"zsh missing {m!r}")
    for m in case.mustnt:
        for line in z_out:
            if m in line:
                problems.append(f"zsh unexpected {m!r} in {line!r}")
                break
    if z_rc != case.rc:
        problems.append(f"zsh rc {z_rc!r} != expected {case.rc!r}")
    if problems:
        return "fail", "; ".join(problems), z_out, z_rc, r_out, r_rc

    z_canon = [canon(l) for l in z_out]
    r_canon = [canon(l) for l in r_out]
    if z_canon == r_canon and r_rc == z_rc:
        return "pass", "", z_out, z_rc, r_out, r_rc

    diff = []
    if r_rc != z_rc:
        diff.append(f"rc: zsh={z_rc!r} rsh={r_rc!r}")
    if z_canon != r_canon:
        diff.append(f"output: zsh={z_canon} rsh={r_canon}")
    status = "known-diff" if (case.section == KNOWN and SKIP_RSH_KNOWN) \
        else "fail"
    return status, "; ".join(diff), z_out, z_rc, r_out, r_rc


def main():
    if not os.path.exists(RSH):
        print(f"rsh binary not found: {RSH}", file=sys.stderr)
        return 2
    print(f"rsh:    {RSH}")
    print(f"zsh:    {ZSH}")
    print(f"gate:   SKIP_RSH_KNOWN={SKIP_RSH_KNOWN}")
    print()

    passed = failed = known_diff = 0
    zsh_failed = 0
    failures = []
    knowns = []

    for case in CASES:
        status, detail, z_out, z_rc, r_out, r_rc = check_case(case)
        tag = {"pass": "PASS", "fail": "FAIL", "known-diff": "KNOWN"}[status]
        print(f"[{tag:5s}] {case.name}"
              + (f"  (fix: {case.fix})" if status == "known-diff" else ""))
        if status == "pass":
            passed += 1
        elif status == "known-diff":
            known_diff += 1
            knowns.append((case, detail, z_out, z_rc, r_out, r_rc))
        else:
            failed += 1
            if detail.startswith("zsh"):
                zsh_failed += 1
            failures.append((case, detail, z_out, z_rc, r_out, r_rc))

    _cleanup_strays()

    print()
    print("=" * 60)
    print(f"summary: {passed} passed, {failed} failed, "
          f"{known_diff} known-diff (rsh, gated by SKIP_RSH_KNOWN)")
    if zsh_failed:
        print(f"NOTE: {zsh_failed} failure(s) are zsh-side spec violations "
              "(must be zero)")

    if failures:
        print("\nFAILURES:")
        for case, detail, z_out, z_rc, r_out, r_rc in failures:
            print(f"  {case.name}: {detail}")
            print(f"    expected(rc={case.rc}): must={case.must} "
                  f"mustnt={case.mustnt}")
            print(f"    zsh  (rc={z_rc}): {z_out}")
            print(f"    rsh  (rc={r_rc}): {r_out}")

    if knowns:
        print("\nKNOWN DIFFS (rsh stale; zsh side asserts the spec):")
        for case, detail, z_out, z_rc, r_out, r_rc in knowns:
            print(f"  {case.name} [fix: {case.fix}]: {detail}")
            print(f"    zsh  (rc={z_rc}): {z_out}")
            print(f"    rsh  (rc={r_rc}): {r_out}")

    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
