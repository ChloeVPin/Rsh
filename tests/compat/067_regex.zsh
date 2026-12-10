zmodload zsh/regex
[[ alphabetical -regex-match "^a([^a]+)a([^a]+)a" ]] && print -l "MATCH=$MATCH" "match=${match[1]},${match[2]}"
[[ abc -regex-match zzz ]] || echo nomatch
[[ 123abc -regex-match "[0-9]+" ]] && echo "M=$MATCH"
