zmodload zsh/datetime && echo dt-ok
zmodload zsh/nonexistent 2>/dev/null || echo missing
zmodload zsh/mathfunc && echo math-ok
zmodload zsh/regex && echo regex-ok
