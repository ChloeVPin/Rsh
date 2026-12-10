mkdir -p d
touch d/B d/a d/c
echo d/*
[[ a < B ]] && echo lt || echo gt
[[ abc < abd ]] && echo lt2
