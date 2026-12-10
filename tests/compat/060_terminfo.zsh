zmodload zsh/terminfo
printf -v x "%s-%d" a 5
echo $x
echo "colors=$terminfo[colors]"
echo "bold-set=${terminfo[bold]:+yes}"
[ -n "$terminfo[sgr0]" ] && echo sgr0-set
