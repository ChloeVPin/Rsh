import json, os, pty, re, select, sys, time

# Run a batch of interactive-session cases against one shell in a single
# process.  Usage: matrix_pty.py <shell> <cases-json-file>
# Each case: {"id": ..., "cmds": [line, ...]}  (sent one per line, then ^D)
# Prints one JSON object per line: {"id":..., "rc":..., "out":...}

def clean(s):
    s = re.sub(r"\x1b\[[0-9;?]*[a-zA-Z]", "", s)
    s = re.sub(r"\x1b\][^\x07]*\x07", "", s)
    s = re.sub(r"\r", "", s)
    return s

def run(cmds, shell):
    pid, fd = pty.fork()
    if pid == 0:
        os.execvp(shell, [shell, "-f"])
        os._exit(1)
    out = b""
    time.sleep(0.2)
    for c in cmds:
        os.write(fd, c.encode() + b"\n")
        time.sleep(0.3)
        while select.select([fd], [], [], 0.08)[0]:
            try:
                d = os.read(fd, 65536)
            except OSError:
                d = b""
            if not d:
                break
            out += d
            if len(out) > 65536:
                break
    os.write(fd, b"\x04")
    time.sleep(0.25)
    try:
        while select.select([fd], [], [], 0.35)[0]:
            d = os.read(fd, 65536)
            if not d:
                break
            out += d
            if len(out) > 131072:
                break
    except OSError:
        pass
    w, status = os.waitpid(pid, os.WNOHANG)
    if w == 0:
        os.kill(pid, 9)
        _, status = os.waitpid(pid, 0)
        return clean(out.decode(errors="replace")), "KILLED"
    return clean(out.decode(errors="replace")), os.waitstatus_to_exitcode(status)

# Result lines worth comparing: exact result tokens plus error-message
# substrings.  Prompt/echo lines never match these (they contain '%').
EXACT = {"BODY", "AFTER", "T"}
ERRSUB = ["no matches found", "failed to change", "read-only variable",
          "bad math expression", "operand expected"]

def extract(out):
    res = []
    for l in out.splitlines():
        l = l.strip()
        if not l or "%" in l:
            continue
        if l in EXACT or any(m in l for m in ERRSUB):
            res.append(l)
    return res

def main():
    shell = sys.argv[1]
    cases = json.load(open(sys.argv[2]))
    for case in cases:
        out, rc = run(case["cmds"], shell)
        print(json.dumps({"id": case["id"], "rc": rc, "lines": extract(out)}))
        sys.stdout.flush()

if __name__ == "__main__":
    main()
