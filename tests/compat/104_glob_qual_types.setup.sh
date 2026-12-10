python3 - <<'PY'
import os
sizes = {"s0": 0, "s1": 1, "s1024": 1024, "s1025": 1025, "s1500": 1500, "s1m": 1048576, "s2m": 2097152}
for name, n in sizes.items():
    with open(name, "wb") as f:
        f.write(b"x" * n)
os.mkdir("dx")
open("exe", "w").close()
os.chmod("exe", 0o755)
os.symlink("s0", "lnk")
os.mkfifo("fifo")
PY
