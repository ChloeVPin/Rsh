#!/usr/bin/env python3
"""for-arith deferred-parsing deferral matrix (P1.16), ported verbatim from the ephemeral
/tmp/opencode/wt_forarith/compare.sh (25 cases; 'c' = -c string, 'file' =
script file).

The original compared stdout+status only; this port also compares normalized
stderr (the known math-wording deltas normalize away).
"""
import os
import re
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
ZSH = os.environ.get("ZSH_BIN", "/bin/zsh")
RSH = os.path.abspath(sys.argv[1] if len(sys.argv) > 1
                      else os.environ.get("RSH_BIN",
                                          os.path.join(REPO, "target", "release", "rsh")))
TIMEOUT = 20

# --------------------------------------------------------------------------
# Message-format normalization — message-FORMAT-only diffs are tolerated
# (ROADMAP P5.1 pending).  Applied identically to both shells' streams:
#   * error-attribution prefixes (script path, zsh:N:, func:N:, builtin:),
#   * read-only word order (rsh "NAME: read-only variable" vs zsh
#     "read-only variable: NAME"),
#   * math-error wording (rsh "unexpected `X'" / "operand expected at `'`"
#     vs zsh "operator expected at `X'" / "operand expected at end of
#     string").
# Content differences are never normalized away.
# --------------------------------------------------------------------------
WORDING_RULES = [
    # Read-only word order; tolerate any (stacked) attribution prefixes.
    (re.compile(
        r"^(?P<pre>(?:(?:[\w.-]+: )|(?:\S*\.zsh:(?:[\w.-]+:)?\d+: )|"
        r"(?:zsh:(?:[\w.-]+:)?\d+: )|(?:rsh: )|(?:(?:[\w.-]+:)\d+: ))*)"
        r"(?P<name>[\w.-]+): read-only variable$"),
     r"\g<pre>read-only variable: \g<name>"),
    # Math wording (substring rules; rsh side mapped onto zsh side).
    (re.compile(r"bad math expression: unexpected `"),
     "bad math expression: operator expected at `"),
    (re.compile(r"operand expected at `'"),
     "operand expected at end of string"),
]
PREFIX_RULES = [
    (re.compile(r"^rsh: (?=\S)"), ""),
    (re.compile(r"^\S*\.zsh:(?:[\w.-]+:)?\d+: (?=\S)"), ""),
    (re.compile(r"^zsh:(?:[\w.-]+:)?\d+: (?=\S)"), ""),
    (re.compile(r"^zsh: (?=\S)"), ""),
    (re.compile(r"^[\w.-]+:\d+: (?=\S)"), ""),
    (re.compile(r"^[\w.-]+: (?=\S)"), ""),
]


def normalize(text):
    out = []
    for line in text.split("\n"):
        for rx, repl in WORDING_RULES:
            line = rx.sub(repl, line)
        for rx, repl in PREFIX_RULES:
            line = rx.sub(repl, line)
        out.append(line)
    return "\n".join(out)

CASES = [('parse-err-step', 'for ((i=0;i<2;i++1)); do print W; done; print AFTER; print st=$?', 'c'), ('parse-err-cond', 'for ((i=0;i<1+;)); do print W; done; print AFTER', 'c'), ('parse-err-init', 'for ((i=1+;i<2;i++)); do print W; done; print AFTER', 'c'), ('parse-err-cond-after-body', 'for ((i=0;i<3;i++)); do print A; for ((;1+;)); do :; done; print B; done', 'c'), ('eval-err-cond', 'for ((i=0;i<1/0;i++)); do print W; break; done; print AFTER', 'c'), ('eval-err-init', 'for ((i=1/0;i<2;i++)); do print W; done; print AFTER', 'c'), ('eval-err-step', 'x=1/0; for ((i=0;i<2;i=x)); do print W; done; print AFTER', 'c'), ('normal-loop', 'for ((i=0;i<3;i++)); do print N; done; print AFTER', 'c'), ('break', 'for ((i=0;i<3;i++)); do print B; break; done; print AFTER', 'c'), ('continue', 'for ((i=0;i<10;i++)); do ((i>2)) && break; continue; print C; done; print AFTER', 'c'), ('loop-status-last-body', 'for ((i=0;i<2;i++)); do false; done; print st=$?', 'c'), ('empty-parts', 'for ((;1;)); do break; done; print ok', 'c'), ('nested-loops', 'for ((i=0;i<2;i++)); do for ((j=0;j<2;j++)); do print NJ; done; done; print ok', 'c'), ('func-fatal-aborts-caller', 'f() { for ((i=1+;1;)); do :; done; print IN; }; f; print TOP', 'c'), ('func-fatal-status', 'f() { for ((i=1+;1;)); do :; done; }; f; print X', 'c'), ('func-normal-ok', 'f() { for ((i=0;i<2;i++)); do print F; done; }; f; print st=$?', 'c'), ('subshell-contained', '( for ((i=1+;1;)); do :; done; print IN ); print OUT', 'c'), ('cmdsub-contained', 'print [ $(for ((i=1+;1;)); do print X; done ) ]', 'c'), ('fatal-and-list', 'true && for ((i=1+;1;)); do :; done && print AND', 'c'), ('fatal-in-or', 'for ((i=1+;1;)); do :; done || print OR', 'c'), ('step-not-run-after-break', 'for ((i=0;i<5;i++1)); do break; done; print ok', 'c'), ('cond-not-run-empty', 'for ((;0;1+)); do print X; done; print ok', 'c'), ('script-mode-exit-trap', "trap 'print T' EXIT\nfor ((i=1+;1;)); do :; done\nprint NOPE", 'file'), ('script-no-trap-after-fatal', 'for ((i=1+;1;)); do :; done\nprint NOPE\nprint NOPE2', 'file'), ('script-fatal-second-loop', 'for ((i=0;i<1;i++)); do print A; done\nfor ((i=1+;1;)); do :; done\nprint AFTER', 'file')]

KNOWN = {}

_n = [0]

def run_case(script, sudo, cwd, kind="file"):
    """Run one case on both shells.  kind: 'c' = -c string, 'file' = script
    file (written into the per-run temp cwd, named tN.zsh so zsh error
    prefixes end in .zsh and normalize away)."""
    pre = ["sudo", "-n"] if sudo else []
    if kind == "c":
        argv1, argv2 = [ZSH, "-fc", script], [RSH, "-f", "-c", script]
    else:
        _n[0] += 1
        path = os.path.join(cwd, f"t{_n[0]}.zsh")
        with open(path, "w") as fh:
            fh.write(script + "\n")
        argv1, argv2 = [ZSH, "-f", path], [RSH, "-f", path]
    try:
        p1 = subprocess.run(pre + argv1, capture_output=True, text=True,
                            timeout=TIMEOUT, cwd=cwd)
        p2 = subprocess.run(pre + argv2, capture_output=True, text=True,
                            timeout=TIMEOUT, cwd=cwd)
    except subprocess.TimeoutExpired:
        return None
    return p1.stdout, p1.stderr, p1.returncode, p2.stdout, p2.stderr, p2.returncode


def sudo_ok():
    try:
        return subprocess.run(["sudo", "-n", "true"],
                              capture_output=True, timeout=10).returncode == 0
    except Exception:
        return False


def main():
    if not os.path.exists(ZSH):
        print(f"zsh not found: {ZSH}", file=sys.stderr)
        return 2
    if not os.path.exists(RSH):
        print(f"rsh binary not found: {RSH} (build it: cargo build --release)",
              file=sys.stderr)
        return 2
    print(f"zsh: {ZSH}")
    print(f"rsh: {RSH}")
    cwd = tempfile.mkdtemp(prefix="rsh-forarith-")

    have_sudo = False
    counts = {"OK": 0, "KNOWN": 0, "FIXED": 0, "DIFF": 0, "SKIP": 0}
    problems = []
    fixed = []
    for desc, script, opt in CASES:
        if False:
            counts["SKIP"] += 1
            print(f"[SKIP] {desc} (no passwordless sudo)")
            continue
        res = run_case(script, False, cwd, opt)
        if res is None:
            counts["DIFF"] += 1
            problems.append((desc, "DIFF", "TIMEOUT"))
            print("[DIFF] " + desc + "  TIMEOUT")
            continue
        z_out, z_err, z_rc, r_out, r_err, r_rc = res
        z_o, z_e = normalize(z_out), normalize(z_err)
        r_o, r_e = normalize(r_out), normalize(r_err)
        out_ok = (z_o == r_o) and (z_e == r_e)
        if out_ok and z_rc == r_rc:
            if KNOWN.get(desc) is not None:
                counts["FIXED"] += 1
                fixed.append(desc)
                print(f"[OK  ] {desc} (st={z_rc})  known divergence now fixed")
            else:
                counts["OK"] += 1
                print(f"[OK  ] {desc} (st={z_rc})")
        elif KNOWN.get(desc) is not None and r_rc == KNOWN[desc] and out_ok:
            counts["KNOWN"] += 1
            print(f"[KNOWN] {desc} (st zsh={z_rc} rsh={r_rc}, fix pending)")
        else:
            counts["DIFF"] += 1
            detail = (f"st zsh={z_rc} rsh={r_rc}"
                      + ("" if out_ok else
                         f"; out zsh={z_o!r} rsh={r_o!r}; err zsh={z_e!r} rsh={r_e!r}"))
            problems.append((desc, "DIFF", detail))
            print(f"[DIFF] {desc}  {detail}")

    shutil.rmtree(cwd, ignore_errors=True)
    print()
    print("=" * 60)
    print(f"summary: {counts['OK']} OK, {counts['FIXED']} KNOWN-now-FIXED, "
          f"{counts['KNOWN']} KNOWN (fix pending), {counts['DIFF']} DIFF, "
          f"{counts['SKIP']} SKIP")
    if problems:
        print("\nPROBLEMS:")
        for desc, kind, detail in problems:
            print(f"  [{kind}] {desc}: {detail}")
    if fixed:
        print("\nKNOWN divergences now FIXED:")
        for desc in fixed:
            print(f"  {desc}")
    return 1 if counts["DIFF"] else 0


if __name__ == "__main__":
    sys.exit(main())
