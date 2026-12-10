setopt shwordsplit
for ifs in ':' ' :' ' '; do
  IFS=$ifs
  for x in 'a:b' 'a::b' ':a' 'a:' 'a b  c' ' a b ' 'a: b' 'a :b' ':'; do
    print -r -n -- "ifs=[$ifs] x=[$x] ->"
    for w in $x; do print -r -n -- " <$w>"; done
    print
  done
done
