zstyle ':completion:*' color red
zstyle -s ':completion:complete:git:' color c
echo "c=$c"
zstyle ':completion:*:git:*' color blue
zstyle -s ':completion:complete:git:foo' color c2
echo "c2=$c2"
zstyle -t ':completion:*' menu
echo "t1=$?"
zstyle ':completion:*' menu yes
zstyle -t ':completion:*' menu
echo "t3=$?"
