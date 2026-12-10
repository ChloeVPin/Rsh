# Keymap names and per-keymap bindings.
bindkey -l
bindkey -L
bindkey -M main -L
bindkey -M vicmd -L
bindkey -M viins -L
bindkey -M viopp -L
bindkey -M visual -L
bindkey -M command -L
bindkey -M isearch -L
bindkey -M .safe -L
bindkey -e -L
bindkey -M viopp 'Q' accept-line
bindkey -M viopp Q
bindkey -M visual W
bindkey -M isearch E
bindkey -M command X
bindkey -M .safe '^A'
bindkey -M .safe '^J'
bindkey -M .safe '^T' accept-line 2>/dev/null
print -- "protected:$?"
bindkey -M .safe -r '^A' 2>/dev/null
print -- "protected-remove:$?"
bindkey -M viins '^B' accept-line
bindkey -M viins 'a' accept-line
bindkey -M viins -L
bindkey -M vicmd 'g' accept-line
bindkey -M vicmd -L
bindkey -s -M viins 'z' 'ZZ'
bindkey -M viins -L
bindkey -lL
print -- "=="
bindkey -lL main
print -- "=="
bindkey -N foo
bindkey -N bar emacs
bindkey -A emacs baz
bindkey -lL
print -- "=="
bindkey -M foo '^T' accept-line
bindkey -M foo '^T'
bindkey -D foo
bindkey -M foo '^T'
print -- "status:$?"
print -- "=="
bindkey -N qq emacs
bindkey -M qq '^A'
bindkey -M qq -L | head -3
bindkey -M qq '^A' accept-line
bindkey -M qq '^A'
bindkey -M emacs '^A'
print -- "=="
bindkey -D emacs
bindkey -lL
print -- "=="
bindkey -N .safe
print -- "safe-status:$?"
bindkey -l emacs
print -- "missing-status:$?"
bindkey -v
bindkey -N foo
bindkey -M foo x accept-line
bindkey '^T' accept-line
print -- "before ^T: $(bindkey '^T')"
bindkey -d
bindkey -lL
print -- "after ^T: $(bindkey '^T')"
bindkey -M foo x
print -- "foo-status:$?"
print -- "main: $(bindkey -lL main)"
print -- "safe: $(bindkey -M .safe '^A')"
bindkey -N bar
print -- "recreate: $?"
bindkey -M bar '^A' accept-line
print -- "bar: $(bindkey -M bar '^A')"
bindkey -d
print -- "bar-after: $(bindkey -M bar '^A' 2>/dev/null)"
