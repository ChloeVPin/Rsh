#!/usr/bin/env python3
"""Interactive-mode fatal error semantics (roadmap P1.17), driven through a pty.

Ground truth is /bin/zsh 5.9: in interactive mode a fatal-class error (glob
nomatch, failed ID/readonly assignment, math-expansion error, for-arith
header error) aborts the rest of the current LINE, but the REPL continues,
the EXIT trap still runs at session end, and the exit status is not
overridden (explicit `exit N` wins; natural EOF exits with the last status).
Subshell/cmdsub children are unaffected by the parent's prior fatal state.

Every case is run against BOTH shells through a real pty (`shell -f`; with a
tty stdin/stdout both shells come up interactive -- asserted by case m0).
Output is normalized (ANSI/prompt/echo noise stripped, error messages
canonicalized), the zsh side is asserted against the spec, and the rsh side
is compared against zsh.

Cases rsh is known to get wrong (mid-flight P1.13/P1.16/P1.17 work, the
while-condition quirk) live in the KNOWN section: while SKIP_RSH_KNOWN is
True they get zsh-only spec assertions and the rsh comparison result is
reported as informational KNOWN-DIFF. Flip SKIP_RSH_KNOWN to False once the
fixes land for a strict zsh-vs-rsh comparison of every case.

Run: python3 tests/pty_fatal.py [path-to-rsh] [path-to-zsh]
"""
import atexit
import os
import pty
import re
import select
import signal
import sys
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
    Case("k1-sameline-glob", KNOWN, "P1.17",
         ["print *.zzzNo; print AF"],
         ["no matches found"], ["AF"], 1),
    Case("k2-sameline-math", KNOWN, "P1.17",
         ["print $((1+)); print AF"],
         ["bad math expression"], ["AF"], 1),
    Case("k3-sameline-readonly", KNOWN, "P1.17",
         ["readonly zz; zz=1; print AF"],
         ["read-only variable"], ["AF"], 1),
    Case("k4-sameline-uid-typeset", KNOWN, "P1.13",
         ["typeset UID=7; print AF"],
         ["failed to change user ID"], ["AF"], 1),
    # export UID=7 goes through the plain-assignment path (side effect +
    # error already fire in rsh); only the fatal line-abort is missing.
    Case("k5-sameline-uid-export", KNOWN, "P1.17",
         ["export UID=7; print AF"],
         ["failed to change user ID"], ["AF"], 1),
    Case("k6-eof-after-uid", KNOWN, "P1.13",
         ["typeset UID=7"],
         ["failed to change user ID"], [], 1),
    Case("k7-uid-then-exit5", KNOWN, "P1.13",         # ID failure must not
         ["typeset UID=7", "exit 5"],                 # override exit 5
         ["failed to change user ID"], [], 5),
    Case("k8-uid-status", KNOWN, "P1.13",
         ["typeset UID=7", "print ST-$?"],
         ["ST-1", "failed to change user ID"], [], 0),
    Case("k9-local-uid-in-fn", KNOWN, "P1.13",
         # zsh quirk: the fatal aborts the function AND the caller's list,
         # but the function's exit status is 0 (unlike top-level typeset).
         ["f() { local UID=7; print IN; }", "f; print AF-$?"],
         ["failed to change user ID"], ["IN", "AF-"], 0),
    Case("k10-fn-propagation", KNOWN, "P1.17",
         # Exit propagates through the function to the caller's list.
         ["f() { print *.zzzNo; print IN; }", "f; print AF-$?"],
         ["no matches found"], ["IN", "AF-"], 1),
    Case("k11-subshell-containment", KNOWN, "P1.17",
         ["(print *.zzzNo; print UN); print AF-$?"],
         ["AF-1"], ["UN"], 0),
    Case("k12-while-quirk", KNOWN, "while-quirk",
         # zsh: W and AF skipped, but the line's status is 0 (not 1).
         ["while print *.zzzNo; do print W; break; done; print AF-$?"],
         ["no matches found"], ["W", "AF-"], 0),
    Case("k13-forarith", KNOWN, "P1.16",
         ["for ((i=0;i<1+;i++)); do :; done; print FORDONE-$?",
          "print ALIVE"],
         ["bad math expression", "ALIVE"], ["FORDONE-"], 0),
    Case("k14-arithcmd-nonfatal", KNOWN, "P1.16",
         # ((1+)) is an arithmetic COMMAND: status 2, line continues.
         ["((1+)); print ARITH-$?"],
         ["ARITH-2", "bad math expression"], [], 0),
]


# ------------------------------------------------------------ pty harness ---
def clean(data):
    """Strip ANSI escapes and carriage returns."""
    s = re.sub(r"\x1b\[[0-9;?]*[a-zA-Z]", "", data.decode(errors="replace"))
    s = re.sub(r"\x1b\][^\x07]*\x07", "", s)
    return s.replace("\r", "")


def meaningful(text, sent):
    """Drop prompt/echo noise: prompt lines contain '%', echoed input lines
    match a sent command verbatim."""
    res = []
    for line in text.splitlines():
        line = line.strip()
        if not line or "%" in line or line in sent:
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
