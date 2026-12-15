# Option canonical names must match zsh's $options keys (roadmap P0.1):
# HISTIGNOREDUPS (not HISTIGNORDUPS) and BGNICE (not BG_NICE).
setopt histignoredups
setopt bgnice
print "hist=$options[histignoredups] nice=$options[bgnice]"
setopt hist_ignore_dups
print "underscore=$options[histignoredups]"
if setopt histignordups 2>/dev/null; then print "typo=accepted"; else print "typo=rejected"; fi
if setopt bg_nice 2>/dev/null; then print "bgunderscore=accepted"; else print "bgunderscore=rejected"; fi
