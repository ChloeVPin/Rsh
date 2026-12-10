zstyle ':test:*' color red blue
zstyle -s ':test:*' color c
echo "c=[$c]"
zstyle -a ':test:*' color arr
echo "n=$#arr first=$arr[1]"
zstyle -b ':test:*' color b
echo "b=[$b]"
zstyle ':test:*' menu yes
zstyle -t ':test:*' menu && echo menu-on
zstyle ':other:*' menu no
zstyle -t ':other:*' menu && echo other-on || echo other-off
zstyle -L | grep test
