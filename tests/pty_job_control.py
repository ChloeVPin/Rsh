#!/usr/bin/env python3
"""Interactive job-control test for rsh, driven through a real pty.

Run: python3 tests/pty_job_control.py [path-to-rsh]
"""
import os
import pty
import re
import select
import signal
import sys
import time

RSH = sys.argv[1] if len(sys.argv) > 1 else "./target/release/rsh"


def check_disown_survives():
    """A disowned job is hidden from `jobs` and survives the shell's exit."""
    pid, fd = pty.fork()
    if pid == 0:
        os.execv(RSH, ["rsh", "-f", "-i"])

    def wait_for(path):
        for _ in range(60):
            if os.path.exists(path):
                return True
            # Keep draining the pty so the shell never blocks on output.
            if select.select([fd], [], [], 0.05)[0]:
                try:
                    os.read(fd, 65536)
                except OSError:
                    break
            time.sleep(0.05)
        return os.path.exists(path)

    pidfile = f"/tmp/rsh-bgpid-{os.getpid()}"
    jobsfile = f"/tmp/rsh-jobs-{os.getpid()}"
    time.sleep(0.5)
    os.write(fd, b"sleep 30 & print -- $! > " + pidfile.encode() + b"\n")
    assert wait_for(pidfile), "background pid file was not written"
    bg_pid = int(open(pidfile).read().strip())
    os.unlink(pidfile)
    os.write(fd, b"disown %1\n")
    os.write(fd, b"jobs > " + jobsfile.encode() + b"\n")
    assert wait_for(jobsfile), "jobs output was not written"
    listed = open(jobsfile).read()
    os.unlink(jobsfile)
    assert "sleep 30" not in listed, f"disowned job listed: {listed!r}"
    os.write(fd, b"exit\n")
    try:
        os.close(fd)
    except OSError:
        pass
    os.waitpid(pid, 0)
    time.sleep(0.2)
    alive = True
    try:
        os.kill(bg_pid, 0)
    except ProcessLookupError:
        alive = False
    if alive:
        os.kill(bg_pid, signal.SIGKILL)
    assert alive, "disowned job was killed when the shell exited"


def main():
    check_disown_survives()
    pid, fd = pty.fork()
    if pid == 0:
        os.execv(RSH, ["rsh", "-f", "-i"])

    buf = b""

    def read_until(needle, timeout=5.0):
        nonlocal buf
        deadline = time.time() + timeout
        while needle.encode() not in buf:
            remaining = deadline - time.time()
            if remaining <= 0:
                return False
            r, _, _ = select.select([fd], [], [], remaining)
            if not r:
                continue
            try:
                data = os.read(fd, 4096)
            except OSError:
                return False
            if not data:
                return False
            buf += data
        return True

    def send(s):
        os.write(fd, s.encode())
        time.sleep(0.1)

    def reset():
        nonlocal buf
        buf = b""

    assert read_until("% "), "no initial prompt"

    # Start a foreground job, then suspend it with Ctrl-Z. Retry the signal in
    # case it arrives before the child owns the terminal.
    send("sleep 5\n")
    suspended = False
    for _ in range(12):
        time.sleep(0.25)
        os.write(fd, b"\x1a")
        if read_until("suspended", 0.8):
            suspended = True
            break
    assert suspended, f"job did not suspend: {buf[-400:]!r}"

    reset()
    send("jobs\n")
    assert read_until("suspended", 5), f"jobs: {buf[-400:]!r}"

    reset()
    send("bg\n")
    assert read_until("[1]", 5), f"bg: {buf[-400:]!r}"

    reset()
    send("jobs\n")
    assert read_until("running", 5), f"jobs after bg: {buf[-400:]!r}"

    reset()
    send("fg\n")
    time.sleep(0.5)
    os.write(fd, b"\x03")  # Ctrl-C kills the foreground job
    assert read_until("% ", 5), f"no prompt after fg+ctrl-c: {buf[-400:]!r}"

    reset()
    send("echo alive\n")
    assert read_until("alive", 5), f"shell died: {buf[-400:]!r}"

    send("exit\n")
    try:
        os.close(fd)
    except OSError:
        pass
    _, status = os.waitpid(pid, 0)
    print("job control OK (shell exit status %d)" % (status >> 8))


if __name__ == "__main__":
    main()
