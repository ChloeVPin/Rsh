#!/usr/bin/env python3
"""Generate src/zle_defaults.rs from zsh's default keymap listings."""
import json
import re
import subprocess

MAPS = ["emacs", "viins", "vicmd", "viopp", "visual", "isearch", "command", ".safe"]


def entries(mapname):
    out = subprocess.run(
        ["/bin/zsh", "-f", "-c", f"bindkey -M {mapname}"],
        capture_output=True, text=True, check=True,
    ).stdout
    rows = []
    for line in out.splitlines():
        if not line.strip():
            continue
        keytext, widget = line.rsplit(" ", 1)
        is_range = bool(re.match(r'^"(?:[^"\\]|\\.)*"-(?=")', keytext))
        is_string = widget.startswith('"')
        rows.append((is_range, keytext, widget, is_string))
    return rows


lines = [
    "//! Default ZLE keymap bindings, captured from zsh 5.9's own listings.",
    "//!",
    "//! Each row is `(is_range, key-text, widget, is_string)`. The `bindkey -L`",
    "//! printer adds the keymap selection flag and `-R` for ranges, matching zsh.",
    "",
    "pub(crate) const DEFAULT_BINDINGS: &[(&str, &[(bool, &str, &str, bool)])] = &[",
]
for m in MAPS:
    rows = entries(m)
    lines.append(f"    (\"{m}\", &[")
    for is_range, keytext, widget, is_string in rows:
        lines.append(
            f"        ({str(is_range).lower()}, {json.dumps(keytext)}, {json.dumps(widget)}, {str(is_string).lower()}),"
        )
    lines.append("    ]),")
lines.append("];")
open("src/zle_defaults.rs", "w").write("\n".join(lines) + "\n")
for m in MAPS:
    print(m, len(entries(m)))
