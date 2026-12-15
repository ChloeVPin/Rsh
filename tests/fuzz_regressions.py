#!/usr/bin/env python3
"""Permanent regression harness for the differential fuzzer's class-A findings
(FUZZ_REPORT.md, 2026-12-15, findings in /tmp/opencode/agent_tests/).

Each of the 20 documented divergence classes (A1-A20; A5 is B1 — the
assoc-iteration-order artifact) becomes a case with:

  * the minimal repro script (verbatim from the report / minimized findings),
  * the expected zsh output+status, verified by running it against
    /bin/zsh 5.9 at the time the case data was captured,
  * the expected rsh output+status — the documented divergence — so a
    CHANGE in the divergence fails the harness.

Per check the harness computes the current status:

  FIXED   rsh now matches zsh (the divergence is gone)
  KNOWN   rsh diverges exactly as documented (the expected rsh output is
          embedded and still matches)
  FAIL    rsh diverges in some NEW way (neither zsh nor the documented
          divergence) — this is what a regression looks like

plus a zsh-side guard: if zsh itself deviates from the captured expectation
(the report's ZWARN), that is reported too — the case data is stale
(e.g. a zsh upgrade reshuffling B1's hash order).

Methodology mirrors fuzz_diff.py: each shell runs `[binary, "script.zsh"]`
in a fresh temp dir with the identical fixture tree, HOME=<tmpdir>, and the
same stdin; stdout/stderr/exit status are compared after normalization
(the report's C1-C5 rules, plus stripping zsh's `zsh:FUNC:LINE: ` builtin
attribution — see NORMALIZATION below).  Exit code is non-zero on any FAIL
or ZWARN.

Run: python3 tests/fuzz_regressions.py [path-to-rsh]
"""
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, ".."))
ZSH = os.environ.get("ZSH_BIN", "/bin/zsh")
RSH = os.path.abspath(sys.argv[1] if len(sys.argv) > 1
                      else os.environ.get("RSH_BIN",
                                          os.path.join(REPO, "target", "release", "rsh")))
TIMEOUT = 20
STDIN_TEXT = "sline1\nsline2\n"          # fuzz_diff.py STDIN_TEXT

# --------------------------------------------------------------------------
# NORMALIZATION — the report's §4 rules (C1-C5), applied identically to both
# shells' streams.  Everything else must match byte-for-byte.  One addition
# over fuzz_diff.py: zsh's "zsh:FUNC:LINE: " builtin attribution (A13's
# "zsh:zformat:1: invalid argument: world") is stripped as well — pure
# attribution, same rationale as C2.
# --------------------------------------------------------------------------
# Wording rules run BEFORE prefix stripping (they may need the prefix to
# disambiguate the message shape).  rsh side is mapped onto zsh side.
WORDING_RULES = [
    # C4: zsh "read-only variable: NAME"  vs  rsh "NAME: read-only variable"
    (re.compile(r"^(\S*\.zsh:(?:[\w.-]+:)?\d+: |rsh: )?([\w.-]+): read-only variable$"),
     r"\1read-only variable: \2"),
    # C5: zsh "operator expected at `X'"  vs  rsh "unexpected `X'"
    (re.compile(r"bad math expression: unexpected `"),
     "bad math expression: operator expected at `"),
]
PREFIX_RULES = [
    # C1: rsh: message                      ->  message
    (re.compile(r"^rsh: (?=\S)"), ""),
    # C2: <path>.zsh:LINE: msg / <path>.zsh:FUNC:LINE: msg  ->  msg
    (re.compile(r"^\S*\.zsh:(?:[\w.-]+:)?\d+: (?=\S)"), ""),
    # C2+: zsh:LINE: / zsh:FUNC:LINE: (zsh -c and builtin attribution) -> msg
    (re.compile(r"^zsh:(?:[\w.-]+:)?\d+: (?=\S)"), ""),
    # C3: FUNC:LINE: msg                    ->  msg
    (re.compile(r"^[\w.-]+:\d+: (?=\S)"), ""),
    # C3: BUILTIN:/FUNC: msg (bare word ending in ": ")  ->  msg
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


# --------------------------------------------------------------------------
# Fixtures — the identical tree fuzz_diff.py builds for every seed.
# --------------------------------------------------------------------------
FIXTURES = {
    "a.txt": "A\n",
    "b.log": "B\nB2\n",
    "c.txt": "CC\n",
    "empty.txt": "",
    "dir1/x.txt": "X\n",
    "dir1/y.dat": "Y\n",
    "dir1/.hidden": "H\n",
    "dir1/sub/z.txt": "Z\n",
    "dir2/w.txt": "W\n",
    "link.txt": ("link", "a.txt"),
}


def make_fixtures(root):
    for rel, val in FIXTURES.items():
        path = os.path.join(root, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        if isinstance(val, tuple) and val[0] == "link":
            os.symlink(val[1], path)
        else:
            with open(path, "w") as fh:
                fh.write(val)


# --------------------------------------------------------------------------
# Case data — captured 2026-12-15 against rsh d9499bc (post-a60bfa3) and
# /bin/zsh 5.9 (Ubuntu), fuzz_diff.py methodology (script-file mode, fresh
# fixture dirs, HOME=<tmpdir>, stdin "sline1\nsline2\n" — A18 overrides
# stdin).  Per-check "hint" = the FUZZ_REPORT's classification; deviations
# from it are reported (resolved / regressed).  Repros are verbatim from the
# report except A11/A20, which the report displayed one-line but whose
# documented behavior requires multi-line form (zsh parses a whole ;-list
# before executing — see the comments in the data).
# --------------------------------------------------------------------------
CASES = [{'id': 'A1', 'title': '${10} / multi-digit positionals: fatal lexer error', 'hint': 'KNOWN', 'checks': [{'script': 'set -- a b c d e f g h i j; print -r -- "[${10}]"', 'stdin': None, 'zsh': {'out': '[j]\n', 'err': '', 'rc': 0}, 'rsh': {'out': '', 'err': 'rsh: bad substitution: ${10}\n', 'rc': 1}, 'hint': 'KNOWN'}]}, {'id': 'A2', 'title': '${var[@]}/${var[*]} on unset or scalar vars: fatal math error', 'hint': 'KNOWN', 'checks': [{'script': 'print -r -- "after-unset=${va8[@]}"', 'stdin': None, 'zsh': {'out': 'after-unset=\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'after-unset=\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 's=abc; print -r -- "[${s[@]}]"', 'stdin': None, 'zsh': {'out': '[abc]\n', 'err': '', 'rc': 0}, 'rsh': {'out': '[abc]\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A3', 'title': 'Bad builtin options silently ignored (print/unset/shift)', 'hint': 'KNOWN', 'checks': [{'script': 'print -Z hello', 'stdin': None, 'zsh': {'out': '', 'err': 'script.zsh:print:1: bad option: -Z\n', 'rc': 1}, 'rsh': {'out': '-Z hello\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'unset -x somevar', 'stdin': None, 'zsh': {'out': '', 'err': 'script.zsh:unset:1: bad option: -x\n', 'rc': 1}, 'rsh': {'out': '', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'set -- a; shift 3; echo $?', 'stdin': None, 'zsh': {'out': '1\n', 'err': 'script.zsh:shift:1: shift count must be <= $#\n', 'rc': 0}, 'rsh': {'out': '1\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A4', 'title': '$( <file ) command substitution: fatal parse error', 'hint': 'KNOWN', 'checks': [{'script': 'print -r -- "cs5=$(<a.txt)"', 'stdin': None, 'zsh': {'out': 'cs5=A\n', 'err': '', 'rc': 0}, 'rsh': {'out': '', 'err': 'rsh: parse error in command substitution: parse error near end of input\n', 'rc': 1}, 'hint': 'KNOWN'}, {'script': 'print -r -- "cs5=$(< a.txt)"', 'stdin': None, 'zsh': {'out': 'cs5=A\n', 'err': '', 'rc': 0}, 'rsh': {'out': '', 'err': 'rsh: parse error in command substitution: parse error near end of input\n', 'rc': 1}, 'hint': 'KNOWN'}]}, {'id': 'A6', 'title': 'Sort flags: context rule + wrong (i) mapping + (a) semantics', 'hint': 'KNOWN', 'checks': [{'script': 'v=(c a b); print -r -- "${(o)v}"', 'stdin': None, 'zsh': {'out': 'c a b\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'a b c\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'q=(B b A a); print -r -- ${(i)q}', 'stdin': None, 'zsh': {'out': 'A a B b\n', 'err': '', 'rc': 0}, 'rsh': {'out': '1 2 3 4\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'v=(c a b B 3 10 2 1); print -r -- ${(Oa)v}', 'stdin': None, 'zsh': {'out': '1 2 10 3 B b a c\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'c b a B 3 2 10 1\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A7', 'title': '(q)/(qq): join-then-quote; (q-) on empty', 'hint': 'KNOWN', 'checks': [{'script': 'v=(c a b B); print -r -- "q=${(q)v}"', 'stdin': None, 'zsh': {'out': 'q=c\\ a\\ b\\ B\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'q=c a b B\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'v=(c a b B); print -r -- "qq=${(qq)v}"', 'stdin': None, 'zsh': {'out': "qq='c a b B'\n", 'err': '', 'rc': 0}, 'rsh': {'out': "qq='c' 'a' 'b' 'B'\n", 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'vf=(); print -r -- "<${(q-)vf}>"', 'stdin': None, 'zsh': {'out': "<''>\n", 'err': '', 'rc': 0}, 'rsh': {'out': '<>\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A8', 'title': 'Glob: pattern */ must keep the trailing slash', 'hint': 'KNOWN', 'checks': [{'script': 'print -r -- */', 'stdin': None, 'zsh': {'out': 'dir1/ dir2/\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'dir1 dir2\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A9', 'title': 'Flag-grammar leniency: zsh fatal vs rsh acceptance', 'hint': 'KNOWN', 'checks': [{'script': 'v="a.b"; print -r -- "<${(s...)v}>"', 'stdin': None, 'zsh': {'out': '', 'err': 'script.zsh:1: error in flags near position 7 in \'${(s...)v}>"\'\n', 'rc': 1}, 'rsh': {'out': '< a . b >\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'v="abc"; print -r -- "<${(l:5::0:)v}>"', 'stdin': None, 'zsh': {'out': '<00abc>\n', 'err': '', 'rc': 0}, 'rsh': {'out': '<00abc>\n', 'err': '', 'rc': 0}, 'hint': 'FIXED'}, {'script': 'v="abc"; print -r -- "<${(l:5::_:)v}>"', 'stdin': None, 'zsh': {'out': '<__abc>\n', 'err': '', 'rc': 0}, 'rsh': {'out': '<__abc>\n', 'err': '', 'rc': 0}, 'hint': 'FIXED'}, {'script': 'v="abc"; print -r -- "<${(l:5:0:)v}>"', 'stdin': None, 'zsh': {'out': '', 'err': 'script.zsh:1: error in flags near position 9 in \'${(l:5:0:)v}>"\'\n', 'rc': 1}, 'rsh': {'out': '<  abc>\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'v="abc"; print -r -- "<${(r:5:0:)v}>"', 'stdin': None, 'zsh': {'out': '', 'err': 'script.zsh:1: error in flags near position 9 in \'${(r:5:0:)v}>"\'\n', 'rc': 1}, 'rsh': {'out': '<abc  >\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'v="abc"; print -r -- "<${(l:5::_::x:)v}>"', 'stdin': None, 'zsh': {'out': '<_xabc>\n', 'err': '', 'rc': 0}, 'rsh': {'out': '<__abc>\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'v="abc"; print -r -- "<${(l5::_:)v}>"', 'stdin': None, 'zsh': {'out': '', 'err': 'script.zsh:1: error in flags near position 5 in \'${(l5::_:)v}>"\'\n', 'rc': 1}, 'rsh': {'out': '<abc>\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'v="abc"; print -r -- "<${(Z)v}>"', 'stdin': None, 'zsh': {'out': '', 'err': 'script.zsh:1: error in flags near position 5 in \'${(Z)v}>"\'\n', 'rc': 1}, 'rsh': {'out': '<abc>\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A10', 'title': '(s!!) char-split adds empty leading/trailing elements', 'hint': 'KNOWN', 'checks': [{'script': 'v="a.b"; print -r -- "<${(s!!)v}>"', 'stdin': None, 'zsh': {'out': '<a . b>\n', 'err': '', 'rc': 0}, 'rsh': {'out': '< a . b >\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A11', 'title': 'Whole-file pre-parse: one late parse error aborts everything', 'hint': 'KNOWN', 'checks': [{'script': 'print -r -- one\nexit 0\nif', 'stdin': None, 'zsh': {'out': 'one\n', 'err': '', 'rc': 0}, 'rsh': {'out': '', 'err': "rsh: parse error: expected `then' near end of input\n", 'rc': 1}, 'hint': 'KNOWN'}, {'script': 'echo "unclosed', 'stdin': None, 'zsh': {'out': '', 'err': 'script.zsh:2: unmatched "\n', 'rc': 1}, 'rsh': {'out': '', 'err': 'rsh: unmatched "\n', 'rc': 1}, 'hint': 'FIXED'}]}, {'id': 'A12', 'title': 'Alias defined and used in the same command list', 'hint': 'KNOWN', 'checks': [{'script': 'alias ll="print -r -- alias-fired"; ll', 'stdin': None, 'zsh': {'out': '', 'err': 'script.zsh:1: command not found: ll\n', 'rc': 127}, 'rsh': {'out': 'alias-fired\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A13', 'title': 'zformat with malformed/missing spec: silent empty vs error', 'hint': 'KNOWN', 'checks': [{'script': 'zformat -f zf "hi %s" world && print "zf=$zf" || print "zf-failed"', 'stdin': None, 'zsh': {'out': 'zf-failed\n', 'err': 'script.zsh:zformat:1: invalid argument: world\n', 'rc': 0}, 'rsh': {'out': 'zf=hi \n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'zformat -f r "hi %s" s:world && print "r=$r" || print "r-failed"', 'stdin': None, 'zsh': {'out': 'r=hi world\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'r=hi world\n', 'err': '', 'rc': 0}, 'hint': 'FIXED'}]}, {'id': 'A14', 'title': 'Integer radix preservation in display', 'hint': 'KNOWN', 'checks': [{'script': 'let "y = 0xFF"; print "y=$y"', 'stdin': None, 'zsh': {'out': 'y=16#FF\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'y=255\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'typeset -i w=0xFF; print "w=$w"', 'stdin': None, 'zsh': {'out': 'w=16#FF\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'w=0xFF\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': '(( x = 2#101 )); print "x=$x"', 'stdin': None, 'zsh': {'out': 'x=2#101\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'x=5\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}, {'script': 'x=0; (( x = 2#101 )); print "x=$x"', 'stdin': None, 'zsh': {'out': 'x=5\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'x=5\n', 'err': '', 'rc': 0}, 'hint': 'FIXED'}]}, {'id': 'A15', 'title': "unset 'a[2]' splices instead of leaving an empty element", 'hint': 'KNOWN', 'checks': [{'script': 'u=(1 2 3); unset "u[2]"; print -r -- "[${u[@]}] n=${#u}"', 'stdin': None, 'zsh': {'out': '[1  3] n=3\n', 'err': '', 'rc': 0}, 'rsh': {'out': '[1 3] n=2\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A16', 'title': '${@:offset} slices: 0-based in rsh, 1-based in zsh', 'hint': 'KNOWN', 'checks': [{'script': 'set -- aa bb cc; print -r -- "[${@:2}] [${@:2:1}]"', 'stdin': None, 'zsh': {'out': '[bb cc] [bb]\n', 'err': '', 'rc': 0}, 'rsh': {'out': '[cc] [cc]\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A17', 'title': '${a[0]} / ${a[unsetvar]} return element 1 instead of empty', 'hint': 'KNOWN', 'checks': [{'script': 'a=(10 20 30); print -r -- "[${a[0]}] [${a[vundef]}]"', 'stdin': None, 'zsh': {'out': '[] []\n', 'err': '', 'rc': 0}, 'rsh': {'out': '[10] [10]\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A18', 'title': 'select prompt/list formatting', 'hint': 'KNOWN', 'checks': [{'script': 'select sx in one two; do print "sel=$sx"; break; done', 'stdin': '1\n', 'zsh': {'out': 'sel=one\n', 'err': '1) one  2) two  \n?# ', 'rc': 0}, 'rsh': {'out': 'sel=one\n', 'err': '1) one\n2) two\n', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A19', 'title': 'typeset -p on integer params: -i10 vs -i', 'hint': 'KNOWN', 'checks': [{'script': 'typeset -p OPTIND', 'stdin': None, 'zsh': {'out': 'typeset -i10 OPTIND=1\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'typeset -i OPTIND=1\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN'}]}, {'id': 'A20', 'title': 'Dangling terminators: fi without if', 'hint': 'KNOWN', 'checks': [{'script': 'print -r -- one\nfi', 'stdin': None, 'zsh': {'out': 'one\n', 'err': "script.zsh:2: parse error near `fi'\n", 'rc': 1}, 'rsh': {'out': 'one\n', 'err': 'rsh: command not found: fi\n', 'rc': 127}, 'hint': 'KNOWN'}]}, {'id': 'B1', 'title': "Assoc iteration order (benign artifact; report's A5)", 'hint': 'KNOWN', 'checks': [{'script': 'declare -A h; h[kone]=val1; h[ktwo]=val2; print ${(k)h}', 'stdin': None, 'zsh': {'out': 'ktwo kone\n', 'err': '', 'rc': 0}, 'rsh': {'out': 'kone ktwo\n', 'err': '', 'rc': 0}, 'hint': 'KNOWN', 'zsh_any_order': True}]}]

# --------------------------------------------------------------------------
# Runner
# --------------------------------------------------------------------------
def run_shell(binary, workdir, env, stdin_text):
    try:
        p = subprocess.run(
            [binary, "script.zsh"],
            cwd=workdir, env=env, input=stdin_text,
            capture_output=True, text=True, timeout=TIMEOUT,
        )
        return p.stdout, p.stderr, p.returncode
    except subprocess.TimeoutExpired:
        return "", "<<TIMEOUT>>", -99


def md5_of(path):
    h = hashlib.md5()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def expected_matches(got, exp, allow_any_order=False):
    """Compare (out, err, rc) against an expected dict (normalized streams).
    allow_any_order: compare word multisets instead of exact strings (B1's
    zsh hash order is build-dependent)."""
    if got[2] != exp["rc"]:
        return False
    for i, key in ((0, "out"), (1, "err")):
        g, e = normalize(got[i]), normalize(exp[key])
        if allow_any_order:
            if sorted(g.split()) != sorted(e.split()):
                return False
        elif g != e:
            return False
    return True


def check_status(z, r, check):
    """FIXED: rsh matches zsh now.  KNOWN: rsh diverges exactly as
    documented.  FAIL: a new divergence.  ZWARN: zsh itself deviates from
    the captured expectation (case data stale)."""
    z_ok = expected_matches(z, check["zsh"], check.get("zsh_any_order", False))
    r_eq_z = (normalize(r[0]) == normalize(z[0])
              and normalize(r[1]) == normalize(z[1])
              and r[2] == z[2])
    r_ok = expected_matches(r, check["rsh"])
    if not z_ok:
        return "ZWARN", z_ok, r_eq_z, r_ok
    if r_eq_z:
        return "FIXED", z_ok, r_eq_z, r_ok
    if r_ok:
        return "KNOWN", z_ok, r_eq_z, r_ok
    return "FAIL", z_ok, r_eq_z, r_ok


def main():
    if not os.path.exists(ZSH):
        print(f"zsh not found: {ZSH}", file=sys.stderr)
        return 2
    if not os.path.exists(RSH):
        print(f"rsh binary not found: {RSH} (build it: cargo build --release)",
              file=sys.stderr)
        return 2
    print(f"rsh: {RSH}  (md5 {md5_of(RSH)})")
    print(f"zsh: {ZSH}")
    print()

    counts = {"FIXED": 0, "KNOWN": 0, "FAIL": 0, "ZWARN": 0}
    class_lines = []
    notes = []            # deviations from the capture-time hints
    bad = 0               # checks that must fail the run
    tmp_root = tempfile.mkdtemp(prefix="rsh-fuzzreg-")

    for case in CASES:
        check_results = []
        for idx, check in enumerate(case["checks"]):
            zdir = tempfile.mkdtemp(dir=tmp_root)
            rdir = tempfile.mkdtemp(dir=tmp_root)
            make_fixtures(zdir)
            make_fixtures(rdir)
            stdin_text = check.get("stdin") or STDIN_TEXT
            for d in (zdir, rdir):
                with open(os.path.join(d, "script.zsh"), "w") as fh:
                    fh.write(check["script"] + "\n")
            env_z = dict(os.environ)
            env_z["HOME"] = zdir
            env_r = dict(os.environ)
            env_r["HOME"] = rdir
            z = run_shell(ZSH, zdir, env_z, stdin_text)
            r = run_shell(RSH, rdir, env_r, stdin_text)

            status, z_ok, r_eq_z, r_ok = check_status(z, r, check)
            hint = check.get("hint", "KNOWN")
            counts[status] += 1
            check_results.append((status, idx, z, r, check, hint))

            if status == "ZWARN":
                bad += 1
            elif status == "FAIL":
                bad += 1
            elif hint == "KNOWN" and status == "FIXED":
                notes.append(("resolved", case, idx, z, r, check, hint, status))
            elif hint == "FIXED" and status != "FIXED":
                bad += 1
                notes.append(("regressed", case, idx, z, r, check, hint, status))
            shutil.rmtree(zdir, ignore_errors=True)
            shutil.rmtree(rdir, ignore_errors=True)

        statuses = {s for s, *_ in check_results}
        if statuses & {"FAIL", "ZWARN"}:
            overall = "FAIL" if "FAIL" in statuses else "ZWARN"
        elif statuses == {"FIXED"}:
            overall = "FIXED"
        elif statuses == {"KNOWN"}:
            overall = "KNOWN"
        else:
            overall = "MIXED"
        class_lines.append((overall, case, check_results))
        print(f"[{overall:5s}] {case['id']:4s} {case['title']}")

    print()
    print("=" * 60)
    print(f"summary: {counts['FIXED']} FIXED, {counts['KNOWN']} KNOWN, "
          f"{counts['FAIL']} FAIL, {counts['ZWARN']} ZWARN "
          f"({sum(len(c['checks']) for c in CASES)} checks, "
          f"{len(CASES)} classes)")
    n_res = sum(1 for n in notes if n[0] == "resolved")
    n_reg = sum(1 for n in notes if n[0] == "regressed")
    if n_res:
        print(f"{n_res} capture-time KNOWN divergence(s) now FIXED (good):")
    for kind, case, idx, z, r, check, hint, status in notes:
        label = ("resolved" if kind == "resolved" else "REGRESSED")
        print(f"  [{label}] {case['id']} check {idx+1}: {check['script']!r}"
              f"  (hint {hint}, now {status})")
        if kind == "resolved":
            print(f"      rsh now matches zsh: out={normalize(r[0])!r} rc={r[2]}")
        else:
            print(f"      documented rsh: out={normalize(check['rsh']['out'])!r} "
                  f"err={normalize(check['rsh']['err'])!r} rc={check['rsh']['rc']}")
            print(f"      actual   rsh:   out={normalize(r[0])!r} "
                  f"err={normalize(r[1])!r} rc={r[2]}")
            print(f"      actual   zsh:   out={normalize(z[0])!r} "
                  f"err={normalize(z[1])!r} rc={z[2]}")

    for overall, case, check_results in class_lines:
        if overall in ("FAIL", "ZWARN"):
            for status, idx, z, r, check, hint in check_results:
                if status not in ("FAIL", "ZWARN"):
                    continue
                print(f"\n{status}: {case['id']} check {idx+1}: "
                      f"{check['script']!r}")
                print(f"  captured zsh: {check['zsh']}")
                print(f"  actual   zsh: out={z[0]!r} err={z[1]!r} rc={z[2]}")
                print(f"  documented rsh: {check['rsh']}")
                print(f"  actual   rsh:   out={r[0]!r} err={r[1]!r} rc={r[2]}")

    shutil.rmtree(tmp_root, ignore_errors=True)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
