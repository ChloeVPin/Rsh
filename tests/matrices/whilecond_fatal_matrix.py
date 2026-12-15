#!/usr/bin/env python3
"""while/until fatal-status matrix — the research_whilecond SPEC.md §4 cells
encoded as re-runnable data.  Compares /bin/zsh -f vs target/release/rsh.

Source of the cell data: /tmp/opencode/research_whilecond/SPEC.md
  §2.1  fatal classes (trigger + status + message)
  §4.1  zsh ground truth: rc by construct x class x mode
  §4.2  rsh state at the time of writing (md5 c30cd374, pre-G1-fix):
        the bolded cells are the known divergences (KNOWN table below)
  §4.4  probeG/probeG2/probeH (exotic status-0 fatals)
  §4.6  probeE/probeE2 (second-iteration condition fatals, oldval rule)

Statuses per cell:
  OK     rsh matches zsh (and the SPEC ground truth)
  KNOWN  rsh diverges exactly as documented in the KNOWN table — the G1
         fix (SPEC §5.3: mirror execwhile's oldval/forced-1 discipline)
         was pending when this matrix was written.  When the fix lands
         these cells flip to OK automatically ("KNOWN now FIXED"); a fix
         that moves a KNOWN cell somewhere else shows up as DIFF.
  DIFF   rsh matches neither zsh nor the documented divergence
  ZWARN  zsh itself deviates from the encoded SPEC ground truth (zsh
         upgrade / mis-encoded cell) — the matrix data is stale
  SKIP   class not runnable here (UID family requires non-root)

Exit code is non-zero on any DIFF or ZWARN.  KNOWN cells do not fail.

Modes: file (script), c (-c), stdin (pipe) — plus a bounded pty subset for
the interactive L2 column (§4.1 "pty L2", §4.3) covering the four while-
family constructs with representative classes (GLOB, UID, M1).

Run: python3 tests/matrices/whilecond_fatal_matrix.py [path-to-rsh]
"""
import os
import pty
import re
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import termios
import fcntl
import time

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


# --------------------------------------------------------------------------
# Cell data (SPEC.md §2.1)
# --------------------------------------------------------------------------
CLASSES = {
    "GLOB":  "print *.zzzNoMatchXyz",
    "UID":   "typeset UID=7",
    "UIDRO": "readonly UID; UID=5",
    "M1":    "((1+))",
    "M2":    "((1/0))",
    "AX1":   "print $((1+))",
    "AX2":   "print $((1/0))",
    "RO":    "readonly zze; zze=1",
}
# Fatal classes (status 1).  Per SPEC §4.1 they behave identically per
# construct EXCEPT func/UID (status 0 in -c, the R10 quirk).
FATAL = ["GLOB", "UID", "UIDRO", "AX1", "AX2", "RO"]
NONFATAL = ["M1", "M2"]          # math commands: status 2, never fatal
ALL_CLASSES = FATAL + NONFATAL


def build(cond, kind):
    """Construct scripts — verbatim from research_whilecond/harness.py."""
    c = cond
    return {
        "base":    f"{c}; print AF-$?",
        "while":   f"while {c}; do print W; break; done; print AF-$?",
        "whilenb": f"while {c}; do print W; done; print AF-$?",
        "until":   f"until {c}; do print W; break; done; print AF-$?",
        "if":      f"if {c}; then print T; fi; print AF-$?",
        "func":    f"f() {{ {c}; print IN; }}; f; print AF-$?",
        "wtrap":   f"trap 'print TR' EXIT; while {c}; do print W; break; done; print AF-$?",
    }[kind]


KINDS = ["base", "while", "whilenb", "until", "if", "func", "wtrap"]

# SPEC §4.1 EXTRA cells — glob trigger only (hardcoded in harness.py).
EXTRA = [
    ("trapbase",    "trap 'print TR' EXIT; print *.zzzNoMatchXyz; print AF-$?"),
    ("andor",       "print *.zzzNoMatchXyz && print AND; print AF-$?"),
    ("whilealone",  "while print *.zzzNoMatchXyz; do print W; break; done"),
    ("ifalone",     "if print *.zzzNoMatchXyz; then print T; fi"),
]

# SPEC §4.4 / §4.6 probes — multi-line scripts, UID class.  expected=None
# where the SPEC did not record the cell (compared zsh-vs-rsh only).
PROBES = [
    ("probeG",   # §4.4: fatal cond leaving status 0 (R3)
     "f() { typeset UID=7; }\nwhile f; do print W; break; done\nprint AF-$?",
     {"file": 1, "c": 1, "stdin": None}),
    ("probeG2",  # §4.4: same condition under if (R7 exotic)
     "f() { typeset UID=7; }\nif f; then print T; fi\nprint AF-$?",
     {"file": 1, "c": 0, "stdin": None}),
    ("probeH",   # §4.4: fatal body leaving status 0 (R4)
     "f() { typeset UID=7; }\nwhile true; do f; done\nprint AF-$?",
     {"file": 1, "c": 1, "stdin": 1}),
    ("probeE",   # §4.6: 2nd-iteration cond fatal, body `:` -> oldval 0
     "i=0\nwhile (( ++i < 2 )) || typeset UID=7; do :; done\nprint AF-$?",
     {"file": 1, "c": 0, "stdin": None}),
    ("probeE2",  # §4.6: same, body `false` -> oldval 1
     "i=0\nwhile (( ++i < 2 )) || typeset UID=7; do false; done\nprint AF-$?",
     {"file": 1, "c": 1, "stdin": None}),
]


def zsh_expected_rc(kind, cls, mode):
    """SPEC §4.1 ground truth, encoded.  None = not recorded by the SPEC."""
    if cls in NONFATAL:
        # Math commands never fatal: rc 0 everywhere (base M: AF=2 printed;
        # func M: IN printed, AF=0; loops: cond false / body fine).
        return 0
    if kind == "func":
        # R10: in-function typeset/local of UID returns 0; other fatals 1.
        if cls == "UID":
            return {"file": 1, "c": 0, "stdin": 1}[mode]
        return 1
    if kind in ("while", "whilenb", "whilealone", "wtrap"):
        # The execwhile swallow: fatal cond -> lastval = oldval = 0 in -c;
        # file/stdin are forced to 1 (SPEC §3.5).
        return {"file": 1, "c": 0, "stdin": 1}[mode]
    # base / until / if / trapbase / andor / ifalone: fatal -> 1 everywhere.
    return 1


# --------------------------------------------------------------------------
# Known divergences (SPEC §4.2 bold cells + §4.4 + §4.6), rsh at md5
# c30cd374 (b4eae95), i.e. BEFORE the G1 fix (SPEC §5.3: mirror execwhile —
# carry oldval out of the XNOR-exit branch, force 1 on fatal body).
# Value = the rsh rc the cell is expected to show while the fix is pending.
# Once the fix lands these cells match zsh and report "KNOWN now FIXED".
# --------------------------------------------------------------------------
KNOWN_RSH_RC = {}
for _k in ("while", "whilenb", "wtrap"):
    for _c in FATAL:
        KNOWN_RSH_RC[(_k, _c, "c")] = 1     # G1a: rsh propagates 1, zsh oldval 0
KNOWN_RSH_RC[("whilealone", "GLOB", "c")] = 1   # G1a (§4.2 EXTRA)
KNOWN_RSH_RC[("probeG", "UID", "c")] = 0        # G1b: rsh propagates Exit(0)
KNOWN_RSH_RC[("probeH", "UID", "c")] = 0        # G1c: fatal body, zsh forces 1
KNOWN_RSH_RC[("probeE", "UID", "c")] = 1        # §4.6: zsh swallows to oldval 0

# pty subset (§4.1 "pty L2" column + §4.3): the four while-family constructs
# with representative classes.  Value = expected zsh L2 / known rsh L2.
PTY_CELLS = [
    # (construct, class, zsh_L2, known_rsh_L2_or_None)
    ("while",      "GLOB", 0, 1),
    ("while",      "UID",  0, 1),
    ("while",      "M1",   0, None),
    ("whilenb",    "GLOB", 0, 1),
    ("whilenb",    "UID",  0, 1),
    ("whilenb",    "M1",   0, None),
    ("wtrap",      "GLOB", 0, 1),
    ("wtrap",      "UID",  0, 1),
    ("wtrap",      "M1",   0, None),
    ("whilealone", "GLOB", 0, 1),
]

# pty timing (bounded; the research harness used ~2.2s/cell, this is ~1.6s)
INIT_DRAIN = 0.25
POST_CMD = 0.50
POST_L2 = 0.50
POST_EOF = 0.40
EXIT_GRACE = 2.5


def run_text(shell, script, mode, path, cwd):
    """Run one cell in file/c/stdin mode. Returns (stdout, stderr, rc).
    cwd is the empty temp root — the GLOB class must find no matches."""
    if mode == "c":
        p = subprocess.run([shell, "-fc", script], capture_output=True,
                           text=True, timeout=TIMEOUT, cwd=cwd)
        return p.stdout, p.stderr, p.returncode
    if mode == "stdin":
        p = subprocess.run([shell, "-f"], input=script + "\n",
                           capture_output=True, text=True, timeout=TIMEOUT,
                           cwd=cwd)
        return p.stdout, p.stderr, p.returncode
    # file
    with open(path, "w") as fh:
        fh.write(script + "\n")
    p = subprocess.run([shell, "-f", path], capture_output=True, text=True,
                       timeout=TIMEOUT, cwd=cwd)
    return p.stdout, p.stderr, p.returncode


def run_pty(shell, script, cwd):
    """Interactive session: send script line + L2 probe line + EOF.
    Returns (cleaned_output, rc).  Mirrors research_whilecond/harness.py."""
    pid, fd = pty.fork()
    if pid == 0:
        try:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 500, 0, 0))
        except OSError:
            pass
        os.chdir(cwd)   # empty temp root: GLOB class must find no matches
        os.execv(shell, [shell, "-f"])   # tty => interactive, no -i
        os._exit(127)
    buf = b""

    def drain(seconds):
        nonlocal buf
        end = time.time() + seconds
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.05)
            if not r:
                continue
            try:
                d = os.read(fd, 65536)
            except OSError:
                return
            if not d:
                return
            buf += d

    drain(INIT_DRAIN)
    os.write(fd, script.encode() + b"\n")
    drain(POST_CMD)
    os.write(fd, b"print L2-$?\n")
    drain(POST_L2)
    os.write(fd, b"\x04")
    drain(POST_EOF)
    w, status = os.waitpid(pid, os.WNOHANG)
    if w == 0:
        deadline = time.time() + EXIT_GRACE
        while time.time() < deadline:
            drain(0.1)
            w, status = os.waitpid(pid, os.WNOHANG)
            if w != 0:
                break
    if w == 0:
        try:
            os.kill(pid, 9)
        except OSError:
            pass
        _, status = os.waitpid(pid, 0)
        rc = "KILLED"
    else:
        rc = os.waitstatus_to_exitcode(status)
    try:
        os.close(fd)
    except OSError:
        pass
    s = re.sub(r"\x1b\[[0-9;?]*[a-zA-Z]", "", buf.decode(errors="replace"))
    s = re.sub(r"\x1b\][^\x07]*\x07", "", s)
    return s.replace("\r", ""), rc


def pty_markers(out, sent):
    """Extract behavior markers from a pty transcript, dropping prompt/echo
    noise (prompt lines contain '%'; echoed input lines match a sent line)."""
    res = {"W": False, "TR": False, "AF": None, "L2": None}
    for line in out.splitlines():
        ls = line.strip()
        if not ls or "%" in ls or ls in sent:
            continue
        if ls == "W":
            res["W"] = True
        elif ls == "TR":
            res["TR"] = True
        else:
            m = re.fullmatch(r"AF-(\d+)", ls)
            if m:
                res["AF"] = int(m.group(1))
            m = re.fullmatch(r"L2-(\d+)", ls)
            if m:
                res["L2"] = int(m.group(1))
    return res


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
    if os.geteuid() == 0:
        print("NOTE: running as root — the UID class cannot fail as root; "
              "those cells will be skipped.")

    tmp = tempfile.mkdtemp(prefix="rsh-whilecond-")
    scripts = os.path.join(tmp, "scripts")
    os.makedirs(scripts, exist_ok=True)

    counts = {"OK": 0, "KNOWN": 0, "FIXED": 0, "DIFF": 0, "ZWARN": 0, "SKIP": 0}
    problems = []      # (cell, kind, detail)
    fixed = []         # (cell, kind) KNOWN cells that now match zsh
    skipped_uid = os.geteuid() == 0

    def record(cell, kind, detail=""):
        counts[kind] += 1
        tag = {"OK": "OK  ", "KNOWN": "KNOWN", "FIXED": "OK  ",
               "DIFF": "DIFF", "ZWARN": "ZWARN", "SKIP": "SKIP"}[kind]
        print(f"[{tag}] {cell}" + (f"  {detail}" if detail else ""))
        if kind == "DIFF" or kind == "ZWARN":
            problems.append((cell, kind, detail))
        if kind == "FIXED":
            fixed.append((cell, kind))

    # ---------------- text-mode cells ----------------
    cells = []   # (cellid, construct, class, script, expected_rc_by_mode)
    for cls in ALL_CLASSES:
        if skipped_uid and cls == "UID":
            counts["SKIP"] += 1
            print("[SKIP] UID class (root — setuid(7) would succeed)")
            continue
        for kind in KINDS:
            cells.append((f"{cls}_{kind}", kind, cls,
                          build(CLASSES[cls], kind), None))
    for name, script in EXTRA:
        cells.append((f"EXTRA_{name}", name, "GLOB", script, None))
    for name, script, exp in PROBES:
        if skipped_uid:
            counts["SKIP"] += 1
            print(f"[SKIP] {name} (UID class, root)")
            continue
        cells.append((name, name, "UID", script, exp))

    for cellid, kind, cls, script, probe_exp in cells:
        if probe_exp is None:
            exp = {m: zsh_expected_rc(kind, cls, m) for m in ("file", "c", "stdin")}
        else:
            exp = probe_exp
        for mode in ("file", "c", "stdin"):
            cell = f"{cellid}/{mode}"
            try:
                z_out, z_err, z_rc = run_text(ZSH, script, mode,
                                              os.path.join(scripts, "s.zsh"),
                                              tmp)
                r_out, r_err, r_rc = run_text(RSH, script, mode,
                                              os.path.join(scripts, "s.zsh"),
                                              tmp)
            except subprocess.TimeoutExpired:
                record(cell, "DIFF", "TIMEOUT")
                continue
            z_o, z_e = normalize(z_out), normalize(z_err)
            r_o, r_e = normalize(r_out), normalize(r_err)
            out_ok = (z_o == r_o) and (z_e == r_e)

            # zsh-side ground-truth check (SPEC data staleness)
            if exp[mode] is not None and z_rc != exp[mode]:
                record(cell, "ZWARN",
                       f"zsh rc {z_rc} != SPEC {exp[mode]} (matrix data stale?)")
                continue

            key = (kind, cls, mode)
            if out_ok and r_rc == z_rc:
                if key in KNOWN_RSH_RC:
                    record(cell, "FIXED", "known divergence now matches zsh")
                else:
                    record(cell, "OK")
            elif key in KNOWN_RSH_RC and r_rc == KNOWN_RSH_RC[key] and out_ok:
                record(cell, "KNOWN",
                       f"rsh rc {r_rc}, zsh {z_rc} (documented, fix pending)")
            else:
                detail = (f"rc zsh={z_rc} rsh={r_rc}"
                          + ("" if out_ok else
                             f"; out zsh={z_o!r} rsh={r_o!r}"
                             f"; err zsh={z_e!r} rsh={r_e!r}"))
                record(cell, "DIFF", detail)

    # ---------------- pty subset ----------------
    for kind, cls, z_l2, known_l2 in PTY_CELLS:
        if skipped_uid and cls == "UID":
            counts["SKIP"] += 1
            continue
        script = (build(CLASSES[cls], kind) if kind in KINDS
                  else "while print *.zzzNoMatchXyz; do print W; break; done")
        cell = f"pty:{kind}:{cls}"
        sent = {script, "print L2-$?"}
        try:
            z_out, z_rc = run_pty(ZSH, script, tmp)
            r_out, r_rc = run_pty(RSH, script, tmp)
        except Exception as e:            # pty flakiness must not crash the run
            record(cell, "DIFF", f"EXC {e}")
            continue
        zm = pty_markers(z_out, sent)
        rm = pty_markers(r_out, sent)
        if z_l2 is not None and zm["L2"] != z_l2:
            record(cell, "ZWARN",
                   f"zsh L2 {zm['L2']} != SPEC {z_l2} (matrix data stale?)")
            continue
        markers_ok = all(zm[k] == rm[k] for k in ("W", "TR", "AF"))
        if rm["L2"] == zm["L2"] and markers_ok:
            if known_l2 is not None and z_l2 != known_l2:
                record(cell, "FIXED",
                       f"L2 {zm['L2']} (known divergence now matches zsh)")
            else:
                record(cell, "OK")
        elif known_l2 is not None and rm["L2"] == known_l2 and markers_ok:
            record(cell, "KNOWN",
                   f"rsh L2 {rm['L2']}, zsh {zm['L2']} (documented, fix pending)")
        else:
            record(cell, "DIFF",
                   f"zsh {zm} rc={z_rc} | rsh {rm} rc={r_rc}")

    shutil.rmtree(tmp, ignore_errors=True)

    print()
    print("=" * 60)
    print(f"summary: {counts['OK']} OK, {counts['FIXED']} KNOWN-now-FIXED, "
          f"{counts['KNOWN']} KNOWN (fix pending), {counts['DIFF']} DIFF, "
          f"{counts['ZWARN']} ZWARN, {counts['SKIP']} SKIP")
    if problems:
        print("\nPROBLEMS:")
        for cell, kind, detail in problems:
            print(f"  [{kind}] {cell}: {detail}")
    if fixed:
        print("\nThe G1 fix (SPEC §5.3) has landed for:")
        for cell, _ in fixed:
            print(f"  {cell}")
    return 1 if (counts["DIFF"] or counts["ZWARN"]) else 0


if __name__ == "__main__":
    sys.exit(main())
