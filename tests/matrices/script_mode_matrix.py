#!/usr/bin/env python3
"""Same P1.13 ID-side-effect matrix as typeset_id_matrix.py, but in script-file
mode (the ephemeral /tmp/opencode/p113_script_matrix.sh, 56 cases).

file/stdin input masks the execwhile swallow (forced rc 1), so no KNOWN entries are
expected; the case list is verbatim from the original.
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

CASES = [('ts-uid', 'typeset UID=7; print AFTER', False), ('dec-euid', 'declare EUID=7; print AFTER', False), ('ro-gid', 'readonly GID=7; print AFTER', False), ('ts-egid', 'typeset EGID=7; print AFTER', False), ('local-fn', 'f() { local UID=7; print FN; }; f; print AFTER', False), ('typeset-fn', 'f() { typeset UID=7; print FN; }; f; print AFTER', False), ('typeset-g-fn', 'f() { typeset -g UID=7; print IN; }; f; print AFTER', False), ('fn-contained', 'f() { local UID=7; }; (f; print ST); print AFTER', False), ('local-self', 'f() { local UID=$UID; print SELF=$UID; }; (f; print A2)', False), ('uname-top', '(typeset USERNAME=ubuntu; print UNC); print "ust=$?; u=$USERNAME"', False), ('uname-fn', 'f() { local USERNAME=ubuntu; print M=$?; }; f; print AF', False), ('subshell-local', '(local UID=7; print IN-SUB); print AF2', False), ('trap-ts', 'trap "print T" EXIT; typeset UID=7; print AFTER', False), ('trap-local-fn', 'trap "print T" EXIT; f() { local UID=7; }; f; print AFTER', False), ('trap-contained', 'trap "print T" EXIT; f() { local UID=7; }; (f); print AFTER', False), ('direct-fn', 'f() { UID=7; }; f; print AFTER', False), ('ts-self', 'typeset UID=$UID; print "st=$? uid=$UID"', False), ('local-self-fn', 'f() { local UID=$UID; print in=$UID; }; f; print out=$UID', False), ('ts-hex', 'typeset UID=0x10; print AFTER', False), ('fn-return', 'f() { local UID=7; return 5; }; f; print rc=$?', False), ('if-cond', 'if local UID=7; then print T; else print E; fi; print AFTER', False), ('while-cond', 'while local UID=7; do print W; break; done; print AFTER', False), ('two-level', 'g() { local UID=7; }; f() { g; print IG; }; f; print AF3', False), ('false-after', 'f() { local UID=7; false; }; f; print AFTER', False), ('two-locals', 'f() { local UID=7; local EUID=7; }; f; print AF4', False), ('cmdsub', 'f() { local UID=7; }; x=$(f; print CAP); print "x=[$x]"', False), ('pipe', 'f() { local UID=7; }; f | cat; print AFTER', False), ('list-abort', 'print ONE; typeset UID=7; print TWO', False), ('bg', 'f() { local UID=7; }; (f) & wait; print AFTER', False), ('multi-name', '(typeset UID=7 foo=bar; print "foo=${+foo}"); print OUTER', False), ('reg-typeset', 'typeset foo=1; print $foo', False), ('reg-local', 'f() { local foo=2; print $foo; }; f; print $foo', False), ('reg-toplevel-local', 'local baz=1; print $baz', False), ('reg-plain', 'UID=$UID; print "st=$? uid=$UID"', False), ('ro-typeset-id', 'readonly UID; typeset UID=7; print AFTER', False), ('ro-local-id', 'readonly UID; f() { local UID=7; print IN; }; f; print AFTER', False), ('ro-export-id', 'readonly UID; export UID=7; print AFTER', False), ('ro-self', 'readonly UID; UID=$UID; print "st=$? uid=$UID"', False), ('ro-bare-sub', 'readonly UID; (UID=7); print AFTER', False), ('ro-toplevel-local', 'readonly UID; local UID=7; print AFTER', False), ('ro-export-plain', 'readonly foo; export foo=1; print AFTER', False), ('ro-typeset-plain', 'readonly foo; typeset foo=1; print AFTER', False), ('ro-local-plain', 'readonly foo; f() { local foo=1; print IN; }; f; print AFTER', False), ('export-uid-fail', 'export UID=7; print AFTER', False), ('export-uid-ok', 'export UID=$UID; print "st=$?"; export USERNAME=ubuntu; print "st2=$? u=$USERNAME"', False), ('ts-r-flag', 'typeset -r UID=$UID; print "st=$?"; UID=5', False), ('uname-export', 'export USERNAME=ubuntu; print "st=$? u=$USERNAME"', False), ('ro-ppid', 'PPID=1; print "st=$? ppid=$PPID"', False), ('sudo-restore', 'f() { local UID=101; }; f; print AFTER', True), ('sudo-restore-false', 'f() { local UID=101; false; }; f; print AFTER', True), ('sudo-restore-trap', 'trap "print T" EXIT; f() { local UID=101; }; f; print AFTER', True), ('sudo-uname-restore', 'f() { local USERNAME=ubuntu; true; }; f; print "st=$?"', True), ('sudo-self', 'f() { local UID=$UID; print i=$UID; }; f; print o=$UID', True), ('sudo-restore-contained', 'f() { local UID=101; }; (f; print IN-SUB); print AFTER', True), ('sudo-return', 'f() { local UID=101; return 0; }; f; print rc=$?', True), ('sudo-nested', 'g() { local UID=101; }; f() { g; print IG; }; f; print AF', True)]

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
    cwd = tempfile.mkdtemp(prefix="rsh-script-mode-")

    have_sudo = sudo_ok()
    counts = {"OK": 0, "KNOWN": 0, "FIXED": 0, "DIFF": 0, "SKIP": 0}
    problems = []
    fixed = []
    for desc, script, opt in CASES:
        if opt and not have_sudo:
            counts["SKIP"] += 1
            print(f"[SKIP] {desc} (no passwordless sudo)")
            continue
        res = run_case(script, opt, cwd)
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
