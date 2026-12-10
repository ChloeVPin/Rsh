python3 - <<'PY'
import os, time
now = time.time()
for name, delta in [("mnow", 0), ("m2h", 2 * 3600), ("m25h", 25 * 3600), ("m40d", 40 * 86400)]:
    open(name, "w").close()
    os.utime(name, (now - delta, now - delta))
open("target", "w").close()
os.link("target", "link1")
os.link("target", "link2")
PY
